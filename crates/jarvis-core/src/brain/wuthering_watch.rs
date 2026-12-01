//! Consent and local visual debounce; no timers or network work hidden in this state.
use super::Review;
use crate::vision::{GrayThumb, detail_changed};

pub(crate) const INVITATION: &str =
    "要不要开启连续看号模式？开了之后你切下一件声骸我就自动帮你报分。";
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Off,
    Prompted {
        asked_at: u64,
    },
    Active,
}
#[derive(Default)]
pub(crate) struct WatchState {
    pub mode: Mode,
    pub declined: bool,
    pub epoch: u64,
    pub count: usize,
    pub last_capture_thumb: Option<GrayThumb>,
    pub target: Option<(u32, bool)>,
    pub last_success: Option<u64>,
    candidate: Option<(GrayThumb, u64)>,
    last_observed: Option<GrayThumb>,
    last_change: u64,
    last_dialog: u64,
    unfocused_since: Option<u64>,
    pub last_auto: Option<u64>,
    last_fingerprint: Option<String>,
    pub last_attempt: Option<(Review, bool, u64)>,
}
impl WatchState {
    pub fn off(&mut self) {
        self.mode = Mode::Off;
        self.epoch = self.epoch.wrapping_add(1);
        self.candidate = None;
        self.target = None;
    }
    pub fn manual_success(
        &mut self,
        thumb: Option<GrayThumb>,
        fingerprint: Option<String>,
        now: u64,
    ) -> bool {
        if self.mode == Mode::Active {
            // Only a confirmed captured frame may replace the listening baseline.
            // Panel/overview results clear the candidate without inventing an Echo fingerprint.
            if let Some(thumb) = thumb {
                self.accept(thumb, fingerprint, now);
            }
        } else {
            self.last_capture_thumb = thumb;
        }
        self.last_success = Some(now);
        if self.mode == Mode::Off && !self.declined {
            self.mode = Mode::Prompted { asked_at: now };
            true
        } else {
            false
        }
    }
    pub fn recent(&self, now: u64) -> bool {
        self.last_success
            .is_some_and(|at| now.saturating_sub(at) <= 180_000)
    }
    pub fn dialog(&mut self, now: u64) {
        self.last_dialog = now;
        self.epoch = self.epoch.wrapping_add(1); // fences every earlier automatic request
    }
    pub fn command(&mut self, question: &str, in_game: bool, now: u64) -> Option<String> {
        self.expire(now);
        let q = question
            .trim()
            .trim_matches(|c: char| c.is_whitespace() || "，。！？,.!?".contains(c));
        if !in_game {
            self.off();
            return None;
        }
        if self.mode == Mode::Active
            && [
                "退出看号",
                "关闭看号",
                "结束看号",
                "停止看号",
                "看完了",
                "不看了",
            ]
            .contains(&q)
        {
            let count = self.count;
            self.off();
            self.declined = true;
            return Some(format!("连续看号已关闭，本轮记了{count}件。"));
        }
        let prompted = matches!(self.mode, Mode::Prompted { .. });
        if prompted && ["不用", "算了", "不开", "先不用", "不要"].contains(&q) {
            self.off();
            self.declined = true;
            return Some("好，继续按你提问来看。".into());
        }
        let explicit = [
            "开始看号",
            "开启看号",
            "进入看号",
            "进入看号模式",
            "连看声骸",
            "连续看号",
        ]
        .contains(&q);
        let yes = [
            "好", "好的", "要", "开", "开吧", "开启", "进", "进入", "接入", "可以", "行", "嗯",
        ]
        .contains(&q);
        if explicit || (prompted && yes) {
            self.mode = Mode::Active;
            self.epoch = self.epoch.wrapping_add(1);
            self.count = 0;
            self.last_change = now;
            self.last_dialog = now;
            self.unfocused_since = None;
            self.last_capture_thumb = None;
            self.last_observed = None;
            self.candidate = None;
            self.last_auto = None;
            self.last_fingerprint = None;
            return Some("连续看号已开启，切到下一件后我会报分。".into());
        }
        None
    }
    pub fn expire(&mut self, now: u64) {
        if matches!(self.mode, Mode::Prompted { asked_at } if now.saturating_sub(asked_at) > 90_000)
        {
            self.off();
            self.declined = true;
        }
    }
    pub fn tick(&mut self, in_game: bool, focused: bool, now: u64) {
        self.expire(now);
        if !in_game {
            self.off();
            return;
        }
        if self.mode != Mode::Active {
            return;
        }
        if focused {
            self.unfocused_since = None;
        } else {
            self.candidate = None;
            let since = *self.unfocused_since.get_or_insert(now);
            if now.saturating_sub(since) > 30_000 {
                self.off();
                return;
            }
        }
        if now.saturating_sub(self.last_change.max(self.last_dialog)) > 180_000 {
            self.off();
        }
    }
    pub fn baseline(&mut self, thumb: Option<GrayThumb>, now: u64) {
        self.last_observed = thumb.clone();
        self.last_capture_thumb = thumb;
        self.candidate = None;
        self.last_change = now;
    }
    pub fn observe(&mut self, thumb: Option<GrayThumb>, now: u64) {
        let Some(thumb) = thumb else {
            self.candidate = None;
            self.last_observed = None;
            return;
        };
        if self
            .last_observed
            .as_ref()
            .is_none_or(|old| detail_changed(old, &thumb) != Some(false))
        {
            self.last_change = now;
        }
        self.last_observed = Some(thumb.clone());
        let Some(baseline) = &self.last_capture_thumb else {
            self.baseline(Some(thumb), now);
            return;
        };
        if detail_changed(baseline, &thumb) != Some(true) {
            self.candidate = None;
            return;
        }
        if self
            .candidate
            .as_ref()
            .is_none_or(|(old, _)| detail_changed(old, &thumb) != Some(false))
        {
            self.candidate = Some((thumb, now));
        }
    }
    pub fn ready(&self, now: u64) -> Option<GrayThumb> {
        (self.mode == Mode::Active
            && self.unfocused_since.is_none()
            && self
                .last_auto
                .is_none_or(|at| now.saturating_sub(at) >= 2_500))
        .then(|| {
            self.candidate
                .as_ref()
                .filter(|(_, at)| now.saturating_sub(*at) >= 750)
                .map(|(thumb, _)| thumb.clone())
        })
        .flatten()
    }
    pub fn accept(&mut self, thumb: GrayThumb, fingerprint: Option<String>, now: u64) -> bool {
        self.baseline(Some(thumb), now);
        let Some(fingerprint) = fingerprint else {
            return false;
        };
        if self.last_fingerprint.as_ref() == Some(&fingerprint) {
            return false;
        }
        self.last_fingerprint = Some(fingerprint);
        self.count += 1;
        true
    }
    pub fn record_attempt(&mut self, review: Review, recognized: bool, now: u64) {
        self.last_attempt = Some((review, recognized, now));
    }
    pub fn clear_attempt(&mut self) {
        self.last_attempt = None;
    }
    pub fn recent_attempt(&self, now: u64) -> Option<(Review, bool)> {
        self.last_attempt
            .filter(|(_, _, at)| now.saturating_sub(*at) <= 90_000)
            .map(|(review, recognized, _)| (review, recognized))
    }
    pub fn recent_failed_attempt(&self, now: u64) -> Option<Review> {
        self.last_attempt
            .filter(|(_, recognized, at)| !recognized && now.saturating_sub(*at) <= 60_000)
            .map(|(review, _, _)| review)
    }
    pub fn should_retry_review(&self, q: &str, now: u64) -> Option<Review> {
        if retry_review(q) {
            return Some(
                self.recent_attempt(now)
                    .map_or(Review::Echo, |(review, _)| review),
            );
        }
        self.recent_failed_attempt(now)
            .filter(|_| retry_after_failure(q))
    }
}

pub(crate) fn strong_switch(q: &str) -> bool {
    if ["换了手机", "换了一个工作", "下一个周末"]
        .iter()
        .any(|cue| q.contains(cue))
    {
        return false;
    }
    let cues = [
        "换了一个",
        "换件了",
        "换一件",
        "换了个",
        "换了",
        "下一个",
        "另一个",
        "再看",
        "这个呢",
        "新的",
        "看下一个",
        "看看下一个",
        "看另一个",
        "再看一个",
    ];
    if q.contains("声骸") && cues.iter().any(|cue| q.contains(cue)) {
        return true;
    }
    q.split(['，', ',', '。', '！', '？', '!', '?', '；', ';'])
        .any(|clause| {
            let mut clause = clause.trim();
            loop {
                if cues.contains(&clause) {
                    return true;
                }
                let Some(prefix) = [
                    "没有啊",
                    "不是啊",
                    "没有",
                    "不是",
                    "刚刚",
                    "刚才",
                    "已经",
                    "现在",
                    "这次",
                    "我",
                    "又",
                    "那",
                ]
                .iter()
                .find(|prefix| clause.starts_with(**prefix)) else {
                    break;
                };
                clause = clause.strip_prefix(prefix).unwrap_or(clause).trim();
            }
            false
        })
}
pub(crate) fn weak_review(q: &str) -> bool {
    let q = q.trim().trim_end_matches(['？', '。', '?', '！', '!']);
    [
        "看看",
        "看一下",
        "看下",
        "你看",
        "如何",
        "行不行",
        "还行",
        "还行吗",
        "顶级",
        "顶级吗",
    ]
    .contains(&q)
        || (["这个", "这件", "它"].iter().any(|cue| q.contains(cue))
            && ["为什么", "更强", "分析", "如何", "行不行", "还行"]
                .iter()
                .any(|cue| q.contains(cue)))
}

pub(crate) fn retry_review(q: &str) -> bool {
    const RETRY_CUES: &[&str] = &[
        "再看一眼",
        "再看一下",
        "再看下",
        "再看一遍",
        "再读一遍",
        "再读一下",
        "再读下",
        "再读一眼",
        "重新看",
        "重新看一下",
        "重新看下",
        "重新看一眼",
        "重新看一遍",
        "重新读",
        "重新读一遍",
        "重新读一下",
        "重新读下",
        "重看",
        "重看一遍",
        "重看一下",
        "重看一眼",
        "重读",
        "重读一遍",
        "重读一下",
        "再瞅一眼",
        "再瞅一下",
        "再瞅下",
        "看看现在",
        "看一下现在",
        "看下现在",
    ];
    const RETRY_TARGETS: &[&str] = &[
        "这页",
        "这一页",
        "这个",
        "这件",
        "面板",
        "属性",
        "数值",
        "整体数值",
        "屏幕",
        "画面",
        "图",
        "声骸",
        "这件声骸",
        "这个声骸",
        "更多属性",
    ];
    const RETRY_PREFIXES: &[&str] = &[
        "我切好了",
        "切好了",
        "麻烦你",
        "你帮我",
        "没读到",
        "没看清",
        "帮我",
        "给我",
        "麻烦",
        "请你",
        "再你",
        "那你",
        "现在",
        "刚才",
        "刚刚",
        "还是",
        "不行",
        "不对",
        "错了",
        "请",
        "你",
        "那",
        "先",
        "快",
        "赶紧",
    ];
    q.split(['，', ',', '。', '！', '？', '!', '?', '；', ';'])
        .any(|clause| {
            let mut clause = clause.trim();
            while let Some(stripped) =
                ['呢', '吧', '呀', '啊', '嘛', '哦', '呗', '哈', '啦']
                    .iter()
                    .find_map(|p| clause.strip_suffix(*p))
            {
                clause = stripped.trim();
            }
            loop {
                if RETRY_CUES.iter().any(|cue| {
                    clause.strip_prefix(cue).is_some_and(|rest| {
                        let r = rest
                            .trim()
                            .trim_end_matches(['呢', '吧', '呀', '啊', '嘛', '哦', '呗']);
                        r.is_empty() || RETRY_TARGETS.contains(&r)
                    })
                }) {
                    return true;
                }
                if clause.starts_with("再重") {
                    clause = &clause["再".len()..];
                    continue;
                }
                if let Some(prefix) = RETRY_PREFIXES.iter().find(|prefix| clause.starts_with(**prefix)) {
                    clause = clause.strip_prefix(prefix).unwrap_or(clause).trim();
                    continue;
                }
                break;
            }
            false
        })
}

pub(crate) fn retry_after_failure(q: &str) -> bool {
    let mut clause = q
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || "，,。！？!?；;".contains(c));
    if clause.is_empty() || clause.chars().count() > 14 {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "帮我看一下",
        "帮我看下",
        "帮我看",
        "你看看",
        "看一下",
        "看看",
        "看下",
        "你看",
        "读一下",
        "那",
        "看",
        "读",
    ];
    while let Some(prefix) = PREFIXES.iter().find(|prefix| clause.starts_with(**prefix)) {
        clause = clause.strip_prefix(prefix).unwrap_or(clause).trim();
    }
    if matches!(clause, "现在呢" | "现在吗") {
        return true;
    }
    let body = clause.trim_end_matches(['呢', '吗', '呀', '啊', '吧']);
    matches!(
        body,
        "这个"
            | "这页"
            | "这一页"
            | "整体数值"
            | "总数值"
            | "总面板"
            | "数值"
            | "面板数值"
            | "属性数值"
    )
}

pub(crate) fn short_visual_reference(q: &str) -> bool {
    let q = q
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || "，,。！？!?；;".contains(c));
    !q.is_empty()
        && q.chars().count() <= 10
        && matches!(
            q,
            "现在呢"
                | "那现在呢"
                | "这个"
                | "这个呢"
                | "那这个呢"
                | "这页"
                | "这页呢"
                | "那这页呢"
                | "这一页"
                | "这一页呢"
                | "看看"
                | "看一下"
                | "看下"
                | "你看"
                | "帮我看"
                | "帮我看下"
                | "帮我看一下"
                | "看看这个"
                | "看看这页"
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(value: u8) -> GrayThumb {
        GrayThumb(vec![value; 160 * 90])
    }
    fn active() -> WatchState {
        let mut s = WatchState::default();
        assert!(s.command("开启看号", true, 0).is_some());
        s.baseline(Some(frame(20)), 0);
        s
    }
    #[test]
    fn explicit_consent_and_whole_short_answers_only() {
        for yes in [
            "好", "好的", "要", "开", "开吧", "开启", "进", "进入", "接入", "可以", "行", "嗯",
        ] {
            let mut s = WatchState::default();
            assert!(s.manual_success(Some(frame(20)), None, 100));
            assert!(s.command(yes, true, 200).is_some(), "{yes}");
            assert_eq!(s.mode, Mode::Active);
        }
        let mut s = WatchState::default();
        s.manual_success(None, None, 0);
        for text in [
            "好像不行",
            "可以告诉我为什么吗",
            "行不行",
            "不要开启看号",
            "今天开会",
            "好的但是先别开",
        ] {
            assert!(s.command(text, true, 50).is_none(), "{text}");
            assert!(matches!(s.mode, Mode::Prompted { .. }));
        }
        assert!(WatchState::default().command("好", true, 0).is_none());
    }
    #[test]
    fn refusal_and_expired_consent_do_not_reprompt() {
        for no in ["不用", "算了", "不开", "先不用", "不要"] {
            let mut s = WatchState::default();
            s.manual_success(None, None, 0);
            assert!(s.command(no, true, 90_000).is_some());
            assert_eq!(s.mode, Mode::Off);
            assert!(s.declined);
            assert!(!s.manual_success(None, None, 100_000));
            assert!(s.command("开始看号", true, 100_001).is_some());
        }
        let mut s = WatchState::default();
        s.manual_success(None, None, 0);
        assert!(s.command("好", true, 90_001).is_none());
        assert_eq!(s.mode, Mode::Off);
        assert!(!s.manual_success(None, None, 100_000));
        assert!(s.command("开启看号", false, 100_001).is_none());
    }
    #[test]
    fn exit_counts_and_invalidates_old_requests() {
        for exit in [
            "退出看号",
            "关闭看号",
            "结束看号",
            "停止看号",
            "看完了",
            "不看了",
        ] {
            let mut s = active();
            assert!(s.accept(frame(60), Some("first".into()), 1));
            let epoch = s.epoch;
            assert_eq!(
                s.command(exit, true, 2).unwrap(),
                "连续看号已关闭，本轮记了1件。"
            );
            assert_eq!(s.mode, Mode::Off);
            assert_ne!(s.epoch, epoch);
        }
    }
    #[test]
    fn game_exit_pvp_focus_and_idle_expire_silently() {
        let mut s = active();
        s.tick(false, false, 1);
        assert_eq!(s.mode, Mode::Off);
        let mut s = active();
        s.tick(true, false, 1);
        s.tick(true, false, 30_001);
        assert_eq!(s.mode, Mode::Active);
        s.tick(true, false, 30_002);
        assert_eq!(s.mode, Mode::Off);
        let mut s = active();
        s.tick(true, false, 1);
        s.tick(true, true, 29_000);
        s.tick(true, false, 30_000);
        assert_eq!(s.mode, Mode::Active);
        let mut s = active();
        s.dialog(100_000);
        s.tick(true, true, 180_001);
        assert_eq!(s.mode, Mode::Active);
        s.tick(true, true, 280_001);
        assert_eq!(s.mode, Mode::Off);
    }
    #[test]
    fn stability_requires_750ms_and_does_not_consume_busy_candidates() {
        let mut s = active();
        s.observe(Some(frame(60)), 100);
        assert!(s.ready(849).is_none());
        assert!(s.ready(850).is_some());
        // Busy caller simply does not reserve: the stable candidate survives.
        assert!(s.ready(1_000).is_some());
        assert!(s.ready(2_000).is_some());
        s.last_auto = Some(2_000);
        assert!(s.ready(4_499).is_none());
        assert!(s.ready(4_500).is_some());
        s.observe(Some(frame(100)), 4_501);
        assert!(s.ready(5_250).is_none());
        assert!(s.ready(5_251).is_some());
        s.observe(None, 5_252);
        assert!(s.ready(9_000).is_none());
        s.observe(Some(frame(100)), 9_001);
        assert!(s.ready(9_750).is_none());
    }
    #[test]
    fn accepting_baseline_deduplicates_and_missing_frames_are_not_unchanged() {
        let mut s = active();
        assert!(s.accept(frame(40), Some("a".into()), 1));
        assert!(!s.accept(frame(50), Some("a".into()), 2));
        assert_eq!(s.count, 1);
        assert!(!s.accept(frame(60), None, 3));
        assert_eq!(s.count, 1);
        assert!(s.accept(frame(70), Some("b".into()), 4));
        assert_eq!(s.count, 2);
        s.dialog(5);
        let epoch = s.epoch;
        s.off();
        assert_ne!(epoch, s.epoch);
        let mut s = WatchState::default();
        s.manual_success(None, None, 100);
        assert!(s.last_capture_thumb.is_none());
        assert!(s.recent(180_100));
        assert!(!s.recent(180_101));
    }
    #[test]
    fn manual_echo_sync_clears_candidate_and_deduplicates_next_automatic_read() {
        let mut s = active();
        s.observe(Some(frame(60)), 1);
        assert!(s.ready(751).is_some());
        assert!(!s.manual_success(Some(frame(60)), Some("manual-echo".into()), 800));
        assert!(s.ready(5_000).is_none());
        assert_eq!(s.last_capture_thumb, Some(frame(60)));
        assert_eq!(s.count, 1);
        s.observe(Some(frame(60)), 5_000);
        assert!(s.ready(6_000).is_none());
        // Even if a transition causes another read, the manual fingerprint suppresses its speech.
        assert!(!s.accept(frame(65), Some("manual-echo".into()), 6_001));
        assert_eq!(s.count, 1);
    }

    #[test]
    fn manual_non_echo_and_missing_frames_do_not_invent_fingerprints_or_lose_candidates() {
        let mut s = active();
        s.accept(frame(40), Some("previous-echo".into()), 1);
        s.observe(Some(frame(80)), 2);
        assert!(s.ready(752).is_some());
        s.manual_success(None, Some("unconfirmed-upload".into()), 800);
        assert_eq!(s.last_capture_thumb, Some(frame(40)));
        assert!(s.ready(1_000).is_some());
        assert_eq!(s.last_fingerprint.as_deref(), Some("previous-echo"));
        // A confirmed panel/overview establishes a new frame baseline but no Echo identity/count.
        s.manual_success(Some(frame(90)), None, 1_001);
        assert!(s.ready(3_000).is_none());
        assert_eq!(s.last_capture_thumb, Some(frame(90)));
        assert_eq!(s.last_fingerprint.as_deref(), Some("previous-echo"));
        assert_eq!(s.count, 1);
        s.off();
        s.declined = true;
        let last_fingerprint = s.last_fingerprint.clone();
        s.manual_success(Some(frame(100)), Some("not-active".into()), 4_000);
        assert_eq!(s.mode, Mode::Off);
        assert_eq!(s.last_fingerprint, last_fingerprint);
        assert_eq!(s.count, 1);
    }

    #[test]
    fn natural_switch_sentences_require_bounded_switch_clauses() {
        for q in [
            "没有啊，我换了一个。",
            "我换了一个",
            "看下一个",
            "看看下一个",
            "看另一个",
            "再看一个",
            "换件了",
            "换一件",
            "换了个",
            "刚刚我又换了一个",
            "我换了一个声骸",
            "新的",
            "这个呢",
        ] {
            assert!(strong_switch(q), "{q}");
        }
        for q in [
            "换了手机",
            "我换了一个工作",
            "下一个周末",
            "看下一个周末的安排",
            "我换了个手机",
            "再看一个电影",
            "看另一个公司",
            "我换了一件衣服",
        ] {
            assert!(!strong_switch(q), "{q}");
        }
    }

    #[test]
    fn common_words_require_exact_or_echo_reference() {
        assert!(strong_switch("换了一个"));
        assert!(strong_switch("再看这件声骸"));
        for q in [
            "换了手机",
            "我换了一个工作",
            "下一个周末去上海",
            "新的电影如何",
        ] {
            assert!(!strong_switch(q), "{q}");
        }
        assert!(weak_review("这个如何"));
        assert!(!weak_review("今天天气如何"));
    }

    #[test]
    fn retry_review_matches_colloquial_rereads_and_avoids_casual_chat() {
        for q in [
            "你再看一眼。",
            "再你再读一遍呢。",
            "再看一眼",
            "再看一下",
            "再看一遍",
            "再读一遍",
            "再读一下",
            "重新看",
            "重新读",
            "重看",
            "重读",
            "再瞅一眼",
            "看看现在",
            "帮我再看一眼",
            "重新读这页",
            "麻烦你再重新看一遍这页吧",
            "我切好了，再看一眼吧",
        ] {
            assert!(retry_review(q), "{q}");
        }
        for q in [
            "再看一眼手机",
            "重新看一下合同",
            "这本书我想重读一遍",
            "看看现在几点了",
            "我想再看一遍电影",
            "今天天气不错",
            "现在呢",
            "看看",
        ] {
            assert!(!retry_review(q), "{q}");
        }
    }

    #[test]
    fn failure_retry_memory_preserves_review_kind_within_window() {
        let mut s = WatchState::default();
        assert_eq!(s.should_retry_review("你再看一眼。", 10_000), Some(Review::Echo));
        assert_eq!(s.should_retry_review("现在呢。", 10_000), None);

        s.record_attempt(Review::Panel, false, 10_000);
        for q in ["现在呢。", "这个", "这页", "整体数值", "数值", "那现在呢"] {
            assert_eq!(s.should_retry_review(q, 70_000), Some(Review::Panel), "{q}");
        }
        assert_eq!(s.should_retry_review("现在几点了", 20_000), None);
        assert_eq!(s.should_retry_review("今天天气如何", 20_000), None);
        // 超过 60 秒失败记忆窗口后，短追问不再触发重读
        assert_eq!(s.should_retry_review("现在呢。", 70_001), None);
        // 但 90 秒内显式重读口令仍沿用上次 Review 类型
        assert_eq!(s.should_retry_review("再你再读一遍呢。", 100_000), Some(Review::Panel));
        assert_eq!(s.should_retry_review("你再看一眼。", 100_001), Some(Review::Echo));

        // WatchState::off() 不清除失败记忆，但成功后的短追问不触发失败重试
        s.record_attempt(Review::Overview, true, 120_000);
        s.off();
        assert_eq!(s.should_retry_review("现在呢。", 125_000), None);
        assert_eq!(s.should_retry_review("再读一遍", 125_000), Some(Review::Overview));
    }

    #[test]
    fn short_visual_reference_matches_only_bounded_deictic_phrases() {
        for q in ["现在呢。", "这个", "这页", "看看", "看一下", "帮我看下", "那现在呢"] {
            assert!(short_visual_reference(q), "{q}");
        }
        for q in ["现在几点", "今天天气不错", "看看新闻", "这个声骸多少分"] {
            assert!(!short_visual_reference(q), "{q}");
        }
    }
}
