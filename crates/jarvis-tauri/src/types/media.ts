export type MediaPlatform = 'auto' | 'netease' | 'qq_music' | 'spotify';
export type MediaAction = 'play' | 'pause' | 'toggle_play_pause' | 'next' | 'previous' | 'now_playing';
export interface MediaControlConfig {
  enabled: boolean;
  preferred_player: MediaPlatform;
  allow_deeplink_in_game: boolean;
}
export interface MediaStatus {
  available: boolean;
  playing: boolean;
  title: string;
  artist: string;
  source_app: string;
  detected_players: { platform: MediaPlatform; installed: boolean }[];
}
export type MediaCommand =
  | { cmd: 'media_control'; payload: { action: MediaAction } }
  | { cmd: 'play_external_song'; payload: { query: string; platform?: MediaPlatform | null } }
  | { cmd: 'refresh_media_status' };
export const DEFAULT_MEDIA_CONFIG: MediaControlConfig = {
  enabled: true, preferred_player: 'auto', allow_deeplink_in_game: false,
};
export const EMPTY_MEDIA_STATUS: MediaStatus = {
  available: false, playing: false, title: '', artist: '', source_app: '', detected_players: [],
};
export const MEDIA_PLATFORM_NAMES: Record<MediaPlatform, string> = {
  auto: '自动（网易云 → Spotify → QQ 网页）', netease: '网易云音乐', qq_music: 'QQ 音乐（网页）', spotify: 'Spotify',
};
