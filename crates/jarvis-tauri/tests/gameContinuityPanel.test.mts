import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';

async function loadPanel(t: { after: (fn: () => unknown) => void }) {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const mod = await server.ssrLoadModule('/src/components/GameContinuityPanel.tsx');
  return mod.default as typeof import('../src/components/GameContinuityPanel').default;
}

test('empty gameLabel renders empty state and disables all action buttons', async t => {
  const GameContinuityPanel = await loadPanel(t);
  const html = renderToStaticMarkup(
    createElement(GameContinuityPanel, {
      gameLabel: '   ',
      muted: false,
      onAction: () => {},
    }),
  );
  assert.match(html, /暂未关联当前游戏/);
  const buttons = html.match(/<button[^>]*>/g) ?? [];
  assert.equal(buttons.length, 5);
  for (const tag of buttons) {
    assert.match(tag, /\bdisabled\b/, `expected button to be disabled: ${tag}`);
  }
});

test('populated game shows progress, goal, source, updatedAt, mute label and error alert', async t => {
  const GameContinuityPanel = await loadPanel(t);
  const activeHtml = renderToStaticMarkup(
    createElement(GameContinuityPanel, {
      gameLabel: '艾尔登法环',
      progress: '停在宁姆格福关前废墟赐福点',
      goal: '探索啜泣半岛后再挑战噩兆',
      source: '离线遥测快照',
      updatedAt: '2026-12-26 19:00',
      muted: false,
      onAction: () => {},
    }),
  );
  for (const text of [
    '续玩备忘',
    '艾尔登法环',
    '提醒开启',
    '停在宁姆格福关前废墟赐福点',
    '探索啜泣半岛后再挑战噩兆',
    '离线遥测快照',
    '2026-12-26 19:00',
    '快速编辑',
    '完成',
    '静默',
    '诊断',
    '忘记',
  ]) {
    assert.ok(activeHtml.includes(text), `missing expected text: ${text}`);
  }

  const mutedErrorHtml = renderToStaticMarkup(
    createElement(GameContinuityPanel, {
      gameLabel: '艾尔登法环',
      muted: true,
      busy: true,
      error: '保存失败，请重试',
      onAction: () => {},
    }),
  );
  assert.ok(mutedErrorHtml.includes('已静默'));
  assert.ok(mutedErrorHtml.includes('取消静默'));
  assert.ok(mutedErrorHtml.includes('正在同步'));
  assert.ok(mutedErrorHtml.includes('role="alert"'));
  assert.ok(mutedErrorHtml.includes('保存失败，请重试'));
});
