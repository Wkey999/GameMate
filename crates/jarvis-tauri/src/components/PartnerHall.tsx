import { Badge, Button, Card, Heading, HStack, Selector, Text, TextInput, VStack } from '@astryxdesign/core';
import { useState } from 'react';
import { CHARACTER_ROSTER, getCharacterProfile } from '../data/characters';
import { parseFishVoiceId } from '../data/fishVoiceId';
import type { CompanionArtwork } from '../services/coreBridge';
import type { AdvancedSettings, PersonaConfig, PersonaTone, SnapshotStatus } from '../types/protocol';
import { CustomCompanionDialog } from './CustomCompanionDialog';
import {
  EDGE_VOICE_OPTIONS,
  MINIMAX_VOICE_OPTIONS,
  normalizeTtsProvider,
} from './SettingsPanels';

interface PartnerHallProps {
  status: SnapshotStatus;
  customArtwork?: CompanionArtwork;
  onSaveCustomCompanion: (name: string, voiceId: string, artwork: CompanionArtwork) => Promise<void>;
  onPersonaChange: (next: PersonaConfig) => void;
  onTestVoice: () => void;
  onPreviewVoiceFor?: (personaId: string) => void;
  onCustomizeVoice: () => void;
  onQuickSaveAdvancedSettings: (next: AdvancedSettings) => Promise<boolean>;
}

const MANUAL_FISH_VOICE = 'custom-voice';
const CN_ORDINALS = ['一', '二', '三', '四', '五', '六', '七', '八', '九', '十'];
const cnOrdinal = (index: number): string => CN_ORDINALS[index] ?? '更多';

function formatBoundVoiceSummary(status: SnapshotStatus): {
  label: string;
  tierBadge: string;
  tierVariant: 'success' | 'info' | 'neutral' | 'warning';
} {
  const { api } = status.advanced_settings;
  const tone = status.persona_config.tone;
  if (tone === 'custom') {
    return { label: 'Fish Audio · 自定义音色', tierBadge: 'Fish 音色', tierVariant: 'info' };
  }
  const charProfile = getCharacterProfile(tone);
  const override = api.character_voice_overrides?.[tone]?.trim() ?? '';
  const hasMimoMaster = (status.mimo_master_personas ?? []).includes(tone);
  const fishOptions = status.fish_voice_options?.[tone] ?? [];
  const defaultFishOpt = fishOptions.find((o) => o.recommended) ?? fishOptions[0];

  if (api.tts_provider === 'fish-tts') {
    if (override && override !== 'auto' && !override.startsWith('zh-')) {
      const matched = fishOptions.find((o) => o.id === override);
      return {
        label: matched ? `Fish Audio · ${matched.label}` : 'Fish Audio · 自定义音色',
        tierBadge: 'Fish 音色',
        tierVariant: 'success',
      };
    }
    if (override !== 'auto' && defaultFishOpt) {
      return {
        label: `Fish Audio · ${defaultFishOpt.label}`,
        tierBadge: 'Fish 音色',
        tierVariant: 'success',
      };
    }
    return {
      label: hasMimoMaster ? 'Fish Audio · 预置声线' : 'Fish Audio · Edge 备用',
      tierBadge: hasMimoMaster ? '声线就绪' : '待配置',
      tierVariant: hasMimoMaster ? 'success' : 'warning',
    };
  }

  if (api.tts_provider === 'mimo-tts') {
    return {
      label: hasMimoMaster ? '小米 MiMo · 预置声线' : '小米 MiMo · Edge 备用',
      tierBadge: hasMimoMaster ? '声线就绪' : '待配置',
      tierVariant: hasMimoMaster ? 'success' : 'warning',
    };
  }

  if (api.tts_provider === 'minimax-tts') {
    return {
      label:
        api.tts_voice && api.tts_voice !== 'auto'
          ? `MiniMax · ${api.tts_voice}`
          : `MiniMax · ${charProfile.minimaxVoiceSummary}`,
      tierBadge: 'MiniMax',
      tierVariant: 'success',
    };
  }

  if (api.tts_provider === 'openai-tts') {
    return {
      label:
        api.tts_voice && api.tts_voice !== 'auto'
          ? `OpenAI TTS · ${api.tts_voice}`
          : 'OpenAI 兼容 · 自动匹配',
      tierBadge: '云端语音',
      tierVariant: 'info',
    };
  }

  if (api.tts_provider === 'local-sapi' || api.tts_provider === 'local-sherpa') {
    return {
      label: 'Windows 离线语音',
      tierBadge: '离线',
      tierVariant: 'neutral',
    };
  }

  return {
    label:
      api.tts_voice && api.tts_voice !== 'auto'
        ? `Edge 免费 · ${api.tts_voice}`
        : `Edge 免费 · ${charProfile.edgeVoiceSummary}`,
    tierBadge: '免费默认',
    tierVariant: 'neutral',
  };
}

function FishVoiceField({
  savedVoice,
  onSave,
}: {
  savedVoice: string;
  onSave: (id: string | null) => Promise<boolean>;
}) {
  const [draft, setDraft] = useState(savedVoice);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);

  async function save(id: string | null) {
    setError('');
    setSaving(true);
    try {
      if (await onSave(id)) {
        setDraft(id ?? '');
      } else {
        setError('保存音色失败，请重试。');
      }
    } finally {
      setSaving(false);
    }
  }

  async function saveDraft() {
    const id = parseFishVoiceId(draft);
    if (!id) {
      setError('请输入 32 位 Fish 音色 ID，或粘贴音色页面链接。');
      return;
    }
    await save(id);
  }

  return (
    <VStack gap={2}>
      <TextInput
        label="Fish 音色 ID"
        placeholder="粘贴克隆后的 ID 或音色链接"
        value={draft}
        isDisabled={saving}
        status={error ? { type: 'error', message: error } : undefined}
        onChange={(value) => { setDraft(value); setError(''); }}
      />
      <HStack gap={2} wrap="wrap">
        <Button size="sm" label="保存音色" isLoading={saving} isDisabled={!draft.trim() || draft.trim() === savedVoice} clickAction={saveDraft} />
        {savedVoice && <Button size="sm" label="清除绑定" variant="ghost" isDisabled={saving} clickAction={() => save(null)} />}
      </HStack>
    </VStack>
  );
}

export function PartnerHall({
  status,
  customArtwork,
  onSaveCustomCompanion,
  onPersonaChange,
  onTestVoice,
  onPreviewVoiceFor,
  onCustomizeVoice,
  onQuickSaveAdvancedSettings,
}: PartnerHallProps) {
  const [editingCustom, setEditingCustom] = useState(false);
  const [editingFishVoiceFor, setEditingFishVoiceFor] = useState<PersonaTone | null>(null);
  const tone = status.persona_config.tone;
  const custom = status.persona_config.custom_companion;
  const active = getCharacterProfile(tone, custom, customArtwork);
  const voiceMeta = formatBoundVoiceSummary(status);
  const provider = normalizeTtsProvider(status.advanced_settings.api.tts_provider);
  const roleFishOptions = status.fish_voice_options?.[tone] ?? [];
  const savedVoice = status.advanced_settings.api.character_voice_overrides?.[tone]?.trim() ?? '';
  // 手填的 Fish 音色 ID 也进入选择器列表，按同一套序号命名，不再单独回落到裸输入框。
  const manualFishVoiceRaw = parseFishVoiceId(savedVoice) ?? '';
  const manualFishVoice =
    manualFishVoiceRaw && !roleFishOptions.some((option) => option.id === manualFishVoiceRaw)
      ? manualFishVoiceRaw
      : '';
  const boundCustomOption = manualFishVoice
    ? {
        value: manualFishVoice,
        label: `社区精选${cnOrdinal(roleFishOptions.length)}`,
      }
    : null;
  // 只有点「自定义」时才展开输入框；已绑定的 ID 作为一个正常选项显示。
  const showFishVoiceField = editingFishVoiceFor === tone;
  const hasMaster = (status.mimo_master_personas ?? []).includes(tone);
  const defaultFishRefId =
    roleFishOptions.find((o) => o.recommended)?.id ?? roleFishOptions[0]?.id ?? '';

  function saveRoleVoice(id: string | null) {
    const settings = status.advanced_settings;
    const overrides = { ...settings.api.character_voice_overrides };
    if (id === null) {
      delete overrides[tone];
    } else {
      overrides[tone] = id;
    }
    return onQuickSaveAdvancedSettings({
      ...settings,
      api: { ...settings.api, character_voice_overrides: overrides },
    });
  }

  return (
    <div
      style={{
        display: 'grid',
        gridTemplateColumns: 'minmax(0, 1.32fr) minmax(310px, 0.98fr)',
        gap: '16px',
        height: '100%',
        alignItems: 'start',
      }}
    >
      {/* Left: Standing Hero Cards */}
      <VStack gap={3}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <VStack gap={0.5}>
            <Heading level={4}>搭档大厅</Heading>
            <Text type="supporting" size="sm">
              选择出战搭档，或创建自己的搭档
            </Text>
          </VStack>
          <Badge variant="info" label={`已收录 ${CHARACTER_ROSTER.length} 位`} />
        </HStack>

        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fill, minmax(124px, 1fr))',
            gap: '12px',
            width: '100%',
          }}
        >
          {CHARACTER_ROSTER.map((char) => {
            const selected = tone === char.id;
            // 只有走 MiMo 母带方案时「有没有母带」才决定能否出声；
            // Fish Audio / Edge 等方案下每个角色都有声线（推荐音色或兜底），
            // 母带只是可选备份，不据此标灰。
            const masterOnly =
              provider === 'mimo-tts' && !(status.mimo_master_personas ?? []).includes(char.id);
            return (
              <button
                key={char.id}
                type="button"
                className="gm-hero-card"
                onClick={() =>
                  onPersonaChange({
                    ...status.persona_config,
                    tone: char.id,
                  })
                }
                style={{
                  background: char.cardGradient,
                  border: selected
                    ? `2px solid ${char.accentColor}`
                    : '1px solid var(--gm-border-subtle)',
                  boxShadow: selected ? `0 8px 24px ${char.auraColor}` : 'none',
                }}
              >
                <img
                  src={char.avatar}
                  alt={char.name}
                  className={char.avatarIsPixelArt ? 'gm-hero-portrait gm-pixel-avatar' : 'gm-hero-portrait'}
                />

                {selected && (
                  <div style={{ position: 'absolute', top: 8, right: 8, zIndex: 3 }}>
                    <Badge variant="success" label="出战中" />
                  </div>
                )}

                {masterOnly && (
                  <div style={{ position: 'absolute', top: 8, left: 8, zIndex: 3 }}>
                    <Badge variant="neutral" label="未配音色" />
                  </div>
                )}

                <div className="gm-hero-card-nameplate">
                  <VStack gap={0.5}>
                    <Text size="sm" weight="semibold" color="inherit">
                      {char.name}
                    </Text>
                    <Text type="supporting" size="xsm" color="inherit">
                      {char.shortTag}
                    </Text>
                  </VStack>
                </div>

                {onPreviewVoiceFor && (
                  <span
                    role="button"
                    tabIndex={0}
                    aria-label={`试听${char.name}声线`}
                    onClick={(e) => {
                      e.stopPropagation();
                      e.preventDefault();
                      onPreviewVoiceFor(char.id);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.stopPropagation();
                        e.preventDefault();
                        onPreviewVoiceFor(char.id);
                      }
                    }}
                    style={{
                      position: 'absolute',
                      bottom: 8,
                      right: 8,
                      zIndex: 3,
                      padding: '2px 8px',
                      borderRadius: 999,
                      fontSize: 12,
                      lineHeight: 1.4,
                      background: 'rgba(0, 0, 0, 0.45)',
                      color: 'inherit',
                      cursor: 'pointer',
                      userSelect: 'none',
                    }}
                  >
                    试听
                  </span>
                )}
              </button>
            );
          })}
          <button
            type="button"
            className="gm-hero-card gm-custom-companion-tile"
            aria-label="自定义搭档"
            aria-haspopup="dialog"
            onClick={() => setEditingCustom(true)}
          >
            <VStack align="center" gap={1} padding={2}>
              {customArtwork?.avatar
                ? <img src={customArtwork.avatar} alt="" className="gm-companion-art-preview is-avatar" />
                : <Text size="lg" color="secondary">＋</Text>}
              <Text size="base" weight="semibold">自定义搭档</Text>
              {custom && (
                <Text type="supporting" size="xsm">{custom.name}{tone === 'custom' ? ' · 出战中' : ''}</Text>
              )}
            </VStack>
          </button>
          <VStack className="gm-hero-card gm-roster-placeholder" justify="center" align="center">
            <Text type="supporting" size="base" color="secondary" weight="semibold">持续更新中</Text>
          </VStack>
        </div>
      </VStack>

      {/* Right: Clean Standing Hero Showcase + Direct Voice Preset Picker */}
      <Card padding={4}>
        <VStack gap={3}>
          <div
            style={{
              position: 'relative',
              height: '256px',
              width: '100%',
              borderRadius: '14px',
              overflow: 'hidden',
              background: `radial-gradient(circle at 50% 42%, ${active.auraColor} 0%, var(--gm-hero-fade) 72%)`,
              border: tone === 'custom' ? '1px solid var(--gm-border-subtle)' : `1px solid ${active.accentColor}55`,
              display: 'flex',
              alignItems: 'flex-end',
              justifyContent: 'center',
            }}
          >
            <img
              src={active.portrait}
              alt={active.name}
              style={{
                height: '246px',
                width: 'auto',
                objectFit: 'contain',
                filter: `drop-shadow(0 12px 24px ${active.auraColor})`,
              }}
            />
            <div style={{ position: 'absolute', top: 10, left: 10 }}>
              <Badge variant="info" label={active.shortTag} />
            </div>
            <div style={{ position: 'absolute', top: 10, right: 10 }}>
              <Badge variant={voiceMeta.tierVariant} label={voiceMeta.tierBadge} />
            </div>
          </div>

          <VStack gap={1}>
            <HStack justify="between" align="center" wrap="wrap" gap={2}>
              <Heading level={3}>{active.name}</Heading>
              {active.title && <Text type="supporting" size="xsm">{active.title}</Text>}
            </HStack>
            <Text type="supporting" size="xsm">
              当前声线：{voiceMeta.label}
            </Text>
          </VStack>

          {tone !== 'custom' && provider === 'fish-tts' && (
            <Selector
              label="预置音色"
              options={[
                ...roleFishOptions.map((o) => ({
                  value: o.id,
                  label: o.label,
                })),
                ...(boundCustomOption ? [boundCustomOption] : []),
                {
                  value: 'auto',
                  label: hasMaster ? '自动（内置母带）' : '自动（Edge 备用）',
                },
                {
                  value: MANUAL_FISH_VOICE,
                  label: '自定义',
                },
              ]}
              value={showFishVoiceField ? MANUAL_FISH_VOICE : savedVoice || defaultFishRefId || 'auto'}
              width="100%"
              changeAction={async (val) => {
                if (!val) return;
                if (val === MANUAL_FISH_VOICE) {
                  setEditingFishVoiceFor(tone);
                  return;
                }
                if (await saveRoleVoice(val)) setEditingFishVoiceFor(null);
              }}
            />
          )}

          {tone !== 'custom' && provider === 'fish-tts' && showFishVoiceField && (
            <FishVoiceField
              key={`${tone}:${manualFishVoice}`}
              savedVoice={manualFishVoice}
              onSave={async (id) => {
                const saved = await saveRoleVoice(id);
                if (saved) setEditingFishVoiceFor(null);
                return saved;
              }}
            />
          )}

          {tone !== 'custom' && provider === 'edge-tts' && (
            <Selector
              label="Edge 中文音色"
              options={EDGE_VOICE_OPTIONS}
              value={
                EDGE_VOICE_OPTIONS.some((o) => o.value === status.advanced_settings.api.tts_voice)
                  ? status.advanced_settings.api.tts_voice
                  : 'auto'
              }
              width="100%"
              onChange={(val) => {
                if (!val) return;
                void onQuickSaveAdvancedSettings({
                  ...status.advanced_settings,
                  api: { ...status.advanced_settings.api, tts_voice: val },
                });
              }}
            />
          )}

          {tone !== 'custom' && provider === 'minimax-tts' && (
            <Selector
              label="MiniMax 音色预设"
              options={MINIMAX_VOICE_OPTIONS}
              value={
                MINIMAX_VOICE_OPTIONS.some(
                  (o) => o.value === status.advanced_settings.api.tts_voice,
                )
                  ? status.advanced_settings.api.tts_voice
                  : 'auto'
              }
              width="100%"
              onChange={(val) => {
                if (!val) return;
                void onQuickSaveAdvancedSettings({
                  ...status.advanced_settings,
                  api: { ...status.advanced_settings.api, tts_voice: val },
                });
              }}
            />
          )}

          {status.last_tts_notice && (
            <Text type="supporting" size="xsm">
              ⚠ {status.last_tts_notice}
            </Text>
          )}

          <HStack gap={2} wrap="wrap" align="center">
            <Button variant="primary" label="试听声音" onClick={onTestVoice} />
            {tone === 'custom' ? (
              <Button variant="secondary" label="编辑搭档" onClick={() => setEditingCustom(true)} />
            ) : (
              <Button variant="secondary" label="配置语音" onClick={onCustomizeVoice} />
            )}
          </HStack>
        </VStack>
      </Card>
      {editingCustom && (
        <CustomCompanionDialog
          saved={custom}
          savedArtwork={customArtwork}
          onClose={() => setEditingCustom(false)}
          onSave={onSaveCustomCompanion}
        />
      )}
    </div>
  );
}
