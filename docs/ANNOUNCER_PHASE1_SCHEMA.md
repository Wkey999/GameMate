# 全通道 AI 播报官与通知伴随插件 · Phase 1 后端契约（冻结）

> 适用版本：GameMate 2.3.7（worktree `announcer-238`，分支 `feat/announcer-238`）
> 本文档是 Phase 1 后端与 Phase 2 前端之间**冻结的**命令 / 状态 / 事件 JSON 契约。后端实现位于 `crates/jarvis-core`（协议、仲裁、播报、语音调频、Hook 安装器、Webhook、命名管道）与 `crates/jarvis-tauri/src-tauri`（WinRT 通知监听与字幕桥接）；`crates/gamemate-hook-relay` 为独立转发器可执行文件。

## 1. 通道与信封

- 前端调用 Tauri 命令 `dispatch_core_command`，参数 `{ "cmd": <CoreCommand> }`，返回 `Result<SnapshotStatus, string>`（错误为下方错误码字符串）。
- 核心事件通过 `jarvis-core-event` 推送，载荷为 `CoreEvent`：`{ "event": "<snake_case>", "payload": ... }`。
- 播报官相关事件只有一种：`announcer_state_changed`，`payload` 即 `AnnouncerState`。
- `SnapshotStatus.announcer` 字段同样内嵌 `AnnouncerState`（`snapshot` 与事件载荷结构完全一致）。
- 所有字段均 `#[serde(default)]` 兼容旧配置档；`AnnouncerState` 无额外包装层。

```
CoreCommand 信封:  { "cmd": "announcer_update_config", "payload": { ... } }
CoreEvent   信封:  { "event": "announcer_state_changed", "payload": { ...AnnouncerState } }
```

## 2. 命令（全部为窄命令，均不暴露给 companion RPC）

| cmd | payload | 返回 | 说明 |
|---|---|---|---|
| `announcer_get_state` | 无（可省略 `payload`） | `SnapshotStatus` | 刷新 CLI Hook 状态与快照后返回。前端首次进入面板调用。 |
| `announcer_update_config` | `{ "expected_revision": u64, "patch": object }` | `SnapshotStatus` | 乐观锁 + 原子写 + 失败回滚。成功 `revision = 旧值 + 1`；不匹配返回 `revision_conflict`。 |
| `announcer_preview_hook_install` | `{ "cli_id": string }` | `SnapshotStatus` | 只生成预览（含 diff），不写盘。 |
| `announcer_apply_hook_install` | `{ "cli_id": string }` | `SnapshotStatus` | 写入/更新自己的 Hook 条目；结果在 `hook_results` / `hook_previews` / `last_error`。 |
| `announcer_remove_hook_install` | `{ "cli_id": string }` | `SnapshotStatus` | 仅移除本插件写入且未被用户改动的条目，不触碰 Orca 等其它条目。 |
| `announcer_request_win_notify_access` | 无 | `SnapshotStatus` | 仅当 `desktop_mode_enabled && enabled && win_notify_enabled` 时由宿主在 UI 线程发起 WinRT 权限请求；否则不弹窗并写诊断说明。 |
| `announcer_run_win_notify_diagnostics` | 无 | `SnapshotStatus` | 独立采集 4 项诊断（权限 / 快照 / 订阅 / 真实已观测来源）。 |
| `announcer_test_speak` | `{ "sample_kind"?: string, "text_override"?: string }` | `SnapshotStatus` | 强制 `simulated: true`，不会伪装成真实通知；`sample_kind` 取值 `approval` / `failure` / `task_done` / `im` / `system`（空则 `system`）。 |
| `announcer_clear_queue` | 无 | `SnapshotStatus` | 清空待播队列并停止当前播报、清字幕。 |

### 2.1 `announcer_update_config.patch` 白名单字段

`version` 与 `revision` 由服务端维护，不允许出现在 patch 中（会返回 `announcer_unknown_field`）。patch 必须是非空对象。

可补丁字段：
`enabled`, `desktop_mode_enabled`, `verbosity`, `quiet_until`, `use_fast_model`, `idle_defer_enabled`, `idle_pause_secs`, `approval_reminder_enabled`, `approval_reminder_secs`, `cooldown_secs`, `merge_window_secs`, `event_ttl_secs`, `webhook_enabled`, `webhook_port`, `webhook_token`, `cli_sources`, `win_notify_enabled`, `win_notify_apps`

`win_notify_apps` 整表提交时，若某项 `learned_aumid` 为空，服务端保留旧值（已学到的 AUMID 属于运行时事实）。

### 2.2 错误码（`Err(&'static str)`）

| 错误码 | 含义 |
|---|---|
| `revision_conflict` | `expected_revision` 与当前 `revision` 不一致，需重新 `announcer_get_state` 后重试。 |
| `announcer_invalid_patch` | patch 不是非空对象。 |
| `announcer_unknown_field` | patch 含白名单之外的字段（包括 `revision`/`version`）。 |
| `announcer_invalid_config` | 字段类型/枚举值无法反序列化。 |
| `announcer_invalid_version` / `announcer_invalid_port` / `announcer_invalid_token` / `announcer_invalid_timing` / `announcer_invalid_cli_source` / `announcer_invalid_win_app` | 配置校验失败（范围见 §3.1）。 |
| `persist_failed` | 配置落盘失败（已回滚内存与磁盘，`last_error` 有说明）。 |
| `announcer_unknown_cli` | `cli_id` 不在 `codebuddy` / `codex` / `antigravity` / `claude` / `dsh` 中。 |
| `announcer_install_failed` / `announcer_remove_failed` | 安装/卸载任务异常中止。 |
| `announcer_busy` | `announcer_test_speak` 时语音通道正被占用。 |
| `announcer_invalid_command` | 内部错误，不应出现。 |

## 3. 配置模型 `AnnouncerConfig`

```json
{
  "version": 1,
  "revision": 0,
  "enabled": false,
  "desktop_mode_enabled": false,
  "verbosity": "normal",
  "quiet_until": null,
  "use_fast_model": true,
  "idle_defer_enabled": true,
  "idle_pause_secs": 5,
  "approval_reminder_enabled": true,
  "approval_reminder_secs": 60,
  "cooldown_secs": 20,
  "merge_window_secs": 3,
  "event_ttl_secs": 120,
  "webhook_enabled": false,
  "webhook_port": 18765,
  "webhook_token": "",
  "cli_sources": [
    { "cli_id": "codebuddy", "enabled": true },
    { "cli_id": "codex", "enabled": true },
    { "cli_id": "antigravity", "enabled": true },
    { "cli_id": "claude", "enabled": true },
    { "cli_id": "dsh", "enabled": true }
  ],
  "win_notify_enabled": false,
  "win_notify_apps": [
    { "app_id": "Weixin", "display_name": "微信", "enabled": true, "mode": "source_count_only", "allow_cloud_summary": false, "allow_cloud_tts": false, "aumid_candidates": ["Weixin", "WeChat"], "learned_aumid": null },
    { "app_id": "MSTeams_8wekyb3d8bbwe!MSTeams", "display_name": "Microsoft Teams", "enabled": true, "mode": "source_count_only", "allow_cloud_summary": false, "allow_cloud_tts": false, "aumid_candidates": ["MSTeams_8wekyb3d8bbwe!MSTeams"], "learned_aumid": null },
    { "app_id": "WorkBuddy.WorkBuddy", "display_name": "WorkBuddy", "enabled": true, "mode": "summary_with_body", "allow_cloud_summary": false, "allow_cloud_tts": false, "aumid_candidates": ["WorkBuddy.WorkBuddy"], "learned_aumid": null },
    { "app_id": "WorkBuddy.WorkBuddyAI", "display_name": "WorkBuddy AI", "enabled": true, "mode": "summary_with_body", "allow_cloud_summary": false, "allow_cloud_tts": false, "aumid_candidates": ["WorkBuddy.WorkBuddyAI"], "learned_aumid": null }
  ]
}
```

枚举：
- `verbosity`: `"normal" | "brief" | "muted"`（默认 `normal`）。
- `win_notify_apps[].mode`: `"source_count_only" | "summary_with_body"`（默认 `source_count_only`）。
- `cli_id`: `"codebuddy" | "codex" | "antigravity" | "claude" | "dsh"`。

### 3.1 校验范围（`validate()`）

- `version >= 1`；`webhook_port != 0`；`webhook_token` ≤ 128 字符。
- `idle_pause_secs <= 60`；`approval_reminder_secs ∈ [10, 600]`；`cooldown_secs <= 300`；`merge_window_secs <= 30`；`event_ttl_secs ∈ [10, 600]`。
- `cli_sources` 只能包含已知 `cli_id` 且不重复。
- `win_notify_apps[].app_id` 非空、≤ 128 字符且不重复。

### 3.2 派生语义

- `quiet_until`: Unix 毫秒时间戳；`now_ms < quiet_until` 期间 `quiet_active = true`，`effective_verbosity` 按 `"muted"` 处理，到期自动恢复原 `verbosity`（跨重启持久化）。
- 播报门控（桌面端播报需同时满足）：`enabled && desktop_mode_enabled && effective_verbosity != muted && !quiet_active`，且不处于游戏 PvP / 战斗保护中。桌面开关与游戏内 `proactive.rs` 门控解耦；「切出游戏」不等于开启桌面播报。
- 云端摘要（快速模型）条件：非 `simulated`、`use_fast_model`、且来源允许（`win_notify_apps[].allow_cloud_summary`；IM 预设默认 `false`，即仅来源与计数，不发送正文）。无密钥或 3 秒超时则无缝降级为零模型模板话术。
- 云端 TTS 条件：`win_notify_apps[].allow_cloud_tts`（未配置时默认允许）；为 `false` 时强制本地 SAPI。
- 隐私：历史 `history[].summary` 与 `last_spoken.text` 均为脱敏截断文本（验证码 / 密码 / Token / 卡号 / 手机号 / 身份证号等被替换），日志与诊断不保存通知正文原文。

## 4. 状态模型 `AnnouncerState`

```json
{
  "config": { "...": "同 §3 AnnouncerConfig" },
  "revision": 0,
  "effective_verbosity": "normal",
  "quiet_active": false,
  "cli_statuses": [
    {
      "cli_id": "codebuddy",
      "state": "not_installed",
      "detail": "未检测到配置文件",
      "hook_path": null,
      "last_event_at_ms": null
    }
  ],
  "webhook": {
    "enabled": false,
    "running": false,
    "port": 0,
    "url": "",
    "token_configured": false,
    "last_error": null
  },
  "win_notify": {
    "permission": "unknown",
    "hresult": null,
    "snapshot_fallback": false,
    "snapshot_last_count": 0,
    "snapshot_last_at_ms": null,
    "subscription_active": false,
    "observed_sources": [
      {
        "app_id": "Weixin",
        "display_name": "微信",
        "aumid": "Weixin",
        "first_seen_ms": 0,
        "last_seen_ms": 0,
        "count": 1
      }
    ],
    "detail": ""
  },
  "history": [
    {
      "id": "announcer-1-1767225600000",
      "at_ms": 1767225600000,
      "source_kind": "test",
      "source_id": "test",
      "category": "approval",
      "action": "test_spoken",
      "summary": "测试播报：审批请求在等你确认。",
      "simulated": true,
      "count": 1
    }
  ],
  "queue_len": 0,
  "subtitle": null,
  "hook_previews": [],
  "hook_results": [],
  "last_spoken": null,
  "last_error": null
}
```

### 4.1 字段说明

| 字段 | 类型 | 说明 |
|---|---|---|
| `config` | `AnnouncerConfig` | 当前生效配置（含 `revision`）。 |
| `revision` | `u64` | 与 `config.revision` 相同，便于乐观锁直接取用。 |
| `effective_verbosity` | `"normal" \| "brief" \| "muted"` | 计入 `quiet_until` 后的实际详细度。 |
| `quiet_active` | `bool` | 当前是否处于安静窗口。 |
| `cli_statuses` | `CliSourceStatus[]` | 固定 5 项（按 `ANNOUNCER_CLI_IDS` 顺序刷新）。 |
| `cli_statuses[].state` | `"not_installed" \| "pending_trust" \| "configured" \| "receiving"` | `not_installed`：未检测到配置（Claude Code 不存在时即为该态，不自动创建）；`pending_trust`：已写入/已生成但需用户在 CLI 内确认信任（Codex 需 `/hooks`，DSH 需显式加载 overlay）；`configured`：已配置且未收到事件；`receiving`：已实际收到该来源事件。 |
| `cli_statuses[].hook_path` | `string?` | 目标 Hook 文件绝对路径（仅存在时给出）。 |
| `cli_statuses[].last_event_at_ms` | `i64?` | 最近一次收到该 CLI 事件的毫秒时间戳。 |
| `webhook.enabled` | `bool` | 配置开关。 |
| `webhook.running` | `bool` | 回环监听是否在运行。 |
| `webhook.port` | `u16` | 实际监听端口（未运行时为 `0`）。 |
| `webhook.url` | `string` | 完整地址 `http://127.0.0.1:<port>/v1/announcer/event`（未运行时为空串）。 |
| `webhook.token_configured` | `bool` | 是否已配置 Bearer Token（不返回 Token 本身）。 |
| `webhook.last_error` | `string?` | 最近一次监听启动/运行错误。 |
| `win_notify.permission` | `"unknown" \| "allowed" \| "denied" \| "unspecified" \| "unsupported"` | **仅权限状态，不代表已收到通知**。`unsupported` 表示 WinRT 接口不可用（如 `0x80070490`），不会改读 `wpndatabase.db`。 |
| `win_notify.hresult` | `string?` | 最近一次 WinRT 失败的 HRESULT，十六进制 `0x` + 8 位大写。 |
| `win_notify.snapshot_fallback` | `bool` | 是否已降级为 1–2 秒快照差分（活跃期 1.2s、空闲退避至 6s）。 |
| `win_notify.snapshot_last_count` | `u32` | 最近一次快照读到的通知条数。 |
| `win_notify.snapshot_last_at_ms` | `i64?` | 最近一次快照时间。 |
| `win_notify.subscription_active` | `bool` | `NotificationChanged` 事件订阅是否生效。 |
| `win_notify.observed_sources` | `WinObservedSource[]` | **唯一**代表「真实已观测到通知」的列表；只由核心在真实收到通知时累加。 |
| `win_notify.detail` | `string` | 面向用户的诊断说明（拒绝时给出系统设置路径提示；未授权提示可重试）。 |
| `history` | `AnnouncerHistoryItem[]` | 最新在前，最多 20 条。`action` 取值：`queued` / `merged` / `ready` / `spoken` / `test_spoken` / `queued_reminder` / `cancelled` / `cancelled_busy` / `failed_tts` / `cleared` / `blocked_source` / `dropped_expired` / `dropped_queue_full` / `dropped_duplicate` 等。 |
| `history[].simulated` | `bool` | 仅测试播报为 `true`。 |
| `history[].count` | `u32` | 合并播报的事件条数。 |
| `queue_len` | `usize` | 当前仲裁队列长度（上限 32）。 |
| `subtitle` | `{ "playback_id": string, "text": string }?` | 当前应显示的播报字幕；仅在播报播放期间为 `Some`，结束/失败/F9/停伴随/撤权时清空。前端/覆盖层据此显示与清除，不自行猜测时长。 |
| `hook_previews` | `HookInstallPreview[]` | 按 `cli_id` 保留最近一次预览：`{ cli_id, state, files: [{ path, before, after, create, changed }], notes: string[], can_apply, error? }`。 |
| `hook_results` | `HookInstallResult[]` | 按 `(cli_id, action)` 保留最近结果：`{ cli_id, action: "preview"|"apply"|"remove", ok, changed, message, state, at_ms }`。 |
| `last_spoken` | `AnnouncerSpokenInfo?` | `{ playback_id, at_ms, source_kind, source_id, category, text, simulated }`，最近一次成功播报。 |
| `last_error` | `string?` | 最近一次错误说明（持久化失败、Hook 安装失败等）。 |

### 4.2 来源类别与标识

- `source_kind`: `"hook" | "win_notify" | "webhook" | "test" | "control"`。
- `source_id`:
  - hook：`codebuddy` / `codex` / `antigravity` / `claude` / `dsh`。
  - win_notify：`win_notify_apps[].app_id`（如 `Weixin`、`MSTeams_8wekyb3d8bbwe!MSTeams`、`WorkBuddy.WorkBuddy`、`WorkBuddy.WorkBuddyAI`）。
  - webhook：调用方提供的 `source_id`。
  - test：`test`；control：`clear_queue`。
- `category`（仲裁优先级从高到低）：`approval` > `failure` > `task_done` > `im_notice` > `system_notice`。
- 仲裁行为：审批优先；同来源 3 秒合并；全局 20 秒冷却；事件 2 分钟过期；`SubagentStop` 忽略；`PreToolUse` 不当作审批；审批 60 秒提醒仅在仍等待审批时提醒一次，后续工具执行/失败/取消/结束即撤销；用户键鼠活跃（默认 5 秒内有输入）时非审批事件延后，锁屏时不播。

## 5. 语音动态调频（真实用户话轮）

仅真实用户语音/文字话轮进入（通知正文永不触发工具调用）。由核心在 QA 管线中通过单轮 Rig `ToolSet` 校验后执行，走同一 `revision` 原子写与失败回滚：

| 用户说法示例 | 效果 |
|---|---|
| 「太吵了」 | `verbosity` 降一级（`normal→brief→muted`），清除 `quiet_until`，并停止当前播报。 |
| 「以后说短点 / 简短一点」 | 持久化 `verbosity = "brief"`。 |
| 「别播报微信了 / 关闭 Teams 播报」 | 禁用对应来源（`win_notify_apps[].enabled=false` 或 `cli_sources[].enabled=false`）并清空该来源队列。 |
| 「安静半小时 / 静音 15 分钟」 | 写入 `quiet_until = now + N 分钟`（1–480 分钟，支持「半小时」「一刻钟」），跨重启生效，到期自动恢复。 |

## 6. 通知源接入（Host 行为摘要）

- **WinRT**：`UserNotificationListener` 事件订阅优先；订阅/快照遇到 `0x80070490` 自动降级为快照差分（单飞、活跃 1.2s / 空闲 6s、休眠恢复与重新授权重建基线）；去重键 = `AUMID | NotificationId | CreationTimeTicks | 正文短摘要`；先按 AUMID 过滤来源，`source_count_only` 模式绝不读取正文；`allowed` 权限不等于收到通知；撤权/拒绝/关闭开关立即停止读取并清空队列与字幕；命名互斥量保证主程序与无头宿主单实例。绝不读取 `wpndatabase.db`。
- **Hook 安装器**：`codebuddy` → `~/.codebuddy/settings.json`（追加 `PermissionRequest` / `Notification` / `Stop` / `StopFailure`）；`codex` → `~/.codex/hooks.json`（不动 `config.toml` 的 `notify`，提示去 `/hooks` 信任）；`antigravity` → `~/.gemini/config/hooks.json`（保留 `orca-status`，新增独立顶层组 `gamemate-notifier`，`Stop` 直接处理器数组，仅 `fullyIdle && !continuationActive` 算完成）；`claude` → `~/.claude/settings.json`（不存在则为 `not_installed`，不自动创建）；`dsh` → 绝不修改 `~/.orca/agent-hooks/dsh-hooks.json`，只生成独立 overlay `.gamemate/announcer/dsh-hooks.overlay.json` 并在 `notes` 中说明加载/Webhook 方式。
- **Webhook**：`127.0.0.1` 回环，`POST /v1/announcer/event`，`Authorization: Bearer <webhook_token>`，校验 `Host` / `Origin`，16KiB 请求体上限，`event_id + nonce` 5 分钟防重放，30 次/10 秒限流，拒绝任何路径/动作/命令类字段（`forbidden_field`）。请求字段：`event_id`（必填）、`source_id`（必填）、`category`（必填）、`session_id?`、`turn_id?`、`approval_id?`、`project_hint?`、`snippet?`、`simulated?`、`nonce?`、`expires_in_secs?`（10–600，受 `event_ttl_secs` 上限约束）；未知字段直接拒绝。
- **转发器 `gamemate-hook-relay.exe`**：有界读取 stdin（≤64KiB JSON 对象）→ 同用户命名管道 `\\.\pipe\gamemate-announcer-hook` 投递（120ms 预算）；不联网、不等模型、无决策输出；失败也立即 `exit 0`；`--cli antigravity`（或 `--antigravity`）额外输出 `{}`。

## 7. JSON Schema（draft 2020-12）

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://gamemate.local/schema/announcer-state-v1.json",
  "title": "AnnouncerState",
  "type": "object",
  "additionalProperties": false,
  "required": ["config", "revision", "effective_verbosity", "quiet_active", "cli_statuses", "webhook", "win_notify", "history", "queue_len", "subtitle", "hook_previews", "hook_results", "last_spoken", "last_error"],
  "properties": {
    "config": { "$ref": "#/$defs/config" },
    "revision": { "type": "integer", "minimum": 0 },
    "effective_verbosity": { "$ref": "#/$defs/verbosity" },
    "quiet_active": { "type": "boolean" },
    "cli_statuses": { "type": "array", "items": { "$ref": "#/$defs/cliStatus" } },
    "webhook": { "$ref": "#/$defs/webhook" },
    "win_notify": { "$ref": "#/$defs/winDiag" },
    "history": { "type": "array", "maxItems": 20, "items": { "$ref": "#/$defs/historyItem" } },
    "queue_len": { "type": "integer", "minimum": 0 },
    "subtitle": { "oneOf": [{ "type": "null" }, { "$ref": "#/$defs/subtitle" }] },
    "hook_previews": { "type": "array", "items": { "$ref": "#/$defs/hookPreview" } },
    "hook_results": { "type": "array", "items": { "$ref": "#/$defs/hookResult" } },
    "last_spoken": { "oneOf": [{ "type": "null" }, { "$ref": "#/$defs/spoken" }] },
    "last_error": { "type": ["string", "null"] }
  },
  "$defs": {
    "verbosity": { "enum": ["normal", "brief", "muted"] },
    "cliId": { "enum": ["codebuddy", "codex", "antigravity", "claude", "dsh"] },
    "cliSource": {
      "type": "object",
      "additionalProperties": false,
      "required": ["cli_id", "enabled"],
      "properties": {
        "cli_id": { "$ref": "#/$defs/cliId" },
        "enabled": { "type": "boolean" }
      }
    },
    "winApp": {
      "type": "object",
      "additionalProperties": false,
      "required": ["app_id", "display_name", "enabled", "mode", "allow_cloud_summary", "allow_cloud_tts", "aumid_candidates", "learned_aumid"],
      "properties": {
        "app_id": { "type": "string", "minLength": 1, "maxLength": 128 },
        "display_name": { "type": "string" },
        "enabled": { "type": "boolean" },
        "mode": { "enum": ["source_count_only", "summary_with_body"] },
        "allow_cloud_summary": { "type": "boolean" },
        "allow_cloud_tts": { "type": "boolean" },
        "aumid_candidates": { "type": "array", "items": { "type": "string" } },
        "learned_aumid": { "type": ["string", "null"] }
      }
    },
    "config": {
      "type": "object",
      "additionalProperties": false,
      "required": ["version", "revision", "enabled", "desktop_mode_enabled", "verbosity", "quiet_until", "use_fast_model", "idle_defer_enabled", "idle_pause_secs", "approval_reminder_enabled", "approval_reminder_secs", "cooldown_secs", "merge_window_secs", "event_ttl_secs", "webhook_enabled", "webhook_port", "webhook_token", "cli_sources", "win_notify_enabled", "win_notify_apps"],
      "properties": {
        "version": { "type": "integer", "minimum": 1 },
        "revision": { "type": "integer", "minimum": 0 },
        "enabled": { "type": "boolean" },
        "desktop_mode_enabled": { "type": "boolean" },
        "verbosity": { "$ref": "#/$defs/verbosity" },
        "quiet_until": { "type": ["integer", "null"] },
        "use_fast_model": { "type": "boolean" },
        "idle_defer_enabled": { "type": "boolean" },
        "idle_pause_secs": { "type": "integer", "minimum": 0, "maximum": 60 },
        "approval_reminder_enabled": { "type": "boolean" },
        "approval_reminder_secs": { "type": "integer", "minimum": 10, "maximum": 600 },
        "cooldown_secs": { "type": "integer", "minimum": 0, "maximum": 300 },
        "merge_window_secs": { "type": "integer", "minimum": 0, "maximum": 30 },
        "event_ttl_secs": { "type": "integer", "minimum": 10, "maximum": 600 },
        "webhook_enabled": { "type": "boolean" },
        "webhook_port": { "type": "integer", "minimum": 1, "maximum": 65535 },
        "webhook_token": { "type": "string", "maxLength": 128 },
        "cli_sources": { "type": "array", "items": { "$ref": "#/$defs/cliSource" } },
        "win_notify_enabled": { "type": "boolean" },
        "win_notify_apps": { "type": "array", "items": { "$ref": "#/$defs/winApp" } }
      }
    },
    "cliStatus": {
      "type": "object",
      "additionalProperties": false,
      "required": ["cli_id", "state", "detail", "hook_path", "last_event_at_ms"],
      "properties": {
        "cli_id": { "$ref": "#/$defs/cliId" },
        "state": { "enum": ["not_installed", "pending_trust", "configured", "receiving"] },
        "detail": { "type": "string" },
        "hook_path": { "type": ["string", "null"] },
        "last_event_at_ms": { "type": ["integer", "null"] }
      }
    },
    "webhook": {
      "type": "object",
      "additionalProperties": false,
      "required": ["enabled", "running", "port", "url", "token_configured", "last_error"],
      "properties": {
        "enabled": { "type": "boolean" },
        "running": { "type": "boolean" },
        "port": { "type": "integer", "minimum": 0, "maximum": 65535 },
        "url": { "type": "string" },
        "token_configured": { "type": "boolean" },
        "last_error": { "type": ["string", "null"] }
      }
    },
    "observedSource": {
      "type": "object",
      "additionalProperties": false,
      "required": ["app_id", "display_name", "aumid", "first_seen_ms", "last_seen_ms", "count"],
      "properties": {
        "app_id": { "type": "string" },
        "display_name": { "type": "string" },
        "aumid": { "type": "string" },
        "first_seen_ms": { "type": "integer" },
        "last_seen_ms": { "type": "integer" },
        "count": { "type": "integer", "minimum": 0 }
      }
    },
    "winDiag": {
      "type": "object",
      "additionalProperties": false,
      "required": ["permission", "hresult", "snapshot_fallback", "snapshot_last_count", "snapshot_last_at_ms", "subscription_active", "observed_sources", "detail"],
      "properties": {
        "permission": { "enum": ["unknown", "allowed", "denied", "unspecified", "unsupported"] },
        "hresult": { "type": ["string", "null"] },
        "snapshot_fallback": { "type": "boolean" },
        "snapshot_last_count": { "type": "integer", "minimum": 0 },
        "snapshot_last_at_ms": { "type": ["integer", "null"] },
        "subscription_active": { "type": "boolean" },
        "observed_sources": { "type": "array", "items": { "$ref": "#/$defs/observedSource" } },
        "detail": { "type": "string" }
      }
    },
    "historyItem": {
      "type": "object",
      "additionalProperties": false,
      "required": ["id", "at_ms", "source_kind", "source_id", "category", "action", "summary", "simulated", "count"],
      "properties": {
        "id": { "type": "string" },
        "at_ms": { "type": "integer" },
        "source_kind": { "type": "string" },
        "source_id": { "type": "string" },
        "category": { "enum": ["approval", "failure", "task_done", "im_notice", "system_notice"] },
        "action": { "type": "string" },
        "summary": { "type": "string" },
        "simulated": { "type": "boolean" },
        "count": { "type": "integer", "minimum": 0 }
      }
    },
    "subtitle": {
      "type": "object",
      "additionalProperties": false,
      "required": ["playback_id", "text"],
      "properties": {
        "playback_id": { "type": "string" },
        "text": { "type": "string" }
      }
    },
    "hookFileDiff": {
      "type": "object",
      "additionalProperties": false,
      "required": ["path", "before", "after", "create", "changed"],
      "properties": {
        "path": { "type": "string" },
        "before": { "type": "string" },
        "after": { "type": "string" },
        "create": { "type": "boolean" },
        "changed": { "type": "boolean" }
      }
    },
    "hookPreview": {
      "type": "object",
      "additionalProperties": false,
      "required": ["cli_id", "state", "files", "notes", "can_apply", "error"],
      "properties": {
        "cli_id": { "$ref": "#/$defs/cliId" },
        "state": { "enum": ["not_installed", "pending_trust", "configured", "receiving"] },
        "files": { "type": "array", "items": { "$ref": "#/$defs/hookFileDiff" } },
        "notes": { "type": "array", "items": { "type": "string" } },
        "can_apply": { "type": "boolean" },
        "error": { "type": ["string", "null"] }
      }
    },
    "hookResult": {
      "type": "object",
      "additionalProperties": false,
      "required": ["cli_id", "action", "ok", "changed", "message", "state", "at_ms"],
      "properties": {
        "cli_id": { "$ref": "#/$defs/cliId" },
        "action": { "enum": ["preview", "apply", "remove"] },
        "ok": { "type": "boolean" },
        "changed": { "type": "boolean" },
        "message": { "type": "string" },
        "state": { "enum": ["not_installed", "pending_trust", "configured", "receiving"] },
        "at_ms": { "type": "integer" }
      }
    },
    "spoken": {
      "type": "object",
      "additionalProperties": false,
      "required": ["playback_id", "at_ms", "source_kind", "source_id", "category", "text", "simulated"],
      "properties": {
        "playback_id": { "type": "string" },
        "at_ms": { "type": "integer" },
        "source_kind": { "type": "string" },
        "source_id": { "type": "string" },
        "category": { "enum": ["approval", "failure", "task_done", "im_notice", "system_notice"] },
        "text": { "type": "string" },
        "simulated": { "type": "boolean" }
      }
    }
  }
}
```

## 8. 前端（Phase 2）对接要点

1. 进入播报官面板先 `announcer_get_state`；之后监听 `jarvis-core-event` 中 `event == "announcer_state_changed"` 刷新 `AnnouncerState`。
2. 所有配置修改都用 `announcer_update_config`，带上最新 `expected_revision`；收到 `revision_conflict` 时重新拉取状态，不要盲目重试。
3. `webhook_token` 属于敏感配置：状态里只回显 `token_configured`，回填表单时不要覆盖已有 Token（未修改则不要放进 patch）。
4. 字幕：主窗口/覆盖层只需跟随 `subtitle`（`Some` 显示、`None` 清除），宿主已在事件循环里把 `subtitle` 桥接到覆盖层对话气泡（说话人固定「GameMate 播报」）。
5. 测试播报：调用 `announcer_test_speak` 后所有历史与 `last_spoken` 都带 `simulated: true`，UI 必须显示「测试」标识，不得当作真实通知。
6. 桌面通知权限：只有用户打开 `desktop_mode_enabled` 与 `win_notify_enabled` 后才显示「请求通知访问」按钮；`permission=allowed` 时若 `observed_sources` 为空，UI 文案必须是「已授权但尚未观测到通知」，不能写成「已开始接收」。
7. Hook 安装流程：先 `announcer_preview_hook_install` 展示 `files[].before/after` 与 `notes`，用户确认后再 `announcer_apply_hook_install`；`codex` 与 `dsh` 会提示需在 CLI 内信任/加载。
