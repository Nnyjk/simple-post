export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD' | 'OPTIONS' | 'TRACE';

export const HTTP_METHODS: HttpMethod[] = [
  'GET',
  'POST',
  'PUT',
  'PATCH',
  'DELETE',
  'HEAD',
  'OPTIONS',
  'TRACE',
];

/**
 * 端点的请求协议。它决定请求怎么发、响应区画什么：
 *
 * - `http`：普通请求/响应；
 * - `graphql`：仍是 HTTP 语义，但方法强制 POST、body 由 {@link GraphQlRequest} 组装；
 * - `sse`：请求组装同 http，响应按事件流读取并逐条展示；
 * - `websocket`：独立会话面板收发帧，不经过 HTTP 请求/响应布局。
 */
export type RequestProtocol = 'http' | 'graphql' | 'sse' | 'websocket';

/** 协议选择器里出现的全部取值，顺序即下拉里的顺序。 */
export const REQUEST_PROTOCOLS: RequestProtocol[] = ['http', 'graphql', 'sse', 'websocket'];

/**
 * GraphQL 请求的三段，与 Rust 的 `simple_post_core::domain::GraphQlRequest` 一一对应。
 *
 * `variables` 存编辑区里的 JSON **原文**：用户可以边写边改，非法 JSON 不会挡住编辑；组装期才
 * 解析，非法或不是对象时由校验拦下。原文为空（`trim()` 后）表示这次请求不带 variables。
 */
export interface GraphQlRequest {
  query: string;
  variables: string;
  /** 多操作的文档里指定执行哪一个；空（`trim()` 后）表示不带这个键。 */
  operationName?: string;
}

export interface KeyValue {
  id: string;
  key: string;
  value: string;
  enabled: boolean;
  description?: string;
}

/**
 * 请求体的七种形态，与 Rust 的 `simple_post_core::domain::BodyMode` 一一对应
 * （serde 用小写变体名）。每个变体在 `RequestBody.content` 里装的东西不一样，
 * 故换模式就是换内容形状：
 *
 * | 模式 | `content` 装的是什么 | 发出去的东西 |
 * |---|---|---|
 * | `none` | 空 | 没有 body |
 * | `json` / `xml` / `raw` | 原文 | 文本 |
 * | `form` | 行数组的 JSON 文本 | urlencoded 文本 |
 * | `multipart` | 分片数组的 JSON 文本 | 字节 |
 * | `binary` | 文件描述的 JSON 文本 | 字节（文件本身） |
 */
export type BodyMode = 'none' | 'json' | 'form' | 'multipart' | 'xml' | 'raw' | 'binary';

/**
 * `form` 模式里的一行，与 Rust 的 `simple_post_core::domain::FormField` 一一对应。
 * `enabled` 缺省为真：一份没写 `enabled` 的行就是一行要发的表单字段。
 */
export interface FormField {
  key: string;
  value: string;
  enabled: boolean;
  /** 说明。界面上那一列写着什么，不上线。 */
  description?: string;
}

/**
 * `multipart` 模式下的一个分片。分片数组存在 `RequestBody.content` 里（序列化后的 JSON）；
 * 另开一个字段会改动 `body_json` 的形状。
 */
export interface MultipartPart {
  name: string;
  /** 文本分片的内容。 */
  value: string;
  /** 这一分片是否参与发送。缺省为真。 */
  enabled: boolean;
  /** 有路径时缺省取它；显式给了就以它为准。 */
  filename?: string;
  /** 分片自己的 Content-Type；文件分片缺省为 `application/octet-stream`。 */
  contentType?: string;
  /**
   * 文件分片的路径（运行请求那台机器上的绝对路径）。有它即文件分片，`value` 不参与发包。
   *
   * 库里不存文件内容：字节由执行层在发请求时按路径现读，故大文件不进 JSON、不进历史。
   */
  path?: string;
  /**
   * 这次请求要上传的文件有多少字节（浏览器形态）；服务端据它写 `Content-Length`。
   * 有 `path` 或内联 `base64` 时不用它。
   */
  size?: number;
  /**
   * 旧版本内联在 JSON 里的文件字节（base64）。发送时解码成内存字节；它仍然是一种可用的
   * 字节来源，排在非空 `path` 之后、声明的 `size` 之前（同一行两者都在时发这份内联字节，
   * 不再等浏览器上传帧）。用户重新选过文件后 `path` / `size` 取代它，这里就不再内联。
   */
  base64?: string;
  /** 说明。界面上那一列写着什么，不上线。 */
  description?: string;
}

/**
 * `binary` 模式选中的那个文件，与 Rust 的 `simple_post_core::domain::BodyFile` 一一对应。
 * 存的是**文件引用**：路径由执行层解析，桌面端与服务端容器不是一个文件系统，故浏览器形态
 * 发这种请求要由服务端看到一个它能读的路径。
 */
export interface BodyFile {
  /** 文件名。界面上显示它；它不上线。 */
  name: string;
  /** 文件有多少字节（选中那一刻的读数，仅供显示）。 */
  size: number;
  /** 文件自己的 MIME 类型。缺省 `application/octet-stream`。 */
  contentType: string;
  /** 文件路径（运行请求那台机器上的绝对路径）。字节由执行层按它现读。 */
  path: string;
  /**
   * 旧版本内联在 JSON 里的文件字节（base64）。`path` 为空时发送会解码它当成字节来源；
   * 重新选过文件后 `path` 取代它，这里就不再内联。
   */
  base64?: string;
}

export interface RequestBody {
  mode: BodyMode;
  /**
   * 这一次发出的载荷。json / xml / raw 模式是原始文本；form 模式是 `FormField[]` 的 JSON 文本；
   * multipart 模式是 `MultipartPart[]` 的 JSON 文本；binary 模式是 `BodyFile` 的 JSON 文本。
   */
  content: string;
  /**
   * 文档里那份参数定义（JSON Schema）。只用于文档与 OpenAPI 导出，**从不上线**——
   * 它与 `content` 形状接近，写接口定义时别把它当载荷发出去。
   */
  schema?: string;
}

/**
 * 一条响应定义：这个接口会回什么。对应 Rust 的
 * `simple_post_core::domain::ResponseDefinition`。
 *
 * **只是文档**：不上线，也不从调用历史里反推。与 `RequestBody.schema` 对称——那边是
 * 请求的固定参考信息，这边是响应的。
 */
export interface ResponseDefinition {
  /** 行身份，界面列表按它对齐一行。新建时后端铸造（`resp_` 前缀），调用方不必给。 */
  id: string;
  /**
   * 状态码键：`200` 这样的具体码、`2XX` 这样的整段，或字面 `default`。
   * 同一份 `responses` 里不得重复。
   */
  status: string;
  /** 人读的说明。OpenAPI 的 `description` 是必填，故这里没有「缺省」这一档。 */
  description: string;
  /**
   * 响应的 media type，例 `application/json`。**空串 = 不写 content 块**，
   * 此时 `schema` 与 `example` 在 OpenAPI 里没有地方安放，导出时会被落一条诊断。
   */
  contentType: string;
  /** 响应正文的 JSON Schema（一个对象）。`undefined` / 缺省 = 不写。 */
  schema?: Record<string, unknown>;
  /** 示例正文原文。导出时能 `serde_json::from_str` 成值就写成 JSON 值，否则写成字符串。 */
  example?: string | null;
}

/**
 * HTTPS 出站的一组开关与证书位置，对应 Rust 的 `simple_post_core::domain::TlsSettings`
 * （字段名 camelCase）。**证书只存文件路径，不存内容。** 私钥一旦进库，
 * `GET /api/preferences` 会把整行原样返回，Web 形态下那是给任何持有 bearer 口令的客户端看的。
 *
 * 路径由**运行请求的那台机器**解析：桌面端是本机路径，serve-web / Docker 端是容器里的路径，
 * 故 Web 形态下运维需要把证书挂进容器才能用。
 */
export interface TlsSettings {
  /**
   * 跳过服务端证书校验，主机名一并跳过。关闭时服务端证书的过期、自签名、签发者一律不查，
   * 故这条请求会被任何一个中间人截获与改写。默认 `false`——只有用户明确打开才生效。
   */
  skipVerify: boolean;
  /** 自定义 CA 证书的 PEM 文件路径。`null` = 用内置的公共根证书集。 */
  caCertificatePath: string | null;
  /** 客户端证书的 PEM 文件路径（mTLS）。`null` = 不挂客户端证书。 */
  clientCertificatePath: string | null;
  /** 客户端私钥的 PEM 文件路径。`null` = 从 `clientCertificatePath` 指向的文件里一起读。 */
  clientKeyPath: string | null;
}

export type AuthType = 'none' | 'bearer' | 'basic' | 'apikey' | 'oauth2';

export interface AuthConfig {
  /** 命名 `kind` 而非 `type`（Rust 关键字）：serde `rename` 绕过去会让它与 `ResourceNode.kind` 对不上。 */
  kind: AuthType;
  bearer?: string;
  basic?: { username: string; password: string };
  /** `in` 是 TS 保留字（`obj.in` 解析不过），位置直接拼写出来；改成尾下划线也不行，Rust 字段 camelCase 回来仍是 `in`。 */
  apikey?: { key: string; value: string; inLocation: 'header' | 'query' };
  /** `kind === 'oauth2'` 时才有；缺省即「配到一半」，取 token 时才报错。 */
  oauth2?: OAuth2Auth;
}

/** OAuth2 流程。线上 snake_case，与 RFC 6749 的 `grant_type` 同名，用户与 AI 客户端都不必再做一次映射。 */
export type OAuth2GrantType = 'authorization_code' | 'client_credentials' | 'password' | 'implicit';

/** 客户端凭据怎么送到 token 端点：`Basic` 头（多数 IdP）或 form body。 */
export type OAuth2ClientAuth = 'basic' | 'body';

/** access token 挂哪；与 `apikey.inLocation` 同构。 */
export type OAuth2TokenLocation = 'header' | 'query';

/**
 * `OAuth2Auth` 的 TS 镜像，字段名与 `crates/simple-post-core/src/domain.rs` 的同名结构体
 * 逐字对应。每个字段都在 Rust 侧带 `#[serde(default)]`，故这里也全部必填——缺字段推迟到
 * 取 token 时由后端报错，那时报错比 serde 的字段列表有用。
 */
export interface OAuth2Auth {
  grantType: OAuth2GrantType;
  /** token 端点；`implicit` 不用。 */
  tokenUrl: string;
  clientId: string;
  clientSecret: string;
  clientAuth: OAuth2ClientAuth;
  /** 空格分隔；空串即「用服务端默认值」。 */
  scope: string;
  /** 登录地址，只存着供用户复制——本应用不开回环端口，不主动打开浏览器。 */
  authorizationUrl: string;
  /** `authorization_code` 用，须与 IdP 侧登记的一致。 */
  redirectUri: string;
  /** PKCE verifier；本应用不自动生成，须与 IdP 侧的 challenge 对应。 */
  codeVerifier: string;
  /**
   * 用户从浏览器粘回来的原文：`authorization_code` 下是回调 URL 或其中的 code，
   * `implicit` 下是整条回调 URL 或裸 token（解析都在 Rust 侧 `parse_pasted`）。
   */
  authCode: string;
  username: string;
  password: string;
  /** 追加进 token 请求的表单字段（Azure 的 `audience`、Okta 的 `organization`…）。 */
  extraParams: KeyValue[];
  tokenLocation: OAuth2TokenLocation;
  /** query 档的参数名；空白时后端回落 `access_token`。 */
  tokenParam: string;
}

/**
 * 取 token 的返回形状，镜像 Rust 的 `OAuth2TokenDto`。刻意不含 `refresh_token`：
 * 它在后端续期，浏览器形态下没必要持有。
 */
export interface OAuth2TokenResult {
  accessToken: string;
  tokenType: string;
  /** Unix 秒；`null` = 不知道何时过期。 */
  expiresAt: number | null;
  scope: string | null;
  /** 本次是否真发了网络请求；`false` = 命中后端缓存。 */
  refreshed: boolean;
}
