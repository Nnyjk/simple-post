import { useEffect, useMemo, useState } from 'react';
import { BookOpen, XCircle } from 'lucide-react';
import { JsonTreeView } from '@/components/ui/json-tree-view';
import { MethodPill } from '@/components/ui/method-pill';
import { useAppStore } from '@/stores/app-store';
import type { ResponseHistoryEntry } from '@/types/domain';
import { HeadersView } from '@/features/response-viewer/HeadersView';
import { RequestSummary } from '@/features/response-viewer/RequestSummary';
import { classifyResponse } from '@/features/response-viewer/responseKind';
import { parseJsonTree } from '@/lib/json-tree';
import { cn, formatBytes, formatDuration, statusTextClass } from '@/lib/utils';
import { SchemaSection } from './SchemaSection';

/**
 * 文档模式那一页 —— 这个接口的**定义**与**一次真实调用**。
 *
 * 它替掉工作模式的地址栏、页签条与各编辑页：那里每个控件都在问「你要发什么」，而这一页
 * 只回答「这个接口是什么样」。故这一页一律**只读** —— 标题、标签、定义都不可改，改的入口
 * 是工作模式（`Docs` 页签与请求体页）。
 *
 * 示例那条调用的选法：收藏里的第一条 → 最新的一条 → 没有历史就空着。收藏优先，是因为
 * 收藏正是用户挑出来「这一条值得给人看」的那一次。
 */
export function EndpointDocs({ endpointId, schema }: { endpointId: string; schema: string }) {
  const history = useAppStore((s) => s.responseHistory[endpointId]);
  const loadResponseHistory = useAppStore((s) => s.loadResponseHistory);

  // 与历史条同一条加载规则：还没有这份历史就去取一次。文档模式不挂 `ResponseHistory`，
  // 故这个读取不能指望它顺手做掉。
  //
  // 「还在取」是本地事实，不能靠 `history === undefined` 推：草稿接口从不入库
  // （`loadResponseHistory` 直接返回），取失败也只记一条 warn，两种情况下 store 里永远
  // 没有这个键，按缺席画骨架就会得到一块永不结束的脉冲。
  const [pending, setPending] = useState(false);
  useEffect(() => {
    if (endpointId in useAppStore.getState().responseHistory) {
      setPending(false);
      return;
    }
    let alive = true;
    setPending(true);
    void loadResponseHistory(endpointId).finally(() => {
      if (alive) setPending(false);
    });
    return () => {
      alive = false;
    };
  }, [endpointId, loadResponseHistory]);

  const sample = useMemo<ResponseHistoryEntry | null>(() => {
    if (!history || history.length === 0) return null;
    // store 里最新在**后**（见 `ResponseHistory` 的说明），故先翻转再挑。
    const newestFirst = history.slice().reverse();
    return newestFirst.find((entry) => entry.isFavorite) ?? newestFirst[0];
  }, [history]);

  return (
    <div className="min-h-0 flex-1 overflow-y-auto" data-testid="endpoint-docs">
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-7 px-6 py-5">
        <section className="flex flex-col gap-2" data-testid="endpoint-docs-schema">
          <h2 className="label-caps-strong">请求体定义</h2>
          <SchemaSection value={schema} onChange={() => {}} readOnly heading={false} />
        </section>

        <section className="flex flex-col gap-2" data-testid="endpoint-docs-sample">
          <h2 className="label-caps-strong">示例调用</h2>
          {/* 三态各自成立：还在取历史是「加载中」，取回来是空数组才是「还没有调用记录」。 */}
          {pending ? <DocsLoading /> : sample ? <SampleCall entry={sample} /> : <NoSampleHint />}
        </section>
      </div>
    </div>
  );
}

/** 历史还在路上：两块灰底占住最终高度，免得内容到了再往下跳。 */
function DocsLoading() {
  return (
    <div className="flex flex-col gap-2" aria-busy="true" data-testid="endpoint-docs-loading">
      <div className="h-9 animate-pulse rounded-md bg-muted/30" />
      <div className="h-56 animate-pulse rounded-md bg-muted/30" />
    </div>
  );
}

/** 没有历史可展示时的说明 —— 不是错误，只是这个接口还没被调过。 */
function NoSampleHint() {
  return (
    <div
      className="flex flex-col items-center gap-1 rounded-lg border border-border bg-muted/30 px-4 py-6 text-center text-xs text-muted-foreground"
      data-testid="endpoint-docs-empty"
    >
      <BookOpen className="h-4 w-4 text-muted-foreground/60" aria-hidden />
      <span>这个接口还没有调用记录</span>
      <span className="text-micro text-faint">
        在工作模式发一次请求之后，那一次的请求与响应会作为示例出现在这里
      </span>
    </div>
  );
}

/** 一次真实调用：上方是方法与地址，左栏是发出去的请求，右栏是收回来的响应。 */
function SampleCall({ entry }: { entry: ResponseHistoryEntry }) {
  const { response } = entry;
  const method = response.method ?? 'GET';
  const url = response.url ?? '';
  const failed = response.status === 0;

  return (
    // `@container`：两栏按**这张卡自己的宽度**分，不按视口 —— 卡在 1024 窗口里只有 720 px，
    // 而树形侧栏占掉的那部分不该由视口断点来猜。
    <div
      className="@container overflow-hidden rounded-lg border border-border bg-card"
      data-testid="endpoint-docs-card"
    >
      <div className="flex flex-wrap items-center gap-2 border-b border-border px-3 py-2">
        <MethodPill method={method} variant="solid" className="h-5" />
        <span className="min-w-0 flex-1 font-mono text-micro text-foreground/90 break-all">
          {url || '(无 URL)'}
        </span>
        {failed ? (
          <span className="shrink-0 rounded bg-destructive/15 px-1.5 py-0.5 font-mono text-nano text-destructive">
            未送达
          </span>
        ) : (
          <span
            className={cn(
              'shrink-0 rounded px-1.5 py-0.5 font-mono text-nano tabular-nums',
              statusTextClass(response.status),
            )}
          >
            {response.status} {response.statusText}
          </span>
        )}
        <span className="shrink-0 tabular-nums text-micro text-muted-foreground">
          {formatDuration(response.durationMs)}
        </span>
        <span className="shrink-0 tabular-nums text-micro text-faint">
          {new Date(entry.createdAt).toLocaleString()}
        </span>
        {entry.bodyTruncated && (
          <span
            className="shrink-0 rounded bg-warning/15 px-1.5 py-0.5 text-nano text-warning-foreground"
            title="响应体超过 256 KiB，已截断存储"
          >
            已截断
          </span>
        )}
      </div>

      {failed && response.error && (
        <div className="flex items-start gap-2 border-b border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <div className="min-w-0 flex-1">
            <div className="font-medium leading-tight">{response.statusText || '请求未送达'}</div>
            <div className="mt-0.5 leading-snug opacity-80 break-all">{response.error}</div>
          </div>
        </div>
      )}

      {/* 没送达的调用没有响应头与响应体可看：那一格是空的，写成「（空响应体）」会把
          「没送到」说成「服务端回了空」，与上面的错误条各说一套。 */}
      <div
        className={cn(
          'grid grid-cols-1 divide-y divide-border',
          !failed && '@[820px]:grid-cols-2 @[820px]:divide-x @[820px]:divide-y-0',
        )}
      >
        <div className="min-w-0">
          <RequestSummary
            request={entry.request ?? null}
            response={failed ? null : response}
            compact
          />
        </div>
        {!failed && (
          <div className="min-w-0">
            <div className="label-caps px-3 pt-3">响应头</div>
            <HeadersView headers={response.headers} className="px-3 py-2" />
            <div className="label-caps px-3">响应体</div>
            <SampleBody entry={entry} />
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * 响应体读数。合法 JSON 走可折叠的键值树（与响应区同一套），其余按原文折行排；
 * 两者都限高 —— 文档页是整页滚动，一份几 MB 的响应不该把它撑成一条长卷。
 *
 * 二进制与图片不在这一页展开：示例卡读的是历史里存下来的字节，画图 / 下载是响应区的事，
 * 这里只说清它是什么、多大。
 */
function SampleBody({ entry }: { entry: ResponseHistoryEntry }) {
  const { response } = entry;
  const kind = classifyResponse(response);
  const parsed = useMemo(() => parseJsonTree(response.body), [response.body]);

  if (kind === 'image' || kind === 'binary') {
    return (
      <p className="px-3 py-2 text-xs text-muted-foreground">
        {kind === 'image' ? '图片响应' : '二进制响应'}（{formatBytes(response.sizeBytes)}）
        {response.contentType ? ` · ${response.contentType}` : ''}
        ，在工作模式发一次请求可在响应区预览与下载。
      </p>
    );
  }
  if (!response.body.trim()) {
    return (
      <p className="px-3 py-3 text-xs text-muted-foreground">
        （空响应体{response.sizeBytes ? `，${formatBytes(response.sizeBytes)}` : ''}）
      </p>
    );
  }
  if (parsed.ok) {
    return (
      <div className="flex max-h-72 min-h-0 flex-col">
        <JsonTreeView root={parsed.root} wrap={false} className="overscroll-auto" />
      </div>
    );
  }
  return (
    <pre className="max-h-72 overflow-auto overscroll-auto px-3 py-2 font-mono text-micro whitespace-pre-wrap break-all text-foreground/90">
      {response.body}
    </pre>
  );
}
