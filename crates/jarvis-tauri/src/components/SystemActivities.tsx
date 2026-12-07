import { Button, Collapsible, Text, VStack } from '@astryxdesign/core';
import type { SystemActivityItem } from '../types/protocol';

const names = { media: '听歌', agent: '帮手', mcp: '外挂', desktop: '桌面', extension: '扩展' };
export function SystemActivities({ items, onPermissions }: { items: SystemActivityItem[]; onPermissions: () => void }) {
  return <VStack gap={3} style={{ flex: 1, minHeight: 0, overflowY: 'auto' }}>
    <Text type="supporting">这里只记录，不会插话打断聊天。</Text>
    {!items.length && <Text type="supporting">还没有系统动态。</Text>}
    {items.map(item => <VStack key={item.id} gap={1}>
      <Text type="supporting" size="sm">{new Date(item.timestamp_ms).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false })} · {names[item.kind]}</Text>
      <Text wordBreak="break-word">{item.summary}</Text>
      {item.detail && <Collapsible trigger="详情" defaultIsOpen={false}><Text style={{ whiteSpace: 'pre-wrap' }} wordBreak="break-word">{item.detail}</Text></Collapsible>}
      {item.action_hint === 'open_agent_permissions' && <Button label="去改权限" size="sm" onClick={onPermissions} />}
    </VStack>)}
  </VStack>;
}
