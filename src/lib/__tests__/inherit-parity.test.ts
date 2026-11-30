/**
 * Header / 鉴权继承链的共享样本：与 Rust 侧
 * `crates/simple-post-core/src/inherit/parity_test.rs` 读同一份 `fixtures/inheritance-parity.json`。
 *
 * 样本只钉线上生效的两份结果（`effectiveHeaders` / `effectiveAuth`）；某一层界面上的勾选
 * 状态由参数判断，不在样本里。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { effectiveAuth, effectiveHeaders, type DefaultsNode } from '../inherit';
import type { AuthConfig, KeyValue } from '../../types/domain';

interface Case {
  name: string;
  chain: DefaultsNode[];
  expected: { headers: [string, string][]; auth: AuthConfig };
}

interface Fixture {
  $comment: string;
  cases: Case[];
}

const FIXTURE: Fixture = JSON.parse(
  readFileSync(new URL('../../../fixtures/inheritance-parity.json', import.meta.url), 'utf8'),
);

describe('前端的继承合并规则与 Rust 的 effective_headers / effective_auth 一致', () => {
  it('样本里至少有一个用例', () => {
    assert.ok(FIXTURE.cases.length > 0, '样本里必须有用例，否则这条测试是空的');
  });

  for (const c of FIXTURE.cases) {
    it(`${c.name}：Header 列表`, () => {
      const got = effectiveHeaders(c.chain).map((kv: KeyValue) => [kv.key, kv.value]);
      assert.deepEqual(got, c.expected.headers);
    });
    it(`${c.name}：鉴权`, () => {
      assert.deepEqual(effectiveAuth(c.chain), c.expected.auth);
    });
  }
});
