/**
 * web 形态的 401 链路：`invokeCmd` 走 `webFetch`，收到 401 时清掉失效 bearer 并通知
 * 认证切片切到登录页，同时仍向调用方抛出原来的 HTTP 错误。
 *
 * 本文件不引入 `_browser-shim`：它会把 `__TAURI_INTERNALS__` 装上去，令模块求值期捕获的
 * `IS_TAURI_SHELL` 变成 true，走不到 `webFetch`。
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';

import { COMMANDS, invokeCmd, onUnauthorized, WEB_BEARER_STORAGE_KEY } from '../tauri-commands';

test('webFetch 收到 401 时清掉 bearer 并通知订阅者', async () => {
  const g = globalThis as Record<string, unknown> & { window?: unknown; fetch?: typeof fetch };
  const hadWindow = 'window' in g;
  const prevWindow = g.window;
  const prevFetch = g.fetch;

  const backing = new Map<string, string>([[WEB_BEARER_STORAGE_KEY, 'stale']]);
  g.window = {
    localStorage: {
      getItem: (k: string) => backing.get(k) ?? null,
      setItem: (k: string, v: string) => {
        backing.set(k, String(v));
      },
      removeItem: (k: string) => {
        backing.delete(k);
      },
      clear: () => backing.clear(),
    },
  };

  let seenUrl = '';
  let seenAuth: string | null = null;
  g.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    seenUrl = String(input);
    seenAuth = new Headers(init?.headers).get('authorization');
    return new Response(
      JSON.stringify({ code: 'unauthorized', message: 'missing or invalid bearer token' }),
      { status: 401, headers: { 'content-type': 'application/json' } },
    );
  }) as typeof fetch;

  let unauthorizedCount = 0;
  const off = onUnauthorized(() => {
    unauthorizedCount += 1;
  });

  try {
    await assert.rejects(() => invokeCmd(COMMANDS.projectsList), /HTTP 401 GET \/api\/projects/);

    assert.equal(seenUrl, '/api/projects');
    assert.equal(seenAuth, 'Bearer stale');
    assert.equal(unauthorizedCount, 1);
    assert.equal(backing.has(WEB_BEARER_STORAGE_KEY), false);
  } finally {
    off();
    if (hadWindow) g.window = prevWindow;
    else delete g.window;
    g.fetch = prevFetch;
  }
});
