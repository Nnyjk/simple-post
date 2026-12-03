/**
 * 浏览器选中的文件字节：`<input type=file>` 只给 `File`，给不出任何路径。
 *
 * 桌面形态的文件分片只有路径，执行层按路径现读；浏览器形态把这些字节放进
 * `multipart/form-data` 随发送请求一起送上去（服务端 `/api/http/send-upload` 一族边收边
 * 转发，不落盘）。这里是那个「暂存」：选文件时登记 `File`，发送时按请求体里文件分片的顺序
 * 取出来。
 *
 * 不进 store、不进 `localStorage`：`File` 是活句柄，序列化没有意义。刷新页面后重新选一次。
 */
import { isFilePart, parseBodyFile, parseMultipartParts } from './body';
import type { BodyMode } from '@/types/domain';

/** 已选文件：键是「文件名 + 字节数」。同名同大小视为同一份内容，后选的覆盖先选的。 */
const stash = new Map<string, File>();

const keyOf = (name: string, size: number): string => `${name}\u0000${size}`;

/** 登记一个选中的文件。 */
export function rememberUpload(file: File): void {
  stash.set(keyOf(file.name, file.size), file);
}

/** 发送成功后释放一个文件的字节：再发同一个文件要重新选，否则暂存会一直带着活句柄。 */
export function forgetUpload(file: File): void {
  // 同名同大小的另一份文件可能在上传期间顶掉了这一格：只删仍是自己那一份的条目。
  const key = keyOf(file.name, file.size);
  if (stash.get(key) === file) stash.delete(key);
}

function fileFor(name: string, size: number): File {
  const file = stash.get(keyOf(name, size));
  if (!file) {
    throw new Error(`浏览器没有「${name}」的字节：它不在这次会话里选过的文件中，请重新选择文件`);
  }
  return file;
}

/**
 * 这个请求体里要随请求上传的文件，按请求体里出现的顺序。
 *
 * **只有「没有路径、没有内联字节、声明了字节数」的分片才是上传帧**：那种字节由浏览器随
 * 发送请求送上来。有非空 `path` 的分片按路径读盘（桌面形态，或路径在服务端机器上真能读到）；
 * 带旧版内联 `base64` 的分片由执行层解码（声明了 `size` 也一样，执行层先看 `base64`），
 * 两者都不占上传帧。
 */
export function uploadFiles(mode: BodyMode, body: string | null): File[] {
  const text = body ?? '';
  if (mode === 'multipart') {
    const files: File[] = [];
    for (const part of parseMultipartParts(text)) {
      if (part.enabled === false || !isFilePart(part)) continue;
      // 读盘与内联字节都不占上传帧，只有「无路径 + 无内联字节 + 声明了字节数」才是浏览器上传。
      // 同一行既有 `size` 又有 `base64` 时执行层发内联字节，这里也照同一个顺序判。
      if ((part.path ?? '') !== '' || part.base64 !== undefined || part.size === undefined)
        continue;
      files.push(fileFor(part.filename ?? '', part.size));
    }
    return files;
  }
  if (mode === 'binary') {
    const file = parseBodyFile(text);
    // 浏览器选中的零字节文件也是上传：`size === 0` 说明它没有内容，不是「没有文件」。
    // 没有文件描述、带路径（执行层读盘）、或带旧版内联 base64（执行层解码）时才不算。
    if (!file || file.path !== '' || file.name === '' || file.base64 !== undefined) return [];
    return [fileFor(file.name, file.size)];
  }
  return [];
}

/**
 * 发送信封 + 文件字节的请求体。
 *
 * 第一个分片恒为 `request`（JSON 信封），其余按顺序是各文件内容。服务端只认顺序，不认名字；
 * 名字仍写成文件名，抓包时对得上前端。
 */
export function uploadForm(envelope: unknown, files: File[]): FormData {
  const form = new FormData();
  form.append('request', new Blob([JSON.stringify(envelope)], { type: 'application/json' }));
  for (const file of files) form.append(file.name, file);
  return form;
}
