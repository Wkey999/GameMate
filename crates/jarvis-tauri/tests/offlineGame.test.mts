import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';

test('launcher offers offline binding and disables selection during PvP', async t => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { OfflineGameBinding } = await server.ssrLoadModule('/src/components/OfflineGameBinding.tsx');
  const render = (paused: boolean) => renderToStaticMarkup(createElement(OfflineGameBinding, { paused }));
  assert.match(render(false), /选择单机游戏程序/);
  assert.match(render(false), /Steam、Epic、WeGame 和 Xbox（含 PC Game Pass）/);
  assert.match(render(false), /手选游戏本体/);
  assert.match(render(false), /一帧/);
  assert.doesNotMatch(render(false), /<button[^>]+ aria-disabled="true"/);
  assert.match(render(true), /<button[^>]+ aria-disabled="true"/);
  assert.doesNotMatch(render(false), /确认绑定单机游戏/);
});
