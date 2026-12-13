import { Badge, Button, Collapsible, HStack, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { dispatchCoreCommand, subscribeCoreEvents } from '../services/coreBridge';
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
  hint: string;
  icon: string;
}

export const PLUGIN_ROWS: PluginRow[] = [
  {
    id: 'video_play',
    label: '小窗看视频',
    usage: '说「帮我找 B 站 XX 攻略视频播放」，装好后直接小窗播（没装也会自动开网页搜）',
    pluginIds: ['yt-dlp', 'mpv'],
    hint: '搜索并播放视频',
    icon: 'M3 5h18v14H3z M10 9l5 3-5 3z',
  },
  {
    id: 'bbdown',
    label: 'B 站视频下载',
    usage: '说「帮我下载这个 B 站视频」，确认后自动存到「下载」文件夹',
    pluginIds: ['bbdown'],
    hint: '保存视频到本地',
    icon: 'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',
  },
  {
    id: 'kazumi',
    label: '追番看动画',
    usage: '说「打开 Kazumi 追番」，一键唤起看番软件',
    pluginIds: ['kazumi'],
    hint: '打开番剧播放器',
    icon: 'M8 3l4 4 4-4M5 7h14q2 0 2 2v9q0 2-2 2H5q-2 0-2-2V9q0-2 2-2M8 12v3m8-3v3',
  },
  {
    id: 'everything',
    label: '全盘秒找文件',
    usage: '说「找一下电脑里昨天的 XX 文档」，毫秒级列出文件路径',
    pluginIds: ['everything'],
    hint: '按文件名搜索',
    icon: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6',
  },
  {
    id: 'sharex',
    label: '语音录屏 / 截动图',
    usage: '说「帮我录一段屏」或「截个动图」，确认后立刻开录',
    pluginIds: ['sharex'],
    hint: '录制精彩瞬间',
    icon: 'M3 6h12v12H3zM15 10l6-3v10l-6-3z',
  },
  {
    id: 'pot',
    label: '生肉屏幕翻译',
    usage: '打开 Pot 后说「翻译一下这段外语」，直接翻成中文',
    pluginIds: ['pot'],
    hint: '翻译外语文本',
    icon: 'M3 6h12M9 3v3m3 0q-1 8-9 12M6 9q1 4 5 6m1 6 5-12 5 12m-8-4h6',
  },
];

const COMPONENT_LABELS: Record<string, string> = {
  'yt-dlp': 'yt-dlp（找视频链接）',
  mpv: 'mpv（小窗播放器）',
  bbdown: 'BBDown（B 站下载器）',
  kazumi: 'Kazumi（追番播放器）',
  everything: 'Everything（全盘秒搜）',
  sharex: 'ShareX（录屏截动图）',
  pot: 'Pot（划词翻译）',
};

const DEFAULT_CONFIG: DesktopPluginsConfig = {
  enabled: true,
  weather_enabled: true,
  weather_city: '',
  pot_port: 60828,
};

export function useDesktopPlugins({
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
  const [elapsed, setElapsed] = useState(0);
  const [stage, setStage] = useState('');
  const [potPortInput, setPotPortInput] = useState(String(cfg.pot_port || 60828));
  const [notice, setNotice] = useState('');
  const [rowNotice, setRowNotice] = useState<Record<string, string>>({});

  useEffect(() => {
    if (!installing) return;
    const start = Date.now();
    const timer = window.setInterval(() => setElapsed(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => window.clearInterval(timer);
  }, [installing]);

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
      const saved = await onSaveSettings(
        {
          ...status.advanced_settings,
          desktop_plugins: { ...cfg, ...patch },
        },
        null,
        null,
        null,
      );
      if (!saved) setNotice('保存插件配置失败。');
      return saved;
    } catch {
      setNotice('保存插件配置失败。');
      return false;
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
    setElapsed(0);
    setStage('正在准备 Windows 应用安装器');
    setInstalling(row.id);
    setRowNotice(prev => ({ ...prev, [row.id]: '' }));
    let unsubscribe: (() => void) | undefined;
    try {
      unsubscribe = await subscribeCoreEvents(event => {
        if (event.event !== 'plugin_install_stage' || event.payload.plugin_id !== row.id) return;
        const name = event.payload.component;
        setStage(name === 'winget' ? '检查 WinGet' : name === 'detect' ? '复查安装结果' : 'WinGet 正在安装 · ' + name);
      });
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
    } catch (error) {
      void detect();
      setRowNotice((prev) => ({
        ...prev,
        [row.id]: String(error).includes('plugin_install_timeout') ? '安装超时，请重新检测后重试。' : '一键安装没成功（可能未启用 winget 或网络超时），可点「手动下载」去官网下载。',
      }));
    } finally {
      unsubscribe?.();
      setInstalling(null);
    }
  };

  const savePotPort = async () => {
    const parsed = Number(potPortInput.trim());
    if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
      setNotice('Pot 端口需为 1024–65535 之间的整数。');
      return;
    }
    if (await saveConfig({ pot_port: parsed })) await detect();
  };

  const rowReady = (row: PluginRow) =>
    row.pluginIds.every((id) => detections.find((d) => d.id === id)?.available);

  function rowState(row: PluginRow) {
    if (rowReady(row)) return row.id === 'pot' ? '可用' : '已就绪';
    const pot = detections.find(d => d.id === 'pot');
    if (row.id === 'pot') {
      if (!pot) return busy ? '检测中' : '待检测';
      if (pot.process_running) return '端口未响应';
      if (pot.path) return '已安装，请启动';
    }
    return '未安装';
  }
  return { cfg, busy, installing, stage, elapsed, rowState, notice, rowNotice, detections, detect, rowReady, saveConfig,
    potPortInput, setPotPortInput, savePotPort, install, openOfficial };
}

export function DesktopPluginsCard({ row, plugins }: {
  row: PluginRow;
  plugins: ReturnType<typeof useDesktopPlugins>;
}) {
  const { cfg, busy, installing, stage, elapsed, rowState, notice, rowNotice, detections, rowReady, saveConfig,
    potPortInput, setPotPortInput, savePotPort, install, openOfficial } = plugins;
  const ready = rowReady(row);
  const isInstalling = installing === row.id;
  return <VStack gap={3}>
    <Text>{row.usage}</Text>
    {row.pluginIds.map(id => {
      const plugin = detections.find(item => item.id === id);
      return <HStack key={id} align="center" gap={2} wrap="wrap">
        <Text weight="semibold">{COMPONENT_LABELS[id] ?? plugin?.name ?? id}</Text>
        <Badge variant={plugin?.available ? 'success' : 'neutral'} label={id === 'pot' ? rowState(row) : plugin?.available ? '已就绪' : '未安装'} />
        {!plugin?.available && !plugin?.path && !plugin?.process_running && <Button label="手动下载 ↗" size="sm" variant="ghost" onClick={() => void openOfficial(id)} />}
      </HStack>;
    })}
    {row.id === 'pot' && <Button label="重新检测 Pot" isDisabled={busy || isInstalling} onClick={() => void plugins.detect()} />}
    {(row.id !== 'pot' || rowState(row) === '未安装') && <Button label={ready ? '已完成' : isInstalling ? '安装中…' : '一键安装'}
      variant={ready ? 'secondary' : 'primary'} isLoading={!ready && isInstalling}
      isDisabled={ready || Boolean(installing) || busy} onClick={() => void install(row)} />}
    {isInstalling && <VStack gap={1}>
      <progress aria-label="安装进度未知" />
      <Text role="status">{stage} · 已用 {elapsed} 秒</Text>
    </VStack>}
    {row.id === 'pot' && <Text size="sm">仅检测 127.0.0.1:{cfg.pot_port} 是否接受连接，未验证翻译结果。</Text>}
    {rowNotice[row.id] && <Text role="status" size="sm">{rowNotice[row.id]}</Text>}
    <Switch label="启用实用与娱乐插件（全局）" value={cfg.enabled} labelPosition="start"
      labelSpacing="spread" width="100%" isDisabled={busy} onChange={enabled => void saveConfig({ enabled })} />
    {row.id === 'pot' && <Collapsible trigger="高级端口（可选）" defaultIsOpen={false}>
      <HStack gap={2} align="end" wrap="wrap">
        <TextInput label="Pot 本地端口" value={potPortInput} placeholder="60828" onChange={setPotPortInput} />
        <Button label="保存端口" size="sm" isDisabled={busy} onClick={() => void savePotPort()} />
      </HStack>
    </Collapsible>}
    {notice && <Text role="status" size="sm">{notice}</Text>}
  </VStack>;
}
