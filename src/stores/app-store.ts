/**
 * Simple Post —— 全局 store（Zustand 桶文件）。
 *
 * **选择器规则（硬约束）。** Zustand v5 用 `Object.is` 比较选择器的返回值，任何返回新分配值
 * 的选择器（`.map`、`.filter`、`.sort`、展开等）都会让消费它的组件陷入无限重渲染。
 *   - ✅ 允许：返回 state 原始引用或单个 `.find()` 的结果。
 *   - ❌ 禁止：一切会分配新值的写法（`.filter(...)`、`[...s.endpoints]`、`.sort(...)`）。
 *
 * 需要派生数组的过滤 / 排序 / 分组必须放在消费组件里用 `useMemo` 做。下面导出的几个
 * `useActive*` 就是标准范式。
 *
 * **切片。** store 由六个 slice 工厂组合而成，每个管一块范围明确的状态。工厂是纯函数，
 * 接受标准 `(set, get, store)` 三元组，返回 state + actions 的部分对象，
 * `create<AppState>((set, get, store) => ({ ...createXxxSlice(...) }))` 把它们并进同一个底层 store。
 *
 * 每个切片只拥有自己声明的 state 和改动这些 state 的动作；只通过共享的 `AppState` 类型与
 * store 其余部分耦合，绝不直接 import 另一个切片模块；跨切片读用 `get()`，写用 `set()`。
 *
 * 加新功能时挑最合适的那个切片扩展；是完全新的关注点就新建切片文件，并把它的工厂追加到下面。
 */

import { useMemo } from 'react';
import { create } from 'zustand';
import { createBootstrapSlice } from './bootstrap-slice';
import { createCrudSlice } from './crud-slice';
import { createDirtyTabsSlice } from './dirty-tabs-slice';
import { createDynamicSlice } from './dynamic-slice';
import { createUiSlice } from './ui-slice';
import { createMcpSlice } from './mcp-slice';
import { createUpdateSlice } from './update-slice';
import { createAuthSlice } from './auth-slice';
import type { DraftEndpoint } from './store-types';
import type { EndpointDetail, ResourceNode } from '@/types/domain';
import { saveLastProjectId, saveRememberedEnvironmentId } from './slices/ui-prefs';

// 由各切片的交集组合出 AppState。各切片工厂同时导出自己的 `*Slice` 类型与 `create*` 函数；
// 这里用 `*Slice` 类型（而非 `ReturnType<typeof create*>`）是为了更好的 IDE hover。
import type { BootstrapSlice } from './bootstrap-slice';
import type { CrudSlice } from './crud-slice';
import type { DirtyTabsSlice } from './dirty-tabs-slice';
import type { DynamicSlice } from './dynamic-slice';
import type { UiSlice } from './ui-slice';
import type { McpSlice } from './mcp-slice';
import type { UpdateSlice } from './update-slice';
import type { AuthSlice } from './auth-slice';

/** 组合后的 AppState —— 八个切片的交集。 */
export type AppState = BootstrapSlice &
  CrudSlice &
  DirtyTabsSlice &
  DynamicSlice &
  UiSlice &
  McpSlice &
  UpdateSlice &
  AuthSlice;

/**
 * 组合后的 Zustand store。各切片工厂拿到同一个 `(set, get, store)` 三元组，读写的都是同一个
 * 底层 store 实例——跨切片动作就是这么实现的。
 */
export const useAppStore = create<AppState>()((set, get, store) => ({
  ...createBootstrapSlice(set, get, store),
  ...createCrudSlice(set, get, store),
  ...createDirtyTabsSlice(set, get, store),
  ...createDynamicSlice(set, get, store),
  ...createUiSlice(set, get, store),
  ...createMcpSlice(set, get, store),
  ...createUpdateSlice(set, get, store),
  ...createAuthSlice(set, get, store),
}));

/**
 * 启动后的自动更新检查。`loaded` 翻真意味着第一层 `bootstrap()` 落地，此时再问更新：
 * 它排在启动画面之后，慢也不会拖住首帧。
 *
 * 触发点放在订阅而不是 `bootstrap()` 里：`bootstrap()` 另有重试入口，而 `loaded` 只有一处写，
 * 订阅因此对两条路径都恰好触发一次。检查本身静默——24 小时节流与「失败不弹窗」都在
 * `autoCheckUpdate` 里。
 */
useAppStore.subscribe((state, prev) => {
  if (state.loaded && !prev.loaded) void state.autoCheckUpdate();
});

/**
 * 「我正在哪个项目里干活」是渲染层的会话事实：刷新后据此回到那个项目。
 *
 * **订阅而不是在各个动作里写。** `activeProjectId` 有三条改法：`openProject` /
 * `setActiveProject`（命令面板跨项目跳接口走的是后者）与 `deleteProject`（删掉在前面的项目时
 * 把用户送到幸存的那个）。漏掉任何一条，记住的项目就会与实际所在的项目脱节。
 *
 * 订阅还顺带把**回滚**算进去：`deleteProject` 失败时 `set(snapshot)` 改回 `activeProjectId`，
 * 这里跟着写回记住的值；写在乐观 `set()` 里则做不到——那次写入发生在 IPC 成功之前。
 */
useAppStore.subscribe((state, prev) => {
  if (state.activeProjectId !== prev.activeProjectId) {
    saveLastProjectId(state.activeProjectId);
  }
});

/**
 * 「在这个项目里用哪个环境」是渲染层的会话事实：刷新后据此停在同一个环境。
 *
 * **订阅而不是在各个动作里写。** `activeEnvironmentId` 有好几条改法：切换项目
 * （`setActiveProject`）、切换环境（`setCurrentEnvironment`）、删除当前环境
 * （`deleteEnvironment` 回落到默认环境）、重新加载工作区（`reloadWorkspace` 补齐那个窗口）。
 * 漏掉任何一条，记住的环境就会与实际所在的环境脱节。
 *
 * **当前环境为空时不写。** 启动那一个窗口里环境列表还没读到，`setActiveProject` 只能把当前
 * 环境清成空串（`''` 是「还没定」哨兵）；那一下若也写进去，记住的那个环境就被抹掉了。
 *
 * 不在项目里时也不写：`activeProjectId` 为空串说明「不在任何项目里」，而记住的那个环境是
 * 「在这个项目里用哪个」，退出项目不该把它抹掉。
 */
useAppStore.subscribe((state, prev) => {
  if (
    state.activeProjectId === prev.activeProjectId &&
    state.activeEnvironmentId === prev.activeEnvironmentId
  ) {
    return;
  }
  if (state.activeProjectId === '') return;
  if (state.activeEnvironmentId === '') return;
  saveRememberedEnvironmentId(state.activeProjectId, state.activeEnvironmentId);
});

// ---------- 选择器 ----------
// 下面每个选择器都返回 state 原始引用或单个 `.find()` 的结果。不要加会分配新数组 / 对象的
// selector——在 Zustand v5 下会无限重渲染。

/**
 * 当前活动项目；`bootstrap()` 还没跑完时为 `undefined`（后端数据到达前的首次渲染）。
 * 调用方必须容忍 `undefined` 并渲染加载态。
 */
export const useActiveProject = () =>
  useAppStore((s) => s.projects.find((p) => p.id === s.activeProjectId));

export const useActiveEnvironment = () =>
  useAppStore((s) => s.environments.find((e) => e.id === s.activeEnvironmentId));

/**
 * 活动**已存** endpoint 背后的节点，或 `null`。只回答「`nodes` 里的一行」：未保存的 draft
 * endpoint 只存在于 `draftEndpoints`，故这里对它返回 `null`，且是设计如此。要**渲染**
 * endpoint 的调用方应该用 [`useActiveEndpointResource`]，它用同一种形状回答两种存储形式。
 *
 * 只有一个选择器，而不是 join 出来的 `{ node, detail }` 对象：Zustand v5 用 `Object.is` 比较
 * 选择器结果，在这里新建对象意味着每次写 store 都返回新引用。两半都是稳定引用，需要配对的
 * 调用方在自己的 `useMemo` 里 join。
 */
export const useActiveEndpoint = () =>
  useAppStore((s) => {
    // 活动标签是 endpoint 时优先用它——它与 `setActiveEndpoint` 保持同步，即使存在陈旧引用也反映用户实际选中的那个。
    const activeTab = s.openTabs.find((t) => t.id === s.activeTabId);
    const id = activeTab?.kind === 'endpoint' ? activeTab.id : s.activeEndpointId;
    if (!id) return null;
    const node = s.nodes.find((n) => n.id === id);
    return node && node.kind === 'endpoint' ? node : null;
  });

// ---------------------------------------------------------------------------
//  endpoint 资源——已存行或内存草稿，统一一种形状
// ---------------------------------------------------------------------------

/**
 * 当前标签显示的 endpoint，不论它是否已保存。
 *
 * **为什么不能只用上面那两个选择器。** 新建 endpoint 在保存前不写任何东西：它只是内存里的
 * `DraftEndpoint`（见 `slices/ui-draft-endpoints.ts`），既没有 `nodes` 条目也没有
 * `endpoint_details` 行，上面两个选择器对它都回答「没有」。补上缺的那两半，草稿就能以
 * **同一种形状**出现在消费方面前：HTTP 测试器只需一条代码路径，未保存的 endpoint 也能用
 * 同样的编辑器、同样的校验、同样的 cURL 预览来调试。
 *
 * 刻意**不**补的是 `params` / `headers` / `body`：它们在 `endpointDrafts[draftId]` 里，
 * 用同一个 id 作键，且是对本函数返回的 detail 的补丁语义。测试器已有的叠加
 * （`draft?.params ?? detail?.params ?? []`）因此原样就能取到。
 *
 * 分配发生在 `useMemo` 里，绝不在选择器里——见本文件顶部的硬约束。
 */
export function useActiveEndpointResource():
  | { id: string; isDraft: true; node: ResourceNode; detail: EndpointDetail }
  | { id: string; isDraft: false; node: ResourceNode; detail: EndpointDetail }
  | null {
  const tabKind = useAppStore((s) => s.openTabs.find((t) => t.id === s.activeTabId)?.kind);
  const savedNode = useAppStore((s) =>
    s.activeTabId
      ? (s.nodes.find((n) => n.id === s.activeTabId && n.kind === 'endpoint') ?? null)
      : null,
  );
  const savedDetail = useAppStore((s) =>
    s.activeTabId ? s.endpointDetails[s.activeTabId] : undefined,
  );
  const draft = useAppStore((s) => (s.activeTabId ? s.draftEndpoints[s.activeTabId] : undefined));

  return useMemo(() => {
    if (tabKind === 'endpoint-draft') {
      // 文档已消失的 draft 标签（被丢弃或被下方清扫剪掉）没东西可显示。`null` 是诚实的答案，调用方的空状态会接住它。
      if (!draft) return null;
      return { id: draft.id, isDraft: true, node: draftNode(draft), detail: draftDetail(draft) };
    }
    if (tabKind === 'endpoint') {
      if (!savedNode || !savedDetail) return null;
      return { id: savedNode.id, isDraft: false, node: savedNode, detail: savedDetail };
    }
    return null;
  }, [tabKind, savedNode, savedDetail, draft]);
}

/**
 * 把草稿呈现为一棵树节点行。草稿不在 `nodes` 里，保存之前也永远不会在，故 `sortOrder` 是
 * 占位值——真正写入这行时由 `addNode` 分配。`updatedAt` 照抄 `createdAt`。
 */
function draftNode(d: DraftEndpoint): ResourceNode {
  return {
    id: d.id,
    rootId: d.rootId,
    parentId: d.parentId,
    kind: 'endpoint',
    name: d.name,
    description: d.description,
    sortOrder: 0,
    createdAt: d.createdAt,
    updatedAt: d.createdAt,
  };
}

/**
 * 把草稿的文档字段呈现为 `EndpointDetail`。`params` / `headers` / `body` 故意从空开始——
 * 见 `useActiveEndpointResource` 的说明：它们并没有「丢」，请求配置编辑器会写进同一 id 下的
 * `endpointDrafts`，而 `saveDraftEndpoint` 把两半合并成它最终写入的那一行。`pathParams` 同理。
 */
function draftDetail(d: DraftEndpoint): EndpointDetail {
  return {
    nodeId: d.id,
    method: d.method,
    protocol: 'http',
    graphql: null,
    url: d.url,
    baseUrlOverride: d.baseUrlOverride,
    params: [],
    pathParams: [],
    headers: [],
    body: { mode: 'none', content: '' },
    auth: d.auth,
    docs: d.docs,
    tags: d.tags,
    responses: [],
  };
}

// ---------- 面向消费方的类型再导出 ----------
// 各切片把类型声明在自己的工厂旁边；这个桶再导出消费方直接从 `@/stores/app-store` 引入的那些，
// 调用点（`type TabKind`、`type OpenTab`、`type NewType` 等）不必改去认新的切片模块。

export type { Theme, RequestSettings } from './store-types';
export type { NewDraftKind, TabKind, SettingsCategoryId } from './store-types';
export type { OpenTab, EndpointDraft, NewItemDraft, ApiResponseExample } from './store-types';
export type { DraftEndpoint } from './store-types';
export {
  SETTINGS_TAB_ID,
  DRAFT_ID_PREFIX,
  DYNAMIC_TAB_ID_PREFIX,
  dynamicTabId,
  dynamicTabProjectId,
  UNTITLED_ENDPOINT_NAME,
} from './store-types';
