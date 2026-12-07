import { Button, Card, Heading, HStack, Selector, Switch, Text, TextArea, TextInput, VStack } from '@astryxdesign/core';
import { useState } from 'react';
import { DEFAULT_MCP } from '../types/mcp';
import type { McpCommand, McpConfig, McpServerConfig, McpTransport } from '../types/mcp';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

export function McpServersCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler; onCommand: (command: McpCommand) => Promise<boolean>;
}) {
  const config = status.advanced_settings.mcp ?? DEFAULT_MCP;
  const [id, setId] = useState(''); const [name, setName] = useState('');
  const [kind, setKind] = useState<McpTransport['kind']>('stdio');
  const [command, setCommand] = useState(''); const [args, setArgs] = useState('[]'); const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false); const [notice, setNotice] = useState('');
  const save = (next: McpConfig) => onSaveSettings({ ...status.advanced_settings, mcp: next }, null, null, null);
  const act = async (work: () => Promise<boolean>, success: string) => {
    setBusy(true); setNotice('');
    try { setNotice(await work() ? success : '操作失败，请检查设置后重试。'); }
    catch { setNotice('操作失败，请检查设置后重试。'); }
    finally { setBusy(false); }
  };
  const update = (server: McpServerConfig) => save({ ...config, servers: config.servers.map((s) => s.id === server.id ? server : s) });
  const add = async () => {
    let argv: unknown;
    try { argv = JSON.parse(args); } catch { setNotice('参数须为 JSON 字符串数组，例如 ["server.js"]。'); return; }
    if (!/^[a-zA-Z0-9_-]{1,32}$/.test(id) || config.servers.some((s) => s.id === id) || !name.trim()) { setNotice('请输入唯一的 1–32 位 ASCII ID 和名称。'); return; }
    if (!Array.isArray(argv) || argv.some((a) => typeof a !== 'string')) { setNotice('参数须为 JSON 字符串数组。'); return; }
    if (kind === 'stdio' && !command.trim()) { setNotice('请输入可执行程序，参数按数组逐项传递。'); return; }
    if (kind === 'streamable_http') {
      try {
        const endpoint = new URL(url);
        if (!['http:', 'https:'].includes(endpoint.protocol) || endpoint.username || endpoint.password || endpoint.hash) throw new Error();
        if (endpoint.protocol === 'http:' && endpoint.hostname !== 'localhost' && endpoint.hostname !== '[::1]' && !/^127(?:\.\d{1,3}){3}$/.test(endpoint.hostname)) throw new Error();
      } catch { setNotice('请输入有效的 HTTP 或 HTTPS URL。局域网和公网必须使用 HTTPS。'); return; }
    }
    const transport: McpTransport = kind === 'stdio' ? { kind, command, args: argv as string[] } : { kind, url };
    const server = { id, name: name.trim(), enabled: true, transport, trusted_l0_tools: [] };
    await act(async () => {
      if (!await save({ ...config, servers: [...config.servers, server] })) return false;
      const ok = await onCommand({ cmd: 'refresh_mcp_server', payload: { server_id: id } });
      if (ok) { setId(''); setName(''); setCommand(''); setArgs('[]'); setUrl(''); }
      return ok;
    }, '配置已保存，正在测试连接；结果显示在服务器状态中。');
  };
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>MCP 服务器</Heading>
    <Text size="sm" type="supporting">连接后可在对话中使用工具。默认每次审批；仅为你明确信任的工具开启 L0。浏览器预览使用假数据。</Text>
    <HStack gap={2} justify="between" wrap="wrap">
      <Switch label="启用 MCP" value={config.enabled} isDisabled={busy} onChange={(enabled) => void act(() => save({ ...config, enabled }), 'MCP 设置已保存。')} />
      <Button label="刷新全部 MCP" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act(() => onCommand({ cmd: 'refresh_mcp_servers' }), '已请求刷新，连接结果显示在下方。')} />
    </HStack>
    {!config.servers.length && <Text size="sm" type="supporting">尚未配置服务器。</Text>}
    <VStack gap={3}>
      {config.servers.map((server) => {
        const state = status.mcp_statuses?.find((s) => s.id === server.id);
        return <VStack key={server.id} gap={2}>
          <HStack gap={2} justify="between" wrap="wrap">
            <Text>{server.name} · {server.transport.kind === 'stdio' ? 'stdio' : 'Streamable HTTP'} · {state?.connected ? '已连接' : '未连接'}</Text>
            <Switch label={`启用 ${server.name}`} value={server.enabled} isDisabled={busy} onChange={(enabled) => void act(() => update({ ...server, enabled }), '服务器设置已保存。')} />
          </HStack>
          {state?.last_error && <Text size="sm" role="status">连接或发现失败，请检查服务配置后重试。</Text>}
          <HStack gap={2} wrap="wrap">
            <Button label={state?.connected ? '重连' : '连接测试'} size="sm" isDisabled={busy || !config.enabled || !server.enabled} onClick={() => void act(() => onCommand({ cmd: 'refresh_mcp_server', payload: { server_id: server.id } }), '已请求连接测试。')} />
            <Button label="断开" size="sm" isDisabled={busy} onClick={() => void act(() => onCommand({ cmd: 'disconnect_mcp_server', payload: { server_id: server.id } }), '已断开连接。')} />
            <Button label="删除" size="sm" variant="destructive" isDisabled={busy} onClick={() => void act(() => save({ ...config, servers: config.servers.filter((s) => s.id !== server.id) }), '服务器已删除。')} />
          </HStack>
          {state?.tools.map((tool) => <HStack key={tool.name} gap={2} justify="between" align="start" wrap="wrap">
            <VStack gap={0.5}><Text size="sm" wordBreak="break-word">{tool.name}</Text><Text size="sm" type="supporting" wordBreak="break-word">{tool.description}</Text></VStack>
            <Switch label={`信任 ${tool.name} 为 L0`} value={server.trusted_l0_tools.includes(tool.name)} isDisabled={busy}
              onChange={(trusted) => void act(() => update({ ...server, trusted_l0_tools: trusted ? [...new Set([...server.trusted_l0_tools, tool.name])] : server.trusted_l0_tools.filter((n) => n !== tool.name) }), '工具信任已保存，旧审批已失效；请重新连接。')} />
          </HStack>)}
        </VStack>;
      })}
    </VStack>
    <Heading level={5}>添加服务器</Heading>
    <TextInput label="服务器 ID" value={id} onChange={setId} description="1–32 位英文字母、数字、下划线或横线" />
    <TextInput label="服务器名称" value={name} onChange={setName} />
    <Selector label="MCP 传输" value={kind} options={[{ value: 'stdio', label: 'stdio' }, { value: 'streamable_http', label: 'Streamable HTTP' }]} onChange={(v) => { if (v) setKind(v as McpTransport['kind']); }} />
    {kind === 'stdio' ? <VStack gap={2}>
      <TextInput label="可执行程序" value={command} onChange={setCommand} description="直接运行程序，不使用命令解释器或批处理。" />
      <TextArea label="程序参数（JSON 数组）" value={args} onChange={setArgs} />
    </VStack> : <TextInput label="MCP URL" value={url} onChange={setUrl} description="HTTP 仅允许 localhost 或回环地址，其它地址使用 HTTPS。" />}
    <Button label="保存并连接测试" isDisabled={busy || config.servers.length >= 32} onClick={() => void add()} />
    {notice && <Text size="sm" role="status">{notice}</Text>}
  </VStack></Card>;
}
