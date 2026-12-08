import { useEffect, useMemo, useState } from 'react';
import { Button, Text, VStack } from '@astryxdesign/core';
import { copyActivityContent, getAgentTaskOutput, openAgentSavedFile, saveAgentTaskToDesktop } from '../services/coreBridge';
import type { AgentTask } from '../types/agents';
import type { SystemActivityItem } from '../types/protocol';

const names = { media: '听歌', agent: '帮手', mcp: '外挂', desktop: '桌面', extension: '扩展' };
type Results = Map<string, Promise<string | null>>;

function ActivityRow({ item, completed, results, onPermissions }: { item: SystemActivityItem; completed: boolean; results: Results; onPermissions: () => void }) {
  const [output, setOutput] = useState<string | null>(null);
  const [loadError, setLoadError] = useState('');
  const [actionMessage, setActionMessage] = useState('');
  const [savedPath, setSavedPath] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let current = true;
    setOutput(null); setLoadError(''); setActionMessage(''); setSavedPath(null);
    if (item.kind === 'agent' && item.task_id && completed) {
      const id = item.task_id;
      let pending = results.get(id);
      if (!pending) { pending = getAgentTaskOutput(id); results.set(id, pending); }
      pending.then(text => { if (current) setOutput(text?.trim() ? text : null); })
        .catch(() => { if (current) setLoadError('无法读取帮手结果，请重试。'); results.delete(id); });
    }
    return () => { current = false; };
  }, [item.kind, item.task_id, completed, results, attempt]);
  const text = (completed ? output : null) ?? item.detail ?? '';
  const outputPath = savedPath ?? item.output_path;
  const filename = outputPath?.split(/[\\/]/).pop();
  return <VStack gap={1}>
    <Text type="supporting" size="sm">{new Date(item.timestamp_ms).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false })} · {names[item.kind]}</Text>
    <Text wordBreak="break-word">{item.summary}</Text>
    {text && <Text display="block" style={{ whiteSpace: 'pre-wrap', maxHeight: '18rem', overflowY: 'auto', flexShrink: 0 }} wordBreak="break-word">{text}</Text>}
    {loadError && <><Text type="supporting">{loadError}</Text><Button label="重试读取" size="sm" onClick={() => setAttempt(value => value + 1)} /></>}
    {text && <Button label="复制内容" size="sm" clickAction={async () => {
      setActionMessage('');
      try { await copyActivityContent(text); setActionMessage('已复制'); }
      catch { setActionMessage('复制失败，请重试。'); }
    }} />}
    {text && item.kind === 'agent' && item.task_id && !outputPath && <Button label="保存到桌面" size="sm" clickAction={async () => {
      setActionMessage('');
      try {
        const path = await saveAgentTaskToDesktop(item.task_id!);
        setSavedPath(path);
        setActionMessage(`已保存到桌面：${path.split(/[\\/]/).pop()}`);
      } catch (error) { setActionMessage(typeof error === 'string' ? error : error instanceof Error ? error.message : '保存到桌面失败，请重试。'); }
    }} />}
    {outputPath && item.task_id && <>
      <Text weight="medium" wordBreak="break-word">{filename}</Text>
      <Text type="supporting" wordBreak="break-all">{outputPath}</Text>
      <Button label="打开文件" size="sm" clickAction={async () => {
        setActionMessage('');
        try { await openAgentSavedFile(item.task_id!); }
        catch (error) { setActionMessage(typeof error === 'string' ? error : error instanceof Error ? error.message : '无法打开文件，请重试。'); }
      }} />
    </>}
    {actionMessage && <Text type="supporting">{actionMessage}</Text>}
    {item.action_hint === 'open_agent_permissions' && <Button label="去改权限" size="sm" onClick={onPermissions} />}
  </VStack>;
}

export function SystemActivities({ items, tasks = [], sessionKey = '', onPermissions }: { items: SystemActivityItem[]; tasks?: AgentTask[]; sessionKey?: string | number; onPermissions: () => void }) {
  // Reset promises on session changes; rows ignore late responses after removal/state changes.
  const results = useMemo<Results>(() => new Map(), [sessionKey]);
  useEffect(() => {
    const visible = new Set(items.map(item => item.task_id));
    for (const id of results.keys()) if (!visible.has(id)) results.delete(id);
  }, [items, results]);
  return <VStack gap={3} style={{ flex: 1, minHeight: 0, overflowY: 'auto' }}>
    <Text type="supporting">这里只记录，不会插话打断聊天。</Text>
    {!items.length && <Text type="supporting">还没有系统动态。</Text>}
    {items.map(item => {
      const task = tasks.find(task => task.id === item.task_id);
      const completed = task ? ['succeeded', 'failed'].includes(task.state) : /-(Succeeded|Failed|succeeded|failed)$/.test(item.id);
      // A task may have several history rows; only its terminal receipt receives output.
      const terminalReceipt = /-(Succeeded|Failed|succeeded|failed)$/.test(item.id);
      return <ActivityRow key={`${sessionKey}:${item.id}`} item={item} completed={completed && terminalReceipt} results={results} onPermissions={onPermissions} />;
    })}
  </VStack>;
}
