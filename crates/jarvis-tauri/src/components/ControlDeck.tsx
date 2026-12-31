import { Badge, Banner, Button, Card, Dialog, DialogHeader, EmptyState, Heading, HStack, ProgressBar, SegmentedControl, SegmentedControlItem, StatusDot, Text, TextInput, Token, VStack } from '@astryxdesign/core';
import { getVersion } from '@tauri-apps/api/app';
import { useEffect, useRef, useState } from 'react';
import appIcon from '../assets/app-icon.svg';
import { CHARACTER_ROSTER, getCharacterProfile } from '../data/characters';
import { parseFishVoiceId } from '../data/fishVoiceId';
import { useCompanionArtwork } from '../data/useCompanionArtwork';
import { advanceStarUsage, completeStarPrompt, loadStarPrompt, saveStarPrompt, shouldShowStarPrompt, snoozeStarPrompt } from '../services/starPrompt';
import { GAME_MATE_REPO, RELEASES_URL, isInstallerUrl, checkAppUpdate, getBridgeAppVersion, hasNativeWindowShell, isHeyboxMiniappHost, openReleasePage, subscribeHeyboxNavigate, subscribeMainModelSettings, type ApiKeyProvider, type CompanionArtwork, type SubtitleStyleConfig } from '../services/coreBridge';
import { useAppearance } from '../theme/ThemeProvider';
import { localAsrKind } from '../types/protocol';
import type {
  AdvancedSettings,
  AppUpdateInfo,
  AudioConfig,
  GameAttachStatus,
  ListeningMode,
  PersonaConfig,
  PersonaTone,
  QaFailure,
  SnapshotStatus,
  VoicePhase,
} from '../types/protocol';
import { isSystemReceipt, activityUnread } from '../types/systemActivity';
import { SystemActivities } from './SystemActivities';
import { TabList, Tab } from '@astryxdesign/core';
import { PartnerHall } from './PartnerHall';
import { ExtensionsPanel } from './ExtensionsPanel';
import { GameLauncherDialog } from './GameLauncherDialog';
import { PersonalizationDialog } from './PersonalizationDialog';
import { PreFlight } from './PreFlight';
import { usePreparationChat } from '../services/preparationChat';
import {
  IconCaptions,
  IconClipboard,
  IconHome,
  IconInfo,
  IconPalette,
  IconPeople,
  IconShield,
  IconTray,
  IconWaveform,
} from './NavIcons';
import { WindowControls } from './WindowControls';
import {
  AppearanceSettingsPanel,
  AboutPanel,
  effectiveTtsProvider,
  ModelsAndVoicePanel,
  SafetySettingsPanel,
  SubtitleSettingsPanel,
  type SaveSettingsHandler, type LeaveGuard, type ModelTarget,
} from './SettingsPanels';

const DECK_TABS = [
  'roster',
  'home',
  'readiness',
  'models',
  'extensions',
  'subtitle',
  'appearance',
  'safety',
  'about',
] as const;

const CHAT_IMAGE_MAX_BYTES = 8 * 1024 * 1024;

function readImageBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const encoded = typeof reader.result === 'string' ? reader.result.split(',')[1] : undefined;
      if (encoded) resolve(encoded);
      else reject(new Error('Empty image data'));
    };
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

type DeckTab = (typeof DECK_TABS)[number];

const TAB_TITLES: Record<DeckTab, string> = {
  home: '伴随主台',
  roster: '搭档大厅',
  readiness: '启动准备',
  models: '模型与语音',
  extensions: '扩展与插件',
  subtitle: '电影字幕',
  appearance: '外观',
  safety: '反作弊与安全',
  about: '关于',
};

const QA_FAILURE_LABELS: Record<QaFailure, string> = {
  missing_key: '缺少模型 Key',
  key_unreadable: '无法读取 Key',
  authentication: '模型 Key 验证失败',
  balance: '模型账户余额不足',
  service_access: '服务拒绝请求',
  rate_limited: '模型服务限流',
  service_unavailable: '模型服务暂不可用',
  connection: '模型连接失败',
  request_failed: '模型请求失败',
  empty_reply: '模型未返回内容',
  speech_recognition: '语音识别失败',
};

function compactSaveBadge(summary: string): string {
  const trimmed = summary.trim();
  if (!trimmed) return '存档已同步';
  if (trimmed.includes('PBZS') || trimmed.includes('影之刃零')) {
    return 'PBZS 存档';
  }
  const lvMatch = trimmed.match(/Lv\.?\s*\d+/i);
  if (lvMatch) {
    return `存档 ${lvMatch[0].replace(/\s+/g, '')}`;
  }
  return trimmed.length > 12 ? `${trimmed.slice(0, 12)}…` : trimmed;
}

interface ControlDeckProps {
  onAgentCommand: (cmd: import('../types/agents').AgentCommand) => Promise<boolean>;
  onAnnouncerCommand: (cmd: import('../types/announcer').AnnouncerCommand) => Promise<SnapshotStatus>;
  onMcpCommand: (cmd: import('../types/mcp').McpCommand) => Promise<boolean>;
  onMediaCommand: (cmd: import('../types/media').MediaCommand) => Promise<boolean>;
  status: SnapshotStatus;
  trayNotice: string | null;
  commandError: string | null;
  onDismissCommandError: () => void;
  isBrowserPreview: boolean;
  sessionPending: boolean;
  subtitleEnabled: boolean;
  lyricsEnabled: boolean;
  subtitleLocked: boolean;
  subtitleStyle: SubtitleStyleConfig;
  onToggleSubtitle: () => void;
  onToggleLyrics: () => void;
  onToggleSubtitleLock: () => void;
  onResetSubtitlePosition: () => void;
  onSubtitleStyleChange: (next: SubtitleStyleConfig) => void;
  onPreviewSubtitle: () => void;
  onResetSubtitleStyle: () => void;
  onSaveSettings: SaveSettingsHandler;
  onConfigureBailian: (key: string | null, voiceMap: string | null, persona?: PersonaTone) => Promise<boolean>;
  onSavePlayerPreferences: (preferences: string) => Promise<boolean>;
  onResolveMemorySuggestion: (id: string, accept: boolean) => Promise<void>;
  onOpenNewsArticle: (url: string) => Promise<void>;
  onToggleSession: () => void;
  onInterruptSpeech: () => void;
  onClearConversation: () => Promise<boolean>;
  onDeleteConversationArchive: (id: number) => Promise<boolean>;
  onOpenConversationArchive: (id: number) => Promise<boolean>;
  onLaunchEldenRingMod: () => Promise<boolean>;
  onCheckGameInstallation: () => Promise<boolean>;
  onPackUpdated?: (pack: import('../types/protocol').MinecraftPack) => void;
  onTestDeathTease: () => void;
  onPreviewVoice?: () => void;
  onAskQuestion: (question: string, imageBase64?: string) => Promise<boolean>;
  onHideToTray: () => void;
  onWeatherCity: (city: string) => Promise<boolean>;
  onAudioChange: (next: AudioConfig) => Promise<boolean>;
  onPersonaChange: (next: PersonaConfig) => void;
  onSaveCustomCompanion: (name: string, voiceId: string, artwork: CompanionArtwork) => Promise<void>;
  onProbeLocalAsr: () => Promise<void>;
  onOpenApiKey: (provider: ApiKeyProvider) => void;
  onSaveApiKey: (key: string) => Promise<boolean>;
  onStartModelDownload: () => Promise<void>;
  onPauseModelDownload: () => void;
  onImportModel: () => Promise<string | null>;
  onPrepareTelemetry: () => Promise<string | null>;
  onSelectLauncher: () => void;
  onOpenModDownload: () => void;
  onOpenModPackage: () => void;
}

const FIRST_RUN_KEY = 'gamemate_first_run_done';

function readFirstRunDone(): boolean {
  try {
    return localStorage.getItem(FIRST_RUN_KEY) === '1';
  } catch {
    return true;
  }
}

function sanitizeVoiceDisplayLabel(raw: string | null | undefined, fallback: string): string {
  const trimmed = raw?.trim();
  if (!trimmed) return fallback;
  if (/cosyvoice-[\w-]+/i.test(trimmed)) return '百炼 · CosyVoice Plus';
  if (/[0-9a-f]{16,}/i.test(trimmed) || /\.wav\b/i.test(trimmed)) return fallback;
  return trimmed;
}

function formatTtsBadgeLabel(provider: string, voice: string, mimoReady: boolean, hasFishOption: boolean, bailianReady: boolean): string {
  if (provider === 'bailian-tts') return bailianReady ? '百炼 · CosyVoice Plus' : '百炼待配置 · Windows 备用';
  if (provider === 'fish-tts') {
    if (mimoReady || (voice !== 'auto' && hasFishOption)) return 'Fish Audio · 声线就绪';
    if (voice && voice !== 'auto' && !voice.startsWith('zh-')) {
      return 'Fish Audio · 自定义音色';
    }
    return 'Fish Audio · Edge 备用';
  }
  if (provider === 'mimo-tts') {
    return mimoReady ? '小米 MiMo · 预置声线' : '小米 MiMo · Edge 备用';
  }
  if (provider === 'minimax-tts') {
    return voice && voice !== 'auto' ? `MiniMax · ${voice}` : 'MiniMax 云配音 · 随角色';
  }
  if (provider === 'openai-tts') {
    return voice && voice !== 'auto' ? `OpenAI TTS · ${voice}` : 'OpenAI 兼容 TTS';
  }
  if (provider === 'local-sapi' || provider === 'local-sherpa') {
    return 'SAPI 5 离线兜底';
  }
  return voice && voice !== 'auto' ? `Edge · ${voice}` : 'Edge 免费神经语音';
}

function formatVoicePhase(
  phase: VoicePhase,
  running: boolean,
): {
  label: string;
  variant: 'success' | 'warning' | 'error' | 'accent' | 'neutral';
  pulsing: boolean;
} {
  if (!running || phase === 'idle') {
    return { label: '待机中', variant: 'neutral', pulsing: false };
  }
  switch (phase) {
    case 'listening':
      return { label: '正在监听', variant: 'success', pulsing: true };
    case 'transcribing':
      return { label: '识别语音中', variant: 'accent', pulsing: true };
    case 'retrieving':
      return { label: '查档与检索中', variant: 'accent', pulsing: true };
    case 'preparing_speech':
      return { label: '准备语音', variant: 'accent', pulsing: true };
    case 'speaking':
      return { label: '正在播报', variant: 'accent', pulsing: true };
    case 'interrupted':
      return { label: '已打断闭嘴', variant: 'neutral', pulsing: false };
    default:
      return { label: '运行中', variant: 'success', pulsing: false };
  }
}

function summarizeGameStatus(gameStatus: GameAttachStatus): {
  title: string;
  badge: string;
  variant: 'success' | 'warning' | 'neutral' | 'info';
} {
  if (gameStatus === 'no_game' || (typeof gameStatus === 'object' && 'no_game' in gameStatus)) {
    return {
      title: '未检测到游戏 · 可先聊天，或切到游戏窗口',
      badge: '待命',
      variant: 'neutral',
    };
  }
  if ('paused_for_pvp' in gameStatus) {
    return {
      title: `PvP 安全休眠（${gameStatus.paused_for_pvp.process_name}）`,
      badge: '休眠中',
      variant: 'warning',
    };
  }
  return {
    title: gameStatus.attached.display_name,
    badge: '游戏中',
    variant: 'success',
  };
}

export function ControlDeck({
  onAgentCommand,
  onAnnouncerCommand,
  onMcpCommand,
  onMediaCommand,
  status,
  trayNotice,
  commandError,
  onDismissCommandError,
  isBrowserPreview,
  sessionPending,
  subtitleEnabled,
  lyricsEnabled,
  subtitleLocked,
  subtitleStyle,
  onToggleSubtitle,
  onToggleLyrics,
  onToggleSubtitleLock,
  onResetSubtitlePosition,
  onSubtitleStyleChange,
  onPreviewSubtitle,
  onResetSubtitleStyle,
  onSaveSettings,
  onConfigureBailian,
  onSavePlayerPreferences,
  onResolveMemorySuggestion,
  onOpenNewsArticle,
  onToggleSession,
  onInterruptSpeech,
  onClearConversation,
  onDeleteConversationArchive,
  onOpenConversationArchive,
  onLaunchEldenRingMod,
  onCheckGameInstallation,
  onPackUpdated,
  onTestDeathTease,
  onPreviewVoice,
  onAskQuestion,
  onHideToTray,
  onAudioChange, onWeatherCity,
  onPersonaChange,
  onSaveCustomCompanion,
  onProbeLocalAsr,
  onOpenApiKey,
  onSaveApiKey,
  onStartModelDownload,
  onPauseModelDownload,
  onImportModel,
  onPrepareTelemetry,
  onSelectLauncher,
  onOpenModDownload,
  onOpenModPackage,
}: ControlDeckProps) {
  // gm_tab 查询参数用于回归截图直接打开指定页，运行时仍从主台开始。
  const leaveGuard = useRef<LeaveGuard | null>(null);
  const [target, setTarget] = useState<ModelTarget>('chat');
  function setActiveTab(next: DeckTab, destination: ModelTarget = 'chat') {
    const leave = () => { setTarget(destination); changeTab(next); };
    if (leaveGuard.current) leaveGuard.current(leave);
    else leave();
  }
  const [activeTab, changeTab] = useState<DeckTab>(() => {
    const tab = new URLSearchParams(window.location.search).get('gm_tab');
    // gm_tab=setup 是旧回归参数，映射到合并后的「启动准备」。
    const normalized = tab === 'setup' ? 'readiness' : tab;
    if ((DECK_TABS as readonly string[]).includes(normalized ?? '')) return normalized as DeckTab;
    // 首次启动直接落到「启动准备」，之后不再强制展示（但每次启动都会重新探测）。
    return readFirstRunDone() ? 'home' : 'readiness';
  });
  const [firstRunDone, setFirstRunDone] = useState(readFirstRunDone);
  const [bailianSetupPersona, setBailianSetupPersona] = useState<PersonaTone>();
  useEffect(() => {
    if (activeTab !== 'models') setBailianSetupPersona(undefined);
  }, [activeTab]);
  const preparationChat = usePreparationChat();
  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;
    let unsubscribeHeybox: (() => void) | undefined;
    void subscribeMainModelSettings(() => setActiveTab('models')).then((off) => {
      if (disposed) off();
      else unsubscribe = off;
    }, () => {});
    void subscribeHeyboxNavigate((target) => {
      setActiveTab(target === 'open_preparation_report' ? 'readiness' : 'models');
    }).then((off) => {
      if (disposed) off();
      else unsubscribeHeybox = off;
    }, () => {});
    return () => {
      disposed = true;
      unsubscribe?.();
      unsubscribeHeybox?.();
    };
  }, []);
  const [setupBannerDismissed, setSetupBannerDismissed] = useState(false);
  const [quickQuestion, setQuickQuestion] = useState('');
  const [chatImage, setChatImage] = useState<{ file: File; preview: string } | null>(null);
  const [chatImageError, setChatImageError] = useState<string | null>(null);
  const [isSubmittingQuestion, setSubmittingQuestion] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState<number | null>(null);
  const [wuwaView,setWuwaView] = useState<'guide'|'dice'|null>(null);
  const [archivesOpen, setArchivesOpen] = useState(false);
  const [topicSwitchPending, setTopicSwitchPending] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);
  const submittingQuestion = useRef(false);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [updateDialogOpen, setUpdateDialogOpen] = useState(false);
  const [updateNotice, setUpdateNotice] = useState('');
  const [updateChecking, setUpdateChecking] = useState(false);
  const checkingUpdate = useRef(false);

  const starEnabled = !isBrowserPreview || new URLSearchParams(window.location.search).get('gm_star_prompt') === '1';
  const [star, setStar] = useState(() => starEnabled ? loadStarPrompt() : null);
  const starRef = useRef(star);
  const installerUrl = updateInfo?.installer_url;
  const trackingStar = starEnabled && star?.status !== 'done';
  const live = status.live_telemetry;
  const inCombat = !!(live?.in_combat || live?.active_boss_name || live?.active_boss_hp_ratio != null)
    || (typeof status.game_status === 'object' && 'paused_for_pvp' in status.game_status);

  function persistStar(next: ReturnType<typeof loadStarPrompt>) {
    starRef.current = next;
    setStar(next);
    saveStarPrompt(next);
  }

  useEffect(() => {
    if (!trackingStar) return;
    let last = Math.floor(Date.now() / 1000);
    const timer = window.setInterval(() => {
      const now = Math.floor(Date.now() / 1000);
      if (starRef.current) persistStar(advanceStarUsage(starRef.current, now - last));
      last = now;
    }, 30_000);
    return () => window.clearInterval(timer);
  }, [trackingStar]);

  function openGitHub(url: string) {
    void openReleasePage(url).catch(() => setUpdateNotice('无法打开 GitHub，请稍后重试。'));
  }

  async function checkForUpdates(manual = true) {
    if (isBrowserPreview) {
      setUpdateNotice('浏览器预览无法检查更新，请手动查看发布历史。');
      return;
    }
    if (checkingUpdate.current) return;
    checkingUpdate.current = true;
    setUpdateChecking(true);
    setUpdateNotice('');
    try {
      const info = await checkAppUpdate();
      setUpdateInfo(info);
      if (info.has_update && manual) setUpdateDialogOpen(true);
    } catch (error) {
      setUpdateInfo(null);
      const reason = typeof error === 'string' ? error : '暂时无法检查更新。';
      setUpdateNotice(reason + ' 请手动查看发布历史（Releases）。');
    } finally {
      checkingUpdate.current = false;
      setUpdateChecking(false);
    }
  }

  useEffect(() => {
    if (isBrowserPreview || isHeyboxMiniappHost()) return;
    const timer = window.setTimeout(() => void checkForUpdates(false), 3000);
    return () => window.clearTimeout(timer);
  }, [isBrowserPreview]);
  // gm_launcher=1 与 gm_tab 同属回归截图的直达参数，运行时默认关闭。
  const [gameLauncherOpen, setGameLauncherOpen] = useState(
    () => new URLSearchParams(window.location.search).get('gm_launcher') === '1',
  );
  const [personalizationOpen, setPersonalizationOpen] = useState(false);

  useEffect(() => {
    if (!chatImage) return;
    return () => URL.revokeObjectURL(chatImage.preview);
  }, [chatImage]);

  useEffect(() => {
    if (isBrowserPreview) return;
    const bridgeVersion = getBridgeAppVersion();
    if (bridgeVersion) {
      setAppVersion(bridgeVersion);
      return;
    }
    let active = true;
    void getVersion().then((version) => {
      if (active) setAppVersion(version);
    }, () => {});
    return () => { active = false; };
  }, [isBrowserPreview]);

  const expiry = status.pending_tool_approval?.expires_at_ms;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!expiry) return;
    let timer: number;
    const tick = () => {
      const current = Date.now();
      setNow(current);
      if (current < expiry) timer = window.setTimeout(tick, Math.min(1000, expiry - current));
    };
    tick();
    return () => window.clearTimeout(timer);
  }, [expiry]);
  const remaining = expiry ? Math.max(0, Math.ceil((expiry - Math.max(now, Date.now())) / 1000)) : 0;
  const phaseMeta = formatVoicePhase(status.voice_phase, status.running);
  const gameSummary = summarizeGameStatus(status.game_status);
  const noGame = status.game_status === 'no_game';
  const attachedGame = typeof status.game_status === 'object' && 'attached' in status.game_status
    ? status.game_status.attached : null;
  const currentSave = status.save_summary?.game_id === attachedGame?.game_id ? status.save_summary : null;
  const isEldenRingAttached =
    typeof status.game_status === 'object' &&
    status.game_status !== null &&
    'attached' in status.game_status &&
    status.game_status.attached.game_id === 'elden_ring';
  const isWuwaAttached =
    typeof status.game_status === 'object' &&
    status.game_status !== null &&
    'attached' in status.game_status &&
    (status.game_status.attached.game_id === 'wuthering_waves' ||
      status.game_status.attached.game_id === 'steam:3513350');
  const wuwaGuiding = Boolean(status.dice_auto?.active || status.dice_auto?.cue?.trim());
  const wuwaEnabled = Boolean(status.dice_auto?.enabled);
  const wuwaAdaptLabel = wuwaGuiding
    ? '鸣潮 4.0 适配 · 方块对决指导中'
    : wuwaEnabled
      ? '鸣潮 4.0 适配 · 自动待机'
      : '鸣潮 4.0 适配 · 已暂停';
  const evidenceFeed = status.recent_qa.filter(item => !isSystemReceipt(item.id));
  const [homeView, setHomeView] = useState('chat');
  const [activityCount, setActivityCount] = useState(0);
  const seenActivity = useRef(new Set((status.system_activities ?? []).map(item => item.id)));
  useEffect(() => {
    const added = activityUnread(seenActivity.current, status.system_activities ?? [], homeView === 'chat');
    if (homeView === 'system') setActivityCount(0);
    else if (added) setActivityCount(count => count + added);
  }, [status.system_activities, homeView]);
  const memorySuggestion = status.memory_suggestion;
  const micPercent = Math.round(Math.min(100, Math.max(0, status.mic_level * 100)));
  const custom = status.persona_config.custom_companion;
  const customArtwork = useCompanionArtwork(custom?.artwork_id);
  const activeCharacter = getCharacterProfile(status.persona_config.tone, custom, customArtwork);
  const activeCustom = activeCharacter.id === 'custom' ? custom : undefined;
  const activeTtsProvider = effectiveTtsProvider(status.advanced_settings.api, status.persona_config.tone);
  const activeBailianReady = status.bailian_voice_personas?.includes(status.persona_config.tone) ?? false;
  const savedVoiceOverride = (
    status.advanced_settings.api.character_voice_bindings?.[activeTtsProvider]?.[status.persona_config.tone]
    ?? status.advanced_settings.api.character_voice_overrides?.[status.persona_config.tone]
    ?? ''
  ).trim();
  const activeCharVoiceOverride =
    activeTtsProvider !== 'fish-tts' && (savedVoiceOverride === 'auto' || parseFishVoiceId(savedVoiceOverride))
      ? ''
      : savedVoiceOverride;
  const activeFishOptions = status.fish_voice_options?.[status.persona_config.tone] ?? [];
  const defaultFishRefId =
    activeFishOptions.find((o) => o.recommended)?.id ?? activeFishOptions[0]?.id ?? '';
  const globalTtsVoice = activeTtsProvider === 'fish-tts' &&
    status.advanced_settings.api.tts_provider !== 'fish-tts' ? 'auto' : status.advanced_settings.api.tts_voice.trim();
  const effectiveVoiceForBadge =
    activeCharVoiceOverride === 'auto'
      ? 'auto'
      : activeCharVoiceOverride ||
        (activeTtsProvider === 'fish-tts' &&
        (!globalTtsVoice || globalTtsVoice === 'auto') &&
        defaultFishRefId
          ? defaultFishRefId
          : globalTtsVoice);
  const activeMimoReady = (status.mimo_master_personas ?? []).includes(status.persona_config.tone);
  const asrState = localAsrKind(status.local_asr?.state);
  const [check, setCheck] = useState('');
  const api = status.advanced_settings.api;
  const tone = status.persona_config.tone;
  const overrides = activeCustom || api.character_voice_providers?.[tone] || activeCharVoiceOverride;
  const tts = status.last_tts_notice ? '查看提示' : activeTtsProvider === 'local-sapi' ? '系统语音'
    : activeTtsProvider === 'edge-tts' ? '需联网'
    : activeTtsProvider === 'bailian-tts' ? (activeBailianReady ? '已配置' : '待配置')
    : status.effective_voice_key_ready !== undefined ? (status.effective_voice_key_ready ? '已配 Key' : '缺 Key')
    : activeTtsProvider !== api.tts_provider ? '待试听'
    : api.tts_api_key_configured ? '已配 Key' : '缺 Key';
  const mic = ({ unavailable: '不可用', silent: '无声', weak: '弱音', noise: '噪声',
    timeout: '超时', passed: '通过', cloud_skipped: '通过', missing_model: '通过',
    asr_failed: '通过', mismatch: '通过' } as Record<string, string>)[check] || (status.running ? '已启动' : '未试麦');
  const asr = api.asr_mode === 'cloud_only' ? (api.asr_api_key_configured ? '云端未测' : '云端缺 Key')
    : check === 'missing_model' ? '缺本地模型' : check === 'asr_failed' ? '识别失败' : check === 'mismatch' ? '试麦词不符'
    : asrState === 'ready' ? (check === 'passed' ? '本机通过' : '本地就绪')
    : api.asr_mode === 'cloud_light_fallback' && api.asr_api_key_configured ? '云端未测' : '未就绪';
  const audio = status.audio_config;
  const firstLine = audio.mode === 'push_to_talk' ? `按住 ${audio.ptt_hotkey || 'F8'} 说「你好」，说完松开。`
    : audio.mode === 'wake_name_only' || (status.coop_voice_active && audio.auto_protect_coop_voice)
      ? `请说「${audio.wake_name.trim() || '搭档名字'}，你好」。` : '直接说「你好」，说完稍停。';

  // 只有真正的组件故障才挂徽章：「模型还没下」是设计内的一步，不是故障；
  // 首次进入也不该常驻黄标，改用顶部可关闭提示条。
  const setupNeedsAttention =
    status.advanced_settings.api.asr_mode !== 'cloud_only' &&
    (asrState === 'worker_missing' ||
      asrState === 'interpreter_missing' ||
      asrState === 'start_failed' ||
      asrState === 'model_corrupted');

  function finishFirstRun() {
    setFirstRunDone(true);
    try {
      localStorage.setItem(FIRST_RUN_KEY, '1');
    } catch {
      // 忽略存储失败：只是下次仍会展示引导页。
    }
    setActiveTab('home');
  }

  function selectChatImage(file: File) {
    if (submittingQuestion.current) return;
    if (!/\.(png|jpe?g|webp)$/i.test(file.name) && !['image/png', 'image/jpeg', 'image/webp'].includes(file.type)) {
      setChatImageError('请选择 PNG、JPG 或 WebP 图片。');
      return;
    }
    if (file.size === 0 || file.size > CHAT_IMAGE_MAX_BYTES) {
      setChatImageError(file.size === 0 ? '这张图片是空文件。' : '图片不能超过 8 MB，请缩小后重试。');
      return;
    }
    setChatImageError(null);
    setChatImage({ file, preview: URL.createObjectURL(file) });
  }

  async function submitQuickQuestion() {
    const trimmed = quickQuestion.trim();
    if ((!trimmed && !chatImage) || submittingQuestion.current || topicSwitchPending) return;
    submittingQuestion.current = true;
    setSubmittingQuestion(true);
    setChatImageError(null);
    try {
      const imageBase64 = chatImage ? await readImageBase64(chatImage.file) : undefined;
      if (await onAskQuestion(trimmed, imageBase64)) {
        setQuickQuestion((current) => current === quickQuestion ? '' : current);
        setChatImage(null);
      }
    } catch {
      setChatImageError('无法读取这张图片，请重新选择。');
    } finally {
      submittingQuestion.current = false;
      setSubmittingQuestion(false);
    }
  }

  async function switchChatTopic(openTopic: () => Promise<boolean>) {
    setTopicSwitchPending(true);
    try {
      if (await openTopic()) {
        setQuickQuestion('');
        setChatImage(null);
        setChatImageError(null);
        setArchivesOpen(false);
      }
    } finally {
      setTopicSwitchPending(false);
    }
  }

  return (
    <div className="gm-shell">
      <aside className="gm-sidebar">
        <div className="gm-sidebar-brand" data-tauri-drag-region>
          <img src={appIcon} alt="GameMate" width={30} height={30} draggable={false} />
          <span className="gm-sidebar-title" data-tauri-drag-region>GameMate</span>
          {appVersion && (
            <VStack gap={0.5}>
              <HStack gap={1} wrap="wrap" align="center">
                <Button label={`v${appVersion}`} variant="ghost" size="sm" isLoading={updateChecking} onClick={() => void checkForUpdates()} tooltip="检查更新" />
                {updateInfo?.has_update && <Token label={`新版 v${updateInfo.latest_version}`} color="green" size="sm" onClick={() => setUpdateDialogOpen(true)} />}
              </HStack>
              {updateNotice && <Text type="supporting" size="xsm" role="status">{updateNotice}</Text>}
            </VStack>
          )}
        </div>

        <nav className="gm-nav" aria-label="主导航">
          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'roster' ? 'is-active' : ''}`}
            aria-current={activeTab === 'roster' ? 'page' : undefined}
            onClick={() => setActiveTab('roster')}
          >
            <IconPeople />
            <span className="gm-nav-label">搭档大厅</span>
            <Badge variant="neutral" label={`${CHARACTER_ROSTER.length}`} />
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'home' ? 'is-active' : ''}`}
            aria-current={activeTab === 'home' ? 'page' : undefined}
            onClick={() => setActiveTab('home')}
          >
            <IconHome />
            <span className="gm-nav-label">伴随主台</span>
            {status.running && <Badge variant="success" label="ON" />}
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'readiness' ? 'is-active' : ''}`}
            aria-current={activeTab === 'readiness' ? 'page' : undefined}
            onClick={() => setActiveTab('readiness')}
          >
            <IconClipboard />
            <span className="gm-nav-label">启动准备</span>
            {setupNeedsAttention && <Badge variant="warning" label="待完成" />}
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'models' ? 'is-active' : ''}`}
            aria-current={activeTab === 'models' ? 'page' : undefined}
            onClick={() => setActiveTab('models')}
          >
            <IconWaveform />
            <span className="gm-nav-label">模型与语音</span>
            {!status.advanced_settings.api.api_key_configured && (
              <Badge variant="warning" label="缺 Key" />
            )}
          </button>

          <button type="button" className={`gm-nav-btn ${activeTab === 'extensions' ? 'is-active' : ''}`}
            aria-current={activeTab === 'extensions' ? 'page' : undefined} onClick={() => setActiveTab('extensions')}>
            <IconClipboard /><span className="gm-nav-label">扩展与插件</span>
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'subtitle' ? 'is-active' : ''}`}
            aria-current={activeTab === 'subtitle' ? 'page' : undefined}
            onClick={() => setActiveTab('subtitle')}
          >
            <IconCaptions />
            <span className="gm-nav-label">电影字幕</span>
            <Badge
              variant={subtitleEnabled ? 'success' : 'neutral'}
              label={subtitleEnabled ? 'ON' : 'OFF'}
            />
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'appearance' ? 'is-active' : ''}`}
            aria-current={activeTab === 'appearance' ? 'page' : undefined}
            onClick={() => setActiveTab('appearance')}
          >
            <IconPalette />
            <span className="gm-nav-label">外观</span>
          </button>

          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'safety' ? 'is-active' : ''}`}
            aria-current={activeTab === 'safety' ? 'page' : undefined}
            onClick={() => setActiveTab('safety')}
          >
            <IconShield />
            <span className="gm-nav-label">反作弊与安全</span>
          </button>
          <button
            type="button"
            className={`gm-nav-btn ${activeTab === 'about' ? 'is-active' : ''}`}
            aria-current={activeTab === 'about' ? 'page' : undefined}
            onClick={() => setActiveTab('about')}
          >
            <IconInfo />
            <span className="gm-nav-label">关于</span>
          </button>
        </nav>

        {/* Bottom Pinned Partner Switcher */}
        <div className="gm-sidebar-footer">
          <button
            type="button"
            className="gm-mini-partner-btn"
            onClick={() => setActiveTab('roster')}
            title="点击前往搭档大厅更换出战 AI 娘"
          >
            <img
              src={activeCharacter.avatar}
              alt={activeCharacter.name}
              className={activeCharacter.avatarIsPixelArt ? 'gm-pixel-avatar' : undefined}
              width={48}
              height={48}
              style={{
                borderRadius: '50%',
                border: `2px solid ${activeCharacter.accentColor}`,
                objectFit: 'cover',
                flexShrink: 0,
              }}
            />
            <VStack gap={0}>
              <Text size="sm" weight="semibold">
                {activeCharacter.name}
              </Text>
              <Text type="supporting" size="xsm">
                {activeCharacter.shortTag} · 换人
              </Text>
            </VStack>
          </button>
        </div>
      </aside>

      <main className="gm-pane">
        <header className="gm-toolbar" data-tauri-drag-region>
          <h1 className="gm-toolbar-title" data-tauri-drag-region>{TAB_TITLES[activeTab]}</h1>
          <div className="gm-toolbar-trailing">
            <StatusDot
              variant={phaseMeta.variant}
              label={phaseMeta.label}
              isPulsing={phaseMeta.pulsing}
            />
            <span className="gm-toolbar-phase">{phaseMeta.label}</span>
            {hasNativeWindowShell() && (
              <button
                type="button"
                className="gm-icon-btn"
                onClick={onHideToTray}
                title="收起到系统托盘"
                aria-label="收起到系统托盘"
              >
                <IconTray />
              </button>
            )}
            <WindowControls />
          </div>
        </header>

        {commandError ? (
          <Banner status="error" container="section" title={commandError}
            isDismissable dismissLabel="关闭错误提示" onDismiss={onDismissCommandError} />
        ) : isBrowserPreview ? (
          <Banner status="info" container="section" title="浏览器预览 · 操作使用模拟数据" />
        ) : null}

        {status.pending_tool_approval && (
          <Banner status="warning" container="section" title={status.pending_tool_approval.kind === 'save_backup' ? '确认本地存档备份' : status.pending_tool_approval.kind === 'minecraft_shader' ? '安装 Minecraft 光影包' : status.pending_tool_approval.kind === 'mcp_tool' ? 'MCP 工具等待确认' : status.pending_tool_approval.kind === 'musicdl_install' ? '安装 musicdl' : status.pending_tool_approval.kind === 'musicdl' ? 'musicdl 终端等待确认' : status.pending_tool_approval.export_to_desktop ? '桌面 Markdown 导出等待确认' : 'Agent 委派等待确认'}
            description={!remaining ? '本次授权已过期，若仍需执行，请重新发起请求。' : status.pending_tool_approval.kind === 'save_backup' ? status.pending_tool_approval.task_preview : status.pending_tool_approval.kind === 'minecraft_shader' ? `${status.pending_tool_approval.task_preview}。确认后下载一次，不覆盖已有文件。` : status.pending_tool_approval.kind === 'mcp_tool' ? `${status.pending_tool_approval.task_preview}。确认后调用一次；可以说「确认执行」或「取消」。` : status.pending_tool_approval.kind === 'desktop_save' ? '保存以下已有回答为桌面 Markdown，不生成新内容；确认后创建新文件，不覆盖。可以说「确认执行」或「取消」。' : status.pending_tool_approval.kind === 'musicdl_install' ? '允许后会在后台运行 Python pip 安装。完成后可在系统动态查看结果。' : status.pending_tool_approval.kind === 'musicdl' ? `下载关键词：${status.pending_tool_approval.task_preview}。确认后打开本机终端，由你自行选曲，仅使用有权内容。可以说「确认执行」或「取消」。` : `交给 ${status.pending_tool_approval.target ?? status.pending_tool_approval.agent}：${status.pending_tool_approval.task_preview}。${status.pending_tool_approval.export_to_desktop ? '成功后由 GameMate 在系统桌面创建新 Markdown 文件，不覆盖已有文件；' : ''}可以说「确认执行」或「取消」。`}
            collapsible={false}
            endContent={<HStack gap={2}>
              <Text size="sm">{expiry && new Date(expiry).toLocaleTimeString()} · {remaining ? `剩余 ${remaining} 秒` : '已过期'}</Text>
              <Button label="允许这次" size="sm" isDisabled={!remaining} clickAction={() => !expiry || Date.now() >= expiry ? Promise.resolve() : onAgentCommand({ cmd: 'resolve_tool_approval', payload: { task_id: status.pending_tool_approval!.task_id, accept: true } }).then(() => {})} />
              <Button label="这次不行" size="sm" clickAction={() => onAgentCommand({ cmd: 'resolve_tool_approval', payload: { task_id: status.pending_tool_approval!.task_id, accept: false } }).then(() => {})} />
            </HStack>}>
            {status.pending_tool_approval.kind === 'desktop_save' && <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', maxHeight: 260, overflowY: 'auto' }}>{status.pending_tool_approval.markdown_preview ?? status.pending_tool_approval.task_preview}</pre>}
            {status.pending_tool_approval.kind === 'musicdl_install' && <Text size="sm" wordBreak="break-word">{status.pending_tool_approval.target ? `程序：${status.pending_tool_approval.target}；参数：-m pip install musicdl` : '浏览器模拟，不启动真实程序。'}</Text>}
          </Banner>
        )}
        {setupNeedsAttention && !setupBannerDismissed && (
          <Banner
            status="warning"
            container="section"
            title={status.local_asr?.detail ?? '本地语音组件缺失，请重新安装或点击修复'}
            isDismissable
            dismissLabel="稍后处理"
            onDismiss={() => setSetupBannerDismissed(true)}
          />
        )}

        <div key={activeTab} className={`gm-pane-body ${activeTab === 'home' ? 'is-fixed' : ''}`}>
          {activeTab === 'readiness' && (
            <PreFlight onCheckResult={setCheck}
              status={status}
              chat={preparationChat}
              isDesktop={!isBrowserPreview}
              onProbeLocalAsr={onProbeLocalAsr}
              onOpenApiKey={onOpenApiKey}
              onSaveApiKey={onSaveApiKey}
              onOpenModels={() => setActiveTab('models')}
              onStartModelDownload={onStartModelDownload}
              onPauseModelDownload={onPauseModelDownload}
              onImportModel={onImportModel}
              onUseFreeVoice={async () => {
                const saved = await onSaveSettings(
                  {
                    ...status.advanced_settings,
                    api: { ...status.advanced_settings.api, tts_provider: 'local-sapi', tts_voice: 'auto' },
                  },
                  null,
                  null,
                  null,
                );
                return saved;
              }}
              onPrepareTelemetry={onPrepareTelemetry}
              onSelectLauncher={onSelectLauncher}
              onOpenModDownload={onOpenModDownload}
              onOpenModPackage={onOpenModPackage}
              onEnterDeck={finishFirstRun}
            />
          )}
          {activeTab === 'home' && (
            <div
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: '14px',
                height: '100%',
                minHeight: 0,
                overflow: 'hidden',
              }}
            >
              {/* Compact Single Status Bar */}
              <Card variant="muted" padding={3}>
                <HStack justify="between" align="center" wrap="wrap" gap={2}>
                  <HStack gap={2} align="center" wrap="wrap">
                    <Badge variant={gameSummary.variant} label={gameSummary.badge} />
                    <Text size="sm" weight="semibold">
                      {gameSummary.title}
                    </Text>
                    {currentSave && (
                      <span title={currentSave.summary_line}>
                        <Token size="sm" color="blue" label={compactSaveBadge(currentSave.summary_line)} />
                      </span>
                    )}
                    {isEldenRingAttached && status.live_telemetry && (
                      <Token
                        size="sm"
                        color="green"
                        label={`实时遥测 · ${status.live_telemetry.region_name ?? status.live_telemetry.map_id_str ?? '在线'}`}
                      />
                    )}
                    {isEldenRingAttached && status.live_telemetry?.nearby_threats &&
                      status.live_telemetry.nearby_threats.length > 0 && (
                        <Token
                          size="sm"
                          color="orange"
                          label={`⚠ ${status.live_telemetry.nearby_threats[0].name} · ${status.live_telemetry.nearby_threats[0].bearing} ${Math.round(status.live_telemetry.nearby_threats[0].distance_m)}m`}
                        />
                      )}
                    {isWuwaAttached && (
                      <button
                        type="button"
                        onClick={() => setWuwaView('dice')}
                        aria-label={`${wuwaAdaptLabel}，点击打开鸣潮 4.0 游戏适配`}
                        title="点击打开鸣潮 4.0 游戏适配与活动地图"
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: 6,
                          padding: '2px 10px',
                          minHeight: 24,
                          borderRadius: 'var(--gm-radius-full, 999px)',
                          border: `1px solid ${wuwaGuiding ? 'var(--gm-success)' : wuwaEnabled ? 'var(--gm-selected-border)' : 'var(--gm-border-subtle)'}`,
                          background: wuwaGuiding ? 'var(--gm-success-bg)' : wuwaEnabled ? 'var(--gm-selected)' : 'var(--gm-fill-muted)',
                          color: wuwaGuiding ? 'var(--gm-success)' : 'var(--gm-text)',
                          font: 'inherit',
                          fontSize: 12,
                          fontWeight: 600,
                          cursor: 'pointer',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        <span
                          aria-hidden="true"
                          style={{
                            width: 6,
                            height: 6,
                            borderRadius: '50%',
                            background: wuwaGuiding ? 'var(--gm-success)' : wuwaEnabled ? 'var(--gm-accent)' : 'var(--gm-text-3)',
                          }}
                        />
                        <span>{wuwaAdaptLabel}</span>
                      </button>
                    )}
                  </HStack>

                  <HStack gap={2} align="center" wrap="wrap">
                    <Button
                      variant={noGame ? 'primary' : 'secondary'}
                      size="sm"
                      label="游戏启动台"
                      onClick={() => {
                        setGameLauncherOpen(true);
                        if (!isBrowserPreview) void onCheckGameInstallation();
                      }}
                    />
                    <Button
                      variant="secondary"
                      size="sm"
                      label="个性化设置"
                      onClick={() => setPersonalizationOpen(true)}
                    />
                    <Button size="sm" label="检查与修复" onClick={() => setActiveTab('readiness')} />
                    {hasNativeWindowShell() && (
                      <Button
                        variant="ghost"
                        size="sm"
                        label="隐身托盘"
                        onClick={onHideToTray}
                      />
                    )}
                  </HStack>
                </HStack>
                <Text size="sm" role="status">麦克风 · {mic}　识别 · {asr}　对话 · {api.api_key_configured ? '已配 Key' : '缺 Key，仅本地功能'}　播报 · {tts}</Text>
                {status.running && evidenceFeed.length > 0 && <Text size="sm">　·　{firstLine}</Text>}
                {trayNotice && (
                  <Text type="supporting" size="xsm">
                    {trayNotice}
                  </Text>
                )}
                {noGame && status.last_launcher_notice && (
                  <Text type="supporting" size="xsm">
                    {status.last_launcher_notice}
                  </Text>
                )}
                {status.last_tts_notice && (
                  <Text type="supporting" size="xsm">
                    ⚠ 语音引擎提示：{status.last_tts_notice}
                  </Text>
                )}
              </Card>

              {/* Main 2-Column Stage: Left Active Hero Launch + Right Live Dialogue Feed */}
              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'minmax(290px, 330px) minmax(0, 1fr)',
                  gridTemplateRows: 'minmax(0, 1fr)',
                  gap: '16px',
                  flex: 1,
                  minHeight: 0,
                  overflow: 'hidden',
                  alignItems: 'stretch',
                }}
              >
                {/* Left Hero Launch Card */}
                <div className="gm-home-col">
                <Card padding={3}>
                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      height: '100%',
                      minHeight: 0,
                      overflowY: 'auto',
                      paddingRight: '2px',
                      gap: '10px',
                    }}
                  >
                    {/* Atmospheric Standing Portrait Showcase */}
                    <div
                      style={{
                        position: 'relative',
                        height: '176px',
                        flexShrink: 0,
                        borderRadius: '12px',
                        overflow: 'hidden',
                        background: `radial-gradient(circle at 50% 42%, ${activeCharacter.auraColor} 0%, var(--gm-hero-fade) 76%)`,
                        border: activeCustom ? '1px solid var(--gm-border-subtle)' : `1px solid ${activeCharacter.accentColor}55`,
                        display: 'flex',
                        alignItems: 'flex-end',
                        justifyContent: 'center',
                      }}
                    >
                      <img
                        src={activeCharacter.portrait}
                        alt={`${activeCharacter.name}立绘`}
                        style={{
                          height: '170px',
                          width: 'auto',
                          objectFit: 'contain',
                          filter: `drop-shadow(0 10px 20px ${activeCharacter.auraColor})`,
                        }}
                      />

                      <div style={{ position: 'absolute', top: 8, left: 8 }}>
                        <Badge variant="info" label={activeCharacter.shortTag} />
                      </div>

                      <div style={{ position: 'absolute', top: 6, right: 6 }}>
                        <Button
                          variant="ghost"
                          size="sm"
                          label="换搭档"
                          onClick={() => setActiveTab('roster')}
                        />
                      </div>

                      <div
                        className="gm-hero-card-nameplate"
                        style={{
                          position: 'absolute',
                          left: 0,
                          right: 0,
                          bottom: 0,
                        }}
                      >
                        <VStack gap={0}>
                          <Text weight="semibold" color="inherit">{activeCharacter.name}</Text>
                          <Text type="supporting" size="xsm" color="inherit">
                            {sanitizeVoiceDisplayLabel(
                              status.effective_voice,
                              formatTtsBadgeLabel(
                                activeTtsProvider,
                                activeCustom?.fish_voice_id ?? effectiveVoiceForBadge,
                                activeMimoReady,
                                activeFishOptions.some((option) => option.id === effectiveVoiceForBadge),
                                activeBailianReady,
                              ),
                            )}
                          </Text>
                        </VStack>
                      </div>
                    </div>

                    {/* Primary CTA & Quick Controls */}
                    <VStack gap={2}>
                      <Button
                        variant={status.running ? 'destructive' : 'primary'}
                        label={status.running ? '停止语音伴随' : '启动语音伴随'}
                        isDisabled={sessionPending}
                        onClick={onToggleSession}
                      />

                      <HStack gap={2}>
                        <Button
                          variant="secondary"
                          size="sm"
                          label="试听台词"
                          onClick={onPreviewVoice ?? onTestDeathTease}
                        />
                        <Button
                          variant="ghost"
                          size="sm"
                          label="音色设置"
                          onClick={() => setActiveTab('models', 'tts')}
                        />
                        <Button
                          variant="ghost"
                          size="sm"
                          label={`闭嘴 ${status.audio_config.stop_hotkey && status.audio_config.stop_hotkey !== 'None' ? status.audio_config.stop_hotkey : ''}`.trim()}
                          onClick={onInterruptSpeech}
                        />
                      </HStack>

                      <ProgressBar
                        label={
                          status.audio_config.mode === 'push_to_talk'
                            ? `麦克风电平（按住 ${status.audio_config.ptt_hotkey || 'F8'} 说话）`
                            : '麦克风实时电平'
                        }
                        value={micPercent}
                        max={100}
                        variant={status.running ? 'success' : 'neutral'}
                        hasValueLabel
                      />

                      <SegmentedControl
                        label="触发模式"
                        size="sm"
                        layout="fill"
                        value={status.audio_config.mode}
                        onChange={(val) =>
                          onAudioChange({
                            ...status.audio_config,
                            mode: val as ListeningMode,
                          })
                        }
                      >
                        <SegmentedControlItem value="auto_jarvis" label="全自动" />
                        <SegmentedControlItem value="wake_name_only" label="喊名字" />
                        <SegmentedControlItem value="push_to_talk" label="按键" />
                      </SegmentedControl>

                    </VStack>
                  </div>
                </Card>
                </div>

                {/* Right Live Dialogue & Evidence Stream */}
                <div className="gm-home-col">
                <Card padding={3}>
                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      justifyContent: 'space-between',
                      height: '100%',
                      minHeight: 0,
                      gap: '12px',
                    }}
                  >
                    <HStack justify="between" align="center" wrap="wrap" gap={2}>
                      <HStack gap={2} align="center">
                        <TabList value={homeView} onChange={value => { setHomeView(value); if (value === 'system') setActivityCount(0); }}>
                          <Tab value="chat" label="聊天" />
                          <Tab value="system" label="系统动态" endContent={activityCount > 0 ? <Badge label={`${activityCount}`} /> : undefined} />
                        </TabList>
                        {homeView === 'chat' && <Badge variant="neutral" label={`${evidenceFeed.length}`} />}
                        {status.conversation_turns > 0 && (
                          <Badge variant="info" label={`连续记忆 ${status.conversation_turns} 轮`} />
                        )}
                      </HStack>
                      <HStack gap={1} wrap="wrap">
                        <Button
                          variant="ghost"
                          size="sm"
                          label="对话存档"
                          onClick={() => { setConfirmDelete(null); setArchivesOpen(true); }}
                          isDisabled={topicSwitchPending}
                        />
                        <Button
                          variant="ghost"
                          size="sm"
                          label="开启新话题"
                          onClick={() => void switchChatTopic(onClearConversation)}
                          isDisabled={topicSwitchPending || isSubmittingQuestion}
                        />
                      </HStack>
                    </HStack>

                    {homeView === 'chat' && memorySuggestion && (
                      <Card padding={2} variant="muted">
                        <VStack gap={1}>
                          <Text weight="semibold">要记住这条偏好吗？</Text>
                          <Text size="sm" wordBreak="break-word">{memorySuggestion.text}</Text>
                          <HStack gap={1} wrap="wrap">
                            <Button
                              size="sm"
                              variant="primary"
                              label="记住"
                              onClick={() => void onResolveMemorySuggestion(memorySuggestion.id, true)}
                            />
                            <Button
                              size="sm"
                              variant="ghost"
                              label="不用记"
                              onClick={() => void onResolveMemorySuggestion(memorySuggestion.id, false)}
                            />
                          </HStack>
                        </VStack>
                      </Card>
                    )}

                    {homeView === 'system' ? <SystemActivities items={status.system_activities ?? []} tasks={status.agent_tasks ?? []} sessionKey={status.conversation_revision} onPermissions={() => setActiveTab('extensions')} /> : <div
                      style={{
                        flex: 1,
                        minHeight: 0,
                        overflowY: 'auto',
                        paddingRight: '4px',
                      }}
                    >
                      {evidenceFeed.length === 0 ? (
                        <div
                          style={{
                            height: '100%',
                            display: 'flex',
                            alignItems: 'center',
                            justifyContent: 'center',
                          }}
                        >
                          <EmptyState
                            isCompact
                            title={status.running ? '语音伴随已启动' : '搭档正在待命'}
                            description={status.running ? firstLine : noGame
                              ? '启动语音伴随后可以直接聊，也可以在下方发文字。'
                              : '点击左侧“启动语音伴随”后直接开口，或在下方输入问题测试截屏识图 + 语音播报。'}
                          />
                        </div>
                      ) : (
                        <VStack gap={3}>
                          {evidenceFeed.map((item) => {
                            // 历史消息锁定当时的发言角色，避免切换搭档后旧气泡头像/昵称跟着变。
                            const speaker = item.persona_tone
                              ? getCharacterProfile(item.persona_tone, custom, customArtwork)
                              : activeCharacter;
                            const latency = item.latency;
                            const resultLabel = item.failure ? QA_FAILURE_LABELS[item.failure] : item.refused ? '模型未作答' : null;
                            const origin = latency?.asr_ms != null ? '说完' : '发送';
                            const timingLabel = latency?.playback_start_ms != null
                              ? `${origin}到播报 ${latency.playback_start_ms} ms`
                              : latency
                                ? `${origin}到答复 ${latency.reply_ready_ms} ms`
                                : item.first_token_ms > 1
                                  ? `模型首字 ${item.first_token_ms} ms`
                                  : '本地反馈';
                            const stages = [
                              latency?.fish_streaming ? 'Fish Audio 流式' : null,
                              latency?.asr_ms != null ? `识别 ${latency.asr_ms} ms` : null,
                              latency && item.first_token_ms > 0 ? `模型首字 ${item.first_token_ms} ms` : null,
                            ].filter(Boolean).join(' · ');
                            return (
                              <Card key={item.id} variant="muted" padding={3}>
                                <VStack gap={2}>
                                  <HStack justify="between" align="center" wrap="wrap" gap={1}>
                                    <HStack gap={1.5} align="center" wrap="wrap">
                                      <img
                                        src={speaker.avatar}
                                        alt={speaker.name}
                                        className={speaker.avatarIsPixelArt ? 'gm-pixel-avatar' : undefined}
                                        width={22}
                                        height={22}
                                        style={{ borderRadius: '6px', objectFit: 'cover' }}
                                      />
                                      <Token
                                        size="sm"
                                        color={resultLabel ? 'orange' : 'green'}
                                        label={resultLabel ?? timingLabel}
                                      />
                                      {stages && <Text type="supporting" size="xsm">{stages}</Text>}
                                    </HStack>
                                    <Text type="supporting" size="xsm">
                                      {new Date(item.timestamp_ms).toLocaleTimeString()}
                                    </Text>
                                  </HStack>

                                  <Text weight="semibold" size="sm">
                                    {item.evidence_sources.includes('法环 · 主动搭话') || item.id.startsWith('proactive-')
                                      ? item.question
                                      : `你：${item.question}`}
                                  </Text>
                                  <Text size="sm">
                                    {item.failure ? 'GameMate' : speaker.name}：{item.answer}
                                  </Text>
                                  {!!item.news_references?.length && (
                                    <VStack gap={1}>
                                      {item.news_references.map((source) => (
                                        <HStack key={source.url} gap={1} wrap="wrap" align="center" justify="between">
                                          <VStack gap={0.5}>
                                            <Text size="sm" wordBreak="break-word">{source.title}</Text>
                                            <Text type="supporting" size="xsm">
                                              {[source.official ? '官方' : '媒体', source.source, source.published_date,
                                                source.fetched_at === 0 ? '内置公告'
                                                  : source.cached ? `缓存于 ${new Date(source.fetched_at * 1000).toLocaleString()}` : '刚查到',
                                              ].join(' · ')}
                                            </Text>
                                          </VStack>
                                          <Button size="sm" variant="ghost" label="打开原文" onClick={() => void onOpenNewsArticle(source.url)} />
                                        </HStack>
                                      ))}
                                    </VStack>
                                  )}
                                </VStack>
                              </Card>
                            );
                          })}
                        </VStack>
                      )}
                    </div>}

                    {homeView === 'chat' && <section onPaste={(event) => {
                      const file = Array.from(event.clipboardData.files).find((item) => item.type.startsWith('image/'));
                      if (file) {
                        event.preventDefault();
                        selectChatImage(file);
                      }
                    }}>
                      <VStack gap={1} paddingBlockStart={1}>
                        {chatImage && (
                          <HStack gap={2} vAlign="center">
                            <img
                              src={chatImage.preview}
                              alt="待发送的图片"
                              style={{ width: 'var(--spacing-10)', height: 'var(--spacing-10)', objectFit: 'contain' }}
                              onError={() => {
                                if (submittingQuestion.current) return;
                                setChatImage((current) => current === chatImage ? null : current);
                                setChatImageError('无法预览这张图片，请选一张可打开的图片。');
                              }}
                            />
                            <VStack style={{ flex: 1, minWidth: 0 }}>
                              <Text size="sm" maxLines={1}>{chatImage.file.name}</Text>
                              <Text size="sm" color="secondary">发送后交给当前模型识图</Text>
                            </VStack>
                            <Button size="sm" variant="ghost" label="移除图片" isDisabled={isSubmittingQuestion}
                              onClick={() => { setChatImage(null); setChatImageError(null); }} />
                          </HStack>
                        )}
                        {chatImageError && <output aria-live="polite"><Text size="sm">{chatImageError}</Text></output>}
                        <input
                          ref={fileInput}
                          type="file"
                          accept="image/png,image/jpeg,image/webp,.png,.jpg,.jpeg,.webp"
                          hidden
                          onChange={(event) => {
                            const file = event.currentTarget.files?.[0];
                            if (file) selectChatImage(file);
                            event.currentTarget.value = '';
                          }}
                        />
                        <HStack gap={2} vAlign="end">
                          <VStack style={{ flex: 1, minWidth: 0 }}>
                            <TextInput
                              label={attachedGame ? `问 ${attachedGame.display_name.replace(/[《》]/g, '')}` : '文字聊天'}
                              value={quickQuestion}
                              placeholder={chatImage ? '可以问图里的内容…' : '输入问题…'}
                              width="100%"
                              onChange={setQuickQuestion}
                              onEnter={submitQuickQuestion}
                            />
                          </VStack>
                          <Button label="添加图片" tooltip="选择图片，也可以粘贴截图" isDisabled={isSubmittingQuestion}
                            onClick={() => fileInput.current?.click()} />
                          <Button
                            variant="primary"
                            label={!isEldenRingAttached || chatImage ? '发送' : '抓帧提问'}
                            isDisabled={(!quickQuestion.trim() && !chatImage) || topicSwitchPending}
                            isLoading={isSubmittingQuestion}
                            onClick={submitQuickQuestion}
                          />
                        </HStack>
                      </VStack>
                    </section>}
                  </div>
                </Card>
                </div>
              </div>
            </div>
          )}

          {activeTab === 'roster' && (
            <PartnerHall
              status={status}
              customArtwork={customArtwork}
              onSaveCustomCompanion={onSaveCustomCompanion}
              onPersonaChange={onPersonaChange}
              onTestVoice={onPreviewVoice ?? onTestDeathTease}
              onCustomizeVoice={(persona) => {
                setBailianSetupPersona(persona);
                setActiveTab('models');
              }}
              onQuickSaveAdvancedSettings={(next: AdvancedSettings) =>
                onSaveSettings(next, null, null, null)
              }
            />
          )}

          {activeTab === 'models' && (
            <ModelsAndVoicePanel target={target} leaveGuard={leaveGuard}
              onPreview={onPreviewVoice ?? onTestDeathTease}
              voiceSummary={`当前生效 · ${sanitizeVoiceDisplayLabel(
                status.effective_voice,
                formatTtsBadgeLabel(
                  activeTtsProvider,
                  activeCustom?.fish_voice_id ?? effectiveVoiceForBadge,
                  activeMimoReady,
                  activeFishOptions.some((option) => option.id === effectiveVoiceForBadge),
                  activeBailianReady,
                ),
              )} · ${overrides ? '搭档专属覆盖' : '全局设置'} · ${tts}`}
              onOpenExtensions={() => setActiveTab('extensions')}
              status={status}
              bailianSetupPersona={bailianSetupPersona}
              onAudioChange={onAudioChange}
              onInterruptSpeech={onInterruptSpeech}
              onSaveSettings={onSaveSettings}
              onGoToCompanion={() => setActiveTab('home')}
              onConfigureBailian={async (key, voiceMap, persona) => {
                const saved = await onConfigureBailian(key, voiceMap, persona);
                if (saved && persona) changeTab('roster');
                return saved;
              }}
              onSavePlayerPreferences={onSavePlayerPreferences}
              onOpenApiKey={onOpenApiKey}
            />
          )}

          {activeTab === 'extensions' && <ExtensionsPanel onSongs={() => setActiveTab('models', 'songs')} status={status} onSaveSettings={onSaveSettings} onMediaCommand={onMediaCommand} onAgentCommand={onAgentCommand} onMcpCommand={onMcpCommand} onAnnouncerCommand={onAnnouncerCommand} />}
          {activeTab === 'subtitle' && (
            <SubtitleSettingsPanel
              subtitleEnabled={subtitleEnabled}
              lyricsEnabled={lyricsEnabled}
              subtitleLocked={subtitleLocked}
              subtitleStyle={subtitleStyle}
              onToggleSubtitle={onToggleSubtitle}
              onToggleLyrics={onToggleLyrics}
              onToggleSubtitleLock={onToggleSubtitleLock}
              onResetSubtitlePosition={onResetSubtitlePosition}
              onSubtitleStyleChange={onSubtitleStyleChange}
              onPreviewSubtitle={onPreviewSubtitle}
              onResetSubtitleStyle={onResetSubtitleStyle}
            />
          )}

          {activeTab === 'appearance' && <AppearanceSettingsPanel />}

          {activeTab === 'about' && (
            <AboutPanel
              appVersion={appVersion}
              updateInfo={updateInfo}
              checkingUpdate={updateChecking}
              updateNotice={updateNotice}
              onCheckUpdate={() => void checkForUpdates()}
              onOpenUpdateDialog={() => setUpdateDialogOpen(true)}
              onOpenReleases={() => openGitHub(RELEASES_URL)}
              onOpenRepo={() => openGitHub(GAME_MATE_REPO)}
            />
          )}

          {activeTab === 'safety' && (
            <SafetySettingsPanel status={status} onSaveSettings={onSaveSettings} />
          )}
        </div>
      </main>
      {starEnabled && star && !updateDialogOpen && shouldShowStarPrompt(star, inCombat) && (
        <Dialog isOpen width={420} padding={4} onOpenChange={(open) => {
          if (!open) persistStar(snoozeStarPrompt(star));
        }}>
          <DialogHeader title="已经陪你满 1 小时啦" />
          <VStack gap={3} paddingBlockStart={3}>
            <Text>GameMate 是免费开源的个人项目。如果这 1 小时用着还顺手，欢迎去 GitHub 给仓库点一颗免费的 Star，你的支持就是继续更新的动力。</Text>
            <Button variant="primary" label="去 GitHub 点个 Star" onClick={() => {
              openGitHub(GAME_MATE_REPO);
              persistStar(completeStarPrompt(star));
            }} />
            <Button variant="secondary" label="稍后再说" onClick={() => persistStar(snoozeStarPrompt(star))} />
            <Button variant="ghost" label="不再提醒" onClick={() => persistStar(completeStarPrompt(star))} />
          </VStack>
        </Dialog>
      )}
      {updateDialogOpen && updateInfo?.has_update && (
        <Dialog isOpen onOpenChange={setUpdateDialogOpen} padding={4} maxHeight="88dvh" width={480}>
          <DialogHeader title={updateInfo.release_title} subtitle={`当前 v${updateInfo.current_version} · 新版 v${updateInfo.latest_version}`} onOpenChange={setUpdateDialogOpen} />
          <VStack gap={3} paddingBlockStart={3} isScrollable>
            {updateInfo.published_at && <Text type="supporting" size="sm">发布日期：{updateInfo.published_at}</Text>}
            <Text wordBreak="break-word" style={{ whiteSpace: 'pre-wrap' }}>{updateInfo.notes_preview || '发布说明请见 GitHub 页面。'}</Text>
            {updateInfo.installer_name && <Text type="supporting" size="sm" wordBreak="break-word">安装包：{updateInfo.installer_name}</Text>}
            <Text type="supporting" size="sm">下载后请对照同版本 SHA256SUMS.txt 核对哈希</Text>
            <Button label="前往 GitHub 发布页" variant="primary" onClick={() => openGitHub(updateInfo.release_url)} />
            {installerUrl && isInstallerUrl(installerUrl) && (
              <Button label="直接下载安装包" variant="secondary" onClick={() => openGitHub(installerUrl)} />
            )}
          </VStack>
        </Dialog>
      )}
      {wuwaView && <WuwaDesk initial={wuwaView} auto={status.dice_auto} report={status.dice} game={JSON.stringify(status.game_status)} close={()=>setWuwaView(null)}/>}
      {archivesOpen && (
        <Dialog
          isOpen
          onOpenChange={setArchivesOpen}
          width={480}
          maxHeight="88dvh"
          padding={4}
          className="gm-conversation-archives-dialog"
        >
          <DialogHeader title="对话存档" subtitle="最近三个已保存的话题" onOpenChange={setArchivesOpen} />
          <VStack gap={2} paddingBlockStart={3} isScrollable>
            {status.conversation_archives.length === 0 && (
              <EmptyState isCompact title="暂无存档" description="开启新话题后，可以在这里继续刚才的对话。" />
            )}
            {status.conversation_archives.map((archive) => (
              <Card key={archive.id} padding={2}>
                <HStack align="center" justify="between" wrap="wrap" gap={2}>
                  <VStack gap={0.5}>
                    <Text size="sm" weight="semibold" wordBreak="break-word">{archive.title}</Text>
                    <Text type="supporting" size="xsm">{new Date(archive.updated_at_ms).toLocaleString()}</Text>
                  </VStack>
                  {confirmDelete === archive.id ? <VStack gap={1}>
                    <Text size="sm">同时删除这段对话的待提醒事项，无法恢复。</Text>
                    <HStack gap={2}>
                      <Button label="取消" size="sm" variant="secondary" onClick={() => setConfirmDelete(null)} />
                      <Button label="确认删除" size="sm" isDisabled={topicSwitchPending || isSubmittingQuestion}
                        onClick={() => void (async () => {
                          setTopicSwitchPending(true);
                          try { if (await onDeleteConversationArchive(archive.id)) setConfirmDelete(null); }
                          finally { setTopicSwitchPending(false); }
                        })()} />
                    </HStack>
                  </VStack> : <Button label="删除存档" size="sm" variant="secondary"
                    isDisabled={topicSwitchPending || isSubmittingQuestion} onClick={() => setConfirmDelete(archive.id)} />}
                  <Button
                    variant="secondary"
                    size="sm"
                    label="继续对话"
                    onClick={() => void switchChatTopic(() => onOpenConversationArchive(archive.id))}
                    isDisabled={topicSwitchPending || isSubmittingQuestion}
                  />
                </HStack>
              </Card>
            ))}
          </VStack>
        </Dialog>
      )}
      {gameLauncherOpen && (
        <GameLauncherDialog
          isDesktop={!isBrowserPreview}
          isEldenRingRunning={isEldenRingAttached}
          activeGameId={attachedGame?.game_id ?? null}
          isPvpPaused={typeof status.game_status === 'object' && 'paused_for_pvp' in status.game_status}
          pack={status.minecraft_pack}
          backupSource={status.advanced_settings.save_backup_source}
          onBackupSource={(path) => onSaveSettings({ ...status.advanced_settings, save_backup_source: path }, null, null, null)}
          instance={status.advanced_settings.minecraft_instance_dir}
          onInstance={(path) => onSaveSettings({ ...status.advanced_settings, minecraft_instance_dir: path }, null, null, null)}
          launcherPath={status.advanced_settings.save.elden_ring_mod_launcher_path}
          launcherNotice={status.last_launcher_notice}
          setup={status.env_health}
          onClose={() => setGameLauncherOpen(false)}
          onLaunchMod={onLaunchEldenRingMod}
          onCheckInstallation={onCheckGameInstallation}
          onPackUpdated={onPackUpdated}
          onSelectLauncher={(path) => onSaveSettings({
            ...status.advanced_settings,
            save: { ...status.advanced_settings.save, elden_ring_mod_launcher_path: path },
          }, null, null, null)}
        />
      )}
      {personalizationOpen && (
        <PersonalizationDialog
          audioConfig={status.audio_config}
          personaConfig={status.persona_config}
          advancedSettings={status.advanced_settings}
          onAudioChange={onAudioChange}
          onPersonaChange={onPersonaChange}
          onSaveSettings={onSaveSettings}
          onWeatherCity={onWeatherCity}
          onMemory={() => { setPersonalizationOpen(false); setActiveTab('models', 'memory'); }}
          onClose={() => setPersonalizationOpen(false)}
        />
      )}
    </div>
  );
}

import WuwaDesk from './WuwaDesk';
