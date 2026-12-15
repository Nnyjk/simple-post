/**
 * `crud-slice` 的乐观更新 + 回滚契约（`updateEndpointDetail` 一族）。
 *
 * 每个 CRUD 动作都是同一种形状：用 `set()` 乐观改本地状态、fire-and-forget 的
 * `invoke<...>(COMMANDS.*)`、出错时用 `set()` 回滚到先前状态。这里挑
 * `updateEndpointDetail`，因为它是树里被调用最多的乐观动作，且正好跑过乐观 + 回滚。
 * 环境值与 baseUrl 的契约见同目录的其它分片。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import { deferred, installIpcMock, type Deferred } from './_browser-shim';
import {
  makeCrudHarness,
  makeDetail,
  readWarnings,
  type CapturedInvoke,
} from './crud-slice-harness';
// ============================================================
// T-2 —— 乐观更新 + 回滚
// ============================================================

describe('crud-slice: updateEndpointDetail — T-2 optimistic + rollback', () => {
  it('applies optimistic update, then rolls back when invoke rejects', async () => {
    const original = makeDetail({ nodeId: 'ep-rollback', url: '/widgets' });
    const harness = makeCrudHarness({ 'ep-rollback': original });

    // 让 `endpoint_detail_update` reject。切片的 catch 分支应当触发回滚的
    // set()，并用 `console.error` 记下这次失败。
    installIpcMock(async (cmd) => {
      if (cmd === 'endpoint_detail_update') {
        throw new Error('sqlite: disk I/O error');
      }
      throw new Error('unexpected cmd: ' + cmd);
    });

    // 给下面的相等性断言拍下调用前的状态快照。
    const beforeUpdate = harness.bag.endpointDetails['ep-rollback'];
    assert.equal(beforeUpdate.url, '/widgets');

    const action = harness.slice.updateEndpointDetail('ep-rollback', {
      method: 'POST',
      url: '/widgets/v2',
    });

    // IPC 落定之前乐观写入就已可见。
    assert.equal(harness.bag.endpointDetails['ep-rollback'].method, 'POST');
    assert.equal(harness.bag.endpointDetails['ep-rollback'].url, '/widgets/v2');

    const rejected = await action;

    // 拒绝原因经返回值交给调用方 —— 已存接口的补丁被拒时界面要显示后端原话，
    // 否则用户刚填的那条编辑会静静消失。
    assert.match(String(rejected), /sqlite: disk I\/O error/);

    const after = harness.bag.endpointDetails['ep-rollback'];
    // 原来的 detail 必须仍原封不动地在 store 里。
    assert.ok(after, 'detail not deleted');
    assert.equal(after.nodeId, 'ep-rollback', 'same id');
    assert.equal(after.method, 'GET', 'optimistic method change rolled back');
    assert.equal(after.url, '/widgets', 'optimistic url change rolled back');

    // 切片应当发出带同一条错误消息的 console 告警/错误——生产环境正是这样把
    // 失败暴露给用户的。两条通道都接受，因为切片两条都用（poll 那种用
    // `console.warn`，写入用 `console.error`）。
    const warnings = readWarnings();
    const seenFailure = warnings.some(
      (w) => /sqlite.*disk I.O. error/i.test(w) || /Error: sqlite: disk I\/O error/i.test(w),
    );
    assert.ok(
      seenFailure,
      'failure should have been logged to console.warn|console.error; got: ' +
        JSON.stringify(warnings),
    );

    // 核对：恢复出来的对象引用的正是切片持有的那个 `prev` 捕获值。断言
    // 引用相等反而太强——切片先把乐观对象存进映射，回滚时再用 `prev` 替换它，
    // 所以我们看到的**就是** `prev`。
    assert.strictEqual(
      after,
      beforeUpdate,
      'rolled-back detail reuses the prev snapshot reference',
    );
  });

  it('失败的旧写只撤自己的字段，不覆盖并发成功的后一次写', async () => {
    const original = makeDetail({ nodeId: 'ep-race', method: 'GET', url: '/widgets' });
    const harness = makeCrudHarness({ 'ep-race': original });
    const pending: Deferred<unknown>[] = [];
    installIpcMock(() => {
      const gate = deferred<unknown>();
      pending.push(gate);
      return gate.promise;
    });

    const first = harness.slice.updateEndpointDetail('ep-race', { method: 'POST' });
    const second = harness.slice.updateEndpointDetail('ep-race', { url: '/widgets/v2' });
    assert.equal(pending.length, 2);

    pending[1]!.resolve(undefined);
    await second;
    pending[0]!.reject(new Error('first write failed'));
    await first;

    const after = harness.bag.endpointDetails['ep-race']!;
    assert.equal(after.method, 'GET', '失败的 method 改回原值');
    assert.equal(after.url, '/widgets/v2', '并发成功的 url 修改必须保留');
  });

  it('Tauri 形态的拒绝是 `{ code, message }` 对象，也要取到人话', async () => {
    const original = makeDetail({ nodeId: 'ep-object-reject', url: '/widgets' });
    const harness = makeCrudHarness({ 'ep-object-reject': original });

    // Tauri 形态的 `invoke` 把 Rust 的 `AppError` 原样序列化后 reject，不是 `Error`。
    // 若这里退回 `String(e)`，横幅会显示 `[object Object]`。
    installIpcMock(async (cmd) => {
      if (cmd === 'endpoint_detail_update') {
        throw { code: 'VALIDATION', message: 'responses[0].status 不合法' };
      }
      throw new Error('unexpected cmd: ' + cmd);
    });

    const rejected = await harness.slice.updateEndpointDetail('ep-object-reject', {
      responses: [],
    });

    assert.equal(rejected, 'responses[0].status 不合法', '取 message 字段而不是对象本身');
    assert.equal(harness.bag.endpointDetails['ep-object-reject'], original, '被拒后仍回滚到原快照');
  });

  it('未知 nodeId 不发 IPC — 没有 detail 行可乐观写入', async () => {
    const harness = makeCrudHarness({});
    const calls: CapturedInvoke[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      return null;
    });

    const rejected = await harness.slice.updateEndpointDetail('ghost', { url: '/nope' });

    assert.equal(rejected, null, '没有 detail 行不算被拒');
    assert.deepEqual(calls, [], '没有 detail 行就不该打扰后端');
  });

  it('端点自己那份 HTTPS 设置随补丁写给后端', async () => {
    const original = makeDetail({ nodeId: 'ep-tls' });
    const harness = makeCrudHarness({ 'ep-tls': original });
    const calls: CapturedInvoke[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      return null;
    });

    await harness.slice.updateEndpointDetail('ep-tls', {
      tls: {
        skipVerify: true,
        caCertificatePath: 'C:\\certs\\ca.pem',
        clientCertificatePath: null,
        clientKeyPath: null,
      },
    });

    assert.deepEqual(
      (calls[0]?.args.patch as { tls?: unknown } | undefined)?.tls,
      {
        skipVerify: true,
        caCertificatePath: 'C:\\certs\\ca.pem',
        clientCertificatePath: null,
        clientKeyPath: null,
      },
      '补丁里带着端点自己那份设置',
    );
    assert.deepEqual(
      harness.bag.endpointDetails['ep-tls'].tls,
      {
        skipVerify: true,
        caCertificatePath: 'C:\\certs\\ca.pem',
        clientCertificatePath: null,
        clientKeyPath: null,
      },
      '本地副本立刻更新',
    );
  });

  it('回到继承全局时写 null，而不是把字段从补丁里删掉', async () => {
    const original = makeDetail({
      nodeId: 'ep-tls-clear',
      tls: {
        skipVerify: true,
        caCertificatePath: null,
        clientCertificatePath: null,
        clientKeyPath: null,
      },
    });
    const harness = makeCrudHarness({ 'ep-tls-clear': original });
    const calls: CapturedInvoke[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      return null;
    });

    await harness.slice.updateEndpointDetail('ep-tls-clear', { tls: null });

    assert.equal(
      (calls[0]?.args.patch as { tls?: unknown } | undefined)?.tls,
      null,
      'null = 清除端点自己那份设置，回到继承全局',
    );
    assert.equal(harness.bag.endpointDetails['ep-tls-clear'].tls, null);
  });
});
