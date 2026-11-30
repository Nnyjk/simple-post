import { useEffect, useRef } from 'react';
import {
  X,
  CheckCircle2,
  Copy,
  XSquare,
  LayersMinus,
  ArrowLeftToLine,
  ArrowRightToLine,
} from 'lucide-react';
import type { OpenTab } from '@/stores/app-store';
import { cn } from '@/lib/utils';
import { LAYER } from '@/components/ui/layers';
export interface TabContextMenuProps {
  anchor: { x: number; y: number };
  tabId: string;
  openTabs: OpenTab[];
  dirtyTabIds: Set<string>;
  onClose: () => void;
  /** 复制接口标签底下的那一行，并激活副本。只对 `kind === 'endpoint'` 的标签可用。 */
  onDuplicate: (id: string) => void;
  onCloseTab: (id: string) => void;
  onCloseOthers: () => void;
  onCloseLeft: () => void;
  onCloseRight: () => void;
  onCloseAll: () => void;
  onCloseSaved: () => void;
}

export function TabContextMenu({
  anchor,
  tabId,
  openTabs,
  dirtyTabIds,
  onClose,
  onDuplicate,
  onCloseTab,
  onCloseOthers,
  onCloseLeft,
  onCloseRight,
  onCloseAll,
  onCloseSaved,
}: TabContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);

  // 外部点击 / Esc 关闭。监听 mousedown，好让点击菜单项时先跑它自己的处理器。
  useEffect(() => {
    const onMouseDown = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    document.addEventListener('mousedown', onMouseDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onMouseDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [onClose]);

  // 夹到视口内，菜单不会生成在屏幕外。
  const style: React.CSSProperties = {
    position: 'fixed',
    top: anchor.y,
    left: anchor.x,
    // 首帧的猜测值 —— 下面的夹取会修正它。
  };
  // 挂载后测量并微调回视口内。
  useEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    if (r.right > window.innerWidth - 4) {
      el.style.left = `${Math.max(4, window.innerWidth - r.width - 4)}px`;
    }
    if (r.bottom > window.innerHeight - 4) {
      el.style.top = `${Math.max(4, window.innerHeight - r.height - 4)}px`;
    }
  }, [anchor.x, anchor.y]);

  const savedCount = openTabs.filter((t) => !dirtyTabIds.has(t.id)).length;
  const targetDirty = dirtyTabIds.has(tabId);
  // 只有已落盘的接口有可复制的那一行。草稿接口还没有 `nodes` 行（保存前只是渲染状态），
  // 项目 / 模块 / 集合也没有「复制一份」的语义。
  const canDuplicate = openTabs.find((t) => t.id === tabId)?.kind === 'endpoint';

  // 「左侧」与「右侧」以**被右键的那个标签**在标签条上的位置为准：左边是排在它前面的那些，
  // 右边是排在它后面的那些。
  const targetIndex = openTabs.findIndex((t) => t.id === tabId);
  const leftCount = targetIndex > 0 ? targetIndex : 0;
  const rightCount = targetIndex >= 0 ? openTabs.length - targetIndex - 1 : 0;
  const othersCount = openTabs.length - 1;

  return (
    <div
      ref={menuRef}
      role="menu"
      style={style}
      className={cn(
        'min-w-[200px] overflow-hidden rounded-md border border-border bg-popover py-1 text-xs shadow-lg',
        LAYER.contextMenu,
      )}
    >
      {canDuplicate && (
        <>
          <MenuItem
            icon={<Copy className="h-3.5 w-3.5" />}
            label="复制"
            onClick={() => onDuplicate(tabId)}
          />
          <div role="separator" className="my-1 h-px bg-border" />
        </>
      )}
      <MenuItem
        icon={<X className="h-3.5 w-3.5" />}
        label="关闭"
        shortcut={targetDirty ? '有未保存' : undefined}
        onClick={() => onCloseTab(tabId)}
      />
      <MenuItem
        icon={<LayersMinus className="h-3.5 w-3.5" />}
        label="关闭其他"
        shortcut={othersCount === 0 ? '无可关闭' : `${othersCount} 个`}
        disabled={othersCount === 0}
        onClick={onCloseOthers}
      />
      <MenuItem
        icon={<ArrowLeftToLine className="h-3.5 w-3.5" />}
        label="关闭左侧"
        shortcut={leftCount === 0 ? '无可关闭' : `${leftCount} 个`}
        disabled={leftCount === 0}
        onClick={onCloseLeft}
      />
      <MenuItem
        icon={<ArrowRightToLine className="h-3.5 w-3.5" />}
        label="关闭右侧"
        shortcut={rightCount === 0 ? '无可关闭' : `${rightCount} 个`}
        disabled={rightCount === 0}
        onClick={onCloseRight}
      />
      <MenuItem
        icon={<CheckCircle2 className="h-3.5 w-3.5" />}
        label="关闭已保存"
        shortcut={savedCount === 0 ? '无可关闭' : `${savedCount} 个`}
        disabled={savedCount === 0}
        onClick={onCloseSaved}
      />
      <MenuItem
        icon={<XSquare className="h-3.5 w-3.5" />}
        label="关闭所有"
        shortcut={`${openTabs.length} 个`}
        onClick={onCloseAll}
      />
    </div>
  );
}

function MenuItem({
  icon,
  label,
  shortcut,
  disabled,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  shortcut?: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      disabled={disabled}
      onClick={onClick}
      className={cn(
        'flex w-full items-center gap-2 px-2.5 py-1.5 text-left transition-colors',
        // 同上面标签行的理由：`--accent` 与它所处的 popover 底色几乎相同，
        // 实心 `bg-accent` 的 hover 在新阶梯上是空操作。
        'hover:bg-overlay-hover hover:text-foreground',
        'focus:bg-overlay-hover focus:text-foreground focus:outline-none',
        disabled && 'cursor-not-allowed text-faint hover:bg-transparent hover:text-faint',
      )}
    >
      <span className="shrink-0 text-muted-foreground">{icon}</span>
      <span className="flex-1">{label}</span>
      {shortcut && <span className="shrink-0 text-nano text-faint">{shortcut}</span>}
    </button>
  );
}
