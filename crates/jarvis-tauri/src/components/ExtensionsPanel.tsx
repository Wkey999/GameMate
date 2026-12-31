import { useState } from 'react';
import { DEFAULT_EXTERNAL_AGENTS } from '../types/agents';
import { DEFAULT_MEDIA_CONFIG } from '../types/media';
import { DEFAULT_MCP, mcpTileState } from '../types/mcp';
import { Badge, Button, Dialog, DialogHeader, HStack, Text, VStack } from '@astryxdesign/core';
import { isHeyboxMiniappHost } from '../services/coreBridge';
import type { AgentCommand } from '../types/agents';
import type { AnnouncerCommand } from '../types/announcer';
import type { MediaCommand } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import { AnnouncerPanel } from './AnnouncerPanel';
import { ExternalAgentsCard } from './ExternalAgentsCard';
import { DesktopPluginsCard, PLUGIN_ROWS, useDesktopPlugins } from './DesktopPluginsCard';
import { MediaControlCard } from './MediaControlCard';
import { McpServersCard } from './McpServersCard';
import type { SaveSettingsHandler } from './SettingsPanels';

export function ExtensionsPanel({ onSongs, status, onSaveSettings, onMediaCommand, onAgentCommand, onMcpCommand, onAnnouncerCommand }: {
  onSongs: () => void;
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onMediaCommand: (command: MediaCommand) => Promise<boolean>;
  onAgentCommand: (command: AgentCommand) => Promise<boolean>;
  onMcpCommand: (command: import('../types/mcp').McpCommand) => Promise<boolean>;
  onAnnouncerCommand: (command: AnnouncerCommand) => Promise<SnapshotStatus>;
}) {
  const hideAnnouncer = isHeyboxMiniappHost();
  const [active, setActive] = useState<string | null>(() => {
    if (hideAnnouncer) return null;
    try {
      const ext = new URLSearchParams(window.location.search).get('gm_ext');
      return ext === 'announcer' ? 'announcer' : null;
    } catch {
      return null;
    }
  });
  const plugins = useDesktopPlugins({ status, onSaveSettings });
  const settings = status.advanced_settings;
  const mcp = settings.mcp ?? DEFAULT_MCP;
  const custom = mcp.servers.map(server => {
    const info = status.mcp_statuses?.find(s => s.id === server.id);
    const count = info?.connected ? info.tools.length : 0;
    return {
      id: 'plugin:' + server.id, label: server.name,
      hint: (server.transport.kind === 'stdio' ? '本地插件' : '网络插件') + (count ? ' · ' + count + ' 个工具' : ' · MCP'),
      icon: 'M8 3v5m8-5v5M5 8h14v3a7 7 0 0 1-14 0zM12 18v3',
      state: mcpTileState(mcp.enabled, server, info),
    };
  });
  const adding = active === 'add-plugin';
  const serverId = active?.startsWith('plugin:') ? active.slice('plugin:'.length) : undefined;
  const announcer = status.announcer;
  const announcerTileState = announcer?.quiet_active
    ? '静音中'
    : announcer?.config.enabled
      ? '已开启'
      : '已关闭';
  const cards = [
    ...(!hideAnnouncer ? [{
      id: 'announcer', label: 'AI 播报官', hint: 'CLI / 桌面通知口语播报', icon: 'M12 3a6 6 0 0 0-6 6v3.5L4 15h16l-2-2.5V9a6 6 0 0 0-6-6M10 18a2 2 0 0 0 4 0',
      state: announcerTileState,
    }] : []),
    { id: 'media', label: '听歌与电台', hint: '点歌与播放控制', icon: 'M9 17V5l11-2v12M9 17a3 3 0 1 1-6 0 3 3 0 1 1 6 0M20 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
      state: (settings.media_control ?? DEFAULT_MEDIA_CONFIG).enabled ? '已开启' : '已关闭' },
    { id: 'agents', label: '外部 AI 帮手', hint: '委派任务给助手', icon: 'M12 3v4M4 7h16v13H4zM8 12v2m8-2v2M10 17h4M2 11v5m20-5v5',
      state: (settings.external_agents ?? DEFAULT_EXTERNAL_AGENTS).enabled ? '已开启' : '已关闭' },
    ...PLUGIN_ROWS.map(row => ({ ...row, state: plugins.rowState(row) })),
    { id: 'add-plugin', label: '添加插件', hint: '粘贴 MCP 链接或配置', icon: 'M12 4v16M4 12h16', state: '' },
    ...custom,
  ];
  const selected = PLUGIN_ROWS.find(row => row.id === active);
  const advanced = '高级工具（MCP）';
  const close = () => setActive(null);
  if (!hideAnnouncer && active === 'announcer') {
    return (
      <AnnouncerPanel
        status={status}
        onCommand={onAnnouncerCommand}
        onBack={close}
      />
    );
  }
  return <VStack gap={3}>
    <HStack justify="end" align="center" gap={2} wrap="wrap">
      <Button label="重新检测" size="sm" isDisabled={plugins.busy || Boolean(plugins.installing)}
        onClick={() => void plugins.detect()} />
      <Button label={advanced} variant="ghost" size="sm" onClick={() => setActive('mcp')} />
    </HStack>
    {!active && plugins.notice && <Text role="status">{plugins.notice}</Text>}
    <section className="gm-extension-grid" aria-label="扩展与插件">
      {cards.map(card => <button key={card.id} type="button" className="gm-extension-tile" data-add={card.id === 'add-plugin' || undefined}
        aria-haspopup="dialog" onClick={() => setActive(card.id)}>
        <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor"
          strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round"><path d={card.icon} /></svg>
        {card.state && <Badge variant={['已就绪', '已开启', '已连接'].includes(card.state) ? 'success' : 'neutral'} label={card.state} />}
        <strong>{card.label}</strong>
        <small>{card.hint}</small>
      </button>)}
    </section>
    {active && <Dialog key={active} isOpen onOpenChange={close} className="gm-game-launcher-dialog"
      width={selected ? 480 : adding || serverId ? 580 : 720} maxHeight="88dvh" padding={4}>
      <DialogHeader title={cards.find(card => card.id === active)?.label ?? advanced} onOpenChange={close} />
      <VStack isScrollable paddingBlockStart={3}>
        {active === 'media' && <Button label="管理本地歌单" onClick={onSongs} />}
        {active === 'media' && <MediaControlCard status={status} onSaveSettings={onSaveSettings} onCommand={onMediaCommand} />}
        {active === 'agents' && <ExternalAgentsCard status={status} onSaveSettings={onSaveSettings} onCommand={onAgentCommand} />}
        {(active === 'mcp' || adding || serverId) && <McpServersCard status={status} onSaveSettings={onSaveSettings} onCommand={onMcpCommand}
          addOnly={adding} serverId={serverId} onClose={close} onManage={() => setActive('mcp')} />}
        {selected && <DesktopPluginsCard row={selected} plugins={plugins} />}
      </VStack>
    </Dialog>}
  </VStack>;
}
