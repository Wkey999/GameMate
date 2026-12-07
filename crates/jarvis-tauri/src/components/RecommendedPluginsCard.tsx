import { Button, Card, Heading, HStack, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { isTauri } from '../theme/native';
import { DEFAULT_MEDIA_CONFIG, EMPTY_MEDIA_STATUS, type MediaCommand } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

const INSTALL_TEXT = 'python -m pip install musicdl';
export function RecommendedPluginsCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onCommand: (command: MediaCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_MEDIA_CONFIG, ...status.advanced_settings.media_control };
  const media = status.media_status ?? EMPTY_MEDIA_STATUS;
  const preview = !isTauri();
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const protectedGame = status.game_status !== 'no_game' && !config.allow_deeplink_in_game;
  const invalidQuery = !query.trim() || [...query.trim()].length > 120 || query.trimStart().startsWith('-') || /[\u0000-\u001f\u007f]/.test(query);
  const reason = !config.enabled ? '请先启用官方正版通道的外部音乐播控。'
    : !config.musicdl_bridge_enabled ? 'musicdl 桥默认关闭，请先开启。'
    : protectedGame ? '游戏保护中；如需切出，请先允许游戏内跳转。'
    : !media.musicdl_installed ? 'musicdl_not_installed：未在可信 PATH 找到 musicdl.exe，请自行安装后重新检测。'
    : status.pending_tool_approval ? '还有一项操作等待确认，请先处理。'
    : invalidQuery ? '请输入 1–120 字歌名，不能以前导横线开头。' : '';
  const receipt = status.recent_qa.find((r) => r.id.startsWith('media-receipt-'))?.answer;
  useEffect(() => { if (config.enabled) void onCommand({ cmd: 'refresh_media_status' }); }, []);
  const act = async (command: MediaCommand) => {
    setBusy(true); setNotice('');
    try { if (!await onCommand(command)) setNotice('操作失败，请查看错误提示。'); }
    finally { setBusy(false); }
  };
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>作者推荐 · 第三方开源扩展（用户自备）</Heading>
    <Text size="sm" type="supporting">以下均为独立项目，请自行查看协议，仅使用有权内容。GameMate 只提供上游入口与可选本机桥，不捆绑或分发第三方包，不代传账号凭据。</Text>
    <VStack gap={2}>
      <Text size="sm">musicdl · PolyForm Noncommercial 1.0.0（非商业使用）</Text>
      <Text size="sm" type="supporting">用户自行准备本机程序。-k 仍需在可见终端交互选曲；本机桥不会自动选择或绕过付费与授权。</Text>
      <HStack gap={2} wrap="wrap">
        <Button label="musicdl 上游项目" size="sm" isDisabled={busy || protectedGame || !config.enabled} onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicdl' } })} />
        <Button label="复制安装命令文本" size="sm" isDisabled={busy} onClick={() => {
          void navigator.clipboard.writeText(INSTALL_TEXT).then(() => setNotice('已复制文本，请自行查看上游协议并决定是否在自己的终端执行。'), () => setNotice(`复制失败，可手动复制：${INSTALL_TEXT}`));
        }} />
      </HStack>
      <Text size="sm" wordBreak="break-word">{INSTALL_TEXT}</Text>
      <Text size="sm">MusicSquare · Apache-2.0（协议独立于 musicdl）</Text>
      <HStack gap={2} wrap="wrap">
        <Button label="MusicSquare 上游项目" size="sm" isDisabled={busy || protectedGame || !config.enabled} onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicsquare' } })} />
        <Button label="MusicSquare 官方演示" size="sm" isDisabled={busy || protectedGame || !config.enabled} onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicsquare_demo' } })} />
      </HStack>
    </VStack>
    <Heading level={5}>本机 musicdl 桥</Heading>
    <Text size="sm">{preview ? '浏览器预览：未检测本机，所有操作只生成模拟回执，不访问网络或启动进程。' : media.musicdl_installed ? '已在可信 PATH 找到 musicdl.exe（未执行版本探测）。' : '尚未找到本机 musicdl.exe。'}</Text>
    <Button label="重新检测本机扩展" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act({ cmd: 'refresh_media_status' })} />
    <Switch label="启用本机 musicdl 桥（默认关闭）" value={config.musicdl_bridge_enabled} isDisabled={busy || !config.enabled} onChange={(musicdl_bridge_enabled) => {
      setBusy(true); setNotice('');
      void onSaveSettings({ ...status.advanced_settings, media_control: { ...config, musicdl_bridge_enabled } }, null, null, null)
        .then((ok) => setNotice(ok ? '扩展桥设置已保存。' : '保存失败，请重试。')).finally(() => setBusy(false));
    }} />
    <TextInput label="下载歌名或关键词" value={query} onChange={setQuery} isDisabled={busy || !config.enabled || !config.musicdl_bridge_enabled} description="例如：晴天。确认后由你在终端自行选曲。" />
    <Button label="请求打开 musicdl 终端（需确认）" isDisabled={busy || !!reason} onClick={() => void act({ cmd: 'launch_musicdl_download', payload: { query } })} />
    {reason && <Text size="sm" role="status">{reason}</Text>}
    <Text size="sm" wordBreak="break-word">下载与扫描目录：{media.musicdl_download_dir || '当前可写曲库 / musicdl_downloads（检测后显示）'}</Text>
    <Text size="sm" type="supporting">工作目录已设为上方目录；上游版本实际下载位置仍须实机核对。扫描最多两层子目录，仅导入 MP3/WAV，不覆盖已有音频。</Text>
    <Button label="扫描导入本地歌单" isDisabled={busy || !config.enabled} onClick={() => void act({ cmd: 'sync_downloaded_songs' })} />
    {(notice || receipt) && <Text size="sm" role="status" wordBreak="break-word">{notice || receipt}</Text>}
  </VStack></Card>;
}
