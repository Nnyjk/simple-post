/**
 * 模块 / 集合标签页上的「Header 默认值」与「鉴权默认值」两块。
 *
 * 这一层配的东西会顺着树往下走：它的全部后代在各自的 Headers / Auth 页里都能看到这些条目，
 * 以只读行展示，并逐条决定这次请求用不用。合并规则只有一处实现（`lib/inherit.ts`）。
 *
 * 没有 Save 按钮：改动即落库，与 `AutoSaveInput` 的即时保存同一套做法。
 */
import { useMemo } from 'react';
import { useAppStore, useActiveEnvironment } from '@/stores/app-store';
import { enabledVars } from '@/lib/url';
import { ancestorDefaults, inheritedAuthRow, inheritedHeaderRows } from '@/lib/inherit';
import { KeyValueEditor } from '@/features/http-tester/KeyValueEditor';
import { AuthEditor } from '@/features/http-tester/AuthEditor';
import { InheritedAuth, InheritedHeaders } from '@/features/http-tester/InheritedDefaults';
import { buildVarEntries } from '@/features/http-tester/model/varEntries';

export function NodeDefaultsSection({ nodeId }: { nodeId: string }) {
  const nodes = useAppStore((s) => s.nodes);
  const nodeDefaults = useAppStore((s) => s.nodeDefaults);
  const updateNodeDefaults = useAppStore((s) => s.updateNodeDefaults);
  const env = useActiveEnvironment();

  const node = nodes.find((n) => n.id === nodeId);
  const own = nodeDefaults[nodeId];
  const selfDefaults = useMemo(
    () => ({
      disabledHeaders: own?.disabledHeaders ?? [],
      authInheritDisabled: own?.authInheritDisabled ?? false,
    }),
    [own],
  );

  const chain = useMemo(
    () => [
      ...ancestorDefaults({ nodes, defaults: nodeDefaults }, node ?? null),
      {
        nodeId,
        name: node?.name ?? '',
        kind: node?.kind ?? ('collection' as const),
        headers: own?.headers ?? [],
        auth: own?.auth ?? { kind: 'none' as const },
        ...selfDefaults,
      },
    ],
    [nodes, nodeDefaults, node, own, nodeId, selfDefaults],
  );
  const inheritedHeaders = useMemo(() => inheritedHeaderRows(chain), [chain]);
  const inheritedAuth = useMemo(() => inheritedAuthRow(chain), [chain]);
  const varEntries = useMemo(() => buildVarEntries(env, []), [env]);
  const vars = useMemo(() => (env ? enabledVars(env) : {}), [env]);

  if (!node) return null;

  const toggleHeader = (headerId: string, enabled: boolean) => {
    const current = selfDefaults.disabledHeaders;
    const next = enabled
      ? current.filter((id) => id !== headerId)
      : current.includes(headerId)
        ? current
        : [...current, headerId];
    void updateNodeDefaults(nodeId, { disabledHeaders: next });
  };

  return (
    <>
      <section className="px-6 pb-1 pt-5">
        <div className="mb-3">
          <h2 className="label-caps-strong">Header 默认值</h2>
          <p className="mt-0.5 text-micro text-muted-foreground">
            本层以下的所有接口都会带上这些 Header · 与接口自己的 Header 同名时以接口为准
          </p>
        </div>
        <InheritedHeaders rows={inheritedHeaders} onToggle={toggleHeader} />
        <KeyValueEditor
          items={own?.headers ?? []}
          onChange={(headers) => void updateNodeDefaults(nodeId, { headers })}
          keyPlaceholder="Header 名"
          valuePlaceholder="值（支持 {{var}}）"
          varEntries={varEntries}
          envName={env?.name}
        />
      </section>

      <section className="px-6 pb-1 pt-5">
        <div className="mb-3">
          <h2 className="label-caps-strong">鉴权默认值</h2>
          <p className="mt-0.5 text-micro text-muted-foreground">
            本层以下的接口默认用这份鉴权 · 接口自己配了鉴权时以接口那份为准
          </p>
        </div>
        {inheritedAuth && (own?.auth ?? { kind: 'none' }).kind === 'none' && (
          <InheritedAuth
            row={inheritedAuth}
            varEntries={varEntries}
            envName={env?.name}
            vars={vars}
            onToggle={(enabled) =>
              void updateNodeDefaults(nodeId, { authInheritDisabled: !enabled })
            }
          />
        )}
        <AuthEditor
          value={own?.auth ?? { kind: 'none' }}
          onChange={(auth) => void updateNodeDefaults(nodeId, { auth })}
          varEntries={varEntries}
          envName={env?.name}
          vars={vars}
        />
      </section>
    </>
  );
}
