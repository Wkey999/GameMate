export type MediaPlatform = 'auto' | 'netease' | 'qq_music' | 'spotify' | 'lx_music';
export type MediaAction = 'play' | 'pause' | 'stop' | 'toggle_play_pause' | 'next' | 'previous' | 'now_playing';
export interface MediaControlConfig {
  enabled: boolean;
  preferred_player: MediaPlatform;
  allow_deeplink_in_game: boolean;
  musicdl_bridge_enabled: boolean;
  musicdl_auto_play: boolean;
}
export interface MediaStatus {
  available: boolean;
  playing: boolean;
  title: string;
  artist: string;
  source_app: string;
  detected_players: { platform: MediaPlatform; installed: boolean }[];
  musicdl_installed: boolean;
  musicdl_auto_available: boolean;
  musicdl_download_dir?: string | null;
}
export type MediaCommand =
  | { cmd: 'install_musicdl' }
  | { cmd: 'media_control'; payload: { action: MediaAction } }
  | { cmd: 'play_external_song'; payload: { query: string; platform?: MediaPlatform | null } }
  | { cmd: 'refresh_media_status' }
  | { cmd: 'launch_musicdl_download'; payload: { query: string } }
  | { cmd: 'sync_downloaded_songs' }
  | { cmd: 'open_recommended_plugin_url'; payload: { plugin_id: 'musicdl' | 'musicsquare' | 'musicsquare_demo' } };
export const DEFAULT_MEDIA_CONFIG: MediaControlConfig = {
  enabled: true, preferred_player: 'auto', allow_deeplink_in_game: false, musicdl_bridge_enabled: false, musicdl_auto_play: false,
};
export const EMPTY_MEDIA_STATUS: MediaStatus = {
  available: false, playing: false, title: '', artist: '', source_app: '', detected_players: [], musicdl_installed: false, musicdl_auto_available: false,
};
export const MEDIA_PLATFORM_NAMES: Record<MediaPlatform, string> = {
  auto: '自动（网易云 → Spotify → QQ 网页）', netease: '网易云音乐', qq_music: 'QQ 音乐（网页）', spotify: 'Spotify', lx_music: '洛雪音乐（LX Music）',
};
