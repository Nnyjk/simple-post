/**
 * 模块 / 集合标签页上的「Header 默认值」与「鉴权默认值」两块。
 *
 * 这一层配的东西会顺着树往下走：它的全部后代在各自的 Headers / Auth 页里都能看到这些条目，
 * 以只读行展示，并逐条决定这次请求用不用。这里调用 `lib/inherit.ts`（两处实现：`core::inherit`
 * 与 `src/lib/inherit.ts`，由 `fixtures/inheritance-parity.json` 对账）。
 *
 * 没有 Save 按钮。Header 表编辑期间只改本地草稿，焦点离开整张表（或切换节点、组件卸载）时
 * 才提交一次 —— 逐键写回会把中文输入法的组字过程也送进 SQLite。鉴权与继承行的开关是离散
 * 选择，仍然一点即存。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { KeyValue } from '@/types/domain';
import { useAppStore, useActiveEnvironment } from '@/stores/app-store';
import { enabledVars } from '@/lib/url';
import {
  ancestorDefaults,
  inheritedAuthRow,
  inheritedHeaderRows,
  nodeDefaultsOf,
  toggleDisabled,
} from '@/lib/inherit';
import { KeyValueEditor } from '@/features/http-tester/KeyValueEditor';
import { AuthEditor } from '@/features/http-tester/AuthEditor';
import { InheritedAuth, InheritedHeaders } from '@/features/http-tester/InheritedDefaults';
import { buildVarEntries } from '@/features/http-tester/model/varEntries';

/** 两份键值表是不是同样内容：`id` 定行身份，其余字段定内容。 */
function sameKeyValues(a: KeyValue[], b: KeyValue[]): boolean {
  return (
    a.length === b.length &&
    a.every((row, i) => {
      const other = b[i];
      return (
        row.id === other.id &&
        row.key === other.key &&
        row.value === other.value &&
        row.enabled === other.enabled &&
        (row.description ?? '') === (other.description ?? '')
      );
    })
  );
}

export function NodeDefaultsSection({ nodeId }: { nodeId: string }) {
  const nodes = useAppStore((s) => s.nodes);
  const nodeDefaults = useAppStore((s) => s.nodeDefaults);
  const updateNodeDefaults = useAppStore((s) => s.updateNodeDefaults);
  const env = useActiveEnvironment();

  const node = nodes.find((n) => n.id === nodeId);
  const own = nodeDefaults[nodeId];
  const storedHeaders = own?.headers;

  // Header 表：编辑只改这份草稿，`pending` 记住它属于哪个节点，离开表格时才写回一次。
  const [draft, setDraft] = useState<KeyValue[]>(() => storedHeaders ?? []);
  const editing = useRef(false);
  const pending = useRef<{ nodeId: string; headers: KeyValue[] } | null>(null);

  const commit = useCallback(() => {
    const next = pending.current;
    pending.current = null;
    if (!next) return;
    const stored = useAppStore.getState().nodeDefaults[next.nodeId]?.headers ?? [];
    if (sameKeyValues(stored, next.headers)) return;
    void updateNodeDefaults(next.nodeId, { headers: next.headers });
  }, [updateNodeDefaults]);

  // 切换节点：把上一位没提交的草稿补交掉，编辑态归零后由下一段 effect 换成新节点的值。
  useEffect(() => {
    editing.current = false;
    return commit;
  }, [nodeId, commit]);

  // 外部值（切节点、bootstrap 重读）替换草稿；手上有没提交的草稿时不覆盖用户手里的字符。
  // 只看编辑态会漏掉「删行把焦点一起删掉、浏览器不再派 blur」那条路：那时草稿已经当场
  // 提交、`pending` 已清空，没有东西可丢，外部值该能刷进来。
  useEffect(() => {
    if (editing.current && pending.current) return;
    const headers = storedHeaders ?? [];
    setDraft((current) => (sameKeyValues(current, headers) ? current : headers));
  }, [nodeId, storedHeaders]);
  const selfDefaults = useMemo(() => nodeDefaultsOf(nodeDefaults, nodeId), [nodeDefaults, nodeId]);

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
    const next = toggleDisabled(selfDefaults.disabledHeaders, headerId, enabled);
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
        <div
          onFocusCapture={() => {
            editing.current = true;
          }}
          onBlur={(e) => {
            // 表格内部的焦点移动（行间、添加按钮）不算离开，整张表失焦才提交。
            if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
            editing.current = false;
            commit();
          }}
        >
          <KeyValueEditor
            items={draft}
            onChange={(headers) => {
              setDraft(headers);
              pending.current = { nodeId, headers };
              // 删行会把焦点一起删掉，浏览器不会再派 blur：这是一次离散动作（与上面两个
              // 开关同类），当场提交。编辑态不在这里清 —— 焦点若还落在表内，用户可能正
              // 接着改下一行；刷新是否放行由上面那条「有没有没提交的草稿」决定。
              if (headers.length < draft.length) commit();
            }}
            keyPlaceholder="Header 名"
            valuePlaceholder="值（支持 {{var}}）"
            varEntries={varEntries}
            envName={env?.name}
          />
        </div>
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
