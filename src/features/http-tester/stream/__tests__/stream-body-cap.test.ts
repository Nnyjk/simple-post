/**
 * SSE 正文累积的上限。
 *
 * 流是长时间的：一条不停的心跳或大响应曾经整段留在内存里，只到结束时才量一次 256 KiB。
 * 这里钉住累积时就封顶的三件事：上限内照拼、超限即置 truncated、到过上限后不再增长。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import { appendCappedText, resolveBodyLimitKb, type CappedText } from '../stream-sessions';

const EMPTY: CappedText = { text: '', bytes: 0, truncated: false };

function appendAll(chunks: string[], maxBytes: number): CappedText {
  return chunks.reduce((acc, chunk) => appendCappedText(acc, chunk, maxBytes), EMPTY);
}

describe('appendCappedText', () => {
  it('上限内按到达顺序拼接，并累计 UTF-8 字节数', () => {
    const result = appendAll(['data: ', '{"a":1}', '\n\n'], 32);
    assert.equal(result.text, 'data: {"a":1}\n\n');
    assert.equal(result.bytes, Buffer.byteLength(result.text, 'utf8'));
    assert.equal(result.truncated, false);
  });

  it('越过上限的部分不拼接，置 truncated', () => {
    const result = appendAll(['abc', 'def'], 5);
    assert.equal(result.text, 'abcde');
    assert.equal(result.bytes, 5);
    assert.equal(result.truncated, true);
  });

  it('到过上限后后续 chunk 不再增长，也保持 truncated', () => {
    const once = appendCappedText(appendAll(['abcde'], 5), 'ghij', 5);
    const twice = appendCappedText(once, 'kl', 5);
    assert.equal(twice.text, 'abcde');
    assert.equal(twice.bytes, 5);
    assert.equal(twice.truncated, true);
  });

  it('在多字节字符中间封顶时不留下半个代理对', () => {
    // 每个 emoji 4 字节，'a' 之后只剩 4 字节，'b' 放不下。
    const result = appendAll(['a', '😀b'], 5);
    assert.equal(result.text, 'a😀');
    assert.equal(result.bytes, 5);
    assert.equal(result.truncated, true);
  });

  it('放不下下一个 code point 时不再塞入剩余字节', () => {
    const result = appendAll(['a'], 3);
    const after = appendCappedText(result, '😀', 3);
    assert.equal(after.text, 'a');
    assert.equal(after.bytes, 1);
    assert.equal(after.truncated, true);
  });

  it('上限为 0 时任何非空 chunk 都只置 truncated', () => {
    const result = appendCappedText(EMPTY, 'x', 0);
    assert.equal(result.text, '');
    assert.equal(result.truncated, true);
  });

  it('空 chunk 原样返回，不新建对象', () => {
    const prev = appendAll(['abc'], 10);
    assert.equal(appendCappedText(prev, '', 10), prev);
  });
});

describe('resolveBodyLimitKb', () => {
  it('0 按服务端缺省的 5120 KB 处理，正文不会被立即截空', () => {
    assert.equal(resolveBodyLimitKb(0), 5_120);
    const result = appendAll(['data: x\n\n'], resolveBodyLimitKb(0) * 1024);
    assert.equal(result.text, 'data: x\n\n');
    assert.equal(result.truncated, false);
  });

  it('正数原样返回，缺失时用缺省值', () => {
    assert.equal(resolveBodyLimitKb(1_024), 1_024);
    assert.equal(resolveBodyLimitKb(undefined), 5_120);
  });
});
