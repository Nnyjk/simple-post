/**
 * 真实 HTTP 发送 —— 一条传输路径、两种分发形态：
 *
 *   1. Tauri shell  → `invokeCmd(COMMANDS.httpRequest, …)` 命中 Rust 的 `http_request`
 *                     命令，它委派给 `http_executor::execute`（reqwest），绕开 webview 的 CORS。
 *   2. Web / Dev    → `invokeCmd` 落到 `webInvokeCmd` → axum `serve-web` 上的
 *                     `POST /api/http/send`，调用同一个 `http_executor::execute`。
 *
 * 两种形态都返回同一个 `RustHttpResult` 信封；应用其余部分（HttpTester、ResponseViewer、
 * cURL 导出）不关心跑的是哪条。
 *
 * 契约：
 *   - URL + init 由 `buildFetchInit` 构造（与 cURL 导出共享的唯一真相）。只发送 URL、header
 *     （元组数组）与 body **字符串**，其余是 JSON 友好的载荷。
 *   - 由调用方的 `signal` 组合出每次调用的 AbortController，并按 `settings.timeoutMs` 定时。
 *     signal 会传给 `invokeCmd`：web 形态交给原生 `fetch`；Tauri 形态忽略它（不 reject），
 *     Rust 里的 `reqwest` 仍跑到底。
 *   - 返回 `ApiResponse`。网络失败、超时与中止都以 `status: 0` 加可区分的 `statusText` 上报。
 *   - 绝不抛异常——`HttpTester` 只把返回的 `ApiResponse` 塞进 store。
 */
import type {
  ApiResponse,
  AuthConfig,
  BodyMode,
  Environment,
  EnvSnapshot,
  HttpMethod,
  KeyValue,
  RequestBody,
  ScriptOutcome,
  TlsSettings,
} from '@/types/domain';
import type { RequestSettings } from '@/stores/app-store';
import { COMMANDS, invokeCmd, type CallApiOptions } from './tauri-commands';
import { sendWithProgress, type HttpTransferProgress } from './http-progress';
import { buildFetchInit, type PreparedRequest } from './http-build';
import { applyOAuth2Token, fetchOAuth2Token } from './oauth2';
import { forgetUpload, uploadFiles } from './web-uploads';
import { IS_TAURI_SHELL } from './tauri-commands';

export type { HttpTransferProgress } from './http-progress';

export interface SendInput {
  method: HttpMethod;
  url: string;
  params: KeyValue[];
  headers: KeyValue[];
  body: RequestBody;
  auth: AuthConfig;
  env?: Environment;
  settings: RequestSettings;
  /** 可选的调用方中止信号（组件卸载、重发取消上一次在途请求）。 */
  signal?: AbortSignal;
}

// ---------------------------------------------------------------------------
// 共用辅助
// ---------------------------------------------------------------------------

/** 同样的扁平化，但从 `Array<[name, value]>` 起步（两种形态下 Rust 都把 header 序列化成元组列表）。 */
function tuplesToRecord(pairs: ReadonlyArray<readonly [string, string]>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of pairs) {
    if (out[k] === undefined) out[k] = v;
    else out[k] = `${out[k]}, ${v}`;
  }
  return out;
}

/** 尽力解析 JSON —— 失败就留 `bodyJson` 未定义（按约定不抛）。 */
function tryParseJson(text: string): unknown | undefined {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}

// ---------------------------------------------------------------------------
// 错误形状构造器 —— 共用，好让 UI 不管跑的是哪条底层传输（Tauri IPC 还是
// serve-web HTTP）都看到同一个横幅
// ---------------------------------------------------------------------------

function timeoutResponse(input: SendInput, url: string, durationMs: number): ApiResponse {
  return {
    status: 0,
    statusText: 'Timeout',
    error: `Request timeout after ${input.settings.timeoutMs}ms`,
    durationMs,
    sizeBytes: 0,
    headers: {},
    body: '',
    contentType: '',
    method: input.method,
    url,
  };
}

function abortedResponse(input: SendInput, url: string, durationMs: number): ApiResponse {
  return {
    status: 0,
    statusText: 'Aborted',
    error: 'aborted',
    durationMs,
    sizeBytes: 0,
    headers: {},
    body: '',
    contentType: '',
    method: input.method,
    url,
  };
}

function networkErrorResponse(
  input: SendInput,
  url: string,
  durationMs: number,
  message: string,
): ApiResponse {
  return {
    status: 0,
    statusText: 'Network Error',
    error: message,
    durationMs,
    sizeBytes: 0,
    headers: {},
    body: '',
    contentType: '',
    method: input.method,
    url,
  };
}

/** OAuth2 取 token 失败：不发请求，把后端的 message 交给 UI 的响应区横幅。 */
function oauth2ErrorResponse(input: SendInput, url: string, message: string): ApiResponse {
  return {
    status: 0,
    statusText: 'OAuth2 Error',
    error: message,
    durationMs: 0,
    sizeBytes: 0,
    headers: {},
    body: '',
    contentType: '',
    method: input.method,
    url,
  };
}

// ---------------------------------------------------------------------------
// 后端结果信封 —— 对应 `crate::http_executor::HttpResult`（camelCase 字段，
// 见 Rust 结构体上的 `#[serde(rename_all = "camelCase")]`）。Tauri 命令与
// axum 的 `/api/http/send` 路由都返回这一形状，所以一个类型就能反序列化
// ---------------------------------------------------------------------------

interface RustHttpOk {
  status: number;
  statusText: string;
  durationMs: number;
  sizeBytes: number;
  headers: Array<[string, string]>;
  /** 线上那一份请求头。由 Rust 的 executor 在请求发出后报上来，故含传输层补的几条。 */
  requestHeaders?: Array<[string, string]>;
  body: string;
  /** 响应体的**字节**（base64）。响应不是文本时才有它，文本响应走 `body`。 */
  bodyBase64?: string;
  contentType: string;
  method: string;
  url: string;
  truncated: boolean;
}
interface RustHttpErr {
  kind: 'timeout' | 'network' | string;
  message: string;
}
interface RustHttpResult {
  ok: boolean;
  response?: RustHttpOk;
  error?: RustHttpErr;
}

/**
 * 后端一次发送的返回：传输层的信封 + 脚本的产出。`script` 缺席 = 链上没有任何脚本。
 * 脚本失败**不**改写 `http` 里的成败。
 */
interface RustSendOutcome {
  http: RustHttpResult;
  script?: ScriptOutcome | null;
}

/** 把请求头记录转成 `[name, value]` 元组列表。 */
function initHeadersToTuples(h: Record<string, string>): Array<[string, string]> {
  return Object.entries(h);
}

// ---------------------------------------------------------------------------
// 公开入口 —— 一条传输路径，一个调用点。
// ---------------------------------------------------------------------------

/**
 * 把后端 `HttpResult` 信封转成渲染器的 `ApiResponse`。裸 URL 路径与 endpoint 路径共用，
 * 故两个界面产出逐字节相同的 UI 状态。
 */
function envelopeToApiResponse(r: RustHttpResult, input: SendInput, url: string): ApiResponse {
  if (!r.ok || !r.response) {
    // 往返成功，是服务端那个请求本身失败了
    const kind = r.error?.kind ?? 'network';
    const msg = r.error?.message ?? 'unknown';
    if (kind === 'timeout') {
      return timeoutResponse(input, url, 0);
    }
    return networkErrorResponse(input, url, 0, msg);
  }

  const resp = r.response;
  return {
    status: resp.status,
    statusText: resp.statusText || (resp.status >= 200 && resp.status < 300 ? 'OK' : 'Error'),
    durationMs: resp.durationMs,
    sizeBytes: resp.sizeBytes,
    headers: tuplesToRecord(resp.headers),
    // 线上那一份请求头：含传输层补的 `accept` / `host` / `content-length` 等，
    // 响应详情页要展示的就是它。旧后端没有这个字段时缺席，界面据此回落到本地那份。
    ...(resp.requestHeaders ? { requestHeaders: resp.requestHeaders } : {}),
    body: resp.body,
    // 二进制响应（图片、压缩包、PDF…）的字节走这一条通道：`body` 里那份是宽松解码后的
    // 结果，非法字节已被替换成 U+FFFD，原始字节不可恢复。
    ...(resp.bodyBase64 ? { bodyBase64: resp.bodyBase64 } : {}),
    bodyJson: tryParseJson(resp.body),
    contentType: resp.contentType,
    method: input.method,
    url,
  };
}

/** 分发一次发送并把结果折成 `ApiResponse` + 脚本产出，绝不抛异常。 */
async function invokeAndMap(
  args: Record<string, unknown>,
  input: SendInput,
  url: string,
  options: CallApiOptions,
  onProgress?: (progress: HttpTransferProgress) => void,
): Promise<{ response: ApiResponse; script: ScriptOutcome | null }> {
  try {
    // 浏览器形态下，请求体里带「没有路径、只有字节数」的文件分片时，字节必须随请求一起上来：
    // 换成 multipart 路线（进度流是它的载体），信封与终局形状不变。
    const files = IS_TAURI_SHELL
      ? []
      : uploadFiles(
          (args.bodyMode ?? 'none') as BodyMode,
          typeof args.body === 'string' ? args.body : null,
        );
    // 有回调时走进度通道：两条命令指向同一个发送序列，差别只在多一条事件流。
    const r =
      onProgress || files.length > 0
        ? await sendWithProgress<RustSendOutcome>(
            args,
            files,
            options.signal,
            onProgress ?? (() => {}),
          )
        : await invokeCmd<RustSendOutcome>(COMMANDS.httpRequest, args, options);
    // 字节已经被后端收走，暂存里的 `File` 只剩占内存：删掉，重发要重新选文件。
    for (const file of files) forgetUpload(file);
    return { response: envelopeToApiResponse(r.http, input, url), script: r.script ?? null };
  } catch (err) {
    // `invokeCmd` 会 reject 的情形：
    //   - Tauri IPC 失败（如 devtools 没接上）
    //   - serve-web HTTP 非 2xx / 网络不可达
    //   - WEB_ROUTES 缺该命令（只有加了 COMMANDS 却没配对应路由才会发生）
    //   - web 形态下调用方的 AbortSignal 中止（抛 DOMException）；Tauri 形态忽略 signal，
    //     不会因中止 reject
    // 中止单独识别，其余都落到通用 Network Error 横幅。
    const name = (err as { name?: string })?.name;
    const msg = (err as Error)?.message ?? String(err);
    if (name === 'AbortError' || /abort/i.test(msg)) {
      return { response: abortedResponse(input, url, 0), script: null };
    }
    console.error('[http.ts] backend invoke failed:', err);
    return { response: networkErrorResponse(input, url, 0, msg), script: null };
  }
}

/**
 * 经后端传输（`invokeCmd(COMMANDS.httpRequest, …)`）发送 `input` 描述的请求。
 *
 * 传输在模块加载时选定一次：Tauri shell → `invoke()` IPC → Rust `http_executor::execute`；
 * serve-web → `POST /api/http/send` → 同一个 Rust executor。两种形态都打到同一个基于
 * `reqwest` 的 executor，故超时、重定向、最大体积、body 截断都在服务端发生。
 *
 * ⚠️ 这条路径允许调用方指定任意 URL，服务端因此成了代理。裸 URL 场景与
 * [`sendPreparedRequest`] 都一样——两者都收一个已完成的 URL，因为「前端组装整个请求、
 * 后端负责发」就意味着 URL 归前端所有。限制它的是 `OutboundPolicy`。
 *
 * 没有「裸浏览器 fetch」回退：所有受支持的发行形态前面都有真实后端。
 */
export async function sendRequest(input: SendInput): Promise<ApiResponse> {
  const built = buildFetchInit(input);
  // 请求头转成元组列表——Rust 反序列化 `Vec<(String, String)>`，web 桥对元组列表原样 JSON 编码，这是两侧唯一都能用的形状
  const headers = initHeadersToTuples(built.init.headers);
  // 请求体只有文本形态：`multipart` / `binary` 交出去的是描述（分片数组 / 文件引用），
  // 文件字节由执行层按 `path` 现读，或由浏览器上传帧提供。
  const body =
    typeof built.init.body === 'string' && built.init.body.length > 0 ? built.init.body : null;
  const options: CallApiOptions = input.signal ? { signal: input.signal } : {};

  const { response } = await invokeAndMap(
    {
      method: input.method,
      url: built.url,
      headers,
      body,
      // 模式决定执行层怎么解释 `body`：`multipart` 现生成 boundary，`binary` 按路径读文件。
      bodyMode: input.body.mode,
      timeoutMs: input.settings.timeoutMs,
      followRedirects: input.settings.followRedirects,
      maxResponseSizeKb: input.settings.maxResponseSizeKb,
      // HTTPS 出站的全局默认（设置面板里改的那份）。裸 URL 请求没有端点，故端点级覆盖一律缺席。
      tls: input.settings.tls,
      tlsOverride: null,
    },
    input,
    built.url,
    options,
  );
  return response;
}

// ---------------------------------------------------------------------------
// Prepared-request 发送 —— 构造与执行终于是同一条路径
// ---------------------------------------------------------------------------

interface SendPreparedInput {
  /**
   * `prepareRequest` 产出的已完成请求。构造归调用方（base URL join、`{{var}}` 解析、header
   * 排序、auth 归约），本函数只负责执行。
   */
  request: PreparedRequest;
  /**
   * `prepareRequest` 用的那份 auth。只为 OAuth2 而读：token 要发网络请求才拿得到，没法在那个
   * 纯函数里取，故注入发生在发送这一刻。
   */
  auth?: AuthConfig;
  settings: RequestSettings;
  signal?: AbortSignal;
  /**
   * 端点 id。有它才装配得到脚本链（collection 的两段 + 端点自己的两段）；缺席 = 临时请求。
   */
  endpointId?: string;
  /**
   * 脚本看得到的环境。**与解析用的是同一份变量池**——脚本看到的必须是这次请求看到的那份，
   * 否则 `pm.environment.get('token')` 读到的与请求里替换进去的会不是同一个值。
   */
  env?: EnvSnapshot;
  /**
   * 端点自己的前置脚本，**覆盖**存的那份。空串 = 没有脚本。送的是界面上此刻生效的那份
   * （草稿优先）：否则用户改完脚本还没保存就发送，跑的却是旧脚本，「所见」与「所发」就分叉了。
   */
  preRequestScript?: string;
  /** 端点自己的测试脚本，覆盖规则同上。 */
  testScript?: string;
  /**
   * 该端点自己的 HTTPS 出站设置。`null` 或缺席 = 继承全局默认（`settings.tls`）。端点给了
   * 设置就**整体**取代全局那份，故后端收到的不是逐字段的补丁。
   */
  tlsOverride?: TlsSettings | null;
  /**
   * 传输进度。给了它就走 `http_request_progress` / `POST /api/http/send-progress`，
   * 否则走原来的整段响应通道——没有进度要报的调用点（裸 URL、测试）不会多开一条事件流。
   */
  onProgress?: (progress: HttpTransferProgress) => void;
}

/** 一次发送的结果：响应 + 脚本的产出（没有脚本时 `script` 为 null）。 */
interface SendPreparedResult {
  response: ApiResponse;
  script: ScriptOutcome | null;
  /**
   * 真正发出去的那一份请求。它与 `input.request` 的差别只有 OAuth2 注入的 token：预览刻意不含
   * token（那会让 cURL 预览把一个活凭据渲染进可复制的命令行），而线上发出去的那一份含它。
   *
   * 它的 header 是**界面上拼出来的那几条**；传输层补上的那几条（`accept` / `accept-encoding` /
   * `host` / `content-length`）在 `response.requestHeaders` 里，那边才是线上那一份。
   */
  outbound: PreparedRequest;
}

/**
 * 发送一个已 prepare 的请求。
 *
 * 这个入口的意义在于：发出去的就是预览渲染的那个对象。组装归前端规则时，cURL 预览与真实
 * 发送就成了两套靠手工对齐的实现；调一次 `prepareRequest` 再发其结果，这种分歧无从表达。
 *
 * header 走元组列表而非 `Record`：Rust 反序列化 `Vec<(String, String)>`，web 桥
 * （`POST /api/http/send`）对元组列表原样 JSON 编码，故 `Record` 还会丢掉重名 header。
 *
 * OAuth2 是这里唯一在发送前还要做事的一档：token 那时才取得到，而把它写进 `prepared` 会让
 * `preparedToCurl` 把一个活凭据渲染进可复制的命令行。故预览**刻意**不含 token——两者只差
 * 这一项，URL / header / body 仍同源。
 *
 * ⚠️ 与 [`sendRequest`] 同一条注意事项：URL 由调用方提供，服务端因此成了它的代理，
 * `OutboundPolicy` 依然生效。
 *
 * 绝不抛异常——失败以 `status: 0` 加可区分的 `statusText` 返回，与 `sendRequest` 完全一致。
 */
export async function sendPreparedRequest(input: SendPreparedInput): Promise<SendPreparedResult> {
  const { request } = input;
  // 信封映射器与错误构造器只从这个形状读 `method` 与 `settings.timeoutMs`；params/headers/
  // body/auth 都已并入 `request`，故下面的占位值永不被查
  const shape: SendInput = {
    method: request.method,
    url: request.url,
    params: [],
    headers: [],
    body: { mode: 'none', content: '' },
    auth: { kind: 'none' },
    settings: input.settings,
  };
  const options: CallApiOptions = input.signal ? { signal: input.signal } : {};

  // 真正发出去的那一份：`request` 是 cURL 预览共享的 `useMemo` 产物，注入只改副本。
  //
  // 这里不传 `force`：发请求走后端按需刷新（命中缓存就复用，过期才换），只有 UI 的
  // 「获取 Token」按钮才强制重取。
  let outbound = request;
  const auth = input.auth;
  if (auth?.kind === 'oauth2' && auth.oauth2) {
    try {
      // `request.vars` 是组装这份请求时用的那一份变量池：OAuth2 配置里的 `{{var}}` 由后端在取 token 之前替换，送同一份池过去，两边看到的是同一批变量。
      const token = await fetchOAuth2Token(auth, { signal: input.signal, vars: request.vars });
      outbound = applyOAuth2Token(request, auth, token);
    } catch (err) {
      const name = (err as { name?: string })?.name;
      const msg = (err as Error)?.message ?? String(err);
      // 中止仍是中止：取 token 这一步被取消不该弹成 OAuth2 错误。
      if (name === 'AbortError' || /abort/i.test(msg)) {
        return {
          response: abortedResponse(shape, request.url, 0),
          script: null,
          outbound: request,
        };
      }
      console.error('[http.ts] oauth2 token fetch failed:', err);
      return {
        response: oauth2ErrorResponse(shape, request.url, msg),
        script: null,
        outbound: request,
      };
    }
  }

  const { response, script } = await invokeAndMap(
    {
      method: outbound.method,
      url: outbound.url,
      // `outbound.headers` 已是 `[name, value][]`，原样传
      headers: outbound.headers,
      body: outbound.body,
      // 模式决定执行层怎么解释 `body`：`multipart` 现生成 boundary，`binary` 按路径读文件。
      bodyMode: outbound.bodyMode,
      timeoutMs: input.settings.timeoutMs,
      followRedirects: input.settings.followRedirects,
      maxResponseSizeKb: input.settings.maxResponseSizeKb,
      // 端点 id 与环境：脚本链的装配与变量回写都靠它们。缺席时后端没有脚本链可跑。
      endpointId: input.endpointId ?? null,
      env: input.env ?? null,
      // 端点自己那两段脚本：界面上此刻生效的那份，覆盖后端存的那份。
      preRequestScript: input.preRequestScript ?? null,
      testScript: input.testScript ?? null,
      // HTTPS 出站：全局默认那份 + 端点自己那份（`null` = 继承全局）。
      tls: input.settings.tls,
      tlsOverride: input.tlsOverride ?? null,
    },
    shape,
    // 响应里的 `url` 报**注入前**的那份：它会随响应落进历史表，而 query 档的 token 就写在这个 URL 里。
    request.url,
    options,
    // 传输进度与模式无关：后端有体就报进度（分母是装配后的精确长度）。
    input.onProgress,
  );
  return { response, script, outbound };
}
