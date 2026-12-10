/**
 * WorkspaceShell —— 项目激活时的应用框架。
 *
 * `App.tsx` 按 `activeProjectId === ''` 在两个界面间切换：独立的欢迎页，与本组件。把工作区
 * 放在自己的模块里，才让 `App.tsx` 能 `lazy()` 它 —— 于是打开应用只取 store 与项目选择器。
 * 树、顶栏、HTTP tester、设置面板与 CodeMirror 编辑器，都要等用户真的进入项目才取。这与
 * `bootstrap-slice.ts` 里的两层 `bootstrap()` 配套。
 *
 * `ProjectTree` 只在项目激活后挂载：没有项目时它只有「尚未选择项目」一列占位——一条
 * 死掉的 256px 面板，外加一个搜索框、一个必然失败的「新建」按钮。
 *
 * 没有项目时也要能到设置面板这件事由 `App.tsx` 负责（`features/settings/SettingsSurface.tsx`），
 * 本外壳因此不必在没有树的情况下渲染设置。两个宿主挂载的是同一个 `SettingsPanel`。
 */

import { Suspense, lazy, useCallback, useDeferredValue, useEffect, useRef, useState } from 'react';
import { TopBar } from '@/features/top-bar/TopBar';
import { ProjectTree } from '@/features/project-tree/ProjectTree';
import { HttpTester } from '@/features/http-tester/HttpTester';
import { WorkspaceTabs } from '@/features/workspace/WorkspaceTabs';
import { Splitter } from '@/components/ui/splitter';
import { LoadingChip, LoadingState } from '@/components/ui/loading-indicator';
import { gsap, motionSafe, useGSAP } from '@/lib/gsap';
import { useAppStore } from '@/stores/app-store';
import type { OpenTab } from '@/stores/store-types';
import type { RequestProtocol } from '@/types/domain';

// ---------------------------------------------------------------------------
// 代码分割 —— 每个 lazy 边界的原因见其上方的说明。这些都是只存在于*本外壳之内*的面板，
// 故把它们异步化在首屏毫无代价（本外壳本身就已是异步 chunk）。
// ---------------------------------------------------------------------------

// CodeMirror（未压缩 425 kB / gzip 139 kB）。只有接口标签需要它。
const ResponseViewer = lazy(() =>
  import('@/features/response-viewer/ResponseViewer').then((m) => ({ default: m.ResponseViewer })),
);

// 设置是标签后面的一整块面板；启动时永远用不到。
const SettingsPanel = lazy(() =>
  import('@/features/settings/SettingsPanel').then((m) => ({ default: m.SettingsPanel })),
);
const EntitySettings = lazy(() =>
  import('@/features/workspace/EntitySettings').then((m) => ({ default: m.EntitySettings })),
);

// 动态变量面板：项目级页面，只在用户打开那个标签时才需要。
const DynamicVariablesPanel = lazy(() =>
  import('@/features/dynamic-variables/DynamicVariablesPanel').then((m) => ({
    default: m.DynamicVariablesPanel,
  })),
);

// 对话框：在树里挂载，但只对用户动作有反应，故启动时纯属死重。
//
// `NewItemModal` 与 `BootstrapErrorBanner` **不**在这里 —— 两者从欢迎页也触达得到，故由
// `App.tsx` 在界面切换之上各持一份。重复挂载会为同一份 store 状态挂两个 portal。
const DirtyCloseDialog = lazy(() =>
  import('@/features/workspace/DirtyCloseDialog').then((m) => ({ default: m.DirtyCloseDialog })),
);

/**
 * 右栏内容的形状。它同时决定挂载哪一棵子树与 deferred 值能否沿用：形状相同的两个标签走
 * 同一个分支，形状不同就必须立刻换分支。
 */
type ContentShape =
  'entity' | 'endpoint-split' | 'endpoint-stream' | 'settings' | 'dynamic-variables';

/** 从标签与协议推出内容形状；`null` 标签是「最后一个标签关掉了」，此时画当前项目。 */
function contentShape(tab: OpenTab | null, protocol: RequestProtocol): ContentShape {
  if (!tab) return 'entity';
  if (tab.kind === 'endpoint' || tab.kind === 'endpoint-draft') {
    return protocol === 'sse' || protocol === 'websocket' ? 'endpoint-stream' : 'endpoint-split';
  }
  if (tab.kind === 'settings') return 'settings';
  if (tab.kind === 'dynamic-variables') return 'dynamic-variables';
  return 'entity';
}

export function WorkspaceShell() {
  const activeTabId = useAppStore((s) => s.activeTabId);
  const activeProjectId = useAppStore((s) => s.activeProjectId);
  // 标签条读立即值（它自己订阅 store），右栏内容按 deferred 值渲染 —— 理由见 `contentTab`。
  const deferredTabId = useDeferredValue(activeTabId);
  const activeTab = useAppStore((s) => s.openTabs.find((t) => t.id === activeTabId) ?? null);
  const deferredTab = useAppStore((s) => s.openTabs.find((t) => t.id === deferredTabId) ?? null);

  // 流式协议自己画响应区（SSE 面板 / WS 会话面板），故这一栏不再分上下两半。
  // 返回字符串而非对象：selector 每次渲染都跑，新对象会让 store 的比较失效。
  const activeProtocol = useAppStore((s): RequestProtocol => {
    const id = s.activeTabId;
    if (!id) return 'http';
    return s.endpointDrafts[id]?.protocol ?? s.endpointDetails[id]?.protocol ?? 'http';
  });
  const deferredProtocol = useAppStore((s): RequestProtocol => {
    const id = deferredTabId;
    if (!id) return 'http';
    return s.endpointDrafts[id]?.protocol ?? s.endpointDetails[id]?.protocol ?? 'http';
  });

  // 文档模式下 tester 独占整高：那一页自己就画「请求 + 响应」的示例，不需要下半截的响应区。
  // 与 `HttpTester` 读同一份按接口记的工作面。
  const docsSurface = useAppStore((s) => s.endpointSurfaces[s.activeTabId ?? ''] === 'docs');

  // 本地的分隔条状态 —— HttpTester（上）/ ResponseViewer（下）的比例。仅在当前标签是接口
  // 时有意义；项目 / 模块 / 集合标签的内容区是单一滚动区。
  const [basis, setBasis] = useState<string>('50%');
  const resetBasis = useCallback(() => setBasis('50%'), []);

  // 这个 effect 在 bootstrap 窗口内预热编辑器 chunk。本外壳本身是 lazy，所以它挂载时模块图已在
  // 解析中；发起与 lazy 组件相同的动态 import 会填好注册表（同一 specifier → 同一 chunk），
  // 等 store 有接口标签要渲染时，CodeMirror chunk 已解码完毕。以「当前标签是接口」为门：
  // 无条件预热会把约 450 kB 编辑器拉进一个只显示项目卡片的工作区。
  useEffect(() => {
    if (activeTab?.kind !== 'endpoint') return;
    // SSE / WS 没有 body 编辑器与响应查看器可预热。
    if (activeProtocol === 'sse' || activeProtocol === 'websocket') return;
    const t = setTimeout(() => {
      void import('@/features/http-tester/BodyEditor');
      void import('@/features/response-viewer/ResponseViewer');
      void import('@/features/http-tester/DocsEditor');
    }, 0);
    return () => clearTimeout(t);
  }, [activeTab?.kind, activeProtocol]);

  // 右栏内容全部从 `contentTab` / `contentProtocol` 派生 —— 两者同源于 deferred id，故不会
  // 出现「内容是 A 的、协议是 B 的」。
  //
  // 有一处例外：deferred id 指向的标签已被关掉时 `find` 返回 null。此时旧内容本就不该再占着
  // 位置（关掉标签，内容立刻消失），故直接回落到立即值，而不是先闪一帧加载态。
  const deferredResolved = deferredTab !== null || deferredTabId === activeTabId;
  const contentTab = deferredResolved ? deferredTab : activeTab;
  const contentProtocol = deferredResolved ? deferredProtocol : activeProtocol;
  const shapeNow = contentShape(activeTab, activeProtocol);
  const shapeDeferred = contentShape(contentTab, contentProtocol);

  // `shapeMismatch` 决定 `shownTab` 取立即值还是 deferred 值，两条规则分别对应两种形状关系。
  // 形状不同时用立即值渲染，不挂占位：deferred 值要等低优先级那一轮才提交，先提交一帧占位
  // 就把整栏清空成居中 spinner 再换上新内容。
  // 形状相同时沿用 deferred 值：相邻标签共用同一棵子树，React 不换层，deferred 只把这次
  // 重渲染降一档，不产生空白帧。
  const shapeMismatch = shapeNow !== shapeDeferred;
  const shownTab = shapeMismatch ? activeTab : contentTab;
  const shownProtocol = shapeMismatch ? activeProtocol : contentProtocol;

  // 只有「数据未就绪」这一档：`nodesLoaded === false` 的窗口里 `nodes: []` 是歧义的，
  // 内容得先给个「在取」的信号。子树是否已经换过来不在此列 —— 形状相同的两个标签共用
  // 同一棵子树，`HttpTester` / `ResponseViewer` 自己订阅 `activeTabId`，commit 时画面
  // 已经是新端点，再写「正在载入」就是撒谎。
  const nodesLoading = useAppStore((s) => s.nodesLoading);
  const dataPending = nodesLoading && shapeNow !== 'settings' && shapeNow !== 'dynamic-variables';

  // 承载旧内容的子树正在被替换时淡入新的那一棵。只补 opacity / transform，且只挂在内容列
  // 容器上 —— 标签条的 Flip 有自己的通道，左侧树的长列表也不该每次切标签重绘。
  // 补间结束后清掉 transform：留下的 translate(0,0) 会给内容列造一个包含块，里面的
  // fixed / sticky 后代就改以它为准而不认视口。
  //
  // 依赖取 `activeTabId` 而非 `shownTab?.id`：`shownTab` 是 deferred 派生值，相邻标签之间
  // 可能多保留一帧旧值，用立即的 `activeTabId` 才能保证每次切标签都跑一次淡入。
  // `revertOnUpdate: true` 让每次依赖变化先释放上一份 `motionSafe` 上下文，而不是攒到卸载；
  // `killTweensOf` 仍然必要 —— 释放上下文不会停掉已在跑的那条补间。
  const contentRef = useRef<HTMLDivElement>(null);
  useGSAP(
    () => {
      const el = contentRef.current;
      if (!el) return;
      gsap.killTweensOf(el);
      return motionSafe(() => {
        gsap.fromTo(
          el,
          { opacity: 0, y: 4 },
          { opacity: 1, y: 0, duration: 0.2, ease: 'power2.out', clearProps: 'transform' },
        );
      });
    },
    { scope: contentRef, dependencies: [activeTabId], revertOnUpdate: true },
  );

  // `renderActiveContent` 按内容标签的类型决定右栏渲染什么：
  //   endpoint → 请求 / 响应上下分栏
  //   project / module / collection → EntitySettings：该实体自己的单列面板（基础信息，再是
  //     该类型所属的配置 —— 项目的环境、模块在各环境下的地址）。面板不点名实体，上方的
  //     标签才点。
  //   settings → 设置面板（本身就是一个标签，不是抽屉）
  //
  // 「有项目但没有激活标签」正是关掉最后一个标签后的状态：项目本身就适合作为这块内容，
  // 项目重命名 / 删除也住在那里，因为项目不是树中的一行。
  const renderActiveContent = (tab: OpenTab | null, protocol: RequestProtocol) => {
    if (!tab) {
      return (
        <Suspense fallback={<LoadingState />}>
          <EntitySettings kind="project" entityId={activeProjectId} />
        </Suspense>
      );
    }
    // 草稿接口渲染与已保存接口同一个 tester。两者刻意不是两个组件：
    // `useActiveEndpointResource` 以同一种形状交出两者，故 tester 只跑一条代码路径，未保存
    // 的接口也能用与已保存接口相同的 UI 编辑、发送与预览。
    if (tab.kind === 'endpoint' || tab.kind === 'endpoint-draft') {
      // SSE 与 WebSocket 的响应区就是 tester 自己的面板：事件 / 帧不属于一次请求的结果，
      // 故不挂 ResponseViewer、也不画分隔条。
      //
      // tester 的宿主容器在两个形态下占同一个树位置：改协议若让容器换一层，React 会把
      // tester 整棵卸载重挂 —— 请求页签复位到「参数」、CodeMirror 的撤销历史与滚动位置一起丢。
      // 两个形态的尺寸互斥（独占整高 vs 受分隔条控制），故只写其中一套 flex 属性。
      const stream = protocol === 'sse' || protocol === 'websocket';
      // 流式协议与文档模式都不挂响应区：前者的面板在 tester 里，后者的示例在文档页里。
      const fullPage = stream || docsSurface;
      return (
        <>
          <div
            style={fullPage ? { flex: '1 1 0%' } : { flexBasis: basis, flexGrow: 0, flexShrink: 0 }}
            className="flex min-h-0 flex-col"
          >
            <HttpTester />
          </div>
          {!fullPage && (
            <>
              <Splitter
                direction="horizontal"
                containerRef={contentRef}
                basis={basis}
                onResize={setBasis}
                onReset={resetBasis}
                minSize={240}
                minOtherSize={160}
              />
              <div className="min-h-0 flex-1">
                <Suspense fallback={<LoadingState />}>
                  <ResponseViewer />
                </Suspense>
              </div>
            </>
          )}
        </>
      );
    }
    if (tab.kind === 'settings') {
      return (
        <Suspense fallback={<LoadingState />}>
          <SettingsPanel />
        </Suspense>
      );
    }
    // 动态变量是项目内的一页：面板自己按当前项目过滤，它不需要这里传项目。
    if (tab.kind === 'dynamic-variables') {
      return (
        <Suspense fallback={<LoadingState />}>
          <DynamicVariablesPanel />
        </Suspense>
      );
    }
    return (
      <Suspense fallback={<LoadingState />}>
        <EntitySettings kind={tab.kind} entityId={tab.id} />
      </Suspense>
    );
  };

  // 形状不同 → 旧子树已经没有意义（分栏的 tester 换成设置面板，或反之），换成新形状的子树。
  // 这里不挂「正在切换视图…」的占位，整栏因此不会先空一帧再出现内容。
  // 数据还没回来的那一档由各面板自己的加载态负责（如 DynamicVariablesPanel 的
  // 「正在读取动态变量…」），外加这里的 LoadingChip。
  const content = renderActiveContent(shownTab, shownProtocol);

  return (
    <div className="flex h-full min-h-0 w-full flex-col">
      <TopBar />
      <main className="flex min-h-0 flex-1">
        {/* 没有项目 → 没有树。占位列为何还不如什么都没有，见模块头部的说明。 */}
        {activeProjectId !== '' && <ProjectTree />}
        <div className="flex min-w-0 flex-1 flex-col">
          <WorkspaceTabs />
          {/* `aria-busy` 挂在这一列：它是内容区容器，`LoadingChip` 也在列内广播，广播元素本身
              因此不必再标忙碌。 */}
          <div
            ref={contentRef}
            aria-busy={dataPending}
            className="relative flex min-h-0 flex-1 flex-col"
          >
            {dataPending && <LoadingChip label="正在同步数据…" />}
            {content}
          </div>
        </div>
      </main>
      <Suspense fallback={null}>
        <DirtyCloseDialog />
      </Suspense>
    </div>
  );
}
