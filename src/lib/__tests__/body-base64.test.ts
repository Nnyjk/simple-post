/**
 * 旧版本内联在请求体 JSON 里的文件字节（base64）：解析、序列化往返，以及 `binary` 的原样
 * 透传。两侧规则同一条（Rust 侧见 `crates/simple-post-core/src/body_test.rs` 与
 * `multipart_test.rs` 里的同名用例），故这里钉的是本侧那一半。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import { isFilePart, parseBodyFile, parseMultipartParts, resolveBody } from '../body';

describe('parseMultipartParts 与内联字节', () => {
  it('读得出 base64，且在序列化顺序里紧跟 size、排在 description 之前', () => {
    const parts = parseMultipartParts(
      JSON.stringify([
        {
          name: 'f',
          value: '',
          enabled: true,
          filename: 'a.bin',
          contentType: 'image/png',
          path: '',
          size: 3,
          base64: 'AAEC',
          description: '旧格式',
        },
      ]),
    );
    assert.deepEqual(parts, [
      {
        name: 'f',
        value: '',
        enabled: true,
        filename: 'a.bin',
        contentType: 'image/png',
        path: '',
        size: 3,
        base64: 'AAEC',
        description: '旧格式',
      },
    ]);
    assert.equal(
      JSON.stringify(parts),
      '[{"name":"f","value":"","enabled":true,"filename":"a.bin","contentType":"image/png","path":"","size":3,"base64":"AAEC","description":"旧格式"}]',
    );
  });

  it('没写 base64 时不写这个键', () => {
    const parts = parseMultipartParts('[{"name":"t","value":"v"}]');
    assert.equal(JSON.stringify(parts), '[{"name":"t","value":"v","enabled":true}]');
  });

  it('base64 类型不对时整份作废', () => {
    assert.deepEqual(
      parseMultipartParts('[{"name":"t","value":"v"},{"name":"f","base64":123}]'),
      [],
    );
  });

  it('有 base64 的分片就是文件分片，即使没有 path 与 size', () => {
    assert.equal(isFilePart({ name: 'f', value: '', enabled: true, base64: 'AAEC' }), true);
    assert.equal(isFilePart({ name: 't', value: '', enabled: true }), false);
  });
});

describe('parseBodyFile 与内联字节', () => {
  it('读得出 base64', () => {
    const file = parseBodyFile(
      '{"name":"a.bin","size":3,"contentType":"application/octet-stream","path":"","base64":"AAEC"}',
    );
    assert.deepEqual(file, {
      name: 'a.bin',
      size: 3,
      contentType: 'application/octet-stream',
      path: '',
      base64: 'AAEC',
    });
  });

  it('缺省与 null 都不写这个键，类型不对则读不出来', () => {
    assert.equal(
      'base64' in
        (parseBodyFile('{"name":"a.bin","size":3,"contentType":"","path":"/tmp/a"}') ?? {}),
      false,
    );
    assert.equal(
      'base64' in (parseBodyFile('{"name":"a.bin","size":3,"path":"","base64":null}') ?? {}),
      false,
    );
    assert.equal(parseBodyFile('{"name":"a.bin","size":3,"path":"","base64":[]}'), null);
  });
});

describe('resolveBody', () => {
  it('multipart：内联字节的分片不做模板替换，往返后 base64 仍在', () => {
    const content =
      '[{"name":"{{t}}","value":"{{t}}","contentType":"application/octet-stream","base64":"AAEC"}]';
    const resolved = resolveBody({ mode: 'multipart', content }, { t: 'x' });
    assert.equal(
      resolved.text,
      '[{"name":"{{t}}","value":"{{t}}","enabled":true,"contentType":"application/octet-stream","base64":"AAEC"}]',
    );
    assert.deepEqual(resolved.missing, []);
  });

  it('binary：文件描述原样透传，键序与空白都不改', () => {
    // 键序与 `JSON.stringify` 的产物不同，也带空格：重新序列化会让两侧落出不同的 body。
    const content =
      '{ "path": "", "base64": "AAEC", "name": "a.bin", "size": 3, "contentType": "" }';
    const resolved = resolveBody({ mode: 'binary', content }, {});
    assert.equal(resolved.text, content);
  });

  it('binary：读不出文件描述时没有 body', () => {
    assert.equal(resolveBody({ mode: 'binary', content: 'not json' }, {}).text, null);
  });
});
