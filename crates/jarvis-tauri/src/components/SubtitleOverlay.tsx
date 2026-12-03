import { listen } from '@tauri-apps/api/event';
import { useEffect, useRef, useState } from 'react';
import { getCharacterProfile } from '../data/characters';
import { useCompanionArtwork } from '../data/useCompanionArtwork';
import {
  DEFAULT_SUBTITLE_STYLE,
  dispatchCoreCommand,
  loadSubtitleStyle,
  setSubtitleOverlayVisible,
  subscribeCoreEvents,
  type SubtitleStyleConfig,
} from '../services/coreBridge';
import type { CustomCompanion, PersonaTone, QaEvidenceRecord } from '../types/protocol';

interface SubtitleDisplay {
  tagOrQuestion: string;
  answer: string;
  tone: PersonaTone;
}

const EVENT_TAG_LABELS: Record<string, string> = {
  '[主动雷达感知]': '主动感知',
  '[游戏启动]': '游戏启动',
  '[阵亡轻吐槽]': '战败吐槽',
  '[捡回卢恩]': '卢恩失而复得',
  '[Boss 击杀欢呼]': '讨伐成功',
  '[发现新赐福]': '发现新赐福',
  '[低血量预警]': '低血量提醒',
};

// Allow the CSS fade-out (220 ms) to finish before hiding the native window.
const HIDE_WINDOW_DELAY_MS = 240;

function formatSubtitleMetaLabel(question: string): string {
  const trimmed = question.trim();
  if (!trimmed) return '';
  if (EVENT_TAG_LABELS[trimmed]) {
    return EVENT_TAG_LABELS[trimmed];
  }
  return `你：${trimmed}`;
}

function stripPerformanceTags(answer: string): string {
  return answer
    .replace(/\[[^\]]{1,12}\]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

export function SubtitleOverlay() {
  const [subtitle, setSubtitle] = useState<SubtitleDisplay | null>(null);
  const [visible, setVisible] = useState(false);
  const [style, setStyle] = useState<SubtitleStyleConfig>(() => loadSubtitleStyle());
  const toneRef = useRef<PersonaTone>('tsundere_tease');
  const [custom, setCustom] = useState<CustomCompanion>();
  const artwork = useCompanionArtwork(custom?.artwork_id);
  const hideTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (visible) {
      void setSubtitleOverlayVisible(true).catch(console.warn);
      return;
    }
    const timer = window.setTimeout(() => {
      void setSubtitleOverlayVisible(false).catch(console.warn);
    }, HIDE_WINDOW_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [visible, subtitle]);

  useEffect(() => {
    document.documentElement.classList.add('gm-subtitle-mode');
    document.body.classList.add('gm-subtitle-mode');

    let active = true;
    let displayGeneration = 0;
    let unlisten: (() => void) | undefined;
    let unlistenPreview: (() => void) | undefined;
    let unlistenStyle: (() => void) | undefined;

    void dispatchCoreCommand({ cmd: 'get_snapshot_status' }).then((snap) => {
      if (active) {
        toneRef.current = snap.persona_config.tone;
        setCustom(snap.persona_config.custom_companion);
      }
    }).catch(() => {
      // Subtitle events can still use the last known tone if the snapshot is unavailable.
    });

    const displayLine = (tagOrQuestion: string, answer: string, tone: PersonaTone, durationMs: number) => {
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
      }
      setSubtitle({ tagOrQuestion, answer, tone });
      setVisible(true);
      hideTimerRef.current = window.setTimeout(() => {
        if (active) {
          setVisible(false);
        }
      }, durationMs);
    };

    const showSubtitleRecord = async (rec: QaEvidenceRecord) => {
      const cleanAnswer = stripPerformanceTags(rec.answer);
      if (!cleanAnswer) return;

      const generation = ++displayGeneration;
      let currentTone = toneRef.current;
      try {
        const snap = await dispatchCoreCommand({ cmd: 'get_snapshot_status' });
        if (!active) return;
        currentTone = snap.persona_config.tone;
        toneRef.current = currentTone;
        setCustom(snap.persona_config.custom_companion);
      } catch {
        // Keep last cached tone if snapshot refresh fails.
      }

      if (!active || generation !== displayGeneration) return;

      const durationMs = Math.min(12_000, Math.max(5_000, cleanAnswer.length * 180 + 2_500));
      displayLine(formatSubtitleMetaLabel(rec.question), cleanAnswer, rec.persona_tone ?? currentTone, durationMs);
    };

    const showPreviewLine = async () => {
      const generation = ++displayGeneration;
      let currentTone = toneRef.current;
      try {
        const snap = await dispatchCoreCommand({ cmd: 'get_snapshot_status' });
        if (!active) return;
        currentTone = snap.persona_config.tone;
        toneRef.current = currentTone;
        setCustom(snap.persona_config.custom_companion);
      } catch {
        // Keep last cached tone.
      }
      if (active && generation === displayGeneration) {
        displayLine('字幕已开启', '底部电影字幕已开启（无底色穿透显示）', currentTone, 2_500);
      }
    };

    void subscribeCoreEvents((ev) => {
      if (!active) return;
      if (ev.event === 'qa_completed') {
        void showSubtitleRecord(ev.payload);
      } else if (ev.event === 'voice_phase_changed' && ev.payload.phase === 'interrupted') {
        ++displayGeneration;
        if (hideTimerRef.current !== null) {
          window.clearTimeout(hideTimerRef.current);
          hideTimerRef.current = null;
        }
        setVisible(false);
      }
    }).then((fn) => {
      if (active) {
        unlisten = fn;
      } else {
        fn();
      }
    });

    try {
      void listen('subtitle-preview', () => {
        if (active) {
          void showPreviewLine();
        }
      })
        .then((fn) => {
          if (active) {
            unlistenPreview = fn;
          } else {
            fn();
          }
        })
        .catch(() => {});

      void listen<string>('subtitle-style-updated', (ev) => {
        if (!active) return;
        try {
          const parsed = JSON.parse(ev.payload) as Partial<SubtitleStyleConfig>;
          setStyle({
            ...DEFAULT_SUBTITLE_STYLE,
            ...parsed,
          });
        } catch {
          // Ignore malformed style payload.
        }
      })
        .then((fn) => {
          if (active) {
            unlistenStyle = fn;
          } else {
            fn();
          }
        })
        .catch(() => {});
    } catch {
      // Non-Tauri browser preview ignores Tauri event listener.
    }

    return () => {
      active = false;
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
      }
      unlisten?.();
      unlistenPreview?.();
      unlistenStyle?.();
      document.documentElement.classList.remove('gm-subtitle-mode');
      document.body.classList.remove('gm-subtitle-mode');
    };
  }, []);

  if (!subtitle) {
    return <div className="gm-subtitle-stage" />;
  }

  const profile = getCharacterProfile(subtitle.tone, custom, artwork);
  const textAlpha = Math.min(1, Math.max(0.25, style.opacity / 100));
  const bgAlpha = Math.min(0.85, Math.max(0, style.bgOpacity / 100));
  const cardStyle =
    bgAlpha > 0
      ? {
          background: `rgba(8, 12, 22, ${bgAlpha})`,
          borderRadius: '12px',
          padding: '8px 18px 10px',
        }
      : {
          background: 'transparent',
          borderRadius: '0px',
          padding: '6px 16px 8px',
        };

  return (
    <div className="gm-subtitle-stage">
      <div className={`gm-subtitle-card ${visible ? 'is-visible' : ''}`} style={cardStyle}>
        <div
          className="gm-subtitle-meta"
          style={{
            opacity: Math.max(0.35, textAlpha * 0.92),
            fontWeight: style.fontWeight,
          }}
        >
          <img
            src={profile.avatar}
            alt={profile.name}
            className={profile.avatarIsPixelArt ? 'gm-subtitle-avatar gm-pixel-avatar' : 'gm-subtitle-avatar'}
          />
          <span style={{ color: `rgba(241, 245, 249, ${textAlpha})`, fontWeight: style.fontWeight }}>
            {profile.name}
          </span>
          {subtitle.tagOrQuestion && (
            <>
              <span style={{ opacity: 0.45 }}>·</span>
              <span>{subtitle.tagOrQuestion}</span>
            </>
          )}
        </div>
        <div
          className="gm-subtitle-line"
          style={{
            fontSize: `${style.fontSize}px`,
            fontWeight: style.fontWeight,
            color: `rgba(255, 255, 255, ${textAlpha})`,
          }}
        >
          {subtitle.answer}
        </div>
      </div>
    </div>
  );
}
