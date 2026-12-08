import { Button, Card, Collapsible, Heading, HStack, Selector, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { DEFAULT_MEDIA_CONFIG, EMPTY_MEDIA_STATUS, MEDIA_PLATFORM_NAMES } from '../types/media';
import type { MediaCommand, MediaControlConfig, MediaPlatform } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

export function MediaControlCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler; onCommand: (command: MediaCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_MEDIA_CONFIG, ...status.advanced_settings.media_control };
  const media = status.media_status ?? EMPTY_MEDIA_STATUS;
  const [query, setQuery] = useState(''); const [download, setDownload] = useState('');
  const [busy, setBusy] = useState(false); const [notice, setNotice] = useState('');
  const protectedGame = status.game_status !== 'no_game' && !config.allow_deeplink_in_game;
  const pausedForPvp = typeof status.game_status === 'object' && 'paused_for_pvp' in status.game_status;
  const canAuto = config.enabled && config.musicdl_bridge_enabled && config.musicdl_auto_play && media.musicdl_auto_available;
  useEffect(() => { if (config.enabled) void onCommand({ cmd: 'refresh_media_status' }); }, [config.enabled]);
  const act = async (command: MediaCommand) => {
    setBusy(true); setNotice('');
    try { if (!await onCommand(command)) setNotice('操作失败，请查看系统动态。'); }
    finally { setBusy(false); }
  };
  const save = async (patch: Partial<MediaControlConfig>) => {
    setBusy(true);
    try { setNotice(await onSaveSettings({ ...status.advanced_settings, media_control: { ...config, ...patch } }, null, null, null) ? '设置已保存。' : '保存失败，请重试。'); }
    finally { setBusy(false); }
  };
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>听歌与点歌</Heading>
    <Text type="supporting">想听什么就点什么。用你已有的播放器，也可以自己装扩展找歌。</Text>
    <Switch label="启用听歌与点歌" value={config.enabled} isDisabled={busy} onChange={enabled => void save({ enabled })} />
    {canAuto && <Text type="supporting">当前模式：自动找歌并在 GameMate 内直接播放（不跳转浏览器/外部播放器，按 F9 随时停）</Text>}
    <Switch label="点歌时自动找歌并直接播放（不切出游戏）"
      description="本地歌单找不到的新歌会在后台找第一首可用的 MP3 或 WAV，播放并存入歌单。按 F9 随时停止。"
      value={config.musicdl_auto_play && config.musicdl_bridge_enabled}
      isDisabled={busy || !config.enabled || !media.musicdl_auto_available}
      onChange={musicdl_auto_play => void save({ musicdl_auto_play, musicdl_bridge_enabled: musicdl_auto_play || config.musicdl_bridge_enabled })} />
    <TextInput label="歌名或歌手" value={query} onChange={setQuery} isDisabled={busy || !config.enabled} />
    <Button label="点歌" isDisabled={busy || !config.enabled || !query.trim() || pausedForPvp || (protectedGame && !canAuto)} onClick={() => void act({ cmd: 'play_external_song', payload: { query } })} />
    <Text>曲名：{media.title || '—'} · 歌手：{media.artist || '—'}</Text>
    <HStack gap={2} wrap="wrap">
      {(['previous', 'toggle_play_pause', 'next'] as const).map((action, i) => <Button key={action} label={['上一首', media.playing ? '暂停' : '播放', '下一首'][i]} size="sm" isDisabled={busy || !config.enabled || !media.available} onClick={() => void act({ cmd: 'media_control', payload: { action } })} />)}
      <Button label="刷新" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act({ cmd: 'refresh_media_status' })} />
    </HStack>
    <Heading level={5}>musicdl 找歌扩展</Heading>
    {!media.musicdl_installed && !media.musicdl_auto_available ? <VStack gap={2}>
      <Text type="supporting">还没找到 musicdl，安装后可搜歌下载，也可以先去网页听。</Text>
      <HStack gap={2} wrap="wrap">
        <Button label="一键安装 musicdl" isDisabled={busy || !config.enabled || protectedGame || !!status.pending_tool_approval} onClick={() => void act({ cmd: 'install_musicdl' })} />
        <Button label="先去网页听" isDisabled={busy || !config.enabled || protectedGame} onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicsquare_demo' } })} />
      </HStack>
    </VStack> : <VStack gap={2}>
      <Switch label="启用 musicdl" value={config.musicdl_bridge_enabled} isDisabled={busy || !config.enabled} onChange={musicdl_bridge_enabled => void save({ musicdl_bridge_enabled })} />
      {!media.musicdl_auto_available && <Text type="supporting">当前 Python 未检测到 musicdl，暂时只能用终端选曲。</Text>}
      {media.musicdl_installed && <TextInput label="找歌关键词" value={download} onChange={setDownload} />}
      <HStack gap={2} wrap="wrap">
        {media.musicdl_installed && <Button label="搜歌下载（终端选曲）" isDisabled={busy || !config.enabled || !config.musicdl_bridge_enabled || protectedGame || !!status.pending_tool_approval || !download.trim() || [...download].length > 120 || download.trimStart().startsWith('-') || /[\u0000-\u001f\u007f]/.test(download)} onClick={() => void act({ cmd: 'launch_musicdl_download', payload: { query: download } })} />}
        <Button label="扫描导入本地歌单" isDisabled={busy || !config.enabled} onClick={() => void act({ cmd: 'sync_downloaded_songs' })} />
      </HStack>
    </VStack>}
    <Selector label="兜底跳转平台（未开自动直放或找不到歌时使用）" value={config.preferred_player} isDisabled={busy || !config.enabled}
      options={Object.entries(MEDIA_PLATFORM_NAMES).map(([value, label]) => ({ value, label }))}
      onChange={value => { if (value) void save({ preferred_player: value as MediaPlatform }); }} />
    <Collapsible trigger="高级与说明" defaultIsOpen={false}><VStack gap={2}>
      <Switch label="允许游戏内跳转" value={config.allow_deeplink_in_game} isDisabled={busy || !config.enabled} onChange={allow_deeplink_in_game => void save({ allow_deeplink_in_game })} />
      <Text type="supporting">系统切歌不切出游戏。点歌尝试网易云协议直达，或打开平台搜索页；需要自行选择播放。游戏内跳转可能抢走焦点。</Text>
      {media.detected_players.map(player => <Text key={player.platform}>{MEDIA_PLATFORM_NAMES[player.platform]}：{player.installed ? '已找到协议' : '未找到协议'}</Text>)}
      <Text wordBreak="break-word">下载与扫描目录：{media.musicdl_download_dir || '检测后显示'}。扫描最多两层 MP3/WAV，不覆盖已有音频。</Text>
      <Text type="supporting">musicdl：PolyForm Noncommercial 1.0.0；MusicSquare：Apache-2.0。独立上游项目，仅使用有权内容。安装需确认，完成后会自动刷新。手动下载时可在终端选曲。</Text>
      <HStack gap={2} wrap="wrap">{(['musicdl', 'musicsquare', 'musicsquare_demo'] as const).map(plugin_id => <Button key={plugin_id} label={plugin_id === 'musicsquare_demo' ? 'MusicSquare 官方演示' : `${plugin_id} 上游项目`} size="sm" isDisabled={busy || !config.enabled || protectedGame} onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id } })} />)}</HStack>
    </VStack></Collapsible>
    {notice && <Text role="status">{notice}</Text>}
  </VStack></Card>;
}
