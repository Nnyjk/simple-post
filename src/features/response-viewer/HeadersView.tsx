import { cn } from '@/lib/utils';

/** 响应头的键值表。 */
export function HeadersView({
  headers,
  className,
}: {
  headers: Record<string, string>;
  /** 覆盖默认的 `p-4`。文档页的示例卡要求左右内边距与相邻区块对齐。 */
  className?: string;
}) {
  return (
    <div className={cn('p-4', className)}>
      <table className="w-full text-sm">
        <tbody>
          {Object.entries(headers).map(([k, v]) => (
            <tr key={k} className="border-b border-border/50 last:border-0">
              <td className="w-1/3 py-1.5 pr-4 align-top font-mono text-xs text-muted-foreground">
                {k}
              </td>
              <td className="py-1.5 align-top font-mono text-xs text-foreground/90 break-all">
                {v}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
