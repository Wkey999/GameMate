use super::*;

mod autoplay;
use crate::tools::media::{
    MediaAction, MediaBackend, MediaPlatform, MediaStatus, clean_query, search_uri,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MediaRequest {
    Control(MediaAction),
    StoppedLocalMusic,
    Search {
        query: String,
        artist: Option<String>,
        refetch: bool,
        platform: Option<MediaPlatform>,
    },
    Refresh,
    Download(String),
    ApprovedDownload(String),
    CancelledDownload,
    Sync,
    Plugin(String),
}

struct MusicSearchGuard<'a> {
    active: &'a AtomicU64,
    revision: u64,
}

impl Drop for MusicSearchGuard<'_> {
    fn drop(&mut self) {
        let _ = self.active.compare_exchange(self.revision, 0, Ordering::SeqCst, Ordering::SeqCst);
    }
}

struct MediaChat {
    record: QaEvidenceRecord,
    conversation_revision: u64,
    pending: bool,
}

fn music_discussion(text: &str) -> bool {
    crate::tools::intent::discussion(text) || text.chars().any(|c| {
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

fn split_song_credit(query: &str) -> (&str, Option<String>) {
    if let Some((left, right)) = query.split_once('的') {
        let left = left.trim();
        let right = right.trim();
        let name_like = (1..=16).contains(&left.chars().count())
            && left.chars().all(|ch| ch.is_alphanumeric() || " ·.&・".contains(ch))
            && !left.starts_with(['我', '你', '这', '那', '某'])
            && !left.contains('最');
        if name_like && !right.is_empty() {
            if let Ok(artist) = crate::tools::media::clean_music_artist(left) {
                return (right, Some(artist));
            }
        }
    }
    (query, None)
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
    let leading = [crate::tools::intent::COURTESY, &["去", "到", "在"]].concat();
    text = crate::tools::intent::strip_leading(text, &leading);
    let action = match text {
        "下一首" | "下一首歌" | "切歌" | "换一首" | "换首歌" | "换首歌听" | "再来一首"
        | "切下一首" | "切下一首歌" | "放下一首" | "跳过这首" => Some(MediaAction::Next),
        "上一首" | "上一首歌" | "上首歌" | "切回上一首" | "切回上一首歌" | "放上一首" => {
            Some(MediaAction::Previous)
        }
        command if crate::tools::media::is_music_stop_command(command) => {
            Some(MediaAction::Stop)
        }
        "暂停音乐" | "暂停播放" | "暂停一下音乐" | "停一下歌" | "音乐暂停" => {
            Some(MediaAction::Pause)
        }
        "继续播放" | "恢复播放" | "继续放歌" | "音乐继续" | "播放音乐" | "放歌" => {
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
    for prefix in [
        "用扩展下载一首",
        "用扩展下载",
        "用 musicdl 下载",
        "用musicdl下载",
    ] {
        if let Some(query) = text.strip_prefix(prefix) {
            return crate::tools::media::clean_download_query(query)
                .ok()
                .map(MediaRequest::Download);
        }
    }
    if let Some(query) = text
        .strip_prefix("下载一首")
        .and_then(|s| s.strip_suffix("到本地歌单"))
    {
        return crate::tools::media::clean_download_query(query)
            .ok()
            .map(MediaRequest::Download);
    }
    let mut platform = None;
    let mut slotted = text.to_string();
    for (name, selected) in [("网易云音乐", MediaPlatform::Netease), ("网易云", MediaPlatform::Netease),
        ("qq音乐", MediaPlatform::QqMusic), ("spotify", MediaPlatform::Spotify),
        ("洛雪音乐", MediaPlatform::LxMusic), ("洛雪", MediaPlatform::LxMusic), ("lxmusic", MediaPlatform::LxMusic)] {
        if let Some(at) = slotted.to_ascii_lowercase().find(name) {
            if platform.is_some() { return None; }
            slotted.replace_range(at..at + name.len(), "");
            platform = Some(selected);
        }
    }
    let connectors = [crate::tools::intent::COURTESY, &["用", "去", "到", "在"]].concat();
    text = crate::tools::intent::strip_leading(&slotted, &connectors);
    for verb in [
        "播放一首",
        "播放首",
        "放一首",
        "播一首",
        "点一首",
        "放首",
        "播首",
        "点首",
        "来一首",
        "来首",
        "听一首",
        "听首",
        "播放",
        "放",
        "播",
        "搜",
        "听",
    ] {
        if let Some(rest) = text.strip_prefix(verb) {
            let query = crate::tools::intent::strip_leading(rest, &["给我", "帮我", "一下", "再", "去", "到", "在", "用"])
                .trim().trim_end_matches(['。', '！', '!', '.', '，', ',']).trim();
            let bare = matches!(verb, "放" | "播" | "播放" | "搜" | "听");
            let counted = bare.then(|| query.strip_prefix("一首").or_else(|| query.strip_prefix('首'))).flatten();
            let query = counted.unwrap_or(query).trim();
            let query = ["一下", "用", "去", "到", "在"].iter().find_map(|suffix| query.strip_suffix(suffix)).unwrap_or(query).trim();
            // Short bare “放” forms need an explicit platform. Counted songs are unambiguous.
            if bare && platform.is_none() && counted.is_none() {
                return None;
            }
            if query.is_empty()
                || [
                    "技能", "魔法", "游戏", "音乐", "视频", "攻击", "招式", "一首", "首歌",
                ]
                .iter()
                .any(|s| query == *s)
                || ["技能", "魔法", "攻击", "招式", "击败Boss", "游戏动作"].iter().any(|s| query.contains(s))
            {
                return None;
            }
            if crate::tools::media::is_vague_music_query(query) { return None; }
            let (query, artist) = split_song_credit(query);
            return clean_query(query).ok().map(|query| MediaRequest::Search {
                query, artist, refetch: false, platform,
            });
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
        "musicdl_bridge_disabled" => {
            "第三方开源扩展（用户自备）的 musicdl 桥默认关闭，请到扩展与插件开启。"
        }
        "musicdl_not_installed" => {
            "musicdl_not_installed：未找到本机 musicdl.exe，请查看扩展与插件的上游入口，自行安装后重新检测。"
        }
        "musicdl_invalid_query" => "歌名须为 1–120 字，且不能以前导横线开头。",
        "musicdl_launch_failed" => "未能启动本机 musicdl 终端，请检查自行安装的程序。",
        "musicdl_directory_failed" => "下载或曲库目录不可用，请检查目录权限并重试。",
        "musicdl_sync_failed" => "扫描导入失败，曲库未被覆盖，请检查下载目录及 songs.json 后重试。",
        "agent_approval_pending" => "还有一项操作等待确认，请先确认或取消。",
        "plugin_unknown" => "未识别的推荐扩展入口。",
        "media_game_protected" => {
            "游戏内暂不打开播放器、搜索页或扩展终端。可以切歌、暂停，或到设置允许游戏内跳转。"
        }
        "media_empty_query" => "请告诉我有效的歌名。",
        "media_control_unsupported" => "播放器暂不支持这项播控。",
        "media_open_failed" | "media_invalid_uri" => "没有打开播放器或页面，请检查已安装的客户端或默认浏览器。",
        "media_control_failed" => "这次播控失败，请检查播放器后重试。",
        _ => "暂无可用的系统媒体会话，请启动播放器并开启系统媒体控制。",
    }
}

#[derive(Default)]
pub(super) struct LyricRuntimeCache {
    pub generation: u64,
    pub lyrics: Option<crate::audio::lyrics::ParsedLyrics>,
    pub fetch_attempted: bool,
    pub last_snapshot: crate::protocol::MusicLyricSnapshot,
}

impl JarvisRuntime {
    pub(super) async fn tick_music_lyrics(&self) {
        let Some(track) = self.tts.music_state() else {
            let mut guard = self.lyric_cache.lock().unwrap();
            if guard.last_snapshot.active {
                *guard = LyricRuntimeCache::default();
                let _ = self.events_tx.send(CoreEvent::MusicLyricChanged(
                    crate::protocol::MusicLyricSnapshot::default(),
                ));
            }
            return;
        };
        let generation = self.tts.music_generation();
        let need_load = self.lyric_cache.lock().unwrap().generation != generation;
        if need_load {
            let path = track.path.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                crate::audio::lyrics::load_sidecar_lrc(&path)
            })
            .await
            .ok()
            .flatten();
            let should_fetch = {
                let mut guard = self.lyric_cache.lock().unwrap();
                if self.tts.music_generation() != generation {
                    return;
                }
                guard.generation = generation;
                guard.lyrics = loaded;
                guard.fetch_attempted = guard.lyrics.is_some() || self.synthetic;
                !guard.fetch_attempted
            };
            if should_fetch {
                {
                    self.lyric_cache.lock().unwrap().fetch_attempted = true;
                }
                let runtime = self.clone();
                let title = track.title.clone();
                let artist = track.artist.clone();
                let path = track.path.clone();
                tokio::spawn(async move {
                    let fetched = tokio::task::spawn_blocking(move || {
                        crate::audio::lyrics::fetch_lrclib_lyrics(&title, &artist)
                    })
                    .await
                    .ok()
                    .flatten();
                    let Some(raw) = fetched else { return };
                    if runtime.tts.music_generation() != generation {
                        return;
                    }
                    let parsed = crate::audio::lyrics::ParsedLyrics::parse(&raw);
                    if parsed.is_empty() {
                        return;
                    }
                    let save_path = path.clone();
                    let raw_clone = raw.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = crate::audio::lyrics::save_sidecar_lrc(&save_path, &raw_clone);
                    })
                    .await;
                    let mut guard = runtime.lyric_cache.lock().unwrap();
                    if guard.generation == generation && runtime.tts.music_generation() == generation {
                        guard.lyrics = Some(parsed);
                    }
                });
            }
        }
        let pos_ms = self.tts.music_position_ms().unwrap_or(0);
        let mut guard = self.lyric_cache.lock().unwrap();
        if guard.generation != generation {
            return;
        }
        let (current_line, next_line) = match guard.lyrics.as_ref() {
            Some(lyrics) => match lyrics.current_and_next(pos_ms) {
                Some((cur, next)) => (cur.to_string(), next.map(str::to_string)),
                None => (String::new(), lyrics.first_line().map(str::to_string)),
            },
            None => (String::new(), None),
        };
        let snapshot = crate::protocol::MusicLyricSnapshot {
            active: true,
            paused: track.paused,
            title: track.title,
            artist: track.artist,
            current_line,
            next_line,
        };
        if snapshot != guard.last_snapshot {
            guard.last_snapshot = snapshot.clone();
            let _ = self.events_tx.send(CoreEvent::MusicLyricChanged(snapshot));
        }
    }

    /// A bare stop word only means music when built-in music is the thing playing.
    pub(super) async fn stop_local_music_if_bare_stop(&self, text: &str) -> bool {
        let command = text.trim().trim_end_matches(['。', '！', '!', '.', '，', ',']);
        if !matches!(command, "停止" | "停" | "停一下" | "别放了" | "不要放了") { return false; }
        let speaking = matches!(
            self.state.read().await.voice_phase,
            VoicePhase::Speaking | VoicePhase::PreparingSpeech
        );
        if speaking || self.tts.music_state().is_none() { return false; }
        self.stop_local_music();
        self.push_system_activity(SystemActivityKind::Media, "已停止内置音乐。".into(), None, None).await;
        true
    }

    pub(super) fn record_recent_music(&self, title: &str, artist: &str) {
        let title = title.trim();
        if title.is_empty() { return; }
        let entry = (title.to_string(), artist.trim().to_string());
        if let Ok(mut recent) = self.recent_music_played.lock() {
            recent.retain(|(t, a)| !(t.eq_ignore_ascii_case(&entry.0) && a.eq_ignore_ascii_case(&entry.1)));
            recent.push_back(entry);
            while recent.len() > 20 {
                recent.pop_front();
            }
        }
    }

    pub(super) fn recent_music_snapshot(&self) -> Vec<(String, String)> {
        self.recent_music_played
            .lock()
            .map(|recent| recent.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn is_recent_music(recent: &[(String, String)], title: &str, artist: &str) -> bool {
        let q = title.trim();
        let a = artist.trim();
        recent.iter().any(|(rt, ra)| {
            rt.eq_ignore_ascii_case(q) && (a.is_empty() || ra.is_empty() || ra.eq_ignore_ascii_case(a))
        })
    }

    async fn recommend_next_track(
        &self,
        prev_title: &str,
        prev_artist: &str,
        recent: &[(String, String)],
    ) -> Option<(String, Option<String>)> {
        let raw = if let Some(hook) = &self.music_recommender {
            hook(prev_title, prev_artist, recent)
        } else if !self.synthetic {
            let api = self.state.read().await.advanced_settings.api.clone();
            let key = crate::secrets::load_api_key_for_base_url_dpapi(&api.base_url).ok()??.trim().to_string();
            if key.is_empty() { return None; }
            let prev_title = prev_title.to_string();
            let prev_artist = prev_artist.to_string();
            let recent = recent.to_vec();
            tokio::task::spawn_blocking(move || {
                crate::brain::recommend_next_music(&api.base_url, &key, &api.vision_model, &prev_title, &prev_artist, &recent)
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        }?;
        if crate::tools::media::is_vague_music_query(&raw.0) { return None; }
        let query = clean_query(&raw.0).ok()?;
        let artist = if raw.1.trim().is_empty() {
            None
        } else {
            Some(crate::tools::media::clean_music_artist(&raw.1).ok()?)
        };
        if Self::is_recent_music(recent, &query, artist.as_deref().unwrap_or("")) {
            return None;
        }
        Some((query, artist))
    }

    async fn try_radio_autonext(
        &self,
        generation: u64,
        finished: &crate::audio::tts::MusicState,
        tone: &PersonaTone,
        dirs: Option<&[std::path::PathBuf]>,
    ) -> bool {
        let recent = self.recent_music_snapshot();
        let Some((query, artist)) = self.recommend_next_track(&finished.title, &finished.artist, &recent).await else {
            return false;
        };
        let local_dirs = dirs.map(|d| d.to_vec());
        let local_tone = tone.clone();
        let finished_id = finished.id.clone();
        let q_match = query.clone();
        let a_match = artist.clone();
        let recent_match = recent.clone();
        let cached = tokio::task::spawn_blocking(move || {
            crate::audio::songs::local_playlist_tracks(local_dirs.as_deref(), &local_tone)
                .into_iter()
                .find(|track| {
                    track.id != finished_id
                        && !Self::is_recent_music(&recent_match, &track.title, &track.artist)
                        && track.title.eq_ignore_ascii_case(&q_match)
                        && a_match.as_deref().is_none_or(|a| track.artist.is_empty() || track.artist.eq_ignore_ascii_case(a))
                })
        })
        .await
        .ok()
        .flatten();
        let song = if let Some(song) = cached {
            song
        } else {
            let Ok(song) = self.fetch_musicdl_song_silent(&query, artist.clone(), tone.clone(), generation).await else {
                return false;
            };
            song
        };
        let credit = autoplay::display_credit(&song.title, &song.artist);
        let started = self.play_local_song_if_current(song, |state| {
            self.tts.music_generation() == generation
                && autoplay::opted_in(state)
                && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        })
        .await;
        if started == Some(true) {
            self.push_system_activity(
                SystemActivityKind::Media,
                format!("已按《{}》风格自动连播新歌《{credit}》。", finished.title),
                None,
                None,
            )
            .await;
            return true;
        }
        false
    }

    async fn fetch_musicdl_song_silent(
        &self,
        query: &str,
        artist: Option<String>,
        tone: PersonaTone,
        generation: u64,
    ) -> Result<ResolvedLocalSong, &'static str> {
        let query = clean_query(query)?;
        let backend = self.media_backend.clone();
        let python = tokio::task::spawn_blocking(move || backend.detect_python())
            .await
            .ok()
            .flatten()
            .ok_or("musicdl_python_missing")?;
        let allowed = |state: &SnapshotStatus| {
            self.tts.music_generation() == generation && autoplay::opted_in(state)
        };
        if !allowed(&*self.state.read().await) {
            return Err("media_cancelled");
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let backend = self.media_backend.clone();
        let cancel_worker = cancelled.clone();
        let alias = query.clone();
        let mut work = tokio::task::spawn_blocking(move || {
            let staging = crate::audio::songs::MusicdlStaging::create().map_err(|_| "musicdl_directory_failed")?;
            let track = backend.auto_fetch_musicdl(
                &python,
                &alias,
                artist.as_deref(),
                staging.path(),
                Duration::from_secs(25),
                &cancel_worker,
            )?;
            Ok::<_, &'static str>((staging, track))
        });
        let result = loop {
            tokio::select! {
                result = &mut work => break result.unwrap_or(Err("musicdl_fetch_failed")),
                _ = tokio::time::sleep(Duration::from_millis(50)) => {
                    if !allowed(&*self.state.read().await) {
                        cancelled.store(true, Ordering::Release);
                        break Err("media_cancelled");
                    }
                }
            }
        };
        let (staging, track) = result?;
        if !allowed(&*self.state.read().await) {
            return Err("media_cancelled");
        }
        let songs = self.musicdl_song_dir()?;
        let tts = self.tts.clone();
        let song = tokio::task::spawn_blocking(move || {
            let source = crate::audio::songs::validated_musicdl_audio(staging.path(), &track.path)
                .ok_or("musicdl_invalid_audio")?;
            if tts.music_generation() != generation {
                return Err("media_cancelled");
            }
            crate::audio::songs::import_fetched_song_with_lyric_in(
                &source,
                &songs,
                &track.title,
                &track.artist,
                &query,
                track.lyric.as_deref(),
                &tone,
            )
                .map(|mut song| {
                    song.artist = track.artist.clone();
                    song
                })
                .map_err(|_| "musicdl_sync_failed")
        })
        .await
        .map_err(|_| "musicdl_sync_failed")??;
        if !allowed(&*self.state.read().await) {
            return Err("media_cancelled");
        }
        Ok(song)
    }

    /// Auto-continue after a track reached its natural end, never after stop, pause, PvP or a manual switch.
    pub(super) async fn tick_music_autonext(&self) {
        let Some((generation, finished)) = self.tts.take_finished_music() else { return };
        let (tone, dirs, opted_in) = {
            let state = self.state.read().await;
            if !state.advanced_settings.media_control.enabled
                || matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
            {
                return;
            }
            (
                state.persona_config.tone.clone(),
                self.synthetic.then(|| self.synthetic_song_dirs.clone()),
                autoplay::opted_in(&state),
            )
        };
        if opted_in && self.try_radio_autonext(generation, &finished, &tone, dirs.as_deref()).await {
            return;
        }
        if self.tts.music_generation() != generation {
            return;
        }
        let id = finished.id.clone();
        let next = tokio::task::spawn_blocking(move || {
            crate::audio::songs::auto_next_local_song(dirs.as_deref(), &id, &tone)
        })
        .await
        .ok()
        .flatten();
        let Some(next) = next else { return };
        let title = autoplay::display_credit(&next.title, &next.artist);
        let started = self.play_local_song_if_current(next, |state| {
            self.tts.music_generation() == generation
                && state.advanced_settings.media_control.enabled
                && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        })
        .await;
        if started == Some(true) {
            self.push_system_activity(
                SystemActivityKind::Media,
                format!("已自动连播下一首《{title}》。"),
                None,
                None,
            )
            .await;
        }
    }

    /// Third-party mode with an idle player: start the local playlist instead of reporting no SMTC session.
    async fn start_idle_local_playlist(&self, action: MediaAction, generation: u64) -> Option<String> {
        if !matches!(action, MediaAction::Next | MediaAction::Previous | MediaAction::Play) { return None; }
        let (tone, dirs) = {
            let state = self.state.read().await;
            if !autoplay::opted_in(&state) || self.tts.music_state().is_some() { return None; }
            (
                state.persona_config.tone.clone(),
                self.synthetic.then(|| self.synthetic_song_dirs.clone()),
            )
        };
        let song = tokio::task::spawn_blocking(move || {
            crate::audio::songs::first_local_song(dirs.as_deref(), &tone)
        })
        .await
        .ok()
        .flatten()?;
        let title = autoplay::display_credit(&song.title, &song.artist);
        match self.play_local_song_if_current(song, |state| {
            self.media_request_current(generation, None)
                && autoplay::opted_in(state)
                && self.tts.music_state().is_none()
        })
        .await
        {
            Some(true) => Some(format!("已开始播放本地歌单里的《{title}》。")),
            Some(false) => Some(format!("已找到本地歌单里的《{title}》，但播放未能启动。")),
            None => None,
        }
    }

    pub(super) async fn request_musicdl_install(&self) {
        let backend = self.media_backend.clone();
        let python = tokio::task::spawn_blocking(move || backend.detect_python()).await.ok().flatten();
        let reply = if let Some(python) = python {
            let mut gate = self.agent_gate.lock().await;
            let state = self.state.read().await;
            if self.check_media_jump(&state, false).is_err() {
                "当前游戏保护或音乐设置不允许打开安装窗口。".into()
            } else {
                match gate.register_musicdl_install(&python, now_epoch_ms()) {
                    Ok(_) => "安装 musicdl 需要确认。允许后在后台安装，完成后会更新检测结果。".into(),
                    Err(_) => "还有一项操作等待确认，或 Python 入口不可用。".into(),
                }
            }
        } else { "未在可信本地 PATH 找到 python.exe，请先安装 Python 3 并加入 PATH，再重试。".into() };
        self.publish_agent_state().await;
        self.start_agent_ticks();
        self.push_system_activity(SystemActivityKind::Extension, reply, None, None).await;
    }
    pub(super) async fn launch_musicdl_install(&self, expected: Option<&str>, deadline: u64, generation: u64) -> String {
        let Ok(_install) = self.musicdl_install_gate.try_lock() else {
            return "musicdl 正在安装，请等本次安装结束。".into();
        };
        let _serial = self.media_gate.lock().await;
        let backend = self.media_backend.clone();
        let python = tokio::task::spawn_blocking(move || backend.detect_python()).await.ok().flatten();
        let Some(python) = python.filter(|p| Some(p.to_string_lossy().as_ref()) == expected) else {
            return "Python 路径已变化或不可用，请重新请求安装。".into();
        };
        if self.check_media_jump(&*self.state.read().await, false).is_err() { return "游戏保护或设置已变化，未启动安装。".into(); }
        if now_epoch_ms() >= deadline || self.speech_generation.load(Ordering::SeqCst) != generation { return "审批已过期或操作已取消，未启动安装。".into(); }
        let backend = self.media_backend.clone();
        let current_generation = self.speech_generation.clone();
        drop(_serial);
        self.push_system_activity(SystemActivityKind::Extension, "正在后台安装 musicdl，完成后会刷新检测。".into(), None, None).await;
        match tokio::task::spawn_blocking(move || {
            if now_epoch_ms() >= deadline || current_generation.load(Ordering::SeqCst) != generation { return Err("media_cancelled"); }
            backend.install_musicdl(&python)
        }).await {
            Ok(Ok(())) => {
                let status = self.refresh_media().await;
                if status.musicdl_auto_available {
                    "musicdl 已安装就绪，可以开启自动找歌直放。".into()
                } else if status.musicdl_installed {
                    "已找到 musicdl 终端。当前 Python 未检测到可用于自动找歌的 musicdl。".into()
                } else {
                    "安装命令已完成，但暂未检测到 musicdl。请确认 Python 的安装位置后刷新。".into()
                }
            }
            Ok(Err("musicdl_install_timeout")) => "安装超过 120 秒，已停止。请检查网络后重试。".into(),
            Ok(Err("media_cancelled")) => "审批已过期或操作已取消，未启动安装。".into(),
            _ => "musicdl 安装失败。请检查 Python 3、pip 和网络后重试。".into(),
        }
    }
    /// Route after Agent approval/delegation and before any QA, capture, memory or cloud work.
    pub(super) async fn handle_music_utterance(&self, text: &str) -> bool {
        if self.stop_local_music_if_bare_stop(text).await { return true; }
        let request = media_intent(text);
        if matches!(request, Some(MediaRequest::Download(_) | MediaRequest::Search { artist: Some(_), .. })) {
            return self.handle_media_utterance(text).await;
        }
        // The existing local catalog also matches title substrings. Do not let a quotation
        // or a knowledge question bypass the external command's conservative grammar.
        if request.is_none() && (music_discussion(text) || crate::tools::media::is_vague_music_query(text)) {
            return false;
        }
        // Exact transport commands never rotate a generic local playlist.
        let in_pvp = matches!(self.state.read().await.game_status, GameAttachStatus::PausedForPvp { .. });
        let song = if in_pvp || matches!(request, Some(MediaRequest::Control(_))) {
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
            let title = song.title.clone();
            let intro = song.intro_line.clone();
            let started = self.play_local_song_with_ducking(song).await;
            self.push_qa_record(QaEvidenceRecord {
                id: format!("song-{}", now_epoch_ms()),
                timestamp_ms: now_epoch_ms(),
                question: text.into(),
                answer: if !started {
                    format!("未能播放《{title}》。")
                } else if intro.trim().is_empty() {
                    format!("这就放《{title}》。")
                } else {
                    intro
                },
                screenshot_thumb_path: None,
                evidence_sources: vec!["本地真唱曲库(0ms)".into(), format!("曲目:{title}")],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: Vec::new(),
                persona_tone: Some(tone),
                latency: None,
            })
            .await;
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
        self.run_conversational_media(request, text, None).await;
        self.reset_to_listening_after_media().await;
        true
    }
    pub(super) async fn reset_to_listening_after_media(&self) {
        let mut state = self.state.write().await;
        if matches!(state.voice_phase, VoicePhase::Speaking | VoicePhase::PreparingSpeech) {
            return;
        }
        state.voice_phase = if state.running { VoicePhase::Listening } else { VoicePhase::Idle };
        let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
            phase: state.voice_phase.clone(), mic_level: state.mic_level,
        });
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
        drop(state);
        let backend = self.media_backend.clone();
        let status = tokio::task::spawn_blocking(move || {
            let mut status = backend.snapshot().unwrap_or_default();
            status.detected_players = backend.detect_players();
            status.musicdl_installed = backend.detect_musicdl().is_some();
            status.musicdl_auto_available = backend.detect_python().is_some_and(|python| backend.musicdl_module_present(&python));
            status
        })
        .await
        .unwrap_or_default();
        let mut status = status;
        status.musicdl_download_dir = (if self.synthetic {
            self.synthetic_song_dirs.first().cloned()
        } else {
            crate::audio::songs::writable_song_dir_path()
        })
        .map(|d| {
            crate::audio::songs::musicdl_download_dir_in(&d)
                .to_string_lossy()
                .into_owned()
        });
        self.publish_media_status(status.clone()).await;
        status
    }
    pub(super) async fn run_media_request(&self, request: MediaRequest, question: &str) {
        self.run_media_proposal_fenced(request, question, None, false).await;
    }

    pub(super) async fn run_conversational_media(&self, request: MediaRequest, question: &str, fence: Option<&fc::FcFence>) {
        let show_chat = matches!(request, MediaRequest::Search { .. } | MediaRequest::Control(_) | MediaRequest::Download(_));
        self.run_media_proposal_fenced(request, question, fence, show_chat).await;
    }

    async fn run_media_proposal_fenced(&self, mut request: MediaRequest, question: &str, fence: Option<&fc::FcFence>, show_chat: bool) {
        let generation = fence.map_or_else(|| self.speech_generation.load(Ordering::SeqCst), |f| f.generation);
        let (chat, auto, search_revision, external_fence) = {
            let mut state = self.state.write().await;
            if fence.is_some_and(|f| !self.fc_state_valid(&state, f))
                || self.speech_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if request == MediaRequest::Control(MediaAction::Stop) && self.stop_local_music() {
                request = MediaRequest::StoppedLocalMusic;
            }
            let auto = autoplay::opted_in(&state);
            let chat = show_chat.then(|| {
                let progress = match &request {
                    MediaRequest::Search { query, .. } if auto => clean_query(query).ok()
                        .map(|query| format!("正在帮你找《{query}》，稍等几秒…")),
                    _ => None,
                };
                self.begin_media_chat(&mut state, question, progress)
            });
            let search_revision = matches!(request, MediaRequest::Search { .. }).then(|| {
                let revision = self.music_search_revision.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
                self.active_music_search.store(revision, Ordering::SeqCst);
                revision
            });
            let external_fence = (search_revision.is_some() && !auto)
                .then(|| fence.cloned())
                .flatten();
            (chat, auto, search_revision, external_fence)
        };

        if let Some(revision) = search_revision {
            if !self.synthetic && auto {
                let runtime = self.clone();
                let question = question.to_owned();
                tokio::spawn(async move {
                    runtime.run_media_search(request, &question, generation, revision, None, chat).await;
                });
            } else {
                self.run_media_search(request, question, generation, revision, external_fence.as_ref(), chat).await;
            }
            return;
        }
        let answer = self.run_media_serial(request, question, generation, fence, None).await;
        self.finish_media_chat(chat, answer).await;
    }

    fn begin_media_chat(&self, state: &mut SnapshotStatus, question: &str, progress: Option<String>) -> MediaChat {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let pending = progress.is_some();
        let record = QaEvidenceRecord {
            id: format!("media-chat-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            timestamp_ms: now_epoch_ms(),
            question: question.to_owned(),
            answer: progress.unwrap_or_default(),
            screenshot_thumb_path: None,
            evidence_sources: vec![],
            first_token_ms: 0,
            refused: false,
            failure: None,
            news_references: vec![],
            persona_tone: Some(state.persona_config.tone.clone()),
            latency: None,
        };
        if pending {
            self.insert_media_chat(state, record.clone());
        }
        MediaChat { record, conversation_revision: state.conversation_revision, pending }
    }

    fn insert_media_chat(&self, state: &mut SnapshotStatus, record: QaEvidenceRecord) {
        state.recent_qa.insert(0, record.clone());
        state.recent_qa.truncate(20);
        let _ = self.events_tx.send(CoreEvent::MediaChatUpdated(record));
    }

    async fn finish_media_chat(&self, chat: Option<MediaChat>, answer: Option<String>) {
        let Some(mut chat) = chat else { return };
        let mut state = self.state.write().await;
        if state.conversation_revision != chat.conversation_revision {
            return;
        }
        if chat.pending {
            if let Some(existing) = state.recent_qa.iter_mut().find(|record| record.id == chat.record.id) {
                existing.answer = answer.unwrap_or_else(|| "已取消点歌。".to_owned());
                let _ = self.events_tx.send(CoreEvent::MediaChatUpdated(existing.clone()));
            }
        } else if let Some(answer) = answer {
            chat.record.answer = answer;
            self.insert_media_chat(&mut state, chat.record);
        }
    }

    async fn run_media_search(
        &self, request: MediaRequest, question: &str, generation: u64, revision: u64,
        external_fence: Option<&fc::FcFence>, chat: Option<MediaChat>,
    ) {
        let _search = MusicSearchGuard { active: &self.active_music_search, revision };
        let MediaRequest::Search { query, artist, refetch, .. } = &request else { return };
        let answer = match self.try_music_search(query, artist.as_deref(), *refetch, generation, revision).await {
            Ok(autoplay::MusicSearchOutcome::PlaybackReceipt(answer)) => {
                self.push_system_activity(SystemActivityKind::Media, answer.clone(), None, None).await;
                Some(answer)
            }
            Ok(autoplay::MusicSearchOutcome::Fallback(cause)) => {
                self.run_media_serial(request, question, generation, external_fence, Some(revision)).await
                    .map(|answer| match cause {
                        Some(cause) => format!("{cause}。{answer}"),
                        None => answer,
                    })
            }
            Err(code) if code != "media_cancelled" && self.music_search_revision.load(Ordering::SeqCst) == revision => {
                let answer = error_reply(code).to_owned();
                self.push_system_activity(SystemActivityKind::Media, answer.clone(), None, None).await;
                Some(answer)
            }
            Err(_) => None,
        };
        self.finish_media_chat(chat, answer).await;
    }

    fn media_request_current(&self, generation: u64, search_revision: Option<u64>) -> bool {
        search_revision.map_or_else(
            || self.speech_generation.load(Ordering::SeqCst) == generation,
            |revision| self.music_search_revision.load(Ordering::SeqCst) == revision,
        )
    }

    async fn run_media_serial(
        &self, request: MediaRequest, question: &str, generation: u64, fence: Option<&fc::FcFence>, search_revision: Option<u64>,
    ) -> Option<String> {
        let _serial = self.media_gate.lock().await;
        if let Some(fence) = fence { if !self.fc_fence_valid(fence).await { return None; } }
        if !self.media_request_current(generation, search_revision) { return None; }
        let result = self.execute_media_request(&request, generation, fence, search_revision).await;
        if matches!(result, Err("media_cancelled")) { return None; }
        if !self.media_request_current(generation, search_revision) { return None; }
        // Passive refresh publishes status only, including unavailable/disabled states.
        if matches!(request, MediaRequest::Refresh) { return None; }
        let answer = result.unwrap_or_else(|code| error_reply(code).to_string());
        let kind = if matches!(request, MediaRequest::Download(_) | MediaRequest::ApprovedDownload(_) | MediaRequest::CancelledDownload | MediaRequest::Sync | MediaRequest::Plugin(_)) { SystemActivityKind::Extension } else { SystemActivityKind::Media };
        self.push_system_activity(kind, answer.lines().next().unwrap_or_default().chars().take(180).collect(), Some(format!("{question}\n{answer}")), None).await;
        let owner = if matches!(request, MediaRequest::Download(_)) {
            self.agent_gate
                .lock()
                .await
                .pending()
                .filter(|p| p.kind.as_deref() == Some("musicdl"))
                .map(|p| p.task_id)
        } else {
            None
        };
        let mut notices = self.media_notices.lock().unwrap();
        notices.push_back((answer.chars().take(180).collect(), owner));
        while notices.len() > 8 {
            notices.pop_front();
        }
        drop(notices);
        if !self.synthetic {
            self.start_agent_ticks();
        }
        Some(answer)
    }
    async fn execute_media_request(&self, request: &MediaRequest, generation: u64, fence: Option<&fc::FcFence>, search_revision: Option<u64>) -> Result<String, &'static str> {
        if matches!(request, MediaRequest::StoppedLocalMusic) {
            return Ok("已停止内置音乐并取消找歌。".into());
        }
        if !self.state.read().await.advanced_settings.media_control.enabled {
            self.publish_media_status(MediaStatus::default()).await;
            return Err("media_disabled");
        }
        match request {
            MediaRequest::StoppedLocalMusic => unreachable!("handled before checking external media settings"),
            MediaRequest::Search { query, artist, platform, .. } => {
                // Reject before detection, and recheck after detection, immediately before dispatch.
                let query = clean_query(query)?;
                let search_query = artist.as_ref().map_or_else(|| query.clone(), |artist| format!("{query} {artist}"));
                {
                    let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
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
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                if !self.media_request_current(generation, search_revision) { return Err("media_cancelled"); }
                let config = &state.advanced_settings.media_control;
                if !config.enabled {
                    return Err("media_disabled");
                }
                if !config.allow_deeplink_in_game && state.game_status != GameAttachStatus::NoGame {
                    return Err("media_game_protected");
                }
                let fallback = search_uri(
                    &search_query,
                    platform.unwrap_or(config.preferred_player),
                    &players,
                )?;
                drop(state);
                let id = if fallback.starts_with("orpheus://search?q=") {
                    // The lookup has no dispatch authority: a late blocking WinHTTP result
                    // is discarded after the budget, and only this task can open a URI.
                    let backend = self.media_backend.clone();
                    let query = search_query;
                    tokio::time::timeout(
                        Duration::from_millis(2500),
                        tokio::task::spawn_blocking(move || {
                            backend.resolve_netease_song_id(&query)
                        }),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .filter(|id| crate::tools::media::valid_song_id(id))
                } else {
                    None
                };
                let uri = id
                    .as_ref()
                    .map(|id| format!("orpheus://song/{id}/?autoplay=1"))
                    .unwrap_or_else(|| fallback.clone());
                let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                self.check_media_jump(&state, false)?;
                if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) { return Err("media_game_protected"); }
                let backend = self.media_backend.clone();
                let current_generation = self.speech_generation.clone();
                let current_search = self.music_search_revision.clone();
                // Hold the state read guard through dispatch: attaching a game or disabling media
                // cannot slip between the final check and the OS call.
                let direct = id.is_some();
                let result = tokio::task::spawn_blocking(move || {
                    let cancelled = || search_revision.map_or_else(
                        || current_generation.load(Ordering::SeqCst) != generation,
                        |revision| current_search.load(Ordering::SeqCst) != revision,
                    );
                    if cancelled() { return Err("media_cancelled"); }
                    if backend.open_uri(&uri).is_ok() {
                        Ok(direct)
                    } else if direct {
                        if cancelled() { return Err("media_cancelled"); }
                        backend.open_uri(&fallback).map(|()| false)
                    } else {
                        Err("media_open_failed")
                    }
                })
                .await
                .map_err(|_| "media_open_failed")?;
                drop(state);
                let direct = result?;
                self.refresh_media().await;
                Ok(if direct {
                    format!(
                        "已直达「{query}」的网易云歌曲页并请求播放；是否实际出声请以客户端为准。"
                    )
                } else {
                    format!("已打开「{query}」的搜索页，请在播放器中选择播放。")
                })
            }
            MediaRequest::Download(query) => {
                let query = crate::tools::media::clean_download_query(query)?;
                {
                    let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                    self.check_media_jump(&state, true)?;
                }
                let backend = self.media_backend.clone();
                if tokio::task::spawn_blocking(move || backend.detect_musicdl())
                    .await
                    .ok()
                    .flatten()
                    .is_none()
                {
                    return Err("musicdl_not_installed");
                }
                // Same pending slot as external Agents; neither can replace another L1 request.
                {
                    let mut gate = self.agent_gate.lock().await;
                    let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                    self.check_media_jump(&state, true)?;
                    gate.register_musicdl(query.clone(), now_epoch_ms())?;
                }
                self.publish_agent_state().await;
                if !self.synthetic {
                    self.start_agent_ticks();
                }
                Ok(format!(
                    "将用第三方开源扩展（用户自备）下载「{query}」。确认后打开本机 musicdl 终端，由你自行选曲；仅使用有权内容。确认执行，还是取消？"
                ))
            }
            MediaRequest::ApprovedDownload(query) => {
                let query = crate::tools::media::clean_download_query(query)?;
                {
                    let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                    self.check_media_jump(&state, true)?;
                }
                let backend = self.media_backend.clone();
                let exe = tokio::task::spawn_blocking(move || backend.detect_musicdl())
                    .await
                    .ok()
                    .flatten()
                    .ok_or("musicdl_not_installed")?;
                let songs = self.musicdl_song_dir()?;
                let dir = crate::audio::songs::musicdl_download_dir_in(&songs);
                let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                self.check_media_jump(&state, true)?;
                let backend = self.media_backend.clone();
                let result = tokio::task::spawn_blocking(move || {
                    if std::fs::symlink_metadata(&songs)
                        .is_ok_and(|m| crate::tools::media::is_reparse(&m))
                    {
                        return Err("musicdl_directory_failed");
                    }
                    if std::fs::symlink_metadata(&dir)
                        .is_ok_and(|m| crate::tools::media::is_reparse(&m))
                    {
                        return Err("musicdl_directory_failed");
                    }
                    std::fs::create_dir_all(&dir).map_err(|_| "musicdl_directory_failed")?;
                    backend.launch_musicdl(&exe, &query, &dir)
                })
                .await
                .map_err(|_| "musicdl_launch_failed")?;
                drop(state);
                result?;
                Ok("已打开本机 musicdl 交互终端，请自行选择有权使用的曲目；完成后点击扫描导入。实际下载位置仍须核对。".into())
            }
            MediaRequest::CancelledDownload => Ok("已取消扩展下载，没有启动终端。".into()),
            MediaRequest::Sync => {
                let dir = self.musicdl_song_dir()?;
                let tone = self.state.read().await.persona_config.tone.clone();
                tokio::task::spawn_blocking(move || {
                    crate::audio::songs::sync_downloaded_songs_in(&dir, &tone)
                })
                .await
                .map_err(|_| "musicdl_sync_failed")?
                .map(|r| r.to_string())
                .map_err(|_| "musicdl_sync_failed")
            }
            MediaRequest::Plugin(id) => {
                let url =
                    crate::tools::media::recommended_plugin_url(id).ok_or("plugin_unknown")?;
                let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                self.check_media_jump(&state, false)?;
                let backend = self.media_backend.clone();
                tokio::task::spawn_blocking(move || backend.open_uri(url))
                    .await
                    .map_err(|_| "media_open_failed")??;
                drop(state);
                Ok("已打开独立项目的上游入口，请自行查看协议；仅使用有权内容。".into())
            }
            MediaRequest::Control(action) => {
                if let Some(answer) = self.control_local_music(*action, generation).await? {
                    return Ok(answer);
                }
                if let Some(answer) = self.start_idle_local_playlist(*action, generation).await {
                    return Ok(answer);
                }
                if *action != MediaAction::NowPlaying {
                    let state = self.state.read().await;
                if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return Err("media_cancelled"); }
                    if !state.advanced_settings.media_control.enabled {
                        return Err("media_disabled");
                    }
                    let backend = self.media_backend.clone();
                    let action = *action;
                    let current_generation = self.speech_generation.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        if current_generation.load(Ordering::SeqCst) != generation { return Err("media_cancelled"); }
                        backend.control(action)
                    }).await;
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
                        MediaAction::Stop => "已发送停止播放。",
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
    async fn control_local_music(&self, action: MediaAction, generation: u64) -> Result<Option<String>, &'static str> {
        let state = self.state.read().await;
        let Some(track) = self.tts.music_state() else { return Ok(None) };
        if !self.media_request_current(generation, None) { return Err("media_cancelled"); }
        if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
            return Err("media_game_protected");
        }
        let owner = self.tts.music_generation();
        match action {
            MediaAction::NowPlaying => {
                let title = autoplay::display_credit(&track.title, &track.artist);
                let phase = if track.paused { "已暂停" } else { "正在播放" };
                Ok(Some(format!("{phase}《{title}》。")))
            }
            MediaAction::Pause => Ok(self.tts.pause_music().then(|| "已暂停内置音乐。".into())),
            MediaAction::Play => Ok(self.tts.resume_music().then(|| "已继续播放内置音乐。".into())),
            MediaAction::TogglePlayPause => {
                if track.paused {
                    Ok(self.tts.resume_music().then(|| "已继续播放内置音乐。".into()))
                } else {
                    Ok(self.tts.pause_music().then(|| "已暂停内置音乐。".into()))
                }
            }
            MediaAction::Stop => {
                self.stop_local_music();
                Ok(Some("已停止内置音乐。".into()))
            }
            MediaAction::Next | MediaAction::Previous => {
                let tone = state.persona_config.tone.clone();
                let dirs = self.synthetic.then(|| self.synthetic_song_dirs.clone());
                drop(state);
                let next = tokio::task::spawn_blocking(move || {
                    crate::audio::songs::adjacent_local_song(
                        dirs.as_deref(), &track.id, action == MediaAction::Previous, &tone,
                    )
                }).await.ok().flatten();
                let Some(next) = next else { return Ok(Some("本地歌单没有可切换的曲目。".into())) };
                let title = autoplay::display_credit(&next.title, &next.artist);
                match self.play_local_song_if_current(next, |state| {
                    if self.tts.music_generation() != owner || !self.media_request_current(generation, None)
                        || !state.advanced_settings.media_control.enabled { return false; }
                    self.music_search_revision.fetch_add(1, Ordering::SeqCst);
                    self.active_music_search.store(0, Ordering::SeqCst);
                    true
                }).await {
                    Some(true) => Ok(Some(format!("已切到《{title}》。"))),
                    Some(false) => Ok(Some(format!("未能播放《{title}》。"))),
                    None => Err("media_cancelled"),
                }
            }
        }
    }

    fn musicdl_song_dir(&self) -> Result<std::path::PathBuf, &'static str> {
        if self.synthetic {
            self.synthetic_song_dirs
                .first()
                .cloned()
                .ok_or("musicdl_directory_failed")
        } else {
            crate::audio::songs::writable_song_dir().map_err(|_| "musicdl_directory_failed")
        }
    }
    fn check_media_jump(&self, state: &SnapshotStatus, bridge: bool) -> Result<(), &'static str> {
        let config = &state.advanced_settings.media_control;
        if !config.enabled {
            return Err("media_disabled");
        }
        if bridge && !config.musicdl_bridge_enabled {
            return Err("musicdl_bridge_disabled");
        }
        if !config.allow_deeplink_in_game && state.game_status != GameAttachStatus::NoGame {
            return Err("media_game_protected");
        }
        Ok(())
    }
    pub(super) async fn tick_media_notices(&self) {
        let gate = self.agent_gate.lock().await;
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
        let text = {
            let mut notices = self.media_notices.lock().unwrap();
            loop {
                match notices.pop_front() {
                    Some((text, owner))
                        if owner.as_ref().is_none_or(|id| {
                            gate.pending().is_some_and(|p| {
                                p.task_id == *id && now_epoch_ms() < p.expires_at_ms
                            })
                        }) =>
                    {
                        break Some(text);
                    }
                    Some(_) => continue,
                    None => break None,
                }
            }
        };
        drop(gate);
        let Some(text) = text else {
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
