import { Banner, Button, EmptyState, Spinner, VStack } from '@astryxdesign/core';
import { useEffect, useRef, useState } from 'react';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { mergeSystemActivities } from './types/systemActivity';
import { ControlDeck } from './components/ControlDeck';
import { PreFlight } from './components/PreFlight';
import {
  DEFAULT_SUBTITLE_STYLE,
  dispatchCoreCommand,
  hasNativeWindowShell,
  hideWindowToTray,
  isCoreRuntimeConnected,
  loadSubtitleStyle,
  notifyPreparationReportChanged,
  openEldenRingModPackage,
  openModEngineDownload,
  openApiKeyPage,
  openNewsArticle,
  pauseModelDownload,
  pickAndImportModel,
  prepareEldenRingTelemetry,
  saveCustomCompanion,
  selectEldenRingModLauncher,
  startModelDownload,
  type ApiKeyProvider,
  type CompanionArtwork,
  previewSubtitleOverlay,
  resetSubtitleOverlayPosition,
  saveSubtitleStyle,
  setLyricsOverlayEnabled,
  setSubtitleOverlayEnabled,
  setSubtitleOverlayLocked,
  showMainModelSettings,
  subscribeCoreEvents,
  subscribePreparationReportChanged,
  subscribeSubtitleOverlayStateChanged,
  subscribeSubtitlePositionChanged,
  updateSubtitleOverlayStyle,
  type SubtitleStyleConfig,
} from './services/coreBridge';
import type {
  AdvancedSettings,
  AnnouncerCommand,
  AudioConfig,
  CoreCommand,
  CoreEvent,
  PersonaConfig,
  PersonaTone,
  SnapshotStatus,
} from './types/protocol';
import { ANNOUNCER_ERROR_MESSAGES, acceptAnnouncerState } from './types/announcer';
import { useAppearance } from './theme/ThemeProvider';
import { isTauri, revealMainWindow } from './theme/native';

const SUBTITLE_OPT_IN_KEY = 'gamemate_subtitle_opt_in';

const CORE_ERROR_MESSAGES = new Map([
  ...ANNOUNCER_ERROR_MESSAGES,
  ['agents_disabled', '外部 Agent 联动已关闭。'],
  ['agent_not_found', '未找到可用的本机 Agent 入口，请重新检测。'],
  ['agent_pwsh_missing', '工具只有 PowerShell 入口，但未找到 pwsh.exe 或 powershell.exe。'],
  ['agent_invalid_option', '模型和机器人名称只能包含文字、数字、点、横线或下划线；机器人名称还支持中文全角括号。'],
  ['agent_invalid_task', '请输入有效任务，任务不能以前导横线开头。'],
  ['agent_queue_full', '后台任务已满，请等待或取消部分任务。'],
  ['agent_approval_pending', '已有 Orca 委派等待审批，请先处理。'],
  ['agent_unknown_task', '任务已不存在，请刷新列表。'],
  ['mic_unavailable', '无法开启麦克风。请检查输入设备和 Windows 麦克风权限。'],
  ['settings_write_failed', '无法写入本地设置。请检查配置目录是否可写。'],
  ['conversation_write_failed', '无法更新本地对话记录。当前话题已保留，请重试。'],
  ['conversation_archive_unavailable', '这段对话已不在最近三个存档中。'],
  ['memory_suggestion_unavailable', '这条记忆建议已经结束。'],
  ['player_preferences_full', '长期偏好已满，请先在「模型与语音」删掉几条。'],
  ['credential_backup_failed', '无法备份原凭据，本次未提交。'],
  ['credential_rollback_failed', '凭据恢复不完整，请重新核对各服务的密钥后重试。'],
  ['search_key_write_failed', '查证 Key 保存失败，本次更改已撤销。'],
  ['model_key_write_failed', '大模型 API Key 保存失败。'],
  ['model_provider_key_missing', '请填写所选后台大模型平台的 API Key 后再保存。'],
  ['tts_key_write_failed', '语音播报 API Key 保存失败。'],
  ['bailian_voice_map_invalid', '请选一份有效的百炼 Plus 已审核音色映射 JSON。'],
  ['bailian_role_voice_missing', '这份映射里没有当前搭档的已审核百炼 Plus 音色。'],
  ['bailian_key_missing', '请填写百炼 API Key。'],
  ['bailian_desktop_required', '请在桌面版 GameMate 中配置百炼。'],
  ['voice_preview_failed', '试听未能开始。请检查语音设置后重试。'],
  ['asr_key_write_failed', '语音识别 API Key 保存失败。'],
  ['chat_question_busy', '上一条问题还在处理，请稍后再发送。'],
  ['chat_image_too_large', '图片不能超过 8 MB，请缩小后重试。'],
  ['chat_image_invalid', '无法读取图片。请选择有效的 PNG、JPG 或 WebP。'],
  ['chat_model_cannot_read_images', '当前模型无法读取图片，请在「模型与语音」选择支持识图的模型。'],
]);

const CONVERSATION_WRITE_NOTICE = '暂时无法写入本地对话记录。后续回复时会自动重试。';

function acceptSnapshot(prev: SnapshotStatus | null, fresh: SnapshotStatus): SnapshotStatus {
  if (prev?.continuity && fresh.continuity && prev.continuity.revision > fresh.continuity.revision) {
    fresh = { ...fresh, game_status: prev.game_status, continuity: prev.continuity };
  }
  fresh = { ...fresh, system_activities: mergeSystemActivities(fresh.system_activities, prev?.system_activities) };
  if (prev && (fresh.mcp_revision ?? 0) < (prev.mcp_revision ?? 0)) fresh = { ...fresh, mcp_revision: prev.mcp_revision, mcp_statuses: prev.mcp_statuses };
  if (prev && (fresh.agent_revision ?? 0) < (prev.agent_revision ?? 0)) {
    fresh = { ...fresh, agent_revision: prev.agent_revision, agent_tasks: prev.agent_tasks,
      pending_tool_approval: prev.pending_tool_approval, agent_detections: prev.agent_detections };
  }
  const nextAnnouncer = acceptAnnouncerState(prev?.announcer, fresh.announcer);
  if (nextAnnouncer !== fresh.announcer) {
    fresh = { ...fresh, announcer: nextAnnouncer };
  }
  if (!prev || fresh.conversation_revision >= prev.conversation_revision) return fresh;
  return {
    ...fresh,
    conversation_revision: prev.conversation_revision,
    conversation_turns: prev.conversation_turns,
    conversation_archives: prev.conversation_archives,
    recent_qa: prev.recent_qa,
    memory_suggestion: prev.memory_suggestion,
  };
}

function applyCoreEvent(prev: SnapshotStatus, ev: CoreEvent): SnapshotStatus {
  switch (ev.event) {
    case 'announcer_state_changed': {
      const nextAnnouncer = acceptAnnouncerState(prev.announcer, ev.payload);
      return nextAnnouncer === prev.announcer ? prev : { ...prev, announcer: nextAnnouncer };
    }
    case 'system_activity_added':
      return { ...prev, system_activities: mergeSystemActivities([ev.payload], prev.system_activities) };
    case 'minecraft_pack_changed':
      return { ...prev, minecraft_pack: ev.payload };
    case 'mcp_status_changed':
      return ev.payload.revision < (prev.mcp_revision ?? 0) ? prev : { ...prev, mcp_revision: ev.payload.revision, mcp_statuses: ev.payload.statuses };
    case 'media_status_changed':
      return { ...prev, media_status: ev.payload };
    case 'music_lyric_changed':
      return prev;
    case 'agent_tasks_changed':
      if (ev.payload.revision < (prev.agent_revision ?? 0)) return prev;
      return { ...prev, agent_revision: ev.payload.revision, agent_tasks: ev.payload.tasks, pending_tool_approval: ev.payload.pending, agent_detections: ev.payload.detections };
    case 'conversation_turns_changed':
      return { ...prev, conversation_turns: ev.payload };
    case 'conversation_changed':
      if (ev.payload.conversation_revision < prev.conversation_revision) return prev;
      return { ...prev, ...ev.payload, memory_suggestion: null };
    case 'conversation_storage_failed':
    case 'conversation_storage_recovered':
    case 'plugin_install_stage':
    case 'mic_check':
    case 'preparation_answered':
      return prev;
    case 'memory_suggestion_changed':
      return { ...prev, memory_suggestion: ev.payload };
    case 'reminders_changed':
      return { ...prev, pending_reminders: ev.payload };
    case 'memories_changed':
      return { ...prev, memories: ev.payload };
    case 'player_preferences_updated':
      return {
        ...prev,
        advanced_settings: { ...prev.advanced_settings, player_preferences: ev.payload },
      };
    case 'dice_dismissed': return prev.dice?.at === ev.payload ? {...prev, dice:null} : prev;
    case 'dice_auto_changed': return {...prev,dice_auto:ev.payload};
    case 'dice_changed': return {...prev,dice:ev.payload};
    case 'continuity_notice': return prev;
    case 'continuity_changed':
      return { ...prev, continuity: ev.payload };
    case 'game_state_changed':
      return {
        ...prev,
        game_status: ev.payload, continuity: null, dice:null,
        ...(typeof ev.payload === 'object' && ev.payload !== null && 'attached' in ev.payload
          ? { last_launcher_notice: null }
          : {}),
      };
    case 'voice_phase_changed':
      return {
        ...prev,
        voice_phase: ev.payload.phase,
        mic_level: ev.payload.mic_level,
      };
    case 'diagnostics_updated':
      return {
        ...prev,
        hdr_tonemap_active: ev.payload.hdr_tonemap_active,
        coop_voice_active: ev.payload.coop_voice_active,
        last_capture_summary: ev.payload.last_capture_summary,
        last_tts_notice: ev.payload.last_tts_notice ?? null,
        prewarm_cached_count:
          ev.payload.prewarm_cached_count ?? prev.prewarm_cached_count ?? 0,
        prewarm_total_count:
          ev.payload.prewarm_total_count ?? prev.prewarm_total_count ?? 0,
      };
    case 'qa_completed':
      return {
        ...prev,
        recent_qa: [ev.payload, ...prev.recent_qa].slice(0, 20),
      };
    case 'media_chat_updated': {
      const receipt = ev.payload;
      const inChat = prev.recent_qa.some((item) => item.id === receipt.id);
      return {
        ...prev,
        recent_qa: inChat
          ? prev.recent_qa.map((item) => item.id === receipt.id ? receipt : item)
          : [receipt, ...prev.recent_qa].slice(0, 20),
      };
    }
    case 'qa_playback_started':
      return {
        ...prev,
        recent_qa: prev.recent_qa.map((item) =>
          item.id === ev.payload.id && item.latency
            ? { ...item, latency: {
                ...item.latency,
                playback_start_ms: ev.payload.playback_start_ms,
                fish_streaming: ev.payload.fish_streaming,
              } }
            : item,
        ),
      };
    case 'save_synced':
      return prev;
    case 'telemetry_updated':
      return { ...prev, live_telemetry: ev.payload };
  }
}

export default function App({ isPreparationReport = false }: { isPreparationReport?: boolean }) {
  const [status, setStatus] = useState<SnapshotStatus | null>(null);
  const [startupFailed, setStartupFailed] = useState(false);
  const [connectionAttempt, setConnectionAttempt] = useState(0);
  const [commandError, setCommandError] = useState<string | null>(null);
  const [sessionPending, setSessionPending] = useState(false);
  const [receipt, setReceipt] = useState<{game_id:string; text:string} | null>(null);
  useEffect(() => {
    if (!receipt) return;
    const timer = window.setTimeout(() => setReceipt(null), 15000);
    return () => window.clearTimeout(timer);
  }, [receipt]);
  const [trayNotice, setTrayNotice] = useState<string | null>(null);
  const [subtitleEnabled, setSubtitleEnabled] = useState<boolean>(() => {
    try {
      return localStorage.getItem(SUBTITLE_OPT_IN_KEY) === 'true';
    } catch {
      return false;
    }
  });
  const [subtitleStyle, setSubtitleStyle] = useState<SubtitleStyleConfig>(() =>
    loadSubtitleStyle(),
  );
  const [subtitleLocked, setSubtitleLocked] = useState<boolean>(true);
  const lyricsEnabled = Boolean(subtitleStyle.lyricsEnabled);

  useEffect(() => {
    if (!isPreparationReport) void setSubtitleOverlayEnabled(subtitleEnabled);
  }, [isPreparationReport, subtitleEnabled]);

  useEffect(() => {
    if (isPreparationReport) return;
    void setLyricsOverlayEnabled(Boolean(subtitleStyle.lyricsEnabled));
    void setSubtitleOverlayLocked(true);
    void updateSubtitleOverlayStyle(subtitleStyle, false);
    let active = true;
    let unlistenPos: (() => void) | undefined;
    let unlistenOverlayState: (() => void) | undefined;
    void subscribeSubtitlePositionChanged((pos) => {
      if (!active) return;
      setSubtitleStyle((prev) => {
        const next = { ...prev, posX: pos.x, posY: pos.y };
        saveSubtitleStyle(next);
        return next;
      });
    }).then((fn) => {
      if (active) unlistenPos = fn;
      else fn();
    });
    void subscribeSubtitleOverlayStateChanged((overlayState) => {
      if (!active) return;
      setSubtitleEnabled(overlayState.subtitleEnabled);
      try {
        localStorage.setItem(SUBTITLE_OPT_IN_KEY, overlayState.subtitleEnabled ? '1' : '0');
      } catch {
        // Ignore storage write errors.
      }
      setSubtitleLocked(overlayState.locked);
      setSubtitleStyle((prev) => {
        if (Boolean(prev.lyricsEnabled) === overlayState.lyricsEnabled) return prev;
        const next = { ...prev, lyricsEnabled: overlayState.lyricsEnabled };
        saveSubtitleStyle(next);
        return next;
      });
    }).then((fn) => {
      if (active) unlistenOverlayState = fn;
      else fn();
    });
    return () => {
      active = false;
      unlistenPos?.();
      unlistenOverlayState?.();
    };
  }, [isPreparationReport]);

  // 性能护栏：游戏附着状态交给外观 Provider（配合"自动降级"开关切到 data-perf="low"）。
  const { setGameAttached } = useAppearance();
  const gameAttached =
    status !== null &&
    typeof status.game_status === 'object' &&
    status.game_status !== null &&
    'attached' in status.game_status;

  useEffect(() => {
    setGameAttached(gameAttached);
  }, [gameAttached, setGameAttached]);

  // 首次连接成功或失败后显示窗口，让用户可以看到连接错误并重试。
  const revealed = useRef(false);
  useEffect(() => {
    if (!isPreparationReport && (status || startupFailed) && !revealed.current) {
      revealed.current = true;
      revealMainWindow();
    }
  }, [isPreparationReport, status, startupFailed]);

  useEffect(() => {
    let active = true;
    void dispatchCoreCommand({ cmd: 'get_snapshot_status' }).then(
      (fresh) => { if (active) setStatus((prev) => acceptSnapshot(prev, fresh)); },
      () => { if (active) setStartupFailed(true); },
    );
    return () => { active = false; };
  }, [connectionAttempt]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;

    void subscribeCoreEvents((ev) => {
      if (!active) return;
      if (ev.event === 'conversation_storage_failed') {
        setCommandError(CONVERSATION_WRITE_NOTICE);
        return;
      }
      if (ev.event === 'conversation_storage_recovered') {
        setCommandError((previous) => previous === CONVERSATION_WRITE_NOTICE ? null : previous);
        return;
      }
      if (ev.event === 'continuity_notice') { setReceipt(ev.payload); return; }
      if (ev.event === 'game_state_changed' || ev.event === 'continuity_changed') setReceipt(null);
      if (ev.event === 'save_synced') {
        void dispatchCoreCommand({ cmd: 'get_snapshot_status' }).then(
          (fresh) => { if (active) setStatus((prev) => acceptSnapshot(prev, fresh)); },
          () => { if (active) setCommandError('无法刷新存档状态，界面保留上次收到的信息。'); },
        );
        return;
      }
      setStatus((prev) => (prev ? applyCoreEvent(prev, ev) : prev));
    }).then((fn) => {
      if (active) {
        unlisten = fn;
      } else {
        fn();
      }
    });

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (isPreparationReport || !isCoreRuntimeConnected()) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void subscribePreparationReportChanged(() => {
      void dispatchCoreCommand({ cmd: 'get_snapshot_status' }).then(
        (fresh) => { if (active) setStatus((prev) => acceptSnapshot(prev, fresh)); },
        () => {},
      );
    }).then((off) => {
      if (active) unlisten = off;
      else off();
    }, () => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, [isPreparationReport]);

  if (!status) {
    return (
      <VStack height="100%" justify="center" align="center" gap={3}>
        {startupFailed ? (
          <EmptyState
            isCompact
            title="无法连接 GameMate 核心引擎"
            description="请重试连接。如果问题持续，请重新打开 GameMate。"
            actions={<Button label="重试连接" onClick={() => {
              setStartupFailed(false);
              setConnectionAttempt((attempt) => attempt + 1);
            }} />}
          />
        ) : (
          <><Spinner /><EmptyState isCompact title="正在连接 GameMate 核心引擎..." /></>
        )}
      </VStack>
    );
  }

  async function runCoreCommand(command: CoreCommand, failureMessage: string): Promise<boolean> {
    setCommandError(null);
    try {
      const snapshot = await dispatchCoreCommand(command);
      // Keep reply and topic changes ordered by the desktop event stream.
      const updatesThroughEvents = command.cmd === 'ask_text_question'
        || command.cmd === 'clear_conversation' || command.cmd === 'open_conversation_archive';
      if (!isCoreRuntimeConnected() || !updatesThroughEvents) setStatus((prev) => acceptSnapshot(prev, snapshot));
      if (isPreparationReport) void notifyPreparationReportChanged().catch(() => {});
      return true;
    } catch (error) {
      const detail = typeof error === 'string' ? CORE_ERROR_MESSAGES.get(error) : undefined;
      setCommandError(detail ?? failureMessage);
      return false;
    }
  }

  async function handleAnnouncerCommand(command: AnnouncerCommand): Promise<SnapshotStatus> {
    const snapshot = await dispatchCoreCommand(command);
    setStatus((prev) => acceptSnapshot(prev, snapshot));
    return snapshot;
  }

  async function handleToggleSession() {
    if (!status || sessionPending) return;
    setSessionPending(true);
    try {
      await (status.running
        ? runCoreCommand({ cmd: 'stop_session' }, '无法停止语音伴随，请重试。')
        : runCoreCommand({ cmd: 'start_session' }, '无法启动语音伴随，请重试。'));
    } finally {
      setSessionPending(false);
    }
  }

  async function handleInterruptSpeech() {
    await runCoreCommand({ cmd: 'interrupt_speech' }, '无法打断播报，请重试。');
  }

  async function handleClearConversation() {
    return runCoreCommand({ cmd: 'clear_conversation' }, '无法开启新话题，请重试。');
  }

  async function handleOpenConversationArchive(id: number) {
    return runCoreCommand({ cmd: 'open_conversation_archive', payload: id }, '无法打开这段对话，请重试。');
  }

  async function handleSavePlayerPreferences(preferences: string) {
    return runCoreCommand({ cmd: 'update_player_preferences', payload: preferences }, '无法保存长期偏好，请重试。');
  }

  async function handleResolveMemorySuggestion(id: string, accept: boolean) {
    await runCoreCommand({ cmd: 'resolve_memory_suggestion', payload: { id, accept } }, '无法更新这条记忆建议，请重试。');
  }

  async function handleOpenNewsArticle(url: string) {
    try {
      await openNewsArticle(url);
    } catch {
      setCommandError('无法在浏览器打开这条原文。');
    }
  }

  async function handleLaunchEldenRingMod() {
    return runCoreCommand({ cmd: 'launch_elden_ring_mod' }, '无法启动《艾尔登法环》，请重试。');
  }

  async function handleCheckGameInstallation() {
    return runCoreCommand({ cmd: 'get_snapshot_status' }, '无法检查 Mod 安装状态，请重试。');
  }

  async function handleTestDeathTease() {
    await runCoreCommand({ cmd: 'test_death_tease' }, '无法测试阵亡台词，请重试。');
  }

  async function handlePreviewPersonaVoice() {
    await runCoreCommand(
      { cmd: 'preview_persona_voice', payload: { persona_id: null } },
      '无法试听当前声线，请重试。',
    );
  }

  async function handleAskQuestion(question: string, imageBase64?: string) {
    const trimmed = question.trim();
    if (!trimmed && !imageBase64) return false;
    return runCoreCommand({
      cmd: 'ask_text_question',
      payload: { question: trimmed, include_screenshot: !imageBase64, image_base64: imageBase64 },
    }, '未能提交问题，请重试。');
  }

  async function handleAudioChange(cfg: AudioConfig) {
    return runCoreCommand({ cmd: 'update_audio_config', payload: cfg }, '无法保存语音设置，请重试。');
  }

  async function handlePersonaChange(cfg: PersonaConfig) {
    await runCoreCommand({ cmd: 'update_persona_config', payload: cfg }, '无法保存搭档设置，请重试。');
  }

  async function handleSaveCustomCompanion(name: string, voiceId: string, artwork: CompanionArtwork) {
    const snapshot = await saveCustomCompanion(name, voiceId, artwork);
    setStatus((prev) => acceptSnapshot(prev, snapshot));
  }

  async function handleSaveSettings(
    settings: AdvancedSettings,
    newApiKey: string | null,
    newTtsApiKey: string | null,
    newAsrApiKey: string | null,
    bailianVoiceMap?: string | null,
    newDeepSeekApiKey?: string | null,
  ) {
    return runCoreCommand({
      cmd: 'update_advanced_settings',
      payload: {
        settings,
        new_api_key: newApiKey,
        new_deepseek_api_key: newDeepSeekApiKey,
        new_tts_api_key: newTtsApiKey,
        new_asr_api_key: newAsrApiKey,
        bailian_voice_map_json: bailianVoiceMap,
      },
    }, '无法保存模型与语音设置，请重试。');
  }

  function handleConfigureBailian(key: string | null, voiceMap: string | null, persona?: PersonaTone) {
    return runCoreCommand({
      cmd: 'configure_bailian_tts',
      payload: { new_tts_api_key: key, voice_map_json: voiceMap, persona },
    }, '百炼配置失败，请检查 Key 和音色映射。');
  }

  async function handleProbeLocalAsr() {
    await runCoreCommand({ cmd: 'probe_local_asr' }, '无法重新检测本地识别组件，请重试。');
  }

  /** 首启页直接保存对话模型 Key：复用 update_advanced_settings，不新增后端接口。 */
  async function handleSaveApiKey(key: string): Promise<boolean> {
    if (!status) return false;
    const saved = await handleSaveSettings(status.advanced_settings, key, null, null);
    if (!saved) return false;
    await runCoreCommand({ cmd: 'get_snapshot_status' }, '无法刷新配置状态，请重试。');
    return true;
  }

  function handleOpenApiKey(provider: ApiKeyProvider) {
    void openApiKeyPage(provider).catch(() => {
      setCommandError('无法打开浏览器，请手动访问服务商官网。');
    });
  }

  async function handleStartModelDownload() {
    setCommandError(null);
    await startModelDownload();
  }

  function handlePauseModelDownload() {
    void pauseModelDownload();
  }

  async function handleImportModel(): Promise<string | null> {
    setCommandError(null);
    try {
      const notice = await pickAndImportModel();
      if (notice) await runCoreCommand({ cmd: 'get_snapshot_status' }, '无法刷新本地识别状态，请重试。');
      return notice;
    } catch (error) {
      setCommandError(typeof error === 'string' ? error : '离线导入失败，请重试。');
      return null;
    }
  }

  async function handlePrepareTelemetry(): Promise<string | null> {
    if (!status) return null;
    setCommandError(null);
    try {
      const result = await prepareEldenRingTelemetry(
        status.advanced_settings.save.elden_ring_mod_launcher_path ?? '',
      );
      const saved = await handleSaveSettings(
        {
          ...status.advanced_settings,
          save: {
            ...status.advanced_settings.save,
            elden_ring_mod_launcher_path: result.launcher_path,
          },
        },
        null,
        null,
        null,
      );
      if (saved) await runCoreCommand({ cmd: 'get_snapshot_status' }, '无法刷新遥测状态，请重试。');
      return result.notice;
    } catch (error) {
      const message = typeof error === 'string' ? error : '法环遥测准备失败，请重试。';
      setCommandError(message);
      // 引导页要拿原因就地展示并展开手动步骤，所以这里继续向上抛。
      throw message;
    }
  }

  async function handleSelectLauncher() {
    if (!status) return;
    try {
      const path = await selectEldenRingModLauncher();
      if (!path) return;
      await handleSaveSettings(
        {
          ...status.advanced_settings,
          save: { ...status.advanced_settings.save, elden_ring_mod_launcher_path: path },
        },
        null,
        null,
        null,
      );
    } catch {
      setCommandError('无法选择法环离线启动脚本，请重试。');
    }
  }

  async function handleOpenModDownload() {
    try {
      await openModEngineDownload();
    } catch {
      setCommandError('无法打开 Mod Engine 2 发布页。');
    }
  }

  async function handleOpenModPackage() {
    try {
      await openEldenRingModPackage();
    } catch (error) {
      setCommandError(typeof error === 'string' ? error : '无法打开法环 Mod 压缩包。');
    }
  }

  async function handleHideToTray() {
    if (!hasNativeWindowShell()) {
      setTrayNotice('小黑盒客户端内请直接最小化或关闭小程序窗口。');
      return;
    }
    const hidden = await hideWindowToTray();
    if (!hidden) {
      if (isTauri()) setCommandError('无法收起到系统托盘，请重试。');
      else setTrayNotice('收起到系统托盘需要使用 GameMate 桌面端。');
    }
  }

  function handleToggleSubtitle() {
    setSubtitleEnabled((prev) => {
      const next = !prev;
      try {
        localStorage.setItem(SUBTITLE_OPT_IN_KEY, String(next));
      } catch {
        // Ignore storage write errors.
      }
      return next;
    });
  }

  function handleSubtitleStyleChange(next: SubtitleStyleConfig) {
    setSubtitleStyle(next);
    saveSubtitleStyle(next);
    void updateSubtitleOverlayStyle(next, true);
  }

  async function handlePreviewSubtitle() {
    if (!subtitleEnabled) {
      setSubtitleEnabled(true);
      try {
        localStorage.setItem(SUBTITLE_OPT_IN_KEY, 'true');
      } catch {
        // Ignore storage write errors.
      }
      await setSubtitleOverlayEnabled(true);
    }
    await updateSubtitleOverlayStyle(subtitleStyle, false);
    await previewSubtitleOverlay();
  }

  function handleToggleLyrics() {
    setSubtitleStyle((prev) => {
      const next = { ...prev, lyricsEnabled: !prev.lyricsEnabled };
      saveSubtitleStyle(next);
      void setLyricsOverlayEnabled(Boolean(next.lyricsEnabled));
      return next;
    });
  }

  function handleToggleSubtitleLock() {
    setSubtitleLocked((prev) => {
      const next = !prev;
      void setSubtitleOverlayLocked(next);
      return next;
    });
  }

  function handleResetSubtitlePosition() {
    setSubtitleStyle((prev) => {
      const next = { ...prev, posX: null, posY: null };
      saveSubtitleStyle(next);
      return next;
    });
    void resetSubtitleOverlayPosition();
  }

  function handleResetSubtitleStyle() {
    handleSubtitleStyleChange({ ...DEFAULT_SUBTITLE_STYLE, lyricsEnabled });
  }

  const preparationActions = {
    onProbeLocalAsr: handleProbeLocalAsr,
    onOpenApiKey: handleOpenApiKey,
    onSaveApiKey: handleSaveApiKey,
    onStartModelDownload: handleStartModelDownload,
    onPauseModelDownload: handlePauseModelDownload,
    onImportModel: handleImportModel,
    onPrepareTelemetry: handlePrepareTelemetry,
    onSelectLauncher: () => void handleSelectLauncher(),
    onOpenModDownload: () => void handleOpenModDownload(),
    onOpenModPackage: () => void handleOpenModPackage(),
  };

  if (isPreparationReport) {
    return (
      <VStack className="gm-report-window" gap={2}>
        {commandError && <Banner status="error" container="section" title={commandError} />}
        <PreFlight
          {...preparationActions}
          status={status}
          isDesktop={isCoreRuntimeConnected()}
          onUseFreeVoice={() => handleSaveSettings({
            ...status.advanced_settings,
            api: { ...status.advanced_settings.api, tts_provider: 'local-sapi', tts_voice: 'auto' },
          }, null, null, null)}
          onOpenModels={() => {
            void showMainModelSettings().catch(() => setCommandError('无法打开主窗口的模型设置，请重试。'));
          }}
          onCloseReport={() => {
            if (isTauri()) void getCurrentWebviewWindow().close().catch(() => setCommandError('无法关闭报告，请用标题栏关闭。'));
            else window.close();
          }}
        />
      </VStack>
    );
  }

  return (
    <ControlDeck
      onMediaCommand={(cmd) => runCoreCommand(cmd, '音乐播控操作失败，请重试。')}
      onAgentCommand={(cmd) => runCoreCommand(cmd, '外部 Agent 操作失败，请重试。')}
      onAnnouncerCommand={handleAnnouncerCommand}
      onMcpCommand={(cmd) => runCoreCommand(cmd, 'MCP 操作失败，请检查配置后重试。')}
      status={status}
      trayNotice={receipt && receipt.game_id === (typeof status.game_status === 'object' && 'attached' in status.game_status ? status.game_status.attached.game_id : '') ? receipt.text : trayNotice}
      commandError={commandError}
      onDismissCommandError={() => setCommandError(null)}
      isBrowserPreview={!isCoreRuntimeConnected()}
      sessionPending={sessionPending}
      subtitleEnabled={subtitleEnabled}
      lyricsEnabled={lyricsEnabled}
      subtitleLocked={subtitleLocked}
      subtitleStyle={subtitleStyle}
      onToggleSubtitle={handleToggleSubtitle}
      onToggleLyrics={handleToggleLyrics}
      onToggleSubtitleLock={handleToggleSubtitleLock}
      onResetSubtitlePosition={handleResetSubtitlePosition}
      onSubtitleStyleChange={handleSubtitleStyleChange}
      onPreviewSubtitle={handlePreviewSubtitle}
      onResetSubtitleStyle={handleResetSubtitleStyle}
      onSaveSettings={handleSaveSettings}
      onPackUpdated={(pack) => setStatus((prev) => (prev ? { ...prev, minecraft_pack: pack } : prev))}
      onConfigureBailian={handleConfigureBailian}
      onSavePlayerPreferences={handleSavePlayerPreferences}
      onResolveMemorySuggestion={handleResolveMemorySuggestion}
      onOpenNewsArticle={handleOpenNewsArticle}
      onToggleSession={handleToggleSession}
      onInterruptSpeech={handleInterruptSpeech}
      onClearConversation={handleClearConversation}
      onOpenConversationArchive={handleOpenConversationArchive}
      onDeleteConversationArchive={(id) => runCoreCommand({ cmd: 'delete_conversation_archive', payload: id }, '删除存档未完成，请重试。')}
      onLaunchEldenRingMod={handleLaunchEldenRingMod}
      onCheckGameInstallation={handleCheckGameInstallation}
      onTestDeathTease={handleTestDeathTease}
      onPreviewVoice={handlePreviewPersonaVoice}
      onAskQuestion={handleAskQuestion}
      onHideToTray={handleHideToTray}
      onWeatherCity={city => runCoreCommand({ cmd: 'update_weather_city', payload: city }, '城市保存失败，请重试。')}
      onAudioChange={handleAudioChange}
      onPersonaChange={handlePersonaChange}
      onSaveCustomCompanion={handleSaveCustomCompanion}
      {...preparationActions}
    />
  );
}
