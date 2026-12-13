import { Button, Card, Collapsible, Dialog, DialogHeader, Heading, HStack, List, ListItem, SegmentedControl, SegmentedControlItem, Selector, Switch, Text, VStack } from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { DEFAULT_MEDIA_CONFIG, EMPTY_MEDIA_STATUS, MEDIA_PLATFORM_NAMES } from '../types/media';
import type { MediaCommand, MediaControlConfig, MediaPlatform } from '../types/media';
import { deleteCachedMusicdlSong, inspectMusicdlCache } from '../services/coreBridge';
import type { LocalSongLibraryInfo, LocalSongSummary, SnapshotStatus } from '../types/protocol';
import type { SaveSettingsHandler } from './SettingsPanels';

export function MediaControlCard({ status, onSaveSettings, onCommand }: {
  status: SnapshotStatus; onSaveSettings: SaveSettingsHandler; onCommand: (command: MediaCommand) => Promise<boolean>;
}) {
  const config = { ...DEFAULT_MEDIA_CONFIG, ...status.advanced_settings.media_control };
  const media = status.media_status ?? EMPTY_MEDIA_STATUS;
  const [setupOpen, setSetupOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const protectedGame = status.game_status !== 'no_game' && !config.allow_deeplink_in_game;
  const thirdPartyEnabled = config.musicdl_bridge_enabled && config.musicdl_auto_play;
  const source = setupOpen || thirdPartyEnabled ? 'musicdl' : 'official';
  const setupDisabled = busy || !config.enabled || protectedGame;
  useEffect(() => { if (config.enabled) void onCommand({ cmd: 'refresh_media_status' }); }, [config.enabled]);
  const act = async (command: MediaCommand) => {
    setBusy(true);
    setNotice('');
    try {
      if (!await onCommand(command)) setNotice('操作失败，请查看系统动态。');
    } finally {
      setBusy(false);
    }
  };
  const save = async (patch: Partial<MediaControlConfig>) => {
    setBusy(true);
    try {
      const saved = await onSaveSettings({ ...status.advanced_settings, media_control: { ...config, ...patch } }, null, null, null);
      setNotice(saved ? '设置已保存。' : '保存失败，请重试。');
    } finally {
      setBusy(false);
    }
  };
  const selectSource = (value: string) => {
    if (value === 'official') {
      setSetupOpen(false);
      if (config.musicdl_auto_play) void save({ musicdl_auto_play: false });
    } else if (media.musicdl_auto_available) {
      void save({ musicdl_bridge_enabled: true, musicdl_auto_play: true });
    } else {
      setSetupOpen(true);
    }
  };
  useEffect(() => {
    if (!setupOpen || !media.musicdl_auto_available || !config.enabled || busy) return;
    setSetupOpen(false);
    if (!thirdPartyEnabled) void save({ musicdl_bridge_enabled: true, musicdl_auto_play: true });
  }, [setupOpen, media.musicdl_auto_available, config.enabled, busy, thirdPartyEnabled]);

  return <Card padding={3}><VStack gap={3}>
    <Heading level={4}>听歌与点歌</Heading>
    <Switch label="启用语音听歌与切歌" value={config.enabled} isDisabled={busy}
      onChange={enabled => void save({ enabled })} />
    <Text type="supporting">直接说「放一首 XXX」「下一首」或「暂停音乐」。这里配置听歌来源。</Text>
    <Heading level={5}>听歌来源</Heading>
    <SegmentedControl label="听歌来源" value={source} onChange={selectSource}
      isDisabled={busy || !config.enabled} layout="fill">
      <SegmentedControlItem value="official" label="正版音乐平台" />
      <SegmentedControlItem value="musicdl" label="第三方来源（musicdl）" />
    </SegmentedControl>
    {source === 'official' ? <VStack gap={2}>
      <Selector label="首选平台" value={config.preferred_player} isDisabled={busy || !config.enabled}
        options={Object.entries(MEDIA_PLATFORM_NAMES).map(([value, label]) => ({ value, label }))}
        onChange={value => { if (value) void save({ preferred_player: value as MediaPlatform }); }} />
      <Text type="supporting">本地歌单未命中时，使用所选平台的客户端或网页找歌。</Text>
    </VStack> : media.musicdl_auto_available ? <Text type="supporting">
      {thirdPartyEnabled ? 'musicdl 已就绪。说出歌名即可在 GameMate 内播放，新歌自动存入本地歌单，按 F9 随时停。' : '正在启用 musicdl。'}
    </Text> : <VStack gap={2}>
      <Text type="supporting">
        {media.musicdl_installed ? '已找到 musicdl 终端，但当前 Python 缺少 musicdl 模块。' : '还没找到 musicdl，安装后可在 GameMate 内直接播放。'}
      </Text>
      <HStack gap={2} wrap="wrap">
        <Button label="一键安装 musicdl" isDisabled={setupDisabled || !!status.pending_tool_approval}
          onClick={() => void act({ cmd: 'install_musicdl' })} />
        <Button label="先去网页听" isDisabled={setupDisabled}
          onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicsquare_demo' } })} />
      </HStack>
    </VStack>}
    {source === 'musicdl' && media.musicdl_auto_available && thirdPartyEnabled && <MusicdlCache />}
    <Collapsible trigger="高级与说明" defaultIsOpen={false}><VStack gap={2}>
      <Switch label="允许游戏内跳转" value={config.allow_deeplink_in_game} isDisabled={busy || !config.enabled}
        onChange={allow_deeplink_in_game => void save({ allow_deeplink_in_game })} />
      <Button label="扫描导入本地歌单" isDisabled={busy || !config.enabled}
        onClick={() => void act({ cmd: 'sync_downloaded_songs' })} />
      <Text wordBreak="break-word">下载与扫描目录：{media.musicdl_download_dir || '检测后显示'}。扫描最多两层 MP3、WAV、FLAC 或 OGG，不覆盖已有音频。</Text>
      {media.detected_players.map(player => <Text key={player.platform}>{MEDIA_PLATFORM_NAMES[player.platform]}：{player.installed ? '已找到协议' : '未找到协议'}</Text>)}
      <Text type="supporting">musicdl：PolyForm Noncommercial 1.0.0；MusicSquare：Apache-2.0。独立上游项目，仅使用有权内容。</Text>
      <HStack gap={2} wrap="wrap">
        <Button label="musicdl 上游项目" size="sm" isDisabled={setupDisabled}
          onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicdl' } })} />
        <Button label="MusicSquare 上游项目" size="sm" isDisabled={setupDisabled}
          onClick={() => void act({ cmd: 'open_recommended_plugin_url', payload: { plugin_id: 'musicsquare' } })} />
      </HStack>
    </VStack></Collapsible>
    {notice && <Text role="status">{notice}</Text>}
  </VStack></Card>;
}

function cachedTrackDescription(song: LocalSongSummary) {
  const credits = song.aliases
    .map((alias) => alias.startsWith(song.title + ' - ') ? alias.slice(song.title.length + 3) : alias)
    .filter((alias) => alias && alias !== song.title);
  const bytes = song.file_size_bytes;
  const size = bytes == null ? '大小未知'
    : bytes >= 1024 * 1024 ? (bytes / (1024 * 1024)).toFixed(1) + ' MiB'
    : Math.ceil(bytes / 1024) + ' KiB';
  return [...new Set(credits), size].join(' · ');
}

const DEFAULT_VISIBLE_SONGS = 5;

function MusicdlCache() {
  const [songs, setSongs] = useState<LocalSongSummary[] | null>(null);
  const [busy, setBusy] = useState(true);
  const [pending, setPending] = useState<LocalSongSummary | null>(null);
  const [notice, setNotice] = useState('');
  const [expanded, setExpanded] = useState(false);

  const applyLibrary = (library: LocalSongLibraryInfo) => {
    if (library.catalog_error) throw new Error(library.catalog_error);
    setSongs(library.songs.filter((song) => song.id.startsWith('musicdl_')));
  };
  const run = async (action: () => Promise<LocalSongLibraryInfo>) => {
    setBusy(true);
    setNotice('');
    try {
      applyLibrary(await action());
      return true;
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error));
      return false;
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => { void run(inspectMusicdlCache); }, []);

  const visibleSongs = songs ? (expanded ? songs : songs.slice(0, DEFAULT_VISIBLE_SONGS)) : [];

  return <VStack gap={2}>
    <HStack gap={2} align="center" wrap="wrap">
      <Heading level={5}>{songs === null ? '已缓存歌曲' : '已缓存歌曲（' + songs.length + ' 首）'}</Heading>
      <Button label="刷新" size="sm" isDisabled={busy} onClick={() => void run(inspectMusicdlCache)} />
    </HStack>
    {songs?.length ? <>
      <List density="compact" hasDividers>
        {visibleSongs.map((song) => <ListItem key={song.id} label={song.title} description={cachedTrackDescription(song)}
          endContent={<Button label="删除" size="sm" isDisabled={busy} onClick={() => setPending(song)} />} />)}
      </List>
      {songs.length > DEFAULT_VISIBLE_SONGS && (
        <Button
          variant="ghost"
          size="sm"
          label={expanded ? '收起歌曲列表' : `展开全部（共 ${songs.length} 首）`}
          onClick={() => setExpanded((prev) => !prev)}
        />
      )}
    </> : songs !== null ? <Text type="supporting">暂无缓存歌曲。</Text> : busy ? <Text type="supporting">正在读取缓存歌曲…</Text> : null}
    {notice && <Text role="status">{notice}</Text>}
    {pending && <Dialog isOpen purpose="required"
      onOpenChange={(open) => { if (!open && !busy) setPending(null); }}>
      <VStack gap={3}>
        <DialogHeader title={'删除「' + pending.title + '」？'} />
        <Text>将移除歌单记录和该缓存音频文件。</Text>
        {notice && <Text role="status">{notice}</Text>}
        <HStack gap={2} justify="end">
          <Button label="取消" isDisabled={busy} onClick={() => setPending(null)} />
          <Button label="确认删除" variant="destructive" isLoading={busy} onClick={async () => {
            if (await run(() => deleteCachedMusicdlSong(pending.id))) setPending(null);
          }} />
        </HStack>
      </VStack>
    </Dialog>}
  </VStack>;
}
