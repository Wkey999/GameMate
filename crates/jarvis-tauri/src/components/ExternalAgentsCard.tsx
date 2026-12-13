import { Button, Card, Collapsible, Heading, HStack, Selector, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { AGENT_NAMES, AGENT_TASK_LABELS, DEFAULT_EXTERNAL_AGENTS, isAgentTaskActive } from '../types/agents';
import type { Agent, AgentCommand, ExternalAgentsConfig } from '../types/agents';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

const DOUBAO_MODEL_PRESETS = [
  { value: '__default__', label: '账号默认（跟随 doubao 默认模型）' },
  { value: '9', label: 'Auto（智能路由）' },
  { value: 'person-deepseek-v4-1-flash-261017', label: 'DeepSeek V4.1 Flash' },
  { value: '4', label: 'Doubao 2.1 Turbo' },
  { value: 'seed-lite-7b', label: '豆包 2.1 Lite' },
  { value: 'person-glm-5-4', label: 'GLM 5.4' },
  { value: 'person-qwen4-max', label: 'Qwen 4 Max' },
  { value: 'person-kimi-k3-1-pro-261111', label: 'Kimi K3.1 Pro' },
  { value: 'person-deepseek-v4-pro-ga-260813', label: 'DeepSeek V4 Pro' },
  { value: 'person-minimax-m4', label: 'MiniMax M4' },
  { value: '__custom__', label: '自定义模型 ID…' },
];

const CODEBUDDY_MODEL_PRESETS = [
  { value: 'hy4flash-free', label: '混元 4 Flash 免费（默认）' },
  { value: 'hy4flash', label: '混元 4 Flash' },
  { value: 'hy4std', label: '混元 4 标准版' },
  { value: 'deepseek-v4.1-flash', label: 'DeepSeek V4.1 Flash' },
  { value: 'deepseek-v4-pro', label: 'DeepSeek V4 Pro' },
  { value: 'glm-5.4', label: 'GLM 5.4' },
  { value: 'glm-5.3', label: 'GLM 5.3' },
  { value: 'glm-5.3-flash', label: 'GLM 5.3 Flash' },
  { value: 'minimax-m4', label: 'MiniMax M4' },
  { value: 'minimax-m3.1-flash', label: 'MiniMax M3.1 Flash' },
  { value: 'kimi-k3.1-pro', label: 'Kimi K3.1 Pro' },
  { value: 'step-5', label: 'Step 5' },
  { value: 'mimo-v2.6-pro', label: 'MiMo V2.6 Pro' },
  { value: '__custom__', label: '自定义模型 ID…' },
];

export function ExternalAgentsCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onCommand: (command: AgentCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_EXTERNAL_AGENTS, ...status.advanced_settings.external_agents };
  const [model, setModel] = useState(config.codebuddy_model);
  const [customCodebuddy, setCustomCodebuddy] = useState(false);
  const [doubaoModel, setDoubaoModel] = useState(config.doubao_model ?? '');
  const [customDoubao, setCustomDoubao] = useState(false);
  const [target, setTarget] = useState(config.orca_default_target);
  const [task, setTask] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    setModel(config.codebuddy_model);
    setCustomCodebuddy(!CODEBUDDY_MODEL_PRESETS.some((p) => p.value !== '__custom__' && p.value === config.codebuddy_model));
  }, [config.codebuddy_model]);
  useEffect(() => {
    const next = config.doubao_model ?? '';
    setDoubaoModel(next);
    setCustomDoubao(next !== '' && !DOUBAO_MODEL_PRESETS.some((p) => p.value !== '__custom__' && p.value === next));
  }, [config.doubao_model]);
  useEffect(() => setTarget(config.orca_default_target), [config.orca_default_target]);
  useEffect(() => { void onCommand({ cmd: 'detect_external_agents' }); }, []);
  const save = async (patch: Partial<ExternalAgentsConfig>) => {
    setBusy(true); setNotice('');
    try {
      const ok = await onSaveSettings({ ...status.advanced_settings, external_agents: { ...config, ...patch } }, null, null, null);
      setNotice(ok ? '联动设置已保存。' : '保存失败，请检查配置后重试。');
      return ok;
    } catch {
      setNotice('保存失败，请检查配置后重试。');
      return false;
    } finally { setBusy(false); }
  };
  const act = async (command: AgentCommand) => {
    setBusy(true); setNotice('');
    try { setNotice(await onCommand(command) ? '操作已处理。' : '操作失败，请查看错误提示。'); }
    finally { setBusy(false); }
  };
  const detections = status.agent_detections;
  const builtins = (Object.keys(AGENT_NAMES) as Agent[]).filter(agent => agent !== 'custom');
  const totalAgents = builtins.length;
  const [cliId, setCliId] = useState('');
  const [cliName, setCliName] = useState('');
  const [cliPath, setCliPath] = useState('');
  const [cliArgs, setCliArgs] = useState('["{task}"]');
  const addCli = async () => {
    try {
      const args: unknown = JSON.parse(cliArgs);
      if (!Array.isArray(args) || !args.every(arg => typeof arg === 'string')
        || args.filter(arg => arg === '{task}').length !== 1) throw new Error();
      const saved = await save({ custom_agents: [...config.custom_agents, {
        id: cliId.trim(), display_name: cliName.trim(), executable: cliPath.trim(), args_template: args,
      }] });
      if (saved) {
        setCliId('');
        setCliName('');
        setCliPath('');
        setCliArgs('["{task}"]');
      }
    } catch { setNotice('参数必须是字符串数组，且包含一个独立的 {task}。'); }
  };
  const readyAgents = (detections ?? []).filter((d) => d.available);
  const summaryLine = !detections?.length
    ? '正在检测本机帮手…'
    : readyAgents.length > 0
      ? `本机已就绪（${readyAgents.length}/${totalAgents}）：${readyAgents.map((d) => AGENT_NAMES[d.agent]).join('、')}`
      : `本机暂未检测到外部帮手（0/${totalAgents}）`;
  const savedDoubao = config.doubao_model ?? '';
  const isPresetDoubao = savedDoubao === '' || DOUBAO_MODEL_PRESETS.some((p) => p.value !== '__custom__' && p.value === savedDoubao);
  const doubaoSelectorValue = customDoubao || !isPresetDoubao ? '__custom__' : savedDoubao === '' ? '__default__' : savedDoubao;
  const isPresetCodebuddy = CODEBUDDY_MODEL_PRESETS.some((p) => p.value !== '__custom__' && p.value === config.codebuddy_model);
  const codebuddySelectorValue = customCodebuddy || !isPresetCodebuddy ? '__custom__' : config.codebuddy_model;

  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>外部 AI 帮手</Heading>
    <Text type="supporting">查资料、写文档或派发任务，权限由你控制，结果在系统动态里查看。</Text>
    <Switch label="启用外部 Agent 联动" value={config.enabled} isDisabled={busy} onChange={(enabled) => void save({ enabled })} />
    <Selector label="帮手权限" value={config.permission_mode ?? 'read_only'} isDisabled={busy}
      options={[{ value: 'read_only', label: '只读看看' }, { value: 'guided_write', label: '允许动手' }]}
      onChange={value => { if (value) void save({ permission_mode: value as ExternalAgentsConfig['permission_mode'] }); }} />
    <Text type="supporting" size="sm">只读看看仅做查询与分析；允许动手或使用 豆包 CLI、Orca、Goose、OpenCode、OpenClaw 时，每次派发都会先弹出确认。</Text>
    <HStack justify="between" align="center" gap={2} wrap="wrap">
      <Text size="sm" type="supporting" wordBreak="break-word">{summaryLine}</Text>
      <Button label="重新检测" size="sm" isDisabled={busy} onClick={() => void act({ cmd: 'detect_external_agents' })} />
    </HStack>
    <Selector label="首选帮手" value={config.preferred_agent} isDisabled={busy}
      options={builtins.map((agent) => {
        const found = detections?.find((item) => item.agent === agent)?.available;
        const suffix = found === undefined ? '' : found ? '（已找到）' : '（未安装）';
        return { value: agent, label: `${AGENT_NAMES[agent]}${suffix}` };
      })}
      onChange={(value) => { if (value) void save({ preferred_agent: value as Agent }); }} />
    {config.preferred_agent === 'doubao' ? (
      <VStack gap={2}>
        <Selector label="当前豆包模型" value={doubaoSelectorValue} isDisabled={busy}
          options={DOUBAO_MODEL_PRESETS}
          onChange={(value) => {
            if (value === undefined) return;
            if (value === '__custom__') {
              setCustomDoubao(true);
            } else {
              const nextModel = value === '__default__' ? '' : value;
              setCustomDoubao(false);
              setDoubaoModel(nextModel);
              void save({ doubao_model: nextModel });
            }
          }} />
        {doubaoSelectorValue === '__custom__' && (
          <HStack gap={2} align="end">
            <TextInput label="自定义豆包模型 ID" value={doubaoModel} onChange={setDoubaoModel} />
            <Button label="保存模型" size="sm" isDisabled={busy} onClick={() => void save({ doubao_model: doubaoModel.trim() })} />
          </HStack>
        )}
      </VStack>
    ) : config.preferred_agent === 'codebuddy' ? (
      <VStack gap={2}>
        <Selector label="当前 CodeBuddy 模型" value={codebuddySelectorValue} isDisabled={busy}
          options={CODEBUDDY_MODEL_PRESETS}
          onChange={(value) => {
            if (value === undefined) return;
            if (value === '__custom__') {
              setCustomCodebuddy(true);
            } else {
              setCustomCodebuddy(false);
              setModel(value);
              void save({ codebuddy_model: value });
            }
          }} />
        {codebuddySelectorValue === '__custom__' && (
          <HStack gap={2} align="end">
            <TextInput label="自定义 CodeBuddy 模型 ID" value={model} onChange={setModel} />
            <Button label="保存模型" size="sm" isDisabled={busy} onClick={() => void save({ codebuddy_model: model.trim() })} />
          </HStack>
        )}
      </VStack>
    ) : config.preferred_agent === 'orca' ? (
      <HStack gap={2} align="end">
        <TextInput label="Orca 默认机器人" value={target} onChange={setTarget} />
        <Button label="保存目标" size="sm" isDisabled={busy} onClick={() => void save({ orca_default_target: target.trim() })} />
      </HStack>
    ) : (
      <Text size="sm" type="supporting">当前模型：跟随 {AGENT_NAMES[config.preferred_agent]} 本机登录配置</Text>
    )}
    <Collapsible trigger="自定义 CLI · 每次均需审批" defaultIsOpen={false}>
      <VStack gap={2}>
        <Text size="sm" type="supporting">仅添加可信的本地程序。任务作为一个参数传入，执行前请核对完整路径和参数。</Text>
        {config.custom_agents.map(cli => <VStack key={cli.id} gap={1}>
          <Text size="sm">{cli.display_name} · {cli.id}</Text>
          <Text size="sm" type="supporting">{cli.executable} {JSON.stringify(cli.args_template)}</Text>
          <Button label={'移除 ' + cli.display_name} size="sm" isDisabled={busy}
            onClick={() => void save({ custom_agents: config.custom_agents.filter(c => c.id !== cli.id) })} />
        </VStack>)}
        <TextInput label="唯一 ID（小写字母、数字、横线或下划线）" value={cliId} onChange={setCliId} />
        <TextInput label="调用名称" value={cliName} onChange={setCliName} />
        <TextInput label="本地 EXE 完整路径" value={cliPath} onChange={setCliPath} />
        <TextInput label="固定参数（JSON 数组）" value={cliArgs} onChange={setCliArgs} />
        <Button label="添加 CLI" size="sm" isDisabled={busy || !cliName.trim() || !cliPath.trim() || !cliId.trim()} onClick={addCli} />
      </VStack>
    </Collapsible>
    <Collapsible trigger="全部工具状态与高级配置" defaultIsOpen={false}><VStack gap={2}>
      <VStack gap={1}>
        {builtins.map((agent) => {
          const detected = detections?.find((item) => item.agent === agent);
          return <HStack key={agent} justify="between" gap={2}>
            <Text size="sm">{AGENT_NAMES[agent]}</Text>
            <Text size="sm" type="supporting">{detected ? detected.available ? '已找到' : '没装这个' : '尚未检测'}</Text>
          </HStack>;
        })}
      </VStack>
      <TextInput label="CodeBuddy 模型" value={model} onChange={setModel} />
      <TextInput label="豆包自定义模型 ID" value={doubaoModel} onChange={setDoubaoModel} />
      <TextInput label="Orca 默认机器人" value={target} onChange={setTarget} />
      <Button label="保存全部配置" isDisabled={busy} onClick={() => void save({ codebuddy_model: model.trim(), doubao_model: doubaoModel.trim(), orca_default_target: target.trim() })} />
    </VStack></Collapsible>
    <Collapsible trigger="手动测试派发" defaultIsOpen={false}><VStack gap={2}>
      <TextInput label="派个任务" value={task} onChange={setTask} />
      <Button label="派给帮手" isDisabled={busy || !config.enabled || !task.trim()}
        onClick={() => void act({ cmd: 'dispatch_external_agent', payload: { agent: config.preferred_agent, task } })} />
    </VStack></Collapsible>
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
