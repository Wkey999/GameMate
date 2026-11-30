# 自动聊天系统 · 实现总结（供代码评审）

## 1.2.7 实现核对

- 法环离线模式下，检测到新装备后，程序先播一条轻量提示。玩家明确说「讲讲刚捡到的」一类问题时，再按本地图鉴答复。缺少名称时可用背包截图补充。
- 闲置搭话使用角色台词池。玩家发起提问时，主动播报让位。测试仍需要游戏内确认拾取与插话的实际听感。
- 启动准备助手是独立的本地规则应答。它使用系统报告和当前配置状态，未配置对话 Key 时也可用。

以下为最初的实现交接记录，版本与数据流以对应历史提交为准。

> 作者：WorkBuddy（Claude）
> 基线：GameMate v1.2.3（已含实时攻略 / NPC 查证 / 对话续话题）
> 版本：1.2.3 增量，未改版本号（实机验收后随下次发版出）
> 测试：workspace 179 tests 全过（新增 4 组）；cargo check + pnpm build 干净

---

## 一、需求回顾

1. **闲置闲聊**：脱战闲置一段时间后，AI 主动打趣 / 讲宫崎英高段子（复用已内置的段子知识库）。
2. **拾取主动讲解**（暂限《艾尔登法环》）：捡到关键道具 / 获得新装备时，AI 主动询问是否想了解详情；获得装备时介绍是什么、热不热门、好不好用。

硬约束（继承自项目规范）：主动干扰度默认低频、绝不插嘴用户对话、性格只修饰语气不编造事实、离线优先。

---

## 二、总体架构与数据流

```
[ER 进程内存]
  CSGaitemImp（背包实例表 5120 槽）           ← 新增 DLL 读取
        │ 槽位差分（每 500ms）
        ▼
  telemetry json（schema v2，新增 new_equipment[]）
        │ %LOCALAPPDATA%\GameJarvis\telemetry\elden_ring.json
        ▼
[jarvis-core 遥测监视循环（2s 节拍）]
  ④ 消费拾取事件 → session 去重 + 12s 限流
      ├─ 图鉴能对上 param_id → 合成提问走完整 QA 管线（自问自答）
      └─ 对不上 → 固定线路「要不要听来头」+ 暂存 pending_pickup
  ⑤ 闲置判定：脱战 + 无 QA + last_activity 超时 → TeaseEngine 轮换段子
        │
        ▼
  speak_telemetry_event_line / execute_qa_pipeline（既有 TTS + 字幕 + QA 记录通路，全部复用）
```

设计原则：**只加事件源，不改播报通路**。新功能全部挂进既有的主动事件框架（阵亡吐槽 / 卢恩拾回 / Boss 击杀 / 残血提醒同一条管线），因此打断、压低游戏音量、字幕、QA 记录天然继承。

---

## 三、改动明细（按文件）

### 1. `mod/src/lib.rs`（遥测 DLL，Rust cdylib）

- 通过 `eldenring` crate 的 `CSGaitemImp::instance_ptr()`（`#[shared::singleton("CSGaitem")]` 宏提供）读取背包实例表 `gaitems: [Option<OwnedPtr<CSGaitemIns>>; 5120]`。
- **差分算法**：静态 `LazyLock<Mutex<HashMap<slot, (param_id<<8)|cat>>>` 保存上一帧快照；
  - 首次采样仅建基线（背包已有物品不算新拾取）；
  - 槽位新增或内容变化 → 视为拾取，进 `PENDING_EQUIP` 队列；
  - 槽位消失（丢弃/消耗）只更新快照，不播报；
  - 每帧清理超过 `EQUIP_ANNOUNCE_WINDOW_MS = 6000` 的旧事件（应用 2s 轮询，6s 窗口兜丢帧），单帧最多吐 8 条。
- **武器升级去重**：ER 的物品 ID 带 +等级后缀（如 1000025 = 匕首+25），DLL 侧原样上报，应用侧归一。
- JSON 负载新增 `"new_equipment":[{"id":u32,"cat":u8,"t":u64}]`，`schema_version` 1→2；字段带 serde default，**旧 DLL 依然兼容**。
- 全部读取包在 `catch_unwind` 内（与既有雷达代码同风格），静态锁中毒用 `into_inner()` 恢复。
- 注意：`mod/` 是独立 workspace（`[workspace]` 空表 + 独立 Cargo.lock），因依赖面（内存布局库 eldenring 0.14）与主工程完全不同。

### 2. `crates/jarvis-core/src/telemetry.rs`

- `RawTelemetryPayload` + `new_equipment: Vec<RawEquipmentPickup>`（serde default，向后兼容）。
- `EquipmentPickup { item_id, category: &'static str }`：cat 码归一为中文类别（0 武器 / 1 护甲 / 2 护符 / 8 战灰 / 其余 道具）。
- `equipment_announce_key()`：武器按 `id - id%100` 折算基础 ID（升级 1000001→1000000 不重复播报），其余类别原样。
- `LiveTelemetrySnapshot.new_equipment` 标 `#[serde(skip, default)]`——仅应用内部消费，不进前端快照。

### 3. `crates/jarvis-core/src/brain/tease.rs`

- `TeaseEngine` 加 `last_idle_idx` 与 `pick_idle_banter_line()`：轮换选线、绝不连讲同一条。
- `builtin_idle_banter_lines()`：12 个人格 × 4 条台词池，素材从 `rag.rs` 内置「宫崎英高段子库」提炼（接吻锁定狗 / 作业全刷新像坐赐福 / 马桶盖传送陷阱 / 半块符节 / 快慢刀读指令 / 「前有绝景」建言坑）。内容原则：梗是梗，不编造游戏机制。
- 语气风格对齐既有池子（SavageRoast 冷嘲 / TsundereTease 傲娇 / GlmFox 机器人腔 / PureTool 中性……）。

### 4. `crates/jarvis-core/src/protocol.rs`

`PersonaConfig` 新增三个带默认值的 serde 字段（旧配置文件无感升级）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `idle_banter_enabled` | true | 闲置搭话开关 |
| `idle_banter_after_secs` | 300 | 闲置多久搭话（下限 clamp 60s） |
| `pickup_intro_enabled` | true | 拾取装备主动提一句 |

### 5. `crates/jarvis-core/src/pipeline.rs`（核心）

**活跃计时**：新增 `last_activity_at`，在 `execute_qa_pipeline` 入口（用户开口）和 `speak_with_ducking` 入口（任何播报）刷新。播报自刷新意味着搭话后自动重新计时——`idle_banter_after_secs` 同时就是两次搭话的最小间隔，无需额外节流状态。

**监视循环新增两段**（在阵亡检测之后、2s sleep 之前）：

- ④ `consume_equipment_pickups()`：
  1. `announced_equipment: HashSet<u32>` 按 announce_key 做 session 级去重；
  2. `last_pickup_announce_at` 12s 限流——一次开箱爆多件时，第一件立即播，其余塞进 `pending_pickup`；
  3. 能对上图鉴（见 §6）→ 把 `pending_pickup` 记下后**合成提问**（"我刚刚拿到了武器「X」，简要讲讲是什么、热门不热门、好不好用"）`tokio::spawn` 进 `execute_qa_pipeline`——完整吃到图鉴/攻略证据、字幕、TTS、QA 记录，且 `qa_in_flight` 原子量保证绝不与用户提问并发；
  4. 对不上图鉴 → 走 `speak_telemetry_event_line` 固定线路（按类别四选一口吻：武器/护甲/护符/战灰），并记 `pending_pickup`。
- ⑤ 闲置搭话判定：`should_check_death`（running+attached）+ `idle_banter_enabled` + `last_activity` 超时 + 遥测脱战（`!in_combat`）+ `!qa_in_flight` 全部满足才触发，选线后走固定播报通路。

**追问上下文注入**：`pending_pickup` 有效期 3 分钟；`question_touches_pickup()` 宽松关键词匹配（讲讲/它/这件/好用/热门/来头/配哪/想知道……22 个词，宁可多注入不漏），命中则把 `[拾取上下文：刚获得{类别}，param_id={id}，约 N 秒前。无法确定具体名称时不要编造，请玩家在背包选中它发截图给你再详细讲解]` 追加进 cleaned_question，用后即清。设计意图：**不知道名字就诚实转截图路线，禁止 LLM 编造**。

### 6. `crates/jarvis-core/src/brain/item_db.rs`

- `ItemEntry` 加可选 `id: Option<u32>` 字段（serde default，基础图鉴 5109 条无 ID 不受影响）。
- `item_by_param_id(param_id, category)`：按 param ID 查图鉴，优先 kind 类别一致的条目；基础包查不到时自然返回 None → 走固定线路。
- ID 映射是**热更新口**：`%APPDATA%\GameJarvis\packs\items_zh.json` 补 `"id"` 字段即可，社区全物品 ID 表可直接导入，不用改代码。

### 7. `crates/jarvis-tauri`（前端）

- `types/protocol.ts`：PersonaConfig 三个可选字段。
- `AudioPreferences.tsx`：「闲置时主动搭话」开关 + 间隔滑条（60~900s 步进 60）、「拾取新装备时主动提一句」开关，全部走既有 `onPersonaChange` 保存通路。

---

## 四、关键设计决策（评审重点）

1. **拾取检测选型**：不用事件标志位（flag diff）而用背包实例表差分。理由：flag→物品名映射需要 TreasureBoxParam/ItemLotParam 的行结构偏移，逆向风险高；gaitems 直接给 `item_id`（param ID，社区数据完备），且结构体/单例在 eldenring crate 里是 `#[repr(C)]` 实测过的。代价：Goods 类（关键任务道具）按 crate 注释可能不在 indexed 槽里——**这是已声明的 v1 边界**，实机确认后若确实拿不到，再补 flag 路线（DLL 已有 `CSEventFlagMan::get_flag` 成熟用法）。
2. **名字未知时的降级路径**：不猜名字、不阻塞——先固定线路邀问，追问时注入 param_id + 截图引导。这比「先建全量 ID 表再上线」快一个数量级，且不会因表错而播报错误信息。
3. **限流策略分层**：DLL 窗口 6s（兜丢帧）→ 应用 session 去重（防重登重播）→ 12s 播报限流（防开箱连爆）→ 闲置间隔 ≥60s（防骚扰）。每层独立可测。
4. **QA 合成提问复用主管线**：拾取自答不是旁路硬拼 TTS，而是走 `execute_qa_pipeline`，天然继承门控（typed=true 直放行）、`qa_in_flight` 互斥、打断、证据展示。代码量最小、行为一致性最高。

---

## 五、已知边界与后续

| 项 | 状态 | 后续 |
|---|---|---|
| Goods 类（关键任务道具）是否可检测 | 待实机确认 | 不可则加 flag 路线 |
| ID→中文名映射 | 外部包机制已就绪，内置表为空 | 导入社区全物品 ID 表（ali213/Yapped 数据均有公开表） |
| 「热不热门好不好用」的判断质量 | 依赖图鉴 effect + RAG 攻略证据 | 可在 item_zh.json 外部包补 `meta` 字段（出场率/流派） |
| 实机验收 | 未做（本环境无游戏进程） | ① 挂机 5 分钟听段子 ② 捡新武器听播报+追问 ③ 检查 Mod 目录 DLL 为 12-01 版本 |

## 六、测试覆盖

- `parses_new_equipment_into_labeled_pickups`：v2 负载解析 + 类别归一 + v1 旧负载兼容
- `weapon_upgrade_levels_collapse_into_base_id`：+等级折算（武器折、护符/战灰不折）
- `idle_banter_rotates_without_repeat`：轮换不重复 + 池规模
- `pickup_question_matching_is_loose`：追问关键词匹配正反例
- 既有 179 测试无回归（含 prompt.rs/pipeline.rs 里 6 处 LiveTelemetrySnapshot 测试字面量同步补字段）

---

*产物：`GameMate_1.2.3_x64-setup.exe`（44.4 MiB）、`gamemate_er_telemetry.dll`（256 KB，已替换至 ModEngine 目录与安装版 resources）。*
