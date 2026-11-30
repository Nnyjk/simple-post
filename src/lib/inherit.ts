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
 * `node` 为 `null`（没有打开的接口）时回空链；草稿带 `parentId`，照常上溯。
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
 * Header 键的比较形式：只折 ASCII 的 `A`–`Z`，其余字符原样保留，与 Rust 的
 * `key.to_ascii_lowercase()` 同一条。`String.prototype.toLowerCase` 会折非 ASCII 字母
 * （`Ü` → `ü`），两侧会对同一棵树得出不同的键，所以不用它。
 */
function asciiFold(key: string): string {
  return key.replace(/[A-Z]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) + 32));
}

/**
 * 线上生效的 Header 列表。
 *
 * 1. 从外到内遍历，跳过 `enabled` 为假与 `key` 为空的行；
 * 2. 某行所属的链下标之后、到链尾（含请求者）之间只要有任一节点把它的 `id` 列在
 *    `disabledHeaders` 里，这行整条不参与；
 * 3. 键按 ASCII 大小写不敏感比较（只折 A–Z；`Ü`/`ü`、全角字母这类非 ASCII 字母不折叠，
 *    与 Rust 的 `to_ascii_lowercase` 同一条）：先收本节点所有合格行的键集合，把 `out` 里这些
 *    键的条目全部删掉，再把本节点合格行按原序全部写入。跨层同名由靠内节点整组压过靠外节点，
 *    同一层内重名逐条保留、保持行序。
 */
export function effectiveHeaders(chain: readonly DefaultsNode[]): KeyValue[] {
  let out: KeyValue[] = [];
  chain.forEach((node, owner) => {
    const kept = node.headers.filter(
      (line) =>
        line.enabled &&
        line.key &&
        !chain.slice(owner + 1).some((later) => later.disabledHeaders.includes(line.id)),
    );
    const keys = new Set(kept.map((line) => asciiFold(line.key)));
    out = [...out.filter((it) => !keys.has(asciiFold(it.key))), ...kept];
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

/** 某一层自己的两项继承开关，接口与批量运行的 `selfDefaults` 输入也是这一对。 */
export type NodeInheritDefaults = Pick<NodeDefaults, 'disabledHeaders' | 'authInheritDisabled'>;

/**
 * 某一层自己那两项继承开关：停用了哪些上级 Header、是否不应用上级鉴权。
 *
 * `nodeDefaults` 只装配过任何一项的节点，故没有记录的节点回「一项都没停用」。`nodeId` 为
 * `null` 同理（草稿还没落进树）。
 */
export function nodeDefaultsOf(
  defaults: Readonly<Record<string, NodeDefaults>>,
  nodeId: string | null,
): NodeInheritDefaults {
  const own = nodeId ? defaults[nodeId] : undefined;
  return {
    disabledHeaders: own?.disabledHeaders ?? [],
    authInheritDisabled: own?.authInheritDisabled ?? false,
  };
}

/**
 * 继承行勾选框的写回：`enabled` 为真时把这一条从停用列表里去掉，为假时追加。已经停用的条目
 * 再停一次时原样返回，不产生一次空写。
 */
export function toggleDisabled(current: string[], headerId: string, enabled: boolean): string[] {
  if (enabled) return current.filter((id) => id !== headerId);
  return current.includes(headerId) ? current : [...current, headerId];
}
