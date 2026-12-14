import type { McpServerConfig, McpTransport } from './mcp';

type ObjectValue = Record<string, unknown>;
const object = (v: unknown): v is ObjectValue => !!v && typeof v === 'object' && !Array.isArray(v);
const bytes = (s: string) => new TextEncoder().encode(s).length;
const control = /[\u0000-\u001f\u007f-\u009f]/;
function fail(): never { throw new Error('配置不合法：检查 ID、程序参数和 URL；不支持 Shell 或批处理。'); }
function text(v: unknown, max: number): string { if (typeof v !== 'string' || bytes(v) > max || control.test(v)) fail(); return v; }
function fields(v: ObjectValue, allowed: string[]) { if (Object.keys(v).some(k => !allowed.includes(k))) fail(); }
function pairs(v: unknown, headers: boolean): Record<string, string> {
  if (v === undefined) return {};
  if (!object(v) || Object.keys(v).length > 64) fail();
  const result: Record<string, string> = {};
  for (const [key, value] of Object.entries(v)) {
    if (!key || bytes(key) > 128 || control.test(key) || key.includes('=')) fail();
    if (headers && (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(key) || ['host', 'connection', 'content-length', 'content-type', 'accept', 'mcp-session-id', 'mcp-protocol-version'].includes(key.toLowerCase()))) fail();
    result[key] = text(value, 8192);
  }
  return result;
}
export function validateMcpUrl(raw: unknown): string {
  const value = text(raw, 8192); let url: URL;
  try { url = new URL(value); } catch { return fail(); }
  if (!['https:', 'http:'].includes(url.protocol) || !url.hostname || url.username || url.password || url.hash) fail();
  if (url.protocol === 'http:' && url.hostname !== 'localhost' && url.hostname !== '[::1]' && !/^127(?:\.\d{1,3}){3}$/.test(url.hostname)) fail();
  return value;
}
export function validateMcpCommand(raw: unknown): string {
  const value = text(raw, 4096); const file = value.split(/[\\/]/).pop()!.toLowerCase();
  const stem = file.replace(/\.[^.]*$/, '');
  if (!value.trim() || ['cmd', 'powershell', 'pwsh', 'sh', 'bash', 'zsh', 'fish', 'mshta', 'wscript', 'cscript'].includes(stem) || (file.includes('.') && !file.endsWith('.exe'))) fail();
  return value;
}
function server(raw: unknown, fallbackId?: string): McpServerConfig {
  if (!object(raw)) fail();
  fields(raw, ['id', 'name', 'enabled', 'transport', 'command', 'args', 'env', 'url', 'headers', 'trusted_l0_tools', 'type']);
  const id = text(raw.id ?? fallbackId ?? 'imported', 32);
  if (!/^[A-Za-z0-9_-]{1,32}$/.test(id)) fail();
  const name = text(raw.name ?? id, 128); if (!name.trim()) fail();
  if (raw.enabled !== undefined && typeof raw.enabled !== 'boolean') fail();
  const source = raw.transport ?? raw; if (!object(source)) fail();
  if (raw.transport) fields(source, ['kind', 'command', 'args', 'env', 'url', 'headers']);
  if (source.kind !== undefined && !['stdio', 'streamable_http'].includes(String(source.kind))) fail();
  if (raw.type !== undefined && !['stdio', 'http', 'streamable_http'].includes(String(raw.type))) fail();
  let transport: McpTransport;
  if (source.url !== undefined) {
    if (source.command !== undefined || source.kind === 'stdio') fail();
    transport = { kind: 'streamable_http', url: validateMcpUrl(source.url), headers: pairs(source.headers, true) };
  } else {
    const args = source.args ?? []; if (!Array.isArray(args) || args.length > 128) fail();
    if (source.kind === 'streamable_http') fail();
    transport = { kind: 'stdio', command: validateMcpCommand(source.command), args: args.map(v => text(v, 8192)), env: pairs(source.env, false) };
  }
  // Trust comes only from a deliberate per-tool switch after connection.
  return { id, name, enabled: raw.enabled !== false, transport, trusted_l0_tools: [] };
}
export function parseMcpImport(input: string, existing: readonly McpServerConfig[]): McpServerConfig[] {
  if (bytes(input) > 256 * 1024) fail();
  const value = input.trim(); let result: McpServerConfig[];
  if (/^https?:\/\//i.test(value)) {
    const url = new URL(validateMcpUrl(value));
    if (existing.some(s => s.transport.kind === 'streamable_http' && new URL(s.transport.url).href === url.href)) {
      throw new Error('这个地址已经添加过，请在扩展页打开对应的插件。');
    }
    let id = 'imported-http';
    for (let n = 2; existing.some(s => s.id === id); n++) id = 'imported-http-' + n;
    const name = url.host.length <= 128 ? url.host : url.host.slice(0, 125) + '...';
    result = [server({ id, name, url: value })];
  }
  else {
    let raw: unknown; try { raw = JSON.parse(value); } catch { return fail(); }
    if (object(raw) && 'mcpServers' in raw) {
      fields(raw, ['mcpServers']); if (!object(raw.mcpServers)) fail();
      result = Object.entries(raw.mcpServers).map(([id, cfg]) => server(cfg, id));
    } else result = [server(raw)];
  }
  if (!result.length || result.length + existing.length > 32) fail();
  const ids = new Set(existing.map(s => s.id));
  for (const item of result) { if (ids.has(item.id)) throw new Error(`ID ${item.id} 已存在，请修改后再预览；不会覆盖原配置。`); ids.add(item.id); }
  return result;
}
export const mcpPreset = (kind: 'fetch' | 'filesystem' | 'playwright', directory = ''): string => JSON.stringify({ mcpServers: {
  [kind]: kind === 'fetch' ? { command: 'uvx', args: ['mcp-server-fetch'] }
    : { command: 'npx', args: kind === 'filesystem' ? ['-y', '@modelcontextprotocol/server-filesystem', directory] : ['-y', '@playwright/mcp@latest'] },
} }, null, 2);
