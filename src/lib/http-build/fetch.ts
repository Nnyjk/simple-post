import { fromBuildInput, prepareRequest } from './prepare';
import type { BuildInput, BuiltFetch } from './types';

/**
 * 构造 `fetch(url, init)` 参数对。纯函数，无 I/O、无状态；`signal` 与 `redirect` 由调用方叠加。
 *
 * `prepareRequest` 之上的薄适配器。header 在这里收回 `Record`（`fetch` 的自然形状），代价是重名
 * header 只留最后一个值——该入口的既有局限，也是保留 tuple 形态的 `sendPreparedRequest` 走后台
 * 传输的原因。
 *
 * **产物可以直接交给执行层，不能直接递给 `fetch`。** `multipart` 与 `binary` 的 body 是给
 * 执行层的描述（分片数组 / 文件引用），字节由执行层按 `path` 现读，或由浏览器上传帧提供；
 * `sendRequest` 正是把这份描述连同 `bodyMode` 交给后端。直接 `fetch(url, init)` 只对无文件的请求成立：那份描述不是
 * 它认得的载荷。
 */
export function buildFetchInit(input: BuildInput): BuiltFetch {
  const prepared = prepareRequest(fromBuildInput(input));

  const headersRecord: Record<string, string> = {};
  for (const [k, v] of prepared.headers) headersRecord[k] = v;

  const init: Omit<RequestInit, 'headers'> & { headers: Record<string, string> } = {
    method: input.method,
    headers: headersRecord,
  };
  if (prepared.body !== null) init.body = prepared.body;

  return {
    url: prepared.url,
    init,
    bodyForLog: prepared.body ?? '',
  };
}
