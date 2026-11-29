import {
  Badge,
  Button,
  Card,
  Divider,
  Grid,
  Heading,
  HStack,
  ProgressBar,
  SegmentedControl,
  SegmentedControlItem,
  Selector,
  Slider,
  Switch,
  Text,
  TextInput,
  VStack,
} from '@astryxdesign/core';
import type {
  AudioConfig,
  ListeningMode,
  PersonaConfig,
  SnapshotStatus,
  SpoilerPolicy,
} from '../types/protocol';

interface AudioPreferencesProps {
  status: SnapshotStatus;
  onAudioChange: (next: AudioConfig) => void;
  onPersonaChange: (next: PersonaConfig) => void;
  onTestEarcon: () => void;
  onInterruptSpeech: () => void;
  onTestDeathTease: () => void;
  onTestScreenCapture: () => void;
  onSyncSaveNow: () => void;
  onReloadKnowledge: () => void;
}

const PTT_HOTKEY_OPTIONS = [
  { value: 'F8', label: 'F8（默认 · 避开主流 3A 默认键位）' },
  { value: 'RightAlt', label: 'Right Alt（右 Alt）' },
  { value: 'CapsLock', label: 'CapsLock（大小写键）' },
  { value: 'Mouse5', label: 'Mouse 5（鼠标上侧键）' },
  { value: 'Mouse4', label: 'Mouse 4（鼠标下侧键）' },
  { value: 'None', label: '禁用按住说话热键' },
];

const STOP_HOTKEY_OPTIONS = [
  { value: 'F9', label: 'F9（默认 · 全局秒停语音）' },
  { value: 'F10', label: 'F10' },
  { value: 'Pause', label: 'Pause / Break' },
  { value: 'Mouse4', label: 'Mouse 4（鼠标下侧键）' },
  { value: 'None', label: '禁用打断热键' },
];

export function AudioPreferences({
  status,
  onAudioChange,
  onPersonaChange,
  onTestEarcon,
  onInterruptSpeech,
  onTestDeathTease,
  onTestScreenCapture,
  onSyncSaveNow,
  onReloadKnowledge,
}: AudioPreferencesProps) {
  const micPercent = Math.round(Math.min(100, Math.max(0, status.mic_level * 100)));
  const cpuSafe = status.cpu_percent_estimate <= 3.0 && status.vram_mb === 0;

  return (
    <Grid columns={{ minWidth: 340, max: 2, repeat: 'fit' }} gap={4}>
      {/* Left Card: Audio Gate, Mic & Ducking */}
      <Card padding={4}>
        <VStack gap={3}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={2} align="center">
              <Heading level={4}>听觉门控与游戏听感</Heading>
              {status.coop_voice_active && (
                <Badge variant="warning" label="开黑麦保护已触发" />
              )}
            </HStack>
            <HStack gap={1}>
              <Button
                variant="ghost"
                size="sm"
                label="测试 0.1s 提示音"
                onClick={onTestEarcon}
              />
              <Button
                variant="ghost"
                size="sm"
                label="紧急闭嘴"
                onClick={onInterruptSpeech}
              />
            </HStack>
          </HStack>

          <VStack gap={1.5}>
            <Text type="label">监听触发模式</Text>
            <SegmentedControl
              label="监听触发模式"
              layout="fill"
              value={status.audio_config.mode}
              onChange={(val) =>
                onAudioChange({
                  ...status.audio_config,
                  mode: val as ListeningMode,
                })
              }
            >
              <SegmentedControlItem value="auto_jarvis" label="全自动伴随" />
              <SegmentedControlItem value="wake_name_only" label="仅喊名唤醒" />
              <SegmentedControlItem value="push_to_talk" label="按键兜底" />
            </SegmentedControl>
          </VStack>

          <TextInput
            label="自定义唤醒称呼"
            value={status.audio_config.wake_name}
            placeholder="例如：游伴 / 贾维斯"
            description="单机可直问；检测到 Discord/KOOK/YY 激活时自动锁定必须带称呼才接话"
            width="100%"
            onChange={(val) =>
              onAudioChange({
                ...status.audio_config,
                wake_name: val,
              })
            }
          />

          <Grid columns={2} gap={2}>
            <Selector
              label="按住说话热键（PTT）"
              options={PTT_HOTKEY_OPTIONS}
              value={status.audio_config.ptt_hotkey || 'F8'}
              width="100%"
              onChange={(val) => {
                if (val) {
                  onAudioChange({
                    ...status.audio_config,
                    ptt_hotkey: val,
                  });
                }
              }}
            />
            <Selector
              label="全局闭嘴打断热键"
              options={STOP_HOTKEY_OPTIONS}
              value={status.audio_config.stop_hotkey || 'F9'}
              width="100%"
              onChange={(val) => {
                if (val) {
                  onAudioChange({
                    ...status.audio_config,
                    stop_hotkey: val,
                  });
                }
              }}
            />
          </Grid>

          <ProgressBar
            label="WASAPI 实时麦克风电平（建议佩戴耳机防回声）"
            value={micPercent}
            max={100}
            variant={status.running ? 'success' : 'neutral'}
            hasValueLabel
          />

          <Divider />

          <Switch
            label="多人开黑语音自动保护（Discord / KOOK / YY）"
            description="检测到开黑麦激活时，强制收紧为喊名字才应答，不误抢麦"
            value={status.audio_config.auto_protect_coop_voice}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...status.audio_config,
                auto_protect_coop_voice: checked,
              })
            }
          />

          <Switch
            label="说话自动压低游戏音量（Audio Ducking）"
            description="通过 Core Audio 按游戏 PID 临时压低背景音，播完立刻恢复"
            value={status.audio_config.audio_ducking_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...status.audio_config,
                audio_ducking_enabled: checked,
              })
            }
          />

          <Slider
            label="压低游戏音量幅度"
            value={status.audio_config.ducking_percent}
            min={10}
            max={60}
            step={5}
            isDisabled={!status.audio_config.audio_ducking_enabled}
            valueDisplay="text"
            formatValue={(v) => `${v}%`}
            width="100%"
            onChange={(v: number | [number, number]) => {
              if (typeof v === 'number') {
                onAudioChange({
                  ...status.audio_config,
                  ducking_percent: v,
                });
              }
            }}
          />

          <Switch
            label="收到提问 0.1 秒科技微提示音（Earcon）"
            description="零弹窗下立刻确认已听见提问，消除等待焦虑"
            value={status.audio_config.earcon_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...status.audio_config,
                earcon_enabled: checked,
              })
            }
          />
        </VStack>
      </Card>

      {/* Right Card: In-Game Policy, Death Tease & Diagnostics Toolbox */}
      <Card padding={4}>
        <VStack gap={3}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={2} align="center">
              <Heading level={4}>战中交互与系统自检</Heading>
              <Badge
                variant={status.persona_config.death_tease_enabled ? 'info' : 'neutral'}
                label={
                  status.persona_config.death_tease_enabled
                    ? `阵亡轻吐槽已开 · 本局 ${status.death_count} 死`
                    : 'Level 0 纯被动'
                }
              />
            </HStack>
            <Button
              variant="ghost"
              size="sm"
              label="试听一次吐槽"
              onClick={onTestDeathTease}
            />
          </HStack>

          <VStack gap={1.5}>
            <Text type="label">剧透与防坑策略（战斗时自动压成 10~15 字短口令）</Text>
            <SegmentedControl
              label="剧透与防坑策略"
              layout="fill"
              value={status.persona_config.spoiler_policy}
              onChange={(val) =>
                onPersonaChange({
                  ...status.persona_config,
                  spoiler_policy: val as SpoilerPolicy,
                })
              }
            >
              <SegmentedControlItem
                value="progressive_anti_trap"
                label="交替防坑零剧透（推荐）"
              />
              <SegmentedControlItem value="direct_full" label="完整攻略直给" />
            </SegmentedControl>
          </VStack>

          <Switch
            label="阵亡触发伴侣吐槽（Level 1 · 本地 320×180 检测）"
            description="仅在本地超低分辨率比对阵亡横幅，严禁后台轮询云端视觉模型"
            value={status.persona_config.death_tease_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...status.persona_config,
                death_tease_enabled: checked,
              })
            }
          />

          <Switch
            label="探索主动雷达报点（隐藏 Boss / 强敌接近自动提醒）"
            description="需配合离线只读 Mod 遥测；接近未交战强敌时按角色语气低声提醒方位与距离（同目标 5 分钟冷却）"
            value={status.persona_config.proactive_radar_enabled ?? true}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...status.persona_config,
                proactive_radar_enabled: checked,
              })
            }
          />

          <Slider
            label="主动雷达语音提醒距离"
            value={status.persona_config.proactive_radar_range_m ?? 115}
            min={40}
            max={160}
            step={5}
            isDisabled={!(status.persona_config.proactive_radar_enabled ?? true)}
            valueDisplay="text"
            formatValue={(v) => `${Math.round(v)} 米`}
            width="100%"
            onChange={(v: number | [number, number]) => {
              if (typeof v === 'number') {
                onPersonaChange({
                  ...status.persona_config,
                  proactive_radar_range_m: Math.round(v),
                });
              }
            }}
          />

          <Slider
            label="吐槽最小冷却时间（CD）"
            value={status.persona_config.death_tease_cooldown_secs}
            min={60}
            max={900}
            step={30}
            isDisabled={!status.persona_config.death_tease_enabled}
            valueDisplay="text"
            formatValue={(v) => `${Math.round(v / 60)} 分钟 (${v}s)`}
            width="100%"
            onChange={(v: number | [number, number]) => {
              if (typeof v === 'number') {
                onPersonaChange({
                  ...status.persona_config,
                  death_tease_cooldown_secs: v,
                });
              }
            }}
          />

          <Divider />

          <Card variant="muted" padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <Text type="label">联调与硬件 SLA 工具箱</Text>
                <HStack gap={1.5}>
                  <Badge
                    variant={status.hdr_tonemap_active ? 'info' : 'neutral'}
                    label={status.hdr_tonemap_active ? 'HDR->SDR 激活' : 'SDR 正常'}
                  />
                  <Badge
                    variant={cpuSafe ? 'success' : 'warning'}
                    label={`CPU ${status.cpu_percent_estimate.toFixed(1)}% · ${status.vram_mb}MB`}
                  />
                </HStack>
              </HStack>

              <Text type="supporting" size="xsm">
                {status.save_summary
                  ? `存档快照：${status.save_summary.summary_line}`
                  : `已加载 ${status.wiki_entry_count} 条本地百科 · 暂未检测到活动存档`}
              </Text>
              <Text type="supporting" size="xsm">
                {status.last_capture_summary ?? '无感抓帧就绪（自动处理 DXGI HDR 色调映射）'}
              </Text>

              <HStack gap={1.5} wrap="wrap">
                <Button
                  variant="secondary"
                  size="sm"
                  label="测试无感抓帧"
                  onClick={onTestScreenCapture}
                />
                <Button
                  variant="secondary"
                  size="sm"
                  label="立即同步存档"
                  onClick={onSyncSaveNow}
                />
                <Button
                  variant="ghost"
                  size="sm"
                  label="重载本地百科"
                  onClick={onReloadKnowledge}
                />
              </HStack>
            </VStack>
          </Card>
        </VStack>
      </Card>
    </Grid>
  );
}
