# gm-continuity QA 套件（续玩 / 本体升级）

工作树：`<worktree>/gm-continuity`（分支 `Wkey999/gm-continuity`，基线 `890706b`）。
本目录只放合成场景、测试驱动与说明，不改产品文件。实现由龙娘/氦基米并行合入，本套件按 2026-12-26 晚间工作树源码编写；若内部签名再变，以接入时的源码为准并同步用例。

## 交付物

| 文件 | 作用 |
|---|---|
| `continuity_acceptance.rs` | 可直接接入 `jarvis-core` 的验收测试（真实核心命令 + 真实 SQLite 存储 + 真实遥测/提醒路径），覆盖 9 类场景 |
| `scenarios.json` | 10 个合成场景的输入、隔离数据、期望与状态（`covered` / `partial`），供集成者核对与后续扩展 |
| `README.md` | 接入方式、运行指令、本次实跑记录、已发现问题 |

## 接入与运行

### 1. 核心验收测试（需集成者加 1 行，本任务未改产品文件）

在 `crates/jarvis-core/src/pipeline/mod.rs` 的 `mod continuity;` 附近加：

```rust
#[cfg(test)]
#[path = "../../../../qa/gm-continuity/continuity_acceptance.rs"]
mod continuity_acceptance;
```

运行：

```bash
cargo test -p jarvis-core --lib continuity_acceptance -- --nocapture --test-threads=1
```

说明：

- 用例全部使用 `Qa::new()` 创建的临时目录 `memory.db`，显式覆写 `memory_store`，不读写真实用户记忆库、密钥、存档或桌面；不启动游戏进程，不联网。
- `qa_telemetry_streak_suggests_goal_once_and_never_writes_note` 走真实的 `BossAttempts::tick` 遥测路径；其余走 `CoreCommand::Continuity`、`continuity_input`、`continuity_ready` 与 `MemoryStore` 的真实实现。
- 本次**没有**运行这组 Rust 测试：接入需要改 `pipeline/mod.rs`（超出「只写 `qa/gm-continuity/`」边界），且当前工作树 `target/` 无缓存、按要求不做全量构建。已用 `rustfmt 1.11.0` 做语法校验（exit 0）。**它尚未算通过**，需接入后实跑并回填结果。

### 2. 面板组件真实测试（本次已实跑）

```bash
node --test crates/jarvis-tauri/tests/gameContinuityPanel.test.mts
```

本次结果（真实输出）：

```text
✔ empty gameLabel renders empty state and disables all action buttons
✔ populated game shows progress, goal, source, updatedAt, mute label and error alert
tests 2 / pass 2 / fail 0
```

### 3. 验收口径

- 只有「接入后的 Rust 用例全绿 + 面板测试通过 + 集成者确认」才算产品通过。
- 本套件不含静态脚本自检；`scenarios.json` 是数据，不是通过证明。

## 场景矩阵

| 场景（scenarios.json） | 对应类别 | 真实代码用例 | 状态 |
|---|---|---|---|
| cross-day-goal-followup | 跨天目标跟进 | `qa_cross_day_goal_persists_and_followup_is_gated` | covered |
| telemetry-suggestion-no-autowrite | 跨天目标跟进 / 自动识别与手动 | `qa_telemetry_streak_suggests_goal_once_and_never_writes_note` | covered |
| repeated-signal-dedup | 连续信号去重 | `qa_repeated_signals_dedup_and_do_not_duplicate_followups` | partial（事件层未去重，见发现 2） |
| low-confidence-signal | 低置信度 | 安全等价物：`qa_game_identity_validation_auto_vs_manual`、`qa_voice_commands_privacy_and_length_limits` | partial（无自动置信度通道，待口径） |
| same-goal-name-different-games | 不同游戏同名目标 | `qa_same_goal_name_isolated_between_games` | covered |
| forget-after-restart | 重启后忘记 | `qa_forget_survives_restart_and_purge_clears_notes` | covered |
| mute-reminders | 关闭提醒 | `qa_mute_cancels_elden_ring_boss_followup_only` | covered |
| late-event-after-switch | 切游戏后迟到事件 | `qa_late_signal_after_game_switch_is_rejected` | covered |
| auto-vs-manual | 自动识别与手动 | `qa_game_identity_validation_auto_vs_manual` + 遥测建议用例 | partial（手动 `note_key` 无测试入口，见发现 3） |
| diagnose-failure-cancel | 诊断失败/取消 | `qa_diagnose_readonly_and_cancel_does_not_mutate` | covered（失败分支见现有 `continuity::tests::failure_recovery_and_diagnostic`） |

## 已发现问题 / 待确认（按当前源码核对）

1. **诊断文本与状态/事件不一致**：`crates/jarvis-core/src/pipeline/continuity.rs:171-175` 先把 `note.clone()` 写入 `state.continuity` 并广播 `ContinuityChanged`，随后才 `note.diagnostic = report`。结果是命令返回值带 `diagnostic`，但 `state.continuity` 与事件订阅者拿到的 payload 没有诊断文本；同时 `diagnose` 也会递增 revision。若前端只靠事件更新会丢诊断结果。
2. **事件级未去重**：`continuity.rs:169-174` 每次 `load`/`save`/`diagnose` 都递增进程级 `REVISION` 并广播 `ContinuityChanged`，即使内容完全相同。内容与提醒层已去重（单行覆盖、`boss_duplicate`），若「连续信号去重」要求事件静默需补。
3. **手动绑定与法环提醒撤销不衔接**：手动绑定的笔记键取可执行文件路径哈希（`universal.rs:368`，`note_key`），而撤销 `boss_followup` 只认 `key == "elden_ring"`（`memory_store/continuity.rs:97`）。手动绑定的法环不会撤销待跟进提醒。另外 `Target::note_key` 没有现成测试入口（字段私有），需在 `universal.rs` 测试模块补「同路径稳定、异路径不同、epoch 变化不变」单测。
4. **跨天目标未进入 LLM 上下文**：`brain/prompt.rs` 目前只加了测试占位字段，未注入续玩记录；「跨天目标跟进」当前由本地口令、面板与法环次日 `boss_followup` 提醒承载。若要求 AI 主动提及或带入对话，需要另行定义。
5. **低置信度自动信号无接口**：当前自动通道只有离线遥测「同一会话三次阵亡 → 1 次建议 + 1 条次日提醒」（`reminders.rs:476-518`），没有置信度阈值或自动落库 API。真正的低置信度自动提取场景需龙娘给出阈值与处理口径后再补驱动。
6. **测试隔离风险**：现有 `continuity::tests` 使用 `JarvisRuntime::new_synthetic()` 但未显式覆写 `memory_store`，依赖 `cfg(test)` 下 `secrets::app_config_dir()` 的 thread-local 临时目录（`secrets.rs:28-38`）。在 `--test-threads=1` 或同线程串行时多个测试会共用同一个 `memory.db`，可能互相污染。本套件 `Qa` 已显式 `MemoryStore::at(temp)`；建议产品侧测试也照 `pipeline/memory.rs` 测试做法显式隔离。
7. **协议约定（已核对一致）**：`CoreCommand::Continuity` 的 `revision` 为必填（`protocol.rs:1025`），省略会反序列化失败；前端 `MemorySettingsCard.tsx:23` 已发送。`SnapshotStatus.continuity` 有 `serde(default)` 兼容旧快照。后端长度上限 240（`memory_store/continuity.rs:47`）与面板 `MAX_NOTE_LENGTH = 240` 一致；240 通过、241 拒绝、空双字段拒绝已在用例中覆盖。
