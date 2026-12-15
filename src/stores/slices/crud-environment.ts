/**
 * CRUD 子工厂 —— 环境。
 *
 * `createCrudSlice` 组合的四个子工厂之一（切片级的契约——乐观 `set()` → `invokeCmd` →
 * 快照回滚——见 `../crud-slice.ts`）。
 *
 * 变量上用 `null` 作删除哨兵，而空串是真实取值——这个区别由
 * `../../__tests__/crud-slice.test.ts` 钉住，故那些 `value === null` 判断必须写对。
 *
 * `moduleBaseUrls[moduleId]` 是地址唯一存放的地方：每个 (环境 × 模块) 一个独立单元格，
 * 没有继承也没有回退。格子里有两个字段：`url` 是模块地址，`rewrites` 是有序的路径前缀
 * 改写规则。`resolveEndpointBaseUrl` 只读其中恰好一个。
 *
 * **本切片只写库里的东西。** 「当前环境」是客户端的实时状态，不落库，它由 `bootstrap-slice`
 * 的 `setCurrentEnvironment` 管。
 *
 * `deleteEnvironment` 会与自身键同一次原子 `set()` 里写别人拥有的键
 * （`activeEnvironmentId`）；拆成多次调用会改变 IPC 失败时回滚的内容。
 */
import type { StateCreator } from 'zustand';
import type { Environment, EnvWrite, ModuleBaseUrl, RewriteRule } from '@/types/domain';
import { COMMANDS, invokeCmd } from '@/lib/tauri-commands';
import { pickDefaultEnvironment } from '@/lib/env-default';
import type { AppState } from '../app-store';
import { invokeWithRollback } from './crud-helpers';
/**
 * 同一格子的写请求排队用的队列。键是 `环境 id:模块 id`。
 *
 * 见 `setEnvironmentModuleBaseUrl` 里那几行：排队的是**请求**，乐观更新照旧立刻做。
 */
const cellWriteQueue = new Map<string, Promise<unknown>>();
/** 每一格尚未落库的写；与变量同一套确认值/待落库语义，只是这一格多一个字段。 */
const cellWrites = new Map<string, KeyWrites<ModuleBaseUrl | null>>();
/** 每一次写取一个号。 */
let cellWriteSeq = 0;

/** 只改目标格子的地址与规则，保留同一环境的其他修改。`null` 表示这个格子不存在。 */
function withModuleCell(
  env: Environment,
  moduleId: string,
  cell: ModuleBaseUrl | null,
): Environment {
  if (cell === null) {
    if (!Object.hasOwn(env.moduleBaseUrls, moduleId)) return env;
    const moduleBaseUrls = { ...env.moduleBaseUrls };
    delete moduleBaseUrls[moduleId];
    return { ...env, moduleBaseUrls };
  }
  return {
    ...env,
    moduleBaseUrls: { ...env.moduleBaseUrls, [moduleId]: cell },
  };
}

/** 同一个 key 上尚未落库的写；**最后一条**决定界面显示什么。 */
interface KeyWrites<T> {
  /** 服务端已经确认的取值：一串写全部失败时界面回到它。 */
  confirmed: T;
  pending: { ticket: number; value: T }[];
}

/** 变量写请求的序号，键是 `值/禁用` 前缀 + 环境 id + 变量键。 */
const valueWrites = new Map<string, KeyWrites<string | null>>();
const disabledWrites = new Map<string, KeyWrites<boolean>>();
/** 每一次变量写取一个号。 */
let varWriteSeq = 0;

/**
 * 记下一条尚未落库的写。第一条写才记录 `confirmed`——更晚的写看起来接在前一条的乐观值上，
 * 但那条还没落库，服务端仍是 `confirmed`。
 */
function beginKeyWrite<T>(
  writes: Map<string, KeyWrites<T>>,
  key: string,
  ticket: number,
  confirmed: T,
  value: T,
): void {
  const state = writes.get(key);
  if (state) state.pending.push({ ticket, value });
  else writes.set(key, { confirmed, pending: [{ ticket, value }] });
}

/**
 * 一条写落定后，界面该显示什么；`undefined` 表示不需要改动。
 *
 * 失败时按**剩下还没落库的写**回退：都落定了就回 `confirmed`（服务端手上的值），否则回
 * 最后一条仍在飞的乐观值。只看「失败的是不是最新一条」会在同一 key 连续两次失败时把界面
 * 停在一个从未落库的值上。
 */
function settleKeyWrite<T>(
  writes: Map<string, KeyWrites<T>>,
  key: string,
  ticket: number,
  ok: boolean,
): T | undefined {
  const state = writes.get(key);
  if (!state) return undefined;
  const at = state.pending.findIndex((w) => w.ticket === ticket);
  if (at < 0) return undefined;
  const [settled] = state.pending.splice(at, 1);
  // 服务端手上的值跟着成功的那条走；失败的那条不改变它。
  if (ok) state.confirmed = settled.value;
  if (state.pending.length === 0) {
    writes.delete(key);
    return ok ? undefined : state.confirmed;
  }
  return ok ? undefined : state.pending[state.pending.length - 1].value;
}

/** 把变量的一个取值写进这份环境副本；`null` 表示删除。没有变化时原样返回。 */
function withVar(env: Environment, key: string, value: string | null): Environment {
  if (value === null) {
    if (!Object.hasOwn(env.variables, key)) return env;
    const variables = { ...env.variables };
    delete variables[key];
    return { ...env, variables };
  }
  if (env.variables[key] === value) return env;
  return { ...env, variables: { ...env.variables, [key]: value } };
}

/** 把变量的停用开关写进这份环境副本。没有变化时原样返回。 */
function withVarDisabled(env: Environment, key: string, disabled: boolean): Environment {
  const current = env.disabledVariables ?? [];
  if (current.includes(key) === disabled) return env;
  const disabledVariables = disabled ? [...current, key].sort() : current.filter((k) => k !== key);
  return { ...env, disabledVariables };
}

/** CRUD 切片拥有的 environment 动作。 */
export interface EnvironmentCrudActions {
  setEnvironmentVar: (envId: string, key: string, value: string | null) => Promise<void>;
  /**
   * 停用或启用一个变量。停用的变量**照样存、照样显示，但不参与替换**。
   */
  setEnvironmentVarDisabled: (envId: string, key: string, disabled: boolean) => Promise<void>;
  renameEnvironmentVar: (envId: string, fromKey: string, toKey: string) => Promise<void>;
  addEnvironment: (projectId: string, name: string) => Promise<string | null>;
  updateEnvironment: (envId: string, patch: Partial<Pick<Environment, 'name'>>) => Promise<void>;
  /**
   * 写一个 (环境 × 模块) 格子里的两个字段。
   *
   * `url` 是模块地址，`rewrites` 是有序的路径前缀改写规则。两个字段各自独立：
   * `null` = 该字段保持原值；`[]` 或全空白占位行 = 清空规则。两个字段都清空时这一格整个
   * 消失。
   *
   * 每个格子都是独立取值——清一个不能碰到它的邻居。
   *
   * 返回值是「这一次写成功了吗」：界面据此决定要不要丢掉自己那份本地草稿。写失败时 store
   * 已经回滚，草稿若也一起丢掉，用户的输入就没了。
   */
  setEnvironmentModuleBaseUrl: (
    envId: string,
    moduleId: string,
    url: string | null,
    rewrites: RewriteRule[] | null,
  ) => Promise<boolean>;
  deleteEnvironment: (envId: string) => Promise<void>;
  /**
   * 把脚本写下的变量并进**本地副本**。
   *
   * **不发 IPC**：落库由后端做（它是唯一那条持久化路径），这里只把后端回传的
   * 「已应用」写入并进副本，于是下一个请求立刻能解析到新变量——不必等一次重新读取。
   *
   * `value` 为 `null` 的写入表示删除该变量。
   */
  applyEnvWrites: (envId: string, writes: EnvWrite[]) => void;
}

export const createEnvironmentCrud: StateCreator<AppState, [], [], EnvironmentCrudActions> = (
  set,
  get,
) => ({
  setEnvironmentVar: async (envId, key, value) => {
    const prev = get().environments.find((e) => e.id === envId);
    if (!prev) return;
    const writeKey = ['v', envId, key].join('\u0000');
    const ticket = ++varWriteSeq;
    const confirmed = Object.hasOwn(prev.variables, key) ? prev.variables[key] : null;
    beginKeyWrite(valueWrites, writeKey, ticket, confirmed, value);
    set((s) => ({
      environments: s.environments.map((env) =>
        env.id === envId ? withVar(env, key, value) : env,
      ),
    }));
    const ok = await invokeWithRollback(
      'environments_set_var',
      () => invokeCmd<Environment>(COMMANDS.environmentsSetVar, { envId, key, value }),
      () => {
        const shown = settleKeyWrite(valueWrites, writeKey, ticket, false);
        if (shown === undefined) return;
        set((s) => ({
          environments: s.environments.map((env) =>
            env.id === envId ? withVar(env, key, shown) : env,
          ),
        }));
      },
    );
    if (ok) settleKeyWrite(valueWrites, writeKey, ticket, true);
  },
  setEnvironmentVarDisabled: async (envId, key, disabled) => {
    const prev = get().environments.find((e) => e.id === envId);
    if (!prev) return;
    const writeKey = ['d', envId, key].join('\u0000');
    const ticket = ++varWriteSeq;
    const wasDisabled = (prev.disabledVariables ?? []).includes(key);
    beginKeyWrite(disabledWrites, writeKey, ticket, wasDisabled, disabled);
    set((s) => ({
      environments: s.environments.map((env) =>
        env.id === envId ? withVarDisabled(env, key, disabled) : env,
      ),
    }));
    const ok = await invokeWithRollback(
      'environments_set_var_disabled',
      () => invokeCmd<Environment>(COMMANDS.environmentsSetVarDisabled, { envId, key, disabled }),
      () => {
        const shown = settleKeyWrite(disabledWrites, writeKey, ticket, false);
        if (shown === undefined) return;
        set((s) => ({
          environments: s.environments.map((env) =>
            env.id === envId ? withVarDisabled(env, key, shown) : env,
          ),
        }));
      },
    );
    if (ok) settleKeyWrite(disabledWrites, writeKey, ticket, true);
  },
  renameEnvironmentVar: async (envId, fromKey, toKey) => {
    const prev = get().environments.find((e) => e.id === envId);
    if (!prev) return;
    if (fromKey === toKey) return;

    // 乐观的单步交换：旧键消失与新键出现发生在同一次 state 写入里，故任何中间渲染都不会
    // 显示「变量不见了」。值跟着键走。
    const { [fromKey]: value, ...rest } = prev.variables;
    if (value === undefined) return;
    const optimistic: Environment = {
      ...prev,
      variables: { ...rest, [toKey]: value },
    };
    set((s) => ({
      environments: s.environments.map((env) => (env.id === envId ? optimistic : env)),
    }));

    try {
      // 一条命令、一个事务。拆成两次 `environments_set_var` 会在两次调用之间让变量处于已删除
      // 状态，而第二次调用失败时下面的回滚只还原了 UI，后端却已经把删除提交了。
      const updated = await invokeCmd<Environment>(COMMANDS.environmentsRenameVar, {
        envId,
        fromKey,
        toKey,
      });
      // 后端回显的是改名后权威的环境，故另一个窗口的并发编辑不会被这份乐观猜测覆盖。
      set((s) => ({
        environments: s.environments.map((env) => (env.id === envId ? updated : env)),
      }));
    } catch (e) {
      console.error('[store] environments_rename_var failed', e);
      set((s) => ({
        environments: s.environments.map((env) => (env.id === envId ? prev : env)),
      }));
    }
  },
  addEnvironment: async (projectId, name) => {
    try {
      const env = await invokeCmd<Environment>(COMMANDS.environmentsCreate, { projectId, name });
      set((s) => ({ environments: [...s.environments, env] }));
      return env.id;
    } catch (e) {
      console.error('[store] environments_create failed', e);
      return null;
    }
  },
  updateEnvironment: async (envId, patch) => {
    const prev = get().environments.find((e) => e.id === envId);
    if (!prev) return;
    const optimistic: Environment = { ...prev, ...patch };
    set((s) => ({
      environments: s.environments.map((env) => (env.id === envId ? optimistic : env)),
    }));
    await invokeWithRollback(
      'environments_update',
      () => invokeCmd<Environment>(COMMANDS.environmentsUpdate, { id: envId, patch }),
      () =>
        set((s) => ({
          environments: s.environments.map((env) => (env.id === envId ? prev : env)),
        })),
    );
  },
  setEnvironmentModuleBaseUrl: (envId, moduleId, url, rewrites) => {
    const prev = get().environments.find((e) => e.id === envId);
    if (!prev) return Promise.resolve(false);
    // 格子里两个字段各自独立：`null` 保持原值。全空白的占位行落不进来，与后端
    // `db::environments::set_module_base_url` 里 `clean_rewrites` 同一套。
    const cell = prev.moduleBaseUrls[moduleId];
    const nextRewrites =
      rewrites === null
        ? (cell?.rewrites ?? [])
        : rewrites.filter((r) => r.from.trim() !== '' || r.to.trim() !== '');
    const nextCell: ModuleBaseUrl = {
      url: url === null ? (cell?.url ?? '') : url,
      rewrites: nextRewrites,
    };
    // 两个字段都空了就把这一格删掉，免得已清空的环境还留着一个空的 `moduleId → {}` 外壳，
    // 在任何按键比对环境对象的 UI 里都读作「这里配了地址」。
    const optimisticCell: ModuleBaseUrl | null =
      nextCell.url === '' && nextRewrites.length === 0 ? null : nextCell;
    const key = `${envId}:${moduleId}`;
    const ticket = ++cellWriteSeq;
    // 第一条在飞的写才记录服务端确认值；更晚的写看起来接在乐观值上，但那条还没落库。
    beginKeyWrite(cellWrites, key, ticket, cell ?? null, optimisticCell);
    const optimisticEnv = withModuleCell(prev, moduleId, optimisticCell);
    set((s) => ({
      environments: s.environments.map((env) => (env.id === envId ? optimisticEnv : env)),
    }));
    // 同一格子的写请求按提交的先后顺序一个接一个发出去：规则列表的每一次改动（输入框失焦、
    // 排序、删除）都会提交一次。并发发出时服务器可能先把后提交的那条处理掉，SQLite 里就留下
    // 旧的规则列表——界面显示的是新顺序，请求却按旧顺序改写。
    //
    // 排队的是**请求**：乐观更新照旧立刻做，输入框才不会卡。
    const previous = cellWriteQueue.get(key) ?? Promise.resolve();
    const write = previous.then(async () => {
      const ok = await invokeWithRollback(
        'environments_set_module_baseurl',
        () =>
          invokeCmd<Environment>(COMMANDS.environmentsSetModuleBaseurl, {
            envId,
            moduleId,
            url,
            rewrites,
          }),
        () => {
          // 连排队的两次都失败时，只按「剩下还在飞的写」回退；都落定了就回到服务端确认过的
          // 那一格，而不是某次调用前抓下的乐观快照（那可能从未落库）。
          const shown = settleKeyWrite(cellWrites, key, ticket, false);
          if (shown === undefined) return;
          set((s) => ({
            environments: s.environments.map((env) => {
              if (env.id !== envId) return env;
              // 单次写且期间环境没有被别处改过：直接还回写前的环境引用，避免整份对象
              // 明明内容未变却被换成新引用，触发无关的按键/选择器重算。
              if (env === optimisticEnv && shown === (cell ?? null)) return prev;
              return withModuleCell(env, moduleId, shown);
            }),
          }));
        },
      );
      if (ok) settleKeyWrite(cellWrites, key, ticket, true);
      return ok;
    });
    cellWriteQueue.set(key, write);
    return write;
  },
  deleteEnvironment: async (envId) => {
    const snapshot = {
      environments: get().environments,
      activeEnvironmentId: get().activeEnvironmentId,
    };
    set((s) => {
      const nextEnvs = s.environments.filter((env) => env.id !== envId);
      // 当前环境正好是刚删掉的那个时，回落到这个项目的默认环境（最早创建的那个）。项目里一个
      // 环境都不剩时置空（「未选」哨兵），顶栏触发器回落到 '—'。
      //
      // 端点不再绑定环境，故这里不必动 `endpointDetails`——删掉一个环境不改变任何接口的配置，
      // 接口读的是客户端当前的「当前环境」。
      const activeEnvironmentId =
        s.activeEnvironmentId === envId
          ? (pickDefaultEnvironment(nextEnvs, s.activeProjectId)?.id ?? '')
          : s.activeEnvironmentId;
      return { environments: nextEnvs, activeEnvironmentId };
    });
    await invokeWithRollback(
      'environments_delete',
      () => invokeCmd<void>(COMMANDS.environmentsDelete, { id: envId }),
      () => set(snapshot),
    );
  },
  applyEnvWrites: (envId, writes) => {
    if (writes.length === 0) return;
    set((s) => ({
      environments: s.environments.map((env) => {
        if (env.id !== envId) return env;
        const variables = { ...env.variables };
        for (const write of writes) {
          if (write.value === null) delete variables[write.key];
          else variables[write.key] = write.value;
        }
        return { ...env, variables };
      }),
    }));
  },
});
