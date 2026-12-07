import { Card, Heading, Text, VStack } from '@astryxdesign/core';
import type { AgentCommand } from '../types/agents';
import type { MediaCommand } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import { ExternalAgentsCard } from './ExternalAgentsCard';
import { MediaControlCard } from './MediaControlCard';
import { RecommendedPluginsCard } from './RecommendedPluginsCard';
import { McpServersCard } from './McpServersCard';
import type { SaveSettingsHandler } from './SettingsPanels';

export function ExtensionsPanel({ status, onSaveSettings, onMediaCommand, onAgentCommand, onMcpCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onMediaCommand: (command: MediaCommand) => Promise<boolean>;
  onAgentCommand: (command: AgentCommand) => Promise<boolean>;
  onMcpCommand: (command: import('../types/mcp').McpCommand) => Promise<boolean>;
}) {
  return <VStack gap={4}>
    <MediaControlCard status={status} onSaveSettings={onSaveSettings} onCommand={onMediaCommand} />
    <ExternalAgentsCard status={status} onSaveSettings={onSaveSettings} onCommand={onAgentCommand} />
    <McpServersCard status={status} onSaveSettings={onSaveSettings} onCommand={onMcpCommand} />
    <RecommendedPluginsCard status={status} onSaveSettings={onSaveSettings} onCommand={onMediaCommand} />
    <Card padding={3}><VStack gap={2}>
      <Heading level={4}>OOPZ · M3 规划预告</Heading>
      <Text size="sm" type="supporting">语音社交扩展仍在规划中，当前没有连接或安装入口。</Text>
    </VStack></Card>
  </VStack>;
}
