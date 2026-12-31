import { isCoreRuntimeConnected, pickDirectory as pickCoreDirectory } from '../services/coreBridge';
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

const aiInstructions = [
  '请先问我游戏名和需要解决的问题，再帮我设计一个能接入 GameMate 的 MCP 插件。优先选择可信的现有服务，没有现成服务时再给出可审查的实现、依赖和测试步骤。',
  '最后单独给出可粘贴的纯 JSON 配置，格式为 {"mcpServers":{"game_helper":{"name":"游戏助手","url":"https://example.invalid/mcp"}}}。请替换示例，不能虚构可用地址。',
  '支持 Streamable HTTP（HTTPS 或本机回环 HTTP），或用 command 和 args 字符串数组替代 url 启动本地 stdio 服务。ID 用 1 到 32 位英文字母、数字、下划线或短横线。不要用 Shell、批处理、免确认授权或在配置中放真实密钥。',
  '只申请完成任务必需的权限，说明会启动什么、读写哪些文件、访问哪些域名，并给出一句游戏内可问的示例。不要读游戏进程内存、模拟操作或修改存档。',
].join('\n');

export function McpServersCard({ status, onSaveSettings, onCommand, addOnly = false, serverId, onClose, onManage }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler; onCommand: (command: McpCommand) => Promise<boolean>;
  addOnly?: boolean; serverId?: string; onClose: () => void; onManage: () => void;
}) {
  const config = status.advanced_settings.mcp ?? DEFAULT_MCP;
  const servers = serverId ? config.servers.filter(s => s.id === serverId) : config.servers;
  const [adding, setAdding] = useState(addOnly); const [input, setInput] = useState('');
  const [removing, setRemoving] = useState('');
  const [copyNotice, setCopyNotice] = useState('');
  const [section, setSection] = useState<'examples' | 'manual' | null>(null);
  async function copyInstructions() {
    try {
      await navigator.clipboard.writeText(aiInstructions);
      setCopyNotice('已复制。发给 AI 并说出需求，再把它给的 JSON 粘贴到上方。');
    } catch { setCopyNotice('复制失败，请展开下方说明手动复制。'); }
  }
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
      setCopyNotice('');
    };
  }
  async function pickDirectory() {
    if (!isCoreRuntimeConnected()) { setNotice('浏览器预览请手动输入完整目录。'); return; }
    try {
      const path = await pickCoreDirectory();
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
  const update = async (server: McpServerConfig) => {
    const ok = await save({ ...config, servers: config.servers.map(s => s.id === server.id ? server : s) });
    if (ok && server.enabled && config.enabled && config.servers.some(s => s.id === server.id && !s.enabled)) await connect(server.id);
    return ok;
  };
  const remove = (id: string) => act(async () => {
    const ok = await save({ ...config, servers: config.servers.filter(s => s.id !== id) });
    if (ok) {
      setRemoving('');
      if (serverId) onClose();
    }
    return ok;
  });
  const show = (source: string) => {
    try {
      setPreview(parseMcpImport(source, config.servers));
      setCopyNotice('');
      setNotice('');
      setSection(null);
    }
    catch (error) { setPreview([]); setNotice(error instanceof Error ? error.message : '配置无效。'); }
  };
  const confirm = () => act(async () => {
    // Validate again against the latest snapshot; stale previews cannot overwrite another entry.
    const candidates = preview.flatMap(s => parseMcpImport(JSON.stringify(s), config.servers));
    if (new Set(candidates.map(s => s.id)).size !== candidates.length) return false;
    if (!await save({ ...config, servers: [...config.servers, ...candidates] })) return false;
    setPreview([]); setAdding(false); setInput('');
    if (addOnly) onClose();
    for (const server of candidates) if (server.enabled && config.enabled) await connect(server.id);
    return true;
  });
  return <Card padding={3}><VStack gap={3}>
    {!addOnly && !serverId && <>
    <Heading level={4}>自定义插件</Heading>
    <Text type="supporting">在这里管理所有 MCP 插件。关闭总开关会断开全部连接，保留配置。</Text>
    <HStack gap={2} wrap="wrap" justify="between">
      <Switch label="启用 MCP 插件" value={config.enabled} isDisabled={busy} onChange={enabled => void act(() => save({ ...config, enabled }))} />
      <Button label="刷新" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act(async () => {
        setRequests({});
        return onCommand({ cmd: 'refresh_mcp_servers' });
      })} />
      <Button label={adding ? '收起添加' : '添加插件'} size="sm" isDisabled={busy} onClick={() => setAdding(v => !v)} />
    </HStack>
    </>}
    {!config.enabled && (serverId || addOnly) && <HStack gap={2} wrap="wrap">
      <Text>插件总开关已关闭，配置可以保存，开启后才能连接。</Text>
      <Button label="管理总开关" size="sm" isDisabled={busy} onClick={onManage} />
    </HStack>}
    {!addOnly && servers.map(server => {
      const state = status.mcp_statuses?.find(s => s.id === server.id);
      const failed = requests[server.id] === 'failed' || state?.last_error;
      const summary = !config.enabled || !server.enabled ? '已关闭' : state?.connecting || requests[server.id] === 'pending' ? '连接中' : requests[server.id] === 'failed'
        ? '连接失败，请检查服务是否启用' : state?.connected ? '已连接'
        : state?.last_error ? '连接失败 · ' + (reasons[state.last_error] ?? '请检查服务地址或启动参数')
        : '未连接';
      return <VStack key={server.id} gap={1}>
        <HStack gap={2} justify="between" wrap="wrap">{!serverId && <Text wordBreak="break-word">{server.name}</Text>}<StatusDot label={summary} variant={state?.connected ? 'success' : 'neutral'} /><Text type="supporting">已保存</Text>
          {failed && !state?.connecting && <Button label="单独重试" size="sm" isDisabled={busy || !config.enabled || !server.enabled || requests[server.id] === 'pending'} onClick={() => void connect(server.id)} />}
          <Switch label={`启用 ${server.name}`} value={server.enabled} isDisabled={busy} onChange={enabled => void act(() => update({ ...server, enabled }))} />
        </HStack>
        <Collapsible trigger="连接与工具权限" defaultIsOpen={!!serverId}><VStack gap={2}>
          <Text wordBreak="break-word">{server.transport.kind === 'stdio' ? '本地程序 · ' + server.transport.command : '网络服务 · ' + new URL(server.transport.url).host} · {server.id}</Text>
          {state?.last_error && <Text role="status">{state.last_error === 'mcp_executable_missing' ? '请准备可信 npx.exe、uvx.exe、node.exe 或 python.exe；标准 npm 可使用 Node 同目录的固定 npm CLI 入口，不支持 Shell 或批处理。' : '连接失败，请检查程序入口与配置。'}</Text>}
          <HStack gap={2} wrap="wrap">
            <Button label={state?.connected ? '重连' : '连接'} size="sm" isDisabled={busy || !config.enabled || !server.enabled || !!state?.connecting} onClick={() => void connect(server.id)} />
            <Button label="断开" size="sm" isDisabled={busy || !state?.connected} onClick={() => void act(() => onCommand({ cmd: 'disconnect_mcp_server', payload: { server_id: server.id } }))} />
            <Button label="移除插件" size="sm" variant="destructive" isDisabled={busy} onClick={() => setRemoving(server.id)} />
          </HStack>
          {removing === server.id && <HStack gap={2} wrap="wrap">
            <Text>移除会断开插件并删除接入配置，本机程序会保留。</Text>
            <Button label="确认移除" size="sm" variant="destructive" isDisabled={busy} onClick={() => void remove(server.id)} />
            <Button label="取消" size="sm" isDisabled={busy} onClick={() => setRemoving('')} />
          </HStack>}
          {state?.tools.map(tool => <VStack key={tool.name} gap={1}><Text>{tool.name}</Text><Text type="supporting">{tool.description}</Text>
            <Switch label="这个工具我很熟，不用每次问我" value={server.trusted_l0_tools.includes(tool.name)} isDisabled={busy} onChange={trusted => void act(() => update({ ...server, trusted_l0_tools: trusted ? [...new Set([...server.trusted_l0_tools, tool.name])] : server.trusted_l0_tools.filter(n => n !== tool.name) }))} />
          </VStack>)}
        </VStack></Collapsible>
      </VStack>;
    })}
    {adding && busy && <Text role="status">正在保存插件…</Text>}
    {adding && !busy && <VStack gap={3}>
      <Text>粘贴作者提供的配置，或复制接入说明，让 AI 帮你做一个游戏插件。</Text>
      <TextArea label="MCP 链接或 JSON 配置" placeholder="https://example.com/mcp" rows={4} value={input} onChange={edit(setInput)} />
      <HStack gap={2} wrap="wrap">
        <Button label="预览配置" variant="primary" isDisabled={!input.trim()} onClick={() => show(input)} />
        <Button label="复制给 AI 的接入说明" onClick={() => void copyInstructions()} />
      </HStack>
      {copyNotice && <Text role="status">{copyNotice}</Text>}
      {copyNotice.startsWith('复制失败') && <Collapsible trigger="查看接入说明"><Text>{aiInstructions}</Text></Collapsible>}
      {notice && <Text role="alert">{notice}</Text>}
      <Collapsible trigger="从常用示例开始" isOpen={section === 'examples'} onOpenChange={open => setSection(open ? 'examples' : null)}><VStack gap={2}>
      <Button label="选择目录" size="sm" onClick={pickDirectory} /><TextInput label="Filesystem 可访问目录" value={directory} onChange={edit(setDirectory)} />
      <HStack gap={2} wrap="wrap">{(['fetch', 'filesystem', 'playwright'] as const).map(preset => <Button key={preset} isDisabled={preset === 'filesystem' && !directory.trim()} label={{ fetch: '读取网页', filesystem: '访问所选目录', playwright: '浏览器工具' }[preset]} onClick={() => { const source = mcpPreset(preset, directory); setInput(source); show(source); }} />)}</HStack>
      </VStack></Collapsible>
      <Collapsible trigger="高级手动配置" isOpen={section === 'manual'} onOpenChange={open => setSection(open ? 'manual' : null)}><VStack gap={2}>
        <TextInput label="服务器 ID" value={id} onChange={edit(setId)} /><TextInput label="服务器名称" value={name} onChange={edit(setName)} />
        <Selector label="传输" value={kind} options={[{ value: 'stdio', label: 'stdio' }, { value: 'streamable_http', label: 'HTTP' }]} onChange={v => { if (v) edit(setKind)(v); }} />
        {kind === 'stdio' ? <VStack gap={2}><TextInput label="可执行程序" value={command} onChange={edit(setCommand)} /><TextArea label="参数 JSON 数组" value={args} onChange={edit(setArgs)} /></VStack> : <TextInput label="URL" value={url} onChange={edit(setUrl)} />}
        <Button label="预览手动配置" onClick={() => { try { setPreview([]); show(JSON.stringify({ id, name, transport: kind === 'stdio' ? { kind, command, args: JSON.parse(args) } : { kind, url } })); } catch { setNotice('参数应为 JSON 数组。'); } }} />
      </VStack></Collapsible>
      {!!preview.length && <VStack gap={2}><Heading level={5}>确认预览</Heading>
        {preview.map(({ id, name, enabled, transport: t }) => <VStack key={id} gap={1}>
          <Text wordBreak="break-word">{name} · {id}{!enabled && '（保存后停用）'}</Text>
          <Text wordBreak="break-word">{t.kind === 'stdio' ? [`命令：${t.command}`, ...t.args].join(' · ') : `URL：${t.url}`}</Text>
          {!!Object.keys(t.kind === 'stdio' ? t.env ?? {} : t.headers ?? {}).length && <Text type="supporting">此插件包含环境变量或请求头，值已隐藏。</Text>}
        </VStack>)}
        <Text type="supporting">请核对目标。连接本地插件可能下载组件并运行程序。工具调用默认逐次确认，配置中的免确认权限不会导入。</Text>
        <HStack gap={2} wrap="wrap">
          <Button label={config.enabled && preview.some(s => s.enabled) ? '确认保存并连接' : '确认保存'} variant="primary" isDisabled={busy} onClick={() => void confirm()} />
          <Button label="取消预览" onClick={() => setPreview([])} />
        </HStack>
      </VStack>}
      {!isCoreRuntimeConnected() && <Text type="supporting">浏览器预览仅模拟连接，不会启动插件。</Text>}
      <Collapsible trigger="接入参考" defaultIsOpen={false}><VStack gap={2}>
      <Text type="supporting">支持本地 stdio 和 Streamable HTTP，非本机地址须用 HTTPS。不支持 Shell、批处理或直接导入脚本文件。</Text>
      <Link href="https://github.com/modelcontextprotocol/servers/blob/main/README.md" target="_blank">MCP 官方配置参考</Link>
      <Link href="https://github.com/microsoft/playwright/blob/main/docs/src/getting-started-mcp.md" target="_blank">Playwright 官方配置参考</Link>
      </VStack></Collapsible>
    </VStack>}
    {!adding && notice && <Text role="status">{notice}</Text>}
  </VStack></Card>;
}
