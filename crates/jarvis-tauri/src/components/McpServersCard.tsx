import { invoke } from '@tauri-apps/api/core';
import { isTauri } from '../theme/native';
import { Button, Card, Collapsible, Heading, HStack, Link, Selector, StatusDot, Switch, Text, TextArea, TextInput, VStack } from '@astryxdesign/core';
import { useState } from 'react';
import { DEFAULT_MCP } from '../types/mcp';
import type { McpCommand, McpConfig, McpServerConfig } from '../types/mcp';
import { mcpPreset, parseMcpImport } from '../types/mcpImport';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

const reasons: Record<string, string> = {
  mcp_executable_missing: '找不到可执行程序',
  mcp_connect_timeout: '连接超时',
  mcp_spawn_failed: '程序启动失败',
  mcp_initialize_failed: '初始化失败',
  mcp_http_failed: 'HTTP 请求失败',
  mcp_transport_failed: '通信失败',
  mcp_discovery_failed: '无法获取工具列表',
  mcp_disconnected: '连接已断开',
};

export function McpServersCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler; onCommand: (command: McpCommand) => Promise<boolean>;
}) {
  const config = status.advanced_settings.mcp ?? DEFAULT_MCP;
  const [adding, setAdding] = useState(false); const [input, setInput] = useState('');
  const [directory, setDirectory] = useState(''); const [preview, setPreview] = useState<McpServerConfig[]>([]);
  const [id, setId] = useState(''); const [name, setName] = useState(''); const [kind, setKind] = useState('stdio');
  const [command, setCommand] = useState(''); const [args, setArgs] = useState('[]'); const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false); const [notice, setNotice] = useState('');
  const [requests, setRequests] = useState<Record<string, 'pending' | 'failed' | undefined>>({});
  const connect = async (server_id: string) => {
    const mark = (value?: 'pending' | 'failed') => setRequests(prev => ({ ...prev, [server_id]: value }));
    mark('pending');
    try {
      const ok = await onCommand({ cmd: 'refresh_mcp_server', payload: { server_id } });
      mark(ok ? undefined : 'failed');
    } catch { mark('failed'); }
  };
  function edit(set: (value: string) => void) {
    return (value: string) => {
      set(value);
      if (set !== setInput) setInput('');
      setPreview([]);
      setNotice('');
    };
  }
  async function pickDirectory() {
    if (!isTauri()) { setNotice('浏览器预览请手动输入完整目录。'); return; }
    try {
      const path = await invoke<string | null>('pick_directory_dialog');
      if (path) edit(setDirectory)(path);
    } catch { setNotice('无法打开目录选择器，请手动输入。'); }
  }
  const save = (next: McpConfig) => onSaveSettings({ ...status.advanced_settings, mcp: next }, null, null, null);
  const act = async (work: () => Promise<boolean>) => {
    setBusy(true); setNotice('');
    try { if (!await work()) setNotice('操作失败，请检查配置。'); }
    catch { setNotice('操作失败，请检查配置。'); }
    finally { setBusy(false); }
  };
  const update = (server: McpServerConfig) => save({ ...config, servers: config.servers.map(s => s.id === server.id ? server : s) });
  const show = (source: string) => {
    try { setPreview(parseMcpImport(source, config.servers)); setNotice('请核对预览；确认后才会保存并连接。'); }
    catch (error) { setPreview([]); setNotice(error instanceof Error ? error.message : '配置无效。'); }
  };
  const confirm = () => act(async () => {
    // Validate again against the latest snapshot; stale previews cannot overwrite another entry.
    const candidates = preview.flatMap(s => parseMcpImport(JSON.stringify(s), config.servers));
    if (new Set(candidates.map(s => s.id)).size !== candidates.length) return false;
    if (!await save({ ...config, servers: [...config.servers, ...candidates] })) return false;
    setPreview([]); setAdding(false); setInput('');
    for (const server of candidates) if (server.enabled && config.enabled) await connect(server.id);
    return true;
  });
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>外挂小工具</Heading>
    <Text type="supporting">给搭档加点本事，比如查网页、读目录。先看看配置，确认后再连接。</Text>
    <HStack gap={2} wrap="wrap" justify="between">
      <Switch label="启用外挂小工具" value={config.enabled} isDisabled={busy} onChange={enabled => void act(() => save({ ...config, enabled }))} />
      <Button label="刷新" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act(async () => {
        setRequests({});
        return onCommand({ cmd: 'refresh_mcp_servers' });
      })} />
      <Button label="添加" size="sm" isDisabled={busy} onClick={() => setAdding(v => !v)} />
    </HStack>
    {config.servers.map(server => {
      const state = status.mcp_statuses?.find(s => s.id === server.id);
      const failed = requests[server.id] === 'failed' || state?.last_error;
      const summary = state?.connecting || requests[server.id] === 'pending' ? '连接中' : requests[server.id] === 'failed'
        ? '连接失败，请检查服务是否启用' : state?.connected ? '已连接'
        : state?.last_error ? '连接失败 · ' + (reasons[state.last_error] ?? '请检查服务地址或启动参数')
        : '未连接';
      return <VStack key={server.id} gap={1}>
        <HStack gap={2} justify="between" wrap="wrap"><Text>{server.name}</Text><StatusDot label={summary} variant={state?.connected ? 'success' : 'neutral'} /><Text type="supporting">已保存 · {summary}</Text>
          {failed && !state?.connecting && <Button label="单独重试" size="sm" isDisabled={busy || !config.enabled || !server.enabled || requests[server.id] === 'pending'} onClick={() => void connect(server.id)} />}
          <Switch label={`启用 ${server.name}`} value={server.enabled} isDisabled={busy} onChange={enabled => void act(() => update({ ...server, enabled }))} />
        </HStack>
        <Collapsible trigger="详情" defaultIsOpen={false}><VStack gap={2}>
          <Text>{server.transport.kind}</Text>
          {state?.last_error && <Text role="status">{state.last_error === 'mcp_executable_missing' ? '请准备可信 npx.exe、uvx.exe、node.exe 或 python.exe；标准 npm 可使用 Node 同目录的固定 npm CLI 入口，不支持 Shell 或批处理。' : '连接失败，请检查程序入口与配置。'}</Text>}
          <HStack gap={2} wrap="wrap">
            <Button label="重连" size="sm" isDisabled={busy || !config.enabled || !server.enabled} onClick={() => void connect(server.id)} />
            <Button label="断开" size="sm" isDisabled={busy} onClick={() => void act(() => onCommand({ cmd: 'disconnect_mcp_server', payload: { server_id: server.id } }))} />
            <Button label="删除" size="sm" variant="destructive" isDisabled={busy} onClick={() => void act(() => save({ ...config, servers: config.servers.filter(s => s.id !== server.id) }))} />
          </HStack>
          {state?.tools.map(tool => <VStack key={tool.name} gap={1}><Text>{tool.name}</Text><Text type="supporting">{tool.description}</Text>
            <Switch label="这个工具我很熟，不用每次问我" value={server.trusted_l0_tools.includes(tool.name)} isDisabled={busy} onChange={trusted => void act(() => update({ ...server, trusted_l0_tools: trusted ? [...new Set([...server.trusted_l0_tools, tool.name])] : server.trusted_l0_tools.filter(n => n !== tool.name) }))} />
          </VStack>)}
        </VStack></Collapsible>
      </VStack>;
    })}
    {adding && !busy && <VStack gap={3}>
      <Button label="选择目录" size="sm" onClick={pickDirectory} /><TextInput label="Filesystem 可访问目录" value={directory} onChange={edit(setDirectory)} />
      <HStack gap={2} wrap="wrap">{(['fetch', 'filesystem', 'playwright'] as const).map(preset => <Button key={preset} isDisabled={preset === 'filesystem' && !directory.trim()} label={{ fetch: 'Fetch', filesystem: 'Filesystem', playwright: 'Playwright' }[preset]} onClick={() => { const source = mcpPreset(preset, directory); setInput(source); show(source); }} />)}</HStack>
      <TextArea label="粘贴 MCP URL 或 JSON 配置" value={input} onChange={edit(setInput)} />
      <Button label="预览配置" isDisabled={busy || !input.trim()} onClick={() => show(input)} />
      <Collapsible trigger="高级手动配置" defaultIsOpen={false}><VStack gap={2}>
        <TextInput label="服务器 ID" value={id} onChange={edit(setId)} /><TextInput label="服务器名称" value={name} onChange={edit(setName)} />
        <Selector label="传输" value={kind} options={[{ value: 'stdio', label: 'stdio' }, { value: 'streamable_http', label: 'HTTP' }]} onChange={v => { if (v) edit(setKind)(v); }} />
        {kind === 'stdio' ? <VStack gap={2}><TextInput label="可执行程序" value={command} onChange={edit(setCommand)} /><TextArea label="参数 JSON 数组" value={args} onChange={edit(setArgs)} /></VStack> : <TextInput label="URL" value={url} onChange={edit(setUrl)} />}
        <Button label="预览手动配置" onClick={() => { try { setPreview([]); show(JSON.stringify({ id, name, transport: kind === 'stdio' ? { kind, command, args: JSON.parse(args) } : { kind, url } })); } catch { setNotice('参数应为 JSON 数组。'); } }} />
      </VStack></Collapsible>
      {!!preview.length && <VStack gap={2}><Heading level={5}>确认预览</Heading>
        {preview.map(({ id, transport: t }) => <Text key={id} wordBreak="break-word">
          {t.kind === 'stdio' ? [`命令：${t.command}`, ...t.args].join(' · ') : `URL：${t.url}`}
        </Text>)}
        <Text style={{ whiteSpace: 'pre-wrap' }} wordBreak="break-word">
          {JSON.stringify(preview, (key, value) => key === 'headers' || key === 'env' ? Object.keys(value ?? {}) : value, 2)}
        </Text>
        <Text type="supporting">默认每次调用先问你。粘贴内容中的免确认配置不会导入。确认连接可能由外部工具下载对应组件。</Text>
        <Button label="确认保存并连接" isDisabled={busy} onClick={() => void confirm()} />
        <Button label="取消预览" onClick={() => setPreview([])} />
      </VStack>}
      <Text type="supporting">支持可信可执行入口。Windows 上游示例的 cmd /c 与批处理不适用于这里。浏览器预览只模拟连接，不运行程序或访问项目。</Text>
      <Link href="https://github.com/modelcontextprotocol/servers/blob/main/README.md" target="_blank">MCP 官方配置参考</Link>
      <Link href="https://github.com/microsoft/playwright/blob/main/docs/src/getting-started-mcp.md" target="_blank">Playwright 官方配置参考</Link>
    </VStack>}
    {notice && <Text role="status">{notice}</Text>}
  </VStack></Card>;
}
