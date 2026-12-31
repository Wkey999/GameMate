use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Notify, RwLock, broadcast, watch};
use tracing::{info, warn};

use crate::audio::asr::AsrSession;
use crate::audio::masters::normalize_fish_preset_overrides;
use crate::audio::mic::{CapturedSpeech, MAX_UTTERANCE_SECONDS};
use crate::audio::{
    AsrRequest, AudioDucker, HotkeyConfigState, HotkeyMonitorHandle, MicMonitorHandle,
    MicRuntimeFlags, ResolvedLocalSong, TtsHandle, TtsSpeakRequest, VadTransition,
    clear_persistent_cache_for_persona, describe_tts_engine, has_persistent_cache_hit,
    list_available_master_persona_ids, list_fish_voice_options_by_persona,
    match_passive_death_song, match_song_request_for_game, match_story_easter_egg,
    play_earcon_async, prepare_tts_audio, resolve_effective_voice_override, split_tts_sentences,
};
use crate::brain::elden_ring_npc::{self, NpcQuestion};
use crate::brain::gate::{
    UtteranceDecision, evaluate_casual_utterance, evaluate_utterance, mic_check_reply,
    normalize_voice_wake_name,
};
use crate::brain::rag::{LocalKnowledgeIndex, RagHit, RagSearchResult};
use crate::brain::search::{
    NewsTopic, WebEvidenceSnippet, asks_for_unverified_game_fact, declined_web_lookup,
    esports_fact_reply, explicit_news_lookup, game_news_topic, is_esports_retry_request, is_news_lookup_followup,
    lynn_vision_results_reply, normalize_elden_ring_patch_question, normalize_lvg_lookup,
    official_gta_release_reply, official_patch_reply, resolve_esports_fact,
    search_recent_game_news, search_whitelisted_guides,
};
use crate::brain::tease::{
    TeaseEngine, collect_prewarm_lines, format_boss_victory_line, format_grace_discovered_line,
    format_proactive_threat_alert, pick_sample_line,
};
use crate::brain::web_lookup::{
    LookupError, VerifiedAnswer, may_need_web_evidence, needs_web_evidence,
    recent_patch_change_request, search_deepseek,
};
use crate::brain::wuthering::{self, Review};
use crate::brain::{
    QaRequestError, image_mime, model_likely_text_only, read_image_search_subject,
    run_qa_with_topic_context,
};
use crate::conversation::{ConversationMemory, ConversationScope};
use crate::memory_suggestion;
use crate::protocol::{
    AdvancedSettings, ApiProviderConfig, AsrRuntimeMode, AudioConfig, CoreCommand, CoreEvent,
    EnvironmentHealthReport, GameAttachStatus, ListeningMode, LocalAsrState, LocalAsrStatus, NewsReference,
    PersonaConfig, PersonaTone, QaEvidenceRecord, QaFailure, QaLatency, SnapshotStatus, VoicePhase,
    SystemActivityItem, SystemActivityKind,
};
use crate::save::{active_save_mtime, sync_game_save};
use crate::secrets::{
    commit_settings, has_tts_api_key_for_provider,
    load_api_key_for_base_url_dpapi, load_cloud_asr_key, load_openai_tts_key, load_persisted_state,
    load_tts_api_key_for_provider_dpapi,
    save_config,
};
use crate::telemetry::read_fresh_telemetry;
use crate::vision::death::{
    LOW_RES_H, LOW_RES_W, capture_downsampled_320x180_rgba, detect_death_banner_rgba,
};
use crate::vision::{
    BufferedKeyframe, CaptureResult, FrameRingBuffer, GrayThumb, capture_foreground_game_detail,
    capture_foreground_keyframe, capture_foreground_thumb, capture_primary_screen_png,
    default_capture_dir, detail_changed, detect_display_hdr, foreground_wuthering_cloud_pid,
    frame_changed, sample_foreground_to_ring_buffer,
};
use crate::watcher::GameProcessWatcher;
#[cfg(test)]
use crate::protocol::MemorySuggestion;

/// Central event-driven runtime orchestrating audio, vision, save adapters, RAG, and LLM/TTS.
#[derive(Clone)]
pub struct JarvisRuntime {
    state: Arc<RwLock<SnapshotStatus>>,
    events_tx: broadcast::Sender<CoreEvent>,
    asr_session: Arc<Mutex<Option<Arc<AsrSession>>>>,
    mic_handle: Arc<Mutex<Option<MicMonitorHandle>>>,
    mic_check: Arc<Mutex<Option<(String, Arc<AtomicBool>)>>>,
    mic_flags: Arc<MicRuntimeFlags>,
    hotkey_state: Arc<HotkeyConfigState>,
    hotkey_handle: Arc<Mutex<Option<HotkeyMonitorHandle>>>,
    ducker: Arc<Mutex<AudioDucker>>,
    tts: Arc<TtsHandle>,
    rag_index: Arc<RwLock<LocalKnowledgeIndex>>,
    tease_engine: Arc<Mutex<TeaseEngine>>,
    conversation: Arc<Mutex<ConversationMemory>>,
    death_streak_frames: Arc<Mutex<u8>>,
    game_watcher: Arc<std::sync::Mutex<GameProcessWatcher>>,
    attached_pid: Arc<RwLock<Option<u32>>>,
    last_save_mtime: Arc<Mutex<Option<SystemTime>>>,
    speech_generation: Arc<AtomicU64>,
    #[cfg(test)]
    frame_fixture: Option<universal::FrameFixture>,
    #[cfg(test)]
    perf_unavailable: bool,
    #[cfg(test)]
    perf_observer: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    perf_slot: Arc<tokio::sync::Semaphore>,
    qa_in_flight: Arc<AtomicBool>,
    qa_idle: Arc<Notify>,
    qa_interrupts: watch::Sender<()>,
    prewarm_in_flight: Arc<AtomicBool>,
    watcher_started: Arc<Mutex<bool>>,
    proactive_alert_history: Arc<Mutex<HashMap<String, Instant>>>,
    last_proactive_alert_at: Arc<Mutex<Option<Instant>>>,
    prev_telemetry_hp: Arc<Mutex<Option<i32>>>,
    prev_telemetry_runes: Arc<Mutex<Option<(u32, u32)>>>,
    last_rune_recovery_at: Arc<Mutex<Option<Instant>>>,
    last_boss_victory_at: Arc<Mutex<Option<Instant>>>,
    prev_discovered_graces: Arc<Mutex<HashMap<i32, bool>>>,
    last_grace_alert_at: Arc<Mutex<Option<Instant>>>,
    last_low_hp_alert_at: Arc<Mutex<Option<Instant>>>,
    /// 最近一次「活跃」时刻（用户提问 / 任何语音播报都会刷新），闲置闲聊的计时基准。
    companion_schedule: Arc<std::sync::Mutex<proactive::Schedule>>,
    last_activity_at: Arc<Mutex<Instant>>,
    events: Arc<std::sync::Mutex<companion::EventWindow>>,
    pbz: Arc<Mutex<pbz::Tracker>>,
    last_pickup_event_ms: Arc<Mutex<u64>>,
    dice_auto: Arc<dice::auto::Control>,
    dice_speech_generation: Arc<AtomicU64>,
    proactive_speech_generation: Arc<AtomicU64>,
    announcer: Arc<announcer::Control>,
    announcer_speech_generation: Arc<AtomicU64>,
    announcer_play_gen: Arc<AtomicU64>,
    last_pickup_announce_at: Arc<Mutex<Option<Instant>>>,
    /// 刚拾取的装备上下文（类别, param_id, 时刻）：玩家追问「讲讲」时注入问题。
    pending_pickup: Arc<Mutex<Option<(crate::telemetry::EquipmentPickup, Instant)>>>,
    /// 鸣潮看号现状：看过谁、读过哪些页、还缺哪些页。
    build_state: Arc<Mutex<wuthering::BuildState>>,
    wuwa_watch: Arc<Mutex<wuthering::watch::WatchState>>,
    wuwa_auto_in_flight: Arc<AtomicBool>,
    wuwa_input_generation: Arc<AtomicU64>,
    frame_buffer: Arc<std::sync::Mutex<FrameRingBuffer>>,
    /// 仅测试注入：拦截最终检索出口，断言 route 是否真的发起外呼与检索词。
    search_dispatch: Option<SearchDispatch>,
    memory_store: crate::memory_store::MemoryStore,
    memory_gate: Arc<Mutex<()>>,
    memory_loaded: Arc<AtomicBool>,
    agent_gate: Arc<Mutex<crate::tools::ActionGate>>,
    mcp: Arc<crate::tools::mcp::McpManager>,
    modpack_scan: Arc<Mutex<()>>,
    shader_topic: Arc<std::sync::Mutex<Option<modpack::ShaderTopic>>>,
    vault_epoch: Arc<AtomicU64>,
    #[cfg(test)]
    vault_fixture: Option<std::path::PathBuf>,
    vault_busy: Arc<AtomicBool>,
    mcp_interrupt_epoch: Arc<AtomicU64>,
    agent_registry: Arc<RwLock<crate::tools::ToolRegistry>>,
    agent_executor: Arc<dyn crate::tools::ToolExecutor>,
    media_backend: Arc<dyn crate::tools::media::MediaBackend>,
    media_gate: Arc<Mutex<()>>,
    music_search_revision: Arc<AtomicU64>,
    active_music_search: Arc<AtomicU64>,
    musicdl_install_gate: Arc<Mutex<()>>,
    media_notices: Arc<std::sync::Mutex<std::collections::VecDeque<(String, Option<String>)>>>,
    recent_music_played: Arc<std::sync::Mutex<std::collections::VecDeque<(String, String)>>>,
    lyric_cache: Arc<std::sync::Mutex<media::LyricRuntimeCache>>,
    music_recommender: Option<Arc<dyn Fn(&str, &str, &[(String, String)]) -> Option<(String, String)> + Send + Sync>>,
    autonext_in_flight: Arc<AtomicBool>,
    synthetic_song_dirs: Vec<std::path::PathBuf>,
    agent_tick_started: Arc<AtomicBool>,
    agent_speech: Option<Arc<dyn Fn(String) + Send + Sync>>,
    agent_notices: Arc<std::sync::Mutex<std::collections::VecDeque<(String, Option<(String, crate::tools::TaskState)>)>>>,
    synthetic: bool,
    desktop_notices: Arc<std::sync::Mutex<std::collections::VecDeque<(String, Option<String>)>>>,
}

#[derive(Clone)]
pub(crate) struct SearchCall {
    pub question: String,
    pub context: Vec<String>,
    pub event_terms: Option<&'static str>,
    pub image_subject: Option<String>,
    pub game_context: Option<String>,
    pub purpose: crate::brain::web_lookup::LookupPurpose,
    pub base_url: String,
}

pub(crate) type SearchDispatch = Arc<
    dyn Fn(
            SearchCall,
        )
            -> Pin<Box<dyn Future<Output = Result<Option<VerifiedAnswer>, LookupError>> + Send>>
        + Send
        + Sync,
>;

struct FlagResetGuard(Arc<AtomicBool>);

impl Drop for FlagResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Default for JarvisRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct ReplyTiming {
    id: String,
    input_ended_at: Instant,
    asr_ms: Option<u32>,
    playback_start: OnceLock<(u32, bool)>,
    trace: crate::voice_timing::VoiceTrace,
}

impl ReplyTiming {
    fn new(input_ended_at: Instant, asr_ms: Option<u32>) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("qa-{}-{sequence}", now_epoch_ms()),
            input_ended_at,
            asr_ms,
            playback_start: OnceLock::new(),
            trace: crate::voice_timing::VoiceTrace::new(input_ended_at),
        }
    }

    fn ms_at(&self, end: Instant) -> u32 {
        end.saturating_duration_since(self.input_ended_at)
            .as_millis()
            .min(u32::MAX as u128) as u32
    }
}

struct QuestionCapture {
    bytes: Vec<u8>,
    path_str: Option<String>,
    hdr: bool,
    width: u32,
    height: u32,
    elapsed_ms: u64,
    backend: String,
    in_boss_combat: bool,
    thumb: Option<GrayThumb>,
}

fn decode_chat_image(encoded: &str) -> Result<Arc<[u8]>, &'static str> {
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err("chat_image_too_large");
    }
    let bytes = BASE64.decode(encoded).map_err(|_| "chat_image_invalid")?;
    if bytes.len() > MAX_BYTES {
        return Err("chat_image_too_large");
    }
    if image_mime(&bytes).is_none() {
        return Err("chat_image_invalid");
    }
    Ok(bytes.into())
}

fn capture_screenshot_blocking() -> Result<QuestionCapture, String> {
    let dir = default_capture_dir()?;
    load_question_capture(capture_primary_screen_png(&dir)?)
}

fn load_question_capture(cap: CaptureResult) -> Result<QuestionCapture, String> {
    let bytes = fs::read(&cap.path).map_err(|e| format!("read capture failed: {e}"))?;
    let path_str = cap.path.to_string_lossy().to_string();
    Ok(QuestionCapture {
        bytes,
        path_str: Some(path_str),
        hdr: cap.hdr_detected,
        width: cap.width,
        height: cap.height,
        elapsed_ms: cap.elapsed_ms,
        backend: cap.capture_backend,
        in_boss_combat: cap.in_boss_combat,
        thumb: cap.thumb,
    })
}

fn capture_from_keyframe(kf: BufferedKeyframe) -> QuestionCapture {
    QuestionCapture {
        bytes: kf.png.to_vec(),
        path_str: None,
        hdr: kf.hdr,
        width: kf.width,
        height: kf.height,
        elapsed_ms: 0,
        backend: "内存关键帧缓存".to_string(),
        in_boss_combat: false,
        thumb: Some(kf.thumb),
    }
}

mod universal;
mod proactive;
mod reminders;
mod continuity;
pub mod dice;
pub mod announcer;
#[cfg(test)]
#[path = "../../../../qa/gm-continuity/continuity_acceptance.rs"]
mod continuity_acceptance;
mod background;
mod companion;
mod pbz;
mod pbz_wiki;
mod mic;
mod mic_check;
mod memory;
mod perf_check;
mod qa;
mod elden_context;
mod speech;
mod tools;
mod media;
mod desktop;
mod fc;
mod rig;
mod mcp;
mod save_vault;
mod modpack;

use qa::*;
use speech::*;

#[cfg(test)]
mod tests;

impl JarvisRuntime {
    pub fn new() -> Self {
        Self::new_inner(false)
    }

    /// Offline embedding fixture: no persisted config, secrets, save, or OS probes.
    /// Does not start watchers or execute tools; tests inject a registry and executor.
    pub fn new_synthetic() -> Self { Self::new_inner(true) }

    /// Offline fixture helper: mark runtime running without opening OS microphone/watchers.
    #[doc(hidden)]
    pub async fn set_synthetic_running(&self, running: bool) {
        self.state.write().await.running = running;
    }

    /// Inject an offline tool backend for host contract tests. Never reachable via CoreCommand.
    pub fn with_synthetic_tools(registry: crate::tools::ToolRegistry, executor: Arc<dyn crate::tools::ToolExecutor>) -> Self {
        let mut runtime = Self::new_synthetic();
        runtime.agent_registry = Arc::new(RwLock::new(registry));
        runtime.agent_executor = executor;
        runtime
    }

    fn new_inner(synthetic: bool) -> Self {
        #[cfg(not(test))]
        let conversation = if synthetic { ConversationMemory::default() } else { ConversationMemory::load_local() };
        #[cfg(test)]
        let conversation = ConversationMemory::default();
        let (events_tx, _) = broadcast::channel(128);
        let mut persisted = if synthetic { crate::secrets::PersistedConfig::default() } else { load_persisted_state() };
        normalize_fish_preset_overrides(&mut persisted.advanced_settings.api.character_voice_overrides);
        if let Some(fish_map) = persisted.advanced_settings.api.character_voice_bindings.get_mut("fish-tts") {
            normalize_fish_preset_overrides(fish_map);
        }
        let hdr_active = !synthetic && detect_display_hdr();
        let rag = if synthetic { LocalKnowledgeIndex::from_entries(Vec::new()) } else { LocalKnowledgeIndex::load_default() };
        let wiki_entry_count = rag.entry_count_for_game("elden_ring");
        let (prewarm_cached_count, prewarm_total_count) = if synthetic { (0, 0) } else { compute_prewarm_progress(
            &persisted.advanced_settings.api,
            &persisted.persona_config.tone,
        ) };
        let mic_flags = Arc::new(MicRuntimeFlags::default());
        mic_flags.push_to_talk_mode.store(
            persisted.audio_config.mode == ListeningMode::PushToTalk,
            Ordering::Relaxed,
        );
        let hotkey_state = Arc::new(HotkeyConfigState::new(
            &persisted.audio_config.ptt_hotkey,
            &persisted.audio_config.stop_hotkey,
        ));
        let conversation_turns = conversation.turn_count(&ConversationScope::new(
            &persisted.persona_config.tone,
            &GameAttachStatus::NoGame,
        ));

        let local_asr = if synthetic { LocalAsrStatus::default() } else { local_asr_status(&persisted.advanced_settings.api.asr_mode) };
        let bailian_voice_personas = if synthetic { Vec::new() } else {
            crate::audio::bailian::ready_personas(&persisted.advanced_settings.api) };
        let mcp = Arc::new(crate::tools::mcp::McpManager::new(persisted.advanced_settings.mcp.clone(),
            if synthetic { Arc::new(crate::tools::mcp::UnavailableMcpBackend) } else { Arc::new(crate::tools::mcp::OfficialMcpBackend) }));
        persisted.advanced_settings.mcp = persisted.advanced_settings.mcp.redacted();
        let auto_wuwa_dice_enabled = persisted.persona_config.auto_wuwa_dice_enabled;
        let announcer = Arc::new(if synthetic {
            announcer::Control::new_synthetic()
        } else {
            announcer::Control::new_real(persisted.announcer.clone())
        });
        let announcer_initial = announcer.state();
        let mut initial = SnapshotStatus {
            announcer: announcer_initial,
            minecraft_pack: None, minecraft_cache: None,
            mcp_statuses: mcp.statuses(),
            mcp_revision: 0,
            media_status: Default::default(),
            agent_revision: 0,
            agent_detections: Vec::new(),
            plugin_detections: Vec::new(),
            agent_tasks: Vec::new(),
            pending_tool_approval: None,
            running: false,
            game_status: GameAttachStatus::NoGame,
            hdr_tonemap_active: hdr_active,
            coop_voice_active: false,
            last_capture_summary: None,
            voice_phase: VoicePhase::Idle,
            mic_level: 0.0,
            cpu_percent_estimate: 0.2,
            vram_mb: 0,
            audio_config: persisted.audio_config,
            persona_config: persisted.persona_config,
            advanced_settings: persisted.advanced_settings,
            save_summary: None,
            live_telemetry: None,
            live_game_context: None,
            wiki_entry_count,
            death_count: 0,
            conversation_turns,
            conversation_revision: conversation.revision(),
            conversation_archives: conversation.archives(),
            memory_suggestion: None,
            continuity: None,
            dice: None,
            dice_auto: dice::auto::AutoStatus::from_preference(!synthetic && auto_wuwa_dice_enabled),
            pending_reminders: Vec::new(),
            memories: Vec::new(),
            memories_migrated: false,
            mimo_master_personas: if synthetic { Vec::new() } else { list_available_master_persona_ids() },
            fish_voice_options: if synthetic { HashMap::new() } else { list_fish_voice_options_by_persona() },
            bailian_voice_personas,
            effective_voice: None,
            effective_voice_key_ready: false,
            last_tts_notice: None,
            last_launcher_notice: None,
            prewarm_cached_count,
            prewarm_total_count,
            env_health: EnvironmentHealthReport::default(),
            local_asr,
            recent_qa: conversation.restored_records().into_iter().filter(|r| Self::receipt_kind(&r.id).is_none()).collect(),
            system_activities: Vec::new(),
        };
        if !synthetic {
            refresh_voice_label(&mut initial);
            initial.dice_auto.voice_source = if initial.effective_voice_key_ready
                && !matches!(
                    initial.advanced_settings.api.tts_provider.as_str(),
                    "" | "local-sapi" | "local-sherpa"
                ) {
                "companion".into()
            } else {
                "sapi".into()
            };
            initial.env_health = compute_environment_health(&initial);
        }

        Self {
            state: Arc::new(RwLock::new(initial)),
            events_tx,
            asr_session: Arc::new(Mutex::new(None)),
            mic_handle: Arc::new(Mutex::new(None)),
            mic_check: Arc::new(Mutex::new(None)),
            mic_flags,
            hotkey_state,
            hotkey_handle: Arc::new(Mutex::new(None)),
            ducker: Arc::new(Mutex::new(AudioDucker::default())),
            tts: Arc::new(TtsHandle::new_with_music(synthetic)),
            rag_index: Arc::new(RwLock::new(rag)),
            tease_engine: Arc::new(Mutex::new(TeaseEngine::default())),
            conversation: Arc::new(Mutex::new(conversation)),
            death_streak_frames: Arc::new(Mutex::new(0)),
            game_watcher: Arc::default(),
            attached_pid: Arc::new(RwLock::new(None)),
            last_save_mtime: Arc::new(Mutex::new(None)),
            speech_generation: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            frame_fixture: None,
            #[cfg(test)]
            perf_unavailable: false,
            #[cfg(test)]
            perf_observer: None,
            perf_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            qa_in_flight: Arc::new(AtomicBool::new(false)),
            qa_idle: Arc::new(Notify::new()),
            qa_interrupts: watch::channel(()).0,
            prewarm_in_flight: Arc::new(AtomicBool::new(false)),
            watcher_started: Arc::new(Mutex::new(false)),
            proactive_alert_history: Arc::new(Mutex::new(HashMap::new())),
            last_proactive_alert_at: Arc::new(Mutex::new(None)),
            prev_telemetry_hp: Arc::new(Mutex::new(None)),
            prev_telemetry_runes: Arc::new(Mutex::new(None)),
            last_rune_recovery_at: Arc::new(Mutex::new(None)),
            last_boss_victory_at: Arc::new(Mutex::new(None)),
            prev_discovered_graces: Arc::new(Mutex::new(HashMap::new())),
            last_grace_alert_at: Arc::new(Mutex::new(None)),
            last_low_hp_alert_at: Arc::new(Mutex::new(None)),
            companion_schedule: Default::default(),
            last_activity_at: Arc::new(Mutex::new(Instant::now())),
            events: Default::default(),
            pbz: Default::default(),
            last_pickup_event_ms: Arc::new(Mutex::new(0)),
            dice_auto: Default::default(),
            dice_speech_generation: Arc::new(AtomicU64::new(0)),
            proactive_speech_generation: Arc::new(AtomicU64::new(0)),
            announcer,
            announcer_speech_generation: Arc::new(AtomicU64::new(0)),
            announcer_play_gen: Arc::new(AtomicU64::new(0)),
            last_pickup_announce_at: Arc::new(Mutex::new(None)),
            pending_pickup: Arc::new(Mutex::new(None)),
            build_state: Arc::new(Mutex::new(wuthering::BuildState::default())),
            wuwa_watch: Arc::new(Mutex::new(wuthering::watch::WatchState::default())),
            wuwa_auto_in_flight: Arc::new(AtomicBool::new(false)),
            wuwa_input_generation: Arc::new(AtomicU64::new(0)),
            frame_buffer: Arc::new(std::sync::Mutex::new(FrameRingBuffer::default())),
            search_dispatch: None,
            memory_store: crate::memory_store::MemoryStore::at(
                crate::memory_store::MemoryStore::default_path().unwrap_or_default()),
            memory_gate: Arc::new(Mutex::new(())),
            memory_loaded: Arc::new(AtomicBool::new(false)),
            agent_gate: Arc::new(Mutex::new(crate::tools::ActionGate::default())),
            mcp,
            modpack_scan: Arc::new(Mutex::new(())),
            shader_topic: Default::default(),
            vault_epoch: Default::default(),
            #[cfg(test)]
            vault_fixture: None,
            vault_busy: Default::default(),
            mcp_interrupt_epoch: Arc::new(AtomicU64::new(0)),
            agent_registry: Arc::new(RwLock::new(crate::tools::ToolRegistry::default())),
            agent_executor: Arc::new(crate::tools::NativeExecutor),
            media_backend: if synthetic { Arc::new(crate::tools::media::UnavailableMediaBackend) }
                else { Arc::new(crate::tools::media::NativeMediaBackend) },
            media_gate: Arc::new(Mutex::new(())),
            music_search_revision: Arc::new(AtomicU64::new(0)),
            active_music_search: Arc::new(AtomicU64::new(0)),
            musicdl_install_gate: Arc::new(Mutex::new(())),
            media_notices: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
            recent_music_played: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
            lyric_cache: Arc::new(std::sync::Mutex::new(media::LyricRuntimeCache::default())),
            music_recommender: None,
            autonext_in_flight: Arc::new(AtomicBool::new(false)),
            synthetic_song_dirs: Vec::new(),
            agent_tick_started: Arc::new(AtomicBool::new(false)),
            agent_speech: None,
            agent_notices: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
            synthetic,
            desktop_notices: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
        }
    }

    fn clear_frame_buffer(&self) {
        if let Ok(mut guard) = self.frame_buffer.lock() {
            guard.clear();
        }
    }

    fn emit_diagnostics(&self, guard: &SnapshotStatus) {
        let _ = self.events_tx.send(CoreEvent::DiagnosticsUpdated {
            hdr_tonemap_active: guard.hdr_tonemap_active,
            coop_voice_active: guard.coop_voice_active,
            last_capture_summary: guard.last_capture_summary.clone(),
            last_tts_notice: guard.last_tts_notice.clone(),
            prewarm_cached_count: guard.prewarm_cached_count,
            prewarm_total_count: guard.prewarm_total_count,
        });
    }

    async fn refresh_prewarm_progress_and_emit(&self) {
        let (api_cfg, tone) = {
            let guard = self.state.read().await;
            (
                guard.advanced_settings.api.clone(),
                guard.persona_config.tone.clone(),
            )
        };
        let (cached, total) =
            tokio::task::spawn_blocking(move || compute_prewarm_progress(&api_cfg, &tone))
                .await
                .unwrap_or((0, 0));
        let mut guard = self.state.write().await;
        if guard.prewarm_cached_count != cached || guard.prewarm_total_count != total {
            guard.prewarm_cached_count = cached;
            guard.prewarm_total_count = total;
            self.emit_diagnostics(&guard);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.events_tx.subscribe()
    }

    /// Spawn background zero-injection process, DXGI HDR, read-only save mtime,
    /// and Level 1 low-res death screen watcher (every 2 seconds).
    async fn yield_proactive_speech_to_player(&self) {
        let queued = self.proactive_speech_generation.swap(0, Ordering::AcqRel);
        let current = self.speech_generation.load(Ordering::SeqCst);
        if queued != 0 && (queued == current || queued == current.wrapping_add(1)) {
            self.interrupt_active_speech().await;
        }
    }

    async fn sync_save_snapshot(&self, game_id: &str) {
        let save_cfg = {
            let guard = self.state.read().await;
            guard.advanced_settings.save.clone()
        };
        let gid = game_id.to_string();
        let parsed = tokio::task::spawn_blocking(move || sync_game_save(&gid, &save_cfg))
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten();

        if let Some(summary) = parsed {
            let mut guard = self.state.write().await;
            let event_summary = summary.summary_line.clone();
            let event_gid = summary.game_id.clone();
            guard.save_summary = Some(summary);
            let _ = self.events_tx.send(CoreEvent::SaveSynced {
                game_id: event_gid,
                summary: event_summary,
                synced_at_ms: now_epoch_ms(),
            });
        }
    }

    pub async fn handle_command(&self, cmd: CoreCommand) -> Result<SnapshotStatus, &'static str> {
        let snapshot = match cmd {
            CoreCommand::DiceAuto(enabled) => self.toggle_auto_dice(enabled).await,
            CoreCommand::DismissDice(at) => {
                let mut state = self.state.write().await;
                if state.dice.as_ref().is_some_and(|r| r.at == at) {
                    self.stop_dice_voice();
                    state.dice = None;
                    let _ = self.events_tx.send(CoreEvent::DiceDismissed(at));
                }
                state.clone()
            }
            CoreCommand::Dice(board) => {
                self.stop_dice_voice();
                self.dice_command(board,None).await?
            }
            CoreCommand::Continuity {revision,game_id,action,progress,goal} => {
                self.continuity_command(game_id,&action,progress,goal,None,Some(revision)).await?
            }
            CoreCommand::InstallMusicdl => {
                self.request_musicdl_install().await;
                self.state.read().await.clone()
            }
            CoreCommand::RefreshMcpServers => {
                self.start_mcp_refresh(self.mcp.config().servers.into_iter().filter(|s| s.enabled).map(|s| s.id).collect()).await?;
                self.state.read().await.clone()
            }
            CoreCommand::RefreshMcpServer {server_id} => {
                if !self.mcp.config().servers.iter().any(|s| s.id == server_id) { return Err("mcp_unknown_server"); }
                self.start_mcp_refresh(vec![server_id]).await?;
                self.state.read().await.clone()
            }
            CoreCommand::DisconnectMcpServer {server_id} => {
                self.mcp.disconnect(&server_id);
                self.agent_gate.lock().await.invalidate_mcp();
                self.publish_agent_state().await;
                self.publish_mcp_state().await;
                self.state.read().await.clone()
            }
            CoreCommand::LaunchMusicdlDownload { query } => {
                self.run_media_request(media::MediaRequest::Download(query), "扩展下载请求").await;
                self.state.read().await.clone()
            }
            CoreCommand::SyncDownloadedSongs => {
                self.run_media_request(media::MediaRequest::Sync, "扫描导入扩展下载").await;
                self.state.read().await.clone()
            }
            CoreCommand::OpenRecommendedPluginUrl { plugin_id } => {
                self.run_media_request(media::MediaRequest::Plugin(plugin_id), "查看推荐扩展").await;
                self.state.read().await.clone()
            }
            CoreCommand::MediaControl { action } => {
                self.run_media_request(media::MediaRequest::Control(action), "设置页播控").await;
                self.state.read().await.clone()
            }
            CoreCommand::PlayExternalSong { query, platform } => {
                self.run_media_request(media::MediaRequest::Search { query: query.clone(), artist: None, refetch: false, platform }, &query).await;
                self.state.read().await.clone()
            }
            CoreCommand::RefreshMediaStatus => {
                self.run_media_request(media::MediaRequest::Refresh, "刷新媒体状态").await;
                self.state.read().await.clone()
            }
            CoreCommand::DetectExternalAgents => {
                let registry = tokio::task::spawn_blocking(crate::tools::ToolRegistry::detect).await.map_err(|_| "agent_detection_failed")?;
                *self.agent_registry.write().await = registry;
                self.publish_agent_state().await;
                self.state.read().await.clone()
            }
            CoreCommand::DetectDesktopPlugins => {
                let pot_port = self.state.read().await.advanced_settings.desktop_plugins.pot_port;
                let detections = tokio::task::spawn_blocking(move || {
                    crate::tools::desktop_plugins::detect_desktop_plugins(pot_port)
                })
                .await
                .map_err(|_| "plugin_detection_failed")?;
                let mut s = self.state.write().await;
                s.plugin_detections = detections;
                s.clone()
            }
            CoreCommand::OpenDesktopPluginUrl { plugin_id } => {
                let url = crate::tools::desktop_plugins::official_plugin_url(&plugin_id)
                    .ok_or("unknown_desktop_plugin")?;
                tokio::task::spawn_blocking(move || crate::tools::desktop_plugins::open_url_in_browser(url))
                    .await
                    .map_err(|_| "open_url_failed")??;
                self.state.read().await.clone()
            }
            CoreCommand::InstallDesktopPlugin { plugin_id } => {
                if crate::tools::desktop_plugins::winget_packages_for_plugin(&plugin_id).is_none() {
                    return Err("unknown_desktop_plugin");
                }
                let pot_port = self.state.read().await.advanced_settings.desktop_plugins.pot_port;
                let tx = self.events_tx.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let stage = |component: &str| {
                        let _ = tx.send(CoreEvent::PluginInstallStage {
                            plugin_id: plugin_id.clone(), component: component.into(),
                        });
                    };
                    let result = crate::tools::desktop_plugins::install_desktop_plugin_via_winget(&plugin_id, stage);
                    stage("detect");
                    result
                })
                .await
                .map_err(|_| "plugin_install_failed")?;
                // 安装完成后立即重新检测，免重启更新前端「已就绪」状态，且不污染语音提示栏。
                let detections = tokio::task::spawn_blocking(move || {
                    crate::tools::desktop_plugins::detect_desktop_plugins(pot_port)
                })
                .await
                .unwrap_or_default();
                let mut s = self.state.write().await;
                s.plugin_detections = detections;
                let snap = s.clone();
                drop(s);
                result.map_err(|reason| if reason.contains("超过") {
                    "plugin_install_timeout"
                } else { "plugin_install_failed" })?;
                snap
            }
            CoreCommand::DispatchExternalAgent(request) => {
                self.dispatch_external_agent(request).await?;
                self.state.read().await.clone()
            }
            CoreCommand::RequestSaveBackup => {
                self.request_backup().await?;
                self.state.read().await.clone()
            }
            CoreCommand::OpenSaveBackups => {
                crate::tools::save_vault::open()?;
                self.state.read().await.clone()
            }
            CoreCommand::ResolveToolApproval { task_id, accept } => {
                self.resolve_tool_approval(&task_id, accept).await?;
                self.state.read().await.clone()
            }
            CoreCommand::ToggleMinecraftMod { file_name, enable } => {
                self.toggle_minecraft_mod_direct(&file_name, enable).await?;
                self.state.read().await.clone()
            }
            CoreCommand::CancelAgentTask { task_id } => {
                self.agent_gate.lock().await.cancel(&task_id)?;
                self.publish_agent_state().await;
                self.state.read().await.clone()
            }
            CoreCommand::ListAgentTasks => {
                self.agent_gate.lock().await.expire(now_epoch_ms());
                self.publish_agent_state().await;
                self.state.read().await.clone()
            }
            CoreCommand::StartSession => {
                let mut session_slot = self.asr_session.lock().await;
                if self.mic_check.lock().await.is_some() { return Err("mic_check_busy"); }
                if session_slot.is_some() {
                    return Ok(self.state.read().await.clone());
                }
                let asr_mode = {
                    let guard = self.state.read().await;
                    self.mic_flags.push_to_talk_mode.store(
                        guard.audio_config.mode == ListeningMode::PushToTalk,
                        Ordering::Relaxed,
                    );
                    self.mic_flags
                        .suppress_auto_vad
                        .store(false, Ordering::Relaxed);
                    self.hotkey_state.update(
                        &guard.audio_config.ptt_hotkey,
                        &guard.audio_config.stop_hotkey,
                    );
                    guard.advanced_settings.api.asr_mode.clone()
                };
                self.clear_frame_buffer();
                *self.wuwa_watch.lock().await = wuthering::watch::WatchState::default();
                let session = Arc::new(AsrSession::start(asr_mode));
                if let Err(err) = self.start_mic_monitor(Arc::clone(&session)).await {
                    session.stop();
                    return Err(command_failure("mic_unavailable", err));
                }
                *session_slot = Some(session);
                self.mic_flags.recording.store(false, Ordering::Release);
                *self.last_activity_at.lock().await = Instant::now();
                *self.last_pickup_event_ms.lock().await = now_epoch_ms();
                let mut guard = self.state.write().await;
                guard.running = true;
                guard.voice_phase = VoicePhase::Listening;
                let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
                    phase: VoicePhase::Listening,
                    mic_level: guard.mic_level,
                });
                guard.clone()
            }
            CoreCommand::StopSession => {
                let mut session_slot = self.asr_session.lock().await;
                {
                    let mut state = self.state.write().await;
                    state.running = false;
                    self.reset_auto_dice(&mut state);
                }
                self.mcp.disconnect_all();
                self.agent_gate.lock().await.invalidate_mcp();
                self.publish_mcp_state().await;

                if let Some(session) = session_slot.take() {
                    session.stop();
                }

                self.clear_game_events();
                self.clear_frame_buffer();
                {
                    let mut watch = self.wuwa_watch.lock().await;
                    watch.off();
                    watch.clear_attempt();
                }
                *self.pending_pickup.lock().await = None;
                self.stop_local_music();
                self.announcer_on_session_stopped().await;
                self.interrupt_active_speech().await;
                self.stop_mic_monitor().await;
                let mut guard = self.state.write().await;
                guard.voice_phase = VoicePhase::Idle;
                guard.mic_level = 0.0;
                let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
                    phase: VoicePhase::Idle,
                    mic_level: 0.0,
                });
                guard.clone()
            }
            CoreCommand::UpdateWeatherCity(city) => {
                let mut guard = self.state.write().await;
                let mut settings = guard.advanced_settings.clone();
                settings.desktop_plugins.weather_city = crate::tools::desktop_plugins::sanitize_city(&city)?;
                if settings.desktop_plugins.weather_city != guard.advanced_settings.desktop_plugins.weather_city {
                    save_config(&guard.audio_config, &guard.persona_config, &settings)
                        .map_err(|_| "settings_write_failed")?;
                    guard.advanced_settings = settings;
                }
                guard.clone()
            }
            CoreCommand::UpdateAudioConfig(cfg) => {
                let mut guard = self.state.write().await;
                save_config(&cfg, &guard.persona_config, &guard.advanced_settings)
                    .map_err(|err| command_failure("settings_write_failed", err))?;
                self.mic_flags
                    .push_to_talk_mode
                    .store(cfg.mode == ListeningMode::PushToTalk, Ordering::Relaxed);
                self.hotkey_state.update(&cfg.ptt_hotkey, &cfg.stop_hotkey);
                guard.audio_config = cfg;
                guard.clone()
            }
            command @ (CoreCommand::UpdatePersonaConfig(_)
            | CoreCommand::SaveCustomCompanion(_)) => {
                let api_cfg = {
                    let mut guard = self.state.write().await;
                    let mut cfg = match command {
                        CoreCommand::UpdatePersonaConfig(mut cfg) => {
                            cfg.custom_companion = guard.persona_config.custom_companion.clone();
                            // Only DiceAuto may change this separately persisted preference.
                            cfg.auto_wuwa_dice_enabled = guard.persona_config.auto_wuwa_dice_enabled;
                            cfg
                        }
                        CoreCommand::SaveCustomCompanion(mut profile) => {
                            profile.name = profile.name.trim().to_string();
                            if !profile.is_valid() {
                                return Err("invalid_custom_companion");
                            }
                            let mut cfg = guard.persona_config.clone();
                            cfg.tone = PersonaTone::Custom;
                            cfg.custom_companion = Some(profile);
                            cfg
                        }
                        _ => unreachable!(),
                    };
                    cfg.normalize_selection();
                    save_config(&guard.audio_config, &cfg, &guard.advanced_settings)
                        .map_err(|err| command_failure("settings_write_failed", err))?;
                    if guard.persona_config.tone != cfg.tone {
                        self.clear_memory_suggestion(&mut guard);
                    }
                    self.clear_companion_context();
                    guard.persona_config = cfg;
                    refresh_voice_label(&mut guard);
                    (
                        guard.advanced_settings.api.clone(),
                        guard.persona_config.tone.clone(),
                    )
                };
                let new_tone = api_cfg.1.clone();
                let (cached, total) = tokio::task::spawn_blocking(move || {
                    compute_prewarm_progress(&api_cfg.0, &api_cfg.1)
                })
                .await
                .unwrap_or((0, 0));
                let mut guard = self.state.write().await;
                if guard.persona_config.tone == new_tone {
                    guard.prewarm_cached_count = cached;
                    guard.prewarm_total_count = total;
                    let memory = self.conversation.lock().await;
                    self.update_conversation_count(&mut guard, &memory);
                }
                self.emit_diagnostics(&guard);
                guard.clone()
            }
            CoreCommand::UpdateAdvancedSettings {
                mut settings,
                new_api_key,
                new_deepseek_api_key,
                new_tts_api_key,
                new_asr_api_key,
                bailian_voice_map_json,
            } => {
                settings.external_agents.validate()?;
                settings.mcp = settings.mcp.preserving_auth(&self.mcp.config());
                settings.mcp.validate()?;
                let new_tts_api_key = if settings.api.migrate_deprecated_cosyvoice2_tts() {
                    None // Never persist an obsolete client's key for the replacement provider.
                } else {
                    new_tts_api_key
                };
                normalize_fish_preset_overrides(&mut settings.api.character_voice_overrides);
                if let Some(fish_map) = settings.api.character_voice_bindings.get_mut("fish-tts") {
                    normalize_fish_preset_overrides(fish_map);
                }
                if settings.api.tts_provider == crate::audio::bailian::PROVIDER
                    && (bailian_voice_map_json.is_some()
                        || new_tts_api_key.is_some()
                        || self.state.read().await.advanced_settings.api.tts_provider
                            != crate::audio::bailian::PROVIDER)
                {
                    crate::audio::bailian::configure_map(
                        &mut settings.api,
                        bailian_voice_map_json.as_deref(),
                    )
                    .map_err(|err| command_failure("bailian_voice_map_invalid", err))?;
                    crate::audio::bailian::use_globally(&mut settings.api);
                    if new_tts_api_key.as_deref().is_none_or(|key| key.trim().is_empty())
                        && !has_tts_api_key_for_provider(crate::audio::bailian::PROVIDER)
                    {
                        return Err("bailian_key_missing");
                    }
                }
                let tone = self.state.read().await.persona_config.tone.clone();
                let api_for_progress = settings.api.clone();
                let (cached, total) = tokio::task::spawn_blocking(move || {
                    compute_prewarm_progress(&api_for_progress, &tone)
                })
                .await
                .unwrap_or((0, 0));

                let session_slot = self.asr_session.lock().await;
                let mut guard = self.state.write().await;
                settings.player_preferences = guard.advanced_settings.player_preferences.clone();
                let keys = [new_api_key, new_deepseek_api_key, new_tts_api_key, new_asr_api_key];
                let vault_changed = guard.advanced_settings.save_backup_source != settings.save_backup_source;
                if vault_changed {
                    if let Some(path) = &settings.save_backup_source {
                        crate::tools::save_vault::validate(path.as_ref(), &crate::tools::save_vault::root()?)?;
                    }
                }
                commit_settings(&guard, &mut settings, keys.each_ref().map(|k| k.as_deref().filter(|v| !v.trim().is_empty())), None)?;
                if vault_changed { self.vault_epoch.fetch_add(1, Ordering::SeqCst); }
                let mcp_changed = self.mcp.configure(settings.mcp.clone());
                settings.mcp = settings.mcp.redacted();
                let old_mode = &guard.advanced_settings.api.asr_mode;
                let new_mode = &settings.api.asr_mode;
                if old_mode != new_mode {
                    if *old_mode == AsrRuntimeMode::CloudOnly || *new_mode == AsrRuntimeMode::CloudOnly {
                        guard.local_asr = local_asr_status(new_mode);
                    }
                    if let Some(session) = session_slot.as_ref() {
                        session.set_mode(new_mode);
                    }
                }
                if guard.advanced_settings.minecraft_instance_dir != settings.minecraft_instance_dir {
                    self.clear_shader_topic();
                    guard.minecraft_cache = None;
                    guard.minecraft_pack = None;
                    self.mcp_interrupt_epoch.fetch_add(1, Ordering::SeqCst);
                }
                guard.advanced_settings = settings;
                if !guard.advanced_settings.media_control.enabled {
                    guard.media_status = Default::default();
                    self.media_notices.lock().unwrap().clear();
                    let _ = self.events_tx.send(CoreEvent::MediaStatusChanged(guard.media_status.clone()));
                }
                guard.mimo_master_personas = list_available_master_persona_ids();
                guard.fish_voice_options = list_fish_voice_options_by_persona();
                refresh_voice_label(&mut guard);
                guard.bailian_voice_personas =
                    crate::audio::bailian::ready_personas(&guard.advanced_settings.api);
                guard.last_tts_notice = None;
                guard.prewarm_cached_count = cached;
                guard.prewarm_total_count = total;
                guard.env_health = compute_environment_health(&guard);
                self.emit_diagnostics(&guard);
                if vault_changed {
                    drop(guard);
                    self.expire_mcp_approval().await;
                    guard = self.state.write().await;
                }
                if mcp_changed {
                    drop(guard);
                    self.agent_gate.lock().await.invalidate_mcp();
                    self.publish_agent_state().await;
                    self.publish_mcp_state().await;
                    guard = self.state.write().await;
                }
                if !guard.advanced_settings.external_agents.enabled {
                    drop(guard);
                    self.agent_gate.lock().await.cancel_all();
                    self.agent_notices.lock().unwrap().clear();
                    self.publish_agent_state().await;
                    return Ok(self.state.read().await.clone());
                }
                guard.clone()
            }
            CoreCommand::ConfigureBailianTts { new_tts_api_key, voice_map_json, persona } => {
                use crate::audio::bailian;

                let mut guard = self.state.write().await;
                let mut settings = guard.advanced_settings.clone();
                bailian::configure_map(&mut settings.api, voice_map_json.as_deref())
                    .map_err(|err| command_failure("bailian_voice_map_invalid", err))?;
                if let Some(tone) = persona.as_ref() {
                    bailian::assign_companion(&mut settings.api, tone)
                        .map_err(|err| command_failure("bailian_role_voice_missing", err))?;
                } else {
                    bailian::use_globally(&mut settings.api);
                }
                let key = new_tts_api_key.as_deref().filter(|key| !key.trim().is_empty());
                commit_settings(&guard, &mut settings, [None, None, key, None], Some(bailian::PROVIDER))?;
                guard.advanced_settings = settings;
                refresh_voice_label(&mut guard);
                guard.bailian_voice_personas = bailian::ready_personas(&guard.advanced_settings.api);
                guard.last_tts_notice = None;
                guard.env_health = compute_environment_health(&guard);
                drop(guard);
                self.refresh_prewarm_progress_and_emit().await;
                self.state.read().await.clone()
            }
            CoreCommand::UpdatePlayerPreferences(preferences) => {
                self.memory_command(memory::MemoryAction::Legacy(preferences)).await?;
                self.state.read().await.clone()
            }
            CoreCommand::ListMemories => {
                self.memory_command(memory::MemoryAction::List).await?;
                self.state.read().await.clone()
            }
            CoreCommand::AddMemory { text, kind } => {
                self.memory_command(memory::MemoryAction::Add { text, kind, source: "manual", turn: None }).await?;
                self.state.read().await.clone()
            }
            CoreCommand::UpdateMemory { id, text, kind } => {
                self.memory_command(memory::MemoryAction::Update { id, text, kind }).await?;
                self.state.read().await.clone()
            }
            CoreCommand::DeleteMemory { id } => {
                self.memory_command(memory::MemoryAction::Delete(id)).await?;
                self.state.read().await.clone()
            }
            CoreCommand::CancelReminder(id) => {
                self.cancel_pending(id).await?;
                self.state.read().await.clone()
            }
            CoreCommand::DeleteConversationArchive(id) => {
                self.delete_conversation_archive(id).await?;
                self.state.read().await.clone()
            }
            CoreCommand::PurgeMemories => {
                self.memory_command(memory::MemoryAction::Purge).await?;
                self.state.read().await.clone()
            }
            CoreCommand::ResolveMemorySuggestion { id, accept } => {
                self.resolve_memory_suggestion(&id, accept)
                    .await?;
                self.state.read().await.clone()
            }
            CoreCommand::InterruptSpeech => {
                self.interrupt_from_hotkey().await;
                self.state.read().await.clone()
            }
            CoreCommand::PreviewLocalSong { song_id } => {
                let tone = self.state.read().await.persona_config.tone.clone();
                let lookup_id = song_id.clone();
                let song = tokio::task::spawn_blocking(move || {
                    crate::audio::resolve_local_song_by_id(&lookup_id, &tone)
                })
                .await
                .ok()
                .flatten();
                if let Some(song) = song {
                    let title = song.title.clone();
                    let notice = if self.play_local_song_with_ducking(song).await {
                        format!("正在试听本地歌曲：{title}")
                    } else {
                        format!("无法试听 {title}：请检查音频文件、输出设备和游戏保护状态。")
                    };
                    self.set_tts_notice(Some(notice)).await;
                } else {
                    self.set_tts_notice(Some(format!(
                        "无法试听 {song_id}：未找到可用的本地 MP3 / WAV 文件，请刷新歌单。"
                    )))
                    .await;
                }
                self.state.read().await.clone()
            }
            command
            @ (CoreCommand::ClearConversation | CoreCommand::OpenConversationArchive(_)) => {
                self.clear_frame_buffer();
                *self.wuwa_watch.lock().await = wuthering::watch::WatchState::default();
                *self.build_state.lock().await = wuthering::BuildState::default();
                let archive = match command {
                    CoreCommand::OpenConversationArchive(id) => Some(id),
                    _ => None,
                };
                let mut gate = self.agent_gate.lock().await;
                let topic_gate = self.memory_gate.lock().await;
                let mut guard = self.state.write().await;
                let mut memory = self.conversation.lock().await;
                self.clear_companion_context();
                memory.switch_topic(archive).map_err(|err| {
                    let code = if err.kind() == std::io::ErrorKind::NotFound {
                        "conversation_archive_unavailable"
                    } else {
                        "conversation_write_failed"
                    };
                    command_failure(code, err.to_string())
                })?;
                let speech_generation = self.cancel_active_reply();
                let scope = ConversationScope::new(&guard.persona_config.tone, &guard.game_status);
                guard.recent_qa = memory.restored_records();
                guard.conversation_revision = memory.revision();
                self.clear_game_events();
                guard.conversation_archives = memory.archives();
                guard.conversation_turns = memory.turn_count(&scope);
                guard.memory_suggestion = None;
                *self.pending_pickup.lock().await = None;
                let _ = self.events_tx.send(CoreEvent::ConversationChanged {
                    conversation_revision: guard.conversation_revision,
                    conversation_turns: guard.conversation_turns,
                    conversation_archives: guard.conversation_archives.clone(),
                    recent_qa: guard.recent_qa.clone(),
                });
                if let Some(pending) = gate.pending() {
                    let _ = gate.cancel(&pending.task_id);
                    guard.pending_tool_approval = None;
                }
                drop(memory);
                drop(guard);
                drop(topic_gate);
                drop(gate);
                self.publish_agent_state().await;
                self.finish_speech_interrupt(speech_generation).await;
                self.state.read().await.clone()
            }
            CoreCommand::BindOfflineGame { executable, name } => {
                if executable.is_some() && matches!(self.state.read().await.game_status, GameAttachStatus::PausedForPvp { .. }) {
                    return Err("竞技保护中，不能绑定游戏。");
                }
                let watcher = self.game_watcher.clone();
                tokio::task::spawn_blocking(move || {
                    watcher.lock().map_err(|_| "游戏检测不可用")?.bind(executable, name)
                }).await.map_err(|_| "游戏检测不可用")??;
                self.state.read().await.clone()
            }
            CoreCommand::AskTextQuestion {
                mut question,
                include_screenshot,
                image_base64,
            } => {
                let attached_image = if let Some(encoded) = image_base64 {
                    let status = self.state.read().await;
                    let api = &status.advanced_settings.api;
                    if model_likely_text_only(&api.base_url, &api.vision_model) {
                        return Err("chat_model_cannot_read_images");
                    }
                    drop(status);
                    if question.trim().is_empty() {
                        question = "这张图里有什么？".to_string();
                    }
                    Some(decode_chat_image(&encoded)?)
                } else {
                    None
                };
                let runtime = self.clone();
                let input_ended_at = Instant::now();
                let generation = self.cancel_for_input();
                tokio::spawn(async move {
                    runtime.complete_speech_interrupt(generation).await;
                    if !runtime.wait_for_typed_qa(generation).await { return; }
                    runtime
                        .execute_owned_qa_pipeline(
                            question,
                            include_screenshot,
                            attached_image,
                            None,
                            input_ended_at,
                            Some(generation),
                        )
                        .await;
                });
                self.state.read().await.clone()
            }
            CoreCommand::AskPreparationQuestion {
                request_id,
                question,
                history,
                report,
                speak,
                local_fallback,
            } => {
                let question = question.trim().to_string();
                if request_id.is_empty()
                    || request_id.len() > 64
                    || question.is_empty()
                    || question.chars().count() > 1500
                {
                    return Err("invalid_preparation_question");
                }
                let initial_speech_gen = self.speech_generation.load(Ordering::SeqCst);
                let config = self.state.read().await.advanced_settings.api.clone();
                let reply = match load_api_key_for_base_url_dpapi(&config.base_url) {
                    Ok(Some(key)) if !key.trim().is_empty() => {
                        let start = history.len().saturating_sub(6);
                        let history: Vec<_> = history
                            .into_iter()
                            .skip(start)
                            .map(|[user, assistant]| crate::brain::ChatTurn {
                                user: user.chars().take(1500).collect(),
                                assistant: assistant.chars().take(1500).collect(),
                            })
                            .collect();
                        let request = tokio::task::spawn_blocking(move || {
                            crate::brain::answer_preparation_question(
                                &question, &history, &report, &config, &key,
                            )
                            .map_err(|error| model_request_failure(error).1)
                        });
                        match tokio::time::timeout(Duration::from_secs(35), request).await {
                            Ok(Ok(reply)) => reply,
                            Ok(Err(_)) => Err("准备助手暂时无法连接模型，可以重试。".into()),
                            Err(_) => Err("模型回答超时，可以重试。".into()),
                        }
                    }
                    Ok(_) => Err("这题需要模型回答。请先在「模型与语音」配置对话模型 Key。".into()),
                    Err(_) => {
                        Err("无法读取本机保存的模型 Key，请在「模型与语音」检查配置。".into())
                    }
                };
                let speech = if speak {
                    reply
                        .as_ref()
                        .ok()
                        .or(local_fallback.as_ref())
                        .map(|text| text.chars().take(1500).collect::<String>())
                } else {
                    None
                };
                let _ = self
                    .events_tx
                    .send(CoreEvent::PreparationAnswered { request_id, reply });
                if let Some(text) = speech {
                    let can_speak = {
                        let status = self.state.read().await;
                        matches!(status.voice_phase, VoicePhase::Idle | VoicePhase::Listening)
                            && !self.qa_in_flight.load(Ordering::Acquire)
                    };
                    if can_speak
                        && self.speech_generation.load(Ordering::SeqCst) == initial_speech_gen
                    {
                        let request = self.build_tts_request("", false).await;
                        let timing = Arc::new(ReplyTiming::new(Instant::now(), None));
                        let tx =
                            self.spawn_streaming_tts_consumer(initial_speech_gen, request, timing);
                        for sentence in split_tts_sentences(&text) {
                            if tx.send(sentence).is_err() {
                                break;
                            }
                        }
                    }
                }
                self.state.read().await.clone()
            }
            CoreCommand::TestEarcon => {
                tokio::task::spawn_blocking(play_earcon_async);
                self.state.read().await.clone()
            }
            CoreCommand::TestDeathTease => {
                let (tone, cooldown) = {
                    let guard = self.state.read().await;
                    (
                        guard.persona_config.tone.clone(),
                        guard.persona_config.death_tease_cooldown_secs,
                    )
                };
                self.trigger_death_tease(tone, cooldown, true).await;
                self.state.read().await.clone()
            }
            CoreCommand::PreviewPersonaVoice(preview) => {
                let active_tone = self.state.read().await.persona_config.tone.clone();
                let tone = preview
                    .and_then(|payload| payload.persona_id)
                    .as_deref()
                    .and_then(PersonaTone::from_id)
                    .unwrap_or(active_tone);
                self.preview_persona_voice(tone).await?;
                self.state.read().await.clone()
            }
            CoreCommand::PrewarmPersonaVoiceCache => {
                if self
                    .prewarm_in_flight
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    let mut guard = self.state.write().await;
                    guard.last_tts_notice = Some("语音包预热正在进行中，请稍候…".to_string());
                    self.emit_diagnostics(&guard);
                    return Ok(guard.clone());
                }

                let runtime = self.clone();
                tokio::spawn(async move {
                    let _guard = FlagResetGuard(Arc::clone(&runtime.prewarm_in_flight));
                    let (api_cfg, tone) = {
                        let guard = runtime.state.read().await;
                        (
                            guard.advanced_settings.api.clone(),
                            guard.persona_config.tone.clone(),
                        )
                    };
                    let tone_for_collect = tone.clone();
                    let lines = tokio::task::spawn_blocking(move || {
                        collect_prewarm_lines(&tone_for_collect)
                    })
                    .await
                    .unwrap_or_default();

                    if lines.is_empty() {
                        return;
                    }

                    let api_for_init = api_cfg.clone();
                    let tone_for_init = tone.clone();
                    let (mut cached, total) = tokio::task::spawn_blocking(move || {
                        compute_prewarm_progress(&api_for_init, &tone_for_init)
                    })
                    .await
                    .unwrap_or((0, lines.len()));

                    {
                        let mut guard = runtime.state.write().await;
                        guard.prewarm_cached_count = cached;
                        guard.prewarm_total_count = total;
                        guard.last_tts_notice =
                            Some(format!("正在预热当前角色 0ms 语音包（{cached}/{total}）…"));
                        runtime.emit_diagnostics(&guard);
                    }

                    let mut aborted_reason: Option<String> = None;
                    for (idx, line) in lines.into_iter().enumerate() {
                        {
                            let guard = runtime.state.read().await;
                            if guard.persona_config.tone != tone
                                || guard.advanced_settings.api.tts_provider != api_cfg.tts_provider
                                || guard.advanced_settings.api.character_voice_providers.get(tone.as_id())
                                    != api_cfg.character_voice_providers.get(tone.as_id())
                            {
                                aborted_reason =
                                    Some("角色或 TTS 引擎已切换，预热已停止".to_string());
                                break;
                            }
                        }

                        let req = make_tts_request_from_config(
                            api_cfg.clone(),
                            tone.clone(),
                            &line,
                            true,
                        );
                        let already_cached = tokio::task::spawn_blocking({
                            let req_check = req.clone();
                            move || has_persistent_cache_hit(&req_check)
                        })
                        .await
                        .unwrap_or(false);
                        if already_cached {
                            continue;
                        }

                        let req_synth = req;
                        let prep_res = tokio::task::spawn_blocking(move || {
                            prepare_tts_audio(&req_synth, 900_000 + idx as u64)
                        })
                        .await;

                        match prep_res {
                            Ok(prep) => {
                                if let Some(reason) = prep.fallback_reason {
                                    if !prep.persistent {
                                        if let Some(ref p) = prep.path {
                                            let _ = fs::remove_file(p);
                                        }
                                    }
                                    aborted_reason = Some(format!("0ms 语音包预热中止：{reason}"));
                                    break;
                                }
                                if prep.path.is_none() {
                                    aborted_reason =
                                        Some("0ms 语音包预热中止：未能生成音频文件".to_string());
                                    break;
                                }
                            }
                            Err(err) => {
                                aborted_reason = Some(format!("0ms 语音包预热异常：{err}"));
                                break;
                            }
                        }

                        let api_recount = api_cfg.clone();
                        let tone_recount = tone.clone();
                        let (next_cached, next_total) = tokio::task::spawn_blocking(move || {
                            compute_prewarm_progress(&api_recount, &tone_recount)
                        })
                        .await
                        .unwrap_or((cached + 1, total));
                        cached = next_cached;

                        let mut guard = runtime.state.write().await;
                        guard.prewarm_cached_count = next_cached;
                        guard.prewarm_total_count = next_total;
                        guard.last_tts_notice = Some(format!(
                            "正在预热 0ms 语音包（{next_cached}/{next_total}）…"
                        ));
                        runtime.emit_diagnostics(&guard);
                    }

                    let mut guard = runtime.state.write().await;
                    if let Some(reason) = aborted_reason {
                        guard.last_tts_notice = Some(reason);
                    } else {
                        guard.prewarm_cached_count = total;
                        guard.prewarm_total_count = total;
                        guard.last_tts_notice = Some(format!(
                            "0ms 语音包预热完成：{total}/{total} 条固定台词已缓存就绪"
                        ));
                    }
                    runtime.emit_diagnostics(&guard);
                });

                self.state.read().await.clone()
            }
            CoreCommand::ClearPersonaVoiceCache => {
                let (tone, api_cfg) = {
                    let guard = self.state.read().await;
                    (
                        guard.persona_config.tone.clone(),
                        guard.advanced_settings.api.clone(),
                    )
                };
                let (removed, cached, total) = tokio::task::spawn_blocking(move || {
                    let removed = clear_persistent_cache_for_persona(&tone).unwrap_or(0);
                    let (cached, total) = compute_prewarm_progress(&api_cfg, &tone);
                    (removed, cached, total)
                })
                .await
                .unwrap_or((0, 0, 0));
                let mut guard = self.state.write().await;
                guard.prewarm_cached_count = cached;
                guard.prewarm_total_count = total;
                guard.last_tts_notice = Some(format!(
                    "已清空当前角色 {removed} 条持久化语音缓存，下次播报将重新合成"
                ));
                self.emit_diagnostics(&guard);
                guard.clone()
            }
            CoreCommand::TestScreenCapture => {
                let is_pvp = {
                    let guard = self.state.read().await;
                    matches!(guard.game_status, GameAttachStatus::PausedForPvp { .. })
                };
                if is_pvp {
                    let mut guard = self.state.write().await;
                    guard.last_capture_summary =
                        Some("已阻止截屏：当前检测到竞技 PvP 进程处于安全休眠".to_string());
                    self.emit_diagnostics(&guard);
                    return Ok(guard.clone());
                }

                let cap_res = tokio::task::spawn_blocking(|| {
                    let dir = default_capture_dir()?;
                    capture_primary_screen_png(&dir)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let mut guard = self.state.write().await;
                match cap_res {
                    Ok(cap) => {
                        guard.hdr_tonemap_active = cap.hdr_detected;
                        guard.last_capture_summary = Some(format!(
                            "已静默抓帧 {}×{} · {}ms · {}{} · {}",
                            cap.width,
                            cap.height,
                            cap.elapsed_ms,
                            cap.capture_backend,
                            if cap.in_boss_combat {
                                " · Boss血条(战时口令)"
                            } else {
                                ""
                            },
                            cap.path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("capture.png")
                        ));
                    }
                    Err(err) => {
                        guard.last_capture_summary = Some(format!("抓帧失败：{err}"));
                    }
                }
                self.emit_diagnostics(&guard);
                guard.clone()
            }
            CoreCommand::SyncSaveNow => {
                let gid = {
                    let guard = self.state.read().await;
                    match &guard.game_status {
                        GameAttachStatus::Attached { game_id, .. } => game_id.clone(),
                        _ => "auto".to_string(),
                    }
                };
                self.sync_save_snapshot(&gid).await;
                self.state.read().await.clone()
            }
            CoreCommand::ReloadKnowledgeBase => {
                let fresh = tokio::task::spawn_blocking(|| {
                    crate::brain::boss_db::reload_from_disk();
                    crate::brain::quest_db::reload_from_disk();
                    crate::brain::item_db::reload_from_disk();
                    LocalKnowledgeIndex::load_default()
                })
                .await
                .unwrap_or_else(|_| LocalKnowledgeIndex::load_default());
                let count = fresh.entry_count_for_game("elden_ring");
                *self.rag_index.write().await = fresh;
                let mut guard = self.state.write().await;
                guard.wiki_entry_count = count;
                guard.mimo_master_personas = list_available_master_persona_ids();
                guard.fish_voice_options = list_fish_voice_options_by_persona();
                guard.env_health = compute_environment_health(&guard);
                guard.clone()
            }
            CoreCommand::LaunchEldenRingMod => {
                let (already_attached, configured) = {
                    let guard = self.state.read().await;
                    let attached = matches!(
                        guard.game_status,
                        GameAttachStatus::Attached { ref game_id, .. } if game_id == "elden_ring"
                    );
                    (
                        attached,
                        guard
                            .advanced_settings
                            .save
                            .elden_ring_mod_launcher_path
                            .clone(),
                    )
                };
                if already_attached {
                    let mut guard = self.state.write().await;
                    guard.last_launcher_notice =
                        Some("《艾尔登法环》已在运行中，无需重复启动。".to_string());
                    return Ok(guard.clone());
                }

                let launcher_path = resolve_mod_launcher_path(&configured);
                let result =
                    tokio::task::spawn_blocking(move || spawn_mod_launcher(&launcher_path)).await;
                let mut guard = self.state.write().await;
                guard.last_launcher_notice = Some(match result {
                    Ok(Ok(())) => {
                        "已提交离线启动请求。进入游戏后，主台显示「实时遥测」即代表 Mod 已接通。"
                            .to_string()
                    }
                    Ok(Err(msg)) => msg,
                    Err(err) => format!("启动任务异常：{}", err),
                });
                guard.clone()
            }
            CoreCommand::StartMicCheck { request_id } => {
                self.begin_mic_check(request_id).await?;
                self.state.read().await.clone()
            }
            CoreCommand::CancelMicCheck { request_id } => {
                if let Some((id, cancel)) = self.mic_check.lock().await.as_ref()
                    && id == &request_id {
                    cancel.store(true, Ordering::Release);
                }
                self.state.read().await.clone()
            }
            CoreCommand::ProbeLocalAsr => {
                let status = crate::audio::local_asr::probe();
                let mut guard = self.state.write().await;
                guard.local_asr = status;
                guard.env_health = compute_environment_health(&guard);
                guard.clone()
            }
            command @ (CoreCommand::AnnouncerGetState
            | CoreCommand::AnnouncerUpdateConfig { .. }
            | CoreCommand::AnnouncerPreviewHookInstall { .. }
            | CoreCommand::AnnouncerApplyHookInstall { .. }
            | CoreCommand::AnnouncerRemoveHookInstall { .. }
            | CoreCommand::AnnouncerRequestWinNotifyAccess
            | CoreCommand::AnnouncerRunWinNotifyDiagnostics
            | CoreCommand::AnnouncerTestSpeak { .. }
            | CoreCommand::AnnouncerClearQueue) => {
                self.handle_announcer_command(command).await?
            }
            CoreCommand::GetSnapshotStatus => {
                if self.synthetic { return Ok(self.state.read().await.clone()); }
                self.ensure_memories().await;
                let (api_cfg, tone) = {
                    let guard = self.state.read().await;
                    (
                        guard.advanced_settings.api.clone(),
                        guard.persona_config.tone.clone(),
                    )
                };
                let (cached, total) =
                    tokio::task::spawn_blocking(move || compute_prewarm_progress(&api_cfg, &tone))
                        .await
                        .unwrap_or((0, 0));
                let mut guard = self.state.write().await;
                guard.mimo_master_personas = list_available_master_persona_ids();
                guard.fish_voice_options = list_fish_voice_options_by_persona();
                refresh_voice_label(&mut guard);
                guard.bailian_voice_personas =
                    crate::audio::bailian::ready_personas(&guard.advanced_settings.api);
                guard.prewarm_cached_count = cached;
                guard.prewarm_total_count = total;
                guard.local_asr = if guard.advanced_settings.api.asr_mode == AsrRuntimeMode::CloudOnly {
                    local_asr_status(&AsrRuntimeMode::CloudOnly)
                } else {
                    crate::audio::local_asr::current_status()
                };
                guard.env_health = compute_environment_health(&guard);
                guard.clone()
            }
        };
        Ok(snapshot)
    }

    async fn wait_for_typed_qa(&self, generation: u64) -> bool {
        loop {
            let idle = self.qa_idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self.speech_generation.load(Ordering::SeqCst) != generation { return false; }
            if !self.qa_in_flight.load(Ordering::Acquire) { return true; }
            idle.await;
        }
    }

    async fn interrupt_from_hotkey(&self) {
        self.vault_epoch.fetch_add(1, Ordering::SeqCst);
        let voice_owned = self.qa_in_flight.load(Ordering::Acquire)
            || self.mic_flags.suppress_auto_vad.load(Ordering::Acquire);
        // Cancel the model and speech before any asynchronous lock acquisition.
        let generation = self.cancel_active_reply();
        if !voice_owned {
            let state = self.state.write().await;
            let speaking = matches!(state.voice_phase, VoicePhase::Speaking | VoicePhase::PreparingSpeech);
            if !speaking && !self.qa_in_flight.load(Ordering::Acquire)
                && self.speech_generation.load(Ordering::SeqCst) == generation
                && self.tts.music_state().is_some() {
                self.stop_local_music();
            }
        }
        self.complete_speech_interrupt(generation).await;
    }

    fn stop_local_music(&self) -> bool {
        self.music_search_revision.fetch_add(1, Ordering::SeqCst);
        let searching = self.active_music_search.swap(0, Ordering::SeqCst) != 0;
        let playing = self.tts.music_state().is_some();
        self.tts.stop_music();
        searching || playing
    }

    fn enter_pvp_audio_protection(&self) -> u64 {
        self.stop_local_music();
        self.cancel_active_reply()
    }

    async fn interrupt_active_speech(&self) {
        let generation = self.cancel_active_reply();
        self.complete_speech_interrupt(generation).await;
    }

    async fn complete_speech_interrupt(&self, generation: u64) {
        // F9 must never queue behind an approval/tool lock. The atomic epoch already
        // fences execution; publication may follow once a contended gate is released.
        let runtime = self.clone();
        tokio::spawn(async move { runtime.expire_mcp_approval().await; });
        self.finish_speech_interrupt(generation).await;
    }

    fn cancel_active_reply(&self) -> u64 {
        self.clear_shader_topic();
        let generation = self.cancel_for_input();
        self.clear_companion_context();
        generation
    }

    fn cancel_for_input(&self) -> u64 {
        self.mcp_interrupt_epoch.fetch_add(1, Ordering::SeqCst);
        let generation = self.speech_generation.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        self.proactive_speech_generation.store(0, Ordering::Release);
        self.announcer_speech_generation.store(0, Ordering::Release);
        self.announcer_play_gen.store(0, Ordering::Release);
        self.announcer.bump_cancel_gen();
        self.announcer_clear_subtitle();
        self.mic_flags
            .suppress_auto_vad
            .store(false, Ordering::Relaxed);
        self.tts.stop_now();
        self.tts.set_music_volume(1.0);
        self.qa_interrupts.send_replace(());
        generation
    }

    async fn finish_speech_interrupt(&self, generation: u64) {
        {
            let mut ducker = self.ducker.lock().await;
            if self.speech_generation.load(Ordering::SeqCst) != generation { return; }
            ducker.restore();
        }

        let mut guard = self.state.write().await;
        if self.speech_generation.load(Ordering::SeqCst) != generation { return; }
        guard.voice_phase = if guard.running {
            VoicePhase::Listening
        } else {
            VoicePhase::Idle
        };
        let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
            phase: VoicePhase::Interrupted,
            mic_level: guard.mic_level,
        });
    }

    async fn reset_to_listening(&self) {
        let mut guard = self.state.write().await;
        guard.voice_phase = if guard.running {
            VoicePhase::Listening
        } else {
            VoicePhase::Idle
        };
        let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
            phase: guard.voice_phase.clone(),
            mic_level: guard.mic_level,
        });
    }
}

fn command_failure(code: &'static str, err: String) -> &'static str {
    warn!(code, error = %err, "core command failed");
    code
}

async fn allow_debounced(slot: &Mutex<Option<Instant>>, cooldown_secs: u64) -> bool {
    let now = Instant::now();
    let mut guard = slot.lock().await;
    let ok = guard
        .map(|t| now.duration_since(t) >= Duration::from_secs(cooldown_secs))
        .unwrap_or(true);
    if ok {
        *guard = Some(now);
    }
    ok
}

fn is_opaque_voice_id(voice: &str) -> bool {
    let trimmed = voice.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("cosyvoice-") || lower.starts_with("speech-") {
        return true;
    }
    let hex_count = trimmed.bytes().filter(|b| b.is_ascii_hexdigit()).count();
    trimmed.len() >= 20
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && hex_count >= 12
}

// Resolve the same persona mapping and voice defaults as playback. Never serialize
// the request itself: it can contain credentials and provider URLs.
fn refresh_voice_label(status: &mut SnapshotStatus) {
    let persona = &status.persona_config;
    let api = companion_tts_config(status.advanced_settings.api.clone(), persona);
    let request = make_tts_request_from_config(api, persona.tone.clone(), "", false);
    let trimmed_voice = request.voice.trim();
    let label = match request.provider.as_str() {
        "local-sapi" | "local-sherpa" => "Windows SAPI 5 · 系统默认声线".into(),
        crate::audio::bailian::PROVIDER => if trimmed_voice.is_empty() {
            "百炼 · 尚未映射声线".into()
        } else {
            "百炼 · CosyVoice Plus".into()
        },
        "fish-tts" if is_opaque_voice_id(trimmed_voice) => "Fish Audio · 专属声线".into(),
        "fish-tts"
            if (trimmed_voice.is_empty() || trimmed_voice.eq_ignore_ascii_case("auto"))
                && crate::audio::resolve_master_wav(&persona.tone).is_some() =>
        {
            "Fish Audio · 声线就绪".into()
        }
        "mimo-tts" if crate::audio::resolve_master_wav(&persona.tone).is_some() => {
            "小米 MiMo · 预置声线".into()
        }
        _ => describe_tts_engine(&request.provider, &request.voice, &request.model, &persona.tone),
    };
    status.effective_voice = Some(label);
    status.effective_voice_key_ready = request.api_key.is_some();
}

fn proactive_voice_ready(
    status: &SnapshotStatus,
    mic: &MicRuntimeFlags,
    qa_in_flight: bool,
) -> bool {
    status.running
        && (matches!(&status.game_status, GameAttachStatus::Attached { game_id, display_name, .. }
            if game_id == "elden_ring" || game_id == "minecraft_java" || game_id == "phantom_blade_zero"
            || is_wuthering_waves(game_id) || is_wuthering_waves(display_name))
            || (status.game_status == GameAttachStatus::NoGame
                && foreground_wuthering_cloud_pid().is_some()))
        && status.voice_phase == VoicePhase::Listening
        && !qa_in_flight
        && !mic.recording.load(Ordering::Acquire)
        && !mic.ptt_held.load(Ordering::Relaxed)
        && !(status.coop_voice_active && status.audio_config.auto_protect_coop_voice)
}

fn pickup_item(
    pickup: &crate::telemetry::EquipmentPickup,
) -> Option<crate::brain::item_db::ItemEntry> {
    let item_db = crate::brain::item_db::item_by_param_id;
    let base_id = crate::telemetry::equipment_announce_key(pickup.category, pickup.item_id);
    item_db(pickup.item_id, pickup.category).or_else(|| {
        (base_id != pickup.item_id)
            .then(|| item_db(base_id, pickup.category))
            .flatten()
    })
}

/// Only follow an explicit reference to the pickup, not generic words like "it" or "weapon".
fn question_touches_pickup(question: &str) -> bool {
    ["刚捡", "刚拿到", "刚拾取", "刚获得", "刚得到"]
        .iter()
        .any(|cue| question.contains(cue))
        && ["讲讲", "介绍", "作用", "什么用", "好用", "怎么样", "是什么"]
            .iter()
            .any(|cue| question.contains(cue))
}

fn detect_newly_discovered_grace(
    prev: &HashMap<i32, bool>,
    graces: &[crate::telemetry::NearbyGraceInfo],
) -> Option<String> {
    graces
        .iter()
        .find(|g| g.discovered && prev.get(&g.text_id) == Some(&false))
        .map(|g| g.name.clone())
}

fn detect_low_hp_edge(prev_hp: Option<i32>, cur_hp: Option<i32>, max_hp: Option<i32>) -> bool {
    let (Some(prev), Some(cur), Some(max)) = (prev_hp, cur_hp, max_hp) else {
        return false;
    };
    if cur <= 0 || max <= 0 {
        return false;
    }
    let threshold = (max as f32 * 0.28).round() as i32;
    prev > threshold && cur <= threshold
}

fn detect_telemetry_death(prev_hp: Option<i32>, cur_hp: Option<i32>, max_hp: Option<i32>) -> bool {
    prev_hp.unwrap_or(0) > 0 && cur_hp == Some(0) && max_hp.unwrap_or(0) > 0
}

fn detect_rune_recovery(prev: Option<(u32, u32)>, cur: Option<(u32, u32)>) -> Option<u32> {
    let (prev_count, prev_mem) = prev?;
    let (cur_count, cur_mem) = cur?;
    if cur_count <= prev_count {
        return None;
    }
    let delta_count = cur_count - prev_count;
    let delta_mem = cur_mem.saturating_sub(prev_mem);
    if delta_count > delta_mem {
        Some(delta_count - delta_mem)
    } else {
        None
    }
}

fn local_asr_status(mode: &AsrRuntimeMode) -> LocalAsrStatus {
    if *mode == AsrRuntimeMode::CloudOnly {
        LocalAsrStatus {
            state: LocalAsrState::Disabled,
            detail: "仅云端识别已启用，本地识别组件不参与。".to_string(),
            worker_path: None,
            model_path: None,
        }
    } else {
        crate::audio::local_asr::probe()
    }
}

fn compute_environment_health(guard: &SnapshotStatus) -> EnvironmentHealthReport {
    let launcher_path =
        resolve_mod_launcher_path(&guard.advanced_settings.save.elden_ring_mod_launcher_path);
    let mod_launcher_ready = mod_engine_files_present(&launcher_path);
    let mod_dll_ready = mod_launcher_has_dll(&launcher_path);
    EnvironmentHealthReport {
        api_key_ready: guard.advanced_settings.api.api_key_configured,
        mod_launcher_ready,
        mod_dll_ready,
        telemetry_live: guard.live_telemetry.is_some(),
        save_synced: guard.save_summary.is_some(),
        voice_cache_ready: guard.prewarm_cached_count > 0,
        boss_db_count: crate::brain::boss_db::boss_counter_count(),
        quest_db_count: crate::brain::quest_db::questline_count(),
        item_db_count: crate::brain::item_db::item_db_count(),
    }
}

impl JarvisRuntime {
    async fn prune_spatial_history_on_region_change(&self) {
        let mut status = self.state.write().await;
        let mut memory = self.conversation.lock().await;
        memory.invalidate_live_context();
        self.clear_game_events();
        self.update_conversation_count(&mut status, &memory);
    }
}

fn is_spatial_or_local_turn(question: &str, answer: &str) -> bool {
    if is_location_question(question) || is_exploration_question(question) {
        return true;
    }
    const SPATIAL_MARKERS: &[&str] = &[
        "要塞",
        "坑道",
        "宝箱",
        "被传送",
        "怎么出去",
        "方向的强敌",
        "附近",
        "前面",
        "左边",
        "右边",
        "这里",
        "这儿",
        "赐福",
        "大树守卫",
        "门后",
        "怎么进去",
        "往哪走",
        "藏着",
        "正门",
        "台阶",
        "草坡",
        "地牢",
    ];
    SPATIAL_MARKERS
        .iter()
        .any(|kw| question.contains(kw) || answer.contains(kw))
}

fn telemetry_region_changed(
    prev: &Option<crate::telemetry::LiveTelemetrySnapshot>,
    next: &Option<crate::telemetry::LiveTelemetrySnapshot>,
) -> bool {
    match (
        prev.as_ref().and_then(|t| t.region_name.as_deref()),
        next.as_ref().and_then(|t| t.region_name.as_deref()),
    ) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

const DEFAULT_ELDEN_RING_MOD_LAUNCHER: &str = r"D:\ModEngine-2.1.0.0-win64\launchmod_eldenring.bat";

fn resolve_mod_launcher_path(configured: &str) -> std::path::PathBuf {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        std::path::PathBuf::from(DEFAULT_ELDEN_RING_MOD_LAUNCHER)
    } else {
        std::path::PathBuf::from(trimmed)
    }
}

fn mod_engine_files_present(path: &std::path::Path) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("launchmod_eldenring.bat"))
        && path.is_file()
        && path.parent().is_some_and(|dir| {
            dir.join("modengine2_launcher.exe").is_file()
                && dir.join("config_eldenring.toml").is_file()
        })
}

fn mod_launcher_has_dll(path: &std::path::Path) -> bool {
    path.parent()
        .is_some_and(|dir| dir.join("gamemate_er_telemetry.dll").is_file())
}

fn spawn_mod_launcher(path: &std::path::Path) -> Result<(), String> {
    if !mod_engine_files_present(path) {
        return Err("未找到启动脚本或完整的 Mod Engine 2 文件。请在「游戏启动台 → 安装与配置 Mod」重新选择脚本。".into());
    }
    if !mod_launcher_has_dll(path) {
        return Err("缺少法环离线伴随 Mod。请按安装说明把 DLL 放进启动脚本所在文件夹。".into());
    }
    if !crate::watcher::enumerate_processes()
        .iter()
        .any(|(_, name)| name.eq_ignore_ascii_case("steam.exe"))
    {
        return Err("请先打开并登录 Steam，再启动离线伴随。".into());
    }
    let parent = path.parent().ok_or("启动脚本缺少所在目录。")?;
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/D", "/C", "launchmod_eldenring.bat"])
        .current_dir(parent);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("启动 ModEngine 2 失败：{}", err))
}
