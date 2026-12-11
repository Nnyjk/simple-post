/**
 * 传输弹窗的会话竞态：迟到的异步结果不能写进已经关闭或已经换新的会话。
 *
 * 缺陷：`openExport` / `runPreview` / `commit` 的 IPC 结果回来时无条件写 state。用户在
 * 等待期间关掉弹窗、或者换成另一个模块，那趟结果仍会把预览、勾选集、阶段写成旧会话的
 * 事实——弹窗已经关了却「复活」成预览屏，或者新会话显示着上一个模块的条目。
 *
 * 修法与文件里已有的 `envRequest` 同一套：每次 reset/重新打开领一个会话号，await 之后
 * 号对不上、或当前会话已不是发起时那一个，就丢弃（不 setState）。
 *
 * 本仓库没有 React hook 测试设施，故这里钉源码形状，与 `import-refreshes-projects.test.ts`
 * 同一手法。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const SOURCE = readFileSync(new URL('../useTransfer.ts', import.meta.url), 'utf8');

/** 取两个标记之间的源码；标记缺失时返回空串，断言会因此变红。 */
function slice(start: string, end: string): string {
  const from = SOURCE.indexOf(start);
  const to = SOURCE.indexOf(end, from + start.length);
  return from < 0 || to < 0 ? '' : SOURCE.slice(from, to);
}

function indexIn(code: string, pattern: string, what: string): number {
  const at = code.indexOf(pattern);
  assert.notEqual(at, -1, `没能定位到${what}`);
  return at;
}

describe('传输会话的版本号', () => {
  it('reset 作废会话，重新打开会领新号', () => {
    const reset = slice('const reset = useCallback', 'const isCurrentSession');
    indexIn(reset, 'sessionRequest.invalidate();', ' reset 里的会话作废');

    const openImport = slice('const openImport = useCallback', 'const openExport = useCallback');
    indexIn(openImport, 'sessionRef.current = next;', 'openImport 更新会话引用');
    indexIn(openImport, 'reset();', 'openImport 作废旧会话');

    const openExport = slice('const openExport = useCallback', 'const close = useCallback');
    indexIn(openExport, 'sessionRef.current = next;', 'openExport 更新会话引用');
    const resetAt = indexIn(openExport, 'reset();', 'openExport 作废旧会话');
    const ticketAt = indexIn(
      openExport,
      'const ticket = sessionRequest.next();',
      'openExport 的会话号',
    );
    assert.ok(resetAt < ticketAt, '先作废旧号，再领这一趟自己的号');
  });

  it('close 清掉会话引用', () => {
    const close = slice('const close = useCallback', 'const changeEnvironment');
    indexIn(close, 'sessionRef.current = null;', 'close 里的会话引用清理');
  });

  it('openExport 的预览结果回来前先核对会话', () => {
    const openExport = slice('const openExport = useCallback', 'const close = useCallback');
    const invoke = indexIn(openExport, 'await invokeCmd<ExportPreview>', '导出预览调用');
    const guard = indexIn(
      openExport,
      'if (!isCurrentSession(ticket, next)) return;',
      '导出预览的会话检查',
    );
    const write = indexIn(openExport, 'setPreview(p);', '导出预览写回');
    assert.ok(invoke < guard && guard < write, '检查要落在 await 之后、写 state 之前');
    assert.equal(
      openExport.split('if (!isCurrentSession(ticket, next)) return;').length - 1,
      2,
      '成功与失败分支都要检查，失败时同样不能写进旧会话',
    );
  });

  it('runPreview 的预览结果回来前先核对会话', () => {
    const runPreview = slice('const runPreview = useCallback', 'const previewFromContent');
    const invoke = indexIn(runPreview, 'await invokeCmd<ImportPreview>', '导入预览调用');
    const guard = indexIn(
      runPreview,
      'if (!isCurrentSession(ticket, opened)) return;',
      '导入预览的会话检查',
    );
    const write = indexIn(runPreview, 'setPreview(p);', '导入预览写回');
    assert.ok(invoke < guard && guard < write, '检查要落在 await 之后、写 state 之前');
  });

  it('commit 的会话检查只守护 state 写入', () => {
    const commit = slice('const commit = useCallback', 'const save = useCallback');
    const guard = 'if (!isCurrentSession(ticket, opened)) return;';
    assert.equal(commit.split(guard).length - 1, 2, '提交结果与失败分支两处要检查');

    const invoke = indexIn(commit, 'await invokeCmd<ImportCommitResult>', '提交调用');
    const firstGuard = indexIn(commit, guard, '提交后的会话检查');
    const result = indexIn(commit, 'setResult(r);', '提交结果写回');
    assert.ok(invoke < firstGuard && firstGuard < result, '结果写回前先核对会话');

    // 刷新项目与展开模块是工作区级的：提交已经落库，用户即使关掉弹窗也必须看到它。
    // 守在这里会让「先点完成、IPC 才回来」永久吞掉那次树刷新。
    const refresh = indexIn(commit, 'await useAppStore.getState().refreshProjects();', '项目刷新');
    const imported = indexIn(commit, 'await options.onImported?.(', '导入完成回调');
    assert.equal(
      commit.slice(refresh, imported).includes(guard),
      false,
      '刷新与回调之间不再核对会话',
    );
  });
});
