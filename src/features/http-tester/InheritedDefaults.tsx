import { KeyValueEditor } from './KeyValueEditor';
import { AuthEditor } from './AuthEditor';
import type { VarEntry } from './var-hint';
import type { InheritedAuthRow, InheritedHeaderRow } from '@/lib/inherit';

/**
 * 接口 Headers / Auth 页上「继承自上级」的那一块。
 *
 * 行来自 `lib/inherit.ts` 的三态判断：勾选框开着 = 这次请求会带上它；被上层停用的行勾选框
 * 置灰，并在小标题旁写明是哪一层停用的 —— 在接口这个位置上改不回来。
 */
export function InheritedHeaders({
  rows,
  onToggle,
  disabledHint,
}: {
  rows: InheritedHeaderRow[];
  /** 勾掉 / 勾回一条继承来的 Header。参数是那一行的 id 与目标状态。 */
  onToggle: (headerId: string, enabled: boolean) => void;
  /** 非空时所有勾选框都不可点，并显示这句话（草稿还没有节点行可写）。 */
  disabledHint?: string;
}) {
  if (rows.length === 0) return null;
  // `groups` 按 `ownerId` 合并相邻同源行（链上可能有同名但 id 不同的节点）；每个来源只写一次标题。
  const groups: { ownerId: string; ownerName: string; rows: InheritedHeaderRow[] }[] = [];
  for (const row of rows) {
    const last = groups[groups.length - 1];
    if (last && last.ownerId === row.ownerId) last.rows.push(row);
    else groups.push({ ownerId: row.ownerId, ownerName: row.ownerName, rows: [row] });
  }
  const hintOff = disabledHint !== undefined && disabledHint !== '';

  return (
    <div className="border-b border-border/60">
      {groups.map((group) => {
        const blockedBy = group.rows.find((r) => r.disabledBy !== null && !r.toggleable);
        const toggleDisabled = hintOff
          ? new Set(group.rows.map((r) => r.header.id))
          : new Set(group.rows.filter((r) => !r.toggleable).map((r) => r.header.id));
        return (
          <div key={group.ownerId}>
            <div className="flex items-center gap-2 px-4 pt-3 text-micro text-muted-foreground">
              <span className="label-caps-strong">继承自 {group.ownerName}</span>
              {blockedBy && (
                <span className="text-warning-foreground">已在 {blockedBy.disabledBy} 停用</span>
              )}
            </div>
            <KeyValueEditor
              // 勾选框显示的是**这次请求用不用它**（`applies`），不是这一层自己那份的
              // `enabled`：被停用的行在来源那份里仍然是启用的。
              items={group.rows.map((r) => ({ ...r.header, enabled: r.applies }))}
              // `KeyValueEditor` 只读；勾选框变化时 `onChange` 找出 `enabled` 与 `applies` 不一致的那一行并回传。
              onChange={(items) => {
                for (const next of items) {
                  const prev = group.rows.find((r) => r.header.id === next.id);
                  if (prev && prev.applies !== next.enabled) onToggle(next.id, next.enabled);
                }
              }}
              readOnly
              toggleDisabled={toggleDisabled}
            />
          </div>
        );
      })}
      {hintOff && <p className="px-4 pb-3 text-micro text-muted-foreground">{disabledHint}</p>}
    </div>
  );
}

/**
 * 接口 Auth 页上「继承自上级」的那一行：一个勾选框决定这次请求用不用它，下面是只读的鉴权
 * 表单。
 */
export function InheritedAuth({
  row,
  varEntries,
  envName,
  vars,
  onToggle,
  disabledHint,
}: {
  row: InheritedAuthRow;
  varEntries: VarEntry[];
  envName?: string;
  vars: Record<string, string>;
  /** 勾掉 / 勾回继承来的鉴权。 */
  onToggle: (enabled: boolean) => void;
  /** 非空时勾选框不可点，并显示这句话。 */
  disabledHint?: string;
}) {
  const hintOff = disabledHint !== undefined && disabledHint !== '';
  const blocked = row.disabledBy !== null && !row.toggleable;
  return (
    <div className="border-b border-border/60">
      <div className="flex items-center gap-2 px-4 pt-3 text-micro text-muted-foreground">
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            checked={row.applies}
            disabled={hintOff || blocked || row.overridden}
            onChange={(e) => onToggle(e.target.checked)}
            className="h-3.5 w-3.5 cursor-pointer accent-primary"
          />
          <span className="label-caps-strong">应用上级鉴权 · 继承自 {row.ownerName}</span>
        </label>
        {blocked && <span className="text-warning-foreground">已在 {row.disabledBy} 停用</span>}
        {row.overridden && (
          <span className="text-warning-foreground">本层自己配了鉴权，上级这份不生效</span>
        )}
      </div>
      <AuthEditor
        value={row.auth}
        onChange={() => {
          // 只读表单的 onChange：勾选框是这里唯一的入口，控件本身不可编辑。
        }}
        varEntries={varEntries}
        envName={envName}
        vars={vars}
        readOnly
      />
      {hintOff && <p className="px-4 pb-3 text-micro text-muted-foreground">{disabledHint}</p>}
    </div>
  );
}
