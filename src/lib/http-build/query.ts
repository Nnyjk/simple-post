import type { KeyValue } from '@/types/domain';
import { resolveVarsWithMissing } from '../url';
import { percentEncode } from '../percent-encode';
import type { MissingTracker } from './pool';

/**
 * 把已编码的 `k=v` 片段插在 **fragment 之前**：`https://h/p#top` + `q=x` 得到
 * `https://h/p?q=x#top`。
 *
 * 直接判「URL 里有 `?` 就拼 `&`」会把参数追加到 `#` 之后——那一段是 fragment，浏览器与
 * HTTP 客户端都不会发给服务端，请求里等于没有这些参数。
 */
export function insertQueryParts(url: string, parts: readonly string[]): string {
  if (parts.length === 0) return url;
  const hash = url.indexOf('#');
  const head = hash < 0 ? url : url.slice(0, hash);
  const fragment = hash < 0 ? '' : url.slice(hash);
  return `${head}${head.includes('?') ? '&' : '?'}${parts.join('&')}${fragment}`;
}

/**
 * 把启用的非空参数拼成 `?k=v&...` 查询串。
 *
 * 参数值与其他字段一样是模板：`{{userId}}` 在编码前对当前环境解析。与 Rust 的 `resolve_endpoint`
 * 一致，只替换**值**、`key` 原样透传——后端不解析 key 里的变量，这里若解析，cURL 预览与真实发送
 * 就会不一致。
 *
 * 未启用的参数在替换前就跳过：它不会发出，其中的变量不算这次请求的问题。
 */
export function appendQueryString(
  url: string,
  params: readonly KeyValue[],
  pool: Record<string, string>,
  missing: MissingTracker,
): string {
  const parts: string[] = [];
  for (const p of params) {
    if (!p.enabled) continue;
    // `appendQueryString` 跳过空 key 的参数，其中的变量也不计入 `missing`：它不会发出，报出来是
    // 误报。判 key 排在解析值之前，与 Rust 的 `variable_fill::resolve_endpoint` 同序。
    if (!p.key) continue;
    const value = resolveVarsWithMissing(p.value, pool);
    missing.add(value.missing);
    // 空值判断跑在*解析后*的值上：解析为 "" 的变量与手输的空值同样丢掉该参数
    if (value.value === '') continue; // 规范：忽略空 key / 空 value
    // 空格编码成 `%20`（与 JS 的 `encodeURIComponent` 同字符集，不是 form 编码的 `+`）
    parts.push(`${percentEncode(p.key)}=${percentEncode(value.value)}`);
  }
  return insertQueryParts(url, parts);
}
