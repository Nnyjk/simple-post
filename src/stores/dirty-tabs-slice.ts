/**
 * 脏标签切片 —— 拥有那个队列：当关闭路径会丢掉草稿时，由它来斡旋「这些未保存的改动
 * 该怎么办」。
 *
 * 本切片的 state 只有 `pendingDirtyClose`（队列本身）。其余输入（`openTabs`、`dirtyTabIds`、
 * `endpointDrafts`、`activeTabId`）在 UI 切片里——队列只是它们之上的一层很薄的编排。
 *
 * 和其他切片一样，本切片只通过共享的 `AppState` 类型与 store 其余部分耦合，绝不直接 import
 * 另一个切片模块。跨切片动作（`closeTab`、`updateEndpointDetail`、`clearEndpointDraft`）
 * 通过 `get().…` 调用。
 */
import type { StateCreator } from 'zustand';
import type { AppState } from './app-store';
import { draftToPatch } from './slices/crud-helpers';

/** 脏标签切片拥有的 state。 */
export interface DirtyTabsSliceState {
  /**
   * 等待用户就未保存改动表态、之后才继续关闭的脏标签 id 批次。当某条关闭路径否则会丢掉草稿时，
   * 由 `requestClose*` 动作填充。DirtyCloseDialog 读它，一次处理一个标签。
   *
   * 对话框各按钮的语义（见 resolveDirtyClose）：
   *   - 「直接关闭」——关掉当前标签，并中止队列其余部分（用户其他脏标签保持打开）。
   *   - 「保存」——保存当前标签，然后前进到下一个。
   *   - 「全部保存」——保存队列里剩下的每一个标签，然后全部关掉。
   *
   * 非 endpoint 的标签（project / module / collection）只有在行内改名在途时才会「变脏」；关掉
   * 标签会强制行内输入失焦，从而触发它自己的提交——对这些种类来说「保存」路径实际上就是
   * 「直接关掉」。
   */
  pendingDirtyClose: { tabIds: string[]; index: number } | null;
}

/** 脏标签切片拥有的动作。 */
export interface DirtyTabsSliceActions {
  /**
   * 带脏守卫的关闭变体。若目标标签是脏的，动作会填充 `pendingDirtyClose`，让用户在真正关闭
   * 发生之前决定（丢弃 / 保存 / 全部保存）；若什么都不脏，立即关闭。
   *
   * `requestCloseTab` 是单个标签；`requestCloseOthers` 是「关掉除某个标签外的所有标签」；
   * `requestCloseAllTabs` 是「关掉所有标签」。单个的形式供标签上的 X 按钮和右键「关闭」项使用，
   * 批量形式供右键菜单的「关闭其他」/「关闭左侧」/「关闭右侧」/「关闭所有」使用。
   */
  requestCloseTab: (tabId: string) => void;
  /**
   * 关掉除 `exceptTabId` 之外的所有标签。不传 `exceptTabId` 时保留当前活动标签
   * （标签条末尾那个「关闭其他标签」按钮走的就是这条）；传了则以那个标签为基准
   * （右键菜单的「关闭其他」以**被右键的那个标签**为基准，而不是活动标签）。
   */
  requestCloseOthers: (exceptTabId?: string) => void;
  /** 关掉 `tabId` 左侧的所有标签（按标签条上的先后）。 */
  requestCloseLeft: (tabId: string) => void;
  /** 关掉 `tabId` 右侧的所有标签（按标签条上的先后）。 */
  requestCloseRight: (tabId: string) => void;
  requestCloseAllTabs: () => void;
  /**
   * 提交给定标签上未保存的编辑而不关闭它。对 endpoint 标签意味着通过 `updateEndpointDetail`
   * 应用 URL / method 草稿并清掉草稿；对 endpoint-draft 标签则真正保存草稿。
   * 返回这次保存是否成功；失败或保存期间又有新编辑时返回 `false`，调用方必须保留标签。
   */
  saveDirtyTab: (tabId: string) => Promise<boolean>;
  /**
   * 把 `pendingDirtyClose.index` 往前推一步，走到末尾则清空批次。
   * DirtyCloseDialog 的"保存" / "直接关闭" / "全部保存"按钮使用。
   *
   * `cancel` 是第四个动作：**不关闭任何标签**，只把批次清掉。用户关掉提示栏（点标题行的 ×
   * 或按 Esc）走的就是它 —— 关掉提示栏意味着用户改变了主意，不能顺手把他的未保存修改丢掉。
   *
   * 保存动作是异步的：只有当前标签真的保存成功才会关闭它；失败时批次停在原处、标签继续打开。
   */
  resolveDirtyClose: (action: 'cancel' | 'discard' | 'save' | 'saveAll') => Promise<void>;
  /** 把给定的标签 id 过滤成当前标脏的那些。请求关闭路径共用的内部助手。 */
  partitionDirty: (targetIds: string[]) => string[];
}

export type DirtyTabsSlice = DirtyTabsSliceState & DirtyTabsSliceActions;

/**
 * 关掉一批标签 —— 所有批量关闭动作（「关闭其他」/「关闭左侧」/「关闭右侧」/「关闭所有」）
 * 共用的实现。干净的那些立刻关掉；脏的那些排进队列，交给对话框问用户「这些未保存的修改
 * 怎么办」。
 */
function closeWithDirtyGuard(
  set: (partial: Partial<AppState>) => void,
  get: () => AppState,
  targetIds: string[],
): void {
  if (targetIds.length === 0) return;
  const dirty = get().partitionDirty(targetIds);
  for (const id of targetIds) {
    if (!dirty.includes(id)) get().closeTab(id);
  }
  if (dirty.length > 0) {
    set({ pendingDirtyClose: { tabIds: dirty, index: 0 } });
  }
}

export const createDirtyTabsSlice: StateCreator<AppState, [], [], DirtyTabsSlice> = (set, get) => {
  // 保存动作跨 await；连点「保存」不能并发跑同一批、更不能在第一次保存未落定时推进两次队列。
  let closing = false;

  return {
    // 启动时没有待关闭批次。DirtyCloseDialog 只在它变成非 null 时才挂载。
    pendingDirtyClose: null,

    // ---------- 带脏守卫的关闭路径 ----------
    // 上面那些不带守卫的 closeTab / closeAllTabs / closeSavedTabs 仍然导出：
    //   - `closeTab` 是「真的关掉」那个内部原语，对话框和 delete* 动作都调它。
    //   - `closeAllTabs` 在**确定**没有脏标签时很方便（例如新导入的数据把一切清空）。
    // WorkspaceTabs 标签条与右键菜单用的是 `requestClose*`，走脏守卫。

    /**
     * 内部助手——把某个关闭动作打算关掉的标签 id 列表分成「直接丢弃」的一批（干净标签）和
     * 「问用户」的一批（脏标签）。返回脏的那部分；干净的那些由调用方通过现成的 closeTab
     * 原语负责关闭。
     */
    partitionDirty: (targetIds: string[]) => {
      const state = get();
      const dirtySet = state.dirtyTabIds;
      return targetIds.filter((id) => dirtySet.has(id));
    },

    requestCloseTab: (tabId) => {
      const state = get();
      if (!state.openTabs.some((t) => t.id === tabId)) return;
      if (state.dirtyTabIds.has(tabId)) {
        // 脏——只为这一个打开对话框。不脏的快速路径在这里没有意义，因为没有别的标签要关。
        set({ pendingDirtyClose: { tabIds: [tabId], index: 0 } });
        return;
      }
      get().closeTab(tabId);
    },

    requestCloseOthers: (exceptTabId) => {
      const state = get();
      // 不传 `exceptTabId` 时保留活动标签 —— 标签条末尾那个「关闭其他标签」按钮走的就是
      // 这条。传了则以那个标签为基准 —— 右键菜单的「关闭其他」以被右键的那个标签为准。
      const keep = exceptTabId ?? state.activeTabId;
      const targetIds = state.openTabs.filter((t) => t.id !== keep).map((t) => t.id);
      closeWithDirtyGuard(set, get, targetIds);
    },

    requestCloseLeft: (tabId) => {
      const index = get().openTabs.findIndex((t) => t.id === tabId);
      if (index < 0) return;
      // 左侧 = 标签条上排在它前面的那些。
      const targetIds = get()
        .openTabs.slice(0, index)
        .map((t) => t.id);
      closeWithDirtyGuard(set, get, targetIds);
    },

    requestCloseRight: (tabId) => {
      const index = get().openTabs.findIndex((t) => t.id === tabId);
      if (index < 0) return;
      const targetIds = get()
        .openTabs.slice(index + 1)
        .map((t) => t.id);
      closeWithDirtyGuard(set, get, targetIds);
    },

    requestCloseAllTabs: () => {
      const targetIds = get().openTabs.map((t) => t.id);
      closeWithDirtyGuard(set, get, targetIds);
    },

    saveDirtyTab: async (tabId) => {
      const state = get();
      const tab = state.openTabs.find((t) => t.id === tabId);
      if (!tab) return true;
      if (tab.kind === 'endpoint-draft') {
        // 草稿没有已存行可 patch：必须先 `nodes_create` 落库，成功后才能丢弃草稿并关标签。
        // 旧实现把它当普通 endpoint 漏掉了，随后 `closeTab` 会把草稿整份删掉。
        return (await get().saveDraftEndpoint(tabId)) !== null;
      }
      if (tab.kind === 'endpoint' && state.endpointDrafts[tabId]) {
        // `saveDirtyTab` 把草稿应用到已存的 endpoint，然后清掉草稿。逻辑与 HttpTester 的 `handleSave` 相同，使对话框的「保存」与按钮的保存落出同样的结果。
        const draft = state.endpointDrafts[tabId]!;
        // 每个草稿字段都住在 `endpoint_details`，故 `updateEndpointDetail` 把草稿应用在那里而
        // 不是节点上：一次跨两张表的 `updateEndpoint` 正是这次划分要避免的——重命名一个 endpoint
        // 不该顺手改写请求配置。`draftToPatch` 与 HttpTester 的 Save 按钮用的是同一份映射。
        const patch = draftToPatch(draft);
        if (Object.keys(patch).length > 0) {
          const rejected = await get().updateEndpointDetail(tabId, patch);
          if (rejected !== null) return false;
        }
        const latest = get().endpointDrafts[tabId];
        if (latest === undefined) return true;
        if (latest !== draft) {
          // 保存期间又改了草稿：刚写进去的是旧快照，不能把新的未保存编辑顺手清掉。
          // 保留标签与草稿，用户再点保存才会把新值写进去。
          return false;
        }
        get().clearEndpointDraft(tabId);
        return true;
      }
      // project / module / collection / settings —— 脏状态来自一次在途的行内改名。关掉标签
      // （下一步）会卸载编辑器，失焦就会触发它自己的提交，故 `saveDirtyTab` 无事可做。
      return true;
    },

    resolveDirtyClose: async (action) => {
      const state = get();
      const batch = state.pendingDirtyClose;
      if (!batch) return;
      const currentId = batch.tabIds[batch.index];
      if (!currentId) {
        set({ pendingDirtyClose: null });
        return;
      }
      if (action === 'cancel') {
        // 用户关掉了提示栏（点标题行的 × 或按 Esc）—— 他改主意了，这一批标签一个都不该关，
        // 未保存的修改也要原样留着。故这里只清空批次，不碰任何标签。
        set({ pendingDirtyClose: null });
        return;
      }
      if (action === 'discard') {
        // 不保存直接关掉当前标签，并中止队列其余部分。用户其他脏标签保持打开，免得别的内容没经过他同意就丢掉。
        state.closeTab(currentId);
        set({ pendingDirtyClose: null });
        return;
      }
      if (closing) return;
      closing = true;
      try {
        if (action === 'saveAll') {
          // 逐个保存队列里剩下的标签；中间任何一个失败都停在那里，不能关掉没存下来的标签。
          for (let i = batch.index; i < batch.tabIds.length; i++) {
            const tabId = batch.tabIds[i];
            const ok = await get().saveDirtyTab(tabId);
            if (!ok) {
              set({ pendingDirtyClose: { tabIds: batch.tabIds, index: i } });
              return;
            }
            if (get().pendingDirtyClose !== batch) return;
            get().closeTab(tabId);
          }
          set({ pendingDirtyClose: null });
          return;
        }
        // action === 'save' —— 只处理当前标签；保存成功后它可能已经自行关了草稿标签并打开新接口。
        const ok = await get().saveDirtyTab(currentId);
        if (!ok) {
          set({ pendingDirtyClose: { tabIds: batch.tabIds, index: batch.index } });
          return;
        }
        if (get().pendingDirtyClose !== batch) return;
        get().closeTab(currentId);
        const nextIndex = batch.index + 1;
        if (nextIndex >= batch.tabIds.length) {
          set({ pendingDirtyClose: null });
        } else {
          set({ pendingDirtyClose: { tabIds: batch.tabIds, index: nextIndex } });
        }
      } finally {
        closing = false;
      }
    },
  };
};
