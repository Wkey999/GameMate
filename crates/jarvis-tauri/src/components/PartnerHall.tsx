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
  effectiveTtsProvider,
} from './SettingsPanels';

interface PartnerHallProps {
  status: SnapshotStatus;
  customArtwork?: CompanionArtwork;
  onSaveCustomCompanion: (name: string, voiceId: string, artwork: CompanionArtwork) => Promise<void>;
  onPersonaChange: (next: PersonaConfig) => void;
  onTestVoice: () => void;
  onCustomizeVoice: (bailianPersona?: PersonaTone) => void;
  onQuickSaveAdvancedSettings: (next: AdvancedSettings) => Promise<boolean>;
}

const MANUAL_FISH_VOICE = 'custom-voice';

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
  const provider = effectiveTtsProvider(api, tone);
  const charProfile = getCharacterProfile(tone);
  const override = (
    api.character_voice_bindings?.[provider]?.[tone]
    ?? api.character_voice_overrides?.[tone]
    ?? ''
  ).trim();
  const hasMimoMaster = (status.mimo_master_personas ?? []).includes(tone);
  const fishOptions = status.fish_voice_options?.[tone] ?? [];
  const defaultFishOpt = fishOptions.find((o) => o.recommended) ?? fishOptions[0];

  if (provider === 'bailian-tts') {
    return status.bailian_voice_personas?.includes(tone)
      ? { label: '阿里云百炼 · CosyVoice Plus', tierBadge: '百炼音色', tierVariant: 'info' }
      : { label: '阿里云百炼待配置 · Windows 备用', tierBadge: '待配置', tierVariant: 'warning' };
  }

  if (provider === 'fish-tts') {
    if (override && override !== 'auto' && !override.startsWith('zh-')) {
      const matched = fishOptions.find((o) => o.id === override);
      return {
        label: matched?.label ?? 'Fish Audio · 自定义音色',
        tierBadge: 'Fish 音色',
        tierVariant: 'success',
      };
    }
    if (override !== 'auto' && defaultFishOpt) {
      return {
        label: defaultFishOpt.label,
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

  if (provider === 'mimo-tts') {
    return {
      label: hasMimoMaster ? '小米 MiMo · 预置声线' : '小米 MiMo · Edge 备用',
      tierBadge: hasMimoMaster ? '声线就绪' : '待配置',
      tierVariant: hasMimoMaster ? 'success' : 'warning',
    };
  }

  if (provider === 'minimax-tts') {
    return {
      label:
        api.tts_voice && api.tts_voice !== 'auto'
          ? `MiniMax · ${api.tts_voice}`
          : `MiniMax · ${charProfile.minimaxVoiceSummary}`,
      tierBadge: 'MiniMax',
      tierVariant: 'success',
    };
  }

  if (provider === 'openai-tts') {
    return {
      label:
        api.tts_voice && api.tts_voice !== 'auto'
          ? `OpenAI TTS · ${api.tts_voice}`
          : 'OpenAI 兼容 · 自动匹配',
      tierBadge: '云端语音',
      tierVariant: 'info',
    };
  }

  if (provider === 'local-sapi') {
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
  onCustomizeVoice,
  onQuickSaveAdvancedSettings,
}: PartnerHallProps) {
  const [editingCustom, setEditingCustom] = useState(false);
  const [editingFishVoiceFor, setEditingFishVoiceFor] = useState<PersonaTone | null>(null);
  const tone = status.persona_config.tone;
  const custom = status.persona_config.custom_companion;
  const active = getCharacterProfile(tone, custom, customArtwork);
  const voiceMeta = formatBoundVoiceSummary(status);
  const provider = effectiveTtsProvider(status.advanced_settings.api, tone);
  const roleProvider = status.advanced_settings.api.character_voice_providers?.[tone];
  const bailianReady = status.bailian_voice_personas?.includes(tone) ?? false;
  const roleFishOptions = status.fish_voice_options?.[tone] ?? [];
  const savedVoice = (
    status.advanced_settings.api.character_voice_bindings?.[provider]?.[tone]
    ?? status.advanced_settings.api.character_voice_overrides?.[tone]
    ?? ''
  ).trim();
  // Keep a manually bound voice visible separately from the community preset.
  const manualFishVoiceRaw = parseFishVoiceId(savedVoice) ?? '';
  const manualFishVoice =
    manualFishVoiceRaw && !roleFishOptions.some((option) => option.id === manualFishVoiceRaw)
      ? manualFishVoiceRaw
      : '';
  const boundCustomOption = manualFishVoice
    ? {
        value: manualFishVoice,
        label: '自定义音色（已绑定）',
      }
    : null;
  // 只有点「自定义」时才展开输入框；已绑定的 ID 作为一个正常选项显示。
  const showFishVoiceField = editingFishVoiceFor === tone;
  const hasMaster = (status.mimo_master_personas ?? []).includes(tone);
  const defaultFishRefId =
    roleFishOptions.find((o) => o.recommended)?.id ?? roleFishOptions[0]?.id ?? '';
  const fishPreset = savedVoice === 'auto' || manualFishVoice || roleFishOptions.some((o) => o.id === savedVoice)
    ? savedVoice
    : defaultFishRefId || 'fish-default';

  function saveRoleVoice(provider: 'fish' | 'bailian' | null, id?: string | null) {
    const settings = status.advanced_settings;
    const overrides = { ...settings.api.character_voice_overrides };
    const bindings: Record<string, Record<string, string>> = { ...(settings.api.character_voice_bindings ?? {}) };
    const targetProvider = provider === 'bailian'
      ? 'bailian-tts'
      : provider === 'fish'
        ? 'fish-tts'
        : settings.api.tts_provider || 'fish-tts';
    const providerMap = { ...(bindings[targetProvider] ?? {}) };
    const providers = { ...settings.api.character_voice_providers };
    if (id === null) {
      delete providerMap[tone];
      delete overrides[tone];
    } else if (id !== undefined) {
      providerMap[tone] = id;
      overrides[tone] = id;
    }
    bindings[targetProvider] = providerMap;
    if (provider === null) delete providers[tone];
    else providers[tone] = provider;
    return onQuickSaveAdvancedSettings({
      ...settings,
      api: {
        ...settings.api,
        character_voice_overrides: overrides,
        character_voice_bindings: bindings,
        character_voice_providers: providers,
      },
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
            const characterProvider = effectiveTtsProvider(status.advanced_settings.api, char.id);
            const missingVoice = characterProvider === 'bailian-tts'
              ? !status.bailian_voice_personas?.includes(char.id)
              : characterProvider === 'mimo-tts' && !status.mimo_master_personas?.includes(char.id);
            return (
              <button
                key={char.id}
                type="button"
                className="gm-hero-card"
                aria-label={`选择${char.name}`}
                aria-pressed={selected}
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

                {missingVoice && (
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

          {tone !== 'custom' && (
            <Selector
              label="预置音色"
              options={[
                {
                  value: 'bailian',
                  label: '阿里云百炼（CosyVoice Plus）',
                  description: bailianReady ? undefined : '前往配置百炼 Key 和已审核音色',
                },
                ...(roleFishOptions.length
                  ? roleFishOptions.map((o) => ({ value: o.id, label: o.label }))
                  : [{ value: 'fish-default', label: 'Fish Audio 来源（需要加速器）' }]),
                ...(boundCustomOption ? [boundCustomOption] : []),
                {
                  value: 'auto',
                  label: hasMaster ? '自动（内置母带）' : '自动（Edge 备用）',
                },
                {
                  value: MANUAL_FISH_VOICE,
                  label: '自定义',
                },
                { value: 'follow-global', label: '跟随语音设置' },
              ]}
              value={showFishVoiceField
                ? MANUAL_FISH_VOICE
                : roleProvider === 'bailian' && bailianReady
                  ? 'bailian'
                  : roleProvider === 'fish' ? fishPreset : 'follow-global'}
              width="100%"
              changeAction={async (val) => {
                if (!val) return;
                if (val === MANUAL_FISH_VOICE) {
                  setEditingFishVoiceFor(tone);
                  return;
                }
                if (val === 'bailian' && !bailianReady) {
                  onCustomizeVoice(tone);
                  return;
                }
                const saved = val === 'bailian' ? await saveRoleVoice('bailian')
                  : val === 'follow-global' ? await saveRoleVoice(null)
                  : await saveRoleVoice('fish', val === 'fish-default' ? null : val);
                if (saved) setEditingFishVoiceFor(null);
              }}
            />
          )}

          {tone !== 'custom' && showFishVoiceField && (
            <FishVoiceField
              key={`${tone}:${manualFishVoice}`}
              savedVoice={manualFishVoice}
              onSave={async (id) => {
                const saved = await saveRoleVoice('fish', id);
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
              <Button variant="secondary" label="配置语音" onClick={() => onCustomizeVoice(
                provider === 'bailian-tts' ? tone : undefined,
              )} />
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
