/**
 * 请求体的解析与装配 —— 渲染进程与 MCP 端共用的那套规则。与
 * `crates/simple-post-core/src/body.rs` 是同一套规则的两份实现，逐条对齐：模板化按字段做
 * 还是按整段做、空键与禁用行算不算、百分号编码用哪套字符集、产物是文本还是二进制。
 *
 * `BodyMode` 的每个变体在 `RequestBody.content` 里装的东西都不一样：
 *
 * | 模式 | `content` 装的是什么 | 产物 |
 * |---|---|---|
 * | `none` | 空 | 没有 body |
 * | `json` / `xml` / `raw` | 原文 | 文本 |
 * | `form` | 行数组的 JSON 文本 | 文本（urlencoded） |
 * | `multipart` | 分片数组的 JSON 文本 | 字节 |
 * | `binary` | 文件描述的 JSON 文本 | 字节（文件本身） |
 *
 * `form` 与 `multipart` 是**结构化**的：它们的 `content` 是一段 JSON 文本，描述的是一行一行
 * / 一个一个分片，而不是拼好的正文。结构化带来两样东西：界面上的表格有地方放说明，文件分片
 * 有地方放路径。
 *
 * **模板化按字段做，不按整段做。** `json` / `xml` / `raw` 整段替换；`form` 与 `multipart`
 * **逐个字段**替换。整段替换在结构化形态上是错的：替换出来的值里带一个引号就会把那段 JSON
 * 文本弄坏，于是整份内容解析不出来，请求发出去的是一个空 body。
 *
 * **产物只是文本。** 解析不碰文件：文件分片记路径、`binary` 记一份文件描述，字节由执行层
 * （`simple-post-core::multipart`）在发请求时按路径现读。故大文件不进解析结果、不进历史快照、
 * 也不进线上 JSON。
 *
 * **百分号编码前先归一。** 渲染进程把落单的代理项换成 U+FFFD 再编码
 * （`src/lib/well-formed.ts`），故编码这一步不抛异常；Rust 侧收不到这种值——serde_json
 * 拒绝 JSON 里的落单代理项转义。
 */
import type { BodyFile, FormField, MultipartPart, RequestBody } from '@/types/domain';
import { resolveVarsWithMissing } from '../url';
import { percentEncode } from '../percent-encode';
import { wellFormed } from '../well-formed';

/** 解析后的请求体。 */
export interface ResolvedBody {
  /**
   * 文本形态。`binary` 模式是那份文件描述（JSON），执行层据它读盘；`multipart` 是分片数组
   * 的 JSON 文本。文件字节不在解析结果里——它们由执行层按 `path` 现读。
   */
  text: string | null;
  /** 没解析出来的变量名（去重，按首次出现排序）。 */
  missing: string[];
}

/** 没有请求体。 */
function emptyBody(): ResolvedBody {
  return { text: null, missing: [] };
}

// -------------------------------------------------------------------------
// 按模式解析
// -------------------------------------------------------------------------

/**
 * 按 `RequestBody.mode` 解析请求体。`vars` 是这一次的变量池：`json` / `xml` / `raw` 整段替换，
 * `form` 与 `multipart` 逐个字段替换，`binary` 不替换（文件字节不是模板）。
 */
export function resolveBody(body: RequestBody, vars: Record<string, string>): ResolvedBody {
  if (body.mode === 'none' || body.content.length === 0) {
    return emptyBody();
  }

  switch (body.mode) {
    case 'json':
    case 'xml':
    case 'raw': {
      const r = resolveVarsWithMissing(body.content, vars);
      return { text: r.value, missing: r.missing };
    }
    case 'form':
      return resolveFormBody(body.content, vars);
    case 'multipart':
      return resolveMultipartBody(body.content, vars);
    case 'binary':
      return resolveBinaryBody(body.content);
  }
}

/**
 * `form` 模式：逐行模板化，然后拼成 urlencoded 正文。**空键的行不进正文**，其中的变量也不报
 * 缺失——与查询参数同一条规则：没有名字的字段没有地方可去。
 */
function resolveFormBody(content: string, vars: Record<string, string>): ResolvedBody {
  const fields = parseFormFields(content);
  const missing: string[] = [];
  const pairs: string[] = [];

  for (const field of fields) {
    if (!field.enabled || field.key === '') {
      continue;
    }
    const key = resolveVarsWithMissing(field.key, vars);
    const value = resolveVarsWithMissing(field.value, vars);
    missing.push(...key.missing, ...value.missing);
    pairs.push(`${percentEncode(key.value)}=${percentEncode(value.value)}`);
  }

  return { text: pairs.join('&'), missing: dedup(missing) };
}

/**
 * `multipart` 模式：逐个分片模板化，然后重新序列化成分片数组。装配（boundary、分片头、字节）
 * 在执行层做：boundary 每次现生成，装配与 Content-Type 必须用同一个值，而文件字节按路径现读。
 */
function resolveMultipartBody(content: string, vars: Record<string, string>): ResolvedBody {
  const parts = parseMultipartParts(content);
  const missing: string[] = [];

  const resolved = parts.map((part) => {
    // 文件分片只有路径与文件名：路径不是用户填的模板，模板化它会把目录名里的 `{{` 当成变量。
    // 分片名也不模板化——它与文件名一起描述「哪个文件」，不是用户填的值。
    //
    // 判据与执行层同一条（`isFilePart`）：**非空**路径，或声明了字节数（浏览器上传），或
    // 内联了旧版 base64 字节。`path: ""` 且这三样都没有的分片执行层发的是文本，这里就得照
    // 文本模板化。
    if (isFilePart(part)) return part;
    const name = resolveVarsWithMissing(part.name, vars);
    const value = resolveVarsWithMissing(part.value, vars);
    missing.push(...name.missing, ...value.missing);
    return { ...part, name: name.value, value: value.value };
  });

  return { text: JSON.stringify(resolved), missing: dedup(missing) };
}

/**
 * `binary` 模式：文件描述原样带出去，执行层据 `path`（或旧版内联的 `base64`）取字节。文件
 * 描述读不出来（内容不是那份 JSON）时没有 body：发一个空 body 好过发一段被改写过的文本。
 *
 * **原样透传**，与 Rust `body::resolve_binary_body` 同一条：重新序列化会改变键序与空白，
 * 同一份内容在两侧落出不同的 body。唯一的例外是描述里带落单代理项——那种文本 serde_json
 * 解析不了，原样发出去只会在执行层报错，故先把它归一再序列化。
 */
function resolveBinaryBody(content: string): ResolvedBody {
  const file = parseBodyFile(content);
  if (!file) return emptyBody();
  // 落单的代理项（转义形态 `\ud800` 或原文里的那个码元）`JSON.parse` 都接受，
  // serde_json 整份拒绝，那时请求执行到一半才失败。`parseBodyFile` 已把字段归一，
  // 故描述里有落单代理项时改发归一后的那一份；普通描述照旧原样透传。
  if (!hasLoneSurrogate(content)) return { text: content, missing: [] };
  return { text: JSON.stringify(file), missing: [] };
}

/**
 * 描述文本里的 `name` / `contentType` / `path` 有没有落单的代理项。调用方已确认这份文本
 * 能解析成文件描述，故这里直接再解析一次，不重复做形状校验。
 */
function hasLoneSurrogate(content: string): boolean {
  const parsed = JSON.parse(content) as Record<string, unknown>;
  return [parsed.name, parsed.contentType, parsed.path].some(
    (value) => typeof value === 'string' && /\p{Surrogate}/u.test(value),
  );
}

// -------------------------------------------------------------------------
// 解析：form 的行
// -------------------------------------------------------------------------

/**
 * `form` 模式的内容 → 行。内容是行数组的 JSON 文本。**解析不出来时给空数组**，不报错：这是
 * 一个纯函数，两条发送路径在这一点上必须同形。
 *
 * 任一行的字段类型不对就整份作废，与 multipart 分片的规则一致：逐行各自取值会让同一个畸形
 * 输入在两侧得到不同的正文。
 *
 * **内容不是行数组时按 urlencoded 串读取**（Postman 导入器写的就是这个形状）。那份内容不能
 * 当成空表单——那等于把用户已经写好的字段丢掉。
 */
export function parseFormFields(content: string): FormField[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(content);
  } catch {
    return parseLegacyFormFields(content);
  }
  if (!Array.isArray(parsed)) return parseLegacyFormFields(content);

  const fields: FormField[] = [];
  for (const raw of parsed) {
    if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return [];
    const r = raw as Record<string, unknown>;

    const key = r.key === undefined ? '' : str(r.key);
    const value = r.value === undefined ? '' : str(r.value);
    if (key === null || value === null) return [];

    // `enabled` 缺省为真：一份没写 `enabled` 的行就是一行要发的表单字段。
    const enabled = r.enabled === undefined || r.enabled === null ? true : bool(r.enabled);
    if (enabled === null) return [];

    // `description` 是 `Option`：缺省与 `null` 都是「没有说明」，类型不对才整份作废。
    let description: string | undefined;
    if (r.description !== undefined && r.description !== null) {
      const d = str(r.description);
      if (d === null) return [];
      description = d;
    }

    fields.push(
      description === undefined ? { key, value, enabled } : { key, value, enabled, description },
    );
  }
  return fields;
}

/**
 * urlencoded 串形态的 `form` 内容 → 行（Postman 导入器写的就是这个形状）。
 *
 * 按 `&` 分行，每行按**第一个** `=` 分成键与值。值不做百分号解码：那份内容里存的是用户写下的
 * 原文，解码会把值里的 `%` 变成别的字符。
 */
function parseLegacyFormFields(content: string): FormField[] {
  if (!content) return [];
  return content
    .split('&')
    .filter((pair) => pair !== '')
    .map((pair) => {
      const eq = pair.indexOf('=');
      if (eq === -1) return { key: pair, value: '', enabled: true };
      return { key: pair.slice(0, eq), value: pair.slice(eq + 1), enabled: true };
    });
}

/** 行 → 行数组的 JSON 文本。 */
export function serializeFormFields(fields: FormField[]): string {
  return JSON.stringify(fields);
}

// -------------------------------------------------------------------------
// 解析：multipart 的分片
// -------------------------------------------------------------------------

/**
 * 文件分片还是文本分片。判据与 Rust `multipart::is_file_part` 同一条：有非空 `path`，或声明了
 * 字节数（浏览器上传，`size` 在），或内联了旧版 base64 字节。**空串路径不算**——那是「切到
 * 文件但还没选」，线上按文本分片发。
 */
export function isFilePart(part: MultipartPart): boolean {
  return (part.path ?? '') !== '' || part.size !== undefined || part.base64 !== undefined;
}

/**
 * `multipart` 模式的内容 → 分片。**解析不出来时给空数组**，不报错——与 Rust 侧
 * `core::body::parse_multipart_parts` 同一条规则。
 *
 * 任一分片的字段类型不对就整份作废，与 serde 反序列化失败后丢弃整份一致。
 */
export function parseMultipartParts(content: string): MultipartPart[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(content);
  } catch {
    return [];
  }
  if (!Array.isArray(parsed)) return [];

  const parts: MultipartPart[] = [];
  for (const raw of parsed) {
    if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return [];
    const r = raw as Record<string, unknown>;

    const name = r.name === undefined ? '' : str(r.name);
    const value = r.value === undefined ? '' : str(r.value);
    if (name === null || value === null) return [];

    // `enabled` 缺省为真：一份没写 `enabled` 的分片就是一份要发的分片。
    const enabled = r.enabled === undefined || r.enabled === null ? true : bool(r.enabled);
    if (enabled === null) return [];

    const part: MultipartPart = { name, value, enabled };
    const filename = optStr(r.filename);
    if (filename === null) return [];
    if (filename !== undefined) part.filename = filename;
    const contentType = optStr(r.contentType);
    if (contentType === null) return [];
    if (contentType !== undefined) part.contentType = contentType;
    const path = optStr(r.path);
    if (path === null) return [];
    if (path !== undefined) part.path = path;
    // 字节数只在浏览器上传形态里有：服务端据它写 `Content-Length`（通道里没有长度可量）。
    // 与非文件分片无关，故缺席时什么都不写。
    const size = r.size === undefined || r.size === null ? undefined : uint(r.size);
    if (size === null) return [];
    if (size !== undefined) part.size = size;
    // 旧版本内联的文件字节。类型不对与其余字段同一条规则：整份作废。
    const base64 = optStr(r.base64);
    if (base64 === null) return [];
    if (base64 !== undefined) part.base64 = base64;
    const description = optStr(r.description);
    if (description === null) return [];
    if (description !== undefined) part.description = description;
    parts.push(part);
  }
  return parts;
}

// -------------------------------------------------------------------------
// 解析：binary 的文件
// -------------------------------------------------------------------------

/**
 * `binary` 模式的内容 → 文件描述。读不出来时给 `null`：那个内容不是文件描述，就没有文件。
 *
 * 名字、Content-Type 与路径都归一成良构字符串：它们会进线上 JSON，落单代理项在那里没有
 * 对应的字节。
 */
export function parseBodyFile(content: string): BodyFile | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(content);
  } catch {
    return null;
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return null;
  const r = parsed as Record<string, unknown>;

  const name = r.name === undefined ? '' : str(r.name);
  if (name === null) return null;
  const contentType = r.contentType === undefined ? '' : str(r.contentType);
  if (contentType === null) return null;
  const path = r.path === undefined ? '' : str(r.path);
  if (path === null) return null;
  // 字节数是非负整数：`-1` 与 `1.5` 都不是「文件有多少字节」。
  const size = r.size === undefined ? 0 : uint(r.size);
  if (size === null) return null;
  // 旧版本内联的文件字节。缺省与 `null` 都是「没有内联字节」，类型不对才算读不出来。
  const base64 = optStr(r.base64);
  if (base64 === null) return null;

  const file: BodyFile = {
    name: wellFormed(name),
    size,
    contentType: wellFormed(contentType),
    path: wellFormed(path),
  };
  if (base64 !== undefined) file.base64 = base64;
  return file;
}

/**
 * `binary` 模式请求体的 Content-Type：文件自己的 MIME 类型，缺省 `application/octet-stream`。
 * 读不出文件描述时给缺省值：没有文件也就没有类型，而 `application/octet-stream` 是任何服务端
 * 都能收下的形态。
 */
export function binaryContentType(content: string): string {
  const file = parseBodyFile(content);
  if (!file || !file.contentType) return 'application/octet-stream';
  return file.contentType;
}

// -------------------------------------------------------------------------
// 内部
// -------------------------------------------------------------------------

/** 去重并保持首次出现的次序。 */
function dedup(names: string[]): string[] {
  const seen = new Set<string>();
  return names.filter((name) => {
    if (seen.has(name)) return false;
    seen.add(name);
    return true;
  });
}

/** 字符串或 `null`（`null` 表示类型不对）。 */
function str(v: unknown): string | null {
  return typeof v === 'string' ? v : null;
}

/** 布尔值或 `null`（`null` 表示类型不对）。 */
function bool(v: unknown): boolean | null {
  return typeof v === 'boolean' ? v : null;
}

/** 非负整数或 `null`（`null` 表示类型不对）。 */
function uint(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isInteger(v) || v < 0) return null;
  return v;
}

/** 可选字符串字段：缺省与 `null` 都给 `undefined`，类型不对给 `null`（调用方据此整份作废）。 */
function optStr(v: unknown): string | undefined | null {
  if (v === undefined || v === null) return undefined;
  return typeof v === 'string' ? v : null;
}
