/**
 * 双形态 `invokeCmd` 的分发层。命令名表在 `./commands`，REST 路由表在 `./web-routes`。
 *
 * - Tauri shell（存在 `__TAURI_INTERNALS__`）走 `invoke`；Web / Dev 落到
 *   `webInvokeCmd`，打 axum `serve-web` 宿主机的 `/api/*`。
 * - 形态在模块加载期判定：会话内切换形态需要重新加载，页面加载时运行时即固定。
 */
import { invoke as tauriInvoke } from '@tauri-apps/api/core';

import { COMMANDS, type TauriCommand } from './tauri-commands/commands';
import {
  clearBearerFromStorage,
  notifyUnauthorized,
  readBearerFromStorage,
} from './tauri-commands/bearer';
import { WEB_ROUTES, type RouteSpec } from './tauri-commands/web-routes';

export { COMMANDS, type TauriCommand } from './tauri-commands/commands';
export {
  WEB_BEARER_STORAGE_KEY,
  writeBearerToStorage,
  clearBearerFromStorage,
  readBearerFromStorage,
  ingestBearerFromUrl,
  onUnauthorized,
} from './tauri-commands/bearer';

export const IS_TAURI_SHELL: boolean =
  typeof window !== 'undefined' &&
  Boolean(
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ ||
    (window as { __TAURI__?: unknown }).__TAURI__,
  );

/**
 * `invokeCmd` 的逐调用选项。当前只有中止信号。
 */
export interface CallApiOptions {
  /**
   * 中止在途的 IPC 调用。Tauri 形态：`invokeCmd` 丢掉信号，promise 照常 resolve、Rust 请求跑
   * 到底；Web 形态：交给原生 `fetch`，中止时 promise reject。
   */
  signal?: AbortSignal;
}

export function invokeCmd<T>(
  cmd: TauriCommand,
  args?: Record<string, unknown>,
  options?: CallApiOptions,
): Promise<T> {
  if (IS_TAURI_SHELL) {
    // Tauri 2 的 `invoke` 不接受 AbortSignal —— 在这里丢掉，调用点就不必按形态分支。
    // 需要在 Tauri 下中止的调用方应自己包装 promise（或传 `options.signal` 并监听 `abort`）。
    return tauriInvoke<T>(cmd, args ?? {});
  }
  return webInvokeCmd<T>(cmd, args ?? {}, options);
}

async function webInvokeCmd<T>(
  cmd: TauriCommand,
  args: Record<string, unknown>,
  options?: CallApiOptions,
): Promise<T> {
  const spec = WEB_ROUTES[cmd];
  if (!spec) {
    throw new Error(
      `Command "${cmd}" is not exposed in the web shape. Add a REST entry in src/lib/tauri-commands/web-routes.ts + crates/simple-post-server/src/web_api/routes/ to enable it.`,
    );
  }
  // `mcpAutoStartGet` 保持 GET 后挑一行的形状，因为该端点返回整张 preferences map
  // 而渲染层只要 `mcp.auto_start` 那一行。`requestSettingsGet` 有专用端点
  // （`/api/request-settings`），无需特殊处理。
  if (cmd === COMMANDS.mcpAutoStartGet) {
    const map = await webFetch<Record<string, unknown>>('GET', spec.path(args), null, options);
    return (map['mcp.auto_start'] === true) as unknown as T;
  }

  const body = spec.body ? spec.body(args) : args;
  return webFetch<T>(spec.method, spec.path(args), body, options);
}

/**
 * 本部署所挂载的反向代理前缀，或 `''`。
 *
 * - `serve-web` 把整个路由 `nest` 在 `--public-base-path`
 *   （`SIMPLE_POST_PUBLIC_BASE_PATH`）下，并在模块入口运行前把该值注入 SPA shell 的
 *   `window.__SIMPLE_POST_BASE__`。
 * - 必须在**运行时**注入：容器里的前缀是环境变量，一个镜像要同时服务 `https://host/`
 *   与 `https://host/sp/`。
 * - `import.meta.env.BASE_URL` 不是替代品：它是 `vite build --base` 在构建期烤进去的
 *   常量，而镜像从不传这个参数；读它会在前缀下报告 `''` 并把每个请求静默发到裸根路径，
 *   而嵌套路由从不提供裸根。
 * - 与 `crates/simple-post-server/src/web_api/static_files.rs` 里的 `BASE_GLOBAL`
 *   保持一致。根部署不注入任何东西，故 `''` 这个默认值正是保住根绝对行为的东西。
 */
export function readApiBase(): string {
  // 与 `readBearerFromStorage` 同样的守卫：这些模块级 helper 在单元测试里跑在 Node 下，
  // 那里没有 `window`；不守卫会让每个切片测试都变成 ReferenceError。
  if (typeof window === 'undefined') return '';
  const injected = (window as unknown as Record<string, unknown>).__SIMPLE_POST_BASE__;
  return typeof injected === 'string' ? injected.replace(/\/+$/, '') : '';
}

/**
 * 401 说明当前 bearer 缺失或已失效：清掉 localStorage 缓存并通知 store 切到令牌登录页。
 * 只在 web 形态的 REST 响应上调用；Tauri 形态不经过这些 fetch。
 */
export function noteUnauthorizedResponse(res: Response): void {
  if (res.status !== 401) return;
  clearBearerFromStorage();
  notifyUnauthorized();
}

export interface WebBearerCheck {
  ok: boolean;
  status: number;
}

/**
 * 用候选令牌探一次受保护的 REST 端点（项目列表），判断它能否通过 `serve-web` 的 bearer 鉴权。
 * 登录页在写入 localStorage 之前调用它；401 是预期结果，故不走 `noteUnauthorizedResponse`。
 */
export async function verifyWebBearer(token: string): Promise<WebBearerCheck> {
  const spec = WEB_ROUTES[COMMANDS.projectsList];
  if (!spec) {
    throw new Error('projects_list 缺少 REST 路由：补 src/lib/tauri-commands/web-routes.ts。');
  }
  const res = await fetch(readApiBase() + spec.path({}), {
    method: spec.method,
    headers: {
      'content-type': 'application/json',
      authorization: `Bearer ${token}`,
    },
  });
  const check = { ok: res.ok, status: res.status };
  await res.body?.cancel();
  return check;
}

async function webFetch<T>(
  method: RouteSpec['method'],
  path: string,
  body: unknown,
  options?: CallApiOptions,
): Promise<T> {
  const headers: Record<string, string> = { 'content-type': 'application/json' };
  // 服务端以 `--password=…` / `SIMPLE_POST_WEB_PASSWORD` 启动时，`webFetch` 必须给每次
  // API 调用附上 `Authorization: Bearer <token>`。bearer 缓存在 `localStorage`（见
  // `WEB_BEARER_STORAGE_KEY` 上方的说明）；新页面加载时 SPA shell 先从 URL 里找
  // `?token=<x>` 并在任何 fetch 之前写入 localStorage。我们接受这个 XSS 暴露面 ——
  // Postman / Insomnia / dbx 也从 localStorage 或扩展存储里读 token。
  const bearer = readBearerFromStorage();
  if (bearer) {
    headers['authorization'] = `Bearer ${bearer}`;
  }
  const init: RequestInit = {
    method,
    headers,
  };
  if (body !== null && method !== 'GET' && method !== 'DELETE') {
    init.body = JSON.stringify(body);
  }
  if (options?.signal) {
    init.signal = options.signal;
  }
  const res = await fetch(readApiBase() + path, init);
  noteUnauthorizedResponse(res);
  if (!res.ok) {
    // 两个分支都先赋值后使用，声明时不给初始值（`no-useless-assignment`）。
    let detail: string;
    try {
      const j = (await res.json()) as { code?: string; message?: string };
      detail = ` [${j.code ?? '?'}] ${j.message ?? ''}`;
    } catch {
      detail = ` ${await res.text().catch(() => '')}`;
    }
    throw new Error(`HTTP ${res.status} ${method} ${path}${detail}`);
  }
  // 204 No Content（DELETE、PUT-pref）→ 返回 undefined 并 cast 成 T。
  if (res.status === 204) return undefined as unknown as T;
  return (await res.json()) as T;
}
