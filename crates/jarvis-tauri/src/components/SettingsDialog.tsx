import {
  Badge,
  Button,
  Card,
  Dialog,
  DialogHeader,
  Divider,
  HStack,
  Layout,
  LayoutContent,
  LayoutPanel,
  Selector,
  SideNav,
  SideNavItem,
  SideNavSection,
  Switch,
  Text,
  TextInput,
  Token,
  VStack,
} from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import { getCharacterProfile } from '../data/characters';
import type { SubtitleStyleConfig } from '../services/coreBridge';
import type {
  AdvancedSettings,
  AsrRuntimeMode,
  FishVoiceOption,
  PersonaTone,
} from '../types/protocol';

interface SettingsDialogProps {
  isOpen: boolean;
  initialTab?: SettingsTab;
  activeTone: PersonaTone;
  mimoMasterPersonas?: string[];
  fishVoiceOptions?: Record<string, FishVoiceOption[]>;
  lastTtsNotice?: string | null;
  initialSettings: AdvancedSettings;
  subtitleEnabled: boolean;
  subtitleStyle: SubtitleStyleConfig;
  onToggleSubtitle: () => void;
  onSubtitleStyleChange: (next: SubtitleStyleConfig) => void;
  onPreviewSubtitle: () => void;
  onResetSubtitleStyle: () => void;
  onOpenChange: (open: boolean) => void;
  onSave: (
    settings: AdvancedSettings,
    newApiKey: string | null,
    newTtsApiKey: string | null,
    newAsrApiKey: string | null,
  ) => Promise<void>;
}

export type SettingsTab = 'llm' | 'voice' | 'safety';

const ASR_MODE_OPTIONS = [
  {
    value: 'cloud_light_fallback',
    label: '本地优先，云端兜底（推荐）',
    description: '后台预热 SenseVoice，本地未就绪或识别失败时才上传录音',
  },
  {
    value: 'local_cpu_low_priority',
    label: '本地离线识别',
    description: '无需联网与 Key，全本地运行',
  },
];

const ASR_ENDPOINT_PRESETS = [
  {
    id: 'siliconflow',
    label: '硅基流动免费 SenseVoice（推荐 · 默认联动）',
    description: '免费、高准度中文与游戏黑话识别',
    baseUrl: 'https://api.siliconflow.cn/v1',
    model: 'FunAudioLLM/SenseVoiceSmall',
  },
  {
    id: 'groq',
    label: 'Groq Whisper v3 Turbo',
    description: '海外节点极速识别',
    baseUrl: 'https://api.groq.com/openai/v1',
    model: 'whisper-large-v3-turbo',
  },
  {
    id: 'openai',
    label: 'OpenAI 官方转写',
    description: 'gpt-4o-mini-transcribe',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-4o-mini-transcribe',
  },
];

function detectAsrPresetId(baseUrl: string): string {
  const normalized = baseUrl.trim().replace(/\/+$/, '').toLowerCase();
  const matched = ASR_ENDPOINT_PRESETS.find((p) => p.baseUrl.toLowerCase() === normalized);
  return matched ? matched.id : 'siliconflow';
}

const TTS_OPTIONS = [
  {
    value: 'fish-tts',
    label: 'Fish Audio（角色声线克隆推荐）',
    description: '表现力强，内置预置声线直接出声',
  },
  {
    value: 'mimo-tts',
    label: '小米 MiMo 语音',
    description: '内置预置声线克隆',
  },
  {
    value: 'edge-tts',
    label: 'Edge 免费语音（免 Key）',
    description: '开箱即用，多声线随角色匹配',
  },
  {
    value: 'minimax-tts',
    label: 'MiniMax 云配音',
    description: '高表现力中文对话音色',
  },
  {
    value: 'openai-tts',
    label: 'OpenAI 兼容语音（CosyVoice2）',
    description: '硅基流动 CosyVoice2 或 OpenAI 语音',
  },
  {
    value: 'local-sapi',
    label: 'Windows 本地离线语音',
    description: '纯本地离线零延迟',
  },
];

const EDGE_VOICE_OPTIONS = [
  { value: 'auto', label: '随角色自动匹配（推荐）' },
  { value: 'zh-CN-XiaoyiNeural', label: '晓艺（活泼少女）' },
  { value: 'zh-CN-XiaoxiaoNeural', label: '晓晓（温暖女声）' },
  { value: 'zh-TW-HsiaoChenNeural', label: '晓臻（温润女声）' },
  { value: 'zh-TW-HsiaoYuNeural', label: '晓雨（轻柔气声）' },
  { value: 'zh-CN-YunxiNeural', label: '云希（清亮男声）' },
  { value: 'zh-CN-YunyangNeural', label: '云扬（沉稳男声）' },
];

const MINIMAX_VOICE_OPTIONS = [
  { value: 'auto', label: '随角色自动匹配（推荐）' },
  { value: 'Chinese (Mandarin)_Cute_Spirit', label: '甜软萌音（Cute Spirit）' },
  { value: 'Chinese (Mandarin)_Wise_Women', label: '从容御姐（Wise Women）' },
  { value: 'Chinese (Mandarin)_Sweet_Lady', label: '温婉清甜（Sweet Lady）' },
  { value: 'Chinese (Mandarin)_Warm_Girl', label: '清亮干脆（Warm Girl）' },
  { value: 'female-shaonv', label: '元气少女' },
  { value: 'female-yujie', label: '冷艳御姐' },
  { value: 'female-tianmei', label: '轻柔气声' },
  { value: 'female-chengshu', label: '知性温柔' },
  { value: 'male-qn-jingying', label: '冷静男声' },
];

const OPENAI_TTS_PRESETS = [
  {
    id: 'siliconflow',
    label: '硅基流动 CosyVoice2（推荐）',
    baseUrl: 'https://api.siliconflow.cn/v1',
    model: 'FunAudioLLM/CosyVoice2-0.5B',
    voice: 'auto',
  },
  {
    id: 'openai',
    label: 'OpenAI 官方（gpt-4o-mini-tts）',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-4o-mini-tts',
    voice: 'coral',
  },
];

function detectOpenAiTtsPresetId(baseUrl: string): string {
  const normalized = baseUrl.trim().replace(/\/+$/, '').toLowerCase();
  const matched = OPENAI_TTS_PRESETS.find((p) => p.baseUrl.toLowerCase() === normalized);
  return matched ? matched.id : 'siliconflow';
}

function normalizeTtsProvider(raw: string): string {
  if (raw === 'local-sherpa') return 'local-sapi';
  if (
    raw === 'fish-tts' ||
    raw === 'mimo-tts' ||
    raw === 'minimax-tts' ||
    raw === 'openai-tts' ||
    raw === 'local-sapi' ||
    raw === 'edge-tts'
  ) {
    return raw;
  }
  return 'edge-tts';
}

const PVP_PROTECTED_PROCESSES = [
  'r5apex.exe (Apex Legends)',
  'cs2.exe (CS2)',
  'VALORANT-Win64-Shipping.exe',
  'TslGame.exe (PUBG)',
];

export function SettingsDialog({
  isOpen,
  initialTab = 'llm',
  activeTone,
  mimoMasterPersonas = [],
  fishVoiceOptions = {},
  lastTtsNotice = null,
  initialSettings,
  subtitleEnabled,
  subtitleStyle,
  onToggleSubtitle,
  onSubtitleStyleChange,
  onPreviewSubtitle,
  onResetSubtitleStyle,
  onOpenChange,
  onSave,
}: SettingsDialogProps) {
  const activeCharacter = getCharacterProfile(activeTone);
  const currentRoleHasMaster = mimoMasterPersonas.includes(activeTone);
  const roleFishOptions = fishVoiceOptions[activeTone] ?? [];
  const defaultFishRefId =
    roleFishOptions.find((o) => o.recommended)?.id ?? roleFishOptions[0]?.id ?? '';

  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const [draft, setDraft] = useState<AdvancedSettings>(initialSettings);
  const [selectedAsrPresetId, setSelectedAsrPresetId] = useState<string>(() =>
    detectAsrPresetId(initialSettings.api.asr_base_url),
  );
  const [selectedOpenAiTtsPresetId, setSelectedOpenAiTtsPresetId] = useState<string>(() =>
    detectOpenAiTtsPresetId(initialSettings.api.tts_base_url),
  );
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [ttsApiKeyInput, setTtsApiKeyInput] = useState('');
  const [asrApiKeyInput, setAsrApiKeyInput] = useState('');
  const [saving, setSaving] = useState(false);

  const isSameSavedTtsProvider =
    normalizeTtsProvider(initialSettings.api.tts_provider) ===
    normalizeTtsProvider(draft.api.tts_provider);

  useEffect(() => {
    if (isOpen) {
      setActiveTab(initialTab);
      setDraft({
        ...initialSettings,
        api: {
          ...initialSettings.api,
          base_url: 'https://api.deepseek.com/v1',
          vision_model: 'deepseek-flash',
          tts_provider: normalizeTtsProvider(initialSettings.api.tts_provider),
        },
      });
      setSelectedAsrPresetId(detectAsrPresetId(initialSettings.api.asr_base_url));
      setSelectedOpenAiTtsPresetId(detectOpenAiTtsPresetId(initialSettings.api.tts_base_url));
      setApiKeyInput('');
      setTtsApiKeyInput('');
      setAsrApiKeyInput('');
    }
  }, [isOpen, initialTab, initialSettings]);

  function handleAsrPresetChange(nextId: string | null) {
    if (!nextId) return;
    setSelectedAsrPresetId(nextId);
    const preset = ASR_ENDPOINT_PRESETS.find((p) => p.id === nextId);
    if (!preset) return;
    setDraft((prev) => ({
      ...prev,
      api: {
        ...prev.api,
        asr_base_url: preset.baseUrl,
        asr_model: preset.model,
      },
    }));
  }

  function handleOpenAiTtsPresetChange(nextId: string | null) {
    if (!nextId) return;
    setSelectedOpenAiTtsPresetId(nextId);
    const preset = OPENAI_TTS_PRESETS.find((p) => p.id === nextId);
    if (!preset) return;
    setDraft((prev) => ({
      ...prev,
      api: {
        ...prev.api,
        tts_base_url: preset.baseUrl,
        tts_model: preset.model,
        tts_voice: preset.voice,
      },
    }));
  }

  async function handleConfirmSave() {
    setSaving(true);
    try {
      const stripMasked = (raw: string): string | null => {
        const t = raw.trim();
        if (!t || /^[•*·]+$/.test(t)) return null;
        return t;
      };
      const normalizedDraft: AdvancedSettings = {
        ...draft,
        api: {
          ...draft.api,
          base_url: 'https://api.deepseek.com/v1',
          vision_model: 'deepseek-flash',
        },
      };
      await onSave(
        normalizedDraft,
        stripMasked(apiKeyInput),
        stripMasked(ttsApiKeyInput),
        stripMasked(asrApiKeyInput),
      );
      onOpenChange(false);
    } finally {
      setSaving(false);
    }
  }

  const activeTtsProvider = normalizeTtsProvider(draft.api.tts_provider);

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={onOpenChange}
      width={820}
      maxHeight="84dvh"
      padding={0}
      purpose="form"
    >
      <VStack gap={0}>
        <DialogHeader
          title="设置"
          subtitle="配置模型 API Key、语音识别、声音引擎与游戏内字幕"
          onOpenChange={onOpenChange}
          hasDivider
        />

        <div style={{ height: '56dvh', minHeight: 420 }}>
          <Layout
            height="fill"
            start={
              <LayoutPanel width={200} hasDivider padding={2} isScrollable>
                <SideNav>
                  <SideNavSection title="设置分组">
                    <SideNavItem
                      label="模型与识别"
                      isSelected={activeTab === 'llm'}
                      onClick={() => setActiveTab('llm')}
                    />
                    <SideNavItem
                      label="语音与字幕"
                      isSelected={activeTab === 'voice'}
                      onClick={() => setActiveTab('voice')}
                    />
                    <SideNavItem
                      label="反作弊与安全"
                      isSelected={activeTab === 'safety'}
                      onClick={() => setActiveTab('safety')}
                    />
                  </SideNavSection>
                </SideNav>
              </LayoutPanel>
            }
            content={
              <LayoutContent padding={4} isScrollable>
                {activeTab === 'llm' && (
                  <VStack gap={4}>
                    <Card variant="muted" padding={3}>
                      <VStack gap={2}>
                        <HStack justify="between" align="center">
                          <Text type="large" weight="semibold">
                            DeepSeek 4.1 Flash
                          </Text>
                          <Badge
                            variant={draft.api.api_key_configured ? 'success' : 'warning'}
                            label={draft.api.api_key_configured ? 'API Key 已加密保存' : '尚未填写 API Key'}
                          />
                        </HStack>
                        <Text type="supporting" size="sm">
                          内置固定使用 DeepSeek 官方 `deepseek-flash` 模型，原生支持游戏抓帧识图与低延迟语音伴随，无需填写接口地址与模型名称。
                        </Text>

                        <TextInput
                          type="password"
                          label="DeepSeek API Key（必填 · 本机 DPAPI 加密保存）"
                          value={apiKeyInput}
                          placeholder={
                            draft.api.api_key_configured
                              ? '••••••••（已保存，留空则保持不变；输入新 Key 将覆盖）'
                              : '请输入 sk-... 开头的 DeepSeek API Key'
                          }
                          description="请在 DeepSeek 开放平台获取 Key 后粘贴到此处；凭据仅保存在本机系统加密区，绝不上传第三方。"
                          width="100%"
                          onChange={setApiKeyInput}
                        />
                      </VStack>
                    </Card>

                    <Card variant="muted" padding={3}>
                      <VStack gap={3}>
                        <HStack justify="between" align="center">
                          <HStack gap={1.5} align="center">
                            <Text type="large" weight="semibold">
                              语音识别（ASR）
                            </Text>
                            <span
                              title="开启语音伴随后，本地 SenseVoice 在后台加载。关闭伴随时释放模型内存。"
                              style={{
                                display: 'inline-flex',
                                alignItems: 'center',
                                justifyContent: 'center',
                                width: '17px',
                                height: '17px',
                                borderRadius: '999px',
                                border: '1px solid rgba(148, 163, 184, 0.45)',
                                fontSize: '11px',
                                color: 'rgba(226, 232, 240, 0.8)',
                                cursor: 'help',
                              }}
                            >
                              ?
                            </span>
                          </HStack>
                          {draft.api.asr_mode === 'cloud_light_fallback' && (
                            <Badge
                              variant={draft.api.asr_api_key_configured ? 'success' : 'warning'}
                              label={
                                draft.api.asr_api_key_configured
                                  ? '识别 Key 已保存'
                                  : '需填识别 Key'
                              }
                            />
                          )}
                        </HStack>

                        <Selector
                          label="识别方式"
                          options={ASR_MODE_OPTIONS}
                          value={draft.api.asr_mode}
                          width="100%"
                          onChange={(val) => {
                            if (val) {
                              setDraft((prev) => ({
                                ...prev,
                                api: { ...prev.api, asr_mode: val as AsrRuntimeMode },
                              }));
                            }
                          }}
                        />

                        {draft.api.asr_mode === 'cloud_light_fallback' ? (
                          <>
                            <Selector
                              label="云端兜底方案"
                              options={ASR_ENDPOINT_PRESETS.map((p) => ({
                                value: p.id,
                                label: p.label,
                                description: p.description,
                              }))}
                              value={selectedAsrPresetId}
                              width="100%"
                              onChange={handleAsrPresetChange}
                            />

                            <TextInput
                              type="password"
                              label="语音识别 API Key（本机加密保存）"
                              value={asrApiKeyInput}
                              placeholder={
                                draft.api.asr_api_key_configured
                                  ? '••••••••（已保存，留空则保持不变）'
                                  : '填入硅基流动（或所选服务商）API Key'
                              }
                              width="100%"
                              onChange={setAsrApiKeyInput}
                            />
                          </>
                        ) : (
                          <Text type="supporting" size="sm">
                            当前使用纯本地离线识别，无需联网与 API Key。
                          </Text>
                        )}
                      </VStack>
                    </Card>
                  </VStack>
                )}

                {activeTab === 'voice' && (
                  <VStack gap={4}>
                    {/* Moved Movie Subtitle Section */}
                    <Card variant="muted" padding={3}>
                      <VStack gap={3}>
                        <HStack justify="between" align="center" wrap="wrap" gap={2}>
                          <Text type="large" weight="semibold">
                            游戏内电影字幕
                          </Text>
                          <HStack gap={1.5} align="center">
                            <Button
                              variant="secondary"
                              size="sm"
                              label="预览字幕"
                              onClick={onPreviewSubtitle}
                            />
                            <Button
                              variant="ghost"
                              size="sm"
                              label="重置"
                              onClick={onResetSubtitleStyle}
                            />
                          </HStack>
                        </HStack>

                        <Switch
                          label="开启屏幕底部居中电影字幕（鼠标穿透 · 需游戏无边框窗口）"
                          value={subtitleEnabled}
                          labelPosition="start"
                          labelSpacing="spread"
                          width="100%"
                          onChange={() => onToggleSubtitle()}
                        />

                        <HStack gap={3} wrap="wrap" align="center">
                          <label className="gm-sub-ctrl">
                            <span>字号</span>
                            <input
                              className="gm-sub-slider"
                              type="range"
                              min={14}
                              max={28}
                              step={1}
                              value={subtitleStyle.fontSize}
                              onChange={(e) =>
                                onSubtitleStyleChange({
                                  ...subtitleStyle,
                                  fontSize: Number(e.target.value),
                                })
                              }
                            />
                            <span>{subtitleStyle.fontSize}px</span>
                          </label>

                          <div className="gm-sub-ctrl">
                            <span>粗细</span>
                            {[
                              { w: 300, label: '细' },
                              { w: 400, label: '常规' },
                              { w: 500, label: '粗' },
                            ].map((opt) => (
                              <button
                                key={opt.w}
                                type="button"
                                className={`gm-sub-weight-btn ${subtitleStyle.fontWeight === opt.w ? 'is-active' : ''}`}
                                onClick={() =>
                                  onSubtitleStyleChange({
                                    ...subtitleStyle,
                                    fontWeight: opt.w,
                                  })
                                }
                              >
                                {opt.label}
                              </button>
                            ))}
                          </div>

                          <label className="gm-sub-ctrl">
                            <span>文字透明</span>
                            <input
                              className="gm-sub-slider"
                              type="range"
                              min={35}
                              max={100}
                              step={5}
                              value={subtitleStyle.opacity}
                              onChange={(e) =>
                                onSubtitleStyleChange({
                                  ...subtitleStyle,
                                  opacity: Number(e.target.value),
                                })
                              }
                            />
                            <span>{subtitleStyle.opacity}%</span>
                          </label>

                          <label className="gm-sub-ctrl">
                            <span>底边距</span>
                            <input
                              className="gm-sub-slider"
                              type="range"
                              min={16}
                              max={240}
                              step={4}
                              value={subtitleStyle.bottomOffset}
                              onChange={(e) =>
                                onSubtitleStyleChange({
                                  ...subtitleStyle,
                                  bottomOffset: Number(e.target.value),
                                })
                              }
                            />
                            <span>{subtitleStyle.bottomOffset}px</span>
                          </label>

                          <label className="gm-sub-ctrl">
                            <span>底色</span>
                            <input
                              className="gm-sub-slider"
                              type="range"
                              min={0}
                              max={80}
                              step={5}
                              value={subtitleStyle.bgOpacity}
                              onChange={(e) =>
                                onSubtitleStyleChange({
                                  ...subtitleStyle,
                                  bgOpacity: Number(e.target.value),
                                })
                              }
                            />
                            <span>{subtitleStyle.bgOpacity}%</span>
                          </label>
                        </HStack>
                      </VStack>
                    </Card>

                    {/* Simplified TTS Engine Config */}
                    <Card variant="muted" padding={3}>
                      <VStack gap={3}>
                        <HStack justify="between" align="center">
                          <Text type="large" weight="semibold">
                            角色语音引擎
                          </Text>
                          {(activeTtsProvider === 'fish-tts' ||
                            activeTtsProvider === 'mimo-tts' ||
                            activeTtsProvider === 'minimax-tts' ||
                            activeTtsProvider === 'openai-tts') && (
                            <Badge
                              variant={
                                isSameSavedTtsProvider && draft.api.tts_api_key_configured
                                  ? 'success'
                                  : 'warning'
                              }
                              label={
                                isSameSavedTtsProvider && draft.api.tts_api_key_configured
                                  ? '语音 Key 已保存'
                                  : '需填语音 Key'
                              }
                            />
                          )}
                        </HStack>

                        {lastTtsNotice && (
                          <Text size="xsm" weight="medium">
                            ⚠ {lastTtsNotice}
                          </Text>
                        )}

                        <Selector
                          label="语音引擎"
                          options={TTS_OPTIONS}
                          value={activeTtsProvider}
                          width="100%"
                          onChange={(val) => {
                            if (!val) return;
                            setTtsApiKeyInput('');
                            setDraft((prev) => {
                              const nextApi = { ...prev.api, tts_provider: val };
                              if (val === 'fish-tts') {
                                nextApi.tts_base_url = '';
                                nextApi.tts_model = 's2.1-pro-free';
                                if (nextApi.tts_voice.startsWith('zh-')) {
                                  nextApi.tts_voice = 'auto';
                                }
                              } else if (val === 'mimo-tts') {
                                nextApi.tts_base_url = '';
                                nextApi.tts_model = 'mimo-v2.5-tts-voiceclone';
                              } else if (val === 'minimax-tts') {
                                nextApi.tts_base_url = 'https://api.minimaxi.com/v1';
                                nextApi.tts_model = 'speech-2.8-turbo';
                                if (nextApi.tts_voice.startsWith('zh-')) {
                                  nextApi.tts_voice = 'auto';
                                }
                              } else if (val === 'openai-tts') {
                                if (!nextApi.tts_base_url) {
                                  nextApi.tts_base_url = 'https://api.siliconflow.cn/v1';
                                }
                                if (!nextApi.tts_model) {
                                  nextApi.tts_model = 'FunAudioLLM/CosyVoice2-0.5B';
                                }
                              }
                              return { ...prev, api: nextApi };
                            });
                          }}
                        />

                        {activeTtsProvider === 'fish-tts' && (
                          <>
                            <TextInput
                              type="password"
                              label="Fish Audio API Key（留空保持已有 Key）"
                              value={ttsApiKeyInput}
                              placeholder={
                                isSameSavedTtsProvider && draft.api.tts_api_key_configured
                                  ? '••••••••（已保存）'
                                  : '填入 Fish Audio API Key'
                              }
                              width="100%"
                              onChange={setTtsApiKeyInput}
                            />

                            {roleFishOptions.length > 0 && (
                              <Selector
                                label={`${activeCharacter.name} 预置音色`}
                                options={[
                                  ...roleFishOptions.map((o) => ({
                                    value: o.id,
                                    label: o.label,
                                  })),
                                  {
                                    value: 'auto',
                                    label: '使用内置声线母带',
                                  },
                                ]}
                                value={
                                  (draft.api.character_voice_overrides?.[activeTone] ?? '').trim() ||
                                  defaultFishRefId ||
                                  'auto'
                                }
                                width="100%"
                                onChange={(val) => {
                                  if (!val) return;
                                  setDraft((prev) => ({
                                    ...prev,
                                    api: {
                                      ...prev.api,
                                      character_voice_overrides: {
                                        ...(prev.api.character_voice_overrides ?? {}),
                                        [activeTone]: val,
                                      },
                                    },
                                  }));
                                }}
                              />
                            )}
                          </>
                        )}

                        {activeTtsProvider === 'mimo-tts' && (
                          <>
                            <TextInput
                              type="password"
                              label="小米 MiMo API Key（留空保持已有 Key）"
                              value={ttsApiKeyInput}
                              placeholder={
                                draft.api.tts_api_key_configured
                                  ? '••••••••（已保存）'
                                  : '填入 sk-... 或 tp-... 小米开放平台 Key'
                              }
                              width="100%"
                              onChange={setTtsApiKeyInput}
                            />
                            <Text type="supporting" size="xsm">
                              {currentRoleHasMaster
                                ? `${activeCharacter.name} 已匹配内置声线母带`
                                : `${activeCharacter.name} 当前使用默认声线`}
                            </Text>
                          </>
                        )}

                        {activeTtsProvider === 'minimax-tts' && (
                          <>
                            <Selector
                              label="MiniMax 音色预设"
                              options={MINIMAX_VOICE_OPTIONS}
                              value={
                                MINIMAX_VOICE_OPTIONS.some((o) => o.value === draft.api.tts_voice)
                                  ? draft.api.tts_voice
                                  : 'auto'
                              }
                              width="100%"
                              onChange={(val) => {
                                if (val) {
                                  setDraft((prev) => ({
                                    ...prev,
                                    api: { ...prev.api, tts_voice: val },
                                  }));
                                }
                              }}
                            />
                            <TextInput
                              type="password"
                              label="MiniMax API Key"
                              value={ttsApiKeyInput}
                              placeholder={
                                draft.api.tts_api_key_configured
                                  ? '••••••••（已保存）'
                                  : '填入 MiniMax 开放平台 API Key'
                              }
                              width="100%"
                              onChange={setTtsApiKeyInput}
                            />
                          </>
                        )}

                        {activeTtsProvider === 'edge-tts' && (
                          <Selector
                            label="Edge 中文音色"
                            options={EDGE_VOICE_OPTIONS}
                            value={
                              EDGE_VOICE_OPTIONS.some((o) => o.value === draft.api.tts_voice)
                                ? draft.api.tts_voice
                                : 'auto'
                            }
                            width="100%"
                            onChange={(val) => {
                              if (val) {
                                setDraft((prev) => ({
                                  ...prev,
                                  api: { ...prev.api, tts_voice: val },
                                }));
                              }
                            }}
                          />
                        )}

                        {activeTtsProvider === 'openai-tts' && (
                          <>
                            <Selector
                              label="语音服务商"
                              options={OPENAI_TTS_PRESETS.map((p) => ({
                                value: p.id,
                                label: p.label,
                              }))}
                              value={selectedOpenAiTtsPresetId}
                              width="100%"
                              onChange={handleOpenAiTtsPresetChange}
                            />
                            <TextInput
                              type="password"
                              label="语音服务 API Key"
                              value={ttsApiKeyInput}
                              placeholder={
                                draft.api.tts_api_key_configured
                                  ? '••••••••（已保存）'
                                  : '填入硅基流动或 OpenAI API Key'
                              }
                              width="100%"
                              onChange={setTtsApiKeyInput}
                            />
                          </>
                        )}

                        {activeTtsProvider === 'local-sapi' && (
                          <Text type="supporting" size="sm">
                            使用系统自带离线语音，无需联网与 Key。
                          </Text>
                        )}
                      </VStack>
                    </Card>
                  </VStack>
                )}

                {activeTab === 'safety' && (
                  <VStack gap={4}>
                    <Text type="large" weight="semibold">
                      反作弊与安全边界
                    </Text>

                    <Switch
                      label="强竞技 PvP 游戏启动时自动休眠"
                      description="检测到竞技网游进程后立刻暂停截屏与后台监控，严守公平底线"
                      value={draft.save.pvp_auto_sleep_enabled}
                      labelPosition="start"
                      labelSpacing="spread"
                      width="100%"
                      onChange={(checked) =>
                        setDraft((prev) => ({
                          ...prev,
                          save: { ...prev.save, pvp_auto_sleep_enabled: checked },
                        }))
                      }
                    />

                    <Card variant="muted" padding={3}>
                      <VStack gap={2}>
                        <Text type="label">内置 PvP 自动休眠保护进程</Text>
                        <HStack gap={1.5} wrap="wrap">
                          {PVP_PROTECTED_PROCESSES.map((proc) => (
                            <Token key={proc} size="sm" color="red" label={proc} />
                          ))}
                        </HStack>
                      </VStack>
                    </Card>

                    <Card variant="muted" padding={3}>
                      <VStack gap={1.5}>
                        <Text type="label">安全承诺</Text>
                        <Text type="supporting" size="sm">
                          1. 普通用户权限运行（无提权），仅在《艾尔登法环》离线 Mod 环境伴随。
                        </Text>
                        <Text type="supporting" size="sm">
                          2. 不抢占显卡显存运行本地语音模型，不影响游戏帧率表现。
                        </Text>
                      </VStack>
                    </Card>
                  </VStack>
                )}
              </LayoutContent>
            }
          />
        </div>

        <Divider />

        <HStack justify="end" gap={2} padding={3}>
          <Button variant="ghost" label="取消" onClick={() => onOpenChange(false)} />
          <Button
            variant="primary"
            label="保存设置"
            isLoading={saving}
            onClick={handleConfirmSave}
          />
        </HStack>
      </VStack>
    </Dialog>
  );
}
