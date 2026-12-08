use super::*;
use crate::audio::songs::{MusicdlStaging, import_fetched_song_in, validated_musicdl_audio};

pub(super) enum MusicSearchOutcome {
    PlaybackReceipt(String),
    Fallback(Option<&'static str>),
}

fn display_credit(title: &str, artist: &str) -> String {
    if artist.trim().is_empty() { title.into() } else { format!("{title} - {artist}") }
}

fn enabled(state: &SnapshotStatus) -> bool {
    let config = &state.advanced_settings.media_control;
    config.enabled && config.musicdl_bridge_enabled && config.musicdl_auto_play
}

pub(super) fn opted_in(state: &SnapshotStatus) -> bool {
    enabled(state) && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
}

impl JarvisRuntime {
    pub(super) async fn try_music_search(
        &self, query: &str, artist: Option<&str>, refetch: bool, generation: u64, revision: u64, fence: Option<&fc::FcFence>,
    ) -> Result<MusicSearchOutcome, &'static str> {
        let query = clean_query(query)?;
        let artist = artist.map(crate::tools::media::clean_music_artist).transpose()?;
        let (tone, game, search_online) = {
            let state = self.state.read().await;
            self.validate_music_search(&state, generation, revision, fence)?;
            if !state.advanced_settings.media_control.enabled { return Err("media_disabled"); }
            if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
                return Err("media_game_protected");
            }
            let game = match &state.game_status {
                GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
                _ => None,
            };
            (state.persona_config.tone.clone(), game, opted_in(&state))
        };

        // Respect an explicit performer and skip every local cache on a refetch.
        let synthetic = self.synthetic;
        let dirs = self.synthetic_song_dirs.clone();
        let local_query = format!("放一首{query}");
        let local_title = query.clone();
        let local_artist = artist.clone();
        let local_tone = tone.clone();
        let local = if refetch { None } else {
            tokio::task::spawn_blocking(move || {
                if let Some(artist) = local_artist.as_deref() {
                    return if synthetic {
                        crate::audio::songs::match_song_with_artist_in_dirs(&dirs, &local_title, artist, &local_tone)
                    } else {
                        crate::audio::songs::match_song_with_artist(&local_title, artist, &local_tone)
                    };
                }
                let song = if synthetic {
                    crate::audio::songs::match_song_in_dirs(
                        &dirs, &local_query, &local_tone, game.as_deref(),
                        &std::sync::atomic::AtomicUsize::new(0), &std::sync::Mutex::new(HashMap::new()),
                        Instant::now(),
                    )
                } else {
                    match_song_request_for_game(&local_query, &local_tone, game.as_deref())
                };
                song.map(|song| (song, String::new()))
            }).await.ok().flatten()
        };
        if let Some((song, performer)) = local {
            {
                let state = self.state.read().await;
                self.validate_music_search(&state, generation, revision, fence)?;
                if !state.advanced_settings.media_control.enabled
                    || matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
                    return Err("media_cancelled");
                }
            }
            let title = display_credit(&song.title, &performer);
            return self.play_search_song(song, generation, revision, fence, false, format!("已开始播放本地歌单里的《{title}》。")).await;
        }
        if !search_online { return Ok(MusicSearchOutcome::Fallback(None)); }

        let result = self.fetch_musicdl_song(&query, artist, tone, generation, revision, fence).await;
        match result {
            Ok((song, performer)) => {
                let title = display_credit(&song.title, &performer);
                self.play_search_song(song, generation, revision, fence, true, format!(
                    "已找到并开始播放《{title}》，已加入本地歌单（按 F9 可随时停止）。"
                )).await
            }
            Err("media_cancelled") => Err("media_cancelled"),
            Err(code) => {
                let state = self.state.read().await;
                self.validate_music_search(&state, generation, revision, fence)?;
                if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
                    return Err("media_cancelled");
                }
                let protected = !state.advanced_settings.media_control.allow_deeplink_in_game
                    && state.game_status != GameAttachStatus::NoGame;
                drop(state);
                let cause = match code {
                    "musicdl_python_missing" => "没找到可用的 Python",
                    "musicdl_package_missing" => "这个 Python 还没安装 musicdl",
                    "musicdl_no_track" => "没有找到可用的 MP3、WAV、FLAC 或 OGG",
                    "musicdl_fetch_timeout" => "自动找歌超时",
                    "musicdl_invalid_audio" => "下载文件未通过音频检查",
                    "musicdl_sync_failed" => "下载曲目未能加入本地歌单",
                    _ => "自动找歌失败",
                };
                let next = if protected { "游戏中暂不切出。" } else { "接下来尝试正版通道。" };
                self.push_system_activity(SystemActivityKind::Media, format!("{cause}，{next}"), None, None).await;
                Ok(MusicSearchOutcome::Fallback(Some(cause)))
            }
        }
    }

    fn validate_music_search(
        &self, state: &SnapshotStatus, generation: u64, revision: u64, fence: Option<&fc::FcFence>,
    ) -> Result<(), &'static str> {
        if self.speech_generation.load(Ordering::SeqCst) != generation
            || self.music_search_revision.load(Ordering::SeqCst) != revision
            || fence.is_some_and(|f| !self.fc_state_valid(state, f)) {
            return Err("media_cancelled");
        }
        Ok(())
    }

    async fn fetch_musicdl_song(
        &self, query: &str, artist: Option<String>, tone: PersonaTone, generation: u64, revision: u64, fence: Option<&fc::FcFence>,
    ) -> Result<(ResolvedLocalSong, String), &'static str> {
        let query = crate::tools::media::clean_download_query(query)?;
        let backend = self.media_backend.clone();
        let python = tokio::task::spawn_blocking(move || backend.detect_python()).await
            .ok().flatten().ok_or("musicdl_python_missing")?;
        let scope = {
            let state = self.state.read().await;
            self.validate_music_search(&state, generation, revision, fence)?;
            if !opted_in(&state) {
                return Err("media_cancelled");
            }
            state.conversation_revision
        };
        let line = format!("正在帮你找《{query}》，稍等几秒。");
        self.push_system_activity(SystemActivityKind::Media, line.clone(), None, None).await;

        let cancelled = Arc::new(AtomicBool::new(false));
        let notice_done = Arc::new(AtomicBool::new(false));
        if !self.synthetic {
            let runtime = self.clone();
            let done = notice_done.clone();
            tokio::spawn(async move { runtime.speak_music_search_notice(line, generation, done).await; });
        }
        let backend = self.media_backend.clone();
        let cancel_worker = cancelled.clone();
        let alias = query.clone();
        let mut work = tokio::task::spawn_blocking(move || {
            let staging = MusicdlStaging::create().map_err(|_| "musicdl_directory_failed")?;
            let track = backend.auto_fetch_musicdl(
                &python, &alias, artist.as_deref(), staging.path(), Duration::from_secs(25), &cancel_worker,
            )?;
            Ok::<_, &'static str>((staging, track))
        });
        let allowed = |state: &SnapshotStatus| {
            self.validate_music_search(state, generation, revision, fence).is_ok()
                && state.conversation_revision == scope && opted_in(state)
        };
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
        notice_done.store(true, Ordering::Release);
        let (staging, track) = result?;
        if !allowed(&*self.state.read().await) { return Err("media_cancelled"); }
        let songs = self.musicdl_song_dir()?;
        let search = self.music_search_revision.clone();
        let speech = self.speech_generation.clone();
        let song = tokio::task::spawn_blocking(move || {
            let source = validated_musicdl_audio(staging.path(), &track.path).ok_or("musicdl_invalid_audio")?;
            if speech.load(Ordering::SeqCst) != generation || search.load(Ordering::SeqCst) != revision {
                return Err("media_cancelled");
            }
            import_fetched_song_in(&source, &songs, &track.title, &track.artist, &query, &tone)
                .map(|song| (song, track.artist))
                .map_err(|_| "musicdl_sync_failed")
        }).await.map_err(|_| "musicdl_sync_failed")??;
        if !allowed(&*self.state.read().await) { return Err("media_cancelled"); }
        Ok(song)
    }

    async fn play_search_song(
        &self, song: ResolvedLocalSong, generation: u64, revision: u64, fence: Option<&fc::FcFence>,
        fetched: bool, mut receipt: String,
    ) -> Result<MusicSearchOutcome, &'static str> {
        let allowed = |state: &SnapshotStatus| {
            self.validate_music_search(state, generation, revision, fence).is_ok()
                && state.advanced_settings.media_control.enabled
                && (!fetched || opted_in(state))
                && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        };
        if self.synthetic {
            if !allowed(&*self.state.read().await) { return Err("media_cancelled"); }
            return Ok(MusicSearchOutcome::PlaybackReceipt(receipt));
        }
        let title = song.title.clone();
        match self.play_local_song_if_current(song, generation, allowed).await {
            None => return Err("media_cancelled"),
            Some(true) => {}
            Some(false) => receipt = format!("已找到本地歌单里的《{title}》，但播放未能启动。"),
        }
        Ok(MusicSearchOutcome::PlaybackReceipt(receipt))
    }

    async fn speak_music_search_notice(&self, text: String, generation: u64, done: Arc<AtomicBool>) {
        // Start only once the initiating dialogue has yielded the voice channel. Do not
        // advance its epoch for our own notice, so the fetch still shares F9 cancellation.
        let ready = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if done.load(Ordering::Acquire) || self.speech_generation.load(Ordering::SeqCst) != generation { return false; }
                if voice_ready(&*self.state.read().await, self.qa_in_flight.load(Ordering::Acquire),
                    self.mic_flags.recording.load(Ordering::Acquire)) { return true; }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.unwrap_or(false);
        if ready { self.play_search_notice_text(&text, generation, &done).await; }
    }
}
