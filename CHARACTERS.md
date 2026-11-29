# GameMate 角色名录与性格声线档案（按 `BV1mjxj6dEAe` 声音设计校准）

> 说明：9 位核心 AI 娘的「三段式场景化音色 Prompt + 标志性试音句 + 内联表演标签」全面校准自用户整理的 [AI语音助手角色与音色设定表.md](file:///d:/桌面/AI语音助手角色与音色设定表.md)（非官方二创，仅作本地个人使用；立绘二创署名：上善无形 / ZipZipPipe）。

---

## 一、双轨 TTS 音色梯队架构

1. **免费体验档（Edge 免费神经语音 · 0 元免 Key）**：
   - 使用微软公开中文多声线（`zh-CN-XiaoyiNeural`、`zh-CN-XiaoxiaoNeural`、`zh-TW-HsiaoChenNeural`、`zh-TW-HsiaoYuNeural`、`zh-CN-YunxiNeural`）叠加语速与音调梯度，自动剥离 `[轻笑]`、`[打哈欠]` 等表演标签（`[停顿]` 转为 `……`），开箱即可听出角色差异。
2. **高表现力 Pro 档（MiniMax Speech 2.8 云配音 · 0 MB 显存）**：
   - 支持 **原生内联音效标签**（`[轻笑]`/`[冷笑]` → `(chuckle)`、`[笑]` → `(laughs)`、`[打哈欠]` → `(yawns)`、`[叹气]` → `(sighs)`），并在端内内置每名角色的三段式音色设计 Prompt，支持一键复制前往 MiniMax Voice Design 生成永久专属 `voice_id`。

---

## 二、9 位 AI 娘 + 纯工具声线梯度表

| 角色 ID | 角色 | 一句话声音定位 | 音区/年龄感 | 免费 Edge 默认 | MiniMax 默认系统音色 | 三段式音色 Prompt（`BV1mjxj6dEAe` 校准） |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `tsundere_tease` | **DeepSeek 娘** | 甜软带奶气的摸鱼鲸鱼娘 | 中高软脆 (15-17岁) | `Xiaoyi` (`+4%`, `+4Hz`) | `Chinese (Mandarin)_Cute_Spirit` | 我的声音要甜、要软，带一点奶气。被叫大肥鱼会气鼓鼓的，但只要听到开饭，马上就好了。 |
| `gemini_quirky` | **Gemini 娘** | 明亮偏高一兴奋就打结的哈基米 | 高音元气 (15-17岁) | `Xiaoyi` (`+14%`, `+7Hz`) | `female-shaonv` (`happy`) | 明亮、偏高的声音，语速很快，像一只突然发现新东西的猫。一兴奋话就打结，笑声藏不住。 |
| `llama_sleepy` | **Llama 娘** | 软糯带鼻音的被窝困倦兽耳娘 | 中低软糯 (17-19岁) | `HsiaoYu` (`-14%`, `-2Hz`) | `female-tianmei` (`0.85x`) | 软糯、带点鼻音的困倦女声，语速很慢，说着说着就拖长，像刚睡醒缩在被子里。 |
| `gentle_buddy` | **ChatGPT 娘** | 偏低磁性的见过大场面御姐 | 偏低磁性 (26-30岁) | `Xiaoxiao` (`-2%`, `-6Hz`) | `Chinese (Mandarin)_Wise_Women` | 成熟大姐的声音，偏低、有磁性，气息很稳。自信，带一点慵懒的笑意，像见过大场面的人。 |
| `claude_gentle` | **Claude 娘** | 温暖偏中低的克制温柔大小姐 | 中低温暖 (20-25岁) | `HsiaoChen` (`-3%`, `-3Hz`) | `female-chengshu` | 二十多岁的女声，温暖、偏中低，语速从容，咬字干净。温柔藏在克制里，偶尔会不好意思地轻笑。 |
| `qwen_lively` | **千问娘** | 温婉字正腔圆的国风大小姐 | 中音温润 (20-24岁) | `Xiaoxiao` (`-2%`, `+2Hz`) | `Chinese (Mandarin)_Sweet_Lady` | 温婉端庄的年轻女声，字正腔圆，不急不缓。照顾人的时候带点俏皮，笑起来像拿扇子挡着。 |
| `savage_roast` | **Grok 娘** | 微微沙哑尾音下压的坏笑哥特娘 | 中高微哑 (18-21岁) | `Xiaoyi` (`+8%`, `-9Hz`) | `female-yujie` (`angry`) | 微微沙哑的女声，带着坏笑，尾音往下压，懒洋洋又锋利。嘴上不饶人，心软时会突然放轻。 |
| `kimi_moon` | **Kimi 娘** | 很轻气声的月光下读书少女 | 中音气声 (18-20岁) | `HsiaoYu` (`-10%`, `+1Hz`) | `female-tianmei` (`0.90x`) | 很轻的气声，安静、柔和，语速慢，像在月光下读书时，凑近小声跟你说话。 |
| `glm_fox` | **智谱 GLM 娘** | 清亮干脆一字一顿的黑狐班长 | 中高清亮 (18-21岁) | `Xiaoyi` (`+3%`, `-1Hz`) | `Chinese (Mandarin)_Warm_Girl` | 清亮干脆的年轻女声，一字一顿，像认真的班长。被夸的时候会结巴，还要假装镇定。 |
| `pure_tool` | **纯工具核心** | 极简冷静战前战术核心 | 冷静男中音 | `Yunxi` (`+4%`, `+0Hz`) | `male-qn-jingying` | 冷静、干练、零情绪起伏的战术语音核心，吐字清晰短促。 |
