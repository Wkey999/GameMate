import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';

test('launcher backup shows explicit source and refuses requests without a selection or during PvP', async t => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { SaveBackup } = await server.ssrLoadModule('/src/components/SaveBackup.tsx');
  const render = (source: string | null, disabled: boolean) =>
    renderToStaticMarkup(createElement(SaveBackup, { source, disabled }));
  const empty = render(null, false);
  const chosen = render('中文游戏', false);
  const paused = render('中文游戏', true);
  assert.match(empty, /选择目录/);
  assert.match(chosen, /游戏保存结束后再备份/);
  for (const label of ['中文游戏', '修改来源', '清除来源', '申请备份', '打开备份目录']) assert.ok(chosen.includes(label));
  const disabledCount = (html: string) => (html.match(/<button[^>]*disabled/g) ?? []).length;
  assert.equal(disabledCount(empty), 2);
  assert.equal(disabledCount(chosen), 0);
  assert.equal(disabledCount(paused), 4);
});
