/**
 * MethodPill —— 代表 HTTP 动词的那枚小彩色徽标。两档尺寸覆盖全部展示位置：
 *
 * - `xs` → 16×16 单字母小片，用在资源树 endpoint 条目这类紧凑行里，只显示动词首字母。
 * - `sm` → 正常标签尺寸的药丸，放得下完整动词，用在 HttpTester 的 URL 栏、下拉行等处。
 *
 * 两种视觉口味：`solid` 是满色底 + 按底色亮度选的近黑/白字，用于 URL 栏里当前动词；
 * `tinted` 是该色以 15% alpha 作底 + 该色与 `--foreground` 调出的字色，用在下拉行与树行。
 *
 * 同一个 method 在任何尺寸 / 口味下都是同一个色相。HSL → alpha-15 的映射放在
 * `methodTint()` 里，好让邻近代码复用而不必重新实现。
 */

import type { HttpMethod } from '@/types/domain';
import { cn, methodColorVar, readableInk } from '@/lib/utils';

export type MethodPillSize = 'xs' | 'sm';
export type MethodPillVariant = 'solid' | 'tinted';

export interface MethodPillProps {
  method: HttpMethod;
  /** 单字母方块还是完整标签。默认 `sm`（完整标签）。 */
  size?: MethodPillSize;
  /** 视觉口味。默认 `solid`（最高对比）。 */
  variant?: MethodPillVariant;
  /** 隐藏文字，只留色块 + aria-label。 */
  hideLabel?: boolean;
  className?: string;
  /**
   * 覆盖显示的文字。默认是完整 method（`size="xs"` 时为首字母）。
   */
  label?: string;
  title?: string;
}

const SIZE_XS = 'h-4 w-4 rounded text-nano';
const SIZE_SM = 'h-6 min-w-[3.25rem] rounded-md px-1.5 text-nano tracking-wider';

const VARIANT_TINTED = 'border';

export function MethodPill({
  method,
  size = 'sm',
  variant = 'solid',
  hideLabel = false,
  className,
  label,
  title,
}: MethodPillProps) {
  const text = label ?? (size === 'xs' ? method.charAt(0).toUpperCase() : method);

  // solid 变体把颜色当背景；文字色不能写死 white —— method 色相不随主题变化，白字压
  // 中高明度色相只有 2~3:1（见 `readableInk`），故按底色亮度选近黑/白。tinted 变体用该色
  // 15% alpha 作底、满饱和作字色——见下方 `methodTint`
  const style =
    variant === 'tinted'
      ? methodTint(method)
      : { backgroundColor: methodColorVar(method), color: readableInk(methodColorVar(method)) };

  return (
    <span
      role="img"
      aria-label={method}
      title={title ?? method}
      className={cn(
        'inline-flex shrink-0 items-center justify-center font-mono font-bold uppercase tabular-nums',
        size === 'xs' ? SIZE_XS : SIZE_SM,
        variant === 'tinted' && VARIANT_TINTED,
        className,
      )}
      style={style}
    >
      {hideLabel ? '' : text}
    </span>
  );
}

/**
 * 着色的 "tinted" 一组：15% alpha 底 + 与主题前景调过的字色 + 30% alpha 边框（药丸边缘在
 * hover/focus 时仍看得见）。`methodColorVar` 返回不带逗号的现代 HSL 三元组（如
 * `hsl(142 71% 45%)`），这里用斜杠语法补上 alpha 通道。
 *
 * 字色不能用满饱和的原色：色相不随主题翻转，浅色档里 `hsl(38 92% 50%)` 压在 15% 同色底
 * 上只有 1.9:1，`hsl(217 91% 60%)` 也只有 3.8:1。故按 35:65 与 `--foreground` 做 srgb
 * 混合——浅色档里被压向近黑、暗色档里被提向近白，两个极性的 card 上都过 4.5:1，色相仍认得出。
 */
function methodTint(method: HttpMethod): {
  backgroundColor: string;
  color: string;
  borderColor: string;
} {
  const inner = methodColorVar(method).replace(/^hsl\(|\)$/g, '');
  return {
    backgroundColor: `hsl(${inner} / 0.15)`,
    color: `color-mix(in srgb, hsl(${inner}) 35%, hsl(var(--foreground)))`,
    borderColor: `hsl(${inner} / 0.3)`,
  };
}
