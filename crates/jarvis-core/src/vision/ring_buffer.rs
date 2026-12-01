//! Pure in-memory circular keyframe buffer; never writes frames to disk.

use std::collections::VecDeque;
use std::sync::Arc;

use super::{GrayThumb, detail_changed, frame_changed};

pub(crate) const MAX_KEYFRAMES: usize = 6;
pub(crate) const MAX_AGE_MS: u64 = 15_000;
pub(crate) const MIN_KEYFRAME_INTERVAL_MS: u64 = 1_000;

#[derive(Clone, Debug)]
pub(crate) struct BufferedKeyframe {
    pub captured_at_ms: u64,
    pub target: (u32, bool),
    pub thumb: GrayThumb,
    pub png: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    pub hdr: bool,
}

#[derive(Default)]
pub(crate) struct FrameRingBuffer {
    frames: VecDeque<BufferedKeyframe>,
    latest_thumb: Option<(GrayThumb, u64, (u32, bool))>,
    generation: u64,
}

impl FrameRingBuffer {
    pub(crate) fn clear(&mut self) {
        self.frames.clear();
        self.latest_thumb = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn prune(&mut self, now_ms: u64) {
        while let Some(front) = self.frames.front() {
            if now_ms.saturating_sub(front.captured_at_ms) > MAX_AGE_MS {
                self.frames.pop_front();
            } else {
                break;
            }
        }
        if self
            .latest_thumb
            .as_ref()
            .is_some_and(|(_, at, _)| now_ms.saturating_sub(*at) > MAX_AGE_MS)
        {
            self.latest_thumb = None;
        }
    }

    pub(crate) fn should_encode_keyframe(
        &self,
        target: (u32, bool),
        thumb: &GrayThumb,
        now_ms: u64,
    ) -> bool {
        let Some(last) = self.frames.back().filter(|frame| frame.target == target) else {
            return true;
        };
        if now_ms.saturating_sub(last.captured_at_ms) < MIN_KEYFRAME_INTERVAL_MS {
            return false;
        }
        frame_changed(&last.thumb, thumb) == Some(true)
            || detail_changed(&last.thumb, thumb) == Some(true)
    }

    pub(crate) fn begin_sample(
        &mut self,
        target: (u32, bool),
        thumb: GrayThumb,
        now_ms: u64,
    ) -> Option<u64> {
        if self
            .latest_thumb
            .as_ref()
            .is_some_and(|(_, _, prev_target)| *prev_target != target)
            || self
                .frames
                .back()
                .is_some_and(|frame| frame.target != target)
        {
            self.clear();
        } else {
            self.prune(now_ms);
        }
        let encode = self.should_encode_keyframe(target, &thumb, now_ms);
        self.latest_thumb = Some((thumb, now_ms, target));
        encode.then_some(self.generation)
    }

    pub(crate) fn commit_keyframe(
        &mut self,
        expected_generation: u64,
        keyframe: BufferedKeyframe,
    ) -> bool {
        if self.generation != expected_generation {
            return false;
        }
        if self
            .frames
            .back()
            .is_some_and(|frame| frame.target != keyframe.target)
        {
            return false;
        }
        self.prune(keyframe.captured_at_ms);
        self.push_frame(keyframe);
        true
    }

    #[cfg(test)]
    pub(crate) fn observe_sample<F>(
        &mut self,
        target: (u32, bool),
        thumb: GrayThumb,
        now_ms: u64,
        encode: F,
    ) -> bool
    where
        F: FnOnce() -> Option<(Arc<[u8]>, u32, u32, bool)>,
    {
        let Some(expected_gen) = self.begin_sample(target, thumb.clone(), now_ms) else {
            return false;
        };
        let Some((png, width, height, hdr)) = encode() else {
            return false;
        };
        self.commit_keyframe(
            expected_gen,
            BufferedKeyframe {
                captured_at_ms: now_ms,
                target,
                thumb,
                png,
                width,
                height,
                hdr,
            },
        )
    }

    pub(crate) fn ingest_keyframe(&mut self, keyframe: BufferedKeyframe) {
        if self
            .latest_thumb
            .as_ref()
            .is_some_and(|(_, _, prev_target)| *prev_target != keyframe.target)
            || self
                .frames
                .back()
                .is_some_and(|frame| frame.target != keyframe.target)
        {
            self.clear();
        } else {
            self.prune(keyframe.captured_at_ms);
        }
        self.latest_thumb = Some((
            keyframe.thumb.clone(),
            keyframe.captured_at_ms,
            keyframe.target,
        ));
        self.push_frame(keyframe);
    }

    fn push_frame(&mut self, keyframe: BufferedKeyframe) {
        self.frames.push_back(keyframe);
        while self.frames.len() > MAX_KEYFRAMES {
            self.frames.pop_front();
        }
    }

    pub(crate) fn latest_thumb(
        &self,
        target: (u32, bool),
        now_ms: u64,
        max_age_ms: u64,
    ) -> Option<GrayThumb> {
        let cap = max_age_ms.min(MAX_AGE_MS);
        self.latest_thumb.as_ref().and_then(|(thumb, at, t)| {
            (*t == target && now_ms.saturating_sub(*at) <= cap).then(|| thumb.clone())
        })
    }

    pub(crate) fn fresh_keyframe(
        &self,
        target: (u32, bool),
        now_ms: u64,
        max_age_ms: u64,
    ) -> Option<BufferedKeyframe> {
        let cap = max_age_ms.min(MAX_AGE_MS);
        self.frames
            .iter()
            .rev()
            .find(|frame| {
                frame.target == target && now_ms.saturating_sub(frame.captured_at_ms) <= cap
            })
            .cloned()
    }

    pub(crate) fn reusable_keyframe(
        &self,
        target: (u32, bool),
        now_ms: u64,
        keyframe_max_age_ms: u64,
        thumb_max_age_ms: u64,
    ) -> Option<BufferedKeyframe> {
        let kf = self.fresh_keyframe(target, now_ms, keyframe_max_age_ms)?;
        let latest = self.latest_thumb(target, now_ms, thumb_max_age_ms)?;
        (frame_changed(&kf.thumb, &latest) == Some(false)
            && detail_changed(&kf.thumb, &latest) == Some(false))
        .then_some(kf)
    }

    #[allow(dead_code)]
    pub(crate) fn recent_keyframes(
        &self,
        target: (u32, bool),
        now_ms: u64,
        max_count: usize,
        max_age_ms: u64,
    ) -> Vec<BufferedKeyframe> {
        if max_count == 0 {
            return Vec::new();
        }
        let cap = max_age_ms.min(MAX_AGE_MS);
        let mut valid: Vec<BufferedKeyframe> = self
            .frames
            .iter()
            .filter(|frame| {
                frame.target == target && now_ms.saturating_sub(frame.captured_at_ms) <= cap
            })
            .cloned()
            .collect();
        if valid.len() > max_count {
            valid.drain(..valid.len() - max_count);
        }
        valid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumb(val: u8) -> GrayThumb {
        GrayThumb(vec![val; 160 * 90])
    }

    fn dummy_png(tag: u8) -> (Arc<[u8]>, u32, u32, bool) {
        (Arc::from([0x89, b'P', b'N', b'G', tag]), 1280, 720, false)
    }

    #[test]
    fn static_frames_skip_reencoding_and_changes_respect_1000ms_interval() {
        let mut buf = FrameRingBuffer::default();
        let target = (101, false);
        let mut encodes = 0usize;

        assert!(buf.observe_sample(target, thumb(20), 1_000, || {
            encodes += 1;
            Some(dummy_png(1))
        }));
        assert_eq!(encodes, 1);

        // Unchanged screen at +1500ms -> zero PNG encoding
        assert!(!buf.observe_sample(target, thumb(20), 2_500, || {
            encodes += 1;
            Some(dummy_png(2))
        }));
        assert_eq!(encodes, 1);
        assert_eq!(buf.latest_thumb(target, 2_600, 600), Some(thumb(20)));
        assert!(buf.reusable_keyframe(target, 2_100, 1_200, 600).is_some());

        // Changed frame within 1000ms of first keyframe -> updates latest_thumb, throttles encode,
        // and blocks stale keyframe reuse.
        assert!(!buf.observe_sample(target, thumb(80), 1_600, || {
            encodes += 1;
            Some(dummy_png(3))
        }));
        assert_eq!(encodes, 1);
        assert!(buf.reusable_keyframe(target, 1_800, 1_200, 600).is_none());

        // Changed frame >= 1000ms since last keyframe -> encodes new keyframe
        assert!(buf.observe_sample(target, thumb(90), 2_000, || {
            encodes += 1;
            Some(dummy_png(4))
        }));
        assert_eq!(encodes, 2);
        assert_eq!(buf.fresh_keyframe(target, 2_200, 1_200).unwrap().png.as_ref(), &[0x89, b'P', b'N', b'G', 4]);
    }

    #[test]
    fn enforces_capacity_cap_expiry_chronological_recent_order_and_clear() {
        let mut buf = FrameRingBuffer::default();
        let target = (202, false);
        for i in 0..8u8 {
            let ts = 1_000 + (i as u64) * 1_100;
            assert!(buf.observe_sample(target, thumb(10 + i * 25), ts, || Some(dummy_png(i))));
        }

        // Capacity capped at 6 -> frames 2..=7 survive in chronological order
        let all = buf.recent_keyframes(target, 9_000, 10, 15_000);
        assert_eq!(all.len(), 6);
        let tags: Vec<u8> = all.iter().map(|f| f.png[4]).collect();
        assert_eq!(tags, vec![2, 3, 4, 5, 6, 7]);

        let last3 = buf.recent_keyframes(target, 9_000, 3, 15_000);
        let tail_tags: Vec<u8> = last3.iter().map(|f| f.png[4]).collect();
        assert_eq!(tail_tags, vec![5, 6, 7]);

        // Expiry at > 15s (frame 2 at 3_200ms expires when now=18_201ms)
        let after_expiry = buf.recent_keyframes(target, 18_201, 10, 15_000);
        assert_eq!(after_expiry.len(), 5);
        assert_eq!(after_expiry[0].png[4], 3);

        // Target switch clears old target frames
        assert!(buf.observe_sample((303, true), thumb(50), 19_000, || Some(dummy_png(9))));
        assert!(buf.recent_keyframes(target, 19_000, 10, 15_000).is_empty());
        assert_eq!(buf.recent_keyframes((303, true), 19_000, 10, 15_000).len(), 1);

        // In-flight commit invalidated by clear()
        let pending_gen = buf.begin_sample((303, true), thumb(120), 20_500).unwrap();
        buf.clear();
        assert!(buf.latest_thumb((303, true), 20_500, 15_000).is_none());
        assert!(!buf.commit_keyframe(
            pending_gen,
            BufferedKeyframe {
                captured_at_ms: 20_500,
                target: (303, true),
                thumb: thumb(120),
                png: Arc::from([1u8, 2]),
                width: 100,
                height: 100,
                hdr: false,
            }
        ));
        assert!(buf.recent_keyframes((303, true), 20_500, 10, 15_000).is_empty());
    }
}
