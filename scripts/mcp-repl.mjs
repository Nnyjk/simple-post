#!/usr/bin/env node
// Simple Post MCP 守护进程交互式 REPL：从 stdin 按行读取 JSON-RPC 帧并转发至守护进程。
//
// 用法：
//   npm run mcp:repl                   # 通过端口文件自动发现
//   npm run mcp:repl -- --port=41923   # 指定端口调试

import process from 'node:process';
import { createInterface } from 'node:readline';
import { readFileSync, existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

// ── 解析端口 ──────────────────────────────────────────────────────────────
// 应用目录规则与 `simple_post_core::paths` 一致：SIMPLE_POST_DATA_DIR 非空时它的值
// 就是应用目录，否则是 <平台数据目录>/simple-post；mcp.port 直接放在应用目录里。
// 候选顺序：
//   1. <SIMPLE_POST_DATA_DIR>/mcp.port
//   2. <平台数据目录>/simple-post/mcp.port
//   3. <SIMPLE_POST_DATA_DIR>/simple-post/mcp.port（旧布局，仅为兼容保留）
function platformDataDir() {
  if (process.platform === 'win32') {
    return process.env.APPDATA ?? join(homedir(), 'AppData', 'Roaming');
  }
  if (process.platform === 'darwin') {
    return join(homedir(), 'Library', 'Application Support');
  }
  return process.env.XDG_DATA_HOME ?? join(homedir(), '.local', 'share');
}

function portFilePath() {
  const env = process.env.SIMPLE_POST_DATA_DIR;
  const appDir = env || join(platformDataDir(), 'simple-post');
  const candidates = [join(appDir, 'mcp.port')];
  if (env) candidates.push(join(env, 'simple-post', 'mcp.port'));
  return candidates.find(existsSync) ?? candidates[0];
}

let port = null;
for (let i = 2; i < process.argv.length; i++) {
  const arg = process.argv[i];
  if (arg.startsWith('--port=')) {
    port = Number(arg.slice('--port='.length));
  }
}
if (port === null) {
  const file = portFilePath();
  if (!existsSync(file)) {
    console.error(
      `mcp.port file not found at ${file}.\n` +
        `Launch the GUI first (it writes the file), or pass --port=PORT.`,
    );
    process.exit(2);
  }
  const rec = JSON.parse(readFileSync(file, 'utf8'));
  port = rec.port;
}

const url = `http://127.0.0.1:${port}/mcp`;
console.error(`[mcp-repl] POSTing to ${url} — type JSON-RPC frames, Ctrl-C to exit`);

// ── 将 stdin 经由 HTTP 流式转发至 stdout ──────────────────────────────────
const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', async (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  try {
    const res = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: trimmed,
    });
    const text = await res.text();
    process.stdout.write(text + '\n');
  } catch (e) {
    console.error(`[mcp-repl] request failed: ${e.message}`);
  }
});
rl.on('close', () => process.exit(0));
