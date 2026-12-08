import { Button, Card, Collapsible, Heading, HStack, Selector, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { AGENT_NAMES, AGENT_TASK_LABELS, DEFAULT_EXTERNAL_AGENTS, isAgentTaskActive } from '../types/agents';
import type { Agent, AgentCommand, ExternalAgentsConfig } from '../types/agents';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

export function ExternalAgentsCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onCommand: (command: AgentCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_EXTERNAL_AGENTS, ...status.advanced_settings.external_agents };
  const [model, setModel] = useState(config.codebuddy_model);
  const [doubaoModel, setDoubaoModel] = useState(config.doubao_model ?? '');
  const [target, setTarget] = useState(config.orca_default_target);
  const [task, setTask] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => setModel(config.codebuddy_model), [config.codebuddy_model]);
  useEffect(() => setDoubaoModel(config.doubao_model ?? ''), [config.doubao_model]);
  useEffect(() => setTarget(config.orca_default_target), [config.orca_default_target]);
  useEffect(() => { void onCommand({ cmd: 'detect_external_agents' }); }, []);
  const save = async (patch: Partial<ExternalAgentsConfig>) => {
    setBusy(true); setNotice('');
    try {
      const ok = await onSaveSettings({ ...status.advanced_settings, external_agents: { ...config, ...patch } }, null, null, null);
      setNotice(ok ? '联动设置已保存。' : '保存失败，请检查配置后重试。');
    } finally { setBusy(false); }
  };
  const act = async (command: AgentCommand) => {
    setBusy(true); setNotice('');
    try { setNotice(await onCommand(command) ? '操作已处理。' : '操作失败，请查看错误提示。'); }
    finally { setBusy(false); }
  };
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>外部 AI 帮手</Heading>
    <Text type="supporting">查资料、理思路，也可以派个任务。权限由你选，结果在系统动态里看。</Text>
    <Switch label="启用外部 Agent 联动" value={config.enabled} isDisabled={busy} onChange={(enabled) => void save({ enabled })} />
    <Selector label="帮手权限" value={config.permission_mode ?? 'read_only'} isDisabled={busy}
      options={[{ value: 'read_only', label: '只读看看' }, { value: 'guided_write', label: '允许动手' }]}
      onChange={value => { if (value) void save({ permission_mode: value as ExternalAgentsConfig['permission_mode'] }); }} />
    <Text type="supporting" size="sm">只读看看：CodeBuddy 和 Antigravity 使用计划模式，Codex 使用只读沙箱。允许动手：每次派发都先确认，再允许对应工具修改工作区。豆包 CLI、Orca、Goose、OpenCode、OpenClaw 始终先确认，实际运行权限仍由对应外部工具配置决定；不会为工具内部的每个动作重复弹窗。</Text>
    <VStack gap={1}>
      {(status.agent_detections ?? []).map(item => <Text key={item.agent} size="sm">{AGENT_NAMES[item.agent]} · {item.available ? '已找到' : '没装这个'}</Text>)}
    </VStack>
    <Collapsible trigger="首选、模型与检测" defaultIsOpen={false}><VStack gap={2}>
    <HStack gap={2} wrap="wrap" justify="between">
      <Text size="sm">本机工具检测</Text>
      <Button label="重新检测 Agent" size="sm" isDisabled={busy} onClick={() => void act({ cmd: 'detect_external_agents' })} />
    </HStack>
    <VStack gap={1}>
      {(Object.keys(AGENT_NAMES) as Agent[]).map((agent) => {
        const detected = status.agent_detections?.find((item) => item.agent === agent);
        return <HStack key={agent} justify="between" gap={2}>
          <Text size="sm">{AGENT_NAMES[agent]}</Text>
          <Text size="sm" type="supporting">{detected ? detected.available ? '已找到' : '没装这个' : '尚未检测'}</Text>
        </HStack>;
      })}
    </VStack>
    <Selector label="首选 Agent" value={config.preferred_agent} isDisabled={busy}
      options={Object.entries(AGENT_NAMES).map(([value, label]) => ({ value, label }))}
      onChange={(value) => { if (value) void save({ preferred_agent: value as Agent }); }} />
    <TextInput label="CodeBuddy 模型" value={model} onChange={setModel} />
    <TextInput label="豆包模型（留空默认）" value={doubaoModel} onChange={setDoubaoModel} />
    <TextInput label="Orca 默认机器人" value={target} onChange={setTarget} />
    <Button label="保存 Agent 配置" isDisabled={busy} onClick={() => void save({ codebuddy_model: model, doubao_model: doubaoModel.trim(), orca_default_target: target })} />
    </VStack></Collapsible>
    <TextInput label="派个任务" value={task} onChange={setTask} />
    <Button label="派给帮手" isDisabled={busy || !config.enabled || !task.trim()}
      onClick={() => void act({ cmd: 'dispatch_external_agent', payload: { agent: config.preferred_agent, task } })} />
    {notice && <Text size="sm" role="status">{notice}</Text>}
    <Heading level={5}>最近任务</Heading>
    {!(status.agent_tasks?.length) && <Text type="supporting" size="sm">暂无外部 Agent 任务。</Text>}
    <VStack gap={2}>
      {status.agent_tasks?.slice(0, 3).map((item) => <HStack key={item.id} gap={2} justify="between" align="start">
        <VStack gap={0.5}>
          <Text size="sm">{AGENT_NAMES[item.agent]} · {item.state === 'expired' ? (item.error === 'agent_execution_timeout' ? '执行超时' : '审批已过期') : AGENT_TASK_LABELS[item.state]}</Text>
          <Text size="sm" type="supporting" wordBreak="break-word">{item.task_preview}</Text>
          {item.output_path && <Text size="sm" type="supporting" wordBreak="break-word">已保存：{item.output_path}</Text>}
          {item.summary && <Text size="sm" type="supporting" wordBreak="break-word">{item.summary}</Text>}
          {item.error && !item.summary && <Text size="sm" type="supporting">执行失败，可检查本机工具后重新提交。</Text>}
        </VStack>
        {isAgentTaskActive(item) && <Button label="取消任务" size="sm" isDisabled={busy}
          onClick={() => void act({ cmd: 'cancel_agent_task', payload: { task_id: item.id } })} />}
      </HStack>)}
    </VStack>
  </VStack></Card>;
}
