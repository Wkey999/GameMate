import test from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_MCP } from '../src/types/mcp.ts';
import { mcpPreset, parseMcpImport } from '../src/types/mcpImport.ts';
import { activityUnread, isSystemReceipt, mergeSystemActivities } from '../src/types/systemActivity.ts';

test('MCP starts enabled with no configured servers', () => {
  assert.deepEqual(DEFAULT_MCP, { enabled: true, servers: [] });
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
