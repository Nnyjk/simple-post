/**
 * 文档模式那一页的懒加载边界。
 *
 * 页面里有 Schema 的 JSON 编辑器（CodeMirror）与响应体树，两者都只在文档模式下才用得到；
 * 静态引入会把它们并进 `HttpTester` 所在的 chunk，而工作模式一眼都不看它们。
 */
import { Suspense, lazy } from 'react';

const EndpointDocsImpl = lazy(() =>
  import('./EndpointDocs').then((m) => ({ default: m.EndpointDocs })),
);

export function EndpointDocs({ endpointId, schema }: { endpointId: string; schema: string }) {
  return (
    // 占位照页面自己的骨架画（同宽同内边距、两段灰块），chunk 落地时不发生第二次跳动。
    <Suspense
      fallback={
        <div className="min-h-0 flex-1 overflow-y-auto" aria-busy="true">
          <div className="mx-auto flex w-full max-w-4xl flex-col gap-7 px-6 py-5">
            <div className="h-24 animate-pulse rounded-md bg-muted/30" />
            <div className="h-56 animate-pulse rounded-md bg-muted/30" />
          </div>
        </div>
      }
    >
      <EndpointDocsImpl endpointId={endpointId} schema={schema} />
    </Suspense>
  );
}
