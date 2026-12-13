import { Badge, Button, Card, Collapsible, Heading, HStack, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { dispatchCoreCommand } from '../services/coreBridge';
import type { DesktopPluginsConfig, SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

interface PluginMeta {
  id: 'yt-dlp' | 'mpv' | 'bbdown' | 'kazumi' | 'everything' | 'sharex' | 'pot';
  label: string;
  tagline: string;
}

const PLUGIN_CATALOG: PluginMeta[] = [
  { id: 'yt-dlp', label: 'yt-dlp', tagline: '全网视频解析' },
  { id: 'mpv', label: 'mpv', tagline: '本地小窗播放' },
  { id: 'bbdown', label: 'BBDown', tagline: 'B 站视频下载' },
  { id: 'kazumi', label: 'Kazumi', tagline: '桌面追番神器' },
  { id: 'everything', label: 'Everything (es)', tagline: '秒搜本机文件' },
  { id: 'sharex', label: 'ShareX', tagline: '录屏截动图' },
  { id: 'pot', label: 'Pot 翻译', tagline: '本地划词翻译' },
];

const DEFAULT_CONFIG: DesktopPluginsConfig = {
  enabled: true,
  weather_enabled: true,
  weather_city: '',
  pot_port: 60828,
};

export function DesktopPluginsCard({
  status,
  onSaveSettings,
}: {
  status: SnapshotStatus;
  onSaveSettings: SaveSettingsHandler;
}) {
  const cfg = status.advanced_settings.desktop_plugins ?? DEFAULT_CONFIG;
  const detections = status.plugin_detections ?? [];
  const [busy, setBusy] = useState(false);
  const [potPortInput, setPotPortInput] = useState(String(cfg.pot_port || 60828));
  const [notice, setNotice] = useState('');

  useEffect(() => {
    setPotPortInput(String(cfg.pot_port || 60828));
  }, [cfg.pot_port]);

  const detect = async () => {
    setBusy(true);
    setNotice('');
    try {
      await dispatchCoreCommand({ cmd: 'detect_desktop_plugins' });
    } catch {
      setNotice('检测插件状态失败，请稍后重试。');
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void detect();
  }, []);

  const saveConfig = async (patch: Partial<DesktopPluginsConfig>) => {
    setBusy(true);
    setNotice('');
    try {
      await onSaveSettings(
        {
          ...status.advanced_settings,
          desktop_plugins: { ...cfg, ...patch },
        },
        null,
        null,
        null,
      );
    } catch {
      setNotice('保存插件配置失败。');
    } finally {
      setBusy(false);
    }
  };

  const openOfficial = async (pluginId: PluginMeta['id']) => {
    try {
      await dispatchCoreCommand({ cmd: 'open_desktop_plugin_url', payload: { plugin_id: pluginId } });
    } catch {
      setNotice('无法打开官方下载链接。');
    }
  };

  const savePotPort = async () => {
    const parsed = Number.parseInt(potPortInput.trim(), 10);
    if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
      setNotice('Pot 端口需为 1024–65535 之间的整数。');
      return;
    }
    await saveConfig({ pot_port: parsed });
    await detect();
  };

  return (
    <Card padding={4}>
      <VStack gap={3}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <Heading level={3}>实用与娱乐插件</Heading>
          <Button label="重新检测" size="sm" isDisabled={busy} onClick={() => void detect()} />
        </HStack>

        <Switch
          label="启用实用与娱乐插件"
          value={cfg.enabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          isDisabled={busy}
          onChange={(enabled) => void saveConfig({ enabled })}
        />

        <VStack gap={1.5}>
          {PLUGIN_CATALOG.map((item) => {
            const det = detections.find((d) => d.id === item.id);
            const available = Boolean(det?.available);
            return (
              <HStack key={item.id} justify="between" align="center" gap={2} wrap="wrap">
                <HStack gap={2} align="center" wrap="wrap">
                  <Text size="sm" weight="semibold">{item.label}</Text>
                  <Text size="xsm" type="supporting">{item.tagline}</Text>
                </HStack>
                <HStack gap={2} align="center">
                  <Badge variant={available ? 'success' : 'neutral'} label={available ? '已找到' : '未安装'} />
                  <Button
                    label="获取 ↗"
                    size="sm"
                    variant="ghost"
                    onClick={() => void openOfficial(item.id)}
                  />
                </HStack>
              </HStack>
            );
          })}
        </VStack>

        <Collapsible trigger="高级端口（可选）" defaultIsOpen={false}>
          <HStack gap={2} align="end" wrap="wrap">
            <TextInput
              label="Pot 本地端口"
              value={potPortInput}
              placeholder="60828"
              onChange={setPotPortInput}
            />
            <Button label="保存端口" size="sm" isDisabled={busy} onClick={() => void savePotPort()} />
          </HStack>
        </Collapsible>

        {notice && <Text role="status" size="sm">{notice}</Text>}
      </VStack>
    </Card>
  );
}
