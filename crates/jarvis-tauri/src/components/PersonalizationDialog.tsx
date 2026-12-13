import {
  Dialog,
  DialogHeader,
  Divider,
  Heading,
  SegmentedControl,
  SegmentedControlItem,
  Slider,
  Switch,
  TextInput,
  VStack,
} from '@astryxdesign/core';
import type { AudioConfig, PersonaConfig } from '../types/protocol';

interface PersonalizationDialogProps {
  audioConfig: AudioConfig;
  personaConfig: PersonaConfig;
  onAudioChange: (next: AudioConfig) => void;
  onPersonaChange: (next: PersonaConfig) => void;
  onClose: () => void;
}

export function PersonalizationDialog({
  audioConfig,
  personaConfig,
  onAudioChange,
  onPersonaChange,
  onClose,
}: PersonalizationDialogProps) {
  const preset = personaConfig.proactive_companion_preset ?? 'Natural';
  const quietEnabled = personaConfig.quiet_hours_enabled ?? true;

  return (
    <Dialog
      isOpen
      onOpenChange={onClose}
      width={560}
      maxHeight="88dvh"
      padding={4}
      className="gm-game-launcher-dialog"
    >
      <DialogHeader
        title="个性化设置"
        subtitle="主动陪伴与语音伴随偏好"
        onOpenChange={onClose}
      />
      <VStack gap={3} paddingBlockStart={3} isScrollable>
        <VStack gap={2}>
          <Heading level={4}>主动陪伴</Heading>
          <SegmentedControl
            label="陪伴频率"
            size="sm"
            layout="fill"
            value={preset}
            onChange={(value) =>
              onPersonaChange({
                ...personaConfig,
                proactive_companion_preset: value as 'Quiet' | 'Natural' | 'Lively' | 'Custom',
              })
            }
          >
            <SegmentedControlItem value="Quiet" label="仅报时" />
            <SegmentedControlItem value="Natural" label="自然" />
            <SegmentedControlItem value="Lively" label="活跃" />
            <SegmentedControlItem value="Custom" label="自定义" />
          </SegmentedControl>

          {([
            ['hourly_chime_enabled', '整点报时'],
            ['idle_companion_enabled', '空闲搭话'],
            ['recommend_music', '推荐歌曲'],
            ['recommend_news', '游戏新闻'],
            ['casual_chat', '闲聊提醒'],
            ['quiet_hours_enabled', '静音时间'],
          ] as const).map(([key, label]) => (
            <Switch
              key={key}
              label={label}
              labelPosition="start"
              labelSpacing="spread"
              width="100%"
              isDisabled={key === 'idle_companion_enabled' && preset === 'Quiet'}
              value={
                personaConfig[key] ??
                (key === 'idle_companion_enabled' ? personaConfig.idle_banter_enabled : true) ??
                true
              }
              onChange={(checked) =>
                onPersonaChange({
                  ...personaConfig,
                  [key]: checked,
                  ...(key === 'idle_companion_enabled' ? { idle_banter_enabled: checked } : {}),
                })
              }
            />
          ))}

          {preset === 'Custom' && (
            <Slider
              label="空闲间隔"
              value={personaConfig.idle_interval_mins ?? 45}
              min={10}
              max={180}
              step={1}
              valueDisplay="text"
              width="100%"
              formatValue={(v) => `${v} 分钟`}
              onChange={(v: number | [number, number]) => {
                if (typeof v === 'number') {
                  onPersonaChange({ ...personaConfig, idle_interval_mins: Math.round(v) });
                }
              }}
            />
          )}

          {quietEnabled &&
            ([
              ['quiet_start_hour', '静音开始时间', 1],
              ['quiet_end_hour', '静音结束时间', 8],
            ] as const).map(([key, label, fallback]) => (
              <Slider
                key={key}
                label={label}
                value={personaConfig[key] ?? fallback}
                min={0}
                max={23}
                step={1}
                valueDisplay="text"
                width="100%"
                formatValue={(v) => `${v}:00`}
                onChange={(v: number | [number, number]) => {
                  if (typeof v === 'number') {
                    onPersonaChange({ ...personaConfig, [key]: Math.round(v) });
                  }
                }}
              />
            ))}
        </VStack>

        <Divider />

        <VStack gap={2}>
          <Heading level={4}>语音与伴随</Heading>
          <TextInput
            label="唤醒称呼"
            value={audioConfig.wake_name}
            placeholder="大肥鱼 / 贾维斯"
            width="100%"
            onChange={(val) =>
              onAudioChange({
                ...audioConfig,
                wake_name: val,
              })
            }
          />
          <Switch
            label="说话压低游戏音量"
            value={audioConfig.audio_ducking_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...audioConfig,
                audio_ducking_enabled: checked,
              })
            }
          />
          <Switch
            label="开黑麦自动保护"
            value={audioConfig.auto_protect_coop_voice}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...audioConfig,
                auto_protect_coop_voice: checked,
              })
            }
          />
          <Switch
            label="提问提示音"
            value={audioConfig.earcon_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onAudioChange({
                ...audioConfig,
                earcon_enabled: checked,
              })
            }
          />
          <Switch
            label="阵亡吐槽"
            value={personaConfig.death_tease_enabled}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...personaConfig,
                death_tease_enabled: checked,
              })
            }
          />
          <Switch
            label="探索雷达报点"
            value={personaConfig.proactive_radar_enabled ?? true}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...personaConfig,
                proactive_radar_enabled: checked,
              })
            }
          />
          <Switch
            label="拾取装备提醒"
            value={personaConfig.pickup_intro_enabled ?? true}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...personaConfig,
                pickup_intro_enabled: checked,
              })
            }
          />
          <Switch
            label="防剧透模式"
            value={personaConfig.spoiler_policy === 'progressive_anti_trap'}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              onPersonaChange({
                ...personaConfig,
                spoiler_policy: checked ? 'progressive_anti_trap' : 'direct_full',
              })
            }
          />
        </VStack>
      </VStack>
    </Dialog>
  );
}
