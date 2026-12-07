use super::*;
use crate::tools::media::{
    MediaAction, MediaBackend, MediaPlatform, MediaStatus, clean_query, search_uri,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MediaRequest {
    Control(MediaAction),
    Search {
        query: String,
        platform: Option<MediaPlatform>,
    },
    Refresh,
}

fn music_discussion(text: &str) -> bool {
    text.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》' | '?' | '？'
            )
    }) || [
        "怎么",
        "如何",
        "为什么",
        "是什么",
        "什么意思",
        "能不能",
        "可不可以",
        "能否",
        "是否",
        "他说",
        "她说",
        "我说过",
        "例如",
        "比如",
        "谁唱",
        "歌词",
    ]
    .iter()
    .any(|s| text.contains(s))
        || text
            .trim_end_matches(['。', '！', '!', '.', '，', ','])
            .ends_with(['吗', '呢', '么'])
}

/// Whole-utterance imperative grammar: quotes, reported speech and capability/game questions
/// never become an action merely because they contain a music verb.
pub(super) fn media_intent(text: &str) -> Option<MediaRequest> {
    let mut text = text
        .trim()
        .trim_end_matches(['。', '！', '!', '.', '，', ','])
        .trim();
    // Asking for metadata has no playback side effect; accept natural question punctuation.
    if matches!(
        text.trim_end_matches(['?', '？']),
        "现在放的什么歌" | "这首歌叫什么" | "当前在放什么歌" | "现在听的是什么歌"
    ) {
        return Some(MediaRequest::Control(MediaAction::NowPlaying));
    }
    if text.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》' | '?' | '？'
            )
    }) || [
        "怎么",
        "如何",
        "为什么",
        "什么意思",
        "能不能",
        "可不可以",
        "能否",
        "是否",
        "他说",
        "她说",
        "我说过",
    ]
    .iter()
    .any(|s| text.contains(s))
    {
        return None;
    }
    // Only leading courtesy words are stripped; no substring extraction from conversation.
    for prefix in ["麻烦你", "麻烦", "请你", "请", "帮我", "给我"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim();
        }
    }
    let action = match text {
        "下一首" | "切歌" | "换一首" | "换首歌" | "切下一首" | "跳过这首" => {
            Some(MediaAction::Next)
        }
        "上一首" | "上首歌" | "切回上一首" | "放上一首" => {
            Some(MediaAction::Previous)
        }
        "暂停音乐" | "暂停播放" | "暂停一下音乐" | "别放歌了" | "停一下歌" | "音乐暂停" => {
            Some(MediaAction::Pause)
        }
        "继续播放" | "恢复播放" | "继续放歌" | "音乐继续" | "播放音乐" => {
            Some(MediaAction::Play)
        }
        "现在放的什么歌" | "这首歌叫什么" | "当前在放什么歌" | "现在听的是什么歌" => {
            Some(MediaAction::NowPlaying)
        }
        _ => None,
    };
    // NowPlaying is itself a question, so recognized forms must precede the generic question guard.
    if let Some(action) = action {
        return Some(MediaRequest::Control(action));
    }
    if music_discussion(text) {
        return None;
    }
    let mut platform = None;
    for (prefix, selected) in [
        ("用网易云音乐", MediaPlatform::Netease),
        ("用网易云", MediaPlatform::Netease),
        ("用QQ音乐", MediaPlatform::QqMusic),
        ("用qq音乐", MediaPlatform::QqMusic),
        ("用Spotify", MediaPlatform::Spotify),
        ("用spotify", MediaPlatform::Spotify),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim();
            platform = Some(selected);
            break;
        }
    }
    for verb in [
        "播放一首",
        "播放首",
        "放一首",
        "播一首",
        "点一首",
        "放首",
        "播首",
        "点首",
        "播放",
        "放",
        "播",
    ] {
        if let Some(rest) = text.strip_prefix(verb) {
            let query = rest.trim();
            // Short bare “放” forms need an explicit platform. Counted songs are unambiguous.
            if matches!(verb, "放" | "播" | "播放") && platform.is_none() {
                return None;
            }
            if query.is_empty()
                || [
                    "技能", "魔法", "游戏", "音乐", "视频", "攻击", "招式", "一首", "首歌",
                ]
                .iter()
                .any(|s| query == *s)
            {
                return None;
            }
            return clean_query(query)
                .ok()
                .map(|query| MediaRequest::Search { query, platform });
        }
    }
    None
}

fn voice_ready(state: &SnapshotStatus, busy: bool, recording: bool) -> bool {
    state.running
        && state.advanced_settings.media_control.enabled
        && !busy
        && !recording
        && !(state.coop_voice_active && state.audio_config.auto_protect_coop_voice)
        && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        && state
            .live_telemetry
            .as_ref()
            .is_none_or(|t| !t.in_combat && t.active_boss_name.is_none())
        && matches!(state.voice_phase, VoicePhase::Idle | VoicePhase::Listening)
}
fn error_reply(code: &str) -> &'static str {
    match code {
        "media_disabled" => "外部音乐播控已关闭，可在设置中启用。",
        "media_game_protected" => "游戏内暂不打开搜索页。可以切歌、暂停，或到设置允许游戏内跳转。",
        "media_empty_query" => "请告诉我有效的歌名。",
        "media_control_unsupported" => "播放器暂不支持这项播控。",
        "media_open_failed" | "media_invalid_uri" => "没有打开搜索页，请检查播放器或默认浏览器。",
        "media_control_failed" => "这次播控失败，请检查播放器后重试。",
        _ => "暂无可用的系统媒体会话，请启动播放器并开启系统媒体控制。",
    }
}

impl JarvisRuntime {
    /// Route after Agent approval/delegation and before any QA, capture, memory or cloud work.
    pub(super) async fn handle_music_utterance(&self, text: &str) -> bool {
        let request = media_intent(text);
        // The existing local catalog also matches title substrings. Do not let a quotation
        // or a knowledge question bypass the external command's conservative grammar.
        if request.is_none() && music_discussion(text) {
            return false;
        }
        // Exact transport commands never rotate a generic local playlist.
        let song = if matches!(request, Some(MediaRequest::Control(_))) {
            None
        } else {
            let state = self.state.read().await;
            let tone = state.persona_config.tone.clone();
            let game = match &state.game_status {
                GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
                _ => None,
            };
            drop(state);
            let query = text.to_string();
            let synthetic = self.synthetic;
            let dirs = self.synthetic_song_dirs.clone();
            tokio::task::spawn_blocking(move || {
                if synthetic {
                    crate::audio::songs::match_song_in_dirs(
                        &dirs,
                        &query,
                        &tone,
                        game.as_deref(),
                        &std::sync::atomic::AtomicUsize::new(0),
                        &std::sync::Mutex::new(HashMap::new()),
                        Instant::now(),
                    )
                } else {
                    match_song_request_for_game(&query, &tone, game.as_deref())
                }
            })
            .await
            .ok()
            .flatten()
        };
        if let Some(song) = song {
            let tone = self.state.read().await.persona_config.tone.clone();
            self.push_qa_record(QaEvidenceRecord {
                id: format!("song-{}", now_epoch_ms()),
                timestamp_ms: now_epoch_ms(),
                question: text.into(),
                answer: if song.intro_line.trim().is_empty() {
                    format!("这就放《{}》。", song.title)
                } else {
                    song.intro_line.clone()
                },
                screenshot_thumb_path: None,
                evidence_sources: vec!["本地真唱曲库(0ms)".into(), format!("曲目:{}", song.title)],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: Vec::new(),
                persona_tone: Some(tone),
                latency: None,
            })
            .await;
            if !self.synthetic {
                self.play_local_song_with_ducking(song).await;
            }
            return true;
        }
        self.handle_media_utterance(text).await
    }
    /// Offline host fixture; this constructor never touches the native backend or persisted state.
    pub fn with_synthetic_media(backend: Arc<dyn MediaBackend>) -> Self {
        let mut runtime = Self::new_synthetic();
        runtime.media_backend = backend;
        runtime
    }
    pub(super) async fn handle_media_utterance(&self, text: &str) -> bool {
        let Some(request) = media_intent(text) else {
            return false;
        };
        self.run_media_request(request, text).await;
        self.reset_to_listening().await;
        true
    }
    async fn publish_media_status(&self, mut status: MediaStatus) {
        let mut state = self.state.write().await;
        if !state.advanced_settings.media_control.enabled {
            status = MediaStatus::default();
        }
        state.media_status = status.clone();
        let _ = self.events_tx.send(CoreEvent::MediaStatusChanged(status));
    }
    async fn refresh_media(&self) -> MediaStatus {
        let state = self.state.read().await;
        if !state.advanced_settings.media_control.enabled {
            drop(state);
            self.publish_media_status(MediaStatus::default()).await;
            return MediaStatus::default();
        }
        let backend = self.media_backend.clone();
        let status = tokio::task::spawn_blocking(move || {
            let mut status = backend.snapshot().unwrap_or_default();
            status.detected_players = backend.detect_players();
            status
        })
        .await
        .unwrap_or_default();
        drop(state);
        self.publish_media_status(status.clone()).await;
        status
    }
    pub(super) async fn run_media_request(&self, request: MediaRequest, question: &str) {
        let _serial = self.media_gate.lock().await;
        let result = self.execute_media_request(&request).await;
        let answer = result.unwrap_or_else(|code| error_reply(code).to_string());
        self.push_qa_record(QaEvidenceRecord {
            id: format!("media-receipt-{}", now_epoch_ms()),
            timestamp_ms: now_epoch_ms(),
            question: question.into(),
            answer: answer.clone(),
            screenshot_thumb_path: None,
            evidence_sources: vec!["系统媒体 · 本地回执".into()],
            first_token_ms: 0,
            refused: false,
            failure: None,
            news_references: Vec::new(),
            persona_tone: None,
            latency: None,
        })
        .await;
        if !matches!(request, MediaRequest::Refresh) {
            let mut notices = self.media_notices.lock().unwrap();
            notices.push_back(answer.chars().take(100).collect());
            while notices.len() > 8 {
                notices.pop_front();
            }
            drop(notices);
            if !self.synthetic {
                self.start_agent_ticks();
            }
        }
    }
    async fn execute_media_request(&self, request: &MediaRequest) -> Result<String, &'static str> {
        if !self
            .state
            .read()
            .await
            .advanced_settings
            .media_control
            .enabled
        {
            self.publish_media_status(MediaStatus::default()).await;
            return Err("media_disabled");
        }
        match request {
            MediaRequest::Search { query, platform } => {
                // Reject before detection, and recheck after detection, immediately before dispatch.
                let query = clean_query(query)?;
                {
                    let state = self.state.read().await;
                    if !state.advanced_settings.media_control.allow_deeplink_in_game
                        && state.game_status != GameAttachStatus::NoGame
                    {
                        return Err("media_game_protected");
                    }
                }
                let backend = self.media_backend.clone();
                let players = tokio::task::spawn_blocking(move || backend.detect_players())
                    .await
                    .unwrap_or_default();
                let state = self.state.read().await;
                let config = &state.advanced_settings.media_control;
                if !config.enabled {
                    return Err("media_disabled");
                }
                if !config.allow_deeplink_in_game && state.game_status != GameAttachStatus::NoGame {
                    return Err("media_game_protected");
                }
                let uri = search_uri(
                    &query,
                    platform.unwrap_or(config.preferred_player),
                    &players,
                )?;
                let backend = self.media_backend.clone();
                // Hold the state read guard through dispatch: attaching a game or disabling media
                // cannot slip between the final check and the OS call.
                let result = tokio::task::spawn_blocking(move || backend.open_uri(&uri))
                    .await
                    .map_err(|_| "media_open_failed")?;
                drop(state);
                result?;
                self.refresh_media().await;
                Ok(format!("已打开「{query}」的搜索页，请在播放器中选择播放。"))
            }
            MediaRequest::Control(action) => {
                if *action != MediaAction::NowPlaying {
                    let state = self.state.read().await;
                    if !state.advanced_settings.media_control.enabled {
                        return Err("media_disabled");
                    }
                    let backend = self.media_backend.clone();
                    let action = *action;
                    let result = tokio::task::spawn_blocking(move || backend.control(action)).await;
                    drop(state);
                    if let Err(code) = result.unwrap_or(Err("media_control_failed")) {
                        self.refresh_media().await;
                        return Err(code);
                    }
                }
                let status = self.refresh_media().await;
                if *action == MediaAction::NowPlaying {
                    if !status.available {
                        return Err("media_unavailable");
                    }
                    if status.title.trim().is_empty() {
                        return Ok("系统媒体会话尚未提供歌名。".into());
                    }
                    Ok(format!(
                        "{}：{}{}",
                        if status.playing {
                            "正在播放"
                        } else {
                            "已暂停"
                        },
                        status.title,
                        if status.artist.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", status.artist)
                        }
                    ))
                } else {
                    Ok(match action {
                        MediaAction::Play => "已发送继续播放。",
                        MediaAction::Pause => "已发送暂停。",
                        MediaAction::TogglePlayPause => "已发送播放或暂停。",
                        MediaAction::Next => "已发送下一首。",
                        MediaAction::Previous => "已发送上一首。",
                        _ => unreachable!(),
                    }
                    .into())
                }
            }
            MediaRequest::Refresh => {
                let status = self.refresh_media().await;
                Ok(if status.available {
                    "已刷新系统媒体状态。"
                } else {
                    error_reply("media_unavailable")
                }
                .into())
            }
        }
    }
    pub(super) async fn tick_media_notices(&self) {
        let mut state = self.state.write().await;
        if !state.advanced_settings.media_control.enabled {
            self.media_notices.lock().unwrap().clear();
            return;
        }
        if !voice_ready(
            &state,
            self.qa_in_flight.load(Ordering::Acquire),
            self.mic_flags.recording.load(Ordering::Acquire),
        ) {
            return;
        }
        let Some(text) = self.media_notices.lock().unwrap().pop_front() else {
            return;
        };
        let generation = self.speech_generation.load(Ordering::SeqCst);
        state.voice_phase = VoicePhase::PreparingSpeech;
        self.proactive_speech_generation
            .store(generation.wrapping_add(1), Ordering::Release);
        if let Some(speak) = &self.agent_speech {
            speak(text);
            state.voice_phase = VoicePhase::Listening;
            return;
        }
        let request = make_tts_request_from_config(
            companion_tts_config(state.advanced_settings.api.clone(), &state.persona_config),
            state.persona_config.tone.clone(),
            "",
            false,
        );
        drop(state);
        let tx = self.spawn_streaming_tts_consumer(
            generation,
            request,
            Arc::new(ReplyTiming::new(Instant::now(), None)),
        );
        let _ = tx.send(text);
    }
}

#[cfg(test)]
mod tests;
