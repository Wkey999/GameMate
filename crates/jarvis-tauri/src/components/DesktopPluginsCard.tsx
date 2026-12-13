import { Badge, Button, Card, Collapsible, Heading, HStack, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { dispatchCoreCommand } from '../services/coreBridge';
import type { DesktopPluginDetection, DesktopPluginsConfig, SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

interface PluginRow {
  /** 一键安装命令的插件标识（后端 winget 白名单键）。 */
  id: string;
  /** 人话功能名。 */
  label: string;
  /** 「直接怎么说」口语示例。 */
  usage: string;
  /** 视为已就绪需要全部在位的插件检测 ID。 */
  pluginIds: string[];
  /** 未就绪时的兜底官方入口（取 PLUGIN_OFFICIAL_URLS 里的第一个）。 */
  manualId: string;
}

const PLUGIN_ROWS: PluginRow[] = [
  {
    id: 'video_play',
    label: '小窗看视频',
    usage: '说「帮我找 B 站 XX 攻略视频播放」，装好后直接小窗播（没装也会自动开网页搜）',
    pluginIds: ['yt-dlp', 'mpv'],
    manualId: 'yt-dlp',
  },
  {
    id: 'bbdown',
    label: 'B 站视频下载',
    usage: '说「帮我下载这个 B 站视频」，确认后自动存到「下载」文件夹',
    pluginIds: ['bbdown'],
    manualId: 'bbdown',
  },
  {
    id: 'kazumi',
    label: '追番看动画',
    usage: '说「打开 Kazumi 追番」，一键唤起看番软件',
    pluginIds: ['kazumi'],
    manualId: 'kazumi',
  },
  {
    id: 'everything',
    label: '全盘秒找文件',
    usage: '说「找一下电脑里昨天的 XX 文档」，毫秒级列出文件路径',
    pluginIds: ['everything'],
    manualId: 'everything',
  },
  {
    id: 'sharex',
    label: '语音录屏 / 截动图',
    usage: '说「帮我录一段屏」或「截个动图」，确认后立刻开录',
    pluginIds: ['sharex'],
    manualId: 'sharex',
  },
  {
    id: 'pot',
    label: '生肉屏幕翻译',
    usage: '打开 Pot 后说「翻译一下这段外语」，直接翻成中文',
    pluginIds: ['pot'],
    manualId: 'pot',
  },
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
  const [localDetections, setLocalDetections] = useState<DesktopPluginDetection[] | null>(null);
  const detections = localDetections ?? status.plugin_detections ?? [];
  const [busy, setBusy] = useState(false);
  const [installing, setInstalling] = useState<string | null>(null);
  const [potPortInput, setPotPortInput] = useState(String(cfg.pot_port || 60828));
  const [notice, setNotice] = useState('');
  const [rowNotice, setRowNotice] = useState<Record<string, string>>({});

  useEffect(() => {
    setPotPortInput(String(cfg.pot_port || 60828));
  }, [cfg.pot_port]);

  const detect = async () => {
    setBusy(true);
    setNotice('');
    try {
      const snap = await dispatchCoreCommand({ cmd: 'detect_desktop_plugins' });
      if (snap?.plugin_detections) {
        setLocalDetections(snap.plugin_detections);
      }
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

  const openOfficial = async (pluginId: string) => {
    try {
      await dispatchCoreCommand({ cmd: 'open_desktop_plugin_url', payload: { plugin_id: pluginId } });
    } catch {
      setNotice('无法打开官方下载链接。');
    }
  };

  const install = async (row: PluginRow) => {
    if (installing) return;
    setInstalling(row.id);
    setRowNotice((prev) => ({ ...prev, [row.id]: '正在通过 Windows 应用安装器自动下载并安装，请稍候…' }));
    try {
      const snap = await dispatchCoreCommand({ cmd: 'install_desktop_plugin', payload: { plugin_id: row.id } });
      const latest = snap?.plugin_detections ?? detections;
      if (snap?.plugin_detections) {
        setLocalDetections(snap.plugin_detections);
      }
      const nowReady = row.pluginIds.every((id) => latest.find((d) => d.id === id)?.available);
      setRowNotice((prev) => ({
        ...prev,
        [row.id]: nowReady
          ? '安装完成，已自动检测就绪，直接张嘴喊就能用。'
          : '安装命令已执行，若仍显示未安装请点右上角「重新检测」或稍候片刻。',
      }));
    } catch {
      void detect();
      setRowNotice((prev) => ({
        ...prev,
        [row.id]: '一键安装没成功（可能未启用 winget 或网络超时），可点「手动 ↗」去官网下载。',
      }));
    } finally {
      setInstalling(null);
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

  const rowReady = (row: PluginRow) =>
    row.pluginIds.every((id) => detections.find((d) => d.id === id)?.available);

  return (
    <Card padding={4}>
      <VStack gap={3}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <Heading level={3}>实用与娱乐插件</Heading>
          <Button label="重新检测" size="sm" isDisabled={busy} onClick={() => void detect()} />
        </HStack>

        <Text type="supporting" size="sm">
          点一下「一键安装」自动配好，装完直接张嘴喊就能用。
        </Text>

        <Switch
          label="启用实用与娱乐插件"
          value={cfg.enabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          isDisabled={busy}
          onChange={(enabled) => void saveConfig({ enabled })}
        />

        <VStack gap={3}>
          {PLUGIN_ROWS.map((row) => {
            const ready = rowReady(row);
            const installingRow = installing === row.id;
            return (
              <VStack key={row.id} gap={1}>
                <HStack justify="between" align="center" gap={2} wrap="wrap">
                  <HStack gap={2} align="center" wrap="wrap">
                    <Text size="sm" weight="semibold">{row.label}</Text>
                    <Badge
                      variant={ready ? 'success' : installingRow ? 'info' : 'neutral'}
                      label={ready ? '已就绪' : installingRow ? '安装中…' : '未安装'}
                    />
                  </HStack>
                  <HStack gap={2} align="center">
                    {!ready && (
                      <Button
                        label={installingRow ? '安装中…' : '一键安装'}
                        size="sm"
                        variant="primary"
                        isDisabled={Boolean(installing)}
                        onClick={() => void install(row)}
                      />
                    )}
                    {!ready && (
                      <Button
                        label="手动 ↗"
                        size="sm"
                        variant="ghost"
                        isDisabled={Boolean(installing)}
                        onClick={() => void openOfficial(row.manualId)}
                      />
                    )}
                  </HStack>
                </HStack>
                <Text type="supporting" size="xsm">
                  怎么用：{row.usage}
                </Text>
                {rowNotice[row.id] && (
                  <Text role="status" size="xsm">{rowNotice[row.id]}</Text>
                )}
              </VStack>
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
