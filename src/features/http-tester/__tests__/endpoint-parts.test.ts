import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { buildEndpointRequestParts, prepareEndpointRequest } from '../model/endpointParts';
import type { EndpointDetail, Environment } from '@/types/domain';
import type { EndpointDraft } from '@/stores/store-types';

function detail(over: Partial<EndpointDetail> = {}): EndpointDetail {
  return {
    nodeId: 'e1',
    method: 'GET',
    url: '/users',
    baseUrlOverride: null,
    params: [],
    pathParams: [],
    headers: [],
    body: { mode: 'none', content: '' },
    auth: { kind: 'none' },
    docs: '',
    notes: '',
    tags: [],
    responses: [],
    preRequestScript: '',
    testScript: '',
    tls: null,
    ...over,
  };
}

function env(over: Partial<Environment> = {}): Environment {
  return {
    id: 'env1',
    projectId: 'p1',
    name: 'dev',
    moduleBaseUrls: {},
    variables: {},
    disabledVariables: [],
    createdAt: 1,
    ...over,
  };
}

const NO_DYNAMIC = new Set<string>();
const NO_SELF_DEFAULTS = { disabledHeaders: [], authInheritDisabled: false };

describe('buildEndpointRequestParts', () => {
  it('没有草稿时用已存的那份', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ method: 'POST', url: '/orders' }),
      draft: undefined,
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.method, 'POST');
    assert.equal(parts.urlPath, '/orders');
  });

  it('草稿压过已存的那份', () => {
    const draft: EndpointDraft = { method: 'DELETE', url: '/draft' };
    const parts = buildEndpointRequestParts({
      detail: detail({ method: 'POST', url: '/orders' }),
      draft,
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.method, 'DELETE');
    assert.equal(parts.urlPath, '/draft');
  });

  it('自定义模式：baseUrl 就是覆盖值，不读模块那一格', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ baseUrlOverride: 'https://example.test' }),
      draft: undefined,
      endpointEnv: env({ moduleBaseUrls: { m1: { url: 'https://m1.test' } } }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.baseUrl, 'https://example.test');
    assert.equal(parts.resolved.source, 'override');
    assert.deepEqual(parts.resolved.rewrites, []);
  });

  it('跟随模块：读环境里「环境 × 模块」那一格', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: env({ moduleBaseUrls: { m1: { url: 'https://m1.test' } } }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.baseUrl, 'https://m1.test');
    assert.equal(parts.resolved.source, 'module');
    assert.equal(parts.moduleBaseUrl, 'https://m1.test');
  });

  it('那一格带改写规则时，baseUrl 是模块地址、rewrite 是路径前缀改写规则', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: env({
        moduleBaseUrls: {
          m1: {
            url: '127.0.0.1:8080',
            rewrites: [{ from: '/api/air', to: '/api/project-a/air' }],
          },
        },
      }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.baseUrl, '127.0.0.1:8080');
    assert.deepEqual(parts.resolved.rewrites, [{ from: '/api/air', to: '/api/project-a/air' }]);
  });

  it('模块没有那一格时不借用别的模块的格子', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: env({ moduleBaseUrls: { m2: { url: 'https://m2.test' } } }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.baseUrl, '');
    assert.equal(parts.resolved.source, 'none');
    assert.equal(parts.moduleBaseUrl, null);
  });

  it('脚本环境滤掉停用的变量', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: env({ variables: { a: '1', b: '2' }, disabledVariables: ['b'] }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.deepEqual(parts.scriptEnv?.variables, { a: '1' });
  });

  it('没有环境时脚本环境是 undefined', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: undefined,
      moduleId: null,
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.equal(parts.scriptEnv, undefined);
  });

  it('动态变量名只留有定义且已启用的那些', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ url: '/users/{{userId}}' }),
      draft: undefined,
      endpointEnv: env({ variables: { userId: '7' } }),
      moduleId: 'm1',
      enabledDynamicNames: new Set(['userId']),
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.deepEqual(parts.dynamicNames, ['userId']);
  });

  it('没有被引用的动态变量不进名单', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ url: '/users' }),
      draft: undefined,
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: new Set(['userId']),
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.deepEqual(parts.dynamicNames, []);
  });
});

describe('继承来的 Header 与鉴权', () => {
  const moduleNode = {
    nodeId: 'm1',
    name: '订单模块',
    kind: 'module' as const,
    headers: [{ id: 'h1', key: 'X-Tenant', value: 'acme', enabled: true }],
    auth: { kind: 'bearer' as const, bearer: 'module-token' },
    disabledHeaders: [],
    authInheritDisabled: false,
  };

  it('wire 带上继承条目，effective 只有自己那份', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({
        headers: [{ id: 'h2', key: 'X-Own', value: 'own', enabled: true }],
      }),
      draft: undefined,
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [moduleNode],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.deepEqual(
      parts.wire.headers.map((h) => [h.key, h.value]),
      [
        ['X-Tenant', 'acme'],
        ['X-Own', 'own'],
      ],
    );
    assert.equal(parts.wire.auth.kind, 'bearer', '继承来的鉴权要进 wire');
    assert.deepEqual(
      parts.effective.headers.map((h) => h.key),
      ['X-Own'],
      'effective 只留自己那份：编辑器写它',
    );
    assert.equal(parts.effective.auth.kind, 'none', '自己没有鉴权');
  });

  it('自己停用一条继承来的 Header 后它不再上线', () => {
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: undefined,
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [moduleNode],
      selfDefaults: { disabledHeaders: ['h1'], authInheritDisabled: true },
    });
    assert.deepEqual(parts.wire.headers, []);
    assert.equal(parts.wire.auth.kind, 'none', '停用上级鉴权后 wire 里没有鉴权');
  });
});

describe('prepareEndpointRequest', () => {
  it('用给定的动态变量值组装', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ url: '/users/{{userId}}' }),
      draft: undefined,
      endpointEnv: env({ variables: { userId: 'from-env' } }),
      moduleId: 'm1',
      enabledDynamicNames: new Set(['userId']),
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    const request = prepareEndpointRequest(parts, { userId: 'from-dynamic' });
    assert.equal(request.url, '/users/from-dynamic', '动态变量压过同名环境变量');
  });

  it('不带动态变量时用环境里的值', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ url: '/users/{{userId}}' }),
      draft: undefined,
      endpointEnv: env({ variables: { userId: 'from-env' } }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    const request = prepareEndpointRequest(parts, {});
    assert.equal(request.url, '/users/from-env');
  });

  it('路径前缀改写只改端点自己的路径', () => {
    const parts = buildEndpointRequestParts({
      detail: detail({ url: '/api/air/xxxxx' }),
      draft: undefined,
      endpointEnv: env({
        moduleBaseUrls: {
          m1: {
            url: '127.0.0.1:8080',
            rewrites: [{ from: '/api/air', to: '/api/project-a/air' }],
          },
        },
      }),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    const request = prepareEndpointRequest(parts, {});
    assert.equal(request.url, '127.0.0.1:8080/api/project-a/air/xxxxx');
  });

  it('请求体里带落单代理项时不抛异常', () => {
    // 渲染期这条路径（`HttpTester` 的 `useMemo`）一旦抛异常，仓库里没有 React 错误边界，
    // 整棵工作区树会被卸载
    const parts = buildEndpointRequestParts({
      detail: detail(),
      draft: {
        body: {
          mode: 'form',
          content: JSON.stringify([
            { key: 'q', value: String.fromCharCode(0xd800), enabled: true },
          ]),
        },
      },
      endpointEnv: env(),
      moduleId: 'm1',
      enabledDynamicNames: NO_DYNAMIC,
      defaultsChain: [],
      selfDefaults: NO_SELF_DEFAULTS,
    });
    assert.doesNotThrow(() => prepareEndpointRequest(parts, {}));
  });
});
