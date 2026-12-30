/**
 * 访问令牌切片的契约测试：401 切到登录页、令牌校验的成功 / 失败 / 网络错误分支，
 * 以及成功后才把令牌写入 localStorage。
 */
import { describe, it, beforeEach, afterEach } from 'node:test';
import assert from 'node:assert/strict';

import { installBrowserShim } from './_browser-shim';
import { createAuthSlice, type AuthSlice } from '../auth-slice';
import { noteUnauthorizedResponse, WEB_BEARER_STORAGE_KEY } from '@/lib/tauri-commands';

function makeAuthHarness() {
  const bag: Record<string, unknown> & Partial<AuthSlice> = {};
  const set = (partial: unknown) => {
    const next =
      typeof partial === 'function' ? (partial as (state: typeof bag) => unknown)(bag) : partial;
    if (next && typeof next === 'object') Object.assign(bag, next);
  };
  const get = () => bag;
  Object.assign(bag, createAuthSlice(set as never, get as never, {} as never));
  return bag as Record<string, unknown> & AuthSlice;
}

describe('auth-slice 令牌登录契约', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    installBrowserShim();
    window.localStorage.clear();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it('初始状态不显示登录页', () => {
    const bag = makeAuthHarness();
    assert.equal(bag.webAuthRequired, false);
    assert.equal(bag.webAuthSubmitting, false);
    assert.equal(bag.webAuthError, null);
  });

  it('401 响应清掉本地令牌并把 webAuthRequired 翻真', () => {
    const bag = makeAuthHarness();
    window.localStorage.setItem(WEB_BEARER_STORAGE_KEY, 'stale');

    noteUnauthorizedResponse(new Response(null, { status: 401 }));

    assert.equal(bag.webAuthRequired, true);
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), null);
  });

  it('非 401 响应不动令牌也不切登录页', () => {
    const bag = makeAuthHarness();
    window.localStorage.setItem(WEB_BEARER_STORAGE_KEY, 'keep');

    noteUnauthorizedResponse(new Response(null, { status: 200 }));

    assert.equal(bag.webAuthRequired, false);
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), 'keep');
  });

  it('markWebAuthRequired 清掉上一次登录错误', async () => {
    const bag = makeAuthHarness();
    await bag.submitWebToken('   ');
    assert.equal(bag.webAuthError, '请输入访问令牌');

    bag.markWebAuthRequired();

    assert.equal(bag.webAuthRequired, true);
    assert.equal(bag.webAuthError, null);
    assert.equal(bag.webAuthSubmitting, false);
  });

  it('空令牌直接报错且不发请求', async () => {
    const bag = makeAuthHarness();
    let called = false;
    globalThis.fetch = (async () => {
      called = true;
      return new Response('[]', { status: 200 });
    }) as typeof fetch;

    const ok = await bag.submitWebToken('   ');

    assert.equal(ok, false);
    assert.equal(called, false);
    assert.equal(bag.webAuthError, '请输入访问令牌');
    assert.equal(bag.webAuthRequired, false);
  });

  it('有效令牌通过验证后写入 localStorage 并关闭登录页', async () => {
    const bag = makeAuthHarness();
    bag.markWebAuthRequired();
    let seenUrl = '';
    let seenAuth: string | null = null;
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      seenUrl = String(input);
      seenAuth = new Headers(init?.headers).get('authorization');
      return new Response('[]', {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }) as typeof fetch;

    const ok = await bag.submitWebToken('  tok-123  ');

    assert.equal(ok, true);
    assert.equal(seenUrl, '/api/projects');
    assert.equal(seenAuth, 'Bearer tok-123');
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), 'tok-123');
    assert.equal(bag.webAuthRequired, false);
    assert.equal(bag.webAuthSubmitting, false);
    assert.equal(bag.webAuthError, null);
  });

  it('无效令牌留在登录页、显示错误且不写 localStorage', async () => {
    const bag = makeAuthHarness();
    bag.markWebAuthRequired();
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ code: 'unauthorized', message: 'missing or invalid bearer' }), {
        status: 401,
        headers: { 'content-type': 'application/json' },
      })) as typeof fetch;

    const ok = await bag.submitWebToken('wrong');

    assert.equal(ok, false);
    assert.equal(bag.webAuthRequired, true);
    assert.equal(bag.webAuthSubmitting, false);
    assert.equal(bag.webAuthError, '访问令牌无效，请检查后重试');
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), null);
  });

  it('非 401 的验证失败显示 HTTP 状态', async () => {
    const bag = makeAuthHarness();
    bag.markWebAuthRequired();
    globalThis.fetch = (async () => new Response(null, { status: 500 })) as typeof fetch;

    const ok = await bag.submitWebToken('tok');

    assert.equal(ok, false);
    assert.equal(bag.webAuthRequired, true);
    assert.equal(bag.webAuthError, '令牌验证失败（HTTP 500）');
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), null);
  });

  it('验证请求网络失败显示网络错误', async () => {
    const bag = makeAuthHarness();
    bag.markWebAuthRequired();
    globalThis.fetch = (async () => {
      throw new TypeError('fetch failed');
    }) as typeof fetch;

    const ok = await bag.submitWebToken('tok');

    assert.equal(ok, false);
    assert.equal(bag.webAuthRequired, true);
    assert.equal(bag.webAuthSubmitting, false);
    assert.equal(bag.webAuthError, '无法连接到服务器，请检查网络后重试');
    assert.equal(window.localStorage.getItem(WEB_BEARER_STORAGE_KEY), null);
  });

  it('clearWebAuthError 只清错误状态', async () => {
    const bag = makeAuthHarness();
    bag.markWebAuthRequired();
    await bag.submitWebToken('');

    bag.clearWebAuthError();

    assert.equal(bag.webAuthError, null);
    assert.equal(bag.webAuthRequired, true);
  });
});
