import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const TAURI_ROOT = path.resolve(THIS_DIR, '../..');
const FIXTURE_PATH = path.join(THIS_DIR, 'fixtureCatalog.json');

async function loadPanel(t: { after: (fn: () => unknown) => void }) {
  const server = await createServer({
    root: TAURI_ROOT,
    configFile: false,
    resolve: {
      alias: [
        {
          find: '../wuwa40/catalog.json',
          replacement: FIXTURE_PATH,
        },
      ],
    },
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const mod = await server.ssrLoadModule('/src/components/Wuwa40Panel.tsx');
  return mod.default as typeof import('../../src/components/Wuwa40Panel').default;
}

test('Wuwa40Panel renders primary dice button, session disclaimer, split dice and photo entries', async t => {
  const originalNow = Date.now;
  Date.now = () => Date.parse('2026-12-26T12:00:00+08:00');
  t.after(() => {
    Date.now = originalNow;
  });

  const Wuwa40Panel = await loadPanel(t);
  const html = renderToStaticMarkup(createElement(Wuwa40Panel, { onOpenDice: () => {} }));

  for (const label of [
    '鸣潮 4.0 · 新联邦',
    '打开骰子实战',
    '个人状态仅保留在本次临时会话',
    '今日活动',
    '七区地图',
    '隧铠与角色',
    '全部条目',
    '方块对决·命运博弈（常驻）',
    '方块对决·命运博弈（限时奖励）',
    '新邦旧痕',
    '昔影寻踪',
    '即将开放',
    '时间待核',
    '官方核实',
    '待核实',
  ]) {
    assert.ok(html.includes(label), `missing expected text: ${label}`);
  }
});

test('Wuwa40Panel handles exact CN server boundary at 2027-01-14T10:00+08:00', async t => {
  const originalNow = Date.now;
  Date.now = () => Date.parse('2027-01-14T09:59:30+08:00');
  t.after(() => {
    Date.now = originalNow;
  });

  const Wuwa40Panel = await loadPanel(t);
  const at0959 = renderToStaticMarkup(createElement(Wuwa40Panel, { onOpenDice: () => {} }));
  // End minute 09:59 is inclusive -> banner-p1 is still active ("本分钟内截止")
  assert.ok(at0959.includes('第一阶段唤取窗口'), 'banner-p1 should be visible');
  assert.ok(at0959.includes('本分钟内截止'), 'end minute 09:59 must be inclusive');

  Date.now = () => Date.parse('2027-01-14T10:00:00+08:00');
  const at1000 = renderToStaticMarkup(createElement(Wuwa40Panel, { onOpenDice: () => {} }));
  // At 10:00, banner-p1 has moved into collapsed ended section, warzone-clash is active
  assert.ok(at1000.includes('战域交锋'), 'warzone-clash should be active at 10:00');
  assert.ok(at1000.includes('壳中之梦'), 'dream-in-shell should be active at 10:00');
  assert.ok(at1000.includes('展开已结束'), 'ended events should be collapsible');
});

test('Wuwa40Panel renders cleanly against real src/wuwa40/catalog.json', async t => {
  const originalNow = Date.now;
  Date.now = () => Date.parse('2026-12-26T23:59:00+08:00');
  t.after(() => {
    Date.now = originalNow;
  });

  const server = await createServer({
    root: TAURI_ROOT,
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const mod = await server.ssrLoadModule('/src/components/Wuwa40Panel.tsx');
  const Wuwa40Panel = mod.default as typeof import('../../src/components/Wuwa40Panel').default;
  const html = renderToStaticMarkup(createElement(Wuwa40Panel, { onOpenDice: () => {} }));
  assert.ok(html.includes('方块对决·命运博弈（常驻玩法）'));
  assert.ok(html.includes('方块对决·命运博弈（限时奖分）'));
  assert.ok(html.includes('新邦旧痕'));
  assert.ok(html.includes('昔影寻踪'));
  assert.ok(html.includes('开始待核'));
  const renderAt = (iso: string) => {
    Date.now = () => Date.parse(iso + '+08:00');
    return renderToStaticMarkup(createElement(Wuwa40Panel, { onOpenDice: () => {} }));
  };
  const patch = renderAt('2027-01-14T09:59:59');
  assert.ok(patch.includes('4.0 更新后开放') && patch.includes('本分钟内截止'));
  const morning = renderAt('2027-02-01T08:00:00');
  for (const label of ['至 4.1 维护前', '风沙散于荒野', '开始待核', '4.0 更新后开放', '方块对决·命运博弈（限时奖分）']) {
    assert.ok(morning.includes(label), label);
  }
  const last = renderAt('2027-02-01T11:59:59');
  assert.ok(last.includes('本分钟内截止') && last.includes('方块对决·命运博弈（限时奖分）'));
  const noon = renderAt('2027-02-01T12:00:00');
  assert.ok(!noon.includes('方块对决·命运博弈（限时奖分）'));
  assert.ok(noon.includes('方块对决·命运博弈（常驻玩法）') && noon.includes('打开骰子实战'));
});
