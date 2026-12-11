/**
 * 发布说明的渲染门禁。
 *
 * 说明文本从 `latest.json` / GitHub 接口到达，最后以 `dangerouslySetInnerHTML` 嵌进页面。
 * 走 `marked` 的默认路径时，说明里的原样 HTML 会被当作页面内容执行——`<img onerror>` 与
 * `<script>` 都会真的跑起来。故它必须与 Docs 字段走同一套转义渲染器 `renderMarkdownDoc`。
 *
 * 本仓库没有 React 渲染设施，故分两层断言：渲染结果走行为断言，组件接线走源码形状断言
 * （与 `import-refreshes-projects.test.ts` 同一手法）。
 */
import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { renderMarkdownDoc } from '@/lib/doc/markdown';

const SOURCE = readFileSync(new URL('../ReleaseNotes.tsx', import.meta.url), 'utf8');

const HOSTILE_NOTES = [
  '## 修复',
  '',
  '<img src=x onerror=alert(1)>',
  '',
  '<script>alert("x")</script>',
  '',
  '普通段落。',
].join('\n');

describe('发布说明的渲染', () => {
  it('原始 HTML 与脚本被转义，不构成可执行元素', () => {
    const html = renderMarkdownDoc(HOSTILE_NOTES);
    assert.equal(/<img/i.test(html), false, '原始 img 只能作为文本出现');
    assert.equal(/<script/i.test(html), false, '原始 script 只能作为文本出现');
    assert.equal(/<[a-z][^>]*\son[a-z]+\s*=/i.test(html), false, '不能留下事件处理器属性');
    assert.equal(html.includes('&lt;img src=x onerror=alert(1)&gt;'), true);
    assert.equal(html.includes('&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;'), true);
    assert.equal(html.includes('<h2>修复</h2>'), true, '正常的 Markdown 仍然渲染');
  });

  it('组件走安全渲染器，不再直接调 marked', () => {
    assert.ok(
      /import \{ renderMarkdownDoc \} from '@\/lib\/doc\/markdown';/.test(SOURCE),
      '发布说明必须与 Docs 字段共用同一个转义渲染器',
    );
    assert.equal(/\bmarked\b/.test(SOURCE), false, '不能再出现 marked 的默认渲染路径');
    assert.ok(/renderMarkdownDoc\(notes\)/.test(SOURCE), '说明文本交给安全渲染器');
  });

  it('链接改写仍只作用在渲染后的 <a> 上', () => {
    assert.ok(/querySelectorAll\('a\[href\]'\)/.test(SOURCE), '镜像改写要逐个扫渲染出的链接');
    assert.ok(/mirrorGithubUrl\(original, target\)/.test(SOURCE), '链接按所选镜像改写');
    assert.ok(/setAttribute\('target', '_blank'\)/.test(SOURCE), '外链新窗口打开');
    assert.ok(
      /setAttribute\('rel', 'noopener noreferrer'\)/.test(SOURCE),
      '外链要带上 opener 防护',
    );
  });
});
