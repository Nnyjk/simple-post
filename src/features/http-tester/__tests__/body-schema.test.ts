/**
 * 请求体的两份内容：`content` 是载荷，`schema` 是文档里的参数定义。
 *
 * 两者都是 JSON 对象，形状接近，于是「写接口定义」与「调试一次请求」很容易写反。
 * 这里钉住三件事：
 *
 *   1. 载荷与定义分开存放，且定义**不上线** —— schema 只进文档，不进请求。
 *   2. 定义能跟着保存走 —— 写进草稿的 schema 落库时不能被丢掉。
 *   3. 界面上的 body 编辑器确实有一块给定义 —— 否则它只能由 MCP 侧写入，
 *      用户看得见却改不了，那与「没有」对用户是同一件事。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { prepareRequest } from '@/lib/http-build';
import { draftToPatch } from '@/stores/slices/crud-helpers';
import type { RequestBody } from '@/types/domain';

const SCHEMA = '{"type":"object","properties":{"id":{"type":"string"}}}';

describe('请求体：载荷与定义分开', () => {
  it('定义不上线：发出去的 body 只有载荷', () => {
    const body: RequestBody = { mode: 'json', content: '{"id":"a1"}', schema: SCHEMA };

    const prepared = prepareRequest({
      method: 'POST',
      urlPath: '/users',
      baseUrl: '',
      params: [],
      headers: [],
      body,
      auth: { kind: 'none' },
    });

    assert.equal(prepared.body, '{"id":"a1"}');
    assert.ok(!String(prepared.body).includes('properties'), '请求体里不该出现 schema 的内容');
  });

  it('定义跟着保存走：草稿里的 schema 落进补丁', () => {
    const body: RequestBody = { mode: 'json', content: '{"id":"a1"}', schema: SCHEMA };

    const patch = draftToPatch({ body });

    assert.equal(patch.body?.schema, SCHEMA, '保存时不能把定义丢掉');
    assert.equal(patch.body?.content, '{"id":"a1"}');
  });
});

describe('请求体：界面上的定义编辑器', () => {
  // 没有 DOM 渲染测试设施，故读源码确认「定义有地方可改、有地方可看」这两件事仍然成立。
  // 断言的是**接线**（编辑器读 `schema`、写回时只改这一段、文档页只读），不是文案。
  //
  // 编辑入口在工作模式的 `Docs` 页签（与 Markdown 文档同页）；文档模式那一页读同一份
  // 定义但并不写它 —— 那一面没有保存按钮，能改存不下去比不能改更糟。
  const read = (rel: string) => readFileSync(resolve(process.cwd(), rel), 'utf8');
  const panels = read('src/features/http-tester/RequestTabPanels.tsx');
  const docsPage = read('src/features/http-tester/EndpointDocs.tsx');
  const section = read('src/features/http-tester/SchemaSection.tsx');
  const bodyEditor = read('src/features/http-tester/BodyEditor.tsx');

  it('工作模式的 Docs 页签渲染定义区', () => {
    assert.ok(
      panels.includes('<SchemaSection'),
      '定义区必须挂在一个可编辑的页上，否则它只是存着，用户看得见也改不了',
    );
  });

  it('文档页只读地渲染同一份定义', () => {
    assert.ok(docsPage.includes('<SchemaSection'), '文档页要能看见这份定义');
    assert.ok(/<SchemaSection[\s\S]{0,120}readOnly/.test(docsPage), '文档页没有保存入口，故只能读');
    assert.ok(!docsPage.includes('onSchemaChange'), '文档页不该有写回路径');
  });

  it('载荷页不再渲染定义区', () => {
    assert.ok(
      !bodyEditor.includes('SchemaSection'),
      '定义区不该回到载荷页：工作模式那一栏只画这一次要发的载荷',
    );
  });

  it('编辑器读写的是 body 上的 schema', () => {
    assert.ok(
      /value=\{\s*body\.schema \?\?/.test(panels),
      '编辑入口必须读 body.schema，否则那份定义没有地方可改',
    );
    assert.ok(/\{\s*\.\.\.body,\s*schema:/.test(panels), '改定义不能顺手清掉载荷');
  });

  it('清空定义时写 undefined，不留一份空串', () => {
    // 空串会被存成 `Some("")`，导出 OpenAPI 时它就是一份「解析不了的 schema」，
    // 于是每次导出都报一条没意义的诊断。
    assert.ok(
      /schema:\s*schema\s*\|\|\s*undefined/.test(panels),
      '清空定义要让它真的没有，而不是留一份空串',
    );
  });

  it('定义区有自己的视图开关，两块内容不会糊在一起', () => {
    assert.ok(
      section.includes('body-schema-toggle'),
      '定义区需要一个明确的标题行，界面才分得清哪块是载荷、哪块是定义',
    );
  });
});
