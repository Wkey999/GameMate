import { Button, Card, Heading, HStack, Selector, Switch, Text, TextInput, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { isTauri } from '../theme/native';
import { DEFAULT_MEDIA_CONFIG, EMPTY_MEDIA_STATUS, MEDIA_PLATFORM_NAMES } from '../types/media';
import type { MediaCommand, MediaControlConfig, MediaPlatform } from '../types/media';
import type { SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

export function MediaControlCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler;
  onCommand: (command: MediaCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_MEDIA_CONFIG, ...status.advanced_settings.media_control };
  const media = status.media_status ?? EMPTY_MEDIA_STATUS;
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const preview = !isTauri();
  const protectedGame = status.game_status !== 'no_game' && !config.allow_deeplink_in_game;
  const receipt = status.recent_qa.find((item) => item.id.startsWith('media-receipt-'))?.answer;
  useEffect(() => { if (config.enabled) void onCommand({ cmd: 'refresh_media_status' }); }, [config.enabled]);
  const save = async (patch: Partial<MediaControlConfig>) => {
    setBusy(true); setNotice('');
    try {
      const ok = await onSaveSettings({ ...status.advanced_settings, media_control: { ...config, ...patch } }, null, null, null);
      setNotice(ok ? '音乐播控设置已保存。' : '保存失败，请重试。');
    } finally { setBusy(false); }
  };
  const act = async (command: MediaCommand) => {
    setBusy(true); setNotice('');
    try { if (!await onCommand(command)) setNotice('操作失败，请查看错误提示。'); }
    finally { setBusy(false); }
  };
  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>官方正版通道</Heading>
    <Text type="supporting" size="sm">用系统媒体控制（SMTC）切歌或暂停。网易云协议可用时先尝试歌曲 ID 直达并请求播放，失败回退搜索；Spotify 搜索与 QQ 网页搜索需自行选择播放。</Text>
    {preview && <Text size="sm" role="status">浏览器预览：未检测本机播放器，不会打开搜索页或控制真实播放。</Text>}
    <Switch label="启用外部音乐播控" value={config.enabled} isDisabled={busy} onChange={(enabled) => void save({ enabled })} />
    <Switch label="允许游戏内切出到播放器或网页" value={config.allow_deeplink_in_game} isDisabled={busy || !config.enabled}
      description="搜索页可能抢走游戏焦点；关闭时仍可使用系统切歌、播放和暂停。"
      onChange={(allow_deeplink_in_game) => void save({ allow_deeplink_in_game })} />
    <Selector label="首选音乐平台" value={config.preferred_player} isDisabled={busy || !config.enabled}
      options={Object.entries(MEDIA_PLATFORM_NAMES).map(([value, label]) => ({ value, label }))}
      onChange={(value) => { if (value) void save({ preferred_player: value as MediaPlatform }); }} />
    <VStack gap={1}>
      <Text size="sm">{media.available ? media.playing ? '正在播放' : '已暂停' : '暂无可用系统媒体会话'}</Text>
      <Text size="sm" wordBreak="break-word">曲名：{media.title || '—'}</Text>
      <Text size="sm" wordBreak="break-word">歌手：{media.artist || '—'}</Text>
      <Text size="sm" type="supporting" wordBreak="break-word">来源：{media.source_app || '—'}</Text>
    </VStack>
    <HStack gap={2} wrap="wrap">
      <Button label="上一首" size="sm" isDisabled={busy || !config.enabled || !media.available} onClick={() => void act({ cmd: 'media_control', payload: { action: 'previous' } })} />
      <Button label={media.playing ? '暂停' : '播放'} size="sm" isDisabled={busy || !config.enabled || !media.available} onClick={() => void act({ cmd: 'media_control', payload: { action: 'toggle_play_pause' } })} />
      <Button label="下一首" size="sm" isDisabled={busy || !config.enabled || !media.available} onClick={() => void act({ cmd: 'media_control', payload: { action: 'next' } })} />
      <Button label="刷新媒体状态" size="sm" isDisabled={busy || !config.enabled} onClick={() => void act({ cmd: 'refresh_media_status' })} />
    </HStack>
    <VStack gap={1}>
      {(['netease', 'spotify'] as const).map((platform) => {
        const detected = media.detected_players.find((item) => item.platform === platform);
        return <Text key={platform} size="sm" type="supporting">{MEDIA_PLATFORM_NAMES[platform]}：{preview ? '预览未检测' : !detected ? '尚未检测协议' : detected.installed ? '已检测到搜索协议' : '未检测到协议，使用网页搜索'}</Text>;
      })}
      <Text size="sm" type="supporting">QQ 音乐：始终使用网页搜索兜底。系统播控需要播放器上报 SMTC 会话。</Text>
    </VStack>
    {protectedGame && <Text size="sm" role="status">游戏内暂不打开搜索页。可以切歌、暂停，或在上方允许游戏内跳转。</Text>}
    <TextInput label="手动输入试播歌名或歌手" value={query} onChange={setQuery} isDisabled={busy || !config.enabled} />
    <Button label="点歌（直达或打开搜索）" isDisabled={busy || !config.enabled || !query.trim() || protectedGame}
      onClick={() => void act({ cmd: 'play_external_song', payload: { query } })} />
    {(notice || receipt) && <Text size="sm" role="status" wordBreak="break-word">{notice || receipt}</Text>}
  </VStack></Card>;
}
