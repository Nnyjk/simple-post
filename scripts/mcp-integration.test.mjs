#!/usr/bin/env node
// MCP 集成测试：启动临时 daemon，验证 JSON-RPC、当前策略可见工具和只读调用边界。
// 所有进程输出都会被消费，退出和临时目录清理都有明确上限。

import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import process from 'node:process';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { requireWorkspaceBinary } from './e2e/artifact-resolver.mjs';
import { cleanupScratch, spawnTracked } from './e2e/process-lifecycle.mjs';

let exe;
try {
  const artifact = await requireWorkspaceBinary('simple-post', {
    profiles: ['debug', 'release'],
  });
  exe = artifact.path;
} catch (error) {
  console.error(`[test:mcp] E2E 产物预检失败：${error.message}`);
  process.exit(2);
}

const scratch = mkdtempSync(join(tmpdir(), 'mcp-it-'));
const env = {
  ...process.env,
  SIMPLE_POST_DATA_DIR: scratch,
  RUST_LOG: 'warn',
};
const port = 41_000 + Math.floor(Math.random() * 1000);
const daemonArgs = ['mcp', `--port=${port}`, '--bind=127.0.0.1'];
const daemon = spawnTracked(
  exe,
  daemonArgs,
  { env, stdio: ['ignore', 'pipe', 'pipe'] },
  { label: 'mcp daemon' },
);
let stderr = '';
let stdout = '';
daemon.child.stdout.on('data', (chunk) => {
  stdout = `${stdout}${chunk.toString()}`.slice(-8_000);
});
daemon.child.stderr.on('data', (chunk) => {
  stderr = `${stderr}${chunk.toString()}`.slice(-8_000);
});

function assert(condition, message) {
  if (condition) {
    console.log(`✓ ${message}`);
    return;
  }
  console.error(`✗ ${message}`);
  throw new Error(message);
}

async function waitForHealthz(timeoutMs = 5_000, target = daemon) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (target.spawnError) throw new Error(`daemon spawn failed: ${target.spawnError.message}`);
    try {
      const response = await fetch(`http://127.0.0.1:${port}/mcp/healthz`);
      if (response.ok) return response.json();
    } catch {
      // 服务尚未就绪，落入下方休眠重试。
    }
    // 无条件休眠重试（防范端口被其他返回 4xx/5xx 的服务占用时退化为高频死循环）。
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`daemon did not become healthy; stderr:\n${stderr}`);
}

async function runOfficialSdkClient(url, label) {
  const client = new Client({ name: 'simple-post-sdk-it', version: '1.0.0' });
  const transport = new StreamableHTTPClientTransport(new URL(url));
  try {
    await client.connect(transport);
    assert(
      transport.protocolVersion === '2025-11-25',
      `${label}: official SDK negotiates protocolVersion 2025-11-25 (got ${transport.protocolVersion})`,
    );
    assert(
      client.getServerVersion()?.name === 'simple-post-mcp',
      `${label}: official SDK reads serverInfo simple-post-mcp`,
    );
    const tools = await client.listTools();
    assert(
      tools.tools.map((t) => t.name).join(',') === 'api_search,api_call',
      `${label}: official SDK listTools returns the 2 gateway tools`,
    );
    const search = await client.callTool({
      name: 'api_search',
      arguments: { names: ['env_list', 'env_create'] },
    });
    const searchBody = JSON.parse(search?.content?.[0]?.text ?? '{}');
    assert(
      searchBody.tools?.length === 1 && searchBody.tools[0].name === 'env_list',
      `${label}: official SDK api_search finds policy-allowed env_list`,
    );
    const envsResult = await client.callTool({
      name: 'api_call',
      arguments: { name: 'env_list', arguments: { project_id: 'p_demo' } },
    });
    const envs = JSON.parse(envsResult?.content?.[0]?.text ?? '');
    assert(
      envsResult?.isError !== true && Array.isArray(envs) && envs.length === 0,
      `${label}: official SDK api_call(env_list) returns []`,
    );
  } finally {
    await client.close();
  }
}

async function rpc(id, method, params) {
  const response = await fetch(`http://127.0.0.1:${port}/mcp`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ jsonrpc: '2.0', id, method, params }),
  });
  if (!response.ok) throw new Error(`${method} returned HTTP ${response.status}`);
  return response.json();
}

let failures = 0;
try {
  const health = await waitForHealthz();
  assert(health.status === 'ok', 'daemon healthz returns status=ok');

  const initialize = await rpc(1, 'initialize', {
    protocolVersion: '2025-03-26',
    capabilities: {},
    clientInfo: { name: 'test:mcp', version: '0.1.0' },
  });
  assert(
    initialize?.result?.serverInfo?.name === 'simple-post-mcp',
    `initialize reports simple-post-mcp (got ${initialize?.result?.serverInfo?.name})`,
  );

  // tools/list 只常驻两个网关工具，避免 48 份底层 schema 撑爆客户端上下文。
  const list = await rpc(2, 'tools/list', {});
  const listedTools = list?.result?.tools ?? [];
  assert(
    JSON.stringify(listedTools.map((tool) => tool.name)) ===
      JSON.stringify(['api_search', 'api_call']),
    `tools/list exposes only the 2 gateway tools (got ${listedTools.map((t) => t.name).join(',')})`,
  );
  assert(
    listedTools.every((tool) => tool.inputSchema && !tool.input_schema),
    'gateway tools serialize inputSchema in camelCase',
  );

  // read_only 下 api_search 只发现只读底层工具，批量 names 请求返回完整 schema。
  const search = await rpc(3, 'tools/call', {
    name: 'api_search',
    arguments: { names: ['env_list', 'env_create', 'api_call_endpoint'] },
  });
  const searchBody = JSON.parse(search?.result?.content?.[0]?.text ?? '{}');
  const foundNames = (searchBody.tools ?? []).map((tool) => tool.name);
  assert(
    foundNames.length === 1 && foundNames[0] === 'env_list' && !!searchBody.tools[0].inputSchema,
    'api_search returns inputSchema only for policy-allowed tools',
  );
  assert(
    searchBody.missing?.includes('env_create') && searchBody.missing?.includes('api_call_endpoint'),
    'api_search reports policy-hidden write/send tools in missing',
  );

  // 空库下对未知项目经 api_call 调 env_list 必须正常返回 []，不能报 404、传输错误或权限拒绝。
  const envList = await rpc(4, 'tools/call', {
    name: 'api_call',
    arguments: { name: 'env_list', arguments: { project_id: 'p_demo' } },
  });
  assert(
    envList?.result?.isError !== true,
    'api_call(env_list) succeeds against an empty database',
  );
  const envs = JSON.parse(envList?.result?.content?.[0]?.text ?? '');
  assert(
    Array.isArray(envs) && envs.length === 0,
    'env_list returns an empty array when the app ships no seed data',
  );

  // api_call 外层是 Read，内层 env_create 仍必须被内层 Gate A 拒绝。
  const create = await rpc(5, 'tools/call', {
    name: 'api_call',
    arguments: {
      name: 'env_create',
      arguments: { project_id: 'p_demo', name: 'should-fail' },
    },
  });
  assert(create?.result?.isError === true, 'read_only policy rejects env_create');
  assert(
    /permission denied/i.test(create?.result?.content?.[0]?.text ?? ''),
    'api_call(env_create) rejection explains permission denial',
  );

  const after = await (await fetch(`http://127.0.0.1:${port}/mcp/healthz`)).json();
  assert(
    Array.isArray(after.registered_tools) && after.registered_tools.length > 0,
    `healthz lists the registered tools (got ${after.registered_tools?.length})`,
  );
  assert(after.status === 'ok', 'healthz remains ok after calls');

  // 官方 TypeScript MCP SDK 直连：`/mcp` 与 `/mcp/` 均完成握手与网关工具调用。
  await runOfficialSdkClient(`http://127.0.0.1:${port}/mcp`, 'sdk /mcp');
  await runOfficialSdkClient(`http://127.0.0.1:${port}/mcp/`, 'sdk /mcp/');

  // 杀掉 daemon 后用同一端口重启，客户端不改 URL 直接重连成功。
  const stopped = await daemon.terminate({ gracefulMs: 2_000, forceMs: 2_000 });
  assert(!stopped.timedOut, 'daemon stops cleanly before restart');
  const restarted = spawnTracked(
    exe,
    daemonArgs,
    { env, stdio: ['ignore', 'pipe', 'pipe'] },
    { label: 'mcp daemon restart' },
  );
  try {
    await waitForHealthz(5_000, restarted);
    await runOfficialSdkClient(`http://127.0.0.1:${port}/mcp`, 'after-restart');
  } finally {
    await restarted.terminate({ gracefulMs: 2_000, forceMs: 2_000 });
  }

  console.log('\n✓ all assertions passed');
} catch (error) {
  failures++;
  console.error(`✗ test failed: ${error.message}`);
  if (stderr) console.error(`daemon stderr tail:\n${stderr}`);
  if (stdout) console.error(`daemon stdout tail:\n${stdout}`);
} finally {
  const exit = await daemon.terminate({ gracefulMs: 2_000, forceMs: 2_000 });
  if (exit.timedOut) {
    failures++;
    console.error(`✗ ${daemon.label} did not exit within cleanup deadline`);
  }
  if (!cleanupScratch(scratch)) {
    failures++;
    console.error(`✗ failed to clean temporary directory ${scratch}`);
  }
}

// 仅设置 exitCode 允许事件循环自然排空，切勿调用 process.exit()。
// Windows 下 undici 的 keep-alive 连接尚未释放时调用 process.exit() 会触发 libuv 断言崩溃（0xC0000409）。
process.exitCode = failures === 0 ? 0 : 1;
