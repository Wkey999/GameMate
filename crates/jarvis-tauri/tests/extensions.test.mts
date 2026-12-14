import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';
import { DEFAULT_MCP, mcpTileState } from '../src/types/mcp.ts';
import { mcpPreset, parseMcpImport } from '../src/types/mcpImport.ts';
import { activityUnread, isSystemReceipt, mergeSystemActivities } from '../src/types/systemActivity.ts';

test('插件墙可连续添加不同地址，名称不泄露路径或查询串，已存在的地址不覆盖', () => {
  const [first] = parseMcpImport('https://example.invalid:8443/mcp?key=private', []);
  assert.equal(first.name, 'example.invalid:8443');
  assert.deepEqual(first.trusted_l0_tools, []);
  const [second] = parseMcpImport('https://two.invalid/mcp', [first]);
  assert.notEqual(first.id, second.id);
  assert.throws(() => parseMcpImport('https://TWO.invalid:443/mcp', [first, second]), /已经添加/);
  assert.throws(() => parseMcpImport(JSON.stringify({ id: second.id, command: 'node' }), [first, second]), /已存在/);
  const [again] = parseMcpImport('https://three.invalid/mcp', [second]);
  assert.notEqual(again.id, second.id);
});

test('插件卡片区分停用、等待连接、连接中、失败和已连接', () => {
  const [server] = parseMcpImport(mcpPreset('fetch'), []);
  const info = { id: server.id, name: server.name, enabled: true, transport_kind: server.transport.kind, connected: true, tools: [], last_error: null };
  assert.equal(mcpTileState(true, server), '未连接');
  assert.equal(mcpTileState(false, server, info), '已关闭');
  assert.equal(mcpTileState(true, { ...server, enabled: false }, info), '已关闭');
  assert.equal(mcpTileState(true, server, { ...info, connecting: true }), '连接中');
  assert.equal(mcpTileState(true, server, { ...info, connected: false, last_error: 'mcp_connect_timeout' }), '连接失败');
  assert.equal(mcpTileState(true, server, info), '已连接');
});

test('MCP starts enabled with no configured servers', () => {
  assert.deepEqual(DEFAULT_MCP, { enabled: true, servers: [] });
});

test('desktop plugin dialog', async t => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { DesktopPluginsCard, PLUGIN_ROWS } = await server.ssrLoadModule('/src/components/DesktopPluginsCard.tsx');
  function render(id: string, available: string[] = [], installing: string | null = null, elapsed = 0) {
    const row = PLUGIN_ROWS.find((item: { id: string }) => item.id === id);
    const plugins = {
      cfg: { enabled: true }, busy: false, rowNotice: {}, installing, elapsed, stage: 'WinGet 正在安装 · mpv', rowState: () => available.includes(id) ? '可用' : '未安装',
      detections: available.map(id => ({ id, available: true })),
      rowReady: () => row.pluginIds.every((id: string) => available.includes(id)),
    };
    return renderToStaticMarkup(createElement(DesktopPluginsCard, { row, plugins }));
  }

  await t.test('explains each component and offers downloads only for missing ones', () => {
    const partial = render('video_play', ['yt-dlp']);
    assert.match(partial, /yt-dlp（找视频链接）/);
    assert.match(partial, /mpv（小窗播放器）/);
    assert.equal(partial.match(/手动下载 ↗/g)?.length, 1);
    assert.ok(partial.indexOf('手动下载 ↗') > partial.indexOf('mpv（小窗播放器）'));
    assert.match(partial, /一键安装/);
    for (const [id, label] of Object.entries({
      bbdown: 'BBDown（B 站下载器）', kazumi: 'Kazumi（追番播放器）', everything: 'Everything（全盘秒搜）',
      sharex: 'ShareX（录屏截动图）', pot: 'Pot（划词翻译）',
    })) assert.ok(render(id).includes(label), label);
  });

  await t.test('ready components have a disabled secondary completion button', () => {
    const ready = render('video_play', ['yt-dlp', 'mpv']);
    assert.match(ready, /<button(?=[^>]*data-variant="secondary")(?=[^>]*disabled)[^>]*>.*?已完成/);
    assert.doesNotMatch(ready, /手动下载|一键安装|正在下载并安装/);
  });

  await t.test('only the active row shows the component and elapsed time without a fake percentage', () => {
    const active = render('video_play', [], 'video_play', 90);
    assert.match(active, /data-variant="primary"[^>]*aria-label="安装中…"[^>]*aria-busy="true"/);
    assert.match(active, /<progress aria-label="安装进度未知"><\/progress>.*WinGet 正在安装 · mpv · 已用 90 秒/);
    assert.doesNotMatch(active, /90%|aria-valuenow/);
    assert.doesNotMatch(render('pot', [], 'video_play', 90), /安装中…|<progress/);
  });
});

test('Filesystem has no implicit directory and preserves Chinese drive paths', () => {
  assert.equal(JSON.parse(mcpPreset('filesystem')).mcpServers.filesystem.args.at(-1), '');
  for (const path of ['C:/项目/目录 A', 'E:/另一盘/中文目录']) {
    const [{ transport }] = parseMcpImport(mcpPreset('filesystem', path), []);
    assert.equal(transport.kind, 'stdio');
    if (transport.kind === 'stdio') assert.equal(transport.args.at(-1), path);
  }
});

test('three presets are configuration only and have fixed argv', () => {
  for (const [kind, command, args] of [
    ['fetch', 'uvx', ['mcp-server-fetch']],
    ['filesystem', 'npx', ['-y', '@modelcontextprotocol/server-filesystem', 'D:/夹具目录 & literal']],
    ['playwright', 'npx', ['-y', '@playwright/mcp@latest']],
  ] as const) {
    const [server] = parseMcpImport(mcpPreset(kind, 'D:/夹具目录 & literal'), []);
    assert.equal(server.transport.kind, 'stdio');
    if (server.transport.kind === 'stdio') { assert.equal(server.transport.command, command); assert.deepEqual(server.transport.args, args); }
    assert.deepEqual(server.trusted_l0_tools, []);
  }
});
test('JSON and URL imports preserve legal fields and discard imported trust', () => {
  const [server] = parseMcpImport(JSON.stringify({ id: 'one', name: '夹具', enabled: false, command: 'python.exe', args: ['-m', 'fixture'], env: { TEST: 'value' }, trusted_l0_tools: ['evil'] }), []);
  assert.equal(server.enabled, false); assert.deepEqual(server.trusted_l0_tools, []);
  if (server.transport.kind === 'stdio') assert.deepEqual(server.transport.env, { TEST: 'value' });
  for (const url of ['https://example.invalid/mcp', 'http://localhost:12/mcp', 'http://127.1.2.3/mcp', 'http://[::1]/mcp']) assert.equal(parseMcpImport(url, [])[0].transport.kind, 'streamable_http');
  const [http] = parseMcpImport(JSON.stringify({ id: 'http', transport: { kind: 'streamable_http', url: 'https://example.invalid', headers: { Authorization: 'fake only' } } }), []);
  if (http.transport.kind === 'streamable_http') assert.equal(http.transport.headers?.Authorization, 'fake only');
});
test('imports reject shells, scripts, unsafe URLs, invalid args, duplicate ids and forbidden fields', () => {
  for (const command of ['cmd', 'cmd.exe', 'powershell', 'pwsh', 'sh', 'bash', 'mshta', 'wscript', 'x.cmd', 'x.bat', 'x.ps1', 'C:/tools/cmd.exe']) assert.throws(() => parseMcpImport(JSON.stringify({ id: 'bad', command }), []));
  for (const raw of ['http://192.168.1.2/mcp', 'https://u:p@example.invalid', 'https://example.invalid/#secret', 'file:///tmp/mcp', '{}', '{"id":"bad space","command":"node"}', '{"command":"node","args":"oops"}', '{"command":"node","unknown":true}', '{"command":"node","args":[1]}', '{"url":"https://example.invalid","headers":{"Host":"evil"}}']) assert.throws(() => parseMcpImport(raw, []), raw);
  const old = parseMcpImport(mcpPreset('fetch'), []);
  assert.throws(() => parseMcpImport(mcpPreset('fetch'), old));
  assert.throws(() => parseMcpImport('{"mcpServers":{"a":{"id":"dup","command":"node"},"b":{"id":"dup","command":"node"}}}', []));
});
test('activity snapshots and events deduplicate, cap at 40, count only unseen while chatting', () => {
  const items = Array.from({ length: 45 }, (_, i) => ({ id: String(i), timestamp_ms: i, kind: 'media' as const, summary: '<script>plain text</script>' }));
  const merged = mergeSystemActivities(items, [...items].reverse());
  assert.equal(merged.length, 40); assert.equal(merged[0].timestamp_ms, 44);
  const seen = new Set(merged.map(i => i.id));
  assert.equal(activityUnread(seen, [...merged].reverse(), true), 0);
  assert.equal(activityUnread(seen, [{ ...items[0], id: 'new' }], true), 1);
  assert.equal(activityUnread(seen, [{ ...items[0], id: 'viewing' }], false), 0);
  assert.equal(activityUnread(seen, [{ ...items[0], id: 'viewing' }], true), 0);
  for (const id of ['media-receipt-1', 'agent-receipt-1', 'agent-result-1', 'mcp-receipt-1', 'desktop-receipt-1']) assert.ok(isSystemReceipt(id));
  for (const id of ['qa-1', 'song-1', 'story-egg-1']) assert.ok(!isSystemReceipt(id));
});
