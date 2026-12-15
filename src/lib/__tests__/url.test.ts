/**
 * URL 解析测试 —— `src/lib/url.ts`。
 *
 * 被测行为是地址解析的两档：端点自己的 `baseUrlOverride`，与环境里「环境 × 模块」那一格。
 * `baseUrlOverride` 是三态，只有该键*存在*才选中自定义这一档：
 *
 *   null / undefined → 读模块那一格
 *   ''               → 自定义但不加前缀：URL 字段就是完整地址
 *   'https://host'   → 自定义且带显式主机前缀
 *
 * 中间那档是本文件存在的理由：解析器一旦要求 override *非空*，选自定义写入的
 * `''` 在下一次渲染就会被读回成「没有 override」，选择器弹回跟随模块，那一行看起来
 * 就像什么都没做。Rust 侧（`resolve_base_url`）有同样的收敛，两者必须一致，
 * 否则 cURL 预览与真正发出的请求对 URL 的说法不同。
 *
 * 后一半钉住值层：地址是 `env.moduleBaseUrls[moduleId]`，格子之间没有回退。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  applyRewrites,
  collapseUrlSlashes,
  findShadowedRuleIndices,
  joinBaseUrl,
  normalizeRewriteFrom,
  resolveEndpointBaseUrl,
  resolveVars,
  resolveVarsWithMissing,
  validateRewriteRules,
} from '../url';
import type { EndpointDetail, Environment } from '@/types/domain';

/**
 * 一个环境，每个模块一个格子。`mod_a` 与 `mod_b` 刻意指向两个不同主机——这正是
 * 按模块建键的 map 存在的理由。
 */
const ENV = {
  name: 'dev',
  variables: {},
  moduleBaseUrls: {
    mod_a: { url: 'https://a-data.example.com' },
    mod_b: { url: 'https://b-data.example.com' },
    mod_c: {
      url: 'http://svc.internal:8080/api/a',
      rewrites: [{ from: '/api/air', to: '/api/project-a/air' }],
    },
  },
} as unknown as Environment;

function endpoint(over: Partial<EndpointDetail> = {}): EndpointDetail {
  return {
    baseUrlOverride: null,
    ...over,
  } as unknown as EndpointDetail;
}

describe('resolveEndpointBaseUrl — 自定义 is selected by presence, not truthiness', () => {
  it('reads the module’s own cell when the override is null', () => {
    const r = resolveEndpointBaseUrl(endpoint(), ENV, 'mod_a');
    assert.equal(r.baseUrl, 'https://a-data.example.com');
    assert.equal(r.source, 'module');
    assert.deepEqual(r.rewrites, []);
  });

  it('treats an empty override as 自定义 with no prefix', () => {
    const r = resolveEndpointBaseUrl(endpoint({ baseUrlOverride: '' }), ENV, 'mod_a');
    assert.equal(r.source, 'override');
    // 要点就在这里：`resolveEndpointBaseUrl` 不得回落到模块那一格。
    assert.equal(r.baseUrl, '');
    assert.deepEqual(r.rewrites, []);
  });

  it('keeps a legacy host override working as a prefix', () => {
    const r = resolveEndpointBaseUrl(
      endpoint({ baseUrlOverride: 'https://custom.example.com' }),
      ENV,
      'mod_a',
    );
    assert.equal(r.source, 'override');
    assert.equal(r.baseUrl, 'https://custom.example.com');
  });

  it('keeps the cell’s rewrites when the endpoint carries its own address', () => {
    // 改写只作用在端点自己的路径上，与主机是谁的无关：端点自带地址时路径照样改写。
    const r = resolveEndpointBaseUrl(
      endpoint({ baseUrlOverride: 'https://custom.example.com' }),
      ENV,
      'mod_c',
    );
    assert.equal(r.source, 'override');
    assert.deepEqual(r.rewrites, [{ from: '/api/air', to: '/api/project-a/air' }]);
  });

  it('resolves to nothing when no env is selected', () => {
    const r = resolveEndpointBaseUrl(endpoint(), undefined, 'mod_a');
    assert.equal(r.baseUrl, '');
    assert.equal(r.source, 'none');
  });
});

// ---- 值层：(环境 × 模块) --------------------------------------------------
//
// 每个格子里的值对其他所有格子都是错的，所以别的模块的值不会在这里被当成该格子的地址。

describe('resolveEndpointBaseUrl — one independent cell per (module, env)', () => {
  it('reads the module’s own cell, not another module’s', () => {
    assert.equal(
      resolveEndpointBaseUrl(endpoint(), ENV, 'mod_a').baseUrl,
      'https://a-data.example.com',
    );
    assert.equal(
      resolveEndpointBaseUrl(endpoint(), ENV, 'mod_b').baseUrl,
      'https://b-data.example.com',
    );
  });

  it('gives the cell’s rewrites along with its address', () => {
    const r = resolveEndpointBaseUrl(endpoint(), ENV, 'mod_c');
    assert.equal(r.baseUrl, 'http://svc.internal:8080/api/a');
    assert.deepEqual(r.rewrites, [{ from: '/api/air', to: '/api/project-a/air' }]);
    assert.equal(r.source, 'module');
  });

  it('resolves nothing for an endpoint that is under no module', () => {
    // `null` 模块没有格子，所以只有「自定义」才可能给出答案。
    const r = resolveEndpointBaseUrl(endpoint(), ENV, null);
    assert.equal(r.baseUrl, '');
    assert.equal(r.source, 'none');
  });

  it('reports "none" when the module has no cell in this env', () => {
    const empty = { moduleBaseUrls: {} } as unknown as Environment;
    const r = resolveEndpointBaseUrl(endpoint(), empty, 'mod_a');
    assert.equal(r.baseUrl, '');
    assert.equal(r.source, 'none');
  });

  it('reports "none" when the cell’s address is empty', () => {
    const blank = {
      moduleBaseUrls: { mod_a: { url: '' } },
    } as unknown as Environment;
    const r = resolveEndpointBaseUrl(endpoint(), blank, 'mod_a');
    assert.equal(r.baseUrl, '');
    assert.equal(r.source, 'none');
  });
});

/**
 * 路径前缀改写：端点**自己 URL** 的路径前缀从起点换成目标，其余部分原样保留。
 *
 * 路径边界这一条是必需的：没有它，`/api/air` 会命中 `/api/airplane`。
 */
describe('applyRewrites — replaces the endpoint’s own path prefix in order', () => {
  const rule = (from: string, to: string) => ({ from, to });

  it('replaces the prefix and keeps the rest', () => {
    assert.equal(
      applyRewrites('/api/air/xxxxx', [rule('/api/air', '/api/project-a/air')]),
      '/api/project-a/air/xxxxx',
    );
  });

  it('leaves the URL alone when there is no rule', () => {
    assert.equal(applyRewrites('/api/air/xxxxx', null), '/api/air/xxxxx');
    assert.equal(applyRewrites('/api/air/xxxxx', []), '/api/air/xxxxx');
  });

  it('leaves the URL alone when the start is blank', () => {
    assert.equal(
      applyRewrites('/api/air/xxxxx', [rule('   ', '/api/project-a/air')]),
      '/api/air/xxxxx',
    );
  });

  it('does not match a prefix that ends in the middle of a path segment', () => {
    assert.equal(
      applyRewrites('/api/airplane/xxxxx', [rule('/api/air', '/api/project-a/air')]),
      '/api/airplane/xxxxx',
    );
  });

  it('ignores the trailing slashes of the start', () => {
    assert.equal(
      applyRewrites('/api/air/xxxxx', [rule('/api/air/', '/api/project-a/air')]),
      '/api/project-a/air/xxxxx',
    );
  });

  it('drops the prefix when the target is blank', () => {
    assert.equal(applyRewrites('/api/air/xxxxx', [rule('/api/air', '')]), '/xxxxx');
  });

  it('stops at the first match and never chains the later rules', () => {
    const rules = [rule('/api/air', '/v1/air'), rule('/api', '/v2'), rule('/v1/air', '/chained')];
    assert.equal(applyRewrites('/api/air/list', rules), '/v1/air/list');
  });

  it('falls through to the next rule when the first misses', () => {
    const rules = [rule('/api/air', '/v1/air'), rule('/api', '/v2')];
    assert.equal(applyRewrites('/api/water/list', rules), '/v2/water/list');
  });

  it('lets rule order decide whether the root or a specific prefix wins', () => {
    const catchAllFirst = [rule('/', '/gateway'), rule('/api/air', '/v1/air')];
    assert.equal(applyRewrites('/api/air/list', catchAllFirst), '/gateway/api/air/list');
    const specificFirst = [rule('/api/air', '/v1/air'), rule('/', '/gateway')];
    assert.equal(applyRewrites('/api/air/list', specificFirst), '/v1/air/list');
  });

  it('skips unusable rules and lets the next one match', () => {
    const rules = [
      rule('', '/nowhere'),
      rule('/api/air', 'https://other.example/api'),
      rule('/api/air', '/v1/air'),
    ];
    assert.equal(applyRewrites('/api/air/list', rules), '/v1/air/list');
  });

  it('refuses targets that would change authority or inject query/fragment', () => {
    const targets = [
      'https://other.example/api',
      '//other.example/api',
      '@evil.example/api',
      '.evil.example/api',
      '/v1?x=1',
      '/v1#frag',
      '/v1\\evil',
      '/v1\nx',
      '/v1\u007f',
    ];
    for (const target of targets) {
      assert.equal(
        applyRewrites('/api/air/xxxxx', [rule('/api/air', target)]),
        '/api/air/xxxxx',
        target,
      );
    }
  });

  it('rewrites only the path and preserves authority, query and fragment', () => {
    assert.equal(
      applyRewrites('https://user:pass@h.example:8443/api/air/list?x=1#top', [
        rule('/api/air', '/api/project-a/air'),
      ]),
      'https://user:pass@h.example:8443/api/project-a/air/list?x=1#top',
    );
  });
});

describe('normalizeRewriteFrom — the de-duplication key', () => {
  it('trims and strips every trailing slash', () => {
    assert.equal(normalizeRewriteFrom('  /api/air/  '), '/api/air');
    assert.equal(normalizeRewriteFrom('/api/air//'), '/api/air');
    assert.equal(normalizeRewriteFrom('/'), '/');
    assert.equal(normalizeRewriteFrom('///'), '/');
    assert.equal(normalizeRewriteFrom('   '), '');
  });
});

describe('validateRewriteRules — local draft validation before persisting', () => {
  const rule = (from: string, to: string) => ({ from, to });

  it('accepts a blank placeholder row so a just-added row can be typed into', () => {
    const result = validateRewriteRules([rule('', ''), rule('/api/air', '/v1')]);
    assert.equal(result.hasError, false);
    assert.deepEqual(result.errorsByIndex, {});
  });

  it('flags a target without a start', () => {
    const result = validateRewriteRules([rule('', '/v1')]);
    assert.equal(result.hasError, true);
    assert.match(result.errorsByIndex[0], /起点/);
  });

  it('flags an absolute target — a rewrite may only touch the path', () => {
    const result = validateRewriteRules([rule('/api/air', 'https://other.example/api')]);
    assert.equal(result.hasError, true);
    assert.match(result.errorsByIndex[0], /协议|主机/);
  });

  it('flags a target that would change authority or inject query/fragment', () => {
    const targets = ['@evil.example', '.evil.example', '/v1?x=1', '/v1#frag', '/v1\\x', '/v1\nx'];
    for (const target of targets) {
      const result = validateRewriteRules([rule('/api/air', target)]);
      assert.equal(result.hasError, true, target);
      assert.match(result.errorsByIndex[0], /单个 \/|查询串|片段/, target);
    }
  });

  it('flags every row sharing a normalized start', () => {
    const result = validateRewriteRules([rule('/api/air', '/v1'), rule('/api/air/', '/v2')]);
    assert.equal(result.hasError, true);
    assert.match(result.errorsByIndex[0], /重复/);
    assert.match(result.errorsByIndex[1], /重复/);
  });

  it('accepts distinct starts', () => {
    const result = validateRewriteRules([rule('/api/air', '/v1'), rule('/api/water', '/v2')]);
    assert.equal(result.hasError, false);
  });
});

describe('findShadowedRuleIndices — the non-blocking order hint', () => {
  const rule = (from: string, to: string) => ({ from, to });

  it('reports a later rule covered by a root rule in front of it', () => {
    assert.deepEqual(findShadowedRuleIndices([rule('/', '/gateway'), rule('/api/air', '/v1')]), {
      1: 0,
    });
  });

  it('reports a later rule covered by a parent prefix in front of it', () => {
    assert.deepEqual(findShadowedRuleIndices([rule('/api', '/v2'), rule('/api/air', '/v1')]), {
      1: 0,
    });
  });

  it('stays quiet when the specific prefix comes first', () => {
    assert.deepEqual(findShadowedRuleIndices([rule('/api/air', '/v1'), rule('/api', '/v2')]), {});
  });

  it('is not fooled by a prefix that only shares a segment start', () => {
    assert.deepEqual(
      findShadowedRuleIndices([rule('/api/air', '/v1'), rule('/api/airplane', '/v2')]),
      {},
    );
  });
});

describe('joinBaseUrl — a 自定义 URL field is never prefixed', () => {
  it('leaves a full URL alone in custom mode (no base to join)', () => {
    assert.equal(joinBaseUrl('', 'https://api.other.com/users/1'), 'https://api.other.com/users/1');
  });

  it('leaves a relative path alone when there is no base', () => {
    assert.equal(joinBaseUrl('', '/users/1'), '/users/1');
  });

  it('still lets a schemed path beat a legacy host override', () => {
    assert.equal(
      joinBaseUrl('https://custom.example.com', 'https://api.other.com/users/1'),
      'https://api.other.com/users/1',
    );
  });

  it('joins path onto a resolved environment base URL', () => {
    assert.equal(
      joinBaseUrl('https://data.example.com', '/users/1'),
      'https://data.example.com/users/1',
    );
    assert.equal(
      joinBaseUrl('https://data.example.com/', 'users/1'),
      'https://data.example.com/users/1',
    );
  });
});

/**
 * join/替换的先后是有意的——环境自己的 base URL 可能是模板，所以 `{{var}}` 必须在
 * join **之后**解析才能看见它。代价是 `joinBaseUrl` 在还不知道 `{{var}}` 会变成
 * 什么时就插入了分隔符，而值以 `/` 开头的变量会把它变成 `//`：
 * `http://host:9200/{{var}}` → `http://host:9200//api`，对多数服务端那是另一条
 * 路由。`collapseUrlSlashes` 就是替换之后修它的那一遍。
 *
 * 它**不能**越过的边界正是下面这些用例的要点：scheme 的 `//`、protocol-relative
 * 引用、以及 `?` 或 `#` 之后的任何东西都不是 path，而是用户有意输入的数据。
 */
describe('collapseUrlSlashes — the join/substitute order boundary', () => {
  /** 真正的流水线：join → resolve → collapse。 */
  const pipeline = (baseUrl: string, path: string, vars: Record<string, string>) =>
    collapseUrlSlashes(resolveVarsWithMissing(joinBaseUrl(baseUrl, path), vars).value);

  it('repairs the double slash when a variable expands to a leading-slash value', () => {
    // baseUrl 没有尾斜杠，而 path 只有一个标记，所以 `/` 由 join 提供。
    assert.equal(pipeline('http://host:9200', '{{var}}', { var: '/api' }), 'http://host:9200/api');
  });

  it('is idempotent when the baseUrl already ends in a slash', () => {
    assert.equal(pipeline('http://host:9200/', '{{var}}', { var: '/api' }), 'http://host:9200/api');
  });

  it('collapses at the marker boundary when the path continues past it', () => {
    assert.equal(
      pipeline('http://host:9200', '{{var}}/users', { var: '/api' }),
      'http://host:9200/api/users',
    );
  });

  it('keeps the separator when the variable has no leading slash', () => {
    // 折叠只去掉*重复*的，绝不去掉 join 贡献的那一个 `/`——否则 `api` 会被粘到主机上
    assert.equal(pipeline('http://host:9200', '{{var}}', { var: 'api' }), 'http://host:9200/api');
  });

  it('leaves the https:// scheme slashes intact', () => {
    assert.equal(collapseUrlSlashes('https://host:9200//api'), 'https://host:9200/api');
    assert.equal(collapseUrlSlashes('https://host:9200/api'), 'https://host:9200/api');
  });

  it('preserves a protocol-relative reference', () => {
    // 无 scheme 的 `//` 是「接下来是主机」的标记。
    assert.equal(collapseUrlSlashes('//cdn.example.com//x'), '//cdn.example.com/x');
  });

  it('leaves an unresolved marker untouched so it still reports as missing', () => {
    // 标记是文本不是分隔符：折叠不能吃掉它，因为 `missingVars` 是用户唯一拿到的信号。
    const joined = joinBaseUrl('http://host:9200', '{{gone}}');
    assert.equal(joined, 'http://host:9200/{{gone}}');
    const r = resolveVarsWithMissing(joined, {});
    const collapsed = collapseUrlSlashes(r.value);
    assert.equal(collapsed, 'http://host:9200/{{gone}}');
    assert.deepEqual(r.missing, ['gone']);
    assert.equal(pipeline('http://host:9200', '{{gone}}', {}), 'http://host:9200/{{gone}}');
  });

  it('does not touch query or fragment data', () => {
    // 查询值里的 `//` 是载荷（嵌套 URL），不是 path。
    assert.equal(
      collapseUrlSlashes('http://host/x?redirect=https://a//b#frag//ment'),
      'http://host/x?redirect=https://a//b#frag//ment',
    );
    // 同一个 URL 的 path 那一侧仍然会折叠。
    assert.equal(collapseUrlSlashes('http://host//x?a=1'), 'http://host/x?a=1');
  });

  it('handles the empty URL without throwing', () => {
    assert.equal(collapseUrlSlashes(''), '');
  });

  it('lets a schemed path win over the base URL, then still collapses it', () => {
    // `joinBaseUrl` 原样返回自带的完整 path；折叠作用于 join 后活下来的那个 path。
    assert.equal(
      pipeline('https://custom.example.com', 'https://other/{{var}}', { var: '/api' }),
      'https://other/api',
    );
    assert.equal(
      pipeline('https://custom.example.com', 'https://other/users/1', {}),
      'https://other/users/1',
    );
  });
});

describe('resolveVars — 自定义 does not disable environment variables', () => {
  it('substitutes {{var}} in a full custom URL', () => {
    const env = { variables: { token: 'abc123' } } as unknown as Environment;
    assert.equal(
      resolveVars('https://api.example.com/u/{{token}}', env.variables),
      'https://api.example.com/u/abc123',
    );
  });

  it('leaves unknown variables intact so the preview shows what is missing', () => {
    assert.equal(resolveVars('/u/{{nope}}', { token: 'abc' }), '/u/{{nope}}');
  });
});

describe('resolveVars — 停用的变量不参与替换', () => {
  // `moduleBaseUrls` 在这里是必需的：它把 `Environment` 与裸的 `Record<string,string>`
  // 区分开，而只有前者才带「哪些变量被停用」这层信息。
  const env = {
    variables: { token: 'abc123', name: 'ada' },
    disabledVariables: ['token'],
    moduleBaseUrls: {},
  } as unknown as Environment;

  it('leaves a disabled variable intact and reports it as missing', () => {
    // 停用的变量照样存、照样显示，但不参与替换：`{{x}}` 留在原样并进 missing，
    // 用户看得见「这个变量没被替换」，而不是静默被替掉。
    const r = resolveVarsWithMissing('/u/{{token}}/{{name}}', env);
    assert.equal(r.value, '/u/{{token}}/ada');
    assert.deepEqual(r.missing, ['token']);
  });

  it('does not touch its enabled siblings', () => {
    assert.equal(resolveVars('/u/{{name}}', env), '/u/ada');
  });
});

/**
 * `resolveVarsWithMissing` 让请求层不必手工重扫字符串，就能回答「还有哪些变量没
 * 解析出来」。它必须守住的规则与 Rust 的 `resolve_template` /
 * `list_missing_vars` 一致，因为 MCP daemon 会从另一侧为同一个 endpoint 报同一份
 * 列表。
 */
describe('resolveVarsWithMissing — reports what it could not resolve', () => {
  it('returns an empty missing list when everything resolves', () => {
    const r = resolveVarsWithMissing('/u/{{a}}/{{b}}', { a: '1', b: '2' });
    assert.equal(r.value, '/u/1/2');
    assert.deepEqual(r.missing, []);
  });

  it('keeps the marker in the value AND names it in missing', () => {
    const r = resolveVarsWithMissing('/u/{{a}}/{{gone}}', { a: '1' });
    // 既不清空也不变成 'undefined'——用户必须看见未替换的标记本身。
    assert.equal(r.value, '/u/1/{{gone}}');
    assert.deepEqual(r.missing, ['gone']);
  });

  it('dedupes by first occurrence and preserves order', () => {
    const r = resolveVarsWithMissing('{{z}}-{{a}}-{{z}}-{{a}}', {});
    assert.deepEqual(r.missing, ['z', 'a']);
    assert.equal(r.value, '{{z}}-{{a}}-{{z}}-{{a}}');
  });

  it('accepts both an Environment and a raw record', () => {
    const env = { variables: { a: '1' }, moduleBaseUrls: {} } as unknown as Environment;
    assert.deepEqual(resolveVarsWithMissing('{{a}}{{gone}}', env).missing, ['gone']);
    assert.deepEqual(resolveVarsWithMissing('{{a}}{{gone}}', { a: '1' }).missing, ['gone']);
  });

  it('treats a variable defined as the empty string as resolved, not missing', () => {
    // 判空用 nullish 而非真值：把变量清成 '' 是用户有意的选择，报成「缺失」等于把用户
    // 故意清空的值当成没填
    const r = resolveVarsWithMissing('/u/{{a}}', { a: '' });
    assert.equal(r.value, '/u/');
    assert.deepEqual(r.missing, []);
  });

  it('leaves non-identifier markers alone and does not report them', () => {
    // 标记名只接受 `\w+`，与 Rust 的 `is_word` 一致。`{{ my-var }}` / `{{ a.b }}` 是
    // 字面文本而非变量——`resolveVarsWithMissing` 报出来只是用户无从处理的噪声
    const r = resolveVarsWithMissing('{{ my-var }} {{ a.b }} {{ok}}', { ok: '1' });
    assert.equal(r.value, '{{ my-var }} {{ a.b }} 1');
    assert.deepEqual(r.missing, []);
  });

  it('is a single non-recursive pass', () => {
    // `{{{{a}}}}` 在下标 2 处含一个格式良好的 `{{a}}`，所以被替换的是它——而*注入
    // 进去*的文本永远不会再被扫一遍。少了这条判断，值本身是 `{{…}}` 标记的变量会再展开
    // 一次（或死循环）。
    const resolved = resolveVarsWithMissing('{{{{a}}}}', { a: 'x' });
    assert.equal(resolved.value, '{{x}}');
    assert.deepEqual(resolved.missing, []);

    // 同样的形状，未解析：标记原样存活，且只被报一次。
    const missing = resolveVarsWithMissing('{{{{gone}}}}', {});
    assert.equal(missing.value, '{{{{gone}}}}');
    assert.deepEqual(missing.missing, ['gone']);
  });

  it('handles the empty input without throwing', () => {
    assert.deepEqual(resolveVarsWithMissing('', { a: '1' }), { value: '', missing: [] });
  });

  it('resolveVars is the same implementation, minus the list', () => {
    const input = '/u/{{a}}/{{gone}}';
    const vars = { a: '1' };
    assert.equal(resolveVars(input, vars), resolveVarsWithMissing(input, vars).value);
  });
});
