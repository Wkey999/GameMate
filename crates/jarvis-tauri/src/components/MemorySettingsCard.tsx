import { Button, Card, Dialog, DialogHeader, Divider, Heading, HStack, Selector, Switch, Text, TextInput, Token, VStack } from '@astryxdesign/core';
import { useEffect, useRef, useState } from 'react';
import { dispatchCoreCommand, manageMemories } from '../services/coreBridge';
import type { MemoryCommand, MemoryItem, MemoryKind, SnapshotStatus } from '../types/protocol';

import GameContinuityPanel, { type GameContinuityPanelProps } from './GameContinuityPanel';

function Continuity({ status }: {status: SnapshotStatus}) {
  const game = typeof status.game_status === 'object' && 'attached' in status.game_status ? status.game_status.attached : undefined;
  const id = game?.game_id;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [report, setReport] = useState('');
  const [note, setNote] = useState(status.continuity);
  const newest = useRef(status.continuity?.revision ?? 0);
  useEffect(() => {
    const incoming = status.continuity;
    if (incoming && incoming.revision < newest.current) return;
    newest.current = incoming?.revision ?? 0;
    setNote(incoming);
    if (!incoming) setReport('');
  }, [status.continuity]);
  const current = note?.game_id === id ? note : undefined;
  const act: GameContinuityPanelProps['onAction'] = async (action, payload) => {
    if (!id || busy) return;
    setBusy(true);
    setError('');
    setReport('');
    try {
      const next = await dispatchCoreCommand({cmd:'continuity', payload:{revision:current?.revision ?? 0, game_id:id, action, ...payload}});
      if (next.continuity?.game_id !== id) throw new Error('game_changed');
      if (next.continuity.revision < newest.current) return;
      newest.current = next.continuity.revision;
      setNote(next.continuity);
      setReport(next.continuity.diagnostic ?? '');
    } catch (e) {
      setError(String(e).includes('memory_filtered') ? '请移除敏感信息，每项最多 240 字。' : '未完成，请检查桌面端的游戏连接和本机记忆库后重试。');
    } finally { setBusy(false); }
  };
  return <>
    <GameContinuityPanel gameLabel={game?.display_name ?? ''} progress={current?.progress} goal={current?.goal}
      source={current?.source} updatedAt={current?.updated_ms ? new Date(current.updated_ms).toLocaleString() : undefined}
      muted={current?.muted ?? false} busy={busy} error={error} onAction={act} />
    <Text size="sm" role="status">{report || '续玩记录仅在本机使用。可说「记住进度 到达王城」「目标改为 探索下水道」「上次玩到哪了」「我接下来该干嘛」「完成目标」「忘掉游戏进度」或「诊断本地工具」。结果显示在主界面。'}</Text>
  </>;
}

const kinds = [
  { value: 'profile', label: '个人偏好' },
  { value: 'fact', label: '个人事实' },
  { value: 'event', label: '个人事件' },
];
const sources = { auto: '自动提取', manual: '手动维护', migration: '旧偏好迁入' };

export function MemorySettingsCard({ status, onAutoChange }: {
  status: SnapshotStatus;
  onAutoChange: (enabled: boolean) => Promise<boolean>;
}) {
  const [items, setItems] = useState<MemoryItem[]>(status.memories ?? []);
  const [reminders, setReminders] = useState(status.pending_reminders ?? []);
  useEffect(() => { setReminders(status.pending_reminders ?? []); }, [status.pending_reminders]);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const [notice, setNotice] = useState('');
  const [text, setText] = useState('');
  const [kind, setKind] = useState<MemoryKind>('profile');
  const [editing, setEditing] = useState<string | null>(null);
  const [editText, setEditText] = useState('');
  const [editKind, setEditKind] = useState<MemoryKind>('profile');
  const [confirmPurge, setConfirmPurge] = useState(false);
  const mounted = useRef(true);

  useEffect(() => { setItems(status.memories ?? []); }, [status.memories]);
  useEffect(() => {
    mounted.current = true;
    void run({ cmd: 'list_memories' });
    return () => { mounted.current = false; };
    // Load once; event/snapshot updates keep the rows current.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function run(cmd: MemoryCommand | { cmd: 'cancel_reminder'; payload: string }): Promise<boolean> {
    if (inFlight.current) return false;
    inFlight.current = true;
    setBusy(true); setNotice('');
    try {
      const next = cmd.cmd === 'cancel_reminder' ? await dispatchCoreCommand(cmd) : await manageMemories(cmd);
      if (mounted.current) {
        setReminders(next.pending_reminders ?? []);
        if (cmd.cmd !== 'cancel_reminder') { setItems(next.memories ?? []); setLoaded(true); }
      }
      return true;
    } catch (error) {
      const code = String(error);
      if (mounted.current) setNotice(code.includes('memory_desktop_required')
        ? '请在桌面版管理本机记忆。'
        : code.includes('memory_filtered') ? '未保存：请填写 5–100 字，并移除敏感个人资料和凭证。'
        : '记忆操作未完成，请重试。输入已保留。');
      return false;
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  async function toggle(enabled: boolean) {
    if (inFlight.current) return;
    inFlight.current = true; setBusy(true); setNotice('');
    try {
      if (!await onAutoChange(enabled)) setNotice('未能保存自动提取设置，请重试。');
    } catch { setNotice('未能保存自动提取设置，请重试。'); }
    finally { inFlight.current = false; if (mounted.current) setBusy(false); }
  }

  return <Card padding={3}>
    <VStack gap={3}>
      <Continuity key={JSON.stringify(status.game_status)} status={status} />
      <HStack justify="between" align="center" wrap="wrap" gap={2}>
        <Heading level={5}>记忆与个人化</Heading>
        <Button label="刷新记忆" size="sm" isDisabled={busy} onClick={() => void run({ cmd: 'list_memories' })} />
      </HStack>
      <Switch label="自动提取长期记忆" value={status.advanced_settings.auto_memory_enabled ?? true}
        description="仅提取明确的记住请求和稳定个人偏好；可说「别记」或「忘了刚才那条」撤销最近一条自动记忆。"
        isDisabled={busy} onChange={(enabled) => void toggle(enabled)} />
      {notice && <Text color="accent" size="sm">{notice}</Text>}
      {reminders.length > 0 && <VStack gap={2}>
        <Heading level={6}>待提醒事项（本地时间）</Heading>
        {reminders.map((item) => <HStack key={item.id} gap={2} justify="between" align="center" wrap="wrap">
          <VStack gap={1}>
            <Text type="supporting" size="sm">{new Date(item.due_at_ms).toLocaleString()}</Text>
            <Text size="sm" wordBreak="break-word">{item.text}</Text>
          </VStack>
          <Button label="取消提醒" size="sm" variant="secondary" isDisabled={busy}
            onClick={() => void run({ cmd: 'cancel_reminder', payload: item.id })} />
        </HStack>)}
        <Divider />
      </VStack>}
      {!loaded && <Text type="supporting" size="sm">{busy ? '正在加载记忆…' : '记忆尚未加载，请刷新重试。'}</Text>}
      {loaded && items.length === 0 && <Text type="supporting" size="sm">还没有长期记忆。</Text>}
      {items.map((item) => <VStack key={item.id} gap={2}>
        <Divider />
        <HStack gap={2} wrap="wrap">
          <Token label={sources[item.source]} size="sm" />
          <Token label={kinds.find((option) => option.value === item.kind)?.label ?? item.kind} size="sm" />
        </HStack>
        {editing === item.id ? <VStack gap={2}>
          <TextInput label="编辑记忆" value={editText} onChange={setEditText} isDisabled={busy} width="100%" />
          <Selector label="记忆类别" value={editKind} options={kinds} isDisabled={busy}
            onChange={(value) => setEditKind(value as MemoryKind)} />
          <HStack gap={2}>
            <Button label="保存修改" size="sm" isDisabled={busy || !editText.trim()}
              onClick={() => void (async () => {
                if (await run({ cmd: 'update_memory', payload: { id: item.id, text: editText, kind: editKind } })) setEditing(null);
              })()} />
            <Button label="取消编辑" size="sm" variant="secondary" isDisabled={busy} onClick={() => setEditing(null)} />
          </HStack>
        </VStack> : <HStack gap={2} justify="between" align="center" wrap="wrap">
          <Text size="sm" wordBreak="break-word">{item.text}</Text>
          <HStack gap={2}>
            <Button label="编辑" size="sm" variant="secondary" isDisabled={busy} onClick={() => {
              setEditing(item.id); setEditText(item.text); setEditKind(item.kind);
            }} />
            <Button label="删除" size="sm" variant="secondary" isDisabled={busy}
              onClick={() => void run({ cmd: 'delete_memory', payload: { id: item.id } })} />
          </HStack>
        </HStack>}
      </VStack>)}
      <Divider />
      <TextInput label="手动新增记忆" value={text} onChange={setText} isDisabled={busy}
        placeholder="比如：回复尽量先给结论" width="100%" />
      <Selector label="新增类别" value={kind} options={kinds} isDisabled={busy}
        onChange={(value) => setKind(value as MemoryKind)} />
      <Button label="新增记忆" size="sm" isDisabled={busy || !loaded || !text.trim()}
        onClick={() => void (async () => {
          if (await run({ cmd: 'add_memory', payload: { text, kind } })) setText('');
        })()} />
      <Text type="supporting" size="sm">每条 5–100 字。记忆保存在本机；使用云端模型时，相关记忆会随本轮请求发送。不要填写敏感个人资料或凭证。</Text>
      <Button label="清空全部记忆" size="sm" variant="secondary" isDisabled={busy || !loaded}
        onClick={() => setConfirmPurge(true)} />
      <Dialog isOpen={confirmPurge} onOpenChange={(open) => { if (!busy) setConfirmPurge(open); }} purpose="required">
        <VStack gap={3}>
          <DialogHeader title="清空全部记忆？" />
          <Text>将删除所有提醒、长期记忆及其关联，并清除旧偏好。对话存档和其他设置会保留。</Text>
          {notice && <Text color="accent" size="sm">{notice}</Text>}
          <HStack gap={2} justify="end">
            <Button label="取消" variant="secondary" isDisabled={busy} onClick={() => setConfirmPurge(false)} />
            <Button label="确认清空" isLoading={busy} isDisabled={busy} onClick={() => void (async () => {
              if (await run({ cmd: 'purge_memories' })) { setConfirmPurge(false); setEditing(null); setNotice('已清空全部记忆。'); }
            })()} />
          </HStack>
        </VStack>
      </Dialog>
    </VStack>
  </Card>;
}
