import {
  Badge,
  Banner,
  Button,
  Card,
  Collapsible,
  Dialog,
  DialogHeader,
  Divider,
  FileInput,
  Heading,
  HStack,
  SegmentedControl,
  SegmentedControlItem,
  Selector,
  Slider,
  Switch,
  Text,
  TextInput,
  Token,
  VStack,
} from '@astryxdesign/core';
import { useEffect, useRef, useState } from 'react';
import { MemorySettingsCard } from './MemorySettingsCard';
import { useAppearance, type ThemePreference } from '../theme/ThemeProvider';
import { isTauri } from '../theme/native';
import { ABOUT_CONTENT } from '../data/aboutContent';
import { getCharacterProfile } from '../data/characters';
import sponsorQr from '../assets/sponsor-qr.jpg';
import type { ApiKeyProvider, SubtitleStyleConfig } from '../services/coreBridge';
import { deleteLocalSongEntry, dispatchCoreCommand, initLocalSongsTemplate, inspectLocalSongs, openLocalSongsDir, pickAndImportLocalSongAudio, saveLocalSongEntry } from '../services/coreBridge';
import type { AdvancedSettings, ApiProviderConfig, AppUpdateInfo, AsrRuntimeMode, AudioConfig, LocalSongLibraryInfo, LocalSongSummary, LocalSongUpsertRequest, PersonaTone, SnapshotStatus } from '../types/protocol';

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
          <Button label="选择并导入本地 MP3/WAV/FLAC/OGG" isDisabled={busy} onClick={() => {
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
  onOpenUpdateDialog?: () => void;
  onOpenReleases?: () => void;
  onOpenRepo?: () => void;
}

export function AboutPanel({ appVersion, updateInfo, checkingUpdate, updateNotice, onCheckUpdate, onOpenRepo, onOpenUpdateDialog, onOpenReleases }: AboutPanelProps) {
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
        </HStack>
        <Text type="supporting">{ABOUT_CONTENT.subtitle}</Text>
        <HStack gap={2} wrap="wrap">
          {updateInfo?.has_update && (
            <Button variant="primary" label={'查看新版 v' + updateInfo.latest_version} onClick={onOpenUpdateDialog} isDisabled={!onOpenUpdateDialog} />
          )}
          <Button label="发布历史（Releases）" onClick={onOpenReleases} isDisabled={!onOpenReleases} />
          <Button label="检查更新" isLoading={checkingUpdate} isDisabled={!onCheckUpdate} onClick={onCheckUpdate} />
          <Button label="GitHub 仓库" isDisabled={!onOpenRepo} onClick={onOpenRepo} />
        </HStack>
        {updateInfo && !updateInfo.has_update && (
          <Text size="sm" role="status">
            本机 v{updateInfo.current_version} · GitHub 正式版 v{updateInfo.latest_version}
            {updateInfo.current_version === updateInfo.latest_version ? ' · 已是最新版本' : ' · 暂无更高正式版'}
          </Text>
        )}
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
    value: 'openai-tts',
    label: '硅基流动 CosyVoice2（推荐）',
    description: '一把硅基流动 Key 即可用，聊天语音同 Key；也可接 OpenAI 语音',
  },
  {
    value: 'bailian-tts',
    label: '阿里云百炼 CosyVoice Plus',
    description: '华北 2（北京）业务空间，使用已审核音色映射；未配音色时使用备用语音',
  },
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
    value: 'local-sapi',
    label: 'Windows 本地离线语音',
    description: '使用系统离线语音',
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
    raw === 'bailian-tts' ||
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

export function effectiveTtsProvider(api: ApiProviderConfig, tone: PersonaTone): string {
  const provider = api.character_voice_providers?.[tone];
  if (tone === 'custom' || provider === 'fish') return 'fish-tts';
  if (provider === 'bailian') return 'bailian-tts';
  return normalizeTtsProvider(api.tts_provider);
}

export type SaveSettingsHandler = (
  settings: AdvancedSettings,
  newApiKey: string | null,
  newTtsApiKey: string | null,
  newAsrApiKey: string | null,
  bailianVoiceMap?: string | null,
  newDeepSeekApiKey?: string | null,
) => Promise<boolean>;

export type ModelTarget = 'chat' | 'tts' | 'songs' | 'memory';
export type LeaveGuard = (leave: () => void) => void;

export function useDraftNavigation(dirty: boolean, saving: boolean,
  save: () => Promise<boolean | undefined>, discard: () => void,
  guard?: React.MutableRefObject<LeaveGuard | null>) {
  const [pending, setPending] = useState<(() => void) | null>(null);
  function navigate(leave: () => void) {
    if (saving) return;
    if (dirty) setPending(() => leave);
    else leave();
  }
  useEffect(() => {
    if (!guard) return;
    guard.current = navigate;
    return () => { guard.current = null; };
  });
  useEffect(() => {
    if (!dirty) return;
    const warn = (event: BeforeUnloadEvent) => { event.preventDefault(); event.returnValue = true; };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [dirty]);
  const dialog = pending && (
    <Dialog isOpen width={420} padding={4} onOpenChange={open => { if (!open && !saving) setPending(null); }}>
      <DialogHeader title="还有未保存的修改" />
      <VStack gap={2}>
        <Text>密钥草稿只保留在当前窗口。</Text>
        <Button label="保存" variant="primary" isLoading={saving} onClick={async () => {
          const ok = await save();
          setPending(null);
          if (ok) pending();
        }} />
        <Button label="放弃修改" isDisabled={saving} onClick={() => { discard(); setPending(null); pending(); }} />
        <Button label="留在当前页" isDisabled={saving} onClick={() => setPending(null)} />
      </VStack>
    </Dialog>
  );
  return { navigate, dialog };
}

interface ModelsAndVoicePanelProps {
  target: ModelTarget;
  leaveGuard: React.MutableRefObject<LeaveGuard | null>;
  voiceSummary: string;
  onPreview: () => void;
  onOpenExtensions: () => void;
  status: SnapshotStatus;
  bailianSetupPersona?: PersonaTone;
  onAudioChange: (next: AudioConfig) => void;
  onInterruptSpeech: () => void;
  onSaveSettings: SaveSettingsHandler;
  onConfigureBailian: (key: string | null, voiceMap: string | null, persona?: PersonaTone) => Promise<boolean>;
  onSavePlayerPreferences: (preferences: string) => Promise<boolean>;
  onOpenApiKey: (provider: ApiKeyProvider) => void;
  onGoToCompanion: () => void;
}

const CHAT_MODEL_PRESETS = [
  { provider: 'siliconflow', label: '硅基流动', baseUrl: 'https://api.siliconflow.cn/v1', model: 'deepseek-ai/DeepSeek-V4.1-Flash' },
  { provider: 'deepseek', label: 'DeepSeek 官方', baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-flash' },
] as const;

function enteredKey(raw: string): string | null {
  const normalized = raw.trim();
  return normalized && !/^[•*·]+$/.test(normalized) ? normalized : null;
}

export function ModelsAndVoicePanel({
  target, leaveGuard, voiceSummary, onPreview,
  onOpenExtensions,
  status,
  bailianSetupPersona,
  onAudioChange,
  onInterruptSpeech,
  onSaveSettings,
  onConfigureBailian,
  onOpenApiKey,
  onGoToCompanion,
}: ModelsAndVoicePanelProps) {
  const initialSettings = status.advanced_settings;
  const [draft, setDraft] = useState<AdvancedSettings>(() => ({
    ...initialSettings,
    api: {
      ...initialSettings.api,
      tts_provider: bailianSetupPersona ? 'bailian-tts' : normalizeTtsProvider(initialSettings.api.tts_provider),
    },
  }));
  const [settingsSection, setSettingsSection] = useState(
    target === 'chat' ? 'chat' : target === 'tts' ? 'voice' : 'other');
  const [dirty, setDirty] = useState(false);
  const [failed, setFailed] = useState(false);
  const anchor = useRef<HTMLElement>(null);
  useEffect(() => {
    if (target !== 'chat') anchor.current?.scrollIntoView({ block: 'start' });
  }, [target]);
  const lastSyncedSettings = useRef(initialSettings);
  const [selectedAsrPresetId, setSelectedAsrPresetId] = useState<string>(() =>
    detectAsrPresetId(initialSettings.api.asr_base_url),
  );
  const [selectedOpenAiTtsPresetId, setSelectedOpenAiTtsPresetId] = useState<string>(() =>
    detectOpenAiTtsPresetId(initialSettings.api.tts_base_url),
  );
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [searchApiKeyInput, setSearchApiKeyInput] = useState('');
  const [voiceSetupOpen, setVoiceSetupOpen] = useState(Boolean(bailianSetupPersona));
  const [ttsApiKeyInput, setTtsApiKeyInput] = useState('');
  const [asrApiKeyInput, setAsrApiKeyInput] = useState('');
  const [bailianMapFile, setBailianMapFile] = useState<File | null>(null);
  const [bailianFileError, setBailianFileError] = useState('');
  const [saving, setSaving] = useState(false);
  const [savedFlag, setSavedFlag] = useState(false);
  const [songLibrary, setSongLibrary] = useState<LocalSongLibraryInfo | null>(null);
  const [songNotice, setSongNotice] = useState('');
  const [songBusy, setSongBusy] = useState(false);
  const [editingSong, setEditingSong] = useState<LocalSongSummary | null | undefined>(undefined);
  const [deletingSong, setDeletingSong] = useState<LocalSongSummary | null>(null);
  const [bgmVolume, setBgmVolume] = useState(status.audio_config.bgm_volume_percent ?? 28);
  function edit<T>(setter: (value: T) => void) {
    return (value: T) => {
      if (saving) return;
      setDirty(true);
      setSavedFlag(false);
      setFailed(false);
      setter(value);
    };
  }
  const { navigate, dialog } = useDraftNavigation(dirty, saving,
    bailianSetupPersona ? handleQuickBailianSetup : handleConfirmSave, resetDraft, leaveGuard);

  function resetDraft() {
    setApiKeyInput('');
    setSearchApiKeyInput('');
    setAsrApiKeyInput('');
    setTtsApiKeyInput('');
    setBailianMapFile(null);
    setBailianFileError('');
    setFailed(false);
    setDirty(false);
    setDraft({ ...initialSettings, api: { ...initialSettings.api,
      tts_provider: bailianSetupPersona ? 'bailian-tts' : normalizeTtsProvider(initialSettings.api.tts_provider) } });
    setSelectedAsrPresetId(detectAsrPresetId(initialSettings.api.asr_base_url));
    setSelectedOpenAiTtsPresetId(detectOpenAiTtsPresetId(initialSettings.api.tts_base_url));
  }
  const songCatalogLabel = songLibrary?.catalog_error ? 'songs.json 解析失败'
    : !songLibrary?.catalog_exists && !songLibrary?.songs.length ? '未发现 songs.json'
    : songLibrary?.fallback_filename_mode || !songLibrary?.catalog_exists ? '按文件名读取（未发现 songs.json）'
    : 'songs.json 已加载';

  useEffect(() => {
    setBgmVolume(status.audio_config.bgm_volume_percent ?? 28);
  }, [status.audio_config.bgm_volume_percent]);

  useEffect(() => {
    if (bailianSetupPersona || settingsSection !== 'other') return;
    let active = true;
    void inspectLocalSongs().then((info) => { if (active) setSongLibrary(info); }, () => {
      if (active) setSongNotice('读取歌单失败，可点击刷新重试。');
    });
    return () => { active = false; };
  }, [bailianSetupPersona, settingsSection, status.persona_config.tone]);

  async function songAction(action: () => Promise<void>) {
    setSongBusy(true);
    setSongNotice('');
    try { await action(); }
    catch (error) { setSongNotice(`歌单操作未完成：${String(error)}`); }
    finally { setSongBusy(false); }
  }

  useEffect(() => {
    if (dirty || saving || lastSyncedSettings.current === initialSettings) return;
    lastSyncedSettings.current = initialSettings;
    resetDraft();
  }, [initialSettings, bailianSetupPersona, dirty, saving]);

  const activeTtsProvider = normalizeTtsProvider(draft.api.tts_provider);
  const bailianCompanion = bailianSetupPersona ? getCharacterProfile(bailianSetupPersona).name : null;
  const isSameSavedTtsProvider =
    normalizeTtsProvider(initialSettings.api.tts_provider) === activeTtsProvider &&
    (activeTtsProvider !== 'openai-tts' || draft.api.tts_base_url === initialSettings.api.tts_base_url);
  const ttsKeySaved = (isSameSavedTtsProvider && initialSettings.api.tts_api_key_configured) ||
    (activeTtsProvider === 'bailian-tts' && (status.bailian_voice_personas?.length ?? 0) > 0);
  const isSameSavedChatProvider = draft.api.base_url === initialSettings.api.base_url;
  const draftChatPreset = CHAT_MODEL_PRESETS.find(({ baseUrl }) => baseUrl === draft.api.base_url);
  const usesSiliconFlow = draftChatPreset?.provider === 'siliconflow';
  const usesOfficialDeepSeek = draftChatPreset?.provider === 'deepseek';
  const chatKeySaved = Boolean((isSameSavedChatProvider && initialSettings.api.api_key_configured) ||
    (usesSiliconFlow && initialSettings.api.siliconflow_key_configured) ||
    (usesOfficialDeepSeek && initialSettings.api.deepseek_key_configured));
  const chatOptions: { value: string; label: string }[] = CHAT_MODEL_PRESETS.map(({ baseUrl, label }) => ({ value: baseUrl, label }));
  if (!draftChatPreset) chatOptions.unshift({ value: draft.api.base_url, label: '当前服务' });
  const hasSharedSiliconFlowKey = Boolean(initialSettings.api.siliconflow_key_configured ||
    (usesSiliconFlow && (chatKeySaved || apiKeyInput.trim())));
  const sharesSiliconFlowAsr = selectedAsrPresetId === 'siliconflow' &&
    draft.api.asr_base_url === ASR_ENDPOINT_PRESETS[0].baseUrl && hasSharedSiliconFlowKey && !asrApiKeyInput.trim();
  const sharesSiliconFlowTts = selectedOpenAiTtsPresetId === 'siliconflow' &&
    draft.api.tts_base_url === OPENAI_TTS_PRESETS[0].baseUrl && hasSharedSiliconFlowKey && !ttsApiKeyInput.trim();
  const asrKeySaved = draft.api.asr_base_url === initialSettings.api.asr_base_url &&
    initialSettings.api.asr_api_key_configured;
  const requiresTtsKey = activeTtsProvider !== 'edge-tts' && activeTtsProvider !== 'local-sapi';

  function handleChatProviderChange(baseUrl: string | null) {
    if (saving) return;
    const preset = CHAT_MODEL_PRESETS.find((item) => item.baseUrl === baseUrl);
    if (!preset || preset.baseUrl === draft.api.base_url) return;
    setApiKeyInput('');
    edit(setDraft)((prev) => ({
      ...prev,
      api: { ...prev.api, base_url: preset.baseUrl, vision_model: preset.model },
    }));
  }

  function handleAsrPresetChange(nextId: string | null) {
    if (saving || !nextId || nextId === selectedAsrPresetId) return;
    setAsrApiKeyInput('');
    setSelectedAsrPresetId(nextId);
    const preset = ASR_ENDPOINT_PRESETS.find((p) => p.id === nextId);
    if (!preset) return;
    edit(setDraft)((prev) => ({
      ...prev,
      api: {
        ...prev.api,
        asr_base_url: preset.baseUrl,
        asr_model: preset.model,
      },
    }));
  }

  function handleOpenAiTtsPresetChange(nextId: string | null) {
    if (saving || !nextId || nextId === selectedOpenAiTtsPresetId) return;
    setTtsApiKeyInput('');
    setSelectedOpenAiTtsPresetId(nextId);
    const preset = OPENAI_TTS_PRESETS.find((p) => p.id === nextId);
    if (!preset) return;
    edit(setDraft)((prev) => ({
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
    if (saving) return;
    setSaving(true);
    setSavedFlag(false);
    setBailianFileError('');
    try {
      const map = activeTtsProvider === 'bailian-tts' && bailianMapFile
        ? await bailianMapFile.text() : null;
      const saved = await onSaveSettings(
        // Preserve background changes outside this editor. Keep keys paired
        // with the exact provider and endpoints shown when they were entered.
        { ...initialSettings,
          api: settingsSection === 'lookup' ? initialSettings.api : {
            ...initialSettings.api,
            ...(settingsSection === 'chat' ? {
              base_url: draft.api.base_url, vision_model: draft.api.vision_model,
            } : {
              asr_mode: draft.api.asr_mode, asr_base_url: draft.api.asr_base_url, asr_model: draft.api.asr_model,
              tts_provider: draft.api.tts_provider, tts_base_url: draft.api.tts_base_url,
              tts_model: draft.api.tts_model, tts_voice: draft.api.tts_voice,
            }),
          },
          save: settingsSection === 'lookup' ? { ...initialSettings.save,
            live_search_whitelist_enabled: draft.save.live_search_whitelist_enabled } : initialSettings.save,
        },
        enteredKey(apiKeyInput),
        !requiresTtsKey || (activeTtsProvider === 'openai-tts' && sharesSiliconFlowTts) ? null : enteredKey(ttsApiKeyInput),
        draft.api.asr_mode === 'local_cpu_low_priority' || sharesSiliconFlowAsr ? null : enteredKey(asrApiKeyInput),
        map,
        usesOfficialDeepSeek ? null : enteredKey(searchApiKeyInput),
      );
      if (!saved) { setFailed(true); return false; }
      setApiKeyInput('');
      setSearchApiKeyInput('');
      setTtsApiKeyInput('');
      setBailianMapFile(null);
      setAsrApiKeyInput('');
      setFailed(false);
      setDirty(false);
      setSavedFlag(true);
      return true;
    } catch {
      setFailed(true);
      setBailianFileError('保存失败，请检查映射文件和设置。');
    } finally {
      setSaving(false);
    }
  }

  async function handleQuickBailianSetup() {
    if (saving) return;
    setSaving(true);
    setSavedFlag(false);
    setBailianFileError('');
    try {
      const raw = bailianMapFile ? await bailianMapFile.text() : null;
      const saved = await onConfigureBailian(enteredKey(ttsApiKeyInput), raw, bailianSetupPersona);
      if (!saved) { setFailed(true); return false; }
      setBailianMapFile(null);
      setTtsApiKeyInput('');
      setFailed(false);
      setDirty(false);
      setSavedFlag(true);
      return true;
    } catch {
      setFailed(true);
      setBailianFileError('保存失败，请检查映射文件和设置。');
    } finally {
      setSaving(false);
    }
  }

  return (
    <VStack gap={4}>
      {dialog}
      {dirty && <Text role="status">{failed ? '保存失败，修改已保留，请重试。' : '未保存'}</Text>}
      {!bailianSetupPersona && (
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <SegmentedControl label="设置类别" value={settingsSection} onChange={next => {
            if (next !== settingsSection) navigate(() => { setSettingsSection(next); setSavedFlag(false); });
          }} isDisabled={saving}>
            <SegmentedControlItem value="chat" label="对话服务" />
            <SegmentedControlItem value="voice" label="语音" />
            <SegmentedControlItem value="lookup" label="联网查证" />
            <SegmentedControlItem value="other" label="其他" />
          </SegmentedControl>
          {settingsSection !== 'other' && (
            <HStack gap={2} align="center">
              {savedFlag && <Text size="sm" role="status">已保存</Text>}
              {savedFlag && <Button label="前往伴随主台" onClick={onGoToCompanion} />}
              <Button variant="primary" label="保存设置" isLoading={saving} onClick={() => void handleConfirmSave()} />
            </HStack>
          )}
        </HStack>
      )}

      {!bailianSetupPersona && settingsSection === 'chat' && (
        <Card padding={4}>
          <VStack gap={2}>
            <Heading level={4}>对话模型</Heading>
            <Text type="supporting" size="sm">
              一把硅基流动 Key 可复用于聊天、同平台云端识别和 CosyVoice2 播报。计费与可用额度以服务商账户为准。
            </Text>
            <Selector
              label="对话服务商"
              options={chatOptions}
              value={draft.api.base_url}
              onChange={handleChatProviderChange}
              width="100%"
            />
            <TextInput
              type="password"
              label={draftChatPreset ? `${draftChatPreset.label} API Key` : '对话 API Key'}
              value={apiKeyInput}
              placeholder={chatKeySaved ? '已保存，留空沿用' : '粘贴所选平台的 Key'}
              description={usesSiliconFlow ? '同一把 Key 可用于硅基流动云识别和 CosyVoice2 播报。' : undefined}
              autoComplete="off"
              width="100%"
              isDisabled={saving}
              onChange={edit(setApiKeyInput)}
              onEnter={() => void handleConfirmSave()}
            />
            {draftChatPreset && (
              <Button variant="ghost" size="sm" label="获取 Key ↗" onClick={() => onOpenApiKey(draftChatPreset.provider)} />
            )}
          </VStack>
        </Card>
      )}

      {!bailianSetupPersona && settingsSection === 'voice' && (
        <Card padding={4}>
          <VStack gap={2}>
            <Heading level={4}>语音识别</Heading>
            <Selector
              label="识别方式"
              isLabelHidden
              options={ASR_MODE_OPTIONS}
              value={draft.api.asr_mode}
              width="100%"
              onChange={(value) => {
                if (!value || saving) return;
                if (value === 'local_cpu_low_priority') setAsrApiKeyInput('');
                edit(setDraft)((prev) => ({
                  ...prev,
                  api: { ...prev.api, asr_mode: value as AsrRuntimeMode },
                }));
              }}
            />
            {draft.api.asr_mode === 'local_cpu_low_priority' ? (
              <Text type="supporting" size="sm">用本机识别麦克风，无需 API Key。</Text>
            ) : (
              <>
                <Text type="supporting" size="sm">
                  {sharesSiliconFlowAsr ? '硅基流动识别可以沿用已填写的 Key。' : asrKeySaved ? '云端识别 Key 已保存。' : '请展开下方设置，配置所选识别服务。'}
                  {' '}使用云端识别时，录到的语音会发给所选服务商。
                </Text>
                <Collapsible trigger={<Text weight="medium">云端识别设置</Text>} defaultIsOpen={false}>
                  <VStack gap={2}>
                    <Selector
                      label="云端识别服务商"
                      options={ASR_ENDPOINT_PRESETS.map(({ id, label, description }) => ({ value: id, label, description }))}
                      value={selectedAsrPresetId}
                      width="100%"
                      onChange={handleAsrPresetChange}
                    />
                    {sharesSiliconFlowAsr ? (
                      <Text type="supporting" size="sm">已有单独配置的识别 Key 时，会优先使用该 Key。</Text>
                    ) : (
                      <TextInput
                        type="password"
                        label={`${ASR_ENDPOINT_PRESETS.find((preset) => preset.id === selectedAsrPresetId)?.label ?? '云端识别'} API Key`}
                        value={asrApiKeyInput}
                        placeholder={asrKeySaved ? '已保存，留空沿用' : '粘贴所选平台的 Key'}
                        autoComplete="off"
                        width="100%"
                        onChange={edit(setAsrApiKeyInput)}
                      />
                    )}
                  </VStack>
                </Collapsible>
              </>
            )}
          </VStack>
        </Card>
      )}

      {settingsSection === 'voice' && !bailianSetupPersona && (
        <section ref={target === 'tts' ? anchor : null}>
          <VStack gap={2}>
            <Text wordBreak="break-word">{voiceSummary}</Text>
            <Button label="试听当前声线" onClick={onPreview} />
          </VStack>
        </section>
      )}
      {(bailianSetupPersona || settingsSection === 'voice') && (
        <Card padding={4}>
          <VStack gap={3}>
            <HStack justify="between" align="center">
              <Heading level={4}>{bailianCompanion ? `${bailianCompanion}的百炼声线` : '语音播报'}</Heading>
              {requiresTtsKey && voiceSetupOpen && !(activeTtsProvider === 'openai-tts' && sharesSiliconFlowTts) && (
                <Badge
                  variant={
                    ttsKeySaved
                      ? 'success'
                      : 'warning'
                  }
                  label={ttsKeySaved ? '语音 Key 已保存' : '留空可沿用已保存的 Key'}
                />
              )}
            </HStack>

            {status.last_tts_notice && (
              <Text size="xsm" weight="medium">
                ⚠ {status.last_tts_notice}
              </Text>
            )}

            {!bailianSetupPersona && (
              <Selector
                label="语音合成引擎"
                isLabelHidden
                options={TTS_OPTIONS}
                value={activeTtsProvider}
                width="100%"
                description="搭档单独选择过的声线在搭档大厅管理。"
                onChange={(val) => {
                  if (saving || !val || val === activeTtsProvider) return;
                  setTtsApiKeyInput('');
                  setBailianMapFile(null);
                  setVoiceSetupOpen(val !== 'local-sapi' && val !== 'edge-tts');
                  edit(setDraft)((prev) => {
                    const nextApi = { ...prev.api, tts_provider: val };
                    if (val === 'bailian-tts') {
                      nextApi.tts_base_url = '';
                      nextApi.tts_model = 'cosyvoice-v3.5-plus';
                      nextApi.tts_voice = 'auto';
                    } else if (val === 'fish-tts') {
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
                      const preset = OPENAI_TTS_PRESETS.find((p) => p.id === selectedOpenAiTtsPresetId) ?? OPENAI_TTS_PRESETS[0];
                      nextApi.tts_base_url = preset.baseUrl;
                      nextApi.tts_model = preset.model;
                      nextApi.tts_voice = preset.voice;
                    }
                    return { ...prev, api: nextApi };
                  });
                }}
              />
            )}

            {requiresTtsKey && (
              <Collapsible trigger={<Text weight="medium">角色音色与云播报设置</Text>}
                isOpen={voiceSetupOpen} onOpenChange={setVoiceSetupOpen}>
                <VStack gap={3}>
                  {activeTtsProvider === 'bailian-tts' && (
                    <VStack gap={3}>
                      <TextInput
                        type="password"
                        label="百炼 API Key"
                        value={ttsApiKeyInput}
                        placeholder={ttsKeySaved ? '••••••••（已保存）' : '输入百炼 API Key'}
                        description="本机独立加密保存，已有百炼 Key 可留空。"
                        autoComplete="off"
                        width="100%"
                        onChange={edit(setTtsApiKeyInput)}
                      />
                      <FileInput
                        label="音色映射"
                        value={bailianMapFile}
                        accept=".json,application/json"
                        maxSize={64 * 1024}
                        isOptional
                        isDisabled={saving}
                        placeholder="选择已审核的 JSON"
                        description="留空时使用已配置的音色或桌面 GameMate 文件夹里的映射。"
                        onChange={(file) => {
                          edit(setBailianMapFile)(Array.isArray(file) ? file[0] ?? null : file);
                          setBailianFileError('');
                        }}
                        status={bailianFileError ? { type: 'error', message: bailianFileError } : undefined}
                      />
                      <HStack gap={2} align="center" wrap="wrap">
                        <Button
                          variant="primary"
                          label={bailianCompanion ? `为「${bailianCompanion}」启用百炼` : '一键配置百炼'}
                          isLoading={saving}
                          onClick={() => void (bailianSetupPersona ? handleQuickBailianSetup() : handleConfirmSave())}
                        />
                        {ttsKeySaved && Boolean(Object.keys(initialSettings.api.bailian_voice_ids ?? {}).length) && (
                          <Text type="supporting" size="sm">
                            已配置 {Object.keys(initialSettings.api.bailian_voice_ids ?? {}).length} 位搭档
                          </Text>
                        )}
                      </HStack>
                    </VStack>
                  )}

                  {(activeTtsProvider === 'fish-tts' || activeTtsProvider === 'bailian-tts') && (
                    <Button variant="ghost" size="sm"
                      label={activeTtsProvider === 'fish-tts' ? '获取 Fish Audio Key ↗' : '获取百炼 Key ↗'}
                      onClick={() => onOpenApiKey(activeTtsProvider === 'fish-tts' ? 'fishaudio' : 'bailian')}
                    />
                  )}

                  {activeTtsProvider === 'fish-tts' && (
                    <TextInput
                      type="password"
                      label="Fish Audio API Key（留空保持已有 Key）"
                      value={ttsApiKeyInput}
                      placeholder={
                        ttsKeySaved
                          ? '••••••••（已保存）'
                          : '填入 Fish Audio API Key'
                      }
                      width="100%"
                      onChange={edit(setTtsApiKeyInput)}
                    />
                  )}

                  {activeTtsProvider === 'mimo-tts' && (
                    <TextInput
                      type="password"
                      label="小米 MiMo API Key（留空保持已有 Key）"
                      value={ttsApiKeyInput}
                      placeholder={
                        ttsKeySaved
                          ? '••••••••（已保存）'
                          : '填入 sk-... 或 tp-... 小米开放平台 Key'
                      }
                      width="100%"
                      onChange={edit(setTtsApiKeyInput)}
                    />
                  )}

                  {activeTtsProvider === 'minimax-tts' && (
                    <TextInput
                      type="password"
                      label="MiniMax API Key"
                      value={ttsApiKeyInput}
                      placeholder={
                        ttsKeySaved
                          ? '••••••••（已保存）'
                          : '填入 MiniMax 开放平台 API Key'
                      }
                      width="100%"
                      onChange={edit(setTtsApiKeyInput)}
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
                      {sharesSiliconFlowTts ? (
                        <Text type="supporting" size="sm">使用已填写的硅基流动 Key。</Text>
                      ) : (
                        <TextInput
                          type="password"
                          label={selectedOpenAiTtsPresetId === 'siliconflow' ? '硅基流动 API Key' : 'OpenAI API Key'}
                          value={ttsApiKeyInput}
                          placeholder={isSameSavedTtsProvider && ttsKeySaved ? '已保存，留空沿用' : '粘贴所选平台的 Key'}
                          autoComplete="off"
                          width="100%"
                          onChange={edit(setTtsApiKeyInput)}
                        />
                      )}
                    </>
                  )}

                </VStack>
              </Collapsible>
            )}

            {(activeTtsProvider === 'edge-tts' || activeTtsProvider === 'local-sapi') && (
              <Text type="supporting" size="sm">
                {activeTtsProvider === 'edge-tts'
                  ? 'Edge 在线播报，无需 API Key。'
                  : '使用系统自带离线语音，无需联网与 Key。'}
              </Text>
            )}
          </VStack>
        </Card>
      )}

      {!bailianSetupPersona && settingsSection === 'lookup' && (
        <Card padding={3}>
          <VStack gap={2}>
            <Heading level={4}>联网查证</Heading>
              <Text type="supporting" size="sm">
                查实时比分、公告等通用网页信息使用 DeepSeek 官方 Key。日常对话和语音可以先用。
              </Text>
              {!usesOfficialDeepSeek && (
                <>
                  <TextInput
                    type="password"
                    label="DeepSeek 官方 API Key"
                    value={searchApiKeyInput}
                    placeholder={initialSettings.api.deepseek_key_configured ? '已保存，留空沿用' : '粘贴官方 Key'}
                    autoComplete="off"
                    width="100%"
                    onChange={edit(setSearchApiKeyInput)}
                  />
                  <Button variant="ghost" size="sm" label="获取 DeepSeek 官方 Key ↗" onClick={() => onOpenApiKey('deepseek')} />
                </>
              )}
              <Switch isDisabled={saving}
                label="自动联网查资料"
                value={draft.save.live_search_whitelist_enabled}
                onChange={(enabled) => edit(setDraft)((prev) => ({
                  ...prev,
                  save: { ...prev.save, live_search_whitelist_enabled: enabled },
                }))}
              />
              <Text type="supporting" size="sm">关闭自动查证后，仍可手动说「联网查一下」。</Text>
          </VStack>
        </Card>
      )}

      {!bailianSetupPersona && settingsSection === 'other' && (
        <VStack gap={3}>
          <Collapsible defaultIsOpen={target === 'songs'} trigger={<Text weight="medium">本地歌单与背景音</Text>}>
            <VStack gap={3}>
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
              {songLibrary?.songs.length === 0 && <Text type="supporting" size="sm">暂无曲目。点击「新增曲目」可选择并导入本地 MP3 / WAV / FLAC / OGG，也可生成示例后放入音频。</Text>}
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
          </Collapsible>
          <section ref={target === 'memory' ? anchor : null}>
          <MemorySettingsCard status={status} onAutoChange={(enabled) =>
            onSaveSettings({ ...initialSettings, auto_memory_enabled: enabled }, null, null, null)} />
          </section>
          <Text size="sm" type="supporting">官方正版通道、第三方开源扩展（用户自备）及外部 Agent 已移到扩展中心。</Text>
          <Button label="前往扩展与插件" onClick={onOpenExtensions} />
        </VStack>
      )}
    </VStack>
  );
}

interface SubtitleSettingsPanelProps {
  subtitleEnabled: boolean;
  lyricsEnabled: boolean;
  subtitleLocked: boolean;
  subtitleStyle: SubtitleStyleConfig;
  onToggleSubtitle: () => void;
  onToggleLyrics: () => void;
  onToggleSubtitleLock: () => void;
  onResetSubtitlePosition: () => void;
  onSubtitleStyleChange: (next: SubtitleStyleConfig) => void;
  onPreviewSubtitle: () => void;
  onResetSubtitleStyle: () => void;
}

export function SubtitleSettingsPanel({
  subtitleEnabled,
  lyricsEnabled,
  subtitleLocked,
  subtitleStyle,
  onToggleSubtitle,
  onToggleLyrics,
  onToggleSubtitleLock,
  onResetSubtitlePosition,
  onSubtitleStyleChange,
  onPreviewSubtitle,
  onResetSubtitleStyle,
}: SubtitleSettingsPanelProps) {
  return (
    <Card padding={4}>
      <VStack gap={4}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <VStack gap={0.5}>
            <Heading level={4}>游戏内电影字幕与桌面歌词</Heading>
            <Text type="supporting" size="sm">
              支持搭档对话字幕与内置音乐同步歌词，可自由拖放位置并锁定鼠标穿透
            </Text>
          </VStack>
          <HStack gap={2} align="center">
            <Button variant="secondary" size="sm" label="预览效果" onClick={onPreviewSubtitle} />
            <Button variant="secondary" size="sm" label="居中归位" onClick={onResetSubtitlePosition} />
            <Button variant="ghost" size="sm" label="重置默认" onClick={onResetSubtitleStyle} />
          </HStack>
        </HStack>

        <Banner
          status="success"
          title="字幕由 Direct2D / DirectWrite 绘制。锁定时优先使用 DirectComposition 合成，解锁拖动或合成失败时使用 Win32 分层窗口。显示异常可在托盘勾选「字幕兼容模式（传统 Win32）」。实际开销因设备而异。"
        />
        <Switch
          label="开启游戏内电影字幕"
          value={subtitleEnabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          onChange={() => onToggleSubtitle()}
        />
        <Switch
          label="开启桌面同步歌词"
          value={lyricsEnabled}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          onChange={() => onToggleLyrics()}
        />
        <Switch
          label="解锁自由拖动位置"
          value={!subtitleLocked}
          labelPosition="start"
          labelSpacing="spread"
          width="100%"
          onChange={() => onToggleSubtitleLock()}
        />

        <HStack gap={4} wrap="wrap" align="center">
          <label className="gm-sub-ctrl">
            <span>字号</span>
            <input
              className="gm-sub-slider"
              type="range"
              min={14}
              max={36}
              step={1}
              value={subtitleStyle.fontSize}
              onChange={(e) =>
                onSubtitleStyleChange({ ...subtitleStyle, fontSize: Number(e.target.value) })
              }
            />
            <span>{subtitleStyle.fontSize}px</span>
          </label>

          <div className="gm-sub-ctrl">
            <span>配色</span>
            {(
              [
                { id: 'cinema', label: '电影暖白' },
                { id: 'qq_green', label: '翡翠歌词' },
                { id: 'sky_glow', label: '晴空柔蓝' },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                className={`gm-sub-weight-btn ${(subtitleStyle.theme ?? 'cinema') === opt.id ? 'is-active' : ''}`}
                onClick={() => onSubtitleStyleChange({ ...subtitleStyle, theme: opt.id })}
              >
                {opt.label}
              </button>
            ))}
          </div>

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
