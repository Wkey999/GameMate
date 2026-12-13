import { useEffect, useRef, useState } from 'react';
import {
  Button, Text,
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
import type { AdvancedSettings, AudioConfig, DesktopPluginsConfig, PersonaConfig } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

interface PersonalizationDialogProps {
  audioConfig: AudioConfig;
  personaConfig: PersonaConfig;
  advancedSettings: AdvancedSettings;
  onWeatherCity: (city: string) => Promise<boolean>;
  onMemory: () => void;
  onAudioChange: (next: AudioConfig) => Promise<boolean>;
  onPersonaChange: (next: PersonaConfig) => void;
  onSaveSettings: SaveSettingsHandler;
  onClose: () => void;
}

const DEFAULT_DESKTOP_PLUGINS: DesktopPluginsConfig = {
  enabled: true,
  weather_enabled: true,
  weather_city: '',
  pot_port: 60828,
};

function ConfirmText({ label, value, placeholder, commit }: {
  label: string; value: string; placeholder: string; commit: (text: string) => Promise<boolean>;
}) {
  const [draft, setDraft] = useState(value);
  const [failed, setFailed] = useState(false);
  const composing = useRef(false);
  const saving = useRef(false);
  const saved = useRef(value);
  useEffect(() => {
    const previous = saved.current;
    saved.current = value;
    setDraft(text => text === previous ? value : text);
  }, [value]);
  async function submit() {
    const next = draft.trim();
    if (composing.current || saving.current || saved.current === next) return;
    saving.current = true;
    try {
      if (await commit(next)) {
        saved.current = next;
        setFailed(false);
      } else setFailed(true);
    } finally { saving.current = false; }
  }
  return <section onCompositionStart={() => { composing.current = true; }}
    onCompositionEnd={() => { composing.current = false; }}
    onBlur={() => void submit()} onKeyDown={event => {
      if (event.key === 'Enter' && !event.nativeEvent.isComposing && !composing.current) {
        event.preventDefault();
        void submit();
      }
    }}>
    <TextInput label={label} value={draft} placeholder={placeholder} width="100%" onChange={setDraft} />
    {failed && <Text role="alert">保存失败，请按回车重试。</Text>}
  </section>;
}

export function PersonalizationDialog({
  audioConfig,
  personaConfig,
  advancedSettings,
  onAudioChange, onWeatherCity, onMemory,
  onPersonaChange,
  onSaveSettings,
  onClose,
}: PersonalizationDialogProps) {
  const preset = personaConfig.proactive_companion_preset ?? 'Natural';
  const paused = (key: string) => preset === 'Quiet' && ['idle_companion_enabled', 'recommend_music', 'recommend_news', 'casual_chat'].includes(key);
  const quietEnabled = personaConfig.quiet_hours_enabled ?? true;
  const pluginsCfg = advancedSettings.desktop_plugins ?? DEFAULT_DESKTOP_PLUGINS;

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
              label={paused(key) ? label + ' · 本档暂停' : label}
              labelPosition="start"
              labelSpacing="spread"
              width="100%"
              isDisabled={paused(key)}
              value={
                paused(key) ? false : personaConfig[key] ??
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

          <Switch
            label="天气播报"
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            value={pluginsCfg.weather_enabled}
            onChange={(checked) =>
              void onSaveSettings(
                {
                  ...advancedSettings,
                  desktop_plugins: { ...pluginsCfg, weather_enabled: checked },
                },
                null,
                null,
                null,
              )
            }
          />

          {!pluginsCfg.enabled && <Text>全局插件已关闭，报时不会获取天气。请在扩展与插件中开启全局开关。</Text>}
          {pluginsCfg.weather_enabled && (
            <ConfirmText label="天气城市（留空自动）" value={pluginsCfg.weather_city}
              placeholder="留空按 IP 自动定位，例如 上海" commit={onWeatherCity} />
          )}
          {quietEnabled && (personaConfig.quiet_start_hour ?? 1) === (personaConfig.quiet_end_hour ?? 8)
            && <Text>起止相同，静音区间为空，全天不静音。</Text>}
          {quietEnabled &&
            ([
              ['quiet_start_hour', '静音开始时间', 1],
              ['quiet_end_hour', '静音结束时间', 8],
            ] as const).map(([key, label, fallback]) => (
              <Slider
                key={key}
                label={paused(key) ? label + ' · 本档暂停' : label}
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
          <Button label="记忆管理" onClick={onMemory} />
          <ConfirmText label="唤醒称呼" value={audioConfig.wake_name} placeholder="大肥鱼 / 贾维斯"
            commit={wake_name => onAudioChange({ ...audioConfig, wake_name })} />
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
