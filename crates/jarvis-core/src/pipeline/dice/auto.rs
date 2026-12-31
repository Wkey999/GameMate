use super::*;
#[cfg(test)]
use crate::vision::dice_hud::read;
use crate::vision::dice_hud::{Rules, Scene};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AutoStatus {
    pub enabled: bool,
    pub message: String,
    pub voice_error: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub cue: String,
    #[serde(default)]
    pub voice_source: String,
}
impl AutoStatus {
    pub(in crate::pipeline) fn from_preference(enabled: bool) -> Self {
        Self {
            enabled,
            message: if enabled {
                "等待开启伴随"
            } else {
                "已暂停"
            }
            .into(),
            ..Default::default()
        }
    }
}
#[derive(Clone, Debug, Default)]
pub(super) struct AutoVoiceOverride {
    pub mode: Option<String>,
    pub disabled: Option<bool>,
    pub full_stop: Option<bool>,
    pub settle: Option<bool>,
}
#[derive(Default)]
pub(crate) struct Control {
    generation: AtomicU64,
    playback: AtomicU64,
    request: AtomicU64,
    voice_override: std::sync::Mutex<Option<AutoVoiceOverride>>,
    #[cfg(test)]
    feed: OnceLock<replay::Feed>,
}
impl Control {
    pub(super) fn set_voice_override(&self, ov: Option<AutoVoiceOverride>) {
        if let Ok(mut guard) = self.voice_override.lock() {
            *guard = ov;
        }
    }
    pub(super) fn snapshot_voice_override(&self) -> Option<AutoVoiceOverride> {
        self.voice_override.lock().ok().and_then(|g| g.clone())
    }
}
fn preferred_voice_source(s: &SnapshotStatus, synthetic: bool) -> &'static str {
    if !synthetic
        && s.effective_voice_key_ready
        && !matches!(
            s.advanced_settings.api.tts_provider.as_str(),
            "" | "local-sapi" | "local-sherpa"
        )
    {
        "companion"
    } else {
        "sapi"
    }
}
#[derive(Default)]
struct Tracker {
    previous: Option<Scene>,
    announced: String,
    rolls: u8,
    absent: u8,
    misses: u8,
}
#[derive(Debug)]
enum Action {
    Speak(String),
    Cancel,
    Wait,
}
fn agreed(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    a.filter(|_| a == b)
}
impl Tracker {
    #[cfg(test)]
    fn accept(&mut self, scene: Scene, elapsed: Duration) -> Action {
        self.accept_with_override(scene, elapsed, None)
    }
    fn accept_with_override(
        &mut self,
        scene: Scene,
        elapsed: Duration,
        voice_override: Option<&AutoVoiceOverride>,
    ) -> Action {
        if elapsed > Duration::from_millis(200) {
            self.previous = None;
            return Action::Cancel;
        }
        self.step_with_override(scene, voice_override)
    }
    #[cfg(test)]
    fn step(&mut self, scene: Scene) -> Action {
        self.step_with_override(scene, None)
    }
    fn step_with_override(
        &mut self,
        scene: Scene,
        voice_override: Option<&AutoVoiceOverride>,
    ) -> Action {
        let prev = self.previous.replace(scene.clone());
        self.absent = if scene == Scene::Away {
            self.absent.saturating_add(1)
        } else {
            0
        };
        self.rolls = if scene == Scene::Rolling {
            self.rolls.saturating_add(1)
        } else {
            0
        };
        self.misses = if scene == Scene::Unclear {
            self.misses.saturating_add(1)
        } else {
            0
        };
        if self.rolls >= 2 || self.absent >= 60 {
            self.announced.clear()
        }
        match scene {
            Scene::Ready(f, b, e, o, rules) => {
                if self.announced == f {
                    return Action::Wait;
                }
                let Some(
                    Scene::Ready(last, bank, enemy, own, old_rules)
                    | Scene::Tentative(last, bank, enemy, own, old_rules),
                ) = prev
                else {
                    return Action::Cancel;
                };
                if f != last || rules != old_rules {
                    return Action::Cancel;
                }
                self.announced = f.clone();
                let mut board = Board {
                    faces: f,
                    bank: agreed(b, bank),
                    enemy: agreed(e, enemy),
                    own: agreed(o, own),
                    mode: match rules {
                        Rules::Ladder => "ladder",
                        Rules::Pairs => "pairs",
                        Rules::Unknown => "unknown",
                    }
                    .into(),
                    ..Default::default()
                };
                if let Some(ov) = voice_override {
                    if let Some(ref m) = ov.mode {
                        board.mode = m.clone();
                    }
                    if let Some(dis) = ov.disabled {
                        board.disabled = dis;
                    }
                    if let Some(fs) = ov.full_stop {
                        board.full_stop = Some(fs);
                    }
                    if let Some(st) = ov.settle {
                        board.settle = st;
                    }
                }
                Action::Speak(advice(&board))
            }
            // A cursor can cover one diamond for a single sample. Never count
            // that sample as confirmation or a new roll. Require another clear
            // read of the identical ordered slots before speaking.
            Scene::Unclear if self.misses == 1 => {
                if matches!(prev, Some(Scene::Ready(..))) {
                    self.previous = prev
                }
                Action::Wait
            }
            Scene::Selected => Action::Wait,
            _ => Action::Cancel,
        }
    }
}

fn advice(b: &Board) -> String {
    strategy::auto_advice(b)
}

// The player needs the slots before the next roll. Keep the basis and
// punctuation on the panel, but avoid SAPI pauses between every slot.
fn spoken(line: &str) -> String {
    let text = ["按基础分，", "按顺子表，", "按对子表，", "徽记已禁，"]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
        .unwrap_or(line);
    // Keep conditions intact. The panel retains the full ordinal spelling.
    text.replace('、', "")
        .replace("选第", "选")
        .replace("选最后", "选后")
        .replace("颗，", "")
        .replace("全选，", "全选")
        .replace("能结算就停", "能停则停")
        .replace("能停就收", "能停则停")
        .replace("第一颗若可计分就选", "可计分选一")
}

impl JarvisRuntime {
    pub(in crate::pipeline) fn cancel_auto_dice(&self) {
        let id = self.dice_auto.playback.swap(0, Ordering::SeqCst);
        if id != 0 {
            let _ = self.tts.stop_generation(id);
        }
    }
    pub(in crate::pipeline) fn reset_auto_dice(&self, s: &mut SnapshotStatus) {
        self.dice_auto.generation.fetch_add(1, Ordering::SeqCst);
        self.cancel_auto_dice();
        self.dice_auto.set_voice_override(None);
        let mut status = s.dice_auto.clone();
        status.active = false;
        status.cue.clear();
        status.message = if !status.enabled {
            "已暂停"
        } else if !s.running {
            "等待开启伴随"
        } else {
            "等待我方选骰"
        }
        .into();
        self.set_auto_status(s, status);
    }
    async fn dice_reply_current(&self, key: (u64, u64, u32), id: u64) -> bool {
        let s = self.state.read().await;
        key.0 == self.dice_auto.generation.load(Ordering::SeqCst)
            && key.1 == self.vault_epoch.load(Ordering::SeqCst)
            && id == self.dice_auto.playback.load(Ordering::SeqCst)
            && id == self.tts.playback_generation()
            && self.allowed_dice(&s, key.2)
    }
    fn set_auto_status(&self, s: &mut SnapshotStatus, next: AutoStatus) {
        if s.dice_auto != next {
            s.dice_auto = next.clone();
            let _ = self.events_tx.send(CoreEvent::DiceAutoChanged(next));
        }
    }
    pub(in crate::pipeline) async fn toggle_auto_dice(&self, enabled: bool) -> SnapshotStatus {
        let request = self
            .dice_auto
            .request
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let source = {
            let s = self.state.read().await;
            preferred_voice_source(&s, self.synthetic)
        };
        let voice_error = if enabled && source == "sapi" {
            let probe = self.tts.dice_sapi(
                self.tts.playback_generation(),
                String::new(),
                #[cfg(test)]
                None,
            );
            tokio::task::spawn_blocking(move || {
                probe.recv_timeout(Duration::from_millis(800)).is_err()
            })
            .await
            .unwrap_or(true)
        } else {
            false
        };
        let mut s = self.state.write().await;
        if request != self.dice_auto.request.load(Ordering::SeqCst) {
            return s.clone();
        }
        self.dice_auto.generation.fetch_add(1, Ordering::SeqCst);
        self.cancel_auto_dice();
        if enabled {
            self.stop_dice_voice();
            self.clear_frame_buffer();
        } else {
            self.dice_auto.set_voice_override(None);
        }
        s.persona_config.auto_wuwa_dice_enabled = enabled;
        let write_failed = !self.synthetic
            && save_config(&s.audio_config, &s.persona_config, &s.advanced_settings).is_err();
        let source = preferred_voice_source(&s, self.synthetic);
        let message = if enabled && !s.running {
            "等待开启伴随"
        } else if enabled {
            "已随鸣潮自动待机，切回游戏进对局即播报"
        } else {
            "已暂停"
        };
        self.set_auto_status(
            &mut s,
            AutoStatus {
                enabled,
                message: if write_failed {
                    format!("{message} · 偏好保存失败，仅本次有效")
                } else {
                    message.into()
                },
                voice_error,
                active: false,
                cue: String::new(),
                voice_source: source.into(),
            },
        );
        s.clone()
    }
    fn dice_foreground(&self, pid: u32) -> bool {
        #[cfg(test)]
        if let Some(feed) = self.dice_auto.feed.get() {
            return pid == 1 && feed.focus.load(Ordering::SeqCst);
        }
        pbz::foreground(pid)
    }
    fn allowed_dice(&self, s: &SnapshotStatus, pid: u32) -> bool {
        s.running
            && s.dice_auto.enabled
            && wuwa(s)
            && self.dice_foreground(pid)
            && self
                .attached_pid
                .try_read()
                .is_ok_and(|id| *id == Some(pid))
            && self.game_event_allowed(s, chrono::Local::now().naive_local())
            && matches!(
                s.voice_phase,
                VoicePhase::Listening | VoicePhase::Idle | VoicePhase::Interrupted
            )
            && s.pending_tool_approval.is_none()
    }
    pub(in crate::pipeline) fn spawn_auto_dice(&self) {
        let rt = self.clone();
        tokio::spawn(async move {
            let mut tracker = Tracker::default();
            let mut owner = None;
            let mut task: Option<tokio::task::JoinHandle<Scene>> = None;
            let mut started = Instant::now();
            let mut next = started;
            let mut pending = None::<std::sync::mpsc::Receiver<Instant>>;
            let mut tick = tokio::time::interval(Duration::from_millis(40));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let enabled = {
                    let s = rt.state.read().await;
                    s.running && s.dice_auto.enabled
                };
                if !enabled {
                    owner = None;
                    if let Some(old) = task.take() {
                        old.abort()
                    }
                    pending = None;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                let pid = rt.attached_pid.read().await.unwrap_or_default();
                let key = (
                    rt.dice_auto.generation.load(Ordering::SeqCst),
                    rt.vault_epoch.load(Ordering::SeqCst),
                    pid,
                );
                let mut s = rt.state.write().await;
                if key.0 != rt.dice_auto.generation.load(Ordering::SeqCst) || !s.dice_auto.enabled {
                    continue;
                }
                let allowed = rt.allowed_dice(&s, pid);
                if owner != Some(key) || !allowed {
                    rt.cancel_auto_dice();
                    pending = None;
                    if let Some(old) = task.take() {
                        old.abort()
                    }
                    if owner != Some(key) || !rt.dice_foreground(pid) || !wuwa(&s) {
                        tracker = Tracker::default();
                    } else {
                        tracker.previous = None
                    }
                    if owner != Some(key) && allowed {
                        let mut clean = s.dice_auto.clone();
                        clean.active = false;
                        clean.cue.clear();
                        clean.message = "等待我方选骰".into();
                        rt.set_auto_status(&mut s, clean);
                    }
                    owner = Some(key);
                    if !allowed {
                        let source = preferred_voice_source(&s, rt.synthetic);
                        let message = if !s.running {
                            "等待开启伴随"
                        } else if !wuwa(&s) || !rt.dice_foreground(pid) {
                            "已随鸣潮自动待机，切回游戏进对局即播报"
                        } else {
                            "静音、通话或语音占用中，已暂停识别"
                        };
                        let status = AutoStatus {
                            message: message.into(),
                            active: false,
                            cue: String::new(),
                            voice_source: source.into(),
                            ..s.dice_auto.clone()
                        };
                        rt.set_auto_status(&mut s, status);
                        continue;
                    }
                }
                if let Some(rx) = &pending {
                    match rx.try_recv() {
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        r => {
                            pending = None;
                            let status = AutoStatus {
                                voice_error: r.is_err(),
                                ..s.dice_auto.clone()
                            };
                            rt.set_auto_status(&mut s, status);
                        }
                    }
                }
                if task.as_ref().is_some_and(|t| t.is_finished()) {
                    let result = task.take().unwrap().await.unwrap_or(Scene::Unclear);
                    let age = started.elapsed();
                    let source = preferred_voice_source(&s, rt.synthetic);
                    let mut message = match &result {
                        Scene::Away => "等待方块对决 · 仅在我方选骰时播报",
                        Scene::Rolling => "等待我方选骰",
                        Scene::Selected => "已勾选 · 等待下一投",
                        Scene::Unclear if tracker.misses >= 5 => {
                            "点数未看清，正在重试 · 请保持棋盘无遮挡"
                        }
                        Scene::Unclear | Scene::Tentative(..) | Scene::Ready(..) => "正在核对本手",
                    }
                    .to_string();
                    let voice_ov = rt.dice_auto.snapshot_voice_override();
                    let mut next_active = !matches!(&result, Scene::Away);
                    let mut next_cue = String::new();
                    match tracker.accept_with_override(result, age, voice_ov.as_ref()) {
                        Action::Cancel => {
                            rt.cancel_auto_dice();
                            pending = None;
                            if tracker.absent >= 60 {
                                rt.dice_auto.set_voice_override(None);
                            }
                        }
                        Action::Wait => {
                            if matches!(&tracker.previous, Some(Scene::Ready(f,..)) if *f==tracker.announced)
                                && !s.dice_auto.message.starts_with(&tracker.announced)
                            {
                                let status = AutoStatus {
                                    message: format!("{} · 本手已提示", tracker.announced),
                                    active: true,
                                    voice_source: source.into(),
                                    ..s.dice_auto.clone()
                                };
                                rt.set_auto_status(&mut s, status);
                            }
                            if matches!(tracker.previous, Some(Scene::Selected)) {
                                let status = AutoStatus {
                                    message,
                                    active: true,
                                    cue: String::new(),
                                    voice_source: source.into(),
                                    ..s.dice_auto.clone()
                                };
                                rt.set_auto_status(&mut s, status);
                            }
                            continue;
                        }
                        Action::Speak(line) => {
                            if key.0 != rt.dice_auto.generation.load(Ordering::SeqCst)
                                || !rt.allowed_dice(&s, pid)
                                || key.1 != rt.vault_epoch.load(Ordering::SeqCst)
                            {
                                continue;
                            }
                            rt.cancel_auto_dice();
                            let spoken_cue = spoken(&line);
                            let use_test_sink = {
                                #[cfg(test)]
                                {
                                    rt.dice_auto.feed.get().is_some()
                                }
                                #[cfg(not(test))]
                                {
                                    false
                                }
                            };
                            if let Some(id) = rt.tts.claim_playback(rt.tts.playback_generation()) {
                                rt.dice_auto.playback.store(id, Ordering::SeqCst);
                                if source == "companion" && !use_test_sink {
                                    let (tx, rx) = std::sync::mpsc::channel();
                                    let rt_speak = rt.clone();
                                    let cue_clone = spoken_cue.clone();
                                    tokio::spawn(async move {
                                        if !rt_speak.dice_reply_current(key, id).await {
                                            return;
                                        }
                                        let req =
                                            rt_speak.build_tts_request(&cue_clone, true).await;
                                        if !rt_speak.dice_reply_current(key, id).await {
                                            return;
                                        }
                                        let prepared = tokio::task::spawn_blocking(move || {
                                            crate::audio::tts::prepare_tts_audio(&req, id)
                                        })
                                        .await
                                        .ok();
                                        if !rt_speak.dice_reply_current(key, id).await {
                                            if let Some(prep) = prepared
                                                && !prep.persistent
                                                && let Some(path) = prep.path
                                            {
                                                let _ = std::fs::remove_file(path);
                                            }
                                            return;
                                        }
                                        if let Some(prep) = prepared
                                            && prep.path.is_some()
                                        {
                                            let tts = rt_speak.tts.clone();
                                            let _ = tx.send(Instant::now());
                                            let _ = tokio::task::spawn_blocking(move || {
                                                let _ = tts.play_prepared_audio(prep, Some(id));
                                            })
                                            .await;
                                        } else {
                                            // Offline or provider failure: seamlessly fall back to local Mandarin SAPI.
                                            let sapi_rx = rt_speak.tts.dice_sapi(
                                                id,
                                                cue_clone,
                                                #[cfg(test)]
                                                None,
                                            );
                                            if let Ok(started_at) =
                                                tokio::task::spawn_blocking(move || {
                                                    sapi_rx.recv_timeout(Duration::from_secs(3))
                                                })
                                                .await
                                                .unwrap_or(Err(
                                                    std::sync::mpsc::RecvTimeoutError::Disconnected,
                                                ))
                                            {
                                                let _ = tx.send(started_at);
                                            }
                                        }
                                    });
                                    pending = Some(rx);
                                } else {
                                    pending = Some(
                                        rt.tts.dice_sapi(
                                            id,
                                            spoken_cue.clone(),
                                            #[cfg(test)]
                                            rt.dice_auto
                                                .feed
                                                .get()
                                                .map(|f| f.dir.join(format!("live-{id}.wav"))),
                                        ),
                                    );
                                }
                            }
                            if pending.is_none() {
                                tracker.announced.clear();
                                continue;
                            }
                            next_active = true;
                            next_cue = line.clone();
                            message = format!("{} · {line}", tracker.announced);
                        }
                    }
                    let status = AutoStatus {
                        message,
                        active: next_active,
                        cue: next_cue,
                        voice_source: source.into(),
                        ..s.dice_auto.clone()
                    };
                    rt.set_auto_status(&mut s, status);
                }
                drop(s);
                if task.is_none() && Instant::now() >= next {
                    started = Instant::now();
                    next = started + Duration::from_millis(200);
                    let worker = rt.clone();
                    task = Some(tokio::task::spawn_blocking(move || {
                        #[cfg(windows)]
                        if worker.dice_auto.generation.load(Ordering::SeqCst) == key.0
                            && worker.vault_epoch.load(Ordering::SeqCst) == key.1
                            && worker.dice_foreground(pid)
                            && worker
                                .state
                                .try_read()
                                .is_ok_and(|s| worker.allowed_dice(&s, pid))
                        {
                            #[cfg(test)]
                            if let Some(feed) = worker.dice_auto.feed.get() {
                                return feed.capture();
                            }
                            return crate::vision::auto_dice_scene(pid);
                        }
                        Scene::Away
                    }));
                }
            }
        });
    }
}

#[cfg(test)]
#[path = "replay.rs"]
mod replay;
