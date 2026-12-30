/**
 * 「可用工具清单」表格的分类。
 *
 * daemon 报来的是按字母排好的扁平 `string[]`，所以按注册表本就在用的工具名前缀
 *（`env_`、`endpoint_`…）分组；网关工具 `api_search` / `api_call` 与请求执行组的
 * `api_` 前缀重叠，按精确名字归组。名字不匹配任何分类的工具不算错，它落进「其他」而不是
 * 消失，这样未登记的名字是看得见的而不是静默的。
 */

export interface ToolGroup {
  /** React 列表与测试用的稳定 key。 */
  key: string;
  /** 渲染成该组行标题的可读标签。 */
  label: string;
  /** 工具名，已排序，使表格顺序在多次轮询间稳定。 */
  items: string[];
}

const CATEGORIES: ReadonlyArray<{
  key: string;
  label: string;
  prefix?: string;
  exact?: readonly string[];
}> = [
  // 网关工具排在最前：客户端在 tools/list 里直接看到的是这两个入口。
  { key: 'gateway', label: 'MCP 网关', exact: ['api_search', 'api_call'] },
  // 「接口规格」紧跟网关：它是底层写侧的总入口，一次调用落一整份接口规范。
  { key: 'spec', label: '接口规格', prefix: 'spec_' },
  { key: 'env', label: '环境变量', prefix: 'env_' },
  { key: 'project', label: '项目', prefix: 'project_' },
  { key: 'module', label: '模块', prefix: 'module_' },
  { key: 'collection', label: '集合', prefix: 'collection_' },
  { key: 'endpoint', label: '接口', prefix: 'endpoint_' },
  { key: 'dynamic', label: '动态变量', prefix: 'dynamic_var_' },
  { key: 'api', label: '请求执行', prefix: 'api_' },
];

export const OTHER_GROUP_KEY = 'other';
const OTHER_GROUP_LABEL = '其他';

/**
 * 把 `names` 拆进上面的分类，保持 CATEGORIES 的顺序，有未匹配项时把「其他」追加
 * 在最后。
 *
 * 没有成员的组会被丢掉——空标题只是噪声，而总数卡片头部已经交代了。
 */
export function groupTools(names: readonly string[]): ToolGroup[] {
  const buckets = new Map<string, string[]>();
  for (const c of CATEGORIES) buckets.set(c.key, []);
  buckets.set(OTHER_GROUP_KEY, []);

  for (const name of names) {
    const match = CATEGORIES.find((c) =>
      c.exact ? c.exact.includes(name) : c.prefix ? name.startsWith(c.prefix) : false,
    );
    buckets.get(match ? match.key : OTHER_GROUP_KEY)!.push(name);
  }

  const groups: ToolGroup[] = [];
  for (const c of CATEGORIES) {
    const items = buckets.get(c.key)!;
    if (items.length > 0) {
      groups.push({ key: c.key, label: c.label, items: items.sort() });
    }
  }
  const other = buckets.get(OTHER_GROUP_KEY)!;
  if (other.length > 0) {
    groups.push({ key: OTHER_GROUP_KEY, label: OTHER_GROUP_LABEL, items: other.sort() });
  }
  return groups;
}
