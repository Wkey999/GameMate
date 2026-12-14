import { invoke } from '@tauri-apps/api/core';
import { emitTo, listen } from '@tauri-apps/api/event';
import { isTauri } from '../theme/native';
import { DEFAULT_EXTERNAL_AGENTS } from '../types/agents';
import { DEFAULT_MCP } from '../types/mcp';
import { DEFAULT_MEDIA_CONFIG, EMPTY_MEDIA_STATUS } from '../types/media';
import type { Agent, AgentTask } from '../types/agents';
import type {
  AppUpdateInfo,
  LocalSongLibraryInfo,
  LocalSongUpsertRequest,
  ConversationArchive,
  CoreCommand,
  CoreEvent,
  MemoryCommand,
  ModelDownloadFinished,
  ModelDownloadProgress,
  SnapshotStatus,
  SystemActivityItem,
} from '../types/protocol';

export const pickMinecraftInstance = pickDirectory;
export function pickDirectory(): Promise<string | null> {
  return invoke<string | null>('pick_directory_dialog');
}

export async function toggleMinecraftMod(
  fileName: string,
  enable: boolean,
): Promise<SnapshotStatus> {
  if (!isTauri()) {
    return DEFAULT_FALLBACK_STATUS;
  }
  return invoke<SnapshotStatus>('toggle_minecraft_mod', {
    fileName,
    enable,
  });
}

const DEFAULT_FALLBACK_STATUS: SnapshotStatus = {
  mcp_statuses: [], mcp_revision: 0,
  media_status: structuredClone(EMPTY_MEDIA_STATUS),
  running: false,
  game_status: 'no_game',
  hdr_tonemap_active: false,
  coop_voice_active: false,
  last_capture_summary: null,
  voice_phase: 'idle',
  mic_level: 0,
  cpu_percent_estimate: 0.2,
  vram_mb: 0,
  audio_config: {
    mode: 'auto_jarvis',
    wake_name: '贾维斯',
    audio_ducking_enabled: true,
    ducking_percent: 35,
    bgm_volume_percent: 28,
    earcon_enabled: true,
    auto_protect_coop_voice: true,
    ptt_hotkey: 'F8',
    stop_hotkey: 'F9',
  },
  persona_config: {
    tone: 'tsundere_tease',
    spoiler_policy: 'progressive_anti_trap',
    death_tease_enabled: false,
    death_tease_cooldown_secs: 300,
  },
  advanced_settings: {
    minecraft_instance_dir: null,
    mcp: structuredClone(DEFAULT_MCP),
    media_control: { ...DEFAULT_MEDIA_CONFIG },
    external_agents: { ...DEFAULT_EXTERNAL_AGENTS },
    auto_memory_enabled: true,
    api: {
      base_url: 'https://api.siliconflow.cn/v1',
      vision_model: 'deepseek-ai/DeepSeek-V4.1-Flash',
      tts_provider: 'local-sapi',
      tts_base_url: '',
      tts_model: '',
      tts_voice: 'auto',
      bailian_workspace_id: '',
      bailian_voice_map_path: '',
      character_voice_overrides: {},
      character_voice_bindings: {},
      tts_api_key_configured: false,
      asr_mode: 'local_cpu_low_priority',
      asr_base_url: 'https://api.siliconflow.cn/v1',
      asr_model: 'FunAudioLLM/SenseVoiceSmall',
      asr_api_key_configured: false,
      api_key_configured: false,
    },
    save: {
      auto_detect_steam_vdf: true,
      elden_ring_save_path: '',
      phantom_blade_zero_save_dir: '',
      elden_ring_mod_launcher_path: 'D:\\ModEngine-2.1.0.0-win64\\launchmod_eldenring.bat',
      pvp_auto_sleep_enabled: true,
      live_search_whitelist_enabled: true,
    },
  },
  save_summary: null,
  wiki_entry_count: 13,
  death_count: 0,
  conversation_turns: 0,
  conversation_revision: 0,
  conversation_archives: [],
  pending_reminders: [],
  mimo_master_personas: [],
  fish_voice_options: {},
  bailian_voice_personas: [],
  prewarm_cached_count: 0,
  prewarm_total_count: 0,
  local_asr: {
    state: { kind: 'ready' },
    detail: '本地识别就绪 · 断网也能用',
    worker_path: null,
    model_path: null,
  },
  recent_qa: [],
  system_activities: [],
  agent_detections: [],
  plugin_detections: [],
  agent_tasks: [],
  pending_tool_approval: null,
};

let browserPreviewState: SnapshotStatus = structuredClone(DEFAULT_FALLBACK_STATUS);
let previewReceiptSequence = 0;
// Synthetic browser-only values. Desktop output never enters preview state or network calls.
const previewAgentOutputs = new Map<string, string>();
const previewCoreSubscribers = new Set<(event: CoreEvent) => void>();
export const activityPreviewEffects = { copied: '', opened: [] as string[], requests: [] as string[], failCopy: false, failOpen: false, failOutput: false };
export function setActivityPreviewOutputs(outputs: Record<string, string>, tasks?: AgentTask[], items?: SystemActivityItem[]): void {
  if (isTauri()) throw new Error('preview_only');
  previewAgentOutputs.clear();
  for (const [id, output] of Object.entries(outputs)) previewAgentOutputs.set(id, output);
  if (tasks) browserPreviewState.agent_tasks = structuredClone(tasks);
  if (items) browserPreviewState.system_activities = structuredClone(items);
  Object.assign(activityPreviewEffects, { copied: '', opened: [], requests: [], failCopy: false, failOpen: false, failOutput: false });
  if (tasks) {
    for (const task of tasks) browserPreviewActivitySeen.add(`${task.id}-${task.state}`);
    browserPreviewState.agent_revision = (browserPreviewState.agent_revision ?? 0) + 1;
    for (const receive of previewCoreSubscribers) receive({ event: 'agent_tasks_changed', payload: {
      revision: browserPreviewState.agent_revision, tasks: structuredClone(tasks), pending: null, detections: [],
    } });
  }
  for (const item of items ?? []) for (const receive of previewCoreSubscribers) receive({ event: 'system_activity_added', payload: structuredClone(item) });
}
export async function getAgentTaskOutput(taskId: string): Promise<string | null> {
  if (isTauri()) return invoke('get_agent_task_output', { taskId });
  activityPreviewEffects.requests.push(taskId);
  if (activityPreviewEffects.failOutput) throw new Error('无法读取帮手结果，请稍后重试。');
  const task = browserPreviewState.agent_tasks?.find(task => task.id === taskId);
  if (!task || !['succeeded', 'failed'].includes(task.state)) return null;
  return previewAgentOutputs.get(taskId) ?? null;
}
export async function openAgentSavedFile(taskId: string): Promise<void> {
  if (isTauri()) return invoke('open_agent_saved_file', { taskId });
  if (activityPreviewEffects.failOpen) throw new Error('保存的文件已删除或无法访问。');
  const task = browserPreviewState.agent_tasks?.find(t => t.id === taskId);
  const receipt = browserPreviewState.system_activities.find(i => i.task_id === taskId && i.output_path);
  if (!(task?.state === 'succeeded' && task.output_path) && !receipt) throw new Error('这项任务没有已保存的文件。');
  activityPreviewEffects.opened.push(taskId);
}
export async function saveAgentTaskToDesktop(taskId: string): Promise<string> {
  if (isTauri()) return invoke<string>('save_agent_task_to_desktop', { taskId });
  if (activityPreviewEffects.failOpen) throw new Error('保存的文件已删除或无法访问。');
  const task = browserPreviewState.agent_tasks?.find(t => t.id === taskId);
  if (!task || !['succeeded', 'failed'].includes(task.state)) throw new Error('这项任务没有可保存的正文。');
  const path = `C:/Users/预览/Desktop/GameMate-整理-${taskId}.md`;
  task.output_path = path;
  activityPreviewEffects.opened.push(taskId);
  return path;
}
export async function copyActivityContent(text: string): Promise<void> {
  if (isTauri()) { await navigator.clipboard.writeText(text); return; }
  if (activityPreviewEffects.failCopy) throw new Error('复制失败，请重试。');
  activityPreviewEffects.copied = text;
}
// Preview remembers only configured status, never the submitted secret.
const previewTtsKeyProviders = new Set<string>();
const previewChatKeys = new Set<string>();
const previewAsrKeys = new Set<string>();
const siliconFlowApi = 'https://api.siliconflow.cn/v1';
const deepSeekApi = 'https://api.deepseek.com/v1';

function ttsKeyScope(api: SnapshotStatus['advanced_settings']['api']): string {
  return api.tts_provider === 'openai-tts'
    ? `${api.tts_provider}:${api.tts_base_url.trim().replace(/\/+$/, '').toLowerCase()}`
    : api.tts_provider;
}

const EMPTY_SONG_LIBRARY: LocalSongLibraryInfo = { active_dir: null, default_dir: null, catalog_exists: false, catalog_error: null, fallback_filename_mode: false, songs: [] };

let previewMusicdlCache = [{
  id: 'musicdl_' + 'a'.repeat(64), title: '梨花香', aliases: ['梨花香', '梨花香 - 李宇春'],
  easter_egg_triggers: [], game_filter: [], passive_death_trigger_at: null,
  audio_ready: true, file_size_bytes: 4832152, resolved_file_name: 'musicdl_' + 'a'.repeat(64) + '.mp3',
  default_file: 'musicdl_' + 'a'.repeat(64) + '.mp3', intro_line: '', cooldown_secs: 0, passive_intro_line: '',
}];

export async function inspectMusicdlCache(): Promise<LocalSongLibraryInfo> {
  if (isTauri()) return invoke('inspect_musicdl_cache');
  return structuredClone({ ...EMPTY_SONG_LIBRARY, catalog_exists: true, songs: previewMusicdlCache });
}

export async function deleteCachedMusicdlSong(songId: string): Promise<LocalSongLibraryInfo> {
  if (isTauri()) return invoke('delete_cached_musicdl_song', { songId });
  if (!songId.startsWith('musicdl_') || !previewMusicdlCache.some((song) => song.id === songId)) {
    throw new Error('未找到可删除的缓存歌曲。');
  }
  previewMusicdlCache = previewMusicdlCache.filter((song) => song.id !== songId);
  return inspectMusicdlCache();
}

export async function inspectLocalSongs(): Promise<LocalSongLibraryInfo> {
  return isTauri() ? invoke('inspect_local_songs') : structuredClone(EMPTY_SONG_LIBRARY);
}

export async function openLocalSongsDir(): Promise<string> {
  return isTauri() ? invoke('open_local_songs_dir') : '';
}

export async function initLocalSongsTemplate(): Promise<LocalSongLibraryInfo> {
  return isTauri() ? invoke('init_local_songs_template') : structuredClone(EMPTY_SONG_LIBRARY);
}

export async function pickAndImportLocalSongAudio(): Promise<string | null> {
  if (!isTauri()) throw new Error('请在 Windows 桌面端选择并导入本地 MP3 / WAV。');
  return invoke('pick_and_import_local_song_audio');
}

export async function saveLocalSongEntry(entry: LocalSongUpsertRequest): Promise<LocalSongLibraryInfo> {
  if (!isTauri()) throw new Error('浏览器预览无法写入歌单，请在桌面端保存曲目。');
  return invoke('save_local_song_entry', { entry });
}

export async function deleteLocalSongEntry(songId: string): Promise<LocalSongLibraryInfo> {
  if (!isTauri()) throw new Error('浏览器预览无法写入歌单，请在桌面端删除曲目。');
  return invoke('delete_local_song_entry', { songId });
}

export async function checkAppUpdate(): Promise<AppUpdateInfo> {
  return isTauri() ? invoke('check_app_update') : {
    current_version: '', latest_version: '', has_update: false, release_title: '',
    release_url: '', notes_preview: '', installer_name: null, published_at: null, installer_url: null,
  };
}

export const GAME_MATE_REPO = 'https://github.com/Wkey999/GameMate';
export const RELEASES_URL = GAME_MATE_REPO + '/releases';

export function isInstallerUrl(url?: string | null): boolean {
  const prefix = RELEASES_URL + '/download/';
  return !!url && url.startsWith(prefix)
    && /^v?\d+\.\d+\.\d+\/[a-zA-Z0-9._+-]+\.[Ee][Xx][Ee]$/.test(url.slice(prefix.length));
}

export async function openReleasePage(url: string): Promise<void> {
  const tagPrefix = RELEASES_URL + '/tag/';
  if (url !== GAME_MATE_REPO && url !== RELEASES_URL && !isInstallerUrl(url)
    && !(url.startsWith(tagPrefix) && /^v?\d+\.\d+\.\d+$/.test(url.slice(tagPrefix.length)))) {
    throw new Error('发布地址不属于 GameMate 官方仓库');
  }
  if (isTauri()) await invoke('open_release_page', { url });
  else window.open(url, '_blank', 'noopener,noreferrer');
}
let previewArchives: (ConversationArchive & { records: SnapshotStatus['recent_qa'] })[] = [];

export interface CompanionArtwork {
  portrait: string;
  avatar: string;
}

const FISH_VOICE_LIBRARY = 'https://fish.audio/zh-CN/app/voice-library/';
let previewArtwork: CompanionArtwork | undefined;

export async function saveCustomCompanion(
  name: string,
  fishVoiceId: string,
  artwork: CompanionArtwork,
): Promise<SnapshotStatus> {
  if (isTauri()) return invoke('save_custom_companion', { name, fishVoiceId, artwork });
  previewArtwork = artwork;
  return applyCommandInMemory({
    cmd: 'update_persona_config',
    payload: {
      ...browserPreviewState.persona_config,
      tone: 'custom',
      custom_companion: { name, fish_voice_id: fishVoiceId, artwork_id: crypto.randomUUID().replaceAll('-', '') },
    },
  });
}

export async function loadCompanionArtwork(id: string): Promise<CompanionArtwork | undefined> {
  return isTauri() ? invoke('load_companion_artwork', { id }) : previewArtwork;
}

export async function openFishVoiceLibrary(): Promise<void> {
  if (isTauri()) await invoke('open_fish_voice_library');
  else window.open(FISH_VOICE_LIBRARY, '_blank', 'noopener,noreferrer');
}

export async function openNewsArticle(url: string): Promise<void> {
  if (isTauri()) return invoke('open_news_article', { url });
  if (new URL(url).protocol !== 'https:') throw new Error('无效的原文地址');
  window.open(url, '_blank', 'noopener,noreferrer');
}

export async function launchEldenRingInSteam(): Promise<void> {
  return invoke('open_elden_ring_in_steam');
}

export async function openModEngineDownload(): Promise<void> {
  if (isTauri()) return invoke('open_mod_engine_download');
  window.open('https://github.com/soulsmods/ModEngine2/releases', '_blank', 'noopener,noreferrer');
}

export async function selectOfflineGame(): Promise<string | null> {
  return invoke('select_offline_game');
}

export async function selectEldenRingModLauncher(): Promise<string | null> {
  return invoke('select_elden_ring_mod_launcher');
}

export async function openEldenRingModPackage(): Promise<void> {
  return invoke('open_elden_ring_mod_package');
}

export interface TelemetryPrepResult {
  launcher_path: string;
  notice: string;
}

/** 一键准备法环遥测：落位 DLL + 注册到 config_eldenring.toml（不下载第三方二进制、不启动游戏）。 */
export async function prepareEldenRingTelemetry(
  configuredLauncher: string,
): Promise<TelemetryPrepResult> {
  return invoke('prepare_elden_ring_telemetry', { configuredLauncher });
}

export interface CompanionInstallProgress {
  stage: 'checking' | 'downloading' | 'extracting' | 'configuring';
  message: string;
  received: number;
  total: number;
}

/**
 * 一键装齐法环离线伴随：下载 Mod Engine 2 → 解压到用户目录 → 落遥测 DLL → 写配置。
 * 已装过 Mod Engine 2 的机器会跳过下载，只补配置。不启动游戏。
 */
export async function installEldenRingCompanion(
  configuredLauncher: string,
): Promise<TelemetryPrepResult> {
  return invoke('install_elden_ring_companion', { configuredLauncher });
}

/** 订阅一键安装的进度事件；返回取消订阅函数。 */
export async function subscribeCompanionInstall(
  onProgress: (progress: CompanionInstallProgress) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<CompanionInstallProgress>('companion-install-progress', (event) => {
    onProgress(event.payload);
  });
}

export type ApiKeyProvider = 'deepseek' | 'siliconflow' | 'bailian' | 'fishaudio';

/** 一键跳转到服务商的 API Key 页面（后端按 provider 白名单取 URL）。 */
export async function openApiKeyPage(provider: ApiKeyProvider): Promise<void> {
  if (!isTauri()) {
    const fallback: Record<ApiKeyProvider, string> = {
      deepseek: 'https://platform.deepseek.com/api_keys',
      siliconflow: 'https://cloud.siliconflow.cn/account/ak',
      bailian: 'https://bailian.console.aliyun.com/cn-beijing/model/settings/api-key',
      fishaudio: 'https://fish.audio/zh-CN/app/api-keys/',
    };
    window.open(fallback[provider], '_blank', 'noopener,noreferrer');
    return;
  }
  return invoke('open_api_key_page', { provider });
}

export async function startModelDownload(): Promise<void> {
  return invoke('start_model_download');
}

/* ── 系统读数（启动准备体检）── */

export type SystemReadingState = 'good' | 'warn' | 'fail' | 'skip' | 'checking';

export interface SystemReading {
  id: string;
  label: string;
  state: SystemReadingState;
  value: string;
  detail?: string;
}

/** 浏览器预览的演示数据（实机走 system_readings 命令，不会用到）。 */
const PREVIEW_SYSTEM_READINGS: SystemReading[] = [
  { id: 'power_plan', label: '电源计划', state: 'good', value: '高性能（适合游戏）' },
  { id: 'power_source', label: '供电方式', state: 'good', value: '交流电源' },
  { id: 'memory', label: '内存', state: 'good', value: '32 GB（可用 21 GB）' },
  { id: 'disk', label: '磁盘空间', state: 'good', value: 'D 盘剩余 128 GB' },
  { id: 'display', label: '屏幕与限帧', state: 'good', value: '165 Hz 主屏' },
];

/** 读取本机系统读数：电源计划 / 供电 / 内存 / 磁盘 / 屏幕，全部后端实测。 */
export async function fetchSystemReadings(): Promise<SystemReading[]> {
  if (!isTauri()) return PREVIEW_SYSTEM_READINGS;
  try {
    return await invoke<SystemReading[]>('system_readings');
  } catch {
    return PREVIEW_SYSTEM_READINGS.map((c) => ({ ...c, state: 'skip' as const, value: '未能读取' }));
  }
}


export async function pauseModelDownload(): Promise<void> {
  return invoke('pause_model_download');
}

export async function modelDownloadActive(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke('model_download_active');
}

/** 离线导入：返回成功提示；用户取消返回 null。 */
export async function pickAndImportModel(): Promise<string | null> {
  return invoke('pick_and_import_model');
}

export async function subscribeModelDownload(
  onProgress: (progress: ModelDownloadProgress) => void,
  onFinished: (finished: ModelDownloadFinished) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const unlistenProgress = await listen<ModelDownloadProgress>('model-download-progress', (event) => {
    onProgress(event.payload);
  });
  const unlistenFinished = await listen<ModelDownloadFinished>('model-download-finished', (event) => {
    onFinished(event.payload);
  });
  return () => {
    unlistenProgress();
    unlistenFinished();
  };
}

const browserPreviewActivitySeen = new Set<string>();
function applyCommandInMemory(cmd: CoreCommand): SnapshotStatus {
  // Local browser fixture only. It never probes or launches installed tools.
  const tasks = browserPreviewState.agent_tasks ?? [];
  const now = Date.now();
  if (browserPreviewState.pending_tool_approval && now >= browserPreviewState.pending_tool_approval.expires_at_ms) browserPreviewState.pending_tool_approval = null;
  for (const task of tasks) {
    if (['pending_approval', 'running', 'awaiting_callback'].includes(task.state) && now >= task.deadline_ms) {
      task.error = task.state === 'pending_approval' ? 'agent_approval_expired' : 'agent_execution_timeout';
      task.state = 'expired';
    }
  }
  const refreshApproval = () => {
    if (['desktop_save', 'mcp_tool', 'musicdl_install'].includes(browserPreviewState.pending_tool_approval?.kind ?? '')) return;
    const pending = tasks.find((task) => task.state === 'pending_approval');
    browserPreviewState.pending_tool_approval = pending ? { task_id: pending.id, agent: pending.agent, expires_at_ms: pending.deadline_ms, task_preview: pending.task_preview, target: pending.target, export_to_desktop: pending.export_to_desktop } : null;
  };
  refreshApproval();
  switch (cmd.cmd) {
    case 'refresh_mcp_servers':
    case 'refresh_mcp_server':
    case 'disconnect_mcp_server': {
      // Pure browser fixtures: even a configured public URL never causes fetch/process work.
      const config = browserPreviewState.advanced_settings.mcp ?? DEFAULT_MCP;
      browserPreviewState.mcp_statuses = config.servers.map((s) => {
        const old = browserPreviewState.mcp_statuses?.find((o) => o.id === s.id);
        const selected = cmd.cmd === 'refresh_mcp_servers' || cmd.payload.server_id === s.id;
        const connected = config.enabled && s.enabled && (selected ? cmd.cmd !== 'disconnect_mcp_server' : old?.connected ?? false);
        return { id: s.id, name: s.name, enabled: config.enabled && s.enabled, transport_kind: s.transport.kind, connected,
          tools: connected ? [{ name: 'fixture_read_status', description: '浏览器合成工具，不访问网络或进程。', trusted_l0: s.trusted_l0_tools.includes('fixture_read_status') }] : [], last_error: null };
      });
      browserPreviewState.mcp_revision = (browserPreviewState.mcp_revision ?? 0) + 1;
      if (browserPreviewState.pending_tool_approval?.kind === 'mcp_tool') browserPreviewState.pending_tool_approval = null;
      break;
    }
    case 'refresh_media_status':
      browserPreviewState.media_status ??= structuredClone(EMPTY_MEDIA_STATUS);
      break;
    case 'install_musicdl':
      if (browserPreviewState.pending_tool_approval) throw 'agent_approval_pending';
      browserPreviewState.pending_tool_approval = { kind: 'musicdl_install', task_id: `musicdl-preview-${now}`, agent: 'orca', expires_at_ms: now + 120000,
        task_preview: '安装 musicdl · 确认后在后台运行 Python pip，完成后会刷新检测结果。', target: null };
      browserPreviewState.system_activities.unshift({ id: `install-preview-${now}`, timestamp_ms: now, kind: 'extension', summary: '浏览器预览：安装请求等待审批，未启动进程。' });
      break;
    case 'sync_downloaded_songs':
    case 'open_recommended_plugin_url': {
      browserPreviewState.system_activities.unshift({
        id: 'music-setup-preview-' + now + '-' + ++previewReceiptSequence, timestamp_ms: now, kind: 'extension',
        summary: cmd.cmd === 'sync_downloaded_songs'
          ? '浏览器预览：已模拟扫描本地歌单。'
          : '浏览器预览：已模拟打开上游入口。',
      });
      browserPreviewState.system_activities = browserPreviewState.system_activities.slice(0, 40);
      break;
    }
    case 'detect_external_agents':
      browserPreviewState.agent_detections = (['codebuddy', 'doubao', 'antigravity', 'codex', 'orca', 'goose', 'opencode', 'openclaw'] as Agent[]).map((agent) => ({ agent, available: true }));
      break;
    case 'detect_desktop_plugins':
      browserPreviewState.plugin_detections = [
        { id: 'yt-dlp', name: 'yt-dlp', available: false, path: null },
        { id: 'mpv', name: 'mpv', available: false, path: null },
        { id: 'bbdown', name: 'BBDown', available: false, path: null },
        { id: 'kazumi', name: 'Kazumi', available: false, path: null },
        { id: 'everything', name: 'Everything (es)', available: false, path: null },
        { id: 'sharex', name: 'ShareX', available: false, path: null },
        { id: 'pot', name: 'Pot', available: false, path: null },
      ];
      break;
    case 'open_desktop_plugin_url':
      activityPreviewEffects.opened.push(cmd.payload.plugin_id);
      break;
    case 'install_desktop_plugin': {
      // 浏览器预览 mock：模拟 winget 安装完成后立即标记已就绪。
      const ids = cmd.payload.plugin_id === 'video_play'
        ? ['yt-dlp', 'mpv']
        : [cmd.payload.plugin_id];
      browserPreviewState.plugin_detections = (browserPreviewState.plugin_detections ?? []).map(
        (det) => (ids.includes(det.id) ? { ...det, available: true, path: `C:\\winget-preview\\${det.id}.exe` } : det),
      );
      break;
    }
    case 'dispatch_external_agent': {
      if (!browserPreviewState.advanced_settings.external_agents?.enabled) throw 'agents_disabled';
      if (!cmd.payload.task.trim() || cmd.payload.task.trimStart().startsWith('-')) throw 'agent_invalid_task';
      const desktopExport = cmd.payload.export_to_desktop || /写到桌面|写入桌面|保存到桌面|存到桌面|放到桌面|导出到桌面|桌面上|在桌面给我写|在桌面写|桌面给我写|桌面写一份|存桌面|生成桌面文档|桌面文件/.test(cmd.payload.task.replace(/\s/g, ''));
      const needsApproval = browserPreviewState.advanced_settings.external_agents.permission_mode === 'guided_write' || desktopExport || ['doubao', 'orca', 'goose', 'opencode', 'openclaw', 'custom'].includes(cmd.payload.agent);
      if (needsApproval && browserPreviewState.pending_tool_approval) throw 'agent_approval_pending';
      const task: AgentTask = { id: `preview-agent-${now}-${tasks.length}`, agent: cmd.payload.agent,
        task_preview: cmd.payload.task.slice(0, 240), target: cmd.payload.agent === 'orca' ? cmd.payload.target ?? browserPreviewState.advanced_settings.external_agents.orca_default_target : null,
        export_to_desktop: desktopExport, output_path: null,
        approval: needsApproval ? 'l1' : 'l0', state: needsApproval ? 'pending_approval' : 'running',
        created_at_ms: now, deadline_ms: now + 120000, summary: '浏览器内存模拟，不会启动 Agent 或保存桌面文件。', error: null, announced: false };
      tasks.unshift(task); browserPreviewState.agent_tasks = tasks;
      refreshApproval();
      break;
    }
    case 'resolve_tool_approval': {
      const approval = browserPreviewState.pending_tool_approval;
      if (approval?.kind === 'musicdl_install' && approval.task_id === cmd.payload.task_id) {
        browserPreviewState.pending_tool_approval = null;
        if (cmd.payload.accept) browserPreviewState.media_status = { ...EMPTY_MEDIA_STATUS, musicdl_installed: true, musicdl_auto_available: true };
        browserPreviewState.system_activities.unshift({ id: `install-resolved-preview-${now}`, timestamp_ms: now, kind: 'extension', summary: cmd.payload.accept ? '浏览器预览：已模拟安装完成并刷新检测，可开启自动找歌直放。' : '浏览器预览：已取消安装。' });
        break;
      }
      if (approval?.kind === 'mcp_tool' && approval.task_id === cmd.payload.task_id) {
        browserPreviewState.pending_tool_approval = null;
        browserPreviewState.recent_qa.unshift({ id: `mcp-receipt-preview-${now}`, timestamp_ms: now, question: 'MCP 工具审批',
          answer: cmd.payload.accept ? '浏览器预览：已模拟调用，未产生真实网络或进程。' : '已取消 MCP 工具调用。',
          screenshot_thumb_path: null, evidence_sources: ['MCP 不可信数据本地回执'], first_token_ms: 0, refused: false });
        break;
      }
      if (approval?.kind === 'desktop_save' && approval.task_id === cmd.payload.task_id) {
        browserPreviewState.pending_tool_approval = null;
        browserPreviewState.recent_qa.unshift({ id: `agent-receipt-preview-${now}`, timestamp_ms: now, question: '保存已有回答审批',
          answer: cmd.payload.accept ? '浏览器预览：已模拟确认保存；未写入任何桌面文件。' : '浏览器预览：已取消保存。',
          screenshot_thumb_path: null, evidence_sources: ['浏览器本地预览'], first_token_ms: 0, refused: false });
        refreshApproval(); break;
      }
      const task = tasks.find((task) => task.id === cmd.payload.task_id);
      if (task?.state === 'pending_approval') task.state = cmd.payload.accept ? 'awaiting_callback' : 'cancelled';
      refreshApproval(); break;
    }
    case 'cancel_agent_task': {
      if (browserPreviewState.pending_tool_approval?.task_id === cmd.payload.task_id && browserPreviewState.pending_tool_approval.kind === 'desktop_save') browserPreviewState.pending_tool_approval = null;
      const task = tasks.find((task) => task.id === cmd.payload.task_id);
      if (task && ['pending_approval', 'running', 'awaiting_callback'].includes(task.state)) task.state = 'cancelled';
      refreshApproval(); break;
    }
    case 'list_agent_tasks':
      break;
    case 'configure_bailian_tts':
      throw 'bailian_desktop_required';
    case 'start_session':
      browserPreviewState = {
        ...browserPreviewState,
        running: true,
        voice_phase: 'listening',
      };
      break;
    case 'stop_session':
      browserPreviewState.mcp_statuses = browserPreviewState.mcp_statuses?.map((s) => ({ ...s, connected: false, tools: [] }));
      browserPreviewState.mcp_revision = (browserPreviewState.mcp_revision ?? 0) + 1;
      if (browserPreviewState.pending_tool_approval?.kind === 'mcp_tool') browserPreviewState.pending_tool_approval = null;
      browserPreviewState = {
        ...browserPreviewState,
        running: false,
        voice_phase: 'idle',
        mic_level: 0,
      };
      break;
    case 'update_weather_city': {
      const cfg = browserPreviewState.advanced_settings;
      const plugins = cfg.desktop_plugins ?? { enabled: true, weather_enabled: true, pot_port: 60828 };
      browserPreviewState = { ...browserPreviewState, advanced_settings: { ...cfg,
        desktop_plugins: { ...plugins, weather_city: cmd.payload } } };
      break;
    }
    case 'update_audio_config':
      browserPreviewState = {
        ...browserPreviewState,
        audio_config: cmd.payload,
      };
      break;
    case 'update_persona_config':
      browserPreviewState = {
        ...browserPreviewState,
        persona_config: cmd.payload,
      };
      break;
    case 'start_mic_check':
    case 'cancel_mic_check':
      throw new Error('mic_check_desktop_required');
    case 'probe_local_asr':
      browserPreviewState = {
        ...browserPreviewState,
        local_asr: browserPreviewState.local_asr ?? {
          state: { kind: 'ready' },
          detail: '本地识别就绪 · 断网也能用',
          worker_path: null,
          model_path: null,
        },
      };
      break;
    case 'update_advanced_settings': {
      const mcp = structuredClone(cmd.payload.settings.mcp ?? DEFAULT_MCP);
      for (const server of mcp.servers) { if (server.transport.kind === 'stdio') delete server.transport.env; else delete server.transport.headers; }
      if (JSON.stringify(mcp) !== JSON.stringify(browserPreviewState.advanced_settings.mcp)) {
        const previous = browserPreviewState.advanced_settings.mcp;
        browserPreviewState.mcp_statuses = mcp.servers.map(s => {
          const old = previous?.servers.find(o => o.id === s.id);
          const state = browserPreviewState.mcp_statuses?.find(o => o.id === s.id);
          if (previous?.enabled && mcp.enabled && s.enabled && state && JSON.stringify(old) === JSON.stringify(s)) return state;
          return { id:s.id,name:s.name,enabled:mcp.enabled && s.enabled,transport_kind:s.transport.kind,connected:false,tools:[],last_error:null };
        });
        browserPreviewState.mcp_revision = (browserPreviewState.mcp_revision ?? 0) + 1;
        if (browserPreviewState.pending_tool_approval?.kind === 'mcp_tool') browserPreviewState.pending_tool_approval = null;
      }
      const agents = { ...DEFAULT_EXTERNAL_AGENTS, ...cmd.payload.settings.external_agents };
      const option = (value: string, allowed: RegExp) => Boolean(value) && new TextEncoder().encode(value).length <= 160 && !value.startsWith('-') && allowed.test(value);
      if (!option(agents.codebuddy_model, /^[\p{L}\p{N}._-]+$/u) || (agents.doubao_model && !option(agents.doubao_model, /^[\p{L}\p{N}._-]+$/u)) || !option(agents.orca_default_target, /^[\p{L}\p{N}._（）-]+$/u)) throw 'agent_invalid_option';
      if (!agents.enabled) {
        for (const task of tasks) if (['pending_approval', 'running', 'awaiting_callback'].includes(task.state)) task.state = 'cancelled';
        refreshApproval();
      }
      const hasNewKey = Boolean(cmd.payload.new_api_key?.trim());
      const hasNewTtsKey = Boolean(cmd.payload.new_tts_api_key?.trim());
      const hasNewAsrKey = Boolean(cmd.payload.new_asr_api_key?.trim());
      const nextApi = cmd.payload.settings.api;
      if (hasNewKey) previewChatKeys.add(nextApi.base_url);
      if (cmd.payload.new_deepseek_api_key?.trim()) previewChatKeys.add(deepSeekApi);
      if (hasNewAsrKey) previewAsrKeys.add(nextApi.asr_base_url);
      const siliconFlowReady = previewChatKeys.has(siliconFlowApi);
      const nextTtsScope = ttsKeyScope(cmd.payload.settings.api);
      if (hasNewTtsKey) previewTtsKeyProviders.add(nextTtsScope);
      browserPreviewState = {
        ...browserPreviewState,
        advanced_settings: {
          ...cmd.payload.settings,
          media_control: { ...DEFAULT_MEDIA_CONFIG, ...cmd.payload.settings.media_control },
          external_agents: agents,
          mcp,
          player_preferences: browserPreviewState.advanced_settings.player_preferences,
          api: {
            ...cmd.payload.settings.api,
            api_key_configured: previewChatKeys.has(nextApi.base_url),
            siliconflow_key_configured: siliconFlowReady,
            deepseek_key_configured: previewChatKeys.has(deepSeekApi),
            tts_api_key_configured: previewTtsKeyProviders.has(nextTtsScope),
            asr_api_key_configured: previewAsrKeys.has(nextApi.asr_base_url) ||
              ((nextApi.asr_base_url === siliconFlowApi || nextApi.asr_base_url === nextApi.base_url) &&
                previewChatKeys.has(nextApi.asr_base_url)),
          },
        },
      };
      break;
    }
    case 'interrupt_speech':
      if (browserPreviewState.pending_tool_approval?.kind === 'mcp_tool') browserPreviewState.pending_tool_approval = null;
      browserPreviewState = {
        ...browserPreviewState,
        voice_phase: browserPreviewState.running ? 'listening' : 'idle',
      };
      break;
    case 'preview_local_song':
      browserPreviewState = { ...browserPreviewState, last_tts_notice: '浏览器预览无法播放本地歌曲，请在桌面端试听。' };
      break;
    case 'cancel_reminder':
      browserPreviewState = { ...browserPreviewState,
        pending_reminders: browserPreviewState.pending_reminders?.filter((item) => item.id !== cmd.payload) };
      break;
    case 'delete_conversation_archive':
      previewArchives = previewArchives.filter((item) => item.id !== cmd.payload);
      browserPreviewState = { ...browserPreviewState,
        conversation_archives: browserPreviewState.conversation_archives.filter((item) => item.id !== cmd.payload) };
      break;
    case 'clear_conversation':
    case 'open_conversation_archive': {
      const archive = cmd.cmd === 'open_conversation_archive'
        ? previewArchives.find((item) => item.id === cmd.payload) : undefined;
      if (cmd.cmd === 'open_conversation_archive' && !archive) throw 'conversation_archive_unavailable';
      const [latest] = browserPreviewState.recent_qa;
      previewArchives = previewArchives.filter((item) => item.id !== archive?.id);
      if (latest) {
        previewArchives.unshift({
          id: browserPreviewState.conversation_revision,
          title: latest.question.slice(0, 48),
          updated_at_ms: latest.timestamp_ms,
          records: browserPreviewState.recent_qa,
        });
      }
      previewArchives = previewArchives.slice(0, 3);
      const records = archive?.records ?? [];
      browserPreviewState = {
        ...browserPreviewState,
        conversation_revision: browserPreviewState.conversation_revision + 1,
        conversation_turns: Math.min(records.length, 4),
        conversation_archives: previewArchives.map(({ id, title, updated_at_ms }) => ({ id, title, updated_at_ms })),
        memory_suggestion: null,
        pending_tool_approval: ['desktop_save', 'mcp_tool'].includes(browserPreviewState.pending_tool_approval?.kind ?? '') ? null : browserPreviewState.pending_tool_approval,
        recent_qa: records,
      };
      break;
    }
    case 'resolve_memory_suggestion':
      if (browserPreviewState.memory_suggestion?.id === cmd.payload.id) {
        browserPreviewState = { ...browserPreviewState, memory_suggestion: null };
      }
      break;
    case 'list_memories':
    case 'add_memory':
    case 'update_memory':
    case 'delete_memory':
    case 'purge_memories':
      throw new Error('memory_desktop_required');
    case 'update_player_preferences':
      browserPreviewState = {
        ...browserPreviewState,
        advanced_settings: {
          ...browserPreviewState.advanced_settings,
          player_preferences: cmd.payload.trim(),
        },
      };
      break;
    case 'ask_text_question':
      if (cmd.payload.question.trim() === 'MCP 读取测试状态') {
        const server = browserPreviewState.mcp_statuses?.find((s) => s.enabled && s.connected);
        const tool = server?.tools[0];
        if (server && tool?.trusted_l0) {
          browserPreviewState.recent_qa.unshift({ id: `mcp-receipt-preview-${now}`, timestamp_ms: now, question: cmd.payload.question,
            answer: '浏览器预览：已模拟 L0 调用，未产生真实网络或进程。', screenshot_thumb_path: null, evidence_sources: ['MCP 不可信数据本地回执'], first_token_ms: 0, refused: false });
          break;
        }
        if (server && tool && !browserPreviewState.pending_tool_approval) browserPreviewState.pending_tool_approval = {
          kind: 'mcp_tool', task_id: `mcp-tool-preview-${now}`, agent: 'orca', expires_at_ms: now + 120000,
          task_preview: `${server.name} · ${tool.name}({})（浏览器合成数据）`, target: null,
        };
        break;
      }
      if (/桌面/.test(cmd.payload.question) && /写|保存|存|导出/.test(cmd.payload.question) && !/[“”「」‘’"'?？]|怎么|为什么|能不能|他说|什么意思|吗|呢/.test(cmd.payload.question)) {
        const previous = browserPreviewState.recent_qa.find((record) => record.answer.trim() && !record.refused && !record.failure && !/^(agent-|media-|system-|mcp-)/.test(record.id));
        if (previous && !browserPreviewState.pending_tool_approval) browserPreviewState.pending_tool_approval = {
          kind: 'desktop_save', markdown_preview: previous.answer, export_to_desktop: true, task_id: `desktop-save-preview-${now}`, agent: 'codebuddy',
          expires_at_ms: now + 120000, task_preview: '保存已预览的上一轮回答，不生成新内容（浏览器模拟）', target: null,
        };
        break;
      }
      browserPreviewState = {
        ...browserPreviewState,
        conversation_turns: Math.min(browserPreviewState.conversation_turns + 1, 4),
        recent_qa: [
          {
            id: `preview-${Date.now()}`,
            timestamp_ms: Date.now(),
            question: cmd.payload.question || '这张图里有什么？',
            answer: '浏览器预览模式：请在 pnpm tauri dev 桌面端测试真实抓帧 + WinHTTP 大模型 + SAPI 语音播报。',
            screenshot_thumb_path: null,
            evidence_sources: ['浏览器本地回退'],
            first_token_ms: 0,
            refused: true,
          },
          ...browserPreviewState.recent_qa,
        ].slice(0, 20),
      };
      break;
    case 'test_earcon':
      break;
    case 'test_screen_capture':
      browserPreviewState = {
        ...browserPreviewState,
        last_capture_summary: '浏览器预览模式：请在 pnpm tauri dev 桌面端测试真实无感抓帧',
      };
      break;
    case 'test_death_tease':
      browserPreviewState = {
        ...browserPreviewState,
        death_count: browserPreviewState.death_count + 1,
      };
      break;
    case 'preview_persona_voice':
      browserPreviewState = {
        ...browserPreviewState,
        last_launcher_notice: '浏览器预览模式：声线试听请在 Tauri 桌面端体验',
      };
      break;
    case 'prewarm_persona_voice_cache':
    case 'clear_persona_voice_cache':
      break;
    case 'sync_save_now':
    case 'reload_knowledge_base':
      break;
    case 'launch_elden_ring_mod':
      browserPreviewState = {
        ...browserPreviewState,
        last_launcher_notice:
          '浏览器预览模式：请在 Tauri 桌面端点击以通过 ModEngine 2 启动离线《艾尔登法环》',
      };
      break;
    case 'get_snapshot_status':
      break;
  }
  const receipts = browserPreviewState.recent_qa.filter(r => /^(media-receipt-|agent-receipt-|agent-result-|mcp-receipt-|desktop-receipt-)/.test(r.id));
  for (const record of receipts) browserPreviewState.system_activities.unshift({ id: record.id, timestamp_ms: record.timestamp_ms,
    kind: record.id.startsWith('mcp-') ? 'mcp' : record.id.startsWith('media-') ? 'media' : 'desktop', summary: record.answer, detail: record.question });
  browserPreviewState.recent_qa = browserPreviewState.recent_qa.filter(r => !receipts.includes(r));
  for (const task of tasks) {
    const id = `${task.id}-${task.state}`;
    if (!browserPreviewActivitySeen.has(id)) { browserPreviewActivitySeen.add(id); browserPreviewState.system_activities.unshift({ id, timestamp_ms: now, kind: 'agent', summary: `浏览器模拟帮手：${task.state}「${task.task_preview.slice(0, 64)}」`, task_id: task.id, output_path: task.state === 'succeeded' ? task.output_path : null }); }
  }
  browserPreviewState.system_activities = browserPreviewState.system_activities.sort((a,b) => b.timestamp_ms - a.timestamp_ms).slice(0, 40);
  browserPreviewState.agent_revision = (browserPreviewState.agent_revision ?? 0) + 1;
  return structuredClone(browserPreviewState);
}

export async function dispatchCoreCommand(cmd: CoreCommand): Promise<SnapshotStatus> {
  if (!isTauri()) return applyCommandInMemory(cmd);
  return invoke<SnapshotStatus>('dispatch_core_command', { cmd });
}

/** Memory validation and persistence live exclusively in the Rust core. */
export async function manageMemories(cmd: MemoryCommand): Promise<SnapshotStatus> {
  if (!isTauri()) throw new Error('memory_desktop_required');
  return invoke<SnapshotStatus>('manage_memories', { cmd });
}

export async function openPreparationReport(): Promise<void> {
  if (isTauri()) {
    await invoke('open_preparation_report');
    return;
  }
  const url = new URL(window.location.href);
  url.searchParams.set('view', 'preparation-report');
  if (!window.open(url.href, 'gamemate-preparation-report', 'popup=yes,width=640,height=620')) {
    throw new Error('浏览器阻止了报告小窗。');
  }
}

export async function showMainModelSettings(): Promise<void> {
  if (isTauri()) await invoke('show_main_model_settings');
  else {
    const url = new URL(window.location.href);
    url.searchParams.delete('view');
    url.searchParams.delete('gm_report');
    url.searchParams.set('gm_tab', 'models');
    window.open(url.href, '_blank');
  }
}

export function subscribeMainModelSettings(onShow: () => void): Promise<() => void> {
  return isTauri() ? listen('show-main-model-settings', onShow) : Promise.resolve(() => {});
}

export function notifyPreparationReportChanged(): Promise<void> {
  return isTauri() ? emitTo('main', 'preparation-report-changed', null) : Promise.resolve();
}

export function subscribePreparationReportChanged(onChanged: () => void): Promise<() => void> {
  return isTauri() ? listen('preparation-report-changed', onChanged) : Promise.resolve(() => {});
}

export async function askPreparationQuestion(
  payload: Omit<Extract<CoreCommand, { cmd: 'ask_preparation_question' }>['payload'], 'request_id'>,
): Promise<string> {
  if (!isTauri()) throw new Error('模型问答在桌面版可用。');
  const request_id = crypto.randomUUID();
  type Reply = Extract<CoreEvent, { event: 'preparation_answered' }>['payload']['reply'];
  let receive!: (reply: Reply) => void;
  const received = new Promise<Reply>((resolve) => {
    receive = resolve;
  });
  const stop = await listen<CoreEvent>('jarvis-core-event', ({ payload }) => {
    if (payload.event === 'preparation_answered' && payload.payload.request_id === request_id) {
      receive(payload.payload.reply);
    }
  });
  let timer: number | undefined;
  try {
    await dispatchCoreCommand({ cmd: 'ask_preparation_question', payload: { request_id, ...payload } });
    const reply = await Promise.race([
      received,
      new Promise<Reply>((resolve) => {
        timer = window.setTimeout(() => resolve({ Err: '没有收到答复，可以重试。' }), 3000);
      }),
    ]);
    if ('Err' in reply) throw new Error(reply.Err);
    return reply.Ok;
  } finally {
    window.clearTimeout(timer);
    stop();
  }
}

export async function subscribeCoreEvents(
  onEvent: (event: CoreEvent) => void,
): Promise<() => void> {
  if (!isTauri()) {
    previewCoreSubscribers.add(onEvent);
    return () => { previewCoreSubscribers.delete(onEvent); };
  }
  try {
    const unlisten = await listen<CoreEvent>('jarvis-core-event', (msg) => {
      onEvent(msg.payload);
    });
    return unlisten;
  } catch {
    return () => {};
  }
}

export async function hideWindowToTray(): Promise<boolean> {
  try {
    await invoke('hide_to_tray');
    return true;
  } catch {
    return false;
  }
}

export type SubtitleThemeId = 'cinema' | 'qq_green' | 'sky_glow';

export interface SubtitleStyleConfig {
  fontSize: number;
  fontWeight: number;
  opacity: number;
  bottomOffset: number;
  bgOpacity: number;
  posX?: number | null;
  posY?: number | null;
  lyricsEnabled?: boolean;
  theme?: SubtitleThemeId;
}

export const DEFAULT_SUBTITLE_STYLE: SubtitleStyleConfig = {
  fontSize: 22,
  fontWeight: 400,
  opacity: 95,
  bottomOffset: 56,
  bgOpacity: 32,
  posX: null,
  posY: null,
  lyricsEnabled: false,
  theme: 'cinema',
};

const SUBTITLE_STYLE_STORAGE_KEY = 'gamemate_subtitle_style';

export function loadSubtitleStyle(): SubtitleStyleConfig {
  try {
    const raw = localStorage.getItem(SUBTITLE_STYLE_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_SUBTITLE_STYLE };
    const parsed = JSON.parse(raw) as Partial<SubtitleStyleConfig>;
    const theme: SubtitleThemeId =
      parsed.theme === 'qq_green' || parsed.theme === 'sky_glow' ? parsed.theme : 'cinema';
    return {
      fontSize: typeof parsed.fontSize === 'number' ? parsed.fontSize : DEFAULT_SUBTITLE_STYLE.fontSize,
      fontWeight:
        typeof parsed.fontWeight === 'number' ? parsed.fontWeight : DEFAULT_SUBTITLE_STYLE.fontWeight,
      opacity: typeof parsed.opacity === 'number' ? parsed.opacity : DEFAULT_SUBTITLE_STYLE.opacity,
      bottomOffset:
        typeof parsed.bottomOffset === 'number'
          ? parsed.bottomOffset
          : DEFAULT_SUBTITLE_STYLE.bottomOffset,
      bgOpacity:
        typeof parsed.bgOpacity === 'number' ? parsed.bgOpacity : DEFAULT_SUBTITLE_STYLE.bgOpacity,
      posX: typeof parsed.posX === 'number' ? parsed.posX : null,
      posY: typeof parsed.posY === 'number' ? parsed.posY : null,
      lyricsEnabled: typeof parsed.lyricsEnabled === 'boolean' ? parsed.lyricsEnabled : false,
      theme,
    };
  } catch {
    return { ...DEFAULT_SUBTITLE_STYLE };
  }
}

export function saveSubtitleStyle(style: SubtitleStyleConfig): void {
  try {
    localStorage.setItem(SUBTITLE_STYLE_STORAGE_KEY, JSON.stringify(style));
  } catch {
    // Ignore storage write errors.
  }
}

export async function setSubtitleOverlayEnabled(enabled: boolean): Promise<boolean> {
  try {
    return await invoke<boolean>('set_subtitle_overlay_enabled', { enabled });
  } catch {
    return enabled;
  }
}

export async function getSubtitleOverlayEnabled(): Promise<boolean> {
  try {
    return await invoke<boolean>('get_subtitle_overlay_enabled');
  } catch {
    return false;
  }
}

export async function setLyricsOverlayEnabled(enabled: boolean): Promise<boolean> {
  try {
    return await invoke<boolean>('set_lyrics_overlay_enabled', { enabled });
  } catch {
    return enabled;
  }
}

export async function getLyricsOverlayEnabled(): Promise<boolean> {
  try {
    return await invoke<boolean>('get_lyrics_overlay_enabled');
  } catch {
    return false;
  }
}

export async function setSubtitleOverlayLocked(locked: boolean): Promise<boolean> {
  try {
    return await invoke<boolean>('set_subtitle_overlay_locked', { locked });
  } catch {
    return locked;
  }
}

export async function getSubtitleOverlayLocked(): Promise<boolean> {
  try {
    return await invoke<boolean>('get_subtitle_overlay_locked');
  } catch {
    return true;
  }
}

export async function resetSubtitleOverlayPosition(): Promise<void> {
  try {
    await invoke('reset_subtitle_overlay_position');
  } catch {
    // Browser preview fallback ignores Tauri invoke.
  }
}

export async function subscribeSubtitlePositionChanged(
  handler: (pos: { x: number | null; y: number | null }) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<{ x: number | null; y: number | null }>('subtitle-position-changed', (ev) => {
    handler(ev.payload);
  });
}

export interface SubtitleOverlayStatePayload {
  subtitleEnabled: boolean;
  lyricsEnabled: boolean;
  locked: boolean;
}

export async function subscribeSubtitleOverlayStateChanged(
  handler: (state: SubtitleOverlayStatePayload) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<SubtitleOverlayStatePayload>('subtitle-overlay-state-changed', (ev) => {
    handler(ev.payload);
  });
}

export async function setSubtitleOverlayVisible(visible: boolean): Promise<void> {
  if (isTauri()) await invoke('set_subtitle_overlay_visible', { visible });
}

export async function updateSubtitleOverlayStyle(
  style: SubtitleStyleConfig,
  showPreview = false,
): Promise<void> {
  try {
    await invoke('update_subtitle_overlay_style', {
      bottomOffset: style.bottomOffset,
      styleJson: JSON.stringify(style),
      showPreview,
    });
  } catch {
    // Browser preview fallback ignores Tauri invoke.
  }
}

export async function previewSubtitleOverlay(): Promise<void> {
  try {
    await invoke('preview_subtitle_overlay');
  } catch {
    // Browser preview fallback ignores Tauri invoke.
  }
}
