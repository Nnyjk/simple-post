/**
 * `ui-prefs` 的两份本地偏好：请求旋钮存在后端，不在 localStorage；上次停留的项目
 * 记在 localStorage，刷新后据此回到那个项目。
 *
 * 覆盖五件事：改旋钮会把**完整设置**发给后端（web 形态的 `/api/request-settings`
 * 是全量替换语义，发补丁会丢掉其它项）、读旋钮时用后端的值、后端没给 TLS 那一组时
 * 用缺省值补上、旧版本留在 localStorage 的那份被一次性迁进库后删掉、以及换主题不抹掉
 * 记住的项目。
 */
import { describe, it, beforeEach, afterEach } from 'node:test';
import assert from 'node:assert/strict';

import { clearIpcMock, deferred, installBrowserShim, installIpcMock } from './_browser-shim';
import {
  createUiPrefs,
  loadRequestSettings,
  readLastProjectId,
  saveLastProjectId,
  REQUEST_SETTINGS_DEFAULTS,
} from '../slices/ui-prefs';
import type { RequestSettings } from '../store-types';

type CapturedCall = { cmd: string; args: Record<string, unknown> };

/** 缺省的 TLS 设置——全局默认那份的缺省值，后端 `TlsSettings::default()` 的镜像。 */
const TLS_DEFAULTS = {
  skipVerify: false,
  caCertificatePath: null,
  clientCertificatePath: null,
  clientKeyPath: null,
};

/** 一个最小的 store：只带 `ui-prefs` 那一片，够切片读写。 */
function makePrefsHarness() {
  const bag: Record<string, unknown> = {};
  const set = (partial: unknown) =>
    Object.assign(
      bag,
      typeof partial === 'function' ? (partial as (s: unknown) => unknown)(bag) : partial,
    );
  const get = () => bag as never;
  const slice = createUiPrefs(set as never, get, undefined as never);
  Object.assign(bag, slice);
  return { bag, slice };
}

describe('ui-prefs: 请求旋钮存在后端', () => {
  beforeEach(() => {
    installBrowserShim();
    window.localStorage.clear();
  });

  afterEach(() => {
    clearIpcMock();
  });

  it('缺省值里带着 TLS 那一组', () => {
    assert.deepEqual(
      REQUEST_SETTINGS_DEFAULTS.tls,
      TLS_DEFAULTS,
      '缺省值必须与后端 RequestSettings::default() 一致，否则界面与 MCP 侧发出的请求不同',
    );
  });

  it('改一项也要把完整设置发出去', async () => {
    const harness = makePrefsHarness();
    const calls: CapturedCall[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      return null;
    });

    harness.slice.updateRequestSettings({ timeoutMs: 5000 });
    // 写入是 fire-and-forget，等一个宏任务让它发出去。
    await new Promise((resolve) => setTimeout(resolve, 0));

    assert.equal(
      (harness.bag.requestSettings as RequestSettings).timeoutMs,
      5000,
      '本地副本立刻更新',
    );
    assert.deepEqual(calls, [
      {
        cmd: 'request_settings_update',
        args: {
          patch: {
            timeoutMs: 5000,
            followRedirects: true,
            maxResponseSizeKb: 5120,
            tls: TLS_DEFAULTS,
          },
        },
      },
    ]);
  });

  it('改 TLS 那一组时，四个字段整组写出去', async () => {
    const harness = makePrefsHarness();
    const calls: CapturedCall[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      return null;
    });

    harness.slice.updateRequestSettings({
      tls: {
        skipVerify: true,
        caCertificatePath: 'C:\\certs\\ca.pem',
        clientCertificatePath: null,
        clientKeyPath: null,
      },
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    assert.deepEqual(calls[0]?.args, {
      patch: {
        timeoutMs: 30_000,
        followRedirects: true,
        maxResponseSizeKb: 5120,
        tls: {
          skipVerify: true,
          caCertificatePath: 'C:\\certs\\ca.pem',
          clientCertificatePath: null,
          clientKeyPath: null,
        },
      },
    });
  });

  it('连续改请求旋钮时按调用顺序串行落库，不会让旧的全量值后到覆盖新值', async () => {
    const harness = makePrefsHarness();
    const calls: CapturedCall[] = [];
    const firstGate = deferred<void>();
    const firstStarted = deferred<void>();
    const secondStarted = deferred<void>();
    installIpcMock((cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      if (calls.length === 1) {
        firstStarted.resolve(undefined);
        return firstGate.promise;
      }
      if (calls.length === 2) secondStarted.resolve(undefined);
      return null;
    });

    harness.slice.updateRequestSettings({ timeoutMs: 1000 });
    harness.slice.updateRequestSettings({ timeoutMs: 2000 });
    await firstStarted.promise;

    assert.equal(calls.length, 1, '第一次还没落定，第二次必须排队');
    const firstPatch = calls[0]?.args.patch as RequestSettings;
    assert.equal(firstPatch.timeoutMs, 1000);
    firstGate.resolve(undefined);
    await secondStarted.promise;

    assert.equal(calls.length, 2);
    const secondPatch = calls[1]?.args.patch as RequestSettings;
    assert.equal(secondPatch.timeoutMs, 2000);
    const local = harness.bag.requestSettings as RequestSettings;
    assert.equal(local.timeoutMs, 2000);
  });

  it('读的是后端存的那份', async () => {
    const calls: CapturedCall[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      if (cmd === 'request_settings_get') {
        return { timeoutMs: 1234, followRedirects: false, maxResponseSizeKb: 999 };
      }
      return null;
    });

    const settings = await loadRequestSettings();
    assert.deepEqual(settings, {
      timeoutMs: 1234,
      followRedirects: false,
      maxResponseSizeKb: 999,
      // 后端那一行没有 TLS 字段（旧的行 / 手改过的行），缺省值补上。
      tls: TLS_DEFAULTS,
    });
    assert.deepEqual(
      calls.map((c) => c.cmd),
      ['request_settings_get'],
      '没有旧值时不发写入',
    );
  });

  it('后端取不到时用默认值', async () => {
    installIpcMock(async () => {
      throw new Error('offline');
    });
    const settings = await loadRequestSettings();
    assert.deepEqual(settings, {
      timeoutMs: 30_000,
      followRedirects: true,
      maxResponseSizeKb: 5_120,
      tls: TLS_DEFAULTS,
    });
  });

  it('后端给的 TLS 那一组缺字段时逐字段补上', async () => {
    installIpcMock(async (cmd) => {
      if (cmd === 'request_settings_get') {
        // 后端只存了「跳过校验」与一个证书路径，另外两项缺省。
        return {
          timeoutMs: 1000,
          followRedirects: true,
          maxResponseSizeKb: 5120,
          tls: { skipVerify: true, caCertificatePath: 'C:\\certs\\ca.pem' },
        };
      }
      return null;
    });

    const settings = await loadRequestSettings();
    assert.deepEqual(settings.tls, {
      skipVerify: true,
      caCertificatePath: 'C:\\certs\\ca.pem',
      clientCertificatePath: null,
      clientKeyPath: null,
    });
  });

  it('旧版本留在 localStorage 的那份被迁进库，然后删掉', async () => {
    window.localStorage.setItem(
      'simple-post:prefs',
      JSON.stringify({ theme: 'dark', requestSettings: { timeoutMs: 4321 } }),
    );
    const calls: CapturedCall[] = [];
    installIpcMock(async (cmd, args) => {
      calls.push({ cmd, args: args ?? {} });
      if (cmd === 'request_settings_get') {
        return { timeoutMs: 4321, followRedirects: true, maxResponseSizeKb: 5120 };
      }
      return null;
    });

    const settings = await loadRequestSettings();
    assert.equal(settings.timeoutMs, 4321);
    assert.equal(calls[0]?.cmd, 'request_settings_update', '旧值要先写进库');
    const left = JSON.parse(window.localStorage.getItem('simple-post:prefs') ?? '{}');
    assert.equal(
      left.requestSettings,
      undefined,
      '旧字段必须删掉，否则下一次启动它会盖掉用户新选的值',
    );
  });
});

describe('ui-prefs: 记住上次停留的项目', () => {
  beforeEach(() => {
    installBrowserShim();
    window.localStorage.clear();
  });

  afterEach(() => {
    clearIpcMock();
  });

  it('记住与读回走的是同一个键', () => {
    saveLastProjectId('p1');
    assert.equal(readLastProjectId(), 'p1');
  });

  it('空串表示「不在任何项目里」，于是删掉那个键', () => {
    saveLastProjectId('p1');
    saveLastProjectId('');

    assert.equal(readLastProjectId(), '');
    const prefs = JSON.parse(window.localStorage.getItem('simple-post:prefs') ?? '{}');
    assert.equal(prefs.lastProjectId, undefined, '空值与「没记过」读回来时不该有分别');
  });

  it('换主题不抹掉记住的项目', () => {
    const harness = makePrefsHarness();
    saveLastProjectId('p1');

    harness.slice.setTheme('light');

    assert.equal(readLastProjectId(), 'p1', '换一次主题不该把刷新后的落点退回欢迎页');
  });
});
