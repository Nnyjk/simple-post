import type { ReactNode } from 'react';
import { Button } from './button';
import { Tooltip } from './tooltip';
import { LAYER } from './layers';
import { cn } from '@/lib/utils';

export interface FloatToolbarAction {
  /** 稳定的键，同时用作 React 的 key。 */
  id: string;
  /** 按钮的提示文案。 */
  label: string;
  /** 按钮处于开启态时替换 `label` 的提示文案。 */
  activeLabel?: string;
  icon: ReactNode;
  onClick: () => void;
  /** 开启态：按钮留下按下底色，提示改用 `activeLabel`。 */
  active?: boolean;
  disabled?: boolean;
  testId?: string;
}

export interface FloatToolbarProps {
  actions: FloatToolbarAction[];
  /**
   * 就地排布，占一行里的一个格子，不用绝对定位。请求体页的载荷工具栏与「树 / Raw」开关
   * 并排在同一行，故它不能浮在内容之上 —— 那一行本身就是给它的。
   */
  inline?: boolean;
  className?: string;
}

/**
 * 浮在内容区右上角的一排小图标按钮。
 *
 * 它只负责定位与提示，按钮的语义全在 `actions` 里 —— 响应体与请求体两侧因此共用同一
 * 个工具条，而不是各写一份。默认浮在内容右上角之上，宿主容器必须 `relative`；`inline`
 * 时不定位，占所在行里的一个格子。
 */
export function FloatToolbar({ actions, inline = false, className }: FloatToolbarProps) {
  return (
    <div
      data-testid="float-toolbar"
      className={cn(
        'flex items-center gap-0.5 rounded-md border border-border bg-card/90 p-0.5 shadow-sm',
        inline ? 'relative' : cn('absolute right-2 top-2 backdrop-blur', LAYER.popover),
        className,
      )}
    >
      {actions.map((action) => {
        const hint = action.active ? (action.activeLabel ?? action.label) : action.label;
        // 开关的可访问名要稳定：名字跟着状态变的话，读屏会念「取消自动换行，已按下」——
        // 名字在描述动作，`aria-pressed` 又说是开着的。故开关用 `label` 取名，状态交给
        // `aria-pressed`；`hint` 只给 Tooltip 与那些没有开合之分的按钮（复制）。
        const name = action.activeLabel ? action.label : hint;
        return (
          <Tooltip key={action.id} content={hint} side="bottom">
            <Button
              variant="ghost"
              size="icon"
              className={cn('h-7 w-7', action.active && 'bg-overlay-hover text-accent-foreground')}
              onClick={action.onClick}
              disabled={action.disabled}
              aria-pressed={action.active}
              // 按钮只有图标：读屏拿到的这个名字要与 Tooltip 说的一致。
              aria-label={name}
              data-testid={action.testId}
            >
              {action.icon}
            </Button>
          </Tooltip>
        );
      })}
    </div>
  );
}
