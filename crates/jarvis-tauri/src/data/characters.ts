import claudeAvatar from '../assets/avatars/claude.png';
import deepseekAvatar from '../assets/avatars/deepseek.png';
import geminiAvatar from '../assets/avatars/gemini.png';
import glmAvatar from '../assets/avatars/glm-pixel-hd.png';
import gptAvatar from '../assets/avatars/gpt.png';
import grokAvatar from '../assets/avatars/grok.png';
import kimiAvatar from '../assets/avatars/kimi-pixel-hd.png';
import llamaAvatar from '../assets/avatars/llama-pixel-hd.png';
import qwenAvatar from '../assets/avatars/qwen-pixel-hd.png';
import thanosAvatar from '../assets/avatars/thanos.png';
import claudePortrait from '../assets/portraits/claude.png';
import deepseekPortrait from '../assets/portraits/deepseek.png';
import geminiPortrait from '../assets/portraits/gemini.png';
import glmPortrait from '../assets/portraits/glm-v2.webp';
import gptPortrait from '../assets/portraits/gpt-v2.webp';
import grokPortrait from '../assets/portraits/grok.png';
import kimiPortrait from '../assets/portraits/kimi-v3.webp';
import llamaPortrait from '../assets/portraits/llama-v2.webp';
import qwenPortrait from '../assets/portraits/qwen-v2.webp';
import thanosPortrait from '../assets/portraits/thanos.png';
import appLogo from '../assets/avatars/pure_tool.png';
import type { CompanionArtwork } from '../services/coreBridge';
import type { CustomCompanion, PersonaTone } from '../types/protocol';

export interface CharacterProfile {
  id: PersonaTone;
  name: string;
  shortTag: string;
  title: string;
  accentColor: string;
  cardGradient: string;
  auraColor: string;
  avatar: string;
  avatarIsPixelArt: boolean;
  portrait: string;
  anchors: string[];
  edgeVoiceSummary: string;
  minimaxVoiceSummary: string;
  sampleCatchphrase: string;
  voiceDesignPrompt: string;
  voiceTagsEn: string;
}

/**
 * Calibrated GameMate companion roster (`BV1mjxj6dEAe` 3-part voice prompts + visual sheets).
 */
export const CHARACTER_ROSTER: CharacterProfile[] = [
  {
    id: 'tsundere_tease',
    name: 'DeepSeek 娘',
    shortTag: '大肥鱼',
    title: '甜软带奶气的摸鱼鲸鱼娘',
    accentColor: '#3b82f6',
    cardGradient: 'linear-gradient(160deg, rgba(30, 58, 138, 0.72), rgba(15, 23, 42, 0.92))',
    auraColor: 'rgba(59, 130, 246, 0.28)',
    avatar: deepseekAvatar,
    avatarIsPixelArt: false,
    portrait: deepseekPortrait,
    anchors: ['甜软奶气', '被叫大肥鱼会急', '听到开饭秒乖'],
    edgeVoiceSummary: '晓艺甜软声线 (+4% / +4Hz)',
    minimaxVoiceSummary: 'Cute_Spirit (1.02x)',
    sampleCatchphrase: '我才不是大肥鱼！……开饭了吗？',
    voiceDesignPrompt:
      '我的声音要甜、要软，带一点奶气（15-17岁少女）。被叫大肥鱼会气鼓鼓急促反驳，但只要听到开饭，马上就好了。',
    voiceTagsEn:
      'Sweet soft anime girl voice with slight childish milkiness, bubbly when teased, instantly cheerful at mealtime.',
  },
  {
    id: 'gentle_buddy',
    name: 'ChatGPT 娘',
    shortTag: '磁性御姐',
    title: '偏低磁性的见过大场面御姐',
    accentColor: '#8b5cf6',
    cardGradient: 'linear-gradient(160deg, rgba(91, 33, 182, 0.62), rgba(15, 23, 42, 0.92))',
    auraColor: 'rgba(139, 92, 246, 0.26)',
    avatar: gptAvatar,
    avatarIsPixelArt: false,
    portrait: gptPortrait,
    anchors: ['偏低磁性', '气息极稳', '慵懒笑意托底'],
    edgeVoiceSummary: '晓晓偏低御姐声线 (-2% / -6Hz)',
    minimaxVoiceSummary: 'Wise_Women (0.98x)',
    sampleCatchphrase: '[轻笑]什么场面我没见过？放心，交给姐姐。',
    voiceDesignPrompt:
      '26-30岁成熟大姐的声音，偏低、有磁性，气息很稳。从容自信，带一点慵懒的笑意，像见过大场面的人。',
    voiceTagsEn:
      'Mature confident big-sister voice, rich low-mid magnetic timbre, steady breath, slightly languid warm amusement.',
  },
  {
    id: 'claude_gentle',
    name: 'Claude 娘',
    shortTag: '温暖克制',
    title: '温暖偏中低的克制温柔大小姐',
    accentColor: '#ea580c',
    cardGradient: 'linear-gradient(160deg, rgba(154, 52, 18, 0.68), rgba(24, 16, 14, 0.92))',
    auraColor: 'rgba(234, 88, 12, 0.26)',
    avatar: claudeAvatar,
    avatarIsPixelArt: false,
    portrait: claudePortrait,
    anchors: ['温暖偏中低', '咬字干净从容', '偶不好意思轻笑'],
    edgeVoiceSummary: '晓臻温润声线 (-3% / -3Hz)',
    minimaxVoiceSummary: 'female-chengshu (0.95x)',
    sampleCatchphrase: '别着急，我们慢慢想。[轻笑]我会一直在这里。',
    voiceDesignPrompt:
      '二十多岁的女声，温暖、偏中低，语速从容，咬字干净。温柔藏在克制里，偶尔会不好意思地轻笑。',
    voiceTagsEn:
      'Warm mid-low young woman voice in her 20s, unhurried pace, crisp clean diction, restrained gentleness with shy soft chuckles.',
  },
  {
    id: 'savage_roast',
    name: 'Grok 娘',
    shortTag: '坏笑毒舌',
    title: '微微沙哑尾音下压的坏笑哥特娘',
    accentColor: '#e11d48',
    cardGradient: 'linear-gradient(160deg, rgba(136, 19, 55, 0.72), rgba(17, 12, 20, 0.94))',
    auraColor: 'rgba(225, 29, 72, 0.28)',
    avatar: grokAvatar,
    avatarIsPixelArt: false,
    portrait: grokPortrait,
    anchors: ['微哑烟嗓', '尾音下压', '心软突然放轻'],
    edgeVoiceSummary: '晓艺低沉酷飒声线 (+8% / -9Hz)',
    minimaxVoiceSummary: 'female-yujie · angry (1.08x)',
    sampleCatchphrase: '[冷笑]就这？杂鱼～……行吧，下次我陪你。',
    voiceDesignPrompt:
      '18-21岁微微沙哑的女声，带着坏笑，尾音往下压，懒洋洋又锋利。嘴上不饶人，心软时会突然放轻。',
    voiceTagsEn:
      'Slightly raspy playful gothic girl voice, lazy yet razor-sharp, downward cheeky endings, suddenly softens when caring.',
  },
  {
    id: 'qwen_lively',
    name: '千问娘',
    shortTag: '国风千金',
    title: '温婉字正腔圆的国风大小姐',
    accentColor: '#6366f1',
    cardGradient: 'linear-gradient(160deg, rgba(67, 56, 202, 0.68), rgba(15, 23, 42, 0.92))',
    auraColor: 'rgba(99, 102, 241, 0.26)',
    avatar: qwenAvatar,
    avatarIsPixelArt: true,
    portrait: qwenPortrait,
    anchors: ['字正腔圆', '不急不缓', '拿折扇遮嘴偷笑'],
    edgeVoiceSummary: '晓晓温婉标准音 (-2% / +2Hz)',
    minimaxVoiceSummary: 'Sweet_Lady · happy (0.97x)',
    sampleCatchphrase: '茶给你沏好了。[轻笑]嫌烫？那我替你吹一吹。',
    voiceDesignPrompt:
      '20-24岁温婉端庄的年轻女声，字正腔圆，不急不缓。照顾人的时候带点俏皮，笑起来像拿扇子挡着。',
    voiceTagsEn:
      'Gentle poised young woman voice, clear standard articulation, calm unhurried rhythm, playful warmth like smiling behind a folding fan.',
  },
  {
    id: 'gemini_quirky',
    name: 'Gemini 娘',
    shortTag: '哈基米喵',
    title: '明亮偏高一兴奋就打结的哈基米',
    accentColor: '#a855f7',
    cardGradient: 'linear-gradient(160deg, rgba(126, 34, 206, 0.68), rgba(18, 14, 34, 0.92))',
    auraColor: 'rgba(168, 85, 247, 0.28)',
    avatar: geminiAvatar,
    avatarIsPixelArt: false,
    portrait: geminiPortrait,
    anchors: ['明亮高音', '语速很快', '藏不住笑声'],
    edgeVoiceSummary: '晓艺元气急促声线 (+14% / +7Hz)',
    minimaxVoiceSummary: 'female-shaonv · happy (1.13x)',
    sampleCatchphrase: '等等等等，你看那个！好好玩，我们一起去看看嘛！',
    voiceDesignPrompt:
      '15-17岁明亮、偏高的声音，语速很快，像一只突然发现新东西的猫。一兴奋话就打结，笑声藏不住。',
    voiceTagsEn:
      'Bright high-pitched energetic catgirl voice, fast bubbly pacing, gets excitedly tongue-tied with irrepressible giggles.',
  },
  {
    id: 'glm_fox',
    name: '智谱 GLM 娘',
    shortTag: '认真班长',
    title: '清亮干脆一字一顿的认真黑狐班长',
    accentColor: '#64748b',
    cardGradient: 'linear-gradient(160deg, rgba(51, 65, 85, 0.72), rgba(10, 15, 28, 0.94))',
    auraColor: 'rgba(100, 116, 139, 0.28)',
    avatar: glmAvatar,
    avatarIsPixelArt: true,
    portrait: glmPortrait,
    anchors: ['清亮干脆', '一字一顿', '被夸就结巴'],
    edgeVoiceSummary: '晓艺清晰班长声线 (+3% / -1Hz)',
    minimaxVoiceSummary: 'Warm_Girl (1.06x)',
    sampleCatchphrase: '第三行有个错字，我已经改好了……[结巴]夸、夸我也没用！',
    voiceDesignPrompt:
      '18-21岁清亮干脆的年轻女声，一字一顿，像认真检查错字的理科班长。被夸的时候会结巴，还要假装镇定。',
    voiceTagsEn:
      'Crisp clear young woman voice, articulate word-by-word delivery like a diligent class monitor, adorably stammers when praised.',
  },
  {
    id: 'kimi_moon',
    name: 'Kimi 娘',
    shortTag: '月光耳语',
    title: '很轻气声的月光下读书少女',
    accentColor: '#818cf8',
    cardGradient: 'linear-gradient(160deg, rgba(49, 46, 129, 0.72), rgba(12, 16, 32, 0.94))',
    auraColor: 'rgba(129, 140, 248, 0.26)',
    avatar: kimiAvatar,
    avatarIsPixelArt: true,
    portrait: kimiPortrait,
    anchors: ['很轻气声', '安静留白', '月光耳语感'],
    edgeVoiceSummary: '晓雨柔和慢气声 (-10% / +1Hz)',
    minimaxVoiceSummary: 'female-tianmei (0.90x)',
    sampleCatchphrase: '嘘……[耳语]这一段很美，我读给你听。',
    voiceDesignPrompt:
      '18-20岁很轻的气声，安静、柔和，语速慢，像在月光下读书时，凑近小声跟你说话；非常开心时会清亮起来。',
    voiceTagsEn:
      'Soft airy whispered-adjacent voice, quiet and gentle, slow unhurried pace like reading closely under moonlight.',
  },
  {
    id: 'llama_sleepy',
    name: 'Llama 娘',
    shortTag: '被窝软糯',
    title: '软糯带鼻音的被窝困倦兽耳娘',
    accentColor: '#38bdf8',
    cardGradient: 'linear-gradient(160deg, rgba(12, 74, 110, 0.62), rgba(15, 23, 42, 0.92))',
    auraColor: 'rgba(56, 189, 248, 0.24)',
    avatar: llamaAvatar,
    avatarIsPixelArt: true,
    portrait: llamaPortrait,
    anchors: ['软糯鼻音', '全场最慢', '尾音拖长'],
    edgeVoiceSummary: '晓雨超慢软糯声线 (-14% / -2Hz)',
    minimaxVoiceSummary: 'female-tianmei (0.85x)',
    sampleCatchphrase: '[打哈欠]唔……再陪我待五分钟嘛，就五分钟。',
    voiceDesignPrompt:
      '17-19岁软糯、带点鼻音的困倦女声，语速全场最慢，说着说着就把尾音拖长，像刚睡醒缩在被子里。',
    voiceTagsEn:
      'Soft slightly nasal sleepy anime girl voice, very slow relaxed pacing, trailing off warmly like waking up under blankets.',
  },
  {
    id: 'thanos_bro',
    name: '校园灭霸',
    shortTag: '校园扎啤',
    title: '中文互联网恶搞版',
    accentColor: '#9333ea',
    cardGradient: 'linear-gradient(160deg, rgba(107, 33, 168, 0.72), rgba(17, 12, 28, 0.94))',
    auraColor: 'rgba(168, 85, 247, 0.28)',
    avatar: thanosAvatar,
    avatarIsPixelArt: false,
    portrait: thanosPortrait,
    anchors: ['扎啤吧', '不是哥们儿', '我要打响指了'],
    edgeVoiceSummary: '云健低音炮 (+2% / -10Hz)',
    minimaxVoiceSummary: 'male-qn-jingying (-4)',
    sampleCatchphrase: '不是哥们儿，这都能躺？再送我要打响指了啊！',
    voiceDesignPrompt:
      '电影反派般浑厚磁性的男低音炮，语速松弛像寝室铁哥们儿唠嗑，破防急眼时重音咬字放狠话。',
    voiceTagsEn:
      'Deep cinematic villain bass voice delivered with relaxed comedic college-dorm buddy phrasing and mock outrage.',
  },
];

export function getCharacterProfile(
  tone: PersonaTone,
  custom?: CustomCompanion,
  artwork?: CompanionArtwork,
): CharacterProfile {
  if (tone === 'custom' && custom) {
    return {
      id: 'custom',
      name: custom.name,
      shortTag: '自定义搭档',
      title: '',
      accentColor: 'var(--gm-border-strong)',
      cardGradient: 'var(--gm-glass-card)',
      auraColor: 'var(--gm-hero-fade)',
      avatar: artwork?.avatar ?? appLogo,
      avatarIsPixelArt: true,
      portrait: artwork?.portrait ?? appLogo,
      anchors: [],
      edgeVoiceSummary: '',
      minimaxVoiceSummary: '',
      sampleCatchphrase: '',
      voiceDesignPrompt: '',
      voiceTagsEn: '',
    };
  }
  return CHARACTER_ROSTER.find((c) => c.id === tone) ?? CHARACTER_ROSTER[0];
}
