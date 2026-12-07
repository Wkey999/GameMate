import { Button, Card, Heading, HStack, Selector, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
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
  const [target, setTarget] = useState(config.orca_default_target);
  const [task, setTask] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => setModel(config.codebuddy_model), [config.codebuddy_model]);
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
    <Heading level={4}>外部 Agent 联动</Heading>
    <Text type="supporting" size="sm">点名让 Agent 查、搜或检查，交给后台后可继续对话。Orca、Goose、OpenCode、OpenClaw 委派和桌面导出须先确认；战斗中完成的结果会等脱战再播报。</Text>
    <Switch label="启用外部 Agent 联动" value={config.enabled} isDisabled={busy} onChange={(enabled) => void save({ enabled })} />
    <HStack gap={2} wrap="wrap" justify="between">
      <Text size="sm">本机工具检测</Text>
      <Button label="重新检测 Agent" size="sm" isDisabled={busy} onClick={() => void act({ cmd: 'detect_external_agents' })} />
    </HStack>
    <VStack gap={1}>
      {(Object.keys(AGENT_NAMES) as Agent[]).map((agent) => {
        const detected = status.agent_detections?.find((item) => item.agent === agent);
        return <HStack key={agent} justify="between" gap={2}>
          <Text size="sm">{AGENT_NAMES[agent]}</Text>
          <Text size="sm" type="supporting">{detected ? detected.available ? '已找到' : '未找到可用入口' : '尚未检测'}</Text>
        </HStack>;
      })}
    </VStack>
    <Selector label="首选 Agent" value={config.preferred_agent} isDisabled={busy}
      options={Object.entries(AGENT_NAMES).map(([value, label]) => ({ value, label }))}
      onChange={(value) => { if (value) void save({ preferred_agent: value as Agent }); }} />
    <TextInput label="CodeBuddy 模型" value={model} onChange={setModel} />
    <TextInput label="Orca 默认机器人" value={target} onChange={setTarget} />
    <Button label="保存 Agent 配置" isDisabled={busy} onClick={() => void save({ codebuddy_model: model, orca_default_target: target })} />
    <TextInput label="交给首选 Agent 的任务" value={task} onChange={setTask} />
    <Button label="提交后台任务" isDisabled={busy || !config.enabled || !task.trim()}
      onClick={() => void act({ cmd: 'dispatch_external_agent', payload: { agent: config.preferred_agent, task } })} />
    {notice && <Text size="sm" role="status">{notice}</Text>}
    <Heading level={5}>最近任务</Heading>
    {!(status.agent_tasks?.length) && <Text type="supporting" size="sm">暂无外部 Agent 任务。</Text>}
    <VStack gap={2}>
      {status.agent_tasks?.slice(0, 5).map((item) => <HStack key={item.id} gap={2} justify="between" align="start">
        <VStack gap={0.5}>
          <Text size="sm">{AGENT_NAMES[item.agent]} · {AGENT_TASK_LABELS[item.state]}</Text>
          <Text size="sm" type="supporting" wordBreak="break-word">{item.task_preview}</Text>
          {item.output_path && <Text size="sm" type="supporting" wordBreak="break-word">已保存：{item.output_path}</Text>}
          {item.summary && <Text size="sm" type="supporting" wordBreak="break-word">{item.summary}</Text>}
          {item.error && <Text size="sm" type="supporting">执行失败，可检查本机工具后重新提交。</Text>}
        </VStack>
        {isAgentTaskActive(item) && <Button label="取消任务" size="sm" isDisabled={busy}
          onClick={() => void act({ cmd: 'cancel_agent_task', payload: { task_id: item.id } })} />}
      </HStack>)}
    </VStack>
  </VStack></Card>;
}
