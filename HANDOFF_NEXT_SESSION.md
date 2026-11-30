# GameMate 下一阶段开发交接文档（Handoff -> DeepSeek / 下一位开发 Agent）

> **生成时间**：2026-11-27T17:48+08:00  
> **工作区根目录**：`d:\game\game-jarvis`  
> **语音母带与曲库资产目录**：`d:\game\voice-lab\masters\`、`d:\game\voice-lab\songs\`  
> **当前任务目标**：修复以下两个 P0 体验问题，并保持《艾尔登法环》语音伴侣稳定性与离线扩展：
> 1. **P0-1**：按角色隔离多轮对话记忆 + 历史气泡锁定原发言人（防角色切换串台）
> 2. **P0-2**：方案 **A + C** —— 修准法环 `m39`（古遗迹断崖）地图 ID 误判 + 从大模型 Prompt 中剥离易滞后的存档位置字段，确立「玩家当场告知 > 实时截屏画面 > 历史记忆」优先级（界面顶部蓝条保留不变）

---

## 一、架构与运行约束（务必遵守）

1. **核心离线与解耦约束**：
   - `jarvis-core` 严格零 GUI 框架依赖（不得依赖 `tauri`），保持与前端完全解耦。
   - **禁止新增第三方 Cargo crate**，全部 Rust 构建使用 `--offline`。
   - **严禁进程注入**；仅允许只读内存/存档与桌面截屏；音频链路（WASAPI + VAD + 本地 SenseVoiceSmall CPU + Edge/云端 TTS + MCI）保持 `0 MB` 显存占用。
   - 切勿修改 `d:\game\voice-lab\masters\` 下的母带 `.wav` 音频资产与 `manifest.json` 既有字段结构。
2. **禁止强杀用户已启动的客户端进程**：
   - 编译 `jarvis-tauri.exe` 前务必先用 `Get-Process jarvis-tauri -ErrorAction SilentlyContinue` 检查是否正在运行。
   - 若正在运行（避免覆盖冲突 `os error 5`），先跑 `cargo check --release -p jarvis-tauri --features custom-protocol --offline` 验证零报错，再提示用户手动关掉窗口；确认退出后再执行正式 Release 打包。

---

## 二、当前已验证基线状态

最近一次完整测试与打包均已通过（后续仅写入本交接文档，未改代码）：

- **`cargo test --workspace --offline`**：
  - `jarvis-core`：**70 passed; 0 failed**
  - `jarvis-daemon`：**1 passed; 0 failed**
- **`pnpm build`**（位于 `crates\jarvis-tauri`，运行 `tsc --noEmit && vite build`）：零错误通过
- **最新 Release 二进制**：`d:\game\game-jarvis\target\release\jarvis-tauri.exe`（`2026/11/27 17:23:18`，`19,058,688` 字节）

### 本阶段已完成的主要能力（勿重复返工）
1. **API Key 按服务商 DPAPI 独立隔离**：
   - 大模型 Key 分文件落盘为 `api_key_gemini.dpapi` / `api_key_deepseek.dpapi` / `api_key_openai.dpapi` / `api_key_custom.dpapi`（`crates\jarvis-core\src\secrets.rs`），附旧版单文件 `AIza` 校验守卫。
   - TTS Key 按引擎独立落盘（`fish-tts` / `mimo-tts` / `minimax-tts` / `openai-tts`）。
   - 前端 `SettingsDialog.tsx` 切换预设时清空输入并独立显示状态徽章。
2. **低延迟端到端链路**：
   - `WinHTTP` 进程级 `OnceLock` 连接池复用 + GET 搜索 `2s~3s` 紧超时 + `503/429` 自动等待 `800ms` 重试一次（`brain/http.rs`、`brain/mod.rs`）。
   - `StreamSentenceEmitter` + `run_multimodal_qa_streaming`：SSE 首句达到 `12` 个非空白字符（含逗号）或句末标点立即送入后台流式 TTS（`spawn_streaming_tts_consumer`，最多预取 1 句）。
   - `png::Compression::Fast` 加速 RGB 截屏压缩（`vision/mod.rs`）。
   - ASR 与按需抓帧、白名单攻略检索（`2200ms` 超时）并行执行。
3. **双门限滞回 VAD + 语音打断（Barge-In）**：
   - `crates\jarvis-core\src\audio\mic.rs`：`onset_threshold = 0.05`、`continue_threshold = 0.022`、`hangover_frames = 45`（约 700ms）、`PREROLL_SAMPLES` 约 450ms、单句上限 16s。
   - 播报期 `suppress_auto_vad` 期间持续保留预录缓冲，检测到持续高电平（`>= 0.14` 连续 7 帧）触发 `VadTransition::BargeInDetected`，同步清 `suppress_auto_vad` 并调用 `interrupt_active_speech()` 秒切播报同时无缝录下插话。
   - `crates\jarvis-core\src\brain\gate.rs` 已扩充中文停顿/打断短句词表。
4. **灭霸新资产、Fish 云端预设与 0ms 固定台词预热**：
   - `thanos.png` 立绘/头像已替换；`manifest.json` 的 `voices.thanos`、`voices.grok`（`f535098621404a2e8013cc6dfac157c1`）与 `voices.deepseek`（`4fa1e2b47a9e46a4ae1806b0f7067f3f`）已接入 `fish_reference_id` 与可选下拉预设，保留显式 `"auto"` 回退本地 `.wav` 母带。
   - 搭档大厅支持 `PreviewPersonaVoice` 试听与 `PrewarmPersonaVoiceCache`（`0ms 缓存 N/M`）。
5. **当前运行期收敛《艾尔登法环》与不串百科/不乱念存档**：
   - `brain/rag.rs` 提高 `NOISE_GATE_MIN_SCORE = 3.6` + `CASUAL_STOPWORDS` 停用词过滤，防日常闲聊撞中无关攻略。
   - `pipeline.rs` 检索锁定 `elden_ring`，`NoGame` 待命闲聊默认不注入 `save_summary`（仅显式问存档/角色/法环词时注入），非看屏闲聊跳过桌面抓帧。
   - `rag.rs` + `prompt.rs` 已内置口语对话体「宫崎英高小时候的故事 / 老贼美学梗 / 三百六十五里路改词」。
   - `audio/songs.rs` + `d:\game\voice-lab\songs\songs.json` 已就绪本地热加载 `0ms` 真唱播放通道（含 `persistent: true` 防误删）。

---

## 三、P0-1 待修任务：按角色隔离多轮对话记忆 + 历史消息锁定发言角色

### 现象与根因（已确认）
用户在运行期从 **灭霸（`thanos_bro`）** 切换到 **DeepSeek 娘（`tsundere_tease`）** 继续聊天时，发生两处“串台”：
1. **后端语言风格串台**：`crates\jarvis-core\src\pipeline.rs` 中 `conversation_history` 与 `last_turn_at` 为全系统唯一共享槽位。切换角色后，灭霸前 4 轮带「不是哥们 / 紫薯精 / 钢志强」口癖的 `assistant` 回复继续作为上下文发给大模型，导致 DeepSeek 娘直接延续灭霸语调说话。
2. **前端历史气泡头像与昵称串台**：`crates\jarvis-tauri\src\components\ControlDeck.tsx`（L588-L612）渲染 `evidenceFeed` 时直接读取当前选中的 `activeCharacter.avatar` 与 `activeCharacter.name`，导致切换角色后旧消息的头像和名字全部跟着变成新角色。

### 具体改动清单（共 4 个文件）

#### 1. `crates\jarvis-core\src\protocol.rs`
在 `QaEvidenceRecord`（L244-L254）末尾新增可选字段（保持向后兼容反序列化）：
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaEvidenceRecord {
    pub id: String,
    pub timestamp_ms: u64,
    pub question: String,
    pub answer: String,
    pub screenshot_thumb_path: Option<String>,
    pub evidence_sources: Vec<String>,
    pub first_token_ms: u32,
    pub refused: bool,
    #[serde(default)]
    pub persona_tone: Option<PersonaTone>,
}
```

#### 2. `crates\jarvis-core\src\pipeline.rs`
- 引入 `std::collections::HashMap`。
- 将 `JarvisRuntime` 的单槽位记忆改为按 `persona_id`（`tone.as_id().to_string()`）分桶：
  - `conversation_history: Arc<Mutex<HashMap<String, Vec<ChatTurn>>>>`
  - `last_turn_at: Arc<Mutex<HashMap<String, Instant>>>`
- `snapshot_valid_history(&self, tone: &PersonaTone) -> Vec<ChatTurn>`：
  - 仅检查和清理 `key = tone.as_id()` 对应桶的过期状态（超过 `CONVERSATION_TTL_SECS` 时仅移除该角色桶并把当前 `conversation_turns` 置 0）。
- `execute_qa_pipeline`：
  - `let active_tone = snapshot_before.persona_config.tone.clone();`
  - 调用 `self.snapshot_valid_history(&active_tone).await`。
  - 当 `!outcome.refused` 时，将本轮追加到 `hist_map.entry(active_tone.as_id().to_string()).or_default()`，同样保留最多 `MAX_CONVERSATION_TURNS`（4 轮），更新 `last_turn_at` 中对应 key 的时间戳；写状态时若当前出战角色仍是 `active_tone`，才更新 `guard.conversation_turns`（防止异步请求返回期间用户刚好切走角色）。
- **状态同步位置排查（已定位的全部引用点）**：
  - `CoreCommand::UpdatePersonaConfig(cfg)`：切换出战角色后，同步将 `guard.conversation_turns` 更新为新角色当前未过期桶的长度（需清理超时桶或调用 helper `active_valid_turn_count(&cfg.tone)`）。
  - `CoreCommand::ClearConversation`（L799-L800）：推荐仅清空**当前出战角色**对应桶并把 `guard.conversation_turns = 0`（不破坏其他搭档各自保留的话题）；在游戏切换 `game_changed`（L495-L496）时则 `.clear()` 整个 `HashMap` 以防旧游戏记忆带入新游戏。
  - 全部 `QaEvidenceRecord { ... }` 构造点均补上 `persona_tone`：
    - L610 (`trigger_death_tease`) -> `Some(tone.clone())`
    - L1208 (`match_song_request`) -> `Some(snapshot_before.persona_config.tone.clone())`
    - L1391（缺少 API Key 拒答）-> `Some(active_tone.clone())`
    - L1472（问答成功记录）-> `Some(active_tone.clone())`
    - L1492（LLM 请求失败记录）-> `Some(active_tone)`
    - L1994（ASR 报错记录）-> 读取当前 `runtime.state.read().await.persona_config.tone.clone()` 填入 `Some(...)`
- **新增单元测试**：
  - 在 `pipeline::tests` 新增 `isolates_conversation_history_per_persona`，验证：
    1. 往 `PersonaTone::ThanosBro` 写入一轮包含 `"不是哥们"` 的历史后，切换为 `PersonaTone::TsundereTease` 时 `snapshot_valid_history` 为空、`conversation_turns == 0`；
    2. 切回 `PersonaTone::ThanosBro` 时历史仍在；
    3. 调用 `ClearConversation` 清空当前角色桶时不影响另一角色保留的桶。
  - 更新现有 `clear_conversation_resets_turns_and_history` 测试适配新的 `HashMap` 结构。

#### 3. `crates\jarvis-tauri\src\types\protocol.ts`
在 `QaEvidenceRecord`（L91-L100）添加：
```ts
  persona_tone?: PersonaTone | null;
```
（检查 `crates\jarvis-tauri\src\services\coreBridge.ts` 及 `App.tsx` 的 `SAMPLE_EVIDENCE`，可选字段无需强制破坏现有 mock，必要时也可保留 `persona_tone` 为可选）。

#### 4. `crates\jarvis-tauri\src\components\ControlDeck.tsx`
在 `evidenceFeed.map((item) => { ... })`（L582-L613）内按条解析说话人：
```tsx
{evidenceFeed.map((item) => {
  const speaker = item.persona_tone
    ? getCharacterProfile(item.persona_tone)
    : activeCharacter;
  return (
    <Card key={item.id} variant="muted" padding={3}>
      ...
      <img src={speaker.avatar} alt={speaker.name} ... />
      ...
      <Text size="sm">
        {speaker.name}：{item.answer}
      </Text>
```

---

## 四、P0-2 待修任务（已定方案 A + C）：修准 `m39` 地图表 + 彻底剥离 Prompt 存档位置误导

### 现象与根因（已确认）
1. **地图 ID 表误映**：在 `crates\jarvis-core\src\save\elden_ring.rs`（L152）中，`39..=43` 全被映成 `Some("幽影地 · 地下锻造遗迹 / 小型地牢")`。实际法环里 **`m39`（如 `m39_20_00_00`）是本体上亚坛高原入口的「古遗迹断崖」**，DLC 幽影地小型地牢/锻造遗迹是从 `m40..=43` 开始。
2. **System Prompt 硬压过实时纠错**：
   - `ER0000.sl2` 只在坐赐福/传送/开关菜单时落盘，天然滞后 10～60 秒；
   - `crates\jarvis-core\src\brain\prompt.rs`（L114-L130）把包含区域的 `save.summary_line`、`save.region_name` 以及 `key_flags` 里的 `"地图编号: ..."` 每轮都写进最高权重 `[当前存档只读实证]`，并附带「必须严格以存档实证为准」，导致即便玩家亲口纠正「这里是古遗迹断崖」，下一轮模型重读 System Prompt 仍被掰回旧区域。

### 具体改动清单（共 2 个 Rust 文件，保留前端顶部蓝条展示）

#### 1. `crates\jarvis-core\src\save\elden_ring.rs`（方案 A：修准 `MapId` 映射）
- 在 `map_id_to_region_name`（L152）拆分 `39..=43`：
  ```rust
        39 => Some("古遗迹断崖 / 交界地山体地牢"),
        40..=43 => Some("幽影地 · 地下锻造遗迹 / 墓地 / 小型地牢"),
  ```
- **不要改动** `SaveProgressSummary.summary_line` 和 `region_name` 字段填充（UI 主页顶部状态栏蓝条仍继续展示角色 Lv、游玩时长和最近落盘区域，且修正 `39` 后顶部蓝条也会正确显示「古遗迹断崖」）。
- 在 `maps_elden_ring_map_ids_to_chinese_regions` 单元测试新增断言：
  - `map_id_to_region_name(39, 20, 0, 0)` 等于 `Some("古遗迹断崖 / 交界地山体地牢")` 且不包含 `"幽影地"`；
  - `map_id_to_region_name(41, 0, 0, 0)` 仍含 `"幽影地"`。

#### 2. `crates\jarvis-core\src\brain\prompt.rs`（方案 C + 优先级重排）
- **关键防坑点**：`save.summary_line` 本身在 `elden_ring.rs:398-412` 内部拼接了 `" · 当前区域「{r}」"`！因此**不能在 `prompt.rs` 直接输出 `&save.summary_line`**，否则即使删了 `save.region_name` 行，旧区域依然会通过 `summary_line` 漏进 Prompt！
- 修改 `save_block` 构建逻辑：只拼接**稳定角色与 Build 实证**，完全剔除位置与地图编号：
  - 角色名（`save.character_name`）+ 等级（`save.character_level`）+ 游玩时长（`save.playtime_minutes` 换算 h/m，可选）；
  - `save.key_flags` 中**过滤掉**以 `"地图编号:"` 开头的条目（只保留 `流派倾向`、`八维属性`、`防御提示`、`当前持有卢恩`、`幽影树庇护 / 灵灰庇护` 等高价值数值）；
  - 不输出 `save.region_name`，不直接拼 `save.summary_line`。
- 修改 `【绝对铁律】` 第 3 条，明确**证据可信度优先级**：
  - 写作：**「位置与眼前战局判断严格遵守：玩家当场亲口告知的位置/事实 > 当前实时游戏截屏画面 > 历史对话与百科；严禁用任何过时记录去反驳玩家刚说的话或屏幕画面。」**
- 在 `brain::prompt` 模块末尾新增 `#[cfg(test)] mod tests` 单元测试：
  - 构造包含 `region_name: Some("幽影地 · 地下锻造遗迹 / 小型地牢")`、`summary_line: "角色「Wkey」Lv.266 · 当前区域「幽影地 · 地下锻造遗迹 / 小型地牢」"`、`key_flags: vec!["流派倾向: 全能水桶混合流", "地图编号: m39_20_00_00"]` 的 `SnapshotStatus`，调用 `build_system_prompt(...)`；
  - 断言返回的 Prompt **包含** `"Lv.266"` 和 `"全能水桶混合流"`，且**不包含** `"幽影地 · 地下锻造遗迹"` 与 `"地图编号:"`。

---

## 五、修改完成后的标准验证与编译命令

```powershell
# 1. 全量 Rust 单元测试（须 0 失败、0 警告）
Set-Location d:\game\game-jarvis
cargo test --workspace --offline

# 2. 前端 TypeScript 校验与 Vite 打包
Set-Location d:\game\game-jarvis\crates\jarvis-tauri
pnpm build

# 3. 安全编译 Release（注意勿强杀用户已打开的 jarvis-tauri.exe）
Set-Location d:\game\game-jarvis
$proc = Get-Process jarvis-tauri -ErrorAction SilentlyContinue
if ($proc) {
    Write-Output ("RUNNING_PID=" + ($proc.Id -join ','))
    cargo check --release -p jarvis-tauri --features custom-protocol --offline
} else {
    cargo build --release -p jarvis-tauri --features custom-protocol --offline
    if ($LASTEXITCODE -eq 0) {
        Get-Item "d:\game\game-jarvis\target\release\jarvis-tauri.exe" | Select-Object FullName, LastWriteTime, Length
    }
}
```

---

## 六、可直接发给 DeepSeek 的接棒提示词

> 请先阅读 `d:\game\game-jarvis\HANDOFF_NEXT_SESSION.md`，严格遵循其中的离线编译约束、零显存/只读原则以及“不强杀正在运行的 `jarvis-tauri.exe`”规范，依次完成 **第三章（P0-1：按角色隔离多轮对话记忆 + 历史气泡锁定原发言人）** 和 **第四章（P0-2：方案 A+C 修准法环 `m39` 地图表 + Prompt 剥离存档位置与重排证据优先级）** 的全部代码与单元测试改动，并按第五章命令完成 `cargo test --workspace --offline`、`pnpm build` 和 Release 校验/打包。
