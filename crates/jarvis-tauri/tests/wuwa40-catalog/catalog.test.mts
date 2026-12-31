import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const catalogPath = resolve(here, '../../src/wuwa40/catalog.json');
const catalog = JSON.parse(readFileSync(catalogPath, 'utf8'));

const FIELDS = [
  'id', 'kind', 'title', 'aliases', 'summary', 'requirements',
  'steps', 'pitfalls', 'sources', 'verified', 'start', 'end', 'permanent',
];
const KINDS = new Set(['event', 'region', 'mechanic', 'build']);
const VERIFIED = new Set(['official', 'community', 'pending']);
const ISO_OFFSET = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\+08:00$/;
const MINUTE_MS = 60_000;
const OFFICIAL_HOSTS = new Set([
  'mc.kurogames.com',
  'media-cdn-mingchao.kurogame.com',
  'www.taptap.cn',
]);

const byId = new Map(catalog.map((item) => [item.id, item]));

function assertIso(iso, label) {
  assert.equal(typeof iso, 'string', label);
  assert.match(iso, ISO_OFFSET, label);
  const ms = Date.parse(iso);
  assert.ok(Number.isFinite(ms), label);
  const shifted = new Date(ms + 8 * 3600 * 1000).toISOString().slice(0, 19);
  assert.equal(shifted, iso.slice(0, 19), label);
}

function openAt(item, iso) {
  const t = Date.parse(iso);
  assert.ok(Number.isFinite(t), iso);
  if (item.start !== null && t < Date.parse(item.start)) return false;
  if (item.end !== null && t > Date.parse(item.end) + MINUTE_MS - 1) return false;
  return true;
}

function textOf(item) {
  return [item.title, item.summary, ...item.requirements, ...item.steps, ...item.pitfalls].join('\n');
}

const CORE_EVENT_IDS = [
  'dice', 'dice-bonus', 'buffalo-gold', 'new-federation-traces', 'armor-leap',
  'wilderness-gift', 'federation-invite', 'shadow-trace', 'warzone-clash',
  'dream-in-shell', 'tide-explore',
];
const EXTRA_EVENT_IDS = [
  'double-echo', 'double-tune', 'web-return', 'collab-banner', 'collab-tuning',
  'collab-web-return', 'char-trial', 'banner-phase1', 'banner-phase2',
  'mail-compensation', 'mail-special', 'matrix', 'quest-sand-wind', 'platform-contest',
];
const REGION_IDS = [
  'region-wufa', 'region-huangqi', 'region-dayan', 'region-buffalo-south',
  'region-qiongquan', 'region-shazhong', 'region-chenluo',
];
const MECHANIC_IDS = [
  'mech-federation-entry', 'mech-tunnel-armor', 'mech-tunnel-combat',
  'mech-climate-terrain', 'mech-underwater', 'mech-hazard-quests',
  'mech-challenges', 'mech-seven-region-routes', 'mech-legacy-regression',
];
const BUILD_IDS = [
  'build-anna', 'build-lucille', 'build-yanyu', 'build-miaowu', 'build-jiuchi',
  'build-hengxie-echoes', 'build-weapon-shenying', 'build-weapon-suigu',
];

test('catalog is a top-level array with the exact required contract', () => {
  assert.ok(Array.isArray(catalog));
  assert.ok(catalog.length > 0);
  for (const item of catalog) {
    assert.ok(item && typeof item === 'object' && !Array.isArray(item));
    assert.deepEqual(Object.keys(item).sort(), [...FIELDS].sort(), item.id ?? 'missing id');
    assert.equal(typeof item.id, 'string');
    assert.match(item.id, /^[a-z0-9]+(-[a-z0-9]+)*$/);
    assert.ok(KINDS.has(item.kind), item.id);
    assert.ok(VERIFIED.has(item.verified), item.id);
    assert.equal(typeof item.title, 'string');
    assert.ok(item.title.trim().length > 0, item.id);
    assert.equal(typeof item.summary, 'string');
    assert.ok(item.summary.trim().length > 0, item.id);
    assert.equal(typeof item.permanent, 'boolean', item.id);
    for (const key of ['aliases', 'requirements', 'steps', 'pitfalls', 'sources']) {
      assert.ok(Array.isArray(item[key]), `${item.id}.${key}`);
      assert.ok(item[key].length > 0, `${item.id}.${key} empty`);
      for (const entry of item[key]) {
        assert.equal(typeof entry, 'string', `${item.id}.${key}`);
        assert.ok(entry.trim().length > 0, `${item.id}.${key} blank`);
      }
      assert.equal(new Set(item[key]).size, item[key].length, `${item.id}.${key} duplicate`);
    }
    for (const key of ['start', 'end']) {
      assert.ok(item[key] === null || typeof item[key] === 'string', `${item.id}.${key}`);
      if (item[key] !== null) assertIso(item[key], `${item.id}.${key}`);
    }
    if (item.start !== null && item.end !== null) {
      assert.ok(Date.parse(item.start) < Date.parse(item.end), `${item.id} start<end`);
    }
    if (item.permanent) assert.equal(item.end, null, `${item.id} permanent end`);
  }
});

test('ids, titles and aliases are unique across the catalog', () => {
  const ids = catalog.map((item) => item.id);
  assert.equal(new Set(ids).size, ids.length);
  const titles = catalog.map((item) => item.title);
  assert.equal(new Set(titles).size, titles.length);
  const aliasOwner = new Map();
  for (const item of catalog) {
    for (const alias of item.aliases) {
      assert.ok(!aliasOwner.has(alias), `alias "${alias}" used by ${aliasOwner.get(alias)} and ${item.id}`);
      aliasOwner.set(alias, item.id);
    }
  }
});

test('all required entries exist with the expected kind', () => {
  const expectKind = (ids, kind) => {
    for (const id of ids) {
      const item = byId.get(id);
      assert.ok(item, `missing ${id}`);
      assert.equal(item.kind, kind, id);
    }
  };
  expectKind(CORE_EVENT_IDS, 'event');
  expectKind(EXTRA_EVENT_IDS, 'event');
  expectKind(REGION_IDS, 'region');
  expectKind(MECHANIC_IDS, 'mechanic');
  expectKind(BUILD_IDS, 'build');
  assert.equal(catalog.filter((item) => item.kind === 'region').length, 7);
  for (const id of ['dice', 'dice-bonus']) assert.ok(byId.has(id), id);
});

test('dice has one permanent entry and one limited bonus entry', () => {
  const permanent = byId.get('dice');
  const bonus = byId.get('dice-bonus');
  assert.equal(permanent.permanent, true);
  assert.equal(permanent.end, null);
  assert.equal(bonus.permanent, false);
  assert.equal(bonus.start, null);
  assert.equal(bonus.end, '2027-02-01T11:59:00+08:00');
  assert.match(textOf(bonus), /限时奖励|限时奖/);
  assert.match(textOf(permanent), /常驻/);
});

test('seven regions carry official region source and their community episode clues', () => {
  const expected = {
    'region-wufa': { title: '无法地带', pages: [14] },
    'region-huangqi': { title: '荒弃平原', pages: [17, 18] },
    'region-dayan': { title: '大盐瑚泉', pages: [2, 4, 7, 9] },
    'region-buffalo-south': { title: '布法罗南脉', pages: [10, 12] },
    'region-qiongquan': { title: '穹泉山底', pages: [20] },
    'region-shazhong': { title: '沙中海渊', pages: [19] },
    'region-chenluo': { title: '沉落海', pages: [13] },
  };
  for (const [id, spec] of Object.entries(expected)) {
    const item = byId.get(id);
    assert.equal(item.title, spec.title);
    assert.ok(item.sources.includes('https://mc.kurogames.com/main/news/detail/6045'), id);
    for (const p of spec.pages) {
      assert.ok(
        item.sources.includes(`https://www.bilibili.com/video/BV1V8UrzyE1S/?p=${p}`),
        `${id} missing P${p}`,
      );
    }
    assert.ok(item.sources.includes('https://api.bilibili.com/x/web-interface/view?bvid=BV1V8UrzyE1S'), id);
    assert.ok(item.steps.length > 0 && item.pitfalls.length > 0, id);
    assert.notEqual(item.verified, 'official', `${id} route is not yet real-machine verified`);
  }
});

test('sources are https, deduplicated, and official entries cite official hosts', () => {
  for (const item of catalog) {
    let hasOfficial = false;
    for (const source of item.sources) {
      let url;
      assert.doesNotThrow(() => { url = new URL(source); }, `${item.id}: ${source}`);
      assert.equal(url.protocol, 'https:', `${item.id}: ${source}`);
      if (OFFICIAL_HOSTS.has(url.hostname)) hasOfficial = true;
    }
    if (item.verified === 'official') {
      assert.ok(hasOfficial, `${item.id} marked official without official source`);
    }
  }
});

test('time windows follow the announced server-time boundaries', () => {
  const expectOpen = (id, iso, open) => {
    assert.equal(openAt(byId.get(id), iso), open, `${id} @ ${iso}`);
  };

  // 12/31 04:00 昔影寻踪 opens; before that it is preview only.
  expectOpen('shadow-trace', '2026-12-31T03:59:59+08:00', false);
  expectOpen('shadow-trace', '2026-12-31T04:00:00+08:00', true);
  expectOpen('new-federation-traces', '2026-12-31T03:59:00+08:00', true);

  // 01/14 04:00: 昔影寻踪 and 回音盈域 close; 10:00 items must not open early.
  expectOpen('shadow-trace', '2027-01-14T03:59:59+08:00', true);
  expectOpen('shadow-trace', '2027-01-14T04:00:00+08:00', false);
  expectOpen('double-echo', '2027-01-07T03:59:59+08:00', false);
  expectOpen('double-echo', '2027-01-07T04:00:00+08:00', true);
  expectOpen('double-echo', '2027-01-14T03:59:59+08:00', true);
  expectOpen('double-echo', '2027-01-14T04:00:00+08:00', false);
  for (const id of ['banner-phase2', 'warzone-clash', 'dream-in-shell', 'quest-sand-wind']) {
    expectOpen(id, '2027-01-14T04:00:00+08:00', false);
    expectOpen(id, '2027-01-14T09:59:59+08:00', false);
    expectOpen(id, '2027-01-14T10:00:00+08:00', true);
  }
  expectOpen('banner-phase1', '2027-01-14T09:59:59+08:00', true);
  expectOpen('banner-phase1', '2027-01-14T10:00:00+08:00', false);
  expectOpen('tide-explore', '2027-01-21T03:59:59+08:00', false);
  expectOpen('tide-explore', '2027-01-21T04:00:00+08:00', true);
  expectOpen('double-tune', '2027-01-25T03:59:59+08:00', false);
  expectOpen('double-tune', '2027-01-25T04:00:00+08:00', true);
  expectOpen('double-tune', '2027-02-01T03:59:59+08:00', true);
  expectOpen('double-tune', '2027-02-01T04:00:00+08:00', false);

  // 02/01 08:00: early batch closed; 11:59 batch and web windows still open.
  for (const id of ['wilderness-gift', 'warzone-clash', 'dream-in-shell', 'tide-explore']) {
    expectOpen(id, '2027-02-01T03:59:59+08:00', true);
    expectOpen(id, '2027-02-01T04:00:00+08:00', false);
    expectOpen(id, '2027-02-01T08:00:00+08:00', false);
  }
  for (const id of ['dice-bonus', 'federation-invite', 'collab-banner', 'collab-tuning', 'web-return', 'collab-web-return', 'dice']) {
    expectOpen(id, '2027-02-01T08:00:00+08:00', true);
  }
  expectOpen('mail-special', '2027-02-01T03:59:59+08:00', true);
  expectOpen('mail-special', '2027-02-01T04:00:00+08:00', false);

  // 02/01 12:00: only web windows (and permanent dice) remain open.
  for (const id of ['dice-bonus', 'federation-invite', 'collab-banner', 'collab-tuning']) {
    expectOpen(id, '2027-02-01T11:59:59+08:00', true);
    expectOpen(id, '2027-02-01T12:00:00+08:00', false);
  }
  for (const id of ['web-return', 'collab-web-return']) {
    expectOpen(id, '2027-02-01T12:00:00+08:00', true);
    expectOpen(id, '2027-02-01T23:59:59+08:00', true);
    expectOpen(id, '2027-02-02T00:00:00+08:00', false);
  }
  expectOpen('dice', '2027-02-02T00:00:00+08:00', true);

  // 终焉矩阵第一阶段 starts 12/29 04:00.
  expectOpen('matrix', '2026-12-29T03:59:59+08:00', false);
  expectOpen('matrix', '2026-12-29T04:00:00+08:00', true);
});

test('every bounded entry opens at start and closes after its end minute', () => {
  for (const item of catalog) {
    if (item.permanent) continue;
    if (item.start !== null) {
      assert.equal(openAt(item, item.start), true, `${item.id} start`);
      const before = new Date(Date.parse(item.start) - 1000).toISOString();
      assert.equal(openAt(item, before), false, `${item.id} before start`);
    }
    if (item.end !== null) {
      const endMs = Date.parse(item.end);
      assert.equal(openAt(item, new Date(endMs + MINUTE_MS - 1000).toISOString()), true, `${item.id} end minute`);
      assert.equal(openAt(item, new Date(endMs + MINUTE_MS).toISOString()), false, `${item.id} after end`);
    }
  }
});

test('unlock levels and matrix thresholds are recorded', () => {
  const has = (id, ...parts) => {
    const text = textOf(byId.get(id));
    for (const part of parts) assert.ok(text.includes(part), `${id} missing "${part}"`);
  };
  has('wilderness-gift', '8 级');
  has('federation-invite', '14 级', '300 星声', '第一幕');
  has('shadow-trace', '8 级', '旧伊甸', '100 分', '深感相机');
  has('warzone-clash', '14 级', '隧铠', '两条同步率');
  has('dream-in-shell', '8 级');
  has('tide-explore', '14 级');
  has('double-echo', '14 级', '结晶波片', '模拟与凝素领域');
  has('double-tune', '19 级', '结晶波片', '无音清剿');
  has('web-return', '8 级', '480', '50', '30 天', '两分钟');
  has('matrix', '24', '3500', '两项条件均满足', '周期挑战');
  has('mail-special', '2 级', '2027-02-01 03:59');
  has('mail-compensation', '2026-12-22 04:00');
  has('char-trial', '任一项', '初露峥嵘', '未达五级不直接判锁定');
  has('buffalo-gold', '累计旧弹壳');
  has('new-federation-traces', '七处', '不能默认七个区域各有一个停影');
  has('armor-leap', '数据采集', '投影挑战');
  has('mech-tunnel-armor', '核心校准数据', '模块更新协议', '五部位');
  has('mech-tunnel-combat', '探索', '爆裂', '协战', '不写死按键');
  has('mech-hazard-quests', '在雨季到来前', '海水寂静如心', '废墟下的喧嚣');
  has('mech-challenges', '可重复', '一次性');
  has('mech-seven-region-routes', '终端 → 漂泊行迹', '缺证不算通过');
});

test('unverified weather thresholds and coordinates are not stated as facts', () => {
  const climate = byId.get('mech-climate-terrain');
  assert.notEqual(climate.verified, 'official');
  assert.match(textOf(climate), /尚未证实|待验证/);
  const coordinatePair = /\d{1,3}\.\d{2,}\s*[,，]\s*\d{1,3}\.\d{2,}/;
  const coordinateClaim = /坐标\s*[:：]\s*[（(]?\s*-?\d/;
  for (const item of catalog) {
    const text = textOf(item);
    assert.doesNotMatch(text, coordinatePair, item.id);
    assert.doesNotMatch(text, coordinateClaim, item.id);
    const stripped = text.replace(/不(?:声称|预设)可随时切季/g, '');
    assert.doesNotMatch(stripped, /可随时切季|随时切换季节/, item.id);
  }
  const region = byId.get('region-dayan');
  assert.match(textOf(region), /不预设可随时切季/);
});
