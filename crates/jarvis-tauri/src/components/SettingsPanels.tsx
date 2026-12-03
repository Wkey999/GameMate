import {
  Badge,
  Banner,
  Button,
  Card,
  Dialog,
  DialogHeader,
  Divider,
  Heading,
  HStack,
  Selector,
  Slider,
  Switch,
  Text,
  TextInput,
  Token,
  VStack,
} from '@astryxdesign/core';
import { useEffect, useRef, useState } from 'react';
import { useAppearance, type ThemePreference } from '../theme/ThemeProvider';
import { isTauri } from '../theme/native';
import { ABOUT_CONTENT } from '../data/aboutContent';
import sponsorQr from '../assets/sponsor-qr.jpg';
import type { SubtitleStyleConfig } from '../services/coreBridge';
import { deleteLocalSongEntry, dispatchCoreCommand, initLocalSongsTemplate, inspectLocalSongs, openLocalSongsDir, pickAndImportLocalSongAudio, saveLocalSongEntry } from '../services/coreBridge';
import type { AdvancedSettings, AppUpdateInfo, AsrRuntimeMode, AudioConfig, LocalSongLibraryInfo, LocalSongSummary, LocalSongUpsertRequest, SnapshotStatus } from '../types/protocol';

function LocalSongEditor({ song, existingIds, onSaved, onClose }: {
  song: LocalSongSummary | null;
  existingIds: string[];
  onSaved: (library: LocalSongLibraryInfo) => void;
  onClose: () => void;
}) {
  const [entry, setEntry] = useState<LocalSongUpsertRequest>(() => ({
    id: song?.id ?? '', title: song?.title ?? '', aliases: song?.aliases ?? [],
    default_file: song?.default_file ?? '', intro_line: song?.intro_line ?? '',
    easter_egg_triggers: song?.easter_egg_triggers ?? [], game_filter: song?.game_filter ?? [],
    cooldown_secs: song?.cooldown_secs ?? 240,
    passive_death_trigger_at: song?.passive_death_trigger_at ?? null,
    passive_intro_line: song?.passive_intro_line ?? '',
  }));
  const [aliases, setAliases] = useState(entry.aliases.join('、'));
  const [triggers, setTriggers] = useState(entry.easter_egg_triggers.join('、'));
  const [cooldown, setCooldown] = useState(String(entry.cooldown_secs));
  const [deaths, setDeaths] = useState(entry.passive_death_trigger_at ? String(entry.passive_death_trigger_at) : '');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const gameOptions = [
    { value: '', label: '不限' },
    { value: 'elden_ring', label: '艾尔登法环' },
    { value: 'wuthering_waves', label: '鸣潮' },
  ];
  const gameValue = entry.game_filter.length === 0 ? ''
    : entry.game_filter.length === 1 && gameOptions.some((option) => option.value === entry.game_filter[0])
      ? entry.game_filter[0] : '__existing';
  if (gameValue === '__existing') gameOptions.push({ value: '__existing', label: `保留现有过滤：${entry.game_filter.join('、')}` });

  function close(open: boolean) { if (!open && !busy) onClose(); }
  function splitItems(value: string) {
    return [...new Set(value.split(/[,，、]/).map((item) => item.trim()).filter(Boolean))];
  }
  async function save() {
    setNotice('');
    const id = entry.id.trim();
    if (!/^[a-zA-Z0-9_-]+$/.test(id)) { setNotice('标识只能包含英文字母、数字、下划线和连字符。'); return; }
    if (!song && existingIds.includes(id)) { setNotice('该标识已存在，请使用其他标识或编辑原曲目。'); return; }
    if (!entry.title.trim()) { setNotice('请填写曲目标题。'); return; }
    const cooldownSecs = Number(cooldown);
    const deathCount = Number(deaths);
    if (!/^\d+$/.test(cooldown) || !Number.isSafeInteger(cooldownSecs)) {
      setNotice('冷却秒数必须为非负整数。'); return;
    }
    if ((deaths !== '' && !/^\d+$/.test(deaths)) || !Number.isInteger(deathCount) || deathCount > 4_294_967_295) {
      setNotice('连死触发次数须为 0 到 4294967295 的整数，留空或 0 关闭。'); return;
    }
    setBusy(true);
    try {
      onSaved(await saveLocalSongEntry({
        ...entry, id, aliases: splitItems(aliases), easter_egg_triggers: splitItems(triggers),
        cooldown_secs: cooldownSecs, passive_death_trigger_at: deathCount || null,
      }));
    } catch (error) { setNotice(String(error)); }
    finally { setBusy(false); }
  }

  return (
    <Dialog isOpen onOpenChange={close} purpose={busy ? 'required' : 'form'} width="min(90vw, 44rem)"
      style={{ background: 'var(--gm-glass-card-solid)' }}>
      <VStack gap={3}>
        <DialogHeader title={song ? '编辑曲目' : '新增曲目'} onOpenChange={busy ? undefined : close} />
        <TextInput label="标题" value={entry.title} isRequired isDisabled={busy} onChange={(title) => setEntry({ ...entry, title })} />
        <TextInput label="标识 id" value={entry.id} isRequired isReadOnly={!!song} isDisabled={busy}
          description={song ? '已有曲目的标识只读，避免误改。' : '使用唯一的英文标识，例如 my_song；允许字母、数字、下划线和连字符。'}
          onChange={(id) => setEntry({ ...entry, id })} />
        <HStack gap={2} align="end" wrap="wrap">
          <TextInput label="音频文件名 default_file" value={entry.default_file} isDisabled={busy}
            description="填写纯文件名；留空时按标识查找音频。" onChange={(default_file) => setEntry({ ...entry, default_file })} />
          <Button label="选择并导入本地 MP3/WAV" isDisabled={busy} onClick={() => {
            setBusy(true); setNotice('');
            void pickAndImportLocalSongAudio().then((file) => {
              if (file) { setEntry((prev) => ({ ...prev, default_file: file })); setNotice(`已导入：${file}`); }
            }, (error) => setNotice(String(error))).finally(() => setBusy(false));
          }} />
        </HStack>
        <Text type="supporting" size="xsm">音频导入到自定义或用户歌单目录；取消编辑会保留已导入的音频。</Text>
        <TextInput label="点歌别名 aliases" value={aliases} description="使用逗号或顿号分隔。" isDisabled={busy} onChange={setAliases} />
        <TextInput label="隐藏暗号 easter_egg_triggers" value={triggers} description="使用逗号或顿号分隔。" isDisabled={busy} onChange={setTriggers} />
        <Selector label="游戏过滤" options={gameOptions} value={gameValue} isDisabled={busy} width="100%"
          onChange={(game) => { if (game !== '__existing') setEntry({ ...entry, game_filter: game ? [game] : [] }); }} />
        <TextInput label="冷却秒数" value={cooldown} inputMode="numeric" isDisabled={busy} description="0 使用默认冷却（240 秒）。" onChange={setCooldown} />
        <TextInput label="法环连死触发次数" value={deaths} inputMode="numeric" description="留空或 0 表示关闭。" isDisabled={busy} onChange={setDeaths} />
        <TextInput label="普通开场白 intro_line" value={entry.intro_line} isDisabled={busy} onChange={(intro_line) => setEntry({ ...entry, intro_line })} />
        <TextInput label="被动开场白 passive_intro_line" value={entry.passive_intro_line} isDisabled={busy} onChange={(passive_intro_line) => setEntry({ ...entry, passive_intro_line })} />
        {notice && <Text size="sm" role="status">{notice}</Text>}
        <HStack gap={2} justify="end">
          <Button label="取消" isDisabled={busy} onClick={onClose} />
          <Button label="保存曲目" variant="primary" isLoading={busy} onClick={() => void save()} />
        </HStack>
      </VStack>
    </Dialog>
  );
}

interface AboutPanelProps {
  appVersion: string | null;
  updateInfo?: AppUpdateInfo | null;
  checkingUpdate?: boolean;
  updateNotice?: string;
  onCheckUpdate?: () => void;
  onOpenRepo?: () => void;
}

export function AboutPanel({ appVersion, updateInfo, checkingUpdate, updateNotice, onCheckUpdate, onOpenRepo }: AboutPanelProps) {
  const [sponsorOpen, setSponsorOpen] = useState(false);
  const sponsorTimer = useRef<number | null>(null);
  const openSponsor = () => {
    if (sponsorTimer.current !== null) window.clearTimeout(sponsorTimer.current);
    sponsorTimer.current = window.setTimeout(() => setSponsorOpen(true), 300);
  };
  const closeSponsor = () => {
    if (sponsorTimer.current !== null) { window.clearTimeout(sponsorTimer.current); sponsorTimer.current = null; }
    setSponsorOpen(false);
  };
  useEffect(() => () => {
    if (sponsorTimer.current !== null) window.clearTimeout(sponsorTimer.current);
  }, []);
  return (
    <Card padding={3}>
      <VStack gap={2}>
        <HStack gap={2} align="center" wrap="wrap">
          <Heading level={3}>{ABOUT_CONTENT.title}</Heading>
          <Badge variant="neutral" label={`v${appVersion ?? '—'}`} />
          {updateInfo?.has_update && <Badge variant="success" label={`新版 v${updateInfo.latest_version}`} />}
        </HStack>
        <Text type="supporting">{ABOUT_CONTENT.subtitle}</Text>
        <HStack gap={2} wrap="wrap">
          <Button label="检查更新" isLoading={checkingUpdate} isDisabled={!onCheckUpdate} onClick={onCheckUpdate} />
          <Button label="GitHub 仓库" isDisabled={!onOpenRepo} onClick={onOpenRepo} />
        </HStack>
        {updateNotice && <Text size="sm" role="status">{updateNotice}</Text>}
        <Divider />
        <Heading level={4}>{ABOUT_CONTENT.storyHeading}</Heading>
        {ABOUT_CONTENT.storyParagraphs.map((paragraph, index) => (
          <Text key={index} as="p" style={{ whiteSpace: 'pre-wrap' }}>{paragraph}</Text>
        ))}
        <span
          style={{ position: 'relative', display: 'inline-block', width: 'fit-content' }}
          onMouseEnter={openSponsor}
          onMouseLeave={closeSponsor}
        >
          <Text
            as="span"
            size="sm"
            style={{ cursor: 'help', textDecoration: 'underline dotted', textUnderlineOffset: 3 }}
          >
            {ABOUT_CONTENT.sponsorTrigger}
          </Text>
          {sponsorOpen && (
            <div
              style={{
                position: 'absolute',
                bottom: 'calc(100% + 10px)',
                left: 0,
                zIndex: 30,
                width: 300,
                filter: 'drop-shadow(0 6px 16px rgba(0, 0, 0, 0.25))',
              }}
            >
              <Card padding={3}>
                <VStack gap={2} align="center">
                  <img
                    src={sponsorQr}
                    alt={ABOUT_CONTENT.sponsorQrAlt}
                    width={180}
                    style={{ borderRadius: 10, display: 'block' }}
                  />
                  {ABOUT_CONTENT.sponsorLines.map((line, index) => (
                    <Text key={index} size="sm" style={{ whiteSpace: 'pre-wrap', textAlign: 'center' }}>{line}</Text>
                  ))}
                </VStack>
              </Card>
            </div>
          )}
        </span>
        <Divider />
        <Heading level={4}>{ABOUT_CONTENT.creditsHeading}</Heading>
        {ABOUT_CONTENT.creditsParagraphs.map((paragraph, index) => (
          <Text key={index} as="p" style={{ whiteSpace: 'pre-wrap' }}>{paragraph}</Text>
        ))}
        <Divider />
        <Text type="supporting" size="sm">{ABOUT_CONTENT.footerNote}</Text>
      </VStack>
    </Card>
  );
}

const THEME_PREFERENCE_OPTIONS = [
  { value: 'dark', label: '夜间 · Obsidian（默认）' },
  { value: 'light', label: '白天 · Porcelain' },
  { value: 'auto', label: '跟随系统' },
];

export function AppearanceSettingsPanel() {
  const { preferences, setTheme, setEffects } = useAppearance();

  return (
    <Card padding={4}>
      <VStack gap={4}>
        <VStack gap={0.5}>
          <Heading level={4}>外观</Heading>
          <Text type="supporting" size="sm">
            白天 / 夜间主题即时切换；选择「跟随系统」时随 Windows 深浅色设置自动变化。
          </Text>
        </VStack>

        <Selector
          label="主题"
          options={THEME_PREFERENCE_OPTIONS}
          value={preferences.theme}
          width="100%"
          onChange={(val) => {
            if (val) {
              setTheme(val as ThemePreference);
            }
          }}
        />

        <VStack gap={3}>
          <Text type="label">性能与效果</Text>
          <Switch
            label="游戏运行时自动降低透明效果"
            description="检测到 GameMate 支持的游戏后，界面自动切换为实色并关闭模糊。退出游戏后恢复。"
            value={preferences.autoDegrade}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              setEffects({
                reduceTransparency: preferences.reduceTransparency,
                autoDegrade: checked,
              })
            }
          />
          <Switch
            label="减少透明效果"
            description="任何时候都使用实色界面（不模糊、无色斑），适合低端显卡或远程桌面"
            value={preferences.reduceTransparency}
            labelPosition="start"
            labelSpacing="spread"
            width="100%"
            onChange={(checked) =>
              setEffects({
                reduceTransparency: checked,
                autoDegrade: preferences.autoDegrade,
              })
            }
          />
        </VStack>
      </VStack>
    </Card>
  );
}

export const EDGE_VOICE_OPTIONS = [
  { value: 'auto', label: '随角色自动匹配（推荐）' },
  { value: 'zh-CN-XiaoyiNeural', label: '晓艺（活泼少女）' },
  { value: 'zh-CN-XiaoxiaoNeural', label: '晓晓（温暖女声）' },
  { value: 'zh-TW-HsiaoChenNeural', label: '晓臻（温润女声）' },
  { value: 'zh-TW-HsiaoYuNeural', label: '晓雨（轻柔气声）' },
  { value: 'zh-CN-YunxiNeural', label: '云希（清亮男声）' },
  { value: 'zh-CN-YunyangNeural', label: '云扬（沉稳男声）' },
];

export const MINIMAX_VOICE_OPTIONS = [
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

const ASR_MODE_OPTIONS = [
  {
    value: 'cloud_light_fallback',
    label: '本地优先，云端兜底',
    description: '后台预热 SenseVoice，本地未就绪或识别失败时才上传录音',
  },
  {
    value: 'local_cpu_low_priority',
    label: '本地离线识别',
    description: '无需联网与 Key，全本地运行',
  },
  {
    value: 'cloud_only',
    label: '仅云端识别',
    description: '将检测到的语音发送给所选服务商，不加载本地识别模型',
  },
];

const ASR_ENDPOINT_PRESETS = [
  {
    id: 'siliconflow',
    label: '硅基流动 SenseVoice（推荐）',
    description: 'SenseVoiceSmall 中文语音识别',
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

const TTS_OPTIONS = [
  {
    value: 'fish-tts',
    label: 'Fish Audio（角色声线克隆推荐）',
    description: '内置角色声线，连接失败时使用 Windows 离线语音',
  },
  {
    value: 'mimo-tts',
    label: '小米 MiMo 语音',
    description: '内置预置声线克隆',
  },
  {
    value: 'edge-tts',
    label: 'Edge 免费语音（不推荐，仅作保底）',
    description: '免 Key 能出声，但没有角色感：只建议在没配声线时临时顶上',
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

const PVP_PROTECTED_PROCESSES = [
  'r5apex.exe (Apex Legends)',
  'cs2.exe (CS2)',
  'VALORANT-Win64-Shipping.exe',
  'TslGame.exe (PUBG)',
  'Overwatch.exe (守望先锋)',
  'League of Legends.exe (英雄联盟)',
];

function detectAsrPresetId(baseUrl: string): string {
  const normalized = baseUrl.trim().replace(/\/+$/, '').toLowerCase();
  const matched = ASR_ENDPOINT_PRESETS.find((p) => p.baseUrl.toLowerCase() === normalized);
  return matched ? matched.id : 'siliconflow';
}

function detectOpenAiTtsPresetId(baseUrl: string): string {
  const normalized = baseUrl.trim().replace(/\/+$/, '').toLowerCase();
  const matched = OPENAI_TTS_PRESETS.find((p) => p.baseUrl.toLowerCase() === normalized);
  return matched ? matched.id : 'siliconflow';
}

export function normalizeTtsProvider(raw: string): string {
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

export type SaveSettingsHandler = (
  settings: AdvancedSettings,
  newApiKey: string | null,
  newTtsApiKey: string | null,
  newAsrApiKey: string | null,
) => Promise<boolean>;

interface ModelsAndVoicePanelProps {
  status: SnapshotStatus;
  onAudioChange: (next: AudioConfig) => void;
  onInterruptSpeech: () => void;
  onSaveSettings: SaveSettingsHandler;
  onSavePlayerPreferences: (preferences: string) => Promise<boolean>;
  onOpenApiKey: (provider: 'deepseek' | 'siliconflow' | 'fishaudio') => void;
}

const CHAT_MODEL_PRESETS = [
  { label: 'DeepSeek 官方 API', baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-flash' },
  { label: '硅基流动 API（支持代金券）', baseUrl: 'https://api.siliconflow.cn/v1', model: 'deepseek-ai/DeepSeek-V4.1-Flash' },
];

const KEY_SHORTCUTS: { id: 'deepseek' | 'siliconflow' | 'fishaudio'; label: string; hint: string }[] = [
  { id: 'deepseek', label: 'DeepSeek', hint: '后台大模型' },
  { id: 'siliconflow', label: '硅基流动', hint: '后台大模型 / 语音识别' },
  { id: 'fishaudio', label: 'Fish Audio', hint: '角色声线' },
];

export function ModelsAndVoicePanel({
  status,
  onAudioChange,
  onInterruptSpeech,
  onSaveSettings,
  onSavePlayerPreferences,
  onOpenApiKey,
}: ModelsAndVoicePanelProps) {
  const initialSettings = status.advanced_settings;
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
  const [savedFlag, setSavedFlag] = useState(false);
  const savedPreferences = initialSettings.player_preferences ?? '';
  const [preferences, setPreferences] = useState(savedPreferences);
  const [savingPreferences, setSavingPreferences] = useState(false);
  const [songLibrary, setSongLibrary] = useState<LocalSongLibraryInfo | null>(null);
  const [songNotice, setSongNotice] = useState('');
  const [songBusy, setSongBusy] = useState(false);
  const [editingSong, setEditingSong] = useState<LocalSongSummary | null | undefined>(undefined);
  const [deletingSong, setDeletingSong] = useState<LocalSongSummary | null>(null);
  const [bgmVolume, setBgmVolume] = useState(status.audio_config.bgm_volume_percent ?? 28);
  const songCatalogLabel = songLibrary?.catalog_error ? 'songs.json 解析失败'
    : !songLibrary?.catalog_exists && !songLibrary?.songs.length ? '未发现 songs.json'
    : songLibrary?.fallback_filename_mode || !songLibrary?.catalog_exists ? '按文件名读取（未发现 songs.json）'
    : 'songs.json 已加载';

  useEffect(() => {
    setBgmVolume(status.audio_config.bgm_volume_percent ?? 28);
  }, [status.audio_config.bgm_volume_percent]);

  useEffect(() => {
    let active = true;
    void inspectLocalSongs().then((info) => { if (active) setSongLibrary(info); }, () => {
      if (active) setSongNotice('读取歌单失败，可点击刷新重试。');
    });
    return () => { active = false; };
  }, [status.persona_config.tone]);

  async function songAction(action: () => Promise<void>) {
    setSongBusy(true);
    setSongNotice('');
    try { await action(); }
    catch (error) { setSongNotice(`歌单操作未完成：${String(error)}`); }
    finally { setSongBusy(false); }
  }

  useEffect(() => {
    setPreferences(savedPreferences);
  }, [savedPreferences]);

  useEffect(() => {
    setDraft({
      ...initialSettings,
      api: {
        ...initialSettings.api,
        tts_provider: normalizeTtsProvider(initialSettings.api.tts_provider),
      },
    });
    setSelectedAsrPresetId(detectAsrPresetId(initialSettings.api.asr_base_url));
    setSelectedOpenAiTtsPresetId(detectOpenAiTtsPresetId(initialSettings.api.tts_base_url));
  }, [initialSettings]);

  const activeTtsProvider = normalizeTtsProvider(draft.api.tts_provider);
  const isSameSavedTtsProvider =
    normalizeTtsProvider(initialSettings.api.tts_provider) === activeTtsProvider;
  const isSameSavedChatProvider = draft.api.base_url === initialSettings.api.base_url;
  const usesSiliconFlow = draft.api.base_url === 'https://api.siliconflow.cn/v1';
  const chatKeySaved = isSameSavedChatProvider && initialSettings.api.api_key_configured;

  function handleChatProviderChange(baseUrl: string | null) {
    const preset = CHAT_MODEL_PRESETS.find((item) => item.baseUrl === baseUrl);
    if (!preset || preset.baseUrl === draft.api.base_url) return;
    setApiKeyInput('');
    setDraft((prev) => ({
      ...prev,
      api: { ...prev.api, base_url: preset.baseUrl, vision_model: preset.model },
    }));
  }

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
    setSavedFlag(false);
    try {
      const stripMasked = (raw: string): string | null => {
        const t = raw.trim();
        if (!t || /^[•*·]+$/.test(t)) return null;
        return t;
      };
      const saved = await onSaveSettings(
        draft,
        stripMasked(apiKeyInput),
        stripMasked(ttsApiKeyInput),
        stripMasked(asrApiKeyInput),
      );
      if (!saved) return;
      setApiKeyInput('');
      setTtsApiKeyInput('');
      setAsrApiKeyInput('');
      setSavedFlag(true);
      window.setTimeout(() => setSavedFlag(false), 2500);
    } finally {
      setSaving(false);
    }
  }

  return (
    <VStack gap={4}>
      <HStack justify="between" align="center" wrap="wrap" gap={2}>
        <VStack gap={0.5}>
          <Heading level={4}>模型与语音配置</Heading>
          <Text type="supporting" size="sm">
            集中配置后台大模型、语音识别与语音合成引擎（各角色独立预设可在「搭档大厅」右下角选择）
          </Text>
        </VStack>
        <HStack gap={2} align="center">
          {savedFlag && <Badge variant="success" label="已保存 ✓" />}
          <Button
            variant="primary"
            label="保存配置"
            isLoading={saving}
            onClick={handleConfirmSave}
          />
        </HStack>
      </HStack>

      <HStack gap={1} wrap="wrap" align="center">
        <Text type="supporting" size="xsm">还没有 Key？一键去拿：</Text>
        {KEY_SHORTCUTS.map((item) => (
          <Button
            key={item.id}
            variant="ghost"
            size="sm"
            label={`${item.label}（${item.hint}）↗`}
            onClick={() => onOpenApiKey(item.id)}
          />
        ))}
      </HStack>

      {/* 1. 后台大模型 */}
      <Card padding={4}>
        <VStack gap={2}>
          <HStack justify="between" align="center">
            <Heading level={4}>后台大模型 · DeepSeek V4.1 Flash</Heading>
            {isSameSavedChatProvider && (
              <Badge
                variant={chatKeySaved ? 'success' : 'warning'}
                label={chatKeySaved ? 'API Key 已加密保存' : '尚未填写 API Key'}
              />
            )}
          </HStack>
          <Selector
            label="后台大模型服务商"
            options={CHAT_MODEL_PRESETS.map(({ baseUrl, label }) => ({ value: baseUrl, label }))}
            value={draft.api.base_url}
            onChange={handleChatProviderChange}
            width="100%"
          />
          <Text type="supporting" size="xsm">
            {usesSiliconFlow
              ? '使用硅基流动账号的 API Key。已领取的 16 元通用券会自动优先抵扣符合条件的用量，余额为 0 也可先用券。券用完或过期后，按平台账户余额和计费规则结算。'
              : '使用 DeepSeek 官方账号的 API Key。对话和识图按 DeepSeek 官方账户计费，硅基流动的代金券仅适用于硅基流动的用量。'}
          </Text>
          {usesSiliconFlow && (
            <Text type="supporting" size="xsm">
              通用联网查证仍通过 DeepSeek 官方 API，需单独配置官方 Key，并由 DeepSeek 官方结算。
            </Text>
          )}
          <TextInput
            type="password"
            label={usesSiliconFlow ? '硅基流动 API Key' : '大模型 API Key'}
            value={apiKeyInput}
            placeholder={
              chatKeySaved ? '••••••••（已保存）' : '填写所选平台的 API Key'
            }
            description="两家 Key 分开加密保存在本机。留空会使用所选平台已保存的 Key。"
            width="100%"
            onChange={setApiKeyInput}
          />
        </VStack>
      </Card>

      {/* 2. 语音识别（ASR） */}
      <Card padding={4}>
        <VStack gap={3}>
          <HStack justify="between" align="center">
            <HStack gap={1.5} align="center">
              <Heading level={4}>语音识别（ASR）</Heading>
              <span
                title="本地模式开启语音伴随后会加载 SenseVoice。选择仅云端识别可跳过本地模型。"
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  width: '18px',
                  height: '18px',
                  borderRadius: '999px',
                  border: '1px solid var(--gm-border-strong)',
                  fontSize: '11px',
                  color: 'var(--gm-text-2)',
                  cursor: 'help',
                }}
              >
                ?
              </span>
            </HStack>
            {draft.api.asr_mode !== 'local_cpu_low_priority' && (
              <Badge
                variant={draft.api.asr_api_key_configured ? 'success' : 'warning'}
                label={draft.api.asr_api_key_configured ? '云端 Key 已保存' : '云端 Key 未保存'}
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

          {draft.api.asr_mode !== 'local_cpu_low_priority' ? (
            <>
              <Selector
                label="语音识别服务商"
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
              {draft.api.asr_mode === 'cloud_only' && (
                <Text type="supporting" size="sm">
                  录到的语音会上传到所选服务商。断网时可改用文字，或切回本地识别。
                </Text>
              )}
            </>
          ) : (
            <Text type="supporting" size="sm">
              当前使用纯本地离线识别，无需联网与 API Key。
            </Text>
          )}
        </VStack>
      </Card>

      {/* 3. 语音引擎（TTS） */}
      <Card padding={4}>
        <VStack gap={3}>
          <HStack justify="between" align="center">
            <Heading level={4}>语音引擎（TTS）</Heading>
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

          {status.last_tts_notice && (
            <Text size="xsm" weight="medium">
              ⚠ {status.last_tts_notice}
            </Text>
          )}

          <Selector
            label="语音合成引擎"
            options={TTS_OPTIONS}
            value={activeTtsProvider}
            width="100%"
            description="单个角色的音色预设可在「搭档大厅」右下角直接切换。"
            onChange={(val) => {
              if (!val) return;
              setTtsApiKeyInput('');
              setDraft((prev) => {
                const nextApi = { ...prev.api, tts_provider: val };
                if (val === 'fish-tts') {
                  nextApi.tts_base_url = '';
                  nextApi.tts_model = 's2.1-pro-free';
                  if (nextApi.tts_voice.startsWith('zh-')) nextApi.tts_voice = 'auto';
                } else if (val === 'mimo-tts') {
                  nextApi.tts_base_url = '';
                  nextApi.tts_model = 'mimo-v2.5-tts-voiceclone';
                } else if (val === 'minimax-tts') {
                  nextApi.tts_base_url = 'https://api.minimaxi.com/v1';
                  nextApi.tts_model = 'speech-2.8-turbo';
                  if (nextApi.tts_voice.startsWith('zh-')) nextApi.tts_voice = 'auto';
                } else if (val === 'openai-tts') {
                  if (!nextApi.tts_base_url) nextApi.tts_base_url = 'https://api.siliconflow.cn/v1';
                  if (!nextApi.tts_model) nextApi.tts_model = 'FunAudioLLM/CosyVoice2-0.5B';
                }
                return { ...prev, api: nextApi };
              });
            }}
          />

          {activeTtsProvider === 'fish-tts' && (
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
          )}

          {activeTtsProvider === 'mimo-tts' && (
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
          )}

          {activeTtsProvider === 'minimax-tts' && (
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
          )}

          {activeTtsProvider === 'openai-tts' && (
            <>
              <Selector
                label="语音服务商"
                options={OPENAI_TTS_PRESETS.map((p) => ({ value: p.id, label: p.label }))}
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

          {(activeTtsProvider === 'edge-tts' || activeTtsProvider === 'local-sapi') && (
            <Text type="supporting" size="sm">
              {activeTtsProvider === 'edge-tts'
                ? 'Edge 免费语音免填 Key，但只是保底：没有角色感，建议换成 Fish Audio 角色声线（见上方一键去拿 Key）。'
                : '使用系统自带离线语音，无需联网与 Key。'}
            </Text>
          )}
        </VStack>
      </Card>
      <Card padding={4}>
        <VStack gap={3}>
          <Heading level={4}>本地歌单彩蛋与背景音</Heading>
          <Slider
            label="故事彩蛋 BGM 音量"
            value={bgmVolume}
            min={0} max={100} step={2}
            formatValue={(value) => `${value}%`}
            valueDisplay="text"
            description="默认 28%；设为 0% 时仅朗诵故事。松开滑块后自动保存。"
            onChange={(value: number) => setBgmVolume(value)}
            onChangeEnd={(value: number) => onAudioChange({ ...status.audio_config, bgm_volume_percent: value })}
          />
          <Text size="sm" wordBreak="break-word">
            当前目录：{songLibrary?.active_dir ?? songLibrary?.default_dir ?? '暂无本地目录（桌面端可用）'}
          </Text>
          <HStack gap={2} wrap="wrap" align="center">
            <Token label={songCatalogLabel} color={songCatalogLabel === 'songs.json 已加载' ? 'green' : 'orange'} size="sm" />
            <Text type="supporting" size="xsm">示例写入默认目录，已有 songs.json 始终保留。</Text>
          </HStack>
          {songLibrary?.catalog_error && <VStack gap={1}>
            <Text size="sm" role="alert" wordBreak="break-word">{songLibrary.catalog_error}</Text>
            <Text size="sm">当前正按文件名临时读取（自定义别名与暗号暂未生效），修复后点刷新即可恢复</Text>
          </VStack>}
          <HStack gap={2} wrap="wrap">
            <Button label="新增曲目" size="sm" isDisabled={songBusy} onClick={() => setEditingSong(null)} />
            <Button label="打开歌单目录" size="sm" isDisabled={songBusy} onClick={() => void songAction(async () => {
              try {
                const dir = await openLocalSongsDir();
                setSongNotice(dir ? `已打开：${dir}` : isTauri()
                  ? '未找到可打开的歌单目录，请点刷新重试。' : '请在桌面端打开本地歌单目录。');
              } catch {
                setSongNotice(isTauri() ? '未找到可打开的歌单目录，请点刷新重试。' : '请在桌面端打开本地歌单目录。');
              }
            })} />
            <Button label="刷新清单" size="sm" isDisabled={songBusy} onClick={() => void songAction(async () => {
              setSongLibrary(await inspectLocalSongs());
            })} />
            <Button label="生成示例 songs.json" size="sm" isDisabled={songBusy} onClick={() => void songAction(async () => {
              const info = await initLocalSongsTemplate();
              setSongLibrary(info);
              if (!info.default_dir) {
                setSongNotice(isTauri() ? '未找到可打开的歌单目录，请点刷新重试。' : '请在桌面端生成本地歌单示例。');
                return;
              }
              setSongNotice('已检查默认目录：仅在 songs.json 不存在时生成示例，已有配置不会覆盖。若自定义目录优先生效，请在该目录维护清单。');
            })} />
            <Button label="停止当前试听" size="sm" onClick={onInterruptSpeech} />
          </HStack>
          {songNotice && <Text size="sm" role="status">{songNotice}</Text>}
          {songLibrary?.songs.length === 0 && <Text type="supporting" size="sm">暂无曲目。点击「新增曲目」可选择并导入本地 MP3 / WAV，也可生成示例后放入音频。</Text>}
          <VStack gap={3}>
            {songLibrary?.songs.map((song) => (
              <HStack key={song.id} gap={3} justify="between" align="center" wrap="wrap">
                <VStack gap={0.5}>
                  <Text weight="semibold">{song.title || song.id}</Text>
                  <Text type="supporting" size="sm">暗号：{song.easter_egg_triggers.join('、') || song.aliases.join('、') || '可直接点歌'}</Text>
                  <Text type="supporting" size="xsm">
                    游戏：{song.game_filter.join('、') || '不限'} · {song.passive_death_trigger_at == null ? '无连死触发' : `连死 ${song.passive_death_trigger_at} 次触发`}
                  </Text>
                  <Token label={song.audio_ready ? '就绪' : '缺音频文件'} color={song.audio_ready ? 'green' : 'orange'} size="sm" />
                  <Text type="supporting" size="xsm" wordBreak="break-word">
                    {song.resolved_file_name ?? `缺少 ${song.expected_file_name ?? `${song.id}.mp3 / ${song.id}.wav`}，请放入音频后刷新。`}
                  </Text>
                </VStack>
                <HStack gap={2} wrap="wrap">
                  <Button label="编辑" size="sm" isDisabled={songBusy} onClick={() => setEditingSong(song)} />
                  <Button label="删除" size="sm" isDisabled={songBusy} onClick={() => { setSongNotice(''); setDeletingSong(song); }} />
                  <Button label="试听" size="sm" isDisabled={!song.audio_ready || songBusy} onClick={() => void songAction(async () => {
                    const nextStatus = await dispatchCoreCommand({ cmd: 'preview_local_song', payload: { song_id: song.id } });
                    setSongNotice(nextStatus.last_tts_notice || `已触发试听：${song.title || song.id}`);
                  })} />
                </HStack>
              </HStack>
            ))}
          </VStack>
          {editingSong !== undefined && <LocalSongEditor song={editingSong} existingIds={songLibrary?.songs.map((song) => song.id) ?? []}
            onClose={() => setEditingSong(undefined)} onSaved={(library) => {
              setSongLibrary(library); setEditingSong(undefined); setSongNotice('曲目已保存。');
            }} />}
          <Dialog isOpen={deletingSong !== null} purpose="required" style={{ background: 'var(--gm-glass-card-solid)' }}
            onOpenChange={(open) => { if (!open && !songBusy) setDeletingSong(null); }}>
            <VStack gap={3}>
              <DialogHeader title={`删除曲目「${deletingSong?.title || deletingSong?.id || ''}」？`} />
              <Text>仅从 songs.json 移除，不会删除磁盘上的本地音频文件</Text>
              {songNotice && <Text size="sm" role="status">{songNotice}</Text>}
              <HStack gap={2} justify="end">
                <Button label="取消" isDisabled={songBusy} onClick={() => setDeletingSong(null)} />
                <Button label="确认删除" variant="destructive" isLoading={songBusy} onClick={() => void songAction(async () => {
                  if (!deletingSong) return;
                  setSongLibrary(await deleteLocalSongEntry(deletingSong.id));
                  setDeletingSong(null); setSongNotice('曲目已移除，本地音频文件已保留。');
                })} />
              </HStack>
            </VStack>
          </Dialog>
        </VStack>
      </Card>
      <Card padding={3}>
        <VStack gap={2}>
          <Switch
            label="自动联网查资料"
            value={draft.save.live_search_whitelist_enabled}
            onChange={(enabled) => setDraft((prev) => ({
              ...prev,
              save: { ...prev.save, live_search_whitelist_enabled: enabled },
            }))}
          />
          <Text type="supporting" size="sm">
            开启后，遇到赛程、补丁等需要查证的问题会自动查资料，并在答案下显示来源和日期。通用搜索使用 DeepSeek 官方 API 和官方 Key。关闭后仍可说「联网查一下」单次查询。点击上方「保存配置」生效。
          </Text>
        </VStack>
      </Card>
      <Card padding={3}>
        <VStack gap={2}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <Heading level={5}>长期偏好</Heading>
            <Button
              label="保存偏好"
              size="sm"
              isDisabled={preferences.trim() === savedPreferences}
              isLoading={savingPreferences}
              onClick={async () => {
                setSavingPreferences(true);
                try {
                  await onSavePlayerPreferences(preferences);
                } finally {
                  setSavingPreferences(false);
                }
              }}
            />
          </HStack>
          <TextInput
            label="希望搭档记住什么"
            value={preferences}
            placeholder="比如叫我大肥鱼、先给结论、支线提醒不要剧透"
            isDisabled={savingPreferences}
            width="100%"
            onChange={(text) => setPreferences([...text].slice(0, 500).join(''))}
          />
          <Text type="supporting" size="sm">
            最多 500 字，清空后保存即可删除。
          </Text>
          <Text type="supporting" size="sm">
            近期对话保存在本机。「开启新话题」会保存当前对话并清空对话区。「对话存档」可继续最近三个话题。使用云端模型时，本轮所需的对话和偏好会随请求发送。
          </Text>
        </VStack>
      </Card>
    </VStack>
  );
}

interface SubtitleSettingsPanelProps {
  subtitleEnabled: boolean;
  subtitleStyle: SubtitleStyleConfig;
  onToggleSubtitle: () => void;
  onSubtitleStyleChange: (next: SubtitleStyleConfig) => void;
  onPreviewSubtitle: () => void;
  onResetSubtitleStyle: () => void;
}

export function SubtitleSettingsPanel({
  subtitleEnabled,
  subtitleStyle,
  onToggleSubtitle,
  onSubtitleStyleChange,
  onPreviewSubtitle,
  onResetSubtitleStyle,
}: SubtitleSettingsPanelProps) {
  return (
    <Card padding={4}>
      <VStack gap={4}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <VStack gap={0.5}>
            <Heading level={4}>游戏内电影字幕</Heading>
            <Text type="supporting" size="sm">
              屏幕底部居中透明浮字，鼠标完全穿透且不抢游戏焦点（需将游戏设置为无边框窗口）
            </Text>
          </VStack>
          <HStack gap={2} align="center">
            <Button variant="secondary" size="sm" label="预览字幕" onClick={onPreviewSubtitle} />
            <Button variant="ghost" size="sm" label="重置默认" onClick={onResetSubtitleStyle} />
          </HStack>
        </HStack>

        <Banner
          status="error"
          title="实测部分游戏在播报时开启电影字幕可掉帧约 30%，因此默认关闭。"
        />
        <Switch
          label="开启屏幕底部居中电影字幕"
          value={subtitleEnabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          onChange={() => onToggleSubtitle()}
        />

        <HStack gap={4} wrap="wrap" align="center">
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
                onSubtitleStyleChange({ ...subtitleStyle, fontSize: Number(e.target.value) })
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
                onClick={() => onSubtitleStyleChange({ ...subtitleStyle, fontWeight: opt.w })}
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
                onSubtitleStyleChange({ ...subtitleStyle, opacity: Number(e.target.value) })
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
                onSubtitleStyleChange({ ...subtitleStyle, bgOpacity: Number(e.target.value) })
              }
            />
            <span>{subtitleStyle.bgOpacity}%</span>
          </label>
        </HStack>
      </VStack>
    </Card>
  );
}

interface SafetySettingsPanelProps {
  status: SnapshotStatus;
  onSaveSettings: SaveSettingsHandler;
}

export function SafetySettingsPanel({ status, onSaveSettings }: SafetySettingsPanelProps) {
  const { save } = status.advanced_settings;

  return (
    <Card padding={4}>
      <VStack gap={4}>
        <Heading level={4}>反作弊与安全边界</Heading>

        <Switch
          label="强竞技 PvP 游戏启动时自动休眠"
          description="检测到下列进程后暂停新的画面抓取。"
          value={save.pvp_auto_sleep_enabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          onChange={(checked) => {
            void onSaveSettings(
              {
                ...status.advanced_settings,
                save: { ...save, pvp_auto_sleep_enabled: checked },
              },
              null,
              null,
              null,
            );
          }}
        />

        <VStack gap={2}>
          <Text type="label">内置 PvP 自动休眠保护进程</Text>
          <HStack gap={1.5} wrap="wrap">
            {PVP_PROTECTED_PROCESSES.map((proc) => (
              <Token key={proc} size="sm" color="red" label={proc} />
            ))}
          </HStack>
        </VStack>

        <Card variant="muted" padding={3}>
          <VStack gap={1.5}>
            <Text type="label">运行说明</Text>
            <Text type="supporting" size="sm">
              普通伴随可从桌面截图和存档获取信息。《艾尔登法环》离线 Mod 另提供实时遥测。
            </Text>
            <Text type="supporting" size="sm">
              带画面的提问可能把主显示器截图发送给所选模型服务。帧率影响需以实机测试为准。
            </Text>
          </VStack>
        </Card>
      </VStack>
    </Card>
  );
}
