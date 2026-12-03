/** 浏览器上传的暂存与请求体：文件怎么配对、按什么顺序上去、信封在哪一格。 */
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { forgetUpload, uploadFiles, uploadForm, rememberUpload } from '../web-uploads';

function file(name: string, bytes: string): File {
  return new File([bytes], name, { type: 'application/octet-stream' });
}

function parts(list: unknown[]): string {
  return JSON.stringify(list);
}

describe('uploadFiles', () => {
  it('按分片顺序取出文件；有路径的分片不算（字节由执行层读盘）', () => {
    const first = file('a.txt', 'AAAAA');
    const second = file('b.bin', 'BBBB');
    rememberUpload(first);
    rememberUpload(second);

    const body = parts([
      { name: 'note', value: 'hello', enabled: true },
      { name: 'one', value: '', enabled: true, filename: 'a.txt', size: 5 },
      { name: 'disk', value: '', enabled: true, filename: 'c.txt', path: 'C:\\tmp\\c.txt' },
      { name: 'two', value: '', enabled: true, filename: 'b.bin', size: 4 },
      { name: 'off', value: '', enabled: false, filename: 'a.txt', size: 5 },
    ]);

    assert.deepEqual(uploadFiles('multipart', body), [first, second]);
  });

  it('没暂存过字节就说清是哪个文件，而不是发一个空文件', () => {
    const body = parts([{ name: 'x', value: '', enabled: true, filename: 'gone.bin', size: 3 }]);
    assert.throws(() => uploadFiles('multipart', body), /gone\.bin/);
  });

  it('旧格式内联 base64 的分片不占上传帧（字节由执行层解码）', () => {
    const body = parts([
      { name: 'legacy', value: '', enabled: true, filename: 'a.bin', base64: 'AAEC' },
      { name: 't', value: 'v', enabled: true },
    ]);
    assert.deepEqual(uploadFiles('multipart', body), []);
  });

  it('同一行既有内联字节又带声明的 size 时仍不占上传帧', () => {
    // 执行层先看 `base64`，这条帧要了也没人读，还会因为没暂存过而抛错。
    const body = parts([
      { name: 'legacy', value: '', enabled: true, filename: 'a.bin', size: 3, base64: 'AAEC' },
    ]);
    assert.deepEqual(uploadFiles('multipart', body), []);
  });

  it('binary 模式：内联 base64 的文件不上传（字节由执行层解码）', () => {
    const described = JSON.stringify({
      name: 'a.bin',
      size: 3,
      contentType: '',
      path: '',
      base64: 'AAEC',
    });
    assert.deepEqual(uploadFiles('binary', described), []);
  });

  it('binary 模式：没有路径、字节数非零才上传', () => {
    const blob = file('blob.bin', 'DATA!');
    rememberUpload(blob);

    const described = JSON.stringify({ name: 'blob.bin', size: 5, contentType: '', path: '' });
    assert.deepEqual(uploadFiles('binary', described), [blob]);

    const onDisk = JSON.stringify({ name: 'blob.bin', size: 5, contentType: '', path: '/tmp/a' });
    assert.deepEqual(uploadFiles('binary', onDisk), []);
  });

  it('文本模式没有文件', () => {
    assert.deepEqual(uploadFiles('json', '{"a":1}'), []);
    assert.deepEqual(uploadFiles('multipart', null), []);
  });
});

describe('发送成功后释放字节', () => {
  const described = JSON.stringify({ name: 'sent.bin', size: 5, contentType: '', path: '' });

  it('发送成功后暂存里没有该文件，重发要重新选', () => {
    const sent = file('sent.bin', 'DATA!');
    rememberUpload(sent);
    assert.deepEqual(uploadFiles('binary', described), [sent]);

    forgetUpload(sent);

    assert.throws(() => uploadFiles('binary', described), /sent\.bin/);
  });

  it('同名同大小的新文件顶掉旧条目后，旧文件收尾不会把它一并删掉', () => {
    const sameDesc = JSON.stringify({ name: 'same.bin', size: 5, contentType: '', path: '' });
    const first = file('same.bin', 'AAAAA');
    const second = file('same.bin', 'BBBBB');
    rememberUpload(first);
    // 上传期间用户又选了一份同名同大小的文件：暂存换成了新的那份。
    rememberUpload(second);
    assert.deepEqual(uploadFiles('binary', sameDesc), [second]);

    // 旧文件那次发送到此才成功收尾。
    forgetUpload(first);

    assert.deepEqual(uploadFiles('binary', sameDesc), [second], '新的那份还在暂存里');
  });

  it('发送失败时保留字节，原样重试仍取得到', () => {
    const kept = file('kept.bin', 'DATA!');
    rememberUpload(kept);
    const body = JSON.stringify({ name: 'kept.bin', size: 5, contentType: '', path: '' });

    assert.deepEqual(uploadFiles('binary', body), [kept]);
    // 失败路径不调 `forgetUpload`：第二次发送仍能拿到同一份字节。
    assert.deepEqual(uploadFiles('binary', body), [kept]);
  });
});

describe('uploadForm', () => {
  it('第一个分片是 request 信封，其余按顺序是文件', async () => {
    const envelope = { method: 'POST', url: 'http://x/y' };
    const form = uploadForm(envelope, [file('a.txt', 'AAAAA'), file('b.bin', 'BBBB')]);

    const request = form.get('request');
    assert.ok(request instanceof Blob);
    assert.equal(await request.text(), JSON.stringify(envelope));

    assert.deepEqual(
      [...form.keys()],
      ['request', 'a.txt', 'b.bin'],
      '服务端按顺序认文件，名字只用于抓包时对照',
    );
  });
});
