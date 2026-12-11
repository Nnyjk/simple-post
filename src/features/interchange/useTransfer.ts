import { useCallback, useMemo, useRef, useState } from 'react';

import { COMMANDS, invokeCmd } from '@/lib/tauri-commands';
import { useAppStore } from '@/stores/app-store';
import type { Environment } from '@/types/domain';
import type {
  DocFormat,
  ExportDocument,
  ExportPreview,
  ImportCommitResult,
  ImportPreview,
  TransferDiagnostic,
  TransferNode,
} from '@/lib/interchange-types';
import { copyGeneratedDocument, saveGeneratedDocument } from '@/lib/transfer-file-save';
import { errorText } from '@/lib/error-text';
import { createLatestRequest } from './latest-request';
import {
  allKeys,
  countSelected,
  invert,
  selectAll,
  selectNone,
  toggleEndpoint,
  toggleGroup,
} from './selection';

/** 弹窗的一次会话：打开它的那一行模块。 */
export interface TransferSession {
  mode: 'import' | 'export';
  projectId: string;
  moduleId: string;
  moduleName: string;
}

/**
 * 一条边上的五个阶段。`source`（选文件 / 填链接）与 `preview`（勾选）是**分开**的两屏：
 * 选来源时没什么可看的，而预览可能有几百行。
 */
export type TransferPhase = 'source' | 'working' | 'preview' | 'done';

export interface UseTransferOptions {
  /** 导入落库成功后由调用方刷新树并展开目标模块。 */
  onImported?: (moduleId: string, createdCollectionIds: string[]) => void | Promise<void>;
}

/**
 * 导出预览里「这个环境下没有配地址」的模块名。空数组是真实答案：那个环境里每个模块都配了
 * 地址。模块名取自**这一趟预览**，故换过环境之后它讲的是新环境下的事实。
 */
export function missingBaseUrlModules(preview: ImportPreview | ExportPreview | null): string[] {
  // `format` 只在导入预览里有，故它是两者的判别键；导出预览的 `baseUrls` 缺席那一项
  // 才是「这个模块在此环境下没有地址」。
  if (!preview || 'format' in preview) return [];
  return preview.baseUrls.filter((m) => !m.baseUrl).map((m) => m.moduleName);
}

/**
 * 提示里点名的环境。按**所选**环境取名字：下拉里选的是哪个环境，提示就该说哪个环境 ——
 * 写死的「该环境」在换过环境之后指的是旧环境，说的与做的不一致。
 *
 * `selectedId` 为空（「不选环境」那一项）时没有环境可点，故不给名字。
 */
export function missingEnvironmentName(
  environments: Environment[],
  selectedId: string,
): string | null {
  if (!selectedId) return null;
  return environments.find((e) => e.id === selectedId)?.name ?? selectedId;
}

/**
 * 取一趟导出预览。`environmentId` 决定 `baseUrls` 按哪个环境解析：空串与「没传」等价，
 * 服务端那侧都退回默认环境（最早创建的那个）。
 */
export async function fetchExportPreview(args: {
  projectId: string;
  moduleId: string;
  environmentId: string;
}): Promise<ExportPreview> {
  return invokeCmd<ExportPreview>(COMMANDS.interchangeExportPreview, {
    projectId: args.projectId,
    moduleId: args.moduleId,
    environmentId: args.environmentId,
  });
}

export function useTransfer(options: UseTransferOptions = {}) {
  const [session, setSession] = useState<TransferSession | null>(null);
  const [phase, setPhase] = useState<TransferPhase>('source');
  const [error, setError] = useState<string | null>(null);

  const [preview, setPreview] = useState<ImportPreview | ExportPreview | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());

  // `commit` 要原样送回**同一份**原文，否则 URL 模式会再拉一次，且两次拉到的可能已经不是
  // 同一份文件了。
  const [sourceText, setSourceText] = useState('');
  const [result, setResult] = useState<ImportCommitResult | null>(null);
  const [environmentId, setEnvironmentId] = useState('');
  const [format, setFormat] = useState<DocFormat>('json');
  // 默认开着：文档带了 host 却不落成地址，用户打开模块看到的是一排没有地址的路径。
  // 取消它是一次明确取舍，不是默认值 —— 故这是预览里的一个勾，不是隐藏的默认。
  const [applyBaseUrl, setApplyBaseUrl] = useState(true);
  // 换环境的请求号。每次换环境领一个，回来时号对不上就丢弃。
  const [envRequest] = useState(createLatestRequest);
  // 会话版本号：`reset()` 每次作废在途请求时递增。异步结果回来时号对不上、或当前会话已经
  // 换成另一个（甚至关掉了），那趟结果属于旧会话，丢弃——关掉的弹窗不该被迟到的 IPC 复活。
  const [sessionRequest] = useState(createLatestRequest);
  // `session` 的最新值。异步回调闭包里的 `session` 是发起那一刻的，靠这个 ref 比对当前值。
  const sessionRef = useRef<TransferSession | null>(null);
  sessionRef.current = session;

  const groups: TransferNode[] = useMemo(
    () => (preview ? (preview.groups as TransferNode[]) : []),
    [preview],
  );
  const total = useMemo(() => allKeys(groups).length, [groups]);
  const chosen = useMemo(() => countSelected(selected, groups), [selected, groups]);

  const diagnostics: TransferDiagnostic[] = useMemo(
    () => (preview ? preview.diagnostics : []),
    [preview],
  );

  /** 导出预览里缺地址的模块。导入模式恒为空。 */
  const missingBaseUrls: string[] = useMemo(() => missingBaseUrlModules(preview), [preview]);

  const reset = useCallback(() => {
    setPhase('source');
    setError(null);
    setPreview(null);
    setSelected(new Set());
    setSourceText('');
    setResult(null);
    setApplyBaseUrl(true);
    // `reset` 作废在途的换环境请求：弹窗关掉后它回来，不该再往这个会话里写预览。
    envRequest.invalidate();
    // 连同会话一起作废：关闭、重新打开之后回来的预览/提交结果属于旧会话。
    sessionRequest.invalidate();
  }, [envRequest, sessionRequest]);

  /**
   * 这一趟异步结果还属于当前会话吗。号对不上（中途 reset / 又开了一次）或会话已经不是
   * 发起时那一个，都算过期。
   */
  const isCurrentSession = useCallback(
    (ticket: number, opened: TransferSession | null) =>
      sessionRequest.isCurrent(ticket) && sessionRef.current === opened,
    [sessionRequest],
  );

  const openImport = useCallback(
    (s: Omit<TransferSession, 'mode'>) => {
      const next: TransferSession = { ...s, mode: 'import' };
      sessionRef.current = next;
      setSession(next);
      reset();
    },
    [reset],
  );

  const openExport = useCallback(
    async (s: Omit<TransferSession, 'mode'>) => {
      const next: TransferSession = { ...s, mode: 'export' };
      sessionRef.current = next;
      setSession(next);
      reset();
      setPhase('working');
      // `reset` 刚作废过旧号，这一趟自己的号才是当前。
      const ticket = sessionRequest.next();
      try {
        // 此刻**还没选环境**，故这次请求不送 `environmentId`：服务端按默认环境解析，返回值
        // 里的 `environmentId` 正是下拉里该显示的那一个。
        const p = await invokeCmd<ExportPreview>(COMMANDS.interchangeExportPreview, {
          projectId: s.projectId,
          moduleId: s.moduleId,
        });
        if (!isCurrentSession(ticket, next)) return;
        setPreview(p);
        setSelected(new Set(allKeys(p.groups)));
        setEnvironmentId(p.environmentId ?? '');
        setPhase('preview');
      } catch (e) {
        if (!isCurrentSession(ticket, next)) return;
        setError(errorText(e));
        setPhase('source');
      }
    },
    [reset, sessionRequest, isCurrentSession],
  );

  const close = useCallback(() => {
    sessionRef.current = null;
    setSession(null);
    reset();
  }, [reset]);

  /**
   * 换导出环境。
   *
   * 环境一变，「哪些模块没有地址」就是**那个环境**下的事实，故要重取一趟预览：沿用打开
   * 弹窗时那一趟（按默认环境算的）会把已经配好地址的模块点成缺地址。
   *
   * 勾选**不重置**：勾选集的成员是节点 id，换环境不产生新节点。
   */
  const changeEnvironment = useCallback(
    async (id: string) => {
      setEnvironmentId(id);
      if (!session || session.mode !== 'export') return;
      // `changeEnvironment` 每次换环境领一个号，回来时号对不上就是过期的那一趟，丢弃。
      // 连着换两个环境时，先发的那一趟可能后到——它写进去的地址属于旧环境。
      const ticket = envRequest.next();
      setError(null);
      try {
        const p = await fetchExportPreview({
          projectId: session.projectId,
          moduleId: session.moduleId,
          environmentId: id,
        });
        if (!envRequest.isCurrent(ticket)) return;
        setPreview(p);
      } catch (e) {
        if (!envRequest.isCurrent(ticket)) return;
        setError(errorText(e));
      }
    },
    [session, envRequest],
  );

  /** 走预览。`text` 为空表示让它自己从链接拉。 */
  const runPreview = useCallback(
    async (args: { content?: string; url?: string }) => {
      if (!session) return;
      const opened = session;
      const ticket = sessionRequest.next();
      setPhase('working');
      setError(null);
      try {
        const p = await invokeCmd<ImportPreview>(COMMANDS.interchangeImportPreview, {
          projectId: session.projectId,
          moduleId: session.moduleId,
          ...(args.content ? { content: args.content } : {}),
          ...(args.url ? { url: args.url } : {}),
        });
        if (!isCurrentSession(ticket, opened)) return;
        setPreview(p);
        setSelected(new Set(allKeys(p.groups)));
        // URL 模式：提交时要送回的就是这次拉到的原文，不是再拉一次。
        setSourceText(p.resolvedContent ?? args.content ?? '');
        setPhase('preview');
      } catch (e) {
        if (!isCurrentSession(ticket, opened)) return;
        setError(errorText(e));
        setPhase('source');
      }
    },
    [session, sessionRequest, isCurrentSession],
  );

  const previewFromContent = useCallback(
    (content: string) => runPreview({ content }),
    [runPreview],
  );

  const previewFromUrl = useCallback((url: string) => runPreview({ url }), [runPreview]);

  const commit = useCallback(async () => {
    if (!session) return;
    const opened = session;
    const ticket = sessionRequest.next();
    setPhase('working');
    setError(null);
    try {
      const r = await invokeCmd<ImportCommitResult>(COMMANDS.interchangeImportCommit, {
        projectId: session.projectId,
        moduleId: session.moduleId,
        content: sourceText,
        selected: [...selected],
        applyBaseUrl,
      });
      if (!isCurrentSession(ticket, opened)) return;
      setResult(r);
      setPhase('done');
      // 导入在服务端落地址，而项目行只在 bootstrap 第一层加载过一次——不刷新就看不见它。
      // 这两步是工作区级的：提交已经落库，即使用户在等待期间关掉弹窗，树也必须看到它，
      // 故这里**不再**按会话丢弃（上面那次已经守住了 state 写入）。
      await useAppStore.getState().refreshProjects();
      await options.onImported?.(session.moduleId, r.createdCollectionIds);
    } catch (e) {
      if (!isCurrentSession(ticket, opened)) return;
      setError(errorText(e));
      setPhase('preview');
    }
  }, [session, sessionRequest, isCurrentSession, sourceText, selected, applyBaseUrl, options]);

  /** 产出文档并交给用户。`copy` 为真时只复制，不弹保存对话框。 */
  const save = useCallback(
    async (copy: boolean) => {
      if (!session) return;
      setPhase('working');
      setError(null);
      try {
        const doc = await invokeCmd<ExportDocument>(COMMANDS.interchangeExportDocument, {
          projectId: session.projectId,
          moduleId: session.moduleId,
          environmentId,
          selected: [...selected],
          format,
        });
        if (copy) {
          await copyGeneratedDocument(doc);
          close();
          return;
        }
        const { status } = await saveGeneratedDocument(doc);
        // 用户点了取消不是失败：回到勾选那屏，改个格式再试一次。
        if (status === 'cancelled') {
          setPhase('preview');
          return;
        }
        close();
      } catch (e) {
        setError(errorText(e));
        setPhase('preview');
      }
    },
    [session, environmentId, selected, format, close],
  );

  return {
    session,
    phase,
    error,
    preview,
    groups,
    diagnostics,
    total,
    chosen,
    selected,
    result,
    environmentId,
    format,
    applyBaseUrl,
    /** 导出预览里缺地址的模块名。导入模式恒为空数组。 */
    missingBaseUrls,

    openImport,
    openExport,
    close,
    previewFromContent,
    previewFromUrl,
    commit,
    save,

    changeEnvironment,
    setFormat,
    setApplyBaseUrl,
    selectAll: useCallback(() => setSelected((s) => selectAll(s, groups)), [groups]),
    selectNone: useCallback(() => setSelected((s) => selectNone(s, groups)), [groups]),
    invert: useCallback(() => setSelected((s) => invert(s, groups)), [groups]),
    toggleGroup: useCallback((node: TransferNode) => setSelected((s) => toggleGroup(node, s)), []),
    toggleEndpoint: useCallback((key: string) => setSelected((s) => toggleEndpoint(key, s)), []),
  };
}

export type TransferController = ReturnType<typeof useTransfer>;
