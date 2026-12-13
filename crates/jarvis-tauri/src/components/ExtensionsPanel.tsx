import { Text, VStack } from '@astryxdesign/core';
import type { AgentCommand } from '../types/agents';
import type { MediaCommand } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import { ExternalAgentsCard } from './ExternalAgentsCard';
import { DesktopPluginsCard } from './DesktopPluginsCard';
import { MediaControlCard } from './MediaControlCard';
import { McpServersCard } from './McpServersCard';
import type { SaveSettingsHandler } from './SettingsPanels';

export function ExtensionsPanel({ status, onSaveSettings, onMediaCommand, onAgentCommand, onMcpCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onMediaCommand: (command: MediaCommand) => Promise<boolean>;
  onAgentCommand: (command: AgentCommand) => Promise<boolean>;
  onMcpCommand: (command: import('../types/mcp').McpCommand) => Promise<boolean>;
}) {
  return <VStack gap={4}>
    <Text type="supporting">这里管三件事：听歌、加工具、叫帮手。看不懂的都可以不填，默认就能用。</Text>
    <MediaControlCard status={status} onSaveSettings={onSaveSettings} onCommand={onMediaCommand} />
    <McpServersCard status={status} onSaveSettings={onSaveSettings} onCommand={onMcpCommand} />
    <ExternalAgentsCard status={status} onSaveSettings={onSaveSettings} onCommand={onAgentCommand} />
    <DesktopPluginsCard status={status} onSaveSettings={onSaveSettings} />
  </VStack>;
}
