import type { StateCreator } from 'zustand';
import type {
  ApiResponse,
  ResponseHistoryEntry,
  ScriptOutcome,
  StoredRequestSnapshot,
} from '@/types/domain';
import { uid } from '@/lib/utils';
import { COMMANDS, invokeCmd } from '@/lib/tauri-commands';
import type { AppState } from '../app-store';
import type { ApiResponseExample } from '../store-types';
import { DRAFT_ID_PREFIX } from '../store-types';
import { capUnfavorited } from './history-keep';

/**
 * ui-response —— **按标签存放**的当前响应与在途标记，加上按接口的历史与已存示例。
 *
 * 合成一个子工厂：一次发送依次写 `lastResponses[tabId].pending` → `lastResponses[tabId].response`
 * → `responseHistory`，拆开就把一个用户动作的三步散进三个文件。
 *
 * **响应为什么挂在标签上。** 响应区渲染在**当前标签**里，它是那个标签的工作区的一部分，
 * 故响应归那个标签所有：键是标签 id，界面按 `activeTabId` 取那一份。在途标记与响应是同一份
 * 状态，故它也按标签取：接口 A 上在途的请求不锁 B 的 Send 按钮。
 *
 * **标签关掉，那份响应就没了。** 这正是它与 `responseHistory` 的分工：后者是**落库**的历史条，
 * 跨重启留存；前者只是这一次运行里的状态。
 *
 * `responseHistory` 落盘（见 `addResponseHistory` / `loadResponseHistory`），这是本子工厂唯一
 * 接触 IPC 的理由；`responseExamples` 仍只在内存里。两者都由 CRUD 的删除动作在移除节点的同一次
 * `set()` 里剪掉——服务端级联已经删掉了 SQL 那一半。正因这种跨 slice 写入，它才是组合进
 * `ui-slice` 的子工厂而非独立 slice，见 `../ui-slice.ts`。
 */

/** FIFO 追加，受保留条数截断。 */
function appendCapped(
  prev: ResponseHistoryEntry[],
  entry: ResponseHistoryEntry,
  keep: number,
): ResponseHistoryEntry[] {
  return capUnfavorited([...prev, entry], keep);
}

/**
 * 把服务端读回的行并进历史条：按 id 去重、补上本地已有但回包里没有的行，再按内存路径同一套截断。
 *
 * **顺序。** `list_by_endpoint` 按 `created_at DESC` 回答，那是「最近在前」的*查询*要的顺序；
 * 而 store 的约定是最新在**末尾**——`appendCapped` 追加到尾部、丢头部，渲染时才反转。照抄回包
 * 会把两处都弄反：重开的 endpoint 画成最旧在前，且下一次发送丢的是最新行、SQLite 截掉的
 * 是最旧行。
 *
 * **取并集而非覆盖。** 回包是用户按下发送之前的快照，看不到此后到达的行（乐观行，或已被
 * append 换入的存储行）；乐观行一旦被清掉，`addResponseHistory` 的替换就找不到目标，响应
 * 留在数据库里，直到组件重挂载才可见。
 */
function mergeLoaded(
  rows: ResponseHistoryEntry[],
  local: ResponseHistoryEntry[],
  keep: number,
): ResponseHistoryEntry[] {
  const known = new Set(rows.map((r) => r.id));
  // 先反转再排序，不能只反转：sort 稳定，同一毫秒打戳的两行靠这个次序分出高下——正是服务端 `rowid DESC` 打破的那个平局。
  const merged = rows.slice().reverse();
  for (const row of local) {
    if (!known.has(row.id)) merged.push(row);
  }
  return capUnfavorited(
    merged.sort((a, b) => a.createdAt - b.createdAt),
    keep,
  );
}

/**
 * 一个标签上一次发送的传输进度。
 *
 * 它描述**正在发的那一次**，与 `response` 不同：后者是已经回来的那一份。响应落地时清掉它，
 * 否则进度条会停在 100%。
 */
export interface TabUploadProgress {
  /** 已交给传输层的请求体字节数。 */
  sentBytes: number;
  /** 请求体总字节数。 */
  totalBytes: number;
  /** 服务器自报已接收的字节数；它不回传标准化进度时为 `null`。 */
  serverReceivedBytes: number | null;
  /** 服务器自报的总字节数；它不回传标准化进度时为 `null`。 */
  serverTotalBytes: number | null;
}

/**
 * 一个标签（接口工作区）当前的那份响应 —— 四样东西合在一处。
 *
 * 它们**描述同一次调用**，故必须一起换：换响应就要换掉请求快照与脚本产出，
 * 反之亦然 —— 只换一半，响应区左右两栏就配错了同一次调用。
 */
export interface EndpointResponseState {
  /** 最近一次显示的响应。 */
  response: ApiResponse | null;
  /**
   * 那次响应对应的**请求**。与 `response` 同一刻写入，故两者描述同一次调用。它是解析之后的
   * 那一份：base URL 与路径已拼接、`{{var}}` 已替换、查询串已追加。
   *
   * 旧的历史行没有它，故可以是 `null`——界面据此不画请求侧栏。
   */
  request: StoredRequestSnapshot | null;
  /**
   * 最近一次发送的脚本产出（断言 / 日志 / 错误 / 写回的环境变量）。
   *
   * 与 `response` 同一刻写入，故两者永远描述同一次发送。没有脚本时为 null。
   */
  scriptOutcome: ScriptOutcome | null;
  /** 这个标签上有没有在途请求。 */
  pending: boolean;
  /**
   * 这一次发送的传输进度。`null` = 没有在传，或上一次发送已经收尾（响应落地时清掉）。
   *
   * 它与 `pending` 是两回事：`pending` 覆盖整次发送（含动态变量解析、脚本），进度只覆盖
   * 请求体在路上的那一段。
   */
  uploadProgress: TabUploadProgress | null;
}

export interface UiResponseState {
  /**
   * 每个标签当前的那份响应，键是标签 id。只在内存里：它是**这一次运行**的界面状态，不是落库的
   * 东西（落库的是 `responseHistory` 那张表，且那是另一套形状——存下来的行会被裁到 256 KiB，
   * 也不带脚本产出）。
   *
   * 份数不需要额外的闸：响应随标签走，标签关掉时那份一并回收（见 `slices/ui-tabs.ts` 的
   * `closeTab` 等动作），故这里的份数至多是「用户打开过、还没被关掉的标签数」。每份都带着
   * 一份响应体（上限是「响应体积上限」那个设置），故开着的标签多时内存也随之涨——这是明摆着
   * 的取舍，不是漏掉的闸。
   */
  lastResponses: Record<string, EndpointResponseState>;
  /**
   * 每个 endpoint 的发送历史，**最新在末尾**——`appendCapped` 写这个次序，
   * {@link mergeLoaded} 把服务端读回的行归一到它。只在渲染时反转，别处不许反。
   *
   * 来自 `response_history`，按 endpoint 读取，故 `draft:` 开头的 id 也会出现在这里：
   * 这种 id 从不落盘，这些行只随标签页存活。
   */
  responseHistory: Record<string, ResponseHistoryEntry[]>;
  responseExamples: Record<string, ApiResponseExample[]>;
}

export interface UiResponseActions {
  /**
   * 记一次发送到历史条并落盘。内存那一半必须**同步**：发送按钮的体验依赖历史行与响应同一刻
   * 出现，所以先插乐观行，落盘在其后 fire-and-forget。
   *
   * `request` 是那次发送出去的请求；它缺席时行里就没有请求侧栏可画。
   */
  addResponseHistory: (
    endpointId: string,
    response: ApiResponse,
    request?: StoredRequestSnapshot,
  ) => void;
  /**
   * 读单个 endpoint 的历史进 map。
   *
   * **按需、按 endpoint**：在 endpoint 标签页变为活动时触发，而不是开项目时读一整份——
   * 历史条只显示当前这个 endpoint 的至多十行。
   *
   * **失败软化。** 读不到就退化成空历史条，也就是持久化之前渲染器的状态；但不得落到
   * `bootstrapError`——那个 flag 表示启动已死，缺一个历史面板不算。
   */
  loadResponseHistory: (endpointId: string) => Promise<void>;
  /**
   * 删掉单个 endpoint 的**未收藏**历史，本地与服务端都删。
   *
   * 收藏的行留着：用户说它们永久保存，故「清空」这个动作只清自动保留的那部分。
   */
  clearResponseHistory: (endpointId: string) => Promise<void>;
  /**
   * 收藏或取消收藏一条历史行。
   *
   * 本地先改（星标立刻变），落盘在其后。落盘失败时本地仍显示收藏状态：用户标出的
   * 那一行不该因为一次写失败就从界面上消失。
   */
  setResponseHistoryFavorite: (id: string, favorite: boolean) => void;
  /**
   * 按新的保留条数裁一遍本地的历史列表。服务端改条数时已经裁过库里的行，故本地也要按同一条
   * 规则裁，否则界面会多显示库里已经没有的行。收藏的行两边都不动。
   */
  trimResponseHistory: (keep: number) => void;
  addResponseExample: (endpointId: string, response: ApiResponse) => string;
  deleteResponseExample: (endpointId: string, exampleId: string) => void;
  /**
   * 记下**某个标签**最近一次的响应与那次请求的快照。两个参数必须成对写：界面上的响应区左右
   * 两栏描述同一次调用，缺一半就成了「今天的请求配上一份旧的响应」。
   *
   * 换响应就换掉脚本产出：脚本产出**属于**那一次响应，回看一条历史响应时它并不存在（历史表里
   * 不存脚本结果），留着上一次发送的产出只会让人把两件事看成一件。发送路径因此先
   * `setLastResponse` 再 `setLastScriptOutcome`。
   */
  setLastResponse: (
    tabId: string,
    resp: ApiResponse | null,
    request?: StoredRequestSnapshot | null,
  ) => void;
  /** 记下某个标签最近一次发送的脚本产出。 */
  setLastScriptOutcome: (tabId: string, outcome: ScriptOutcome | null) => void;
  /** 标记某个标签上有没有在途请求。 */
  setRequestPending: (tabId: string, pending: boolean) => void;
  /**
   * 记下某个标签这一次发送的传输进度；`null` 清空。
   *
   * 调用点按 `signal.aborted` 过滤过期更新：被顶替的那次发送的最后一帧不该写进新的那一次。
   */
  setUploadProgress: (tabId: string, progress: TabUploadProgress | null) => void;
  /**
   * 把某个标签的那份运行态**搬**到另一个标签下。草稿接口保存后会换成新 id 的标签：
   * `saveDraftEndpoint` 先关掉草稿标签，再按新 id 开一个接口标签，而标签 id 就是这些表的键。
   * 故保存时要把当前响应、发送历史与已存示例一起搬过去，否则用户刚发出来（或草稿期间攒下）
   * 的内容在保存之后就没了。
   */
  moveResponse: (fromTabId: string, toTabId: string) => void;
}

export type UiResponse = UiResponseState & UiResponseActions;

/**
 * 标签还在不在：在 `openTabs` 里，或被 `switchProjectTabs` 暂存进了 `projectTabs`。
 * 换项目只是把标签暂存起来，切回来它还开着；那时仍在途的请求收尾时要把响应写进去。
 */
function hasTab(state: AppState, tabId: string): boolean {
  if (state.openTabs.some((t) => t.id === tabId)) return true;
  return Object.values(state.projectTabs).some((set) => set.tabs.some((t) => t.id === tabId));
}

/**
 * 写某个标签的那一份，但**只写还存在的标签**：关标签之后才到达的响应、pending 清理与进度
 * 事件都落在同一个 id 上，补键会让它重新出现在响应区。返回 `null` 表示这次不写。
 *
 * 标签刚打开、还没发过请求时它没有条目，四个字段从空值起步——否则界面读 `response`
 * 会拿到 `undefined` 而不是 `null`。
 */
function writeTabResponse(
  map: Record<string, EndpointResponseState>,
  live: boolean,
  tabId: string,
  patch: (prev: EndpointResponseState) => EndpointResponseState,
): Record<string, EndpointResponseState> | null {
  if (!live) return null;
  const prev = map[tabId] ?? {
    response: null,
    request: null,
    scriptOutcome: null,
    pending: false,
    uploadProgress: null,
  };
  return { ...map, [tabId]: patch(prev) };
}

export const createUiResponse: StateCreator<AppState, [], [], UiResponse> = (set) => ({
  // 空表：还没有任何标签发过请求。
  lastResponses: {},
  responseHistory: {},
  responseExamples: {},

  addResponseHistory: (endpointId, response, request) => {
    // 乐观行，先于任何 await 插入。id 由渲染侧生成，明显不是服务端 id，故下面的替换不可能与已存行用同一个 id。
    const provisional: ResponseHistoryEntry = {
      id: `pending:${uid()}`,
      endpointId,
      response,
      bodyTruncated: false,
      createdAt: Date.now(),
      isFavorite: false,
      ...(request ? { request } : {}),
    };
    set((s) => {
      const prev = s.responseHistory[endpointId] ?? [];
      return {
        responseHistory: {
          ...s.responseHistory,
          [endpointId]: appendCapped(prev, provisional, s.responseHistoryKeep),
        },
      };
    });

    // draft endpoint 只存在于渲染侧，没有 `nodes` 行给外键挂历史，服务端会拒收；它的历史继续在内存里累积。
    if (endpointId.startsWith(DRAFT_ID_PREFIX)) return;

    void invokeCmd<ResponseHistoryEntry>(COMMANDS.responseHistoryAppend, {
      endpointId,
      response,
      request: request ?? null,
    })
      .then((stored) => {
        // 返回的行才是实际落库的内容：body 可能被截到 256 KiB，`bodyJson` 一并丢弃。留着乐观行会让历史条把半份文档说成整个响应。
        set((s) => {
          const prev = s.responseHistory[endpointId];
          // 追加在途期间被清空（或已重新截断）：乐观行没了，没有可替换的目标。
          if (!prev?.some((e) => e.id === provisional.id)) return {};
          return {
            responseHistory: {
              ...s.responseHistory,
              [endpointId]: prev.map((e) => (e.id === provisional.id ? stored : e)),
            },
          };
        });
      })
      .catch((e: unknown) => {
        // 故意吞掉。发送已经成功、响应已经在屏上，把一次*历史*写入失败说成发送失败是对故障的错误描述；乐观行留着就是现有最好的答案。
        console.warn('[store] response history append failed', e);
      });
  },

  loadResponseHistory: async (endpointId) => {
    // draft endpoint 从不入库，没有可读的行；它的历史只随标签页存活。
    if (endpointId === '' || endpointId.startsWith(DRAFT_ID_PREFIX)) return;
    try {
      const rows = await invokeCmd<ResponseHistoryEntry[]>(COMMANDS.responseHistoryList, {
        endpointId,
      });
      // 并入而非赋值，理由见 `mergeLoaded`。不需要项目级守卫，这是按 endpoint 的作用域带来的
      // 结果而非侥幸：这里只动 `responseHistory[endpointId]`，迟到的回包仍属于那个 endpoint。
      set((s) => ({
        responseHistory: {
          ...s.responseHistory,
          [endpointId]: mergeLoaded(
            rows,
            s.responseHistory[endpointId] ?? [],
            s.responseHistoryKeep,
          ),
        },
      }));
    } catch (e) {
      console.warn('[store] response history load failed', e);
    }
  },

  clearResponseHistory: async (endpointId) => {
    set((s) => {
      const prev = s.responseHistory[endpointId];
      if (!prev) return {};
      // 收藏的行留着：服务端那条 `clear` 也只删未收藏的那些，两边必须一致。
      const kept = prev.filter((e) => e.isFavorite);
      if (kept.length === prev.length) return {};
      const next = { ...s.responseHistory };
      if (kept.length === 0) delete next[endpointId];
      else next[endpointId] = kept;
      return { responseHistory: next };
    });
    if (endpointId.startsWith(DRAFT_ID_PREFIX)) return;
    try {
      await invokeCmd<number>(COMMANDS.responseHistoryClear, { endpointId });
    } catch (e) {
      // 不回滚：这些行归服务端管，把它们放回历史条等于宣称文件里可能已经不存在的历史。
      // `ResponseHistory` 的 effect 会在下次打开该 endpoint 时重读幸存者。
      console.warn('[store] response history clear failed', e);
    }
  },

  setResponseHistoryFavorite: (id, favorite) => {
    // 本地先改：星标立刻变，不等一次 IPC。
    set((s) => {
      const next = { ...s.responseHistory };
      let hit = false;
      for (const [endpointId, entries] of Object.entries(s.responseHistory)) {
        if (!entries.some((e) => e.id === id)) continue;
        hit = true;
        next[endpointId] = entries.map((e) => (e.id === id ? { ...e, isFavorite: favorite } : e));
      }
      if (!hit) return {};
      return { responseHistory: next };
    });
    void invokeCmd<boolean>(COMMANDS.responseHistorySetFavorite, { id, favorite }).catch(
      (e: unknown) => {
        // 收藏是用户显式标出的意图，一次写失败不该让它从界面上消失；本地仍显示收藏状态，库里那一份等下一次落盘或重启后再说。
        console.warn('[store] response history favorite failed', e);
      },
    );
  },

  trimResponseHistory: (keep) => {
    set((s) => {
      const next: Record<string, ResponseHistoryEntry[]> = {};
      let changed = false;
      for (const [endpointId, entries] of Object.entries(s.responseHistory)) {
        const capped = capUnfavorited(entries, keep);
        next[endpointId] = capped;
        if (capped.length !== entries.length) changed = true;
      }
      if (!changed) return {};
      return { responseHistory: next };
    });
  },

  addResponseExample: (endpointId, response) => {
    const exampleId = uid();
    set((s) => {
      const prev = s.responseExamples[endpointId] ?? [];
      const example: ApiResponseExample = { ...response, id: exampleId };
      return {
        responseExamples: { ...s.responseExamples, [endpointId]: [...prev, example] },
      };
    });
    return exampleId;
  },
  deleteResponseExample: (endpointId, exampleId) =>
    set((s) => {
      const prev = s.responseExamples[endpointId];
      if (!prev) return {};
      const next = prev.filter((ex) => ex.id !== exampleId);
      if (next.length === prev.length) return {};
      return {
        responseExamples: { ...s.responseExamples, [endpointId]: next },
      };
    }),

  // 换响应就换掉脚本产出：脚本产出**属于**那一次响应，回看一条历史响应时它并不存在
  // （历史表里不存脚本结果），留着上一次发送的产出只会让人把两件事看成一件。
  setLastResponse: (tabId, resp, request) =>
    set((s) => {
      const lastResponses = writeTabResponse(s.lastResponses, hasTab(s, tabId), tabId, (prev) => ({
        response: resp,
        request: request ?? null,
        scriptOutcome: null,
        // 在途标记**不**跟着换：响应到达时 `handleSend` 的 finally 还没跑，清掉它会让 PendingState 先消失、然后才轮到响应出现。
        pending: prev.pending,
        // 响应到手 = 上传已经结束，进度条不该停在 100%。下一次发送会重新建立它。
        uploadProgress: null,
      }));
      return lastResponses ? { lastResponses } : {};
    }),
  setUploadProgress: (tabId, progress) =>
    set((s) => {
      const lastResponses = writeTabResponse(s.lastResponses, hasTab(s, tabId), tabId, (prev) => ({
        ...prev,
        uploadProgress: progress,
      }));
      return lastResponses ? { lastResponses } : {};
    }),
  setLastScriptOutcome: (tabId, outcome) =>
    set((s) => {
      const lastResponses = writeTabResponse(s.lastResponses, hasTab(s, tabId), tabId, (prev) => ({
        ...prev,
        scriptOutcome: outcome,
      }));
      return lastResponses ? { lastResponses } : {};
    }),
  setRequestPending: (tabId, pending) =>
    set((s) => {
      const lastResponses = writeTabResponse(s.lastResponses, hasTab(s, tabId), tabId, (prev) => ({
        ...prev,
        pending,
      }));
      return lastResponses ? { lastResponses } : {};
    }),
  moveResponse: (fromTabId, toTabId) =>
    set((s) => {
      if (fromTabId === toTabId) return {};
      const patch: Partial<UiResponseState> = {};
      const movedResponse = s.lastResponses[fromTabId];
      if (movedResponse) {
        const next = { ...s.lastResponses };
        delete next[fromTabId];
        next[toTabId] = movedResponse;
        patch.lastResponses = next;
      }
      const movedHistory = s.responseHistory[fromTabId];
      if (movedHistory) {
        const next = { ...s.responseHistory };
        delete next[fromTabId];
        next[toTabId] = [
          ...(next[toTabId] ?? []),
          ...movedHistory.map((entry) =>
            entry.endpointId === fromTabId ? { ...entry, endpointId: toTabId } : entry,
          ),
        ];
        patch.responseHistory = next;
      }
      const movedExamples = s.responseExamples[fromTabId];
      if (movedExamples) {
        const next = { ...s.responseExamples };
        delete next[fromTabId];
        next[toTabId] = [...(next[toTabId] ?? []), ...movedExamples];
        patch.responseExamples = next;
      }
      return patch;
    }),
});
