/**
 * CRUD 子工厂 —— 资源树。
 *
 * `createCrudSlice` 组合的四个子工厂之一（切片级的契约——乐观 `set()` → `invokeCmd` →
 * 快照回滚——见 `../crud-slice.ts`）。
 *
 * 树就是一个 `nodes` 数组加一张 `endpointDetails` 映射，故资源树的动作只有两族：
 *
 *   addNode / updateNode / deleteNode  （一次级联删除，不是三次）
 *   updateEndpointDetail               （配置，保持独立）
 *
 * 删除不需要知道自己删的是什么：`nodes.parent_id` 在数据库里级联，本地写入也用同样方式
 * 移除子树。移动（见 `./crud-move.ts`）不需要 `parentKind`，因为父节点自己的 `type` 就决定
 * 了节点能落到哪里。
 */
import type { StateCreator } from 'zustand';
import type { ResourceNode, ResourceNodeType, EndpointDetail, NodeDefaults } from '@/types/domain';
import { COMMANDS, invokeCmd } from '@/lib/tauri-commands';
import { indexByParent } from '@/lib/tree-index';
import { uid } from '@/lib/utils';
import type { AppState } from '../app-store';
import {
  blankDetail,
  collectSubtree,
  filterTabsAfterRemoval,
  invokeWithRollback,
  tabKeysForSubtree,
} from './crud-helpers';

/**
 * 把后端拒掉的调用翻成一句人话。
 *
 * 同一失败在两种形态里的样子不同：web 形态的 `invokeCmd` 抛 `Error`（消息里已拼上
 * `[code] message`），Tauri 形态则把 Rust 的 `AppError` 原样序列化成 `{ code, message }`
 * 对象 —— 后者套 `String()` 只会得到 `"[object Object]"`。
 */
function rejectionMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === 'object' && error !== null && 'message' in error) {
    const { message } = error;
    if (typeof message === 'string') return message;
  }
  return String(error);
}

/**
 * 回滚一次乐观补丁，但只撤掉**这次写还在生效**的那些字段。
 *
 * 期间可能有更晚的写已经成功：它替换了同名字段（引用/值不同），或补齐了别的字段。
 * 把整份 `prev` 快照塞回去会连同那次成功一起抹掉；逐字段判归属后，并发成功保留，
 * 本次自己写过的字段回到写前值。没有并发时返回原来的 `prev` 引用（现有测试钉住这一点）。
 */
function rollbackPatched<T extends object>(
  current: T | undefined,
  optimistic: T,
  prev: T | undefined,
  patch: Partial<T>,
): T | undefined {
  if (current === undefined) return prev;
  if (current === optimistic) return prev;
  const cur = current as Record<string, unknown>;
  const opt = optimistic as Record<string, unknown>;
  const old = prev as Record<string, unknown> | undefined;
  const next: Record<string, unknown> = { ...cur };
  let changed = false;
  for (const key of Object.keys(patch)) {
    // 仍在展示这次写的值才归我们回滚；后来写成功换掉的值必须留下。
    if (cur[key] !== opt[key]) continue;
    if (old && Object.hasOwn(old, key)) {
      if (cur[key] === old[key]) continue;
      next[key] = old[key];
    } else if (Object.hasOwn(cur, key)) {
      delete next[key];
    } else {
      continue;
    }
    changed = true;
  }
  return changed ? (next as T) : current;
}

/** 调用方在新建节点时可以设定什么。id 由我们铸造。 */
export interface NewNodeInput {
  /** 所属项目。建 module 时必填；其余情况由父节点推导。 */
  rootId?: string;
  /** `null`（或省略）把 module 放在项目顶层。 */
  parentId?: string | null;
  kind: ResourceNodeType;
  name: string;
  description?: string;
  /** 仅 endpoint 使用，且只有 `kind` 为 `'endpoint'` 时才有意义。 */
  detail?: Partial<Omit<EndpointDetail, 'nodeId'>>;
}

/** CRUD 切片拥有的资源树动作。 */
export interface TreeCrudActions {
  /**
   * 建任意类型的树节点。endpoint 可以带上 `detail`：节点与它的配置在同一个
   * 事务里写入，所以 endpoint 永远不会在没有 url 的情况下存在。
   */
  addNode: (input: NewNodeInput) => Promise<string | null>;
  /**
   * 重命名 / 改描述 / 重排一个节点。移动是 `moveNodes`——它必须同时守住类型
   * 矩阵和子树的 `rootId`，普通字段写入做不到。
   */
  updateNode: (
    id: string,
    patch: Partial<Pick<ResourceNode, 'name' | 'description' | 'sortOrder'>>,
  ) => Promise<void>;
  /**
   * 删除一个节点及其下方的一切。三种类型共用一个动作：级联写在 schema 里，
   * 本地写入通过丢掉同一棵子树来镜像它。
   */
  deleteNode: (id: string) => Promise<void>;

  /**
   * 打补丁：修改一个 endpoint 的请求配置。
   *
   * 落盘是唯一的校验点（响应定义的状态码等只在后端判），故这里 resolve 出后端拒绝的原因，
   * `null` = 已接受。调用方需要这份原话，才能让被拒的编辑不静默消失。
   */
  updateEndpointDetail: (
    nodeId: string,
    patch: Partial<Omit<EndpointDetail, 'nodeId'>>,
  ) => Promise<string | null>;

  /**
   * 打补丁：改一个节点上的继承配置（这一层的 Header / 鉴权，以及它关掉的上级条目）。
   *
   * 与 `updateEndpointDetail` 同一条路径——乐观写入、失败回滚并 resolve 出后端原话。
   * `null` = 已接受。接口节点的 `headers` / `auth` 会被后端拒掉：它自己的那两份住在
   * `endpoint_details`。
   */
  updateNodeDefaults: (
    nodeId: string,
    patch: Partial<Omit<NodeDefaults, 'nodeId'>>,
  ) => Promise<string | null>;

  /**
   * 复制一个 endpoint。**同步**返回新 id，因为调用方（ProjectTree）会立刻激活
   * 新标签——改成异步会破坏现有交互。实现：在这里铸造 id，先乐观地把副本写进
   * store，再用同一个 id 落盘；invoke 失败时移除那份乐观副本。
   */
  duplicateEndpoint: (id: string) => string | null;
}

export const createTreeCrud: StateCreator<AppState, [], [], TreeCrudActions> = (set, get) => ({
  addNode: async (input) => {
    // 提供给后端，好让 REST 路径据此确定 endpoint 的 `detail.nodeId`——但**不**当作权威，
    // 见下面的 `createdId`。
    const id = uid();
    try {
      const node = await invokeCmd<ResourceNode>(COMMANDS.nodesCreate, {
        id,
        rootId: input.rootId ?? null,
        parentId: input.parentId ?? null,
        kind: input.kind,
        name: input.name,
        description: input.description,
        sortOrder: 0,
        ...(input.detail ? { detail: input.detail } : {}),
      });
      // 下游一切都按**服务端**返回的 id 作键，而不是我们提供的那个。REST 路径会采纳我们提供的
      // （`ensure_server_id` 只在缺失时才填），但 Tauri 命令自己铸一个 `uid()` 并忽略该参数，
      // 故同样一次调用在两种传输下返回不同的 id。用本地 `id` 给 detail 映射作键，就会把它写在
      // 一个没有任何行持有的键下：`EndpointList` 因找不到 detail 而跳过该 endpoint，标签解析成
      // 「已删除」描述符，而 module 的计数（数的是节点而非 detail）仍显示着它。信任 `node.id`
      // 让两种传输一致。
      const createdId = node.id;
      set((s) => ({
        nodes: [...s.nodes, node],
        // 只有 endpoint 有 detail 行；给 module 写一个空的会让 `Object.keys(endpointDetails)` 说谎。
        ...(input.kind === 'endpoint'
          ? {
              endpointDetails: {
                ...s.endpointDetails,
                [createdId]: blankDetail(createdId, input.detail),
              },
            }
          : {}),
      }));
      return createdId;
    } catch (e) {
      console.error(`[store] nodes_create failed (${input.kind})`, e);
      return null;
    }
  },

  updateNode: async (id, patch) => {
    const prev = get().nodes.find((n) => n.id === id);
    if (!prev) return;
    const optimistic: ResourceNode = { ...prev, ...patch };
    set((s) => ({ nodes: s.nodes.map((n) => (n.id === id ? optimistic : n)) }));
    await invokeWithRollback(
      'nodes_update',
      () => invokeCmd<ResourceNode>(COMMANDS.nodesUpdate, { id, patch }),
      () =>
        set((s) => ({
          nodes: s.nodes.map((n) =>
            n.id === id ? (rollbackPatched<ResourceNode>(n, optimistic, prev, patch) ?? n) : n,
          ),
        })),
    );
  },

  deleteNode: async (id) => {
    // 三种类型共用一次删除。`nodes.parent_id` 在数据库里级联；本地写入丢掉同一棵子树，
    // 故树不会在下一次重载之前闪回已删节点的子节点。
    const snapshot = {
      nodes: get().nodes,
      endpointDetails: get().endpointDetails,
      responseHistory: get().responseHistory,
      responseExamples: get().responseExamples,
      lastResponses: get().lastResponses,
      openTabs: get().openTabs,
      activeTabId: get().activeTabId,
      activeEndpointId: get().activeEndpointId,
    };
    set((s) => {
      const removed = collectSubtree(id, indexByParent(s.nodes));
      const droppedEndpointIds = s.nodes
        .filter((n) => n.kind === 'endpoint' && removed.has(n.id))
        .map((n) => n.id);
      const nextHistory = { ...s.responseHistory };
      const nextExamples = { ...s.responseExamples };
      for (const eid of droppedEndpointIds) {
        delete nextHistory[eid];
        delete nextExamples[eid];
      }
      const nextDetails = { ...s.endpointDetails };
      for (const eid of droppedEndpointIds) delete nextDetails[eid];
      const tabs = filterTabsAfterRemoval(
        s.openTabs,
        s.activeTabId,
        tabKeysForSubtree(s.nodes, removed, 'node', id),
      );
      // 接口没了，它那个标签（连带挂在那儿的响应）也就没了。这条路径不走 `closeTab`，故响应得
      // 在这里单独带走——留着就成了没人引用的悬空数据，而它的键（接口 id）会被下次打开同一个
      // 接口时复用，于是新开的标签会看到一条上一条命途的响应。
      const nextResponses = { ...s.lastResponses };
      for (const eid of droppedEndpointIds) delete nextResponses[eid];
      return {
        nodes: s.nodes.filter((n) => !removed.has(n.id)),
        endpointDetails: nextDetails,
        responseHistory: nextHistory,
        responseExamples: nextExamples,
        lastResponses: nextResponses,
        activeEndpointId:
          s.activeEndpointId && removed.has(s.activeEndpointId) ? null : s.activeEndpointId,
        openTabs: tabs.tabs,
        activeTabId: tabs.activeId,
      };
    });
    await invokeWithRollback(
      'nodes_delete',
      () => invokeCmd<void>(COMMANDS.nodesDelete, { id }),
      () => set(snapshot),
    );
  },

  updateEndpointDetail: async (nodeId, patch) => {
    const prev = get().endpointDetails[nodeId];
    if (!prev) return null;
    const optimistic: EndpointDetail = { ...prev, ...patch };
    set((s) => ({ endpointDetails: { ...s.endpointDetails, [nodeId]: optimistic } }));
    try {
      await invokeCmd<EndpointDetail>(COMMANDS.endpointDetailUpdate, { nodeId, patch });
      return null;
    } catch (e) {
      // 不走 `invokeWithRollback`：它把错误吞成 `false`，而调用方要的是后端原话。
      console.error('[store] endpoint_detail_update failed', e);
      set((s) => ({
        endpointDetails: {
          ...s.endpointDetails,
          [nodeId]:
            rollbackPatched<EndpointDetail>(s.endpointDetails[nodeId], optimistic, prev, patch) ??
            prev,
        },
      }));
      return rejectionMessage(e);
    }
  },

  updateNodeDefaults: async (nodeId, patch) => {
    // 没有一份现成记录就按全空合并：`nodeDefaults` 里只收配过任何一项的节点。
    const prev = get().nodeDefaults[nodeId];
    const base: NodeDefaults = prev ?? {
      nodeId,
      headers: [],
      auth: { kind: 'none' },
      disabledHeaders: [],
      authInheritDisabled: false,
    };
    const optimistic: NodeDefaults = { ...base, ...patch };
    set((s) => ({ nodeDefaults: { ...s.nodeDefaults, [nodeId]: optimistic } }));
    try {
      await invokeCmd<NodeDefaults>(COMMANDS.nodeDefaultsUpdate, { nodeId, patch });
      return null;
    } catch (e) {
      // 与 `updateEndpointDetail` 同样的理由：调用方要的是后端原话。
      console.error('[store] node_defaults_update failed', e);
      set((s) => {
        const current = s.nodeDefaults[nodeId];
        if (prev === undefined && current === optimistic) {
          const { [nodeId]: _dropped, ...rest } = s.nodeDefaults;
          return { nodeDefaults: rest };
        }
        return {
          nodeDefaults: {
            ...s.nodeDefaults,
            [nodeId]:
              rollbackPatched<NodeDefaults>(current, optimistic, prev ?? base, patch) ??
              current ??
              base,
          },
        };
      });
      return rejectionMessage(e);
    }
  },

  /**
   * 乐观复制 + 后台 invoke。同步返回 id，好让调用方（ProjectTree）能立刻激活新标签并马上
   * 开始重命名。
   *
   * id 在这里铸造并作为 `newId` 发出，后端采纳它（`db::nodes::duplicate` 不再自己铸）。这就是
   * 全部契约：一旦服务端回答了不同的 id，标签条、`activeEndpointId` 和进行中的重命名会全都
   * 指着那个谁都不拥有的乐观 id。`addNode` 靠信任返回的 id 解决同一个问题，但复制做不到：
   * 它的调用方在本次调用返回之前就已经对那个 id 采取行动了。
   */
  duplicateEndpoint: (id) => {
    const state = get();
    const original = state.nodes.find((n) => n.id === id);
    const originalDetail = state.endpointDetails[id];
    if (!original || !originalDetail) return null;
    const originalDefaults = state.nodeDefaults[id];
    const newId = uid();
    const now = Date.now();
    set((s) => {
      // 放在原节点旁边，而不是集合末尾：用户看不见的副本挨着它复制的东西很容易被漏掉。这与
      // 服务端 `db::nodes::duplicate` 的做法一致。
      const siblings = s.nodes
        .filter((n) => n.parentId === original.parentId)
        .sort((a, b) => a.sortOrder - b.sortOrder);
      const at = siblings.findIndex((n) => n.id === id);
      const shifted = s.nodes.map((n) =>
        n.parentId === original.parentId && n.sortOrder > original.sortOrder
          ? { ...n, sortOrder: n.sortOrder + 1 }
          : n,
      );
      return {
        nodes: [
          ...shifted,
          {
            ...original,
            id: newId,
            name: `${original.name} (副本)`,
            sortOrder: at + 1,
            createdAt: now,
            updatedAt: now,
          },
        ],
        endpointDetails: {
          ...s.endpointDetails,
          [newId]: { ...originalDetail, nodeId: newId },
        },
        // 副本沿用原件「停用了哪些上级条目」的那两列；没有配过的节点本就不在表里，
        // 与后端 `set_defaults` 只写这两列的形状一致。
        nodeDefaults: originalDefaults
          ? {
              ...s.nodeDefaults,
              [newId]: { ...originalDefaults, nodeId: newId },
            }
          : s.nodeDefaults,
      };
    });
    // `newId` 不是提示——它就是那一行的 id，服务端会采纳它。故这里 resolve 之后没有东西需要
    // 对齐：那份乐观行**就是**被写下去的那一行。只有失败才有活要干——删掉那个在别处已不存在的
    // 副本。
    invokeCmd<ResourceNode>(COMMANDS.nodesDuplicate, { id, newId }).catch((e) => {
      console.error('[store] nodes_duplicate failed', e);
      set((s) => {
        const nextDetails = { ...s.endpointDetails };
        delete nextDetails[newId];
        const nextDefaults = { ...s.nodeDefaults };
        delete nextDefaults[newId];
        return {
          nodes: s.nodes.filter((n) => n.id !== newId),
          endpointDetails: nextDetails,
          nodeDefaults: nextDefaults,
        };
      });
    });
    return newId;
  },
});
