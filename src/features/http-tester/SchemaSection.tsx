import { useEffect, useMemo, useRef, useState } from 'react';
import CodeMirror from '@uiw/react-codemirror';
import { json } from '@codemirror/lang-json';
import { oneDark } from '@codemirror/theme-one-dark';
import { AlertTriangle } from 'lucide-react';
import { Tabs } from '@/components/ui/tabs';
import { useIsDark } from '@/lib/theme';
import { lightCodeTheme } from '@/lib/codemirror-themes';
import { parseSchemaView } from '@/lib/schema-view';
import { cn } from '@/lib/utils';
import { SchemaTable } from './SchemaTable';

/** Schema 编辑区的两个视图。 */
type SchemaViewMode = 'structure' | 'json';

/**
 * Schema 编辑区初次打开时显示哪个视图。文本能解析成结构且非空就落在「结构」视图，
 * 解析不出来或还没写就落在「JSON」视图。
 */
function initialSchemaView(text: string): SchemaViewMode {
  const parsed = parseSchemaView(text);
  return parsed.ok && text.trim() ? 'structure' : 'json';
}

/**
 * 请求体的 Schema 定义区 —— 文档里那份「参数长什么样」。
 *
 * - 编辑入口在工作模式的 `Docs` 页签（与 Markdown 文档同页）；文档模式那一页只**读**它。
 * - 不参与发包（导出 OpenAPI 时才读它），写坏了不阻止发送与保存。
 * - 「结构」与「JSON」两个视图读写同一份文本（`RequestBody.schema`），故它们不会各说各话。
 */
export function SchemaSection({
  value,
  onChange,
  readOnly = false,
  heading = true,
}: {
  value: string;
  /** 只读时不会被调用；`readOnly` 为真时仍要求传入，好让调用点的类型一致。 */
  onChange: (v: string) => void;
  /** 只读：视图仍可切换，文本不可编辑。 */
  readOnly?: boolean;
  /** 是否画自带的那行标题。文档页有自己的段落标题，传 `false` 免得两层标题打架。 */
  heading?: boolean;
}) {
  const isDark = useIsDark();
  const [error, setError] = useState<string | null>(null);
  const [view, setView] = useState<SchemaViewMode>(() => initialSchemaView(value));
  // 用户是否自己选过视图。用户选过之后，视图不再由文本的解析状态决定，否则用户正在
  // JSON 视图里改字，文本一改合法就被拽去结构视图，编辑器会从眼皮底下消失。
  const userPickedView = useRef(false);

  const parsed = useMemo(() => parseSchemaView(value), [value]);

  // 文本改动后重新决定视图。
  useEffect(() => {
    if (!parsed.ok) {
      // 解析不出来时只有 JSON 视图有东西可改，视图落回 JSON。
      setView('json');
      return;
    }
    if (userPickedView.current) return;
    setView(value.trim() ? 'structure' : 'json');
  }, [parsed, value]);

  /** 这段文本是不是合法 JSON。空文本不算错 —— 那表示「没写」。 */
  const parseError = (text: string): string | null => {
    const trimmed = text.trim();
    if (!trimmed) return null;
    try {
      JSON.parse(trimmed);
      return null;
    } catch (e) {
      return (e as Error).message;
    }
  };

  return (
    <div className="flex flex-col gap-1.5" data-testid="body-schema-section">
      {heading && (
        <div
          className="flex items-center gap-2 text-xs font-medium"
          data-testid="body-schema-toggle"
        >
          Schema（文档定义，不参与发送）
          <span className="text-nano font-normal text-muted-foreground">
            这份接口接受什么参数，只用于文档与导出
          </span>
        </div>
      )}

      <div className="flex items-center gap-2">
        <Tabs
          variant="segmented"
          items={[
            { id: 'structure', label: '结构' },
            { id: 'json', label: 'JSON' },
          ]}
          value={view}
          onChange={(id) => {
            userPickedView.current = true;
            setView(id as SchemaViewMode);
          }}
        />
        <span className="text-nano text-muted-foreground">
          {view === 'structure'
            ? '按字段列出这份定义'
            : readOnly
              ? value.trim()
                ? '这份定义逐字如下'
                : '还没有写定义'
              : '直接编辑这段 JSON'}
        </span>
      </div>

      {view === 'structure' ? (
        <SchemaTable result={parsed} />
      ) : readOnly ? (
        value.trim() ? (
          <pre
            className="max-h-[280px] overflow-auto overscroll-auto rounded-md border border-border px-3 py-2 font-mono text-xs whitespace-pre-wrap break-all text-foreground/90"
            data-testid="schema-readonly-json"
          >
            {value}
          </pre>
        ) : (
          <p className="px-1 text-xs text-muted-foreground">（还没有写定义）</p>
        )
      ) : (
        <div className="relative">
          <div className="overflow-hidden rounded-md border border-border">
            <CodeMirror
              value={value}
              onChange={(v) => {
                onChange(v);
                // 用户在这个视图里改字，视图就以这里为准。
                userPickedView.current = true;
                // 改对了就消掉上一轮的结论；还没改对时保留它，直到下一次离开编辑器。
                const next = parseError(v);
                if (!next) setError(null);
              }}
              // 离开编辑器时判一次合法性。逐键判会让编辑到一半的 JSON 一直亮着错误。
              onBlur={() => setError(parseError(value))}
              extensions={[json()]}
              theme={isDark ? oneDark : lightCodeTheme}
              basicSetup={{
                lineNumbers: true,
                foldGutter: true,
                highlightActiveLine: true,
                highlightActiveLineGutter: true,
              }}
              height="200px"
              className="text-sm"
            />
          </div>
          {error && (
            <div
              role="status"
              aria-live="polite"
              className={cn(
                'absolute right-2 top-2 z-10 flex max-w-[min(420px,60%)] items-center gap-1.5',
                'rounded-full border px-2.5 py-1 text-micro shadow-md',
                'border-destructive bg-destructive text-destructive-foreground',
              )}
              title={error}
              data-testid="schema-status-pill"
            >
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" aria-hidden />
              <span className="truncate font-mono">Schema JSON 格式有误：{error}</span>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
