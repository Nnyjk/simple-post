import { KeyValueEditor, type KeySuggestion } from './KeyValueEditor';
import { InheritedAuth, InheritedHeaders } from './InheritedDefaults';
import type { InheritedAuthRow, InheritedHeaderRow } from '@/lib/inherit';
import { PathParamsEditor } from './PathParamsEditor';
import { BodyEditor } from './BodyEditor-lazy';
import { AuthEditor } from './AuthEditor';
import { DocsEditor } from './DocsEditor-lazy';
import { SchemaSection } from './SchemaSection-lazy';
import { ResponseEditor } from './ResponseEditor-lazy';
import { ScriptPanel } from './ScriptPanel';
import { GraphQlPanel, type GraphQlPanelTools } from './GraphQlPanel';
import { TlsPanel } from './TlsPanel';
import type { EndpointDraft } from '@/stores/store-types';
import type { TabUploadProgress } from '@/stores/slices/ui-response';
import type { FormatResult } from '@/lib/utils';
import type {
  AuthConfig,
  GraphQlRequest,
  KeyValue,
  RequestBody,
  ResponseDefinition,
  TlsSettings,
} from '@/types/domain';
import type { TesterTabId } from './tabs/tabItems';
import type { VarEntry } from './var-hint';

/** 页签 id 的唯一来源在 `tabs/tabItems`：GraphQL 与 Body 争同一个位置。 */
export type { TesterTabId };

/**
 * 页签内容区 —— 只渲染当前那一页编辑器。
 *
 * 每个编辑器都写草稿而非已存的 detail 行；错误徽标由父组件钉住（校验是
 * 发送 / 保存 / 格式化 触发的动作，而非从输入派生出的值）。
 */
export function RequestTabPanels({
  tab,
  params,
  pathParams,
  url,
  headers,
  body,
  auth,
  docs,
  responses,
  preRequestScript,
  testScript,
  tls,
  globalTls,
  headerSuggestions,
  validationError,
  pathParamError,
  varEntries,
  envName,
  vars,
  graphql,
  graphqlTools,
  patchDraft,
  onFormatResult,
  endpointId,
  uploadProgress,
  inheritedHeaders,
  inheritedAuth,
  onToggleInheritedHeader,
  onToggleInheritedAuth,
  inheritedDisabledHint,
}: {
  tab: TesterTabId;
  params: KeyValue[];
  pathParams: KeyValue[];
  /** 用来派生路径参数名单的那份路径 —— 改写之后的那一份，故改写目标里的占位符也在内。 */
  url: string;
  headers: KeyValue[];
  body: RequestBody;
  auth: AuthConfig;
  docs: string;
  /** 文档用的响应定义。发送请求不读它。 */
  responses: ResponseDefinition[];
  /** 前置脚本的当前文本。 */
  preRequestScript: string;
  /** 测试脚本的当前文本。 */
  testScript: string;
  /** 端点自己那份 HTTPS 出站设置。`null` = 继承全局默认。 */
  tls: TlsSettings | null;
  /** 全局默认那份 HTTPS 出站设置。 */
  globalTls: TlsSettings;
  headerSuggestions: KeySuggestion[];
  validationError: string | null;
  /** 路径参数缺值时拦下发送的原因。 */
  pathParamError: string | null;
  /** 变量候选：环境变量与动态变量并进同一份列表。 */
  varEntries: VarEntry[];
  /** 当前环境名，显示在候选浮层的标题上。 */
  envName: string | undefined;
  /** 变量池：取 OAuth2 token 时送给后端，让它替换配置里那四个字段的 `{{var}}`。 */
  vars: Record<string, string>;
  graphql: GraphQlRequest | null;
  /** schema 状态、补全与查询历史的来源，由页面层交给 GraphQL 页签。 */
  graphqlTools: GraphQlPanelTools;
  patchDraft: (patch: Partial<EndpointDraft>) => void;
  onFormatResult: (result: FormatResult) => void;
  /** 当前标签 id。文件分片的读取状态按它重置。 */
  endpointId: string;
  /** 当前标签这一次发送的传输进度。 */
  uploadProgress: TabUploadProgress | null;
  /** 继承来的 Header 行（祖先链，不含自己），按来源分组展示在 Headers 页顶部。 */
  inheritedHeaders: InheritedHeaderRow[];
  /** 继承来的鉴权行；`null` = 没有可继承的鉴权，不渲染那一块。 */
  inheritedAuth: InheritedAuthRow | null;
  onToggleInheritedHeader: (headerId: string, enabled: boolean) => void;
  onToggleInheritedAuth: (enabled: boolean) => void;
  /** 非空时继承行的勾选框不可点，并显示这句话（草稿还没有节点行可写）。 */
  inheritedDisabledHint?: string;
}) {
  return (
    <div className={tab === 'body' ? 'flex min-h-0 flex-1 flex-col' : 'min-h-0 flex-1'}>
      {tab === 'params' && (
        <KeyValueEditor
          items={params}
          onChange={(items) => patchDraft({ params: items })}
          keyPlaceholder="query 参数名"
          valuePlaceholder="值（支持 {{var}}）"
          varEntries={varEntries}
          envName={envName}
        />
      )}
      {tab === 'path' && (
        <PathParamsEditor
          url={url}
          items={pathParams}
          error={pathParamError}
          onChange={(items) => patchDraft({ pathParams: items })}
        />
      )}
      {tab === 'headers' && (
        <>
          <InheritedHeaders
            rows={inheritedHeaders}
            onToggle={onToggleInheritedHeader}
            disabledHint={inheritedDisabledHint}
          />
          <KeyValueEditor
            items={headers}
            onChange={(items) => patchDraft({ headers: items })}
            keyPlaceholder="Header 名"
            valuePlaceholder="值"
            // 最近使用（项目范围收拢）与内置列表合并 —— 见
            // common-headers.ts::buildHeaderSuggestions。
            keySuggestions={headerSuggestions}
            varEntries={varEntries}
            envName={envName}
          />
        </>
      )}
      {tab === 'graphql' && (
        <GraphQlPanel
          value={graphql}
          onChange={(next) => patchDraft({ graphql: next })}
          {...graphqlTools}
        />
      )}
      {tab === 'body' && (
        <BodyEditor
          endpointId={endpointId}
          uploadProgress={uploadProgress}
          value={body}
          onChange={(body) => patchDraft({ body })}
          // 错误由父组件钉住：校验是 发送 / 保存 / 格式化 触发的动作，而非从输入派生
          // 出的值。
          validationError={validationError}
          // 格式化 已经解析过内容，其结果直接定徽标。此处再跑 `runValidation` 检查的
          // 是格式化前的草稿（本次渲染的闭包），即用户刚解析失败的那份内容。
          onFormatResult={onFormatResult}
          varEntries={varEntries}
          envName={envName}
        />
      )}
      {tab === 'auth' && (
        <>
          {inheritedAuth && (
            <InheritedAuth
              row={inheritedAuth}
              varEntries={varEntries}
              envName={envName}
              vars={vars}
              onToggle={onToggleInheritedAuth}
              disabledHint={inheritedDisabledHint}
            />
          )}
          <AuthEditor
            value={auth}
            onChange={(auth) => patchDraft({ auth })}
            varEntries={varEntries}
            envName={envName}
            vars={vars}
          />
        </>
      )}
      {tab === 'docs' && (
        // 整页滚动：Markdown 编辑器是一个定高的框，定义区接在它下面。上面那一栏（tester
        // 面板）只有一百多像素，再把两者各分一半会两边都看不清。
        <div className="h-full min-h-0 overflow-y-auto overscroll-contain px-4 py-3">
          <div className="flex flex-col gap-6">
            <div className="h-72 overflow-hidden rounded-md border border-border">
              <DocsEditor value={docs} onChange={(docs) => patchDraft({ docs })} />
            </div>
            {/* 请求体定义与 Markdown 文档同住这一页：两者都是「这个接口长什么样」。 */}
            <SchemaSection
              value={body.schema ?? ''}
              onChange={(schema) => patchDraft({ body: { ...body, schema: schema || undefined } })}
            />
          </div>
        </div>
      )}
      {tab === 'response' && (
        <ResponseEditor value={responses} onChange={(responses) => patchDraft({ responses })} />
      )}
      {tab === 'script' && (
        <ScriptPanel
          preRequest={preRequestScript}
          test={testScript}
          onPreRequestChange={(preRequestScript) => patchDraft({ preRequestScript })}
          onTestChange={(testScript) => patchDraft({ testScript })}
        />
      )}
      {tab === 'tls' && (
        <TlsPanel
          value={tls}
          globalSettings={globalTls}
          onChange={(next) => patchDraft({ tls: next })}
        />
      )}
    </div>
  );
}
