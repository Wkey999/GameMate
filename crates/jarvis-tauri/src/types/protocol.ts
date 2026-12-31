export type ListeningMode = 'auto_jarvis' | 'wake_name_only' | 'push_to_talk';

export type PersonaTone =
  | 'pure_tool'
  | 'gentle_buddy'
  | 'tsundere_tease'
  | 'savage_roast'
  | 'claude_gentle'
  | 'qwen_lively'
  | 'gemini_quirky'
  | 'glm_fox'
  | 'kimi_moon'
  | 'llama_sleepy'
  | 'thanos_bro'
  | 'custom';

export type SpoilerPolicy = 'progressive_anti_trap' | 'direct_full';

export type AsrRuntimeMode = 'local_cpu_low_priority' | 'cloud_light_fallback' | 'cloud_only';

export type VoicePhase =
  | 'idle'
  | 'listening'
  | 'transcribing'
  | 'retrieving'
  | 'preparing_speech'
  | 'speaking'
  | 'interrupted';

export interface LocalSongSummary {
  id: string;
  title: string;
  aliases: string[];
  easter_egg_triggers: string[];
  game_filter: string[];
  passive_death_trigger_at: number | null;
  audio_ready: boolean;
  file_size_bytes?: number | null;
  resolved_file_name: string | null;
  expected_file_name?: string | null;
  default_file: string;
  intro_line: string;
  cooldown_secs: number;
  passive_intro_line: string;
}

export interface LocalSongUpsertRequest {
  id: string;
  title: string;
  aliases: string[];
  default_file: string;
  intro_line: string;
  easter_egg_triggers: string[];
  game_filter: string[];
  cooldown_secs: number;
  passive_death_trigger_at: number | null;
  passive_intro_line: string;
}

export interface LocalSongLibraryInfo {
  active_dir: string | null;
  default_dir: string | null;
  catalog_exists: boolean;
  catalog_error: string | null;
  fallback_filename_mode: boolean;
  songs: LocalSongSummary[];
}

export interface AppUpdateInfo {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_title: string;
  release_url: string;
  notes_preview: string;
  installer_name: string | null;
  published_at?: string | null;
  installer_url?: string | null;
}

export interface AudioConfig {
  bgm_volume_percent?: number;
  mode: ListeningMode;
  wake_name: string;
  audio_ducking_enabled: boolean;
  ducking_percent: number;
  earcon_enabled: boolean;
  auto_protect_coop_voice: boolean;
  ptt_hotkey: string;
  stop_hotkey: string;
}

export interface CustomCompanion {
  name: string;
  fish_voice_id: string;
  artwork_id: string;
}

export interface PersonaConfig {
  tone: PersonaTone;
  custom_companion?: CustomCompanion;
  spoiler_policy: SpoilerPolicy;
  death_tease_enabled: boolean;
  death_tease_cooldown_secs: number;
  proactive_radar_enabled?: boolean;
  proactive_radar_range_m?: number;
  proactive_companion_preset?: 'Quiet' | 'Natural' | 'Lively' | 'Custom';
  hourly_chime_enabled?: boolean;
  idle_companion_enabled?: boolean;
  idle_interval_mins?: number;
  recommend_music?: boolean;
  recommend_news?: boolean;
  casual_chat?: boolean;
  quiet_hours_enabled?: boolean;
  quiet_start_hour?: number;
  quiet_end_hour?: number;
  idle_banter_enabled?: boolean;
  idle_banter_after_secs?: number;
  pickup_intro_enabled?: boolean;
  /** 是否开启随《鸣潮》附着自动就绪的方块对决指导（持久化偏好）。 */
  auto_wuwa_dice_enabled?: boolean;
}

export interface ApiProviderConfig {
  base_url: string;
  vision_model: string;
  tts_provider: string;
  tts_base_url: string;
  tts_model: string;
  tts_voice: string;
  bailian_workspace_id?: string;
  bailian_voice_map_path?: string;
  bailian_voice_ids?: Record<string, string>;
  character_voice_overrides: Record<string, string>;
  character_voice_bindings?: Record<string, Record<string, string>>;
  character_voice_providers?: Record<string, 'fish' | 'bailian'>;
  tts_api_key_configured: boolean;
  asr_mode: AsrRuntimeMode;
  asr_base_url: string;
  asr_model: string;
  asr_api_key_configured: boolean;
  siliconflow_key_configured?: boolean;
  deepseek_key_configured?: boolean;
  api_key_configured: boolean;
}

export interface SaveIntegrationConfig {
  auto_detect_steam_vdf: boolean;
  elden_ring_save_path: string;
  phantom_blade_zero_save_dir: string;
  elden_ring_mod_launcher_path?: string;
  pvp_auto_sleep_enabled: boolean;
  live_search_whitelist_enabled: boolean;
}

export interface DesktopPluginsConfig {
  enabled: boolean;
  weather_enabled: boolean;
  weather_city: string;
  pot_port: number;
}

export interface DesktopPluginDetection {
  process_running?: boolean;
  id: string;
  name: string;
  available: boolean;
  path?: string | null;
}

export interface ModEntry {
  file_name: string;
  enabled: boolean;
  size_bytes: number;
  suspected_crash?: boolean;
}

export interface MinecraftPack {
  name?: string;
  name_source?: string;
  directory: string;
  version: string;
  loader: string;
  mod_count: number;
  chapters: number;
  engine: string;
  notice: string;
  mods_entries?: ModEntry[];
}

export interface AdvancedSettings {
  save_backup_source?: string | null;
  minecraft_instance_dir?: string | null;
  mcp?: import('./mcp').McpConfig;
  media_control?: import('./media').MediaControlConfig;
  external_agents?: ExternalAgentsConfig;
  desktop_plugins?: DesktopPluginsConfig;
  player_preferences?: string;
  auto_memory_enabled?: boolean;
  api: ApiProviderConfig;
  save: SaveIntegrationConfig;
}

export type GameAttachStatus =
  | { no_game: null }
  | 'no_game'
  | {
      attached: {
        game_id: string;
        display_name: string;
        save_tier: string;
      };
    }
  | {
      paused_for_pvp: {
        process_name: string;
      };
    };

export type QaFailure =
  | 'missing_key' | 'key_unreadable' | 'authentication' | 'balance' | 'service_access'
  | 'rate_limited' | 'service_unavailable' | 'connection' | 'request_failed'
  | 'empty_reply' | 'speech_recognition';

export interface NewsReference {
  title: string;
  source: string;
  published_date: string;
  url: string;
  official: boolean;
  cached: boolean;
  fetched_at: number;
}

export interface QaEvidenceRecord {
  id: string;
  timestamp_ms: number;
  question: string;
  answer: string;
  screenshot_thumb_path: string | null;
  evidence_sources: string[];
  first_token_ms: number;
  latency?: {
    asr_ms: number | null;
    reply_ready_ms: number;
    playback_start_ms: number | null;
    fish_streaming?: boolean;
  } | null;
  refused: boolean;
  failure?: QaFailure | null;
  news_references?: NewsReference[];
  /** 该条消息的发言角色；旧记录缺失时回退到当前出战角色。 */
  persona_tone?: PersonaTone | null;
}

export interface SaveProgressSummary {
  game_id: string;
  character_name: string | null;
  character_level: number | null;
  playtime_minutes: number | null;
  region_name: string | null;
  recent_graces_or_checkpoints: string[];
  key_flags: string[];
  source_file: string | null;
  summary_line: string;
}

export interface FishVoiceOption {
  id: string;
  label: string;
  recommended?: boolean;
}

export interface NearbyThreatInfo {
  chr_id: number;
  name: string;
  distance_m: number;
  bearing: string;
  vertical_hint: string | null;
  hp: number;
  max_hp: number;
  is_boss: boolean;
  entity_key: string;
}

export interface LiveTelemetrySnapshot {
  game_id: string;
  source: string;
  timestamp_ms: number;
  map_id_str: string | null;
  region_name: string | null;
  block_pos: [number, number, number] | null;
  world_pos: [number, number, number] | null;
  yaw?: number | null;
  hp: number | null;
  max_hp: number | null;
  fp: number | null;
  max_fp: number | null;
  in_combat: boolean;
  last_grace_name: string | null;
  active_boss_name: string | null;
  active_boss_hp_ratio: number | null;
  nearby_threats?: NearbyThreatInfo[];
  summary_line: string;
}

export interface EnvironmentHealthReport {
  api_key_ready: boolean;
  mod_launcher_ready: boolean;
  mod_dll_ready: boolean;
  telemetry_live: boolean;
  save_synced: boolean;
  voice_cache_ready: boolean;
  boss_db_count: number;
  quest_db_count: number;
  item_db_count?: number;
}

export interface MemorySuggestion {
  id: string;
  text: string;
}

export type MemoryKind = 'profile' | 'fact' | 'event';
export interface MemoryItem {
  id: string;
  text: string;
  kind: MemoryKind;
  source: 'auto' | 'manual' | 'migration';
  source_turn_id: string | null;
  created_at_ms: number;
  updated_at_ms: number;
  last_used_ms: number | null;
  hits: number;
}

export interface PendingReminder {
  id: string;
  kind: 'user_promise' | 'boss_followup';
  text: string;
  due_at_ms: number;
}

export type MemoryCommand =
  | { cmd: 'list_memories' }
  | { cmd: 'add_memory'; payload: { text: string; kind: MemoryKind } }
  | { cmd: 'update_memory'; payload: { id: string; text: string; kind: MemoryKind } }
  | { cmd: 'delete_memory'; payload: { id: string } }
  | { cmd: 'purge_memories' };

/** 本地识别（SenseVoice sidecar）状态：缺失必须可见，不允许静默降级。 */
export type LocalAsrState =
  | { kind: 'disabled' }
  | { kind: 'spawning' }
  | { kind: 'ready' }
  | { kind: 'worker_missing' }
  | { kind: 'model_missing' }
  | { kind: 'interpreter_missing' }
  | { kind: 'model_downloading'; received: number; total: number }
  | { kind: 'model_verifying' }
  | { kind: 'model_corrupted' }
  | { kind: 'start_failed'; reason: string }
  | { kind: 'crashed' };

export type LocalAsrKind =
  | 'disabled'
  | 'spawning'
  | 'ready'
  | 'worker_missing'
  | 'model_missing'
  | 'interpreter_missing'
  | 'model_downloading'
  | 'model_verifying'
  | 'model_corrupted'
  | 'start_failed'
  | 'crashed';

export function localAsrKind(state: LocalAsrState | undefined | null): LocalAsrKind {
  if (!state) return 'worker_missing';
  // 兼容旧快照（纯字符串）与新快照（{kind:...}）。
  return (typeof state === 'string' ? state : state.kind) as LocalAsrKind;
}

export interface LocalAsrStatus {
  state: LocalAsrState;
  detail: string;
  worker_path?: string | null;
  model_path?: string | null;
}

/** 模型下载进度（Tauri 事件 `model-download-progress`）。 */
export interface ModelDownloadProgress {
  file: string;
  source: string;
  received: number;
  total: number;
  overall_received: number;
  overall_total: number;
  bytes_per_sec: number;
  eta_secs: number;
}

export interface ModelDownloadFinished {
  ok: boolean;
  message: string;
}

export interface ConversationArchive {
  id: number;
  title: string;
  updated_at_ms: number;
}

export interface GameNote {
  revision: number;
  game_id: string;
  progress: string;
  goal: string;
  source: string;
  updated_ms: number;
  completed: boolean;
  muted: boolean;
  diagnostic?: string;
}
export interface SnapshotStatus {
  announcer?: import('./announcer').AnnouncerState;
  dice_auto?: DiceAuto;
  dice?: DiceReport | null;
  continuity?: GameNote | null;
  minecraft_pack?: MinecraftPack | null;
  mcp_statuses?: import('./mcp').McpServerStatus[];
  mcp_revision?: number;
  media_status?: import('./media').MediaStatus;
  agent_revision?: number;
  agent_detections?: AgentDetection[];
  plugin_detections?: DesktopPluginDetection[];
  agent_tasks?: AgentTask[];
  pending_tool_approval?: PendingToolApproval | null;
  running: boolean;
  game_status: GameAttachStatus;
  hdr_tonemap_active: boolean;
  coop_voice_active: boolean;
  last_capture_summary: string | null;
  voice_phase: VoicePhase;
  mic_level: number;
  cpu_percent_estimate: number;
  vram_mb: number;
  audio_config: AudioConfig;
  persona_config: PersonaConfig;
  advanced_settings: AdvancedSettings;
  save_summary: SaveProgressSummary | null;
  live_telemetry?: LiveTelemetrySnapshot | null;
  wiki_entry_count: number;
  death_count: number;
  conversation_turns: number;
  conversation_revision: number;
  conversation_archives: ConversationArchive[];
  memory_suggestion?: MemorySuggestion | null;
  memories?: MemoryItem[];
  pending_reminders?: PendingReminder[];
  memories_migrated?: boolean;
  mimo_master_personas: string[];
  fish_voice_options?: Record<string, FishVoiceOption[]>;
  bailian_voice_personas?: string[];
  effective_voice?: string | null;
  effective_voice_key_ready?: boolean;
  last_tts_notice?: string | null;
  last_launcher_notice?: string | null;
  prewarm_cached_count?: number;
  prewarm_total_count?: number;
  env_health?: EnvironmentHealthReport;
  local_asr?: LocalAsrStatus;
  recent_qa: QaEvidenceRecord[];
  system_activities: SystemActivityItem[];
}

export type CoreCommand =
  | import('./announcer').AnnouncerCommand
  | { cmd: 'dice_auto'; payload: boolean }
  | { cmd: 'dismiss_dice'; payload: number }
  | { cmd: 'dice'; payload: DiceBoard }
  | { cmd: 'continuity'; payload: { revision: number; game_id: string; action: string; progress?: string; goal?: string } }
  | { cmd: 'bind_offline_game'; payload: { executable: string | null; name: string } }
  | { cmd: 'request_save_backup' | 'open_save_backups' }
  | AgentCommand
  | import('./mcp').McpCommand
  | import('./media').MediaCommand
  | { cmd: 'detect_desktop_plugins' }
  | { cmd: 'open_desktop_plugin_url'; payload: { plugin_id: string } }
  | { cmd: 'install_desktop_plugin'; payload: { plugin_id: string } }
  | { cmd: 'configure_bailian_tts'; payload: { new_tts_api_key: string | null; voice_map_json: string | null; persona?: PersonaTone } }
  | { cmd: 'start_session' }
  | { cmd: 'stop_session' }
  | { cmd: 'update_weather_city'; payload: string }
  | { cmd: 'update_audio_config'; payload: AudioConfig }
  | { cmd: 'update_persona_config'; payload: PersonaConfig }
  | {
      cmd: 'update_advanced_settings';
      payload: {
        settings: AdvancedSettings;
        new_api_key: string | null;
        new_deepseek_api_key?: string | null;
        new_tts_api_key?: string | null;
        new_asr_api_key?: string | null;
        bailian_voice_map_json?: string | null;
      };
    }
  | { cmd: 'interrupt_speech' }
  | { cmd: 'preview_local_song'; payload: { song_id: string } }
  | { cmd: 'clear_conversation' }
  | { cmd: 'open_conversation_archive'; payload: number }
  | { cmd: 'delete_conversation_archive'; payload: number }
  | { cmd: 'cancel_reminder'; payload: string }
  | { cmd: 'update_player_preferences'; payload: string }
  | MemoryCommand
  | { cmd: 'resolve_memory_suggestion'; payload: { id: string; accept: boolean } }
  | {
      cmd: 'ask_text_question';
      payload: {
        question: string;
        include_screenshot: boolean;
        image_base64?: string;
      };
    }
  | { cmd: 'ask_preparation_question'; payload: {
      request_id: string;
      question: string;
      history: [string, string][];
      report: [string, string][];
      speak: boolean;
      local_fallback: string | null;
    } }
  | { cmd: 'test_earcon' }
  | { cmd: 'test_screen_capture' }
  | { cmd: 'test_death_tease' }
  | { cmd: 'preview_persona_voice'; payload?: { persona_id?: string | null } }
  | { cmd: 'prewarm_persona_voice_cache' }
  | { cmd: 'clear_persona_voice_cache' }
  | { cmd: 'sync_save_now' }
  | { cmd: 'reload_knowledge_base' }
  | { cmd: 'launch_elden_ring_mod' }
  | { cmd: 'probe_local_asr' }
  | { cmd: 'start_mic_check' | 'cancel_mic_check'; payload: {request_id: string} }
  | { cmd: 'toggle_minecraft_mod'; payload: { file_name: string; enable: boolean } }
  | { cmd: 'get_snapshot_status' };

export type SystemActivityKind = 'media' | 'agent' | 'mcp' | 'desktop' | 'extension';
export interface SystemActivityItem { id: string; timestamp_ms: number; kind: SystemActivityKind; summary: string; detail?: string | null; action_hint?: string | null; task_id?: string | null; output_path?: string | null }

export interface MusicLyricSnapshot {
  active: boolean;
  paused: boolean;
  title: string;
  artist: string;
  current_line: string;
  next_line: string | null;
}

export interface MicCheck {
  request_id: string;
  phase: 'listening' | 'speaking' | 'recognizing' | 'passed' | 'mismatch' | 'cloud_skipped'
    | 'missing_model' | 'unavailable' | 'silent' | 'weak' | 'noise' | 'asr_failed' | 'cancelled';
  level: number;
  peak: number;
  remaining: number;
  device: string;
}

export type CoreEvent =
  | { event: 'announcer_state_changed'; payload: import('./announcer').AnnouncerState }
  | { event: 'plugin_install_stage'; payload: { plugin_id: string; component: string } }
  | { event: 'mic_check'; payload: MicCheck }
  | { event: 'system_activity_added'; payload: SystemActivityItem }
  | { event: 'media_status_changed'; payload: import('./media').MediaStatus }
  | { event: 'music_lyric_changed'; payload: MusicLyricSnapshot }
  | { event: 'agent_tasks_changed'; payload: { revision: number; tasks: AgentTask[]; pending: PendingToolApproval | null; detections: AgentDetection[] } }
  | { event: 'minecraft_pack_changed'; payload: MinecraftPack }
  | { event: 'mcp_status_changed'; payload: { revision: number; statuses: import('./mcp').McpServerStatus[] } }
  | { event: 'preparation_answered'; payload: { request_id: string; reply: { Ok: string } | { Err: string } } }
  | { event: 'conversation_turns_changed'; payload: number }
  | { event: 'conversation_changed'; payload: Pick<SnapshotStatus,
      'conversation_revision' | 'conversation_turns' | 'conversation_archives' | 'recent_qa'> }
  | { event: 'conversation_storage_failed' }
  | { event: 'conversation_storage_recovered' }
  | { event: 'memory_suggestion_changed'; payload: MemorySuggestion | null }
  | { event: 'dice_auto_changed'; payload: DiceAuto }
  | { event: 'dice_dismissed'; payload: number }
  | { event: 'dice_changed'; payload: DiceReport }
  | { event: 'continuity_changed'; payload: GameNote | null }
  | { event: 'continuity_notice'; payload: { game_id: string; text: string } }
  | { event: 'memories_changed'; payload: MemoryItem[] }
  | { event: 'reminders_changed'; payload: PendingReminder[] }
  | { event: 'player_preferences_updated'; payload: string }
  | { event: 'game_state_changed'; payload: GameAttachStatus }
  | {
      event: 'save_synced';
      payload: {
        game_id: string;
        summary: string;
        synced_at_ms: number;
      };
    }
  | { event: 'telemetry_updated'; payload: LiveTelemetrySnapshot | null }
  | {
      event: 'voice_phase_changed';
      payload: {
        phase: VoicePhase;
        mic_level: number;
      };
    }
  | {
      event: 'diagnostics_updated';
      payload: {
        hdr_tonemap_active: boolean;
        coop_voice_active: boolean;
        last_capture_summary: string | null;
        last_tts_notice?: string | null;
  last_launcher_notice?: string | null;
        prewarm_cached_count?: number;
        prewarm_total_count?: number;
      };
    }
  | { event: 'qa_completed'; payload: QaEvidenceRecord }
  | { event: 'media_chat_updated'; payload: QaEvidenceRecord }
  | { event: 'qa_playback_started'; payload: { id: string; playback_start_ms: number; fish_streaming?: boolean } };
export type { CustomAgentSpec, ExternalAgentsConfig } from './agents';
export * from './announcer';
import type { AgentCommand, AgentDetection, AgentTask, ExternalAgentsConfig, PendingToolApproval } from './agents';

export type DiceAuto = {
  enabled: boolean;
  message: string;
  voice_error: boolean;
  active?: boolean;
  cue?: string;
  /** companion / sapi / none */
  voice_source?: string;
};
export type DiceBoard = {
 faces:string; mode:string; outside?:number|null; bank?:number|null; own?:number|null; enemy?:number|null;
 settle?:boolean; full_stop?:boolean|null; disabled?:boolean; laurel?:number|null; star?:number|null; weights?:number[]; capture?:boolean;
};
export type DiceReport = {board: DiceBoard; text:string; spoken?:string; at:number; preview:boolean};
