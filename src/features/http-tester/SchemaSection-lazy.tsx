/**
 * 请求体定义区的懒加载边界。
 *
 * 定义区就是 CodeMirror（`@uiw/react-codemirror` 与两个语言包），与 `BodyEditor` 同一个
 * 425 kB 包。编辑入口挂在 `RequestTabPanels` 的工作模式 `Docs` 页签上，而 `RequestTabPanels`
 * 从 `WorkspaceShell` 静态可达 —— 直接引入会让编辑器成为打开项目就要下载的静态依赖。
 *
 * 文档模式那一页（`EndpointDocs`，自身已 lazy）直接引 `SchemaSection`：它在 chunk 边界之后。
 */
import { Suspense, lazy } from 'react';
import { EditorSkeleton } from './EditorSkeleton';

const SchemaSectionImpl = lazy(() =>
  import('./SchemaSection').then((m) => ({ default: m.SchemaSection })),
);

export function SchemaSection({
  value,
  onChange,
  readOnly = false,
  heading = true,
}: {
  value: string;
  onChange: (v: string) => void;
  readOnly?: boolean;
  heading?: boolean;
}) {
  return (
    <Suspense fallback={<EditorSkeleton />}>
      <SchemaSectionImpl value={value} onChange={onChange} readOnly={readOnly} heading={heading} />
    </Suspense>
  );
}
