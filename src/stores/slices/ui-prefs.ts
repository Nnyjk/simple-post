import type { StateCreator } from 'zustand';
import themeBoot from '@/lib/theme-boot';
import { resolveGithubMirror, type GithubMirrorId } from '@/lib/github-mirror';
import { COMMANDS, invokeCmd } from '@/lib/tauri-commands';
import type { AppState } from '../app-store';
import type { RequestSettings, Theme } from '../store-types';
import { clampHistoryKeep, RESPONSE_HISTORY_KEEP_DEFAULT } from './history-keep';

export {
  clampHistoryKeep,
  parseHistoryKeepDraft,
  RESPONSE_HISTORY_KEEP_DEFAULT,
  RESPONSE_HISTORY_KEEP_MAX,
} from './history-keep';

/**
 * ui-prefs —— 主题与出站请求旋钮。两者的存法不同，且是有意的：
 *
 * - **主题**只在渲染层有意义，故留在 localStorage。
 * - **请求旋钮**（超时 / 跟随重定向 / 最大响应体积）决定每一次外发请求的形态，故存在
 *   `preferences` 表的 `request_settings` 行里——那是后端读得到的地方。MCP 侧发请求时读的是
 *   同一行，故界面上把超时调成 5 秒，AI 客户端发出去也是 5 秒。
 *
 * localStorage 助手保持模块私有：store 之外不该写这个 key（键名 `simple-post:prefs` 定义在
 * `src/lib/theme-boot/index.ts`）。**读**的那一半与「什么算合法主题」也在那里——它同时被
 * `index.html` 的首帧脚本与界面读，写不出第二份去。
 */

/**
 * store 读到的偏好。`theme` 存的是 localStorage 里的原始取值，**未经校验**：用户可以手改
 * localStorage，存进来的名字也可能不在合法集合里。合不合法由 `themeBoot.resolveTheme` 判定。
 */
interface StorePrefs {
  theme?: string;
  lastProjectId?: string;
  requestSettings?: Partial<RequestSettings>;
  /** 每个项目「本客户端上次用的环境」：`projectId → environmentId`。 */
  currentEnvByProject?: Record<string, string>;
  /** 上次成功检查更新的时刻（ISO）。自动检查按它做 24 小时节流。 */
  lastUpdateCheckAt?: string;
  /** 用户点过「稍后再说」的版本号。同一个版本不再出现在顶栏。 */
  dismissedUpdateVersion?: string;
  /** 运行中应用自报的版本号。设置卡片常显它，且「有没有新版」与它比。 */
  currentVersion?: string;
  /** 启动后是否自动检查更新。缺省（键不存在）为 `true`。 */
  autoCheckUpdates?: boolean;
  /** GitHub 镜像 id（`GithubMirrorId` 的原始取值，**未经校验**）。 */
  githubMirror?: string;
}

function loadPrefs(): StorePrefs {
  if (typeof window === 'undefined') return {};
  try {
    return themeBoot.parsePrefs(window.localStorage.getItem(themeBoot.PREFS_KEY)) as StorePrefs;
  } catch {
    return {};
  }
}

function savePrefs(prefs: StorePrefs): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(themeBoot.PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // localStorage 可能被禁用（隐私模式、配额）；静默忽略。
  }
}

const initialPrefs = loadPrefs();
/**
 * 初始主题。存下来的取值先经 `resolveTheme` 校验，非法值（手改坏的、不在合法集合里的）回落成
 * 缺省的 `dark`。**校验不能省**：少了它，store 会把非法取值当主题存下，而 `useIsDark` 只认
 * `dark` 与 `light`，其余一律按「跟系统」处理。
 */
const initialTheme: Theme = themeBoot.resolveTheme(initialPrefs.theme);

/** 读出上次停留的项目 id。空串表示「上次不在任何项目里」，刷新后因此回到欢迎页。 */
export function readLastProjectId(): string {
  return loadPrefs().lastProjectId ?? '';
}

/**
 * 记住用户当前停留的项目。空串是「不在任何项目里」，故它删掉这个键而不是存一个空值——
 * 空值与「没记过」在读回来时无法区分。
 */
export function saveLastProjectId(id: string): void {
  const prefs = loadPrefs();
  if (id) {
    prefs.lastProjectId = id;
  } else {
    delete prefs.lastProjectId;
  }
  savePrefs(prefs);
}

/**
 * 读出本客户端在某个项目里上次用的环境 id。空串表示「没记住过」——调用方据此改用那个项目的
 * 默认环境（最早创建的那个）。
 *
 * 「当前环境」是客户端的实时状态，不是库里的数据：web 端多个人各切各的，谁切了都不影响别人。
 * 它之所以还要记住，是为了让**同一个**客户端刷新页面后停在原处。
 */
export function readRememberedEnvironmentId(projectId: string): string {
  if (!projectId) return '';
  return loadPrefs().currentEnvByProject?.[projectId] ?? '';
}

/**
 * 记住本客户端在某个项目里当前用的环境。空串表示「这个项目没有当前环境」，故它删掉这一条
 * 而不是存一个空值——空值与「没记过」在读回来时无法区分。
 */
export function saveRememberedEnvironmentId(projectId: string, envId: string): void {
  if (!projectId) return;
  const prefs = loadPrefs();
  const map = { ...(prefs.currentEnvByProject ?? {}) };
  if (envId) {
    map[projectId] = envId;
  } else {
    delete map[projectId];
  }
  prefs.currentEnvByProject = map;
  savePrefs(prefs);
}

/**
 * 读出更新相关的两条偏好。空串表示「没有记录」，调用方据此判定「该检查了」/「没有忽略任何版本」。
 *
 * 这两条与主题、上次项目、当前环境同住一份 `simple-post:prefs`，故写入必须**合并**：
 * 整份替换会把另外三样一起抹掉。
 */
export function readUpdatePrefs(): {
  lastCheckedAt: string;
  dismissedVersion: string;
  pinnedVersion: string;
  autoCheckUpdates: boolean;
} {
  const prefs = loadPrefs();
  return {
    lastCheckedAt: prefs.lastUpdateCheckAt ?? '',
    dismissedVersion: prefs.dismissedUpdateVersion ?? '',
    pinnedVersion: prefs.currentVersion ?? '',
    // 键不存在就是「没关过」：默认开着。
    autoCheckUpdates: prefs.autoCheckUpdates !== false,
  };
}

/** 记下这次成功检查的时刻，供 `dueForCheck` 判定下一次自动检查。 */
export function saveLastUpdateCheckAt(iso: string): void {
  savePrefs({ ...loadPrefs(), lastUpdateCheckAt: iso });
}

/** 记住用户忽略掉的版本。空串是「没有忽略任何版本」，故它删掉这个键。 */
export function saveDismissedUpdateVersion(version: string): void {
  const prefs = loadPrefs();
  if (version) {
    prefs.dismissedUpdateVersion = version;
  } else {
    delete prefs.dismissedUpdateVersion;
  }
  savePrefs(prefs);
}

/**
 * 钉住「当前版本」。空串是「还不知道」，故它删掉这个键而不是存一个空值。
 *
 * 这条与「记住的项目」「每个项目上次用的环境」同住一份偏好，故写入必须合并。
 */
export function savePinnedVersion(version: string): void {
  const prefs = loadPrefs();
  if (version) {
    prefs.currentVersion = version;
  } else {
    delete prefs.currentVersion;
  }
  savePrefs(prefs);
}

/** 记住「启动时自动检查更新」这个开关。开是缺省，故打开时删键而不是存一个 `true`。 */
export function saveAutoCheckUpdates(enabled: boolean): void {
  const prefs = loadPrefs();
  if (enabled) {
    delete prefs.autoCheckUpdates;
  } else {
    prefs.autoCheckUpdates = false;
  }
  savePrefs(prefs);
}

/** 读出 GitHub 镜像。存下来的取值要过 `resolveGithubMirror`，非法值回落直连。 */
export function readGithubMirror(): GithubMirrorId {
  return resolveGithubMirror(loadPrefs().githubMirror);
}

/** 记住 GitHub 镜像。直连是缺省，故它删键而不是存一个 `'direct'`。 */
export function saveGithubMirror(id: GithubMirrorId): void {
  const prefs = loadPrefs();
  if (id === 'direct') {
    delete prefs.githubMirror;
  } else {
    prefs.githubMirror = id;
  }
  savePrefs(prefs);
}

/**
 * 请求旋钮的默认值。**与后端 `RequestSettings::default()` 相同**（超时 30 秒、跟随重定向、
 * 最大响应 5120 KB，TLS 四项全为缺省）——两侧的缺省值必须是同一个数。
 */
export const REQUEST_SETTINGS_DEFAULTS: RequestSettings = {
  timeoutMs: 30_000,
  followRedirects: true,
  maxResponseSizeKb: 5_120,
  tls: {
    skipVerify: false,
    caCertificatePath: null,
    clientCertificatePath: null,
    clientKeyPath: null,
  },
};

/** 接口工作面的两种模式：工作（编辑并发送）与文档（只读展示定义与示例）。 */
export type EndpointSurface = 'work' | 'docs';

export interface UiPrefsState {
  theme: Theme;
  /**
   * 各接口的工作面（工作 / 文档）。会话内有效、不落盘：它是这一次阅读的姿势，不是接口
   * 自己的属性，也不该跟着接口存进库里。按接口记，是因为「我在看这个接口的文档」不该
   * 顺带把下一个打开的接口也变成只读面。缺席即 `work`。
   */
  endpointSurfaces: Record<string, EndpointSurface>;
  requestSettings: RequestSettings;
  /**
   * 每个接口保留多少条**未收藏**的发送历史。存在后端的 `preferences` 表里
   * （`response_history.keep` 行）：库里裁历史时读的是同一份，故界面上改成 50，库里也留 50 条。
   */
  responseHistoryKeep: number;
  /**
   * 发布页与发布说明里的 GitHub 链接走哪个镜像。检查更新不受影响（它直连
   * `api.github.com`）——镜像只改写用户点开去读的链接。
   */
  githubMirror: GithubMirrorId;
}

export interface UiPrefsActions {
  setTheme: (t: Theme) => void;
  setEndpointSurface: (endpointId: string, surface: EndpointSurface) => void;
  updateRequestSettings: (patch: Partial<RequestSettings>) => void;
  /** 改保留条数。服务端会立刻按新条数裁一遍库里的行，本地列表也随之裁。 */
  updateResponseHistoryKeep: (keep: number) => void;
  setGithubMirror: (id: GithubMirrorId) => void;
}

export type UiPrefs = UiPrefsState & UiPrefsActions;

/**
 * 读一次请求旋钮，并把 localStorage 里的 `requestSettings` 那份一次性迁进库。
 *
 * - 迁移只做一次：写库成功后删掉 localStorage 里的旧字段，故它不会在之后的一次启动里盖掉用户在界面上新选的值；写库失败时保留旧值，下次启动再迁一次。
 * - 返回值总是完整的设置：后端那一行可能只存了部分字段（`RequestSettings` 的每个字段都是 `#[serde(default)]`），缺的那几项用默认值补上；TLS 那一组要**逐字段**补。
 */
export async function loadRequestSettings(): Promise<RequestSettings> {
  const legacy = loadPrefs().requestSettings;
  if (legacy) {
    // TLS 那一组逐字段合并：localStorage 里的旧值可能只存了其中一项，直接铺开会把另外三项发成 `undefined`，后端收到后按缺省值存下。
    const next: RequestSettings = {
      ...REQUEST_SETTINGS_DEFAULTS,
      ...legacy,
      tls: { ...REQUEST_SETTINGS_DEFAULTS.tls, ...legacy.tls },
    };
    try {
      await invokeCmd(COMMANDS.requestSettingsUpdate, { patch: next });
      const prefs = loadPrefs();
      delete prefs.requestSettings;
      savePrefs(prefs);
    } catch (e: unknown) {
      console.error('[store] request settings migration failed', e);
    }
  }
  const stored = await invokeCmd<RequestSettings>(COMMANDS.requestSettingsGet).catch(
    (e: unknown) => {
      console.warn('[store] request settings unavailable', e);
      return REQUEST_SETTINGS_DEFAULTS;
    },
  );
  return {
    ...REQUEST_SETTINGS_DEFAULTS,
    ...stored,
    tls: { ...REQUEST_SETTINGS_DEFAULTS.tls, ...stored?.tls },
  };
}

/**
 * 读一次「每个接口保留多少条未收藏历史」，行缺失时用缺省值。读不到（后端没有这个设置、
 * 库被换掉）时退回缺省值：这个数只是历史条的上限，读不出来不该让界面空着。
 */
export async function loadResponseHistoryKeep(): Promise<number> {
  const stored = await invokeCmd<number>(COMMANDS.responseHistoryKeepGet).catch((e: unknown) => {
    console.warn('[store] response history keep unavailable', e);
    return RESPONSE_HISTORY_KEEP_DEFAULT;
  });
  return clampHistoryKeep(stored);
}

export const createUiPrefs: StateCreator<AppState, [], [], UiPrefs> = (set, get) => {
  // 请求设置在后端是**全量替换**：两次快速修改若并发发出，后一次可能先到、前一次后到，
  // 库里最终留下的是旧的整份设置。按调用顺序串行发送，每次发的是调用当时合并出的完整值。
  let settingsWrite: Promise<void> = Promise.resolve();
  // 保留条数同理：串行写，保证服务端裁剪顺序与界面最后一次选择一致。
  let keepWrite: Promise<void> = Promise.resolve();
  return {
    theme: initialTheme,
    endpointSurfaces: {},
    requestSettings: REQUEST_SETTINGS_DEFAULTS,
    responseHistoryKeep: RESPONSE_HISTORY_KEEP_DEFAULT,
    githubMirror: readGithubMirror(),

    /** 换某个接口的工作面。会话内有效，不写偏好；回到 `work` 即删掉这一条。 */
    setEndpointSurface: (endpointId, surface) =>
      set((s) => {
        // 回到 `work` 就删掉这一条：缺席与 `'work'` 同义，留着只会让映射无限长。
        if (surface === 'work') {
          if (!(endpointId in s.endpointSurfaces)) return {};
          const next = { ...s.endpointSurfaces };
          delete next[endpointId];
          return { endpointSurfaces: next };
        }
        return { endpointSurfaces: { ...s.endpointSurfaces, [endpointId]: surface } };
      }),
    /**
     * 换主题。只写 localStorage——主题是渲染层的事，后端读不到也不需要。
     *
     * 合并而不是整份替换：这份偏好里还有「上次停留的项目」，整份替换会把它抹掉，于是换一次
     * 主题就让刷新后回到欢迎页。
     */
    setTheme: (t) => {
      set({ theme: t });
      savePrefs({ ...loadPrefs(), theme: t });
    },
    /** 换 GitHub 镜像。合并写回偏好，`direct` 时删键。 */
    setGithubMirror: (id) => {
      set({ githubMirror: id });
      saveGithubMirror(id);
    },
    /**
     * 改请求旋钮。本地副本立刻更新（界面不等 IPC），同时把**完整设置**写进后端——web 形态的
     * `/api/request-settings` 是全量替换语义，发补丁会丢掉其它几项。
     *
     * TLS 那一组是四个字段的**整体**，故合并时要逐字段合并：只改「跳过证书校验」时，另外三个
     * 证书路径必须原样带过去，否则后端会把它们收成缺省值。
     */
    updateRequestSettings: (patch) => {
      const current = get().requestSettings;
      const next: RequestSettings = {
        ...current,
        ...patch,
        tls: { ...current.tls, ...patch.tls },
      };
      set({ requestSettings: next });
      // 写库。web 形态的 `/api/request-settings` 是**全量替换**语义，故这里发的是合并后
      // 的完整设置而不是补丁 —— 两种传输收到的都是同一份完整取值。串行队列保证落库顺序
      // 与调用顺序一致；一次失败不挡住后面那次（日志照旧记录）。
      settingsWrite = settingsWrite.then(() =>
        invokeCmd(COMMANDS.requestSettingsUpdate, { patch: next }).then(
          () => undefined,
          (e: unknown) => {
            console.error('[store] request settings update failed', e);
          },
        ),
      );
    },

    /**
     * 改保留条数。本地副本立刻更新（界面不等 IPC），随后写库。
     *
     * 服务端写完会按新条数裁一遍库里的行，故本地那份历史列表也要按同一条规则裁一次，否则界面会
     * 多显示库里已经没有的行。裁的动作住在 `ui-response` 切片，这里经 `get()` 调它。
     */
    updateResponseHistoryKeep: (keep) => {
      const next = clampHistoryKeep(keep);
      set({ responseHistoryKeep: next });
      keepWrite = keepWrite.then(() =>
        invokeCmd<number>(COMMANDS.responseHistoryKeepSet, { keep: next }).then(
          (applied) => {
            const effective = clampHistoryKeep(applied);
            set({ responseHistoryKeep: effective });
            get().trimResponseHistory(effective);
          },
          (e: unknown) => {
            console.error('[store] response history keep update failed', e);
          },
        ),
      );
    },
  };
};
