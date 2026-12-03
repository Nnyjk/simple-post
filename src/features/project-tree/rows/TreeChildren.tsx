import { useEffect, useRef, type ReactNode } from 'react';
import { gsap, motionSafe, useGSAP } from '@/lib/gsap';
import { REVEAL_MAX_ROWS, isBulkExpandFresh, revealPlan } from '../tree-motion';

/** 逐行淡入的时长与位移。 */
const REVEAL_DURATION = 0.2;
const REVEAL_Y = 4;

/**
 * 本容器**自己的**直接行，最多 `limit` 个。
 *
 * 不下潜进嵌套的 `TreeChildren`：那里面的行由各自的容器负责，再淡入一次就是重复动画。
 * 行数只决定「一次浮现多少行」，与数据量无关 —— 200 个接口的集合也只取前几个。
 */
function directRows(el: HTMLElement, limit: number): HTMLElement[] {
  const rows: HTMLElement[] = [];
  const visit = (parent: Element) => {
    for (const child of Array.from(parent.children)) {
      if (rows.length >= limit) return;
      if (child.hasAttribute('data-tree-children')) continue;
      if (child.hasAttribute('data-tree-row')) {
        rows.push(child as HTMLElement);
        continue;
      }
      visit(child);
    }
  };
  visit(el);
  return rows;
}

/**
 * 包裹树节点的子级（模块 → CollectionBranch，或 CollectionRow → 接口 + 子集合）。
 *
 * 收起时本组件直接不渲染：几百行的树收起后不该继续挂着所有行。展开时取前几行做一次总时长
 * 封顶的错峰淡入；批量展开 / 收起让整棵树同帧改状态，那时直落终态、不补间。
 */
export function TreeChildren({ expanded, children }: { expanded: boolean; children: ReactNode }) {
  const containerRef = useRef<HTMLDivElement>(null);
  // `useGSAP` 除每次依赖变化外，挂载时也会跑一次回调。初期即展开的分支随首帧一起出现，
  // 不该再淡入一次。
  const isFirstRun = useRef(true);
  // 上一次注册的偏好监听清理函数。`useGSAP` 在依赖变化时只在卸载才跑上一轮的清理
  // （没开 `revertOnUpdate`），故由本组件自己撤。
  const stopMotion = useRef<(() => void) | null>(null);

  // 卸载时撤掉最后一次注册的监听。**不**从 `useGSAP` 回调里 `return`：那个返回值会被
  // context 收作清理函数并一直留到卸载，每展开一次就多留一份引用着那批行的闭包。
  useEffect(() => () => stopMotion.current?.(), []);

  useGSAP(
    () => {
      // 收起分支没有机会交回清理函数：不在这里撤，上一次注册的监听会留到卸载，偏好翻转时
      // 它会把已经收起的容器重新展开。
      stopMotion.current?.();
      stopMotion.current = null;

      // 首次挂载即展开时随首帧一起出现，不再淡入；首个状态变化自己的动画不受这次吞掉影响。
      if (isFirstRun.current) {
        isFirstRun.current = false;
        return;
      }
      const el = containerRef.current;
      if (!el || !expanded || isBulkExpandFresh()) return;

      const rows = directRows(el, REVEAL_MAX_ROWS);
      const plan = revealPlan(rows.length);
      if (plan.rows <= 1) return;
      stopMotion.current = motionSafe(
        () => {
          gsap.from(rows, {
            opacity: 0,
            y: REVEAL_Y,
            duration: REVEAL_DURATION,
            stagger: { each: plan.each, amount: plan.amount },
            ease: 'power2.out',
            overwrite: 'auto',
          });
        },
        () => gsap.set(rows, { opacity: 1, y: 0 }),
      );
    },
    { dependencies: [expanded], scope: containerRef },
  );

  if (!expanded) return null;
  return (
    <div ref={containerRef} data-tree-children="">
      {children}
    </div>
  );
}
