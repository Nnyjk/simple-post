/**
 * Header / 鉴权的继承链 —— 模块 → 集合 → 子集合 → 接口。
 *
 * 合并规则与 `crates/simple-post-core/src/inherit.rs` 逐条同规则，由
 * `fixtures/inheritance-parity.json` 钉住（两侧各有一份读取器）。改动任何一条规则就改两处，
 * 否则样本会红。
 *
 * 某一层的继承配置住在 `store.nodeDefaults` 里（只有配过任何一项的节点在里面），接口自己的
 * Header 与鉴权在 `EndpointDetail`。
 */
import type {
  AuthConfig,
  KeyValue,
  NodeDefaults,
  ResourceNode,
  ResourceNodeType,
} from '@/types/domain';

/** 继承链上的一环。链的次序是外 → 内（模块在前，请求者在最后）。 */
export interface DefaultsNode {
  nodeId: string;
  name: string;
  kind: ResourceNodeType;
  /** 这一层自己配的那份 Header。接口的来自 `EndpointDetail.headers`。 */
  headers: KeyValue[];
  /** 这一层自己配的那份鉴权。接口的来自 `EndpointDetail.auth`。 */
  auth: AuthConfig;
  /** 这一层在它自己的位置上关掉的上级 Header id。 */
  disabledHeaders: string[];
  /** 这一层不应用继承来的鉴权。 */
  authInheritDisabled: boolean;
}

/** 一行继承来的 Header，供接口的 Headers 页以只读行展示。 */
export interface InheritedHeaderRow {
  header: KeyValue;
  ownerId: string;
  ownerName: string;
  /** 这一行是否参与这次请求（没被它下面任何一层停用）。 */
  applies: boolean;
  /** 停用它的那一层的名字；`null` = 没人停用它。 */
  disabledBy: string | null;
  /**
   * 这一行的勾选框能不能点。生效中的行可以在这里停用，**请求者自己**停用的行可以改回来；
   * 被更上层停用的行在接口这个位置上改不动，勾选框置灰。
   */
  toggleable: boolean;
}

/** 一行继承来的鉴权，供接口的 Auth 页以只读表单展示。 */
export interface InheritedAuthRow {
  auth: AuthConfig;
  ownerId: string;
  ownerName: string;
  applies: boolean;
  disabledBy: string | null;
  toggleable: boolean;
  /** 请求者自己配了鉴权：上级这份不生效，勾选框也改不动。 */
  overridden: boolean;
}

/** 没有任何配置记录时的那份：一份都没有、也没停用任何上级条目。 */
const EMPTY_DEFAULTS: Pick<
  NodeDefaults,
  'headers' | 'auth' | 'disabledHeaders' | 'authInheritDisabled'
> = {
  headers: [],
  auth: { kind: 'none' },
  disabledHeaders: [],
  authInheritDisabled: false,
};

/**
 * 祖先链，外 → 内，**不含** `node` 自己。没有配置记录的节点按全空算。
 *
 * `node` 为 `null`（草稿还没落进树）时回空链：草稿没有 `parentId` 可上溯。
 */
export function ancestorDefaults(
  source: {
    nodes: readonly ResourceNode[];
    defaults: Readonly<Record<string, NodeDefaults>>;
  },
  node: ResourceNode | null,
): DefaultsNode[] {
  if (!node) return [];
  const byId = new Map(source.nodes.map((n) => [n.id, n]));
  const out: DefaultsNode[] = [];
  const seen = new Set<string>();
  let current = node.parentId ? byId.get(node.parentId) : undefined;
  // `seen` 防环：树是用户可拖的，环不该让这里死循环。
  while (current && !seen.has(current.id)) {
    seen.add(current.id);
    const d = source.defaults[current.id] ?? EMPTY_DEFAULTS;
    out.push({
      nodeId: current.id,
      name: current.name,
      kind: current.kind,
      headers: d.headers,
      auth: d.auth,
      disabledHeaders: d.disabledHeaders,
      authInheritDisabled: d.authInheritDisabled,
    });
    current = current.parentId ? byId.get(current.parentId) : undefined;
  }
  return out.reverse();
}

/**
 * 线上生效的 Header 列表。
 *
 * 1. 从外到内遍历，跳过 `enabled` 为假与 `key` 为空的行；
 * 2. 某行所属的链下标之后、到链尾（含请求者）之间只要有任一节点把它的 `id` 列在
 *    `disabledHeaders` 里，这行整条不参与；
 * 3. 键按小写比较，重复时**删掉先前那条、保留靠内这条**并把保留者放在靠内的位置（内层压过
 *    外层）。
 */
export function effectiveHeaders(chain: readonly DefaultsNode[]): KeyValue[] {
  const out: KeyValue[] = [];
  chain.forEach((node, owner) => {
    for (const line of node.headers) {
      if (!line.enabled || !line.key) continue;
      if (chain.slice(owner + 1).some((later) => later.disabledHeaders.includes(line.id))) continue;
      const key = line.key.toLowerCase();
      const at = out.findIndex((it) => it.key.toLowerCase() === key);
      if (at >= 0) out.splice(at, 1);
      out.push(line);
    }
  });
  return out;
}

/**
 * 生效的鉴权：从内向外找第一个 `kind !== 'none'` 的节点；它在链上之后若有人
 * `authInheritDisabled`，整条链就没有鉴权。
 */
export function effectiveAuth(chain: readonly DefaultsNode[]): AuthConfig {
  let owner = -1;
  for (let i = chain.length - 1; i >= 0; i--) {
    if (chain[i].auth.kind !== 'none') {
      owner = i;
      break;
    }
  }
  if (owner < 0) return EMPTY_DEFAULTS.auth;
  if (chain.slice(owner + 1).some((n) => n.authInheritDisabled)) return EMPTY_DEFAULTS.auth;
  return chain[owner].auth;
}

/**
 * 继承来的 Header 行，供接口的 Headers 页展示。
 *
 * 只返回链上**除最后一环（请求者自己）以外**的行：请求者自己的 Header 由它自己的编辑器渲染。
 * 停用的行（`enabled` 为假、键为空）不出现，它们本来就不参与这次请求。
 */
export function inheritedHeaderRows(chain: readonly DefaultsNode[]): InheritedHeaderRow[] {
  const self = chain[chain.length - 1];
  const out: InheritedHeaderRow[] = [];
  chain.forEach((node, owner) => {
    if (node === self) return;
    for (const header of node.headers) {
      if (!header.enabled || !header.key) continue;
      const culprit = chain.slice(owner + 1).find((n) => n.disabledHeaders.includes(header.id));
      out.push({
        header,
        ownerId: node.nodeId,
        ownerName: node.name,
        applies: culprit === undefined,
        disabledBy: culprit?.name ?? null,
        // `toggleable` 只对生效中或当前节点自己停用的行放行；被更上层停用的行保持禁用。
        toggleable: culprit === undefined || culprit === self,
      });
    }
  });
  return out;
}

/**
 * 继承来的鉴权行，供接口的 Auth 页展示。
 *
 * 取「除自己以外最靠内的 non-none 鉴权」；没有可继承的鉴权时回 `null`（那时不渲染这一块）。
 */
export function inheritedAuthRow(chain: readonly DefaultsNode[]): InheritedAuthRow | null {
  const self = chain[chain.length - 1];
  let owner = -1;
  for (let i = chain.length - 2; i >= 0; i--) {
    if (chain[i].auth.kind !== 'none') {
      owner = i;
      break;
    }
  }
  if (owner < 0) return null;
  const node = chain[owner];
  const culprit = chain.slice(owner + 1).find((n) => n.authInheritDisabled);
  // 自己配了鉴权时，`effectiveAuth` 取的是自己那份，上级这份不生效。
  const overridden = self.auth.kind !== 'none';
  return {
    auth: node.auth,
    ownerId: node.nodeId,
    ownerName: node.name,
    applies: culprit === undefined && !overridden,
    disabledBy: culprit?.name ?? null,
    toggleable: !overridden && (culprit === undefined || culprit === self),
    overridden,
  };
}
