import { BookOpen, PencilLine } from 'lucide-react';
import { InlineEdit } from '@/components/ui/InlineEdit';
import { TagInput } from '@/components/ui/tag-input';
import { Tabs } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import type { EndpointSurface } from '@/stores/slices/ui-prefs';
import type { ResourceNode } from '@/types/domain';

/**
 * 接口头 —— 标题、标签与描述，右端是工作 / 文档两个工作面之间的切换。
 *
 * 切换住在这里而不是页签条上：它换的是**整块工作面**（地址栏、页签与各编辑页都跟着换），
 * 而页签条自己也在被换掉的那一侧。
 *
 * 文档模式下标题、标签、描述都是**只读**的：这一面没有任何保存入口（保存按钮随地址栏一起
 * 让位），能改却存不下去比不能改更糟。要改就切回工作模式。
 */
export function EndpointHeader({
  endpoint,
  isDraft,
  namingDraft,
  onNamingDraftChange,
  tags,
  saveEndpointName,
  saveEndpointDescription,
  patchDraft,
  surface,
  onSurfaceChange,
}: {
  endpoint: ResourceNode;
  isDraft: boolean;
  namingDraft: boolean;
  onNamingDraftChange: (next: boolean) => void;
  tags: string[];
  saveEndpointName: (next: string) => void;
  saveEndpointDescription: (next: string) => void;
  patchDraft: (patch: { tags: string[] }) => void;
  /** 当前工作面。 */
  surface: EndpointSurface;
  onSurfaceChange: (next: EndpointSurface) => void;
}) {
  const readOnly = surface === 'docs';

  return (
    <div className="flex shrink-0 items-start gap-2 border-b border-border px-4 pb-3 pt-2">
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-1.5">
          {readOnly ? (
            <h1 className="max-w-md truncate px-1 py-0.5 text-sm font-semibold">{endpoint.name}</h1>
          ) : (
            <InlineEdit
              key={`name-${endpoint.id}`}
              value={endpoint.name}
              onSave={saveEndpointName}
              testId="endpoint-name-input"
              // 只对草稿受控，由 `namingDraft` 在新建接口时打开编辑器。传 `undefined` 则
              // 已保存的接口维持编辑器自身的双击行为，不受影响。
              editing={isDraft ? namingDraft : undefined}
              onEditingChange={(next) => {
                if (isDraft) onNamingDraftChange(next);
              }}
              className="max-w-md text-sm font-semibold"
              display={() => (
                <h1
                  className="cursor-text truncate rounded-sm px-1 py-0.5 text-sm font-semibold hover:bg-overlay-hover"
                  title="双击重命名"
                >
                  {endpoint.name}
                </h1>
              )}
            />
          )}
          {readOnly ? (
            tags.length > 0 && (
              <div className="flex flex-wrap items-center gap-1 px-1" data-testid="endpoint-tags">
                {tags.map((tag) => (
                  <span
                    key={tag}
                    className="inline-flex items-center rounded-md border border-border bg-muted/60 px-1.5 py-0.5 text-micro font-medium text-foreground"
                  >
                    {tag}
                  </span>
                ))}
              </div>
            )
          ) : (
            <TagInput
              value={tags}
              onChange={(tags) => patchDraft({ tags })}
              placeholder="+ 标签"
              className="min-w-[140px] max-w-[320px] border-transparent bg-transparent px-1 py-0.5 focus-within:ring-0 focus-within:ring-offset-0"
            />
          )}
        </div>
        {readOnly ? (
          endpoint.description ? (
            <p className="mt-0.5 max-w-2xl px-1 text-xs text-muted-foreground">
              {endpoint.description}
            </p>
          ) : null
        ) : (
          <InlineEdit
            key={`desc-${endpoint.id}`}
            value={endpoint.description ?? ''}
            onSave={saveEndpointDescription}
            // 描述允许清空 —— 否则空草稿会被当成取消，字段保留旧值而不是回到「无描述」。
            commitEmpty
            testId="endpoint-description-input"
            className="mt-0.5 h-6 max-w-2xl text-xs"
            placeholder="一句话说明这个接口的用途…"
            display={() => (
              <p
                className={cn(
                  'mt-0.5 cursor-text truncate rounded-sm px-1 text-xs text-muted-foreground',
                  'hover:bg-overlay-hover',
                  !endpoint.description && 'italic text-faint',
                )}
                title="双击编辑描述"
              >
                {endpoint.description || '双击添加描述…'}
              </p>
            )}
          />
        )}
      </div>
      <div className="shrink-0 pl-2">
        <Tabs
          variant="segmented"
          items={[
            {
              id: 'work',
              label: (
                <span className="flex items-center gap-1.5">
                  <PencilLine className="h-3.5 w-3.5" aria-hidden />
                  工作
                </span>
              ),
            },
            {
              id: 'docs',
              label: (
                <span className="flex items-center gap-1.5">
                  <BookOpen className="h-3.5 w-3.5" aria-hidden />
                  文档
                </span>
              ),
            },
          ]}
          value={surface}
          onChange={(id) => onSurfaceChange(id as EndpointSurface)}
        />
      </div>
    </div>
  );
}
