/**
 * 全通道 AI 播报官与通知伴随插件 · 前端协议类型与纯函数工具 (v2 极简图标化重构)
 *
 * 严格对齐 crates/jarvis-core/src/protocol.rs 与 pipeline/announcer/mod.rs（commit fdfca19）。
 * 禁止猜测或私自重命名任何字段；所有状态文案严格遵守诚实展示红线。
 */

export type AnnouncerVerbosity = 'normal' | 'brief' | 'muted';

export type AnnouncerCliId =
  | 'codebuddy'
  | 'workbuddy'
  | 'workbuddy_ai'
  | 'codex'
  | 'antigravity'
  | 'claude'
  | 'dsh';

export type AnnouncerCliInstallState =
  | 'not_installed'
  | 'pending_trust'
  | 'configured'
  | 'receiving';

export type AnnouncerWinNotifyMode = 'source_count_only' | 'summary_with_body';

export type AnnouncerWinPermission =
  | 'unknown'
  | 'allowed'
  | 'denied'
  | 'unspecified'
  | 'unsupported';

export type AnnouncerCategory =
  | 'approval'
  | 'failure'
  | 'task_done'
  | 'im_notice'
  | 'system_notice';

export type AnnouncerHookAction = 'preview' | 'apply' | 'remove';

export type AnnouncerTestSampleKind = 'approval' | 'failure' | 'task_done' | 'im' | 'system';

/** 与后端 protocol.rs ANNOUNCER_CLI_IDS 严格一致（7 项）。 */
export const ANNOUNCER_CLI_IDS: readonly AnnouncerCliId[] = [
  'codebuddy',
  'workbuddy',
  'workbuddy_ai',
  'codex',
  'antigravity',
  'claude',
  'dsh',
] as const;

/** 卡片展示顺序：WorkBuddy / WorkBuddy AI 置顶，方便前后台实时提醒一键开启。 */
export const ANNOUNCER_CLI_DISPLAY_ORDER: readonly AnnouncerCliId[] = [
  'workbuddy',
  'workbuddy_ai',
  'codebuddy',
  'codex',
  'antigravity',
  'claude',
  'dsh',
] as const;

export const ANNOUNCER_PATCH_FIELDS = [
  'enabled',
  'desktop_mode_enabled',
  'verbosity',
  'quiet_until',
  'use_fast_model',
  'idle_defer_enabled',
  'idle_pause_secs',
  'approval_reminder_enabled',
  'approval_reminder_secs',
  'cooldown_secs',
  'merge_window_secs',
  'event_ttl_secs',
  'webhook_enabled',
  'webhook_port',
  'webhook_token',
  'cli_sources',
  'win_notify_enabled',
  'win_notify_apps',
] as const;

export type AnnouncerPatchField = (typeof ANNOUNCER_PATCH_FIELDS)[number];

export interface AnnouncerCliSourceConfig {
  cli_id: AnnouncerCliId;
  enabled: boolean;
}

export interface AnnouncerWinNotifyApp {
  app_id: string;
  display_name: string;
  enabled: boolean;
  mode: AnnouncerWinNotifyMode;
  allow_cloud_summary: boolean;
  allow_cloud_tts: boolean;
  aumid_candidates: string[];
  learned_aumid: string | null;
}

/** 通知中心自动发现的可监听应用元数据（仅含 aumid 与 display_name，零正文）。 */
export interface DiscoveredWinApp {
  aumid: string;
  display_name: string;
}

export interface AnnouncerConfig {
  version: number;
  revision: number;
  enabled: boolean;
  desktop_mode_enabled: boolean;
  verbosity: AnnouncerVerbosity;
  quiet_until: number | null;
  use_fast_model: boolean;
  idle_defer_enabled: boolean;
  idle_pause_secs: number;
  approval_reminder_enabled: boolean;
  approval_reminder_secs: number;
  cooldown_secs: number;
  merge_window_secs: number;
  event_ttl_secs: number;
  webhook_enabled: boolean;
  webhook_port: number;
  webhook_token: string;
  cli_sources: AnnouncerCliSourceConfig[];
  win_notify_enabled: boolean;
  win_notify_apps: AnnouncerWinNotifyApp[];
}

export type AnnouncerConfigPatch = Partial<Pick<AnnouncerConfig, AnnouncerPatchField>>;

export interface AnnouncerCliSourceStatus {
  cli_id: AnnouncerCliId;
  state: AnnouncerCliInstallState;
  detail: string;
  hook_path: string | null;
  last_event_at_ms: number | null;
}

export interface AnnouncerWebhookStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  url: string;
  token_configured: boolean;
  last_error: string | null;
}

export interface AnnouncerWinObservedSource {
  app_id: string;
  display_name: string;
  aumid: string;
  first_seen_ms: number;
  last_seen_ms: number;
  count: number;
}

export interface AnnouncerWinNotifyDiagnostics {
  permission: AnnouncerWinPermission;
  hresult: string | null;
  snapshot_fallback: boolean;
  snapshot_last_count: number;
  snapshot_last_at_ms: number | null;
  subscription_active: boolean;
  observed_sources: AnnouncerWinObservedSource[];
  discovered_apps?: DiscoveredWinApp[];
  detail: string;
}

export interface AnnouncerHistoryItem {
  id: string;
  at_ms: number;
  source_kind: string;
  source_id: string;
  category: AnnouncerCategory;
  action: string;
  summary: string;
  simulated: boolean;
  count: number;
}

export interface AnnouncerSubtitle {
  playback_id: string;
  text: string;
}

export interface AnnouncerHookFileDiff {
  path: string;
  before: string;
  after: string;
  create: boolean;
  changed: boolean;
}

export interface AnnouncerHookInstallPreview {
  cli_id: AnnouncerCliId;
  preview_id?: string | null;
  state: AnnouncerCliInstallState;
  files: AnnouncerHookFileDiff[];
  notes: string[];
  can_apply: boolean;
  error: string | null;
}

export interface AnnouncerHookInstallResult {
  cli_id: AnnouncerCliId;
  action: AnnouncerHookAction;
  ok: boolean;
  changed: boolean;
  message: string;
  state: AnnouncerCliInstallState;
  at_ms: number;
}

export interface AnnouncerSpokenInfo {
  playback_id: string;
  at_ms: number;
  source_kind: string;
  source_id: string;
  category: AnnouncerCategory;
  text: string;
  simulated: boolean;
}

export interface AnnouncerState {
  config: AnnouncerConfig;
  revision: number;
  effective_verbosity: AnnouncerVerbosity;
  quiet_active: boolean;
  cli_statuses: AnnouncerCliSourceStatus[];
  webhook: AnnouncerWebhookStatus;
  win_notify: AnnouncerWinNotifyDiagnostics;
  history: AnnouncerHistoryItem[];
  queue_len: number;
  subtitle: AnnouncerSubtitle | null;
  hook_previews: AnnouncerHookInstallPreview[];
  hook_results: AnnouncerHookInstallResult[];
  last_spoken: AnnouncerSpokenInfo | null;
  last_error: string | null;
}

export type AnnouncerCommand =
  | { cmd: 'announcer_get_state' }
  | {
      cmd: 'announcer_update_config';
      payload: {
        expected_revision: number;
        patch: AnnouncerConfigPatch;
      };
    }
  | { cmd: 'announcer_preview_hook_install'; payload: { cli_id: AnnouncerCliId } }
  | {
      cmd: 'announcer_apply_hook_install';
      payload: { cli_id: AnnouncerCliId; preview_id?: string | null };
    }
  | { cmd: 'announcer_remove_hook_install'; payload: { cli_id: AnnouncerCliId } }
  | { cmd: 'announcer_request_win_notify_access' }
  | { cmd: 'announcer_run_win_notify_diagnostics' }
  | {
      cmd: 'announcer_test_speak';
      payload: {
        sample_kind?: AnnouncerTestSampleKind;
        text_override?: string;
      };
    }
  | { cmd: 'announcer_clear_queue' };

export function buildAnnouncerTestSpeakCommand(payload?: {
  sample_kind?: AnnouncerTestSampleKind;
  text_override?: string;
}): Extract<AnnouncerCommand, { cmd: 'announcer_test_speak' }> {
  return {
    cmd: 'announcer_test_speak',
    payload: payload ? { ...payload } : {},
  };
}

export const ANNOUNCER_CLI_META: Record<
  AnnouncerCliId,
  {
    name: string;
    shortSub: string;
    configHint: string;
    guidance: string;
    isOverlayOnly?: boolean;
  }
> = {
  workbuddy: {
    name: 'WorkBuddy',
    shortSub: '前后台实时提醒',
    configHint: '~/.workbuddy/settings.json',
    guidance: '追加 PermissionRequest / Notification / Stop / StopFailure，保留原有条目。',
  },
  workbuddy_ai: {
    name: 'WorkBuddy AI',
    shortSub: '前后台实时提醒',
    configHint: '~/.workbuddy-ai/settings.json',
    guidance: '追加 PermissionRequest / Notification / Stop / StopFailure，保留原有条目。',
  },
  codebuddy: {
    name: 'CodeBuddy',
    shortSub: '编码代理提醒',
    configHint: '~/.codebuddy/settings.json',
    guidance: '追加 PermissionRequest / Notification / Stop / StopFailure，保留原有条目。',
  },
  codex: {
    name: 'Codex CLI',
    shortSub: '需 /hooks 确认',
    configHint: '~/.codex/hooks.json',
    guidance: '不修改 config.toml 的 notify；挂载后请在 Codex 内执行 /hooks 审阅信任。',
  },
  antigravity: {
    name: 'Antigravity',
    shortSub: '空闲完成提醒',
    configHint: '~/.gemini/config/hooks.json',
    guidance: '保留 orca-status，新增独立 gamemate-notifier 组，仅完全空闲时视为完成。',
  },
  claude: {
    name: 'Claude Code',
    shortSub: '审批与完成',
    configHint: '~/.claude/settings.json',
    guidance: '未检测到配置文件时保持「未发现」，绝不会自动创建。',
  },
  dsh: {
    name: 'DSH',
    shortSub: '独立 Overlay',
    configHint: '.gamemate/announcer/dsh-hooks.overlay.json',
    guidance:
      '绝不修改 Orca 原配置（~/.orca/agent-hooks/dsh-hooks.json），仅生成独立 overlay，可通过显式加载或回环 Webhook 接入。',
    isOverlayOnly: true,
  },
};

export const ANNOUNCER_ERROR_MESSAGES: ReadonlyMap<string, string> = new Map([
  ['revision_conflict', '配置已被其他窗口或语音指令更新，已自动刷新到最新状态，请确认后再修改。'],
  ['announcer_revision_conflict', '配置已被其他窗口或语音指令更新，已自动刷新到最新状态，请确认后再修改。'],
  ['announcer_invalid_patch', '提交的配置修改为空或格式无效。'],
  ['announcer_unknown_field', '包含服务端受保护或不支持的配置字段。'],
  ['announcer_invalid_config', '配置字段类型或取值无效，请检查输入范围。'],
  ['announcer_invalid_version', '播报官配置版本无效。'],
  ['announcer_invalid_port', 'Webhook 端口必须在 1–65535 之间。'],
  ['announcer_invalid_token', 'Webhook 令牌需为 16–128 位不含空白的可见字符。'],
  ['announcer_invalid_timing', '防打扰时间参数超出允许范围，请核对后重试。'],
  ['announcer_invalid_cli_source', '包含不支持或重复的 CLI 来源。'],
  ['announcer_invalid_win_app', '应用标识不能为空、不能超过 128 字符且不能重复。'],
  ['persist_failed', '播报官配置落盘失败，已自动回滚到上次有效状态。'],
  ['announcer_persist_failed', '播报官配置落盘失败，已自动回滚到上次有效状态。'],
  ['announcer_unknown_cli', '不支持的 CLI 来源标识。'],
  ['announcer_install_failed', 'Hook 挂载未完成，请查看高级诊断或重试。'],
  ['announcer_remove_failed', 'Hook 无损卸载未完成，请稍后重试。'],
  ['preview_stale', '配置预览已过期（磁盘文件刚刚发生变化），请重试开启。'],
  ['preview_required', '缺少有效的预览凭据，请重新点击开启。'],
  ['symlink_rejected', '检测到目标配置文件为符号链接或重解析点，出于安全策略已拒绝写入。'],
  ['invalid_hooks_type', '目标配置文件中的 hooks 字段结构异常（不是有效的 JSON 对象），已拒绝修改。'],
  ['invalid_event_type', '目标配置文件中的事件字段结构异常（不是有效的 JSON 数组），已拒绝修改。'],
  ['hook_relay_missing', '未找到转发器组件 gamemate-hook-relay.exe，请重新构建或完整安装后再挂载。'],
  ['announcer_relay_missing', '未找到转发器组件 gamemate-hook-relay.exe，请重新构建或完整安装后再挂载。'],
  ['relay_not_found', '未找到转发器组件 gamemate-hook-relay.exe，请重新构建或完整安装后再挂载。'],
  ['announcer_busy', '当前语音通道正在播报，请稍后再试听。'],
  ['busy', '当前播报通道正忙，请稍后重试。'],
  ['not_running', '请先在伴随主台开启语音伴随，或保持桌面模式已开启后再试听。'],
  ['quiet', '当前处于安静窗口或静音时段，暂时无法试听。'],
  ['pvp_protection', '当前处于游戏战斗 / PvP 保护中，已暂缓播报。'],
  ['announcer_invalid_command', '播报官命令格式异常。'],
]);

export function formatAnnouncerError(raw: unknown, fallback = '操作未能完成，请重试。'): string {
  const code = typeof raw === 'string'
    ? raw
    : raw && typeof raw === 'object' && 'message' in raw && typeof raw.message === 'string'
      ? raw.message
      : null;
  if (!code) return fallback;
  const mapped = ANNOUNCER_ERROR_MESSAGES.get(code);
  if (mapped) return mapped;
  return code.trim() || fallback;
}

export function acceptAnnouncerState(
  prev: AnnouncerState | undefined,
  fresh: AnnouncerState | undefined,
): AnnouncerState | undefined {
  if (!fresh) return prev;
  if (prev && fresh.revision < prev.revision) return prev;
  return fresh;
}

export function resolveConflictRefreshNotice(refreshed: boolean): {
  kind: 'warning' | 'error';
  text: string;
} {
  if (refreshed) {
    return {
      kind: 'warning',
      text: ANNOUNCER_ERROR_MESSAGES.get('revision_conflict')!,
    };
  }
  return {
    kind: 'error',
    text: '配置已被其他窗口或语音指令更新，且状态刷新失败，请手动点「刷新状态」后再重试。',
  };
}

export function getLatestHookResult(
  state: AnnouncerState | undefined,
  cliId: AnnouncerCliId,
  action?: AnnouncerHookAction,
): AnnouncerHookInstallResult | undefined {
  if (!state) return undefined;
  return [...state.hook_results]
    .filter((r) => r.cli_id === cliId && (!action || r.action === action))
    .sort((a, b) => b.at_ms - a.at_ms)[0];
}

export function evaluateHookActionResult(
  state: AnnouncerState | undefined,
  cliId: AnnouncerCliId,
  action: 'apply' | 'remove',
  cliDisplayName: string,
): { ok: boolean; kind: 'success' | 'warning' | 'error'; text: string } {
  const result = getLatestHookResult(state, cliId, action);
  const actionLabel = action === 'apply' ? '开启' : '关闭';
  if (!result) {
    return {
      ok: false,
      kind: 'warning',
      text: `未收到 ${cliDisplayName} 的${actionLabel}结果回执，请在「高级设置与诊断」中刷新核对。`,
    };
  }
  if (!result.ok) {
    return {
      ok: false,
      kind: 'error',
      text: `${cliDisplayName} ${actionLabel}未完成：${formatAnnouncerError(result.message, '请检查高级设置中的预览提示。')}`,
    };
  }
  return {
    ok: true,
    kind: 'success',
    text: cliId === 'codex' && action === 'apply'
      ? 'Codex CLI 已开启：请在 Codex 中输入 /hooks 审阅信任后即可生效。'
      : cliId === 'dsh' && action === 'apply'
        ? 'DSH 独立 overlay 已生成，不会改动 Orca 原配置。'
        : `已${actionLabel} ${cliDisplayName} 实时提醒。`,
  };
}

export function isRevisionConflictError(code: string | null | undefined): boolean {
  return code === 'revision_conflict' || code === 'announcer_revision_conflict';
}

/** 10 款常用桌面/IM/AI 预设（与后端 protocol.rs default_win_notify_apps() 1:1 匹配）。 */
export const DEFAULT_WIN_NOTIFY_APPS: AnnouncerWinNotifyApp[] = [
  {
    app_id: 'Weixin',
    display_name: '微信',
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates: ['Weixin', 'WeChat'],
    learned_aumid: null,
  },
  {
    app_id: 'MSTeams_8wekyb3d8bbwe!MSTeams',
    display_name: 'Microsoft Teams',
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates: ['MSTeams_8wekyb3d8bbwe!MSTeams', 'Teams'],
    learned_aumid: null,
  },
  {
    app_id: 'QQ',
    display_name: 'QQ',
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates: ['QQ', 'Tencent.QQ'],
    learned_aumid: null,
  },
  {
    app_id: 'Feishu',
    display_name: '飞书',
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates: [
      'Feishu',
      'Lark',
      'Bytedance.Feishu',
      'com.bytedance.feishu',
      'com.electron.Feishu',
    ],
    learned_aumid: null,
  },
  {
    app_id: 'DingTalk',
    display_name: '钉钉',
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates: ['DingTalk', 'DingTalkLauncher'],
    learned_aumid: null,
  },
  {
    app_id: 'WorkBuddy.WorkBuddy',
    display_name: 'WorkBuddy',
    enabled: true,
    mode: 'summary_with_body',
    allow_cloud_summary: true,
    allow_cloud_tts: true,
    aumid_candidates: ['WorkBuddy.WorkBuddy'],
    learned_aumid: null,
  },
  {
    app_id: 'WorkBuddy.WorkBuddyAI',
    display_name: 'WorkBuddy AI',
    enabled: true,
    mode: 'summary_with_body',
    allow_cloud_summary: true,
    allow_cloud_tts: true,
    aumid_candidates: ['WorkBuddy.WorkBuddyAI'],
    learned_aumid: null,
  },
  {
    app_id: 'OpenAI.Codex_2p2nqsd0c76g0!App',
    display_name: 'ChatGPT',
    enabled: true,
    mode: 'summary_with_body',
    allow_cloud_summary: true,
    allow_cloud_tts: true,
    aumid_candidates: [
      'OpenAI.Codex_2p2nqsd0c76g0!App',
      'OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!App',
      'ChatGPT',
    ],
    learned_aumid: null,
  },
  {
    app_id: 'com.stablyai.orca',
    display_name: 'Orca',
    enabled: true,
    mode: 'summary_with_body',
    allow_cloud_summary: true,
    allow_cloud_tts: true,
    aumid_candidates: ['com.stablyai.orca', 'Orca'],
    learned_aumid: null,
  },
  {
    app_id: 'Facebook.Muse_8xx8rvfyw5nnt!App',
    display_name: 'Muse',
    enabled: true,
    mode: 'summary_with_body',
    allow_cloud_summary: true,
    allow_cloud_tts: true,
    aumid_candidates: ['Facebook.Muse_8xx8rvfyw5nnt!App', 'Muse'],
    learned_aumid: null,
  },
];

export const DEFAULT_ANNOUNCER_CONFIG: AnnouncerConfig = {
  version: 2,
  revision: 0,
  enabled: false,
  desktop_mode_enabled: true,
  verbosity: 'normal',
  quiet_until: null,
  use_fast_model: true,
  idle_defer_enabled: false,
  idle_pause_secs: 2,
  approval_reminder_enabled: true,
  approval_reminder_secs: 60,
  cooldown_secs: 5,
  merge_window_secs: 1,
  event_ttl_secs: 120,
  webhook_enabled: false,
  webhook_port: 18765,
  webhook_token: '',
  cli_sources: ANNOUNCER_CLI_IDS.map((cli_id) => ({ cli_id, enabled: true })),
  win_notify_enabled: false,
  win_notify_apps: DEFAULT_WIN_NOTIFY_APPS.map((app) => ({
    ...app,
    aumid_candidates: [...app.aumid_candidates],
  })),
};

export const DEFAULT_ANNOUNCER_STATE: AnnouncerState = {
  config: structuredClone(DEFAULT_ANNOUNCER_CONFIG),
  revision: 0,
  effective_verbosity: 'normal',
  quiet_active: false,
  cli_statuses: ANNOUNCER_CLI_IDS.map((cli_id) => ({
    cli_id,
    state: 'not_installed',
    detail: '尚未检测配置',
    hook_path: null,
    last_event_at_ms: null,
  })),
  webhook: {
    enabled: false,
    running: false,
    port: 0,
    url: '',
    token_configured: false,
    last_error: null,
  },
  win_notify: {
    permission: 'unknown',
    hresult: null,
    snapshot_fallback: false,
    snapshot_last_count: 0,
    snapshot_last_at_ms: null,
    subscription_active: false,
    observed_sources: [],
    discovered_apps: [],
    detail: '开启「桌面软件与聊天提醒」开关后，将自动申请系统通知权限并扫描本机应用。',
  },
  history: [],
  queue_len: 0,
  subtitle: null,
  hook_previews: [],
  hook_results: [],
  last_spoken: null,
  last_error: null,
};

const PATCH_FIELD_SET = new Set<string>(ANNOUNCER_PATCH_FIELDS);

export function sanitizeAnnouncerPatch(input: Record<string, unknown>): AnnouncerConfigPatch {
  const cleaned: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(input)) {
    if (value === undefined) continue;
    if (!PATCH_FIELD_SET.has(key)) continue;
    if (key === 'webhook_token' && (typeof value !== 'string' || value.trim().length === 0)) {
      continue;
    }
    cleaned[key] = key === 'webhook_token' && typeof value === 'string' ? value.trim() : value;
  }
  if (Object.keys(cleaned).length === 0) {
    throw new Error('announcer_invalid_patch');
  }
  return cleaned as AnnouncerConfigPatch;
}

/** 顶部主开关补丁：开启时若旧配置桌面模式为关闭，同次 patch 一并打开，消除两道开关困惑。 */
export function buildMasterEnablePatch(
  enabled: boolean,
  currentDesktopModeEnabled: boolean,
): AnnouncerConfigPatch {
  if (enabled && !currentDesktopModeEnabled) {
    return { enabled: true, desktop_mode_enabled: true };
  }
  return { enabled };
}

/** 分层隐私二选一补丁：默认保持 allow_cloud_tts 不变（由预设/高级设置控制）。 */
export function buildPrivacyTierPatch(
  mode: AnnouncerWinNotifyMode,
): Pick<AnnouncerWinNotifyApp, 'mode' | 'allow_cloud_summary'> {
  if (mode === 'summary_with_body') {
    return { mode: 'summary_with_body', allow_cloud_summary: true };
  }
  return { mode: 'source_count_only', allow_cloud_summary: false };
}

/** 判断某 CLI 在本机是否明确未检测到/不可安全写入（用于灰显「未安装」）。 */
export function isCliMissingOnDisk(status: AnnouncerCliSourceStatus): boolean {
  if (status.state !== 'not_installed') return false;
  if (status.cli_id === 'dsh') return false;
  const detail = status.detail || '';
  return (
    detail.includes('未检测到') ||
    detail.includes('未找到配置文件') ||
    detail.includes('符号链接') ||
    detail.includes('编码异常') ||
    detail.includes('无法解析') ||
    detail === 'unknown_cli'
  );
}

/** 极简图标卡片的单行状态徽章。 */
export function getSimpleCliCardBadge(status: AnnouncerCliSourceStatus): {
  label: string;
  variant: 'neutral' | 'warning' | 'info' | 'success';
  isOn: boolean;
  isMissing: boolean;
} {
  if (isCliMissingOnDisk(status)) {
    return { label: '未安装', variant: 'neutral', isOn: false, isMissing: true };
  }
  switch (status.state) {
    case 'receiving':
      return { label: '已收到', variant: 'success', isOn: true, isMissing: false };
    case 'configured':
      return { label: '已开启', variant: 'success', isOn: true, isMissing: false };
    case 'pending_trust':
      return { label: '待信任', variant: 'warning', isOn: true, isMissing: false };
    case 'not_installed':
    default:
      return { label: '未开启', variant: 'neutral', isOn: false, isMissing: false };
  }
}

/** 一键安全挂载闭环：先静默 preview 取一次性 preview_id，再 apply 并核对 hook_results.ok。 */
export async function runOneClickCliMount<TSnap extends { announcer?: AnnouncerState }>(
  cliId: AnnouncerCliId,
  execute: (cmd: AnnouncerCommand) => Promise<TSnap>,
): Promise<{
  ok: boolean;
  kind: 'success' | 'warning' | 'error';
  text: string;
  snapshot: TSnap | null;
}> {
  const cliName = ANNOUNCER_CLI_META[cliId].name;
  const previewSnap = await execute({
    cmd: 'announcer_preview_hook_install',
    payload: { cli_id: cliId },
  });
  const preview = previewSnap.announcer?.hook_previews.find((p) => p.cli_id === cliId);
  if (!preview) {
    return {
      ok: false,
      kind: 'error',
      text: `${cliName} 未返回变更预览，请展开「高级设置与诊断」排查。`,
      snapshot: previewSnap,
    };
  }
  if (!preview.can_apply || preview.error) {
    return {
      ok: false,
      kind: 'error',
      text: `${cliName} 无法开启：${formatAnnouncerError(preview.error, '当前配置不可安全写入。')}`,
      snapshot: previewSnap,
    };
  }
  if (!preview.preview_id) {
    return {
      ok: false,
      kind: 'error',
      text: `${cliName} 缺少一次性预览凭据（preview_id），请重试。`,
      snapshot: previewSnap,
    };
  }
  const applySnap = await execute({
    cmd: 'announcer_apply_hook_install',
    payload: { cli_id: cliId, preview_id: preview.preview_id },
  });
  const outcome = evaluateHookActionResult(applySnap.announcer, cliId, 'apply', cliName);
  return { ...outcome, snapshot: applySnap };
}

/** 过滤出尚未在白名单预设中的「本机自动发现应用」（按 aumid 去重，零正文）。 */
export function filterDiscoveredApps(
  discovered: DiscoveredWinApp[] | undefined,
  existingApps: AnnouncerWinNotifyApp[],
): DiscoveredWinApp[] {
  if (!discovered?.length) return [];
  const existingKeys = new Set<string>();
  for (const app of existingApps) {
    existingKeys.add(app.app_id.trim().toLowerCase());
    if (app.learned_aumid) existingKeys.add(app.learned_aumid.trim().toLowerCase());
    for (const candidate of app.aumid_candidates) {
      existingKeys.add(candidate.trim().toLowerCase());
    }
  }
  const seen = new Set<string>();
  const result: DiscoveredWinApp[] = [];
  for (const item of discovered) {
    const aumid = item.aumid?.trim();
    if (!aumid) continue;
    const key = aumid.toLowerCase();
    const base = aumid.split(/[\\/]/).pop()?.replace(/\.exe$/i, '').toLowerCase() ?? '';
    if (seen.has(key)) continue;
    if (existingKeys.has(key) || (base && existingKeys.has(base))) continue;
    seen.add(key);
    result.push({
      aumid,
      display_name: item.display_name?.trim() || aumid.split(/[\\/]/).pop() || aumid,
    });
  }
  return result;
}

export function getCliStatusMeta(state: AnnouncerCliInstallState): {
  label: string;
  variant: 'neutral' | 'warning' | 'info' | 'success';
  description: string;
} {
  switch (state) {
    case 'not_installed':
      return {
        label: '未发现',
        variant: 'neutral',
        description: '未检测到对应 CLI 配置文件，不会自动创建。',
      };
    case 'pending_trust':
      return {
        label: '待信任',
        variant: 'warning',
        description: '已写入或生成配置，请先在对应 CLI 内审阅并确认信任/加载。',
      };
    case 'configured':
      return {
        label: '已配置',
        variant: 'info',
        description: 'Hook 条目已挂载，等待首次真实事件到达。',
      };
    case 'receiving':
      return {
        label: '已收到',
        variant: 'success',
        description: '已实际收到来自该 CLI 的实时事件。',
      };
  }
}

export function getWinNotifyPermissionSummary(diag: AnnouncerWinNotifyDiagnostics): {
  label: string;
  variant: 'neutral' | 'info' | 'success' | 'warning' | 'error';
  message: string;
  needsHonestEmptyNotice: boolean;
} {
  const hasObserved = diag.observed_sources.length > 0;
  switch (diag.permission) {
    case 'allowed':
      if (!hasObserved) {
        return {
          label: '已获系统权限',
          variant: 'info',
          message:
            '已获系统权限，尚未观测到真实通知样本（若应用为自绘弹窗或关闭消息预览则无法捕获）',
          needsHonestEmptyNotice: true,
        };
      }
      return {
        label: '已获权限 · 已观测',
        variant: 'success',
        message: `已获系统权限，并已观测到 ${diag.observed_sources.length} 个真实通知来源。`,
        needsHonestEmptyNotice: false,
      };
    case 'denied':
      return {
        label: '权限已拒绝',
        variant: 'error',
        message:
          diag.detail ||
          '系统已拒绝通知访问权限，请前往 Windows 设置 → 隐私和安全性 → 通知中开启后重试。',
        needsHonestEmptyNotice: false,
      };
    case 'unsupported':
      return {
        label: '接口不可用',
        variant: 'warning',
        message:
          diag.detail ||
          '当前环境不支持 WinRT 通知监听接口（不会改读系统通知数据库）。',
        needsHonestEmptyNotice: false,
      };
    case 'unspecified':
      return {
        label: '尚未授权',
        variant: 'warning',
        message: diag.detail || '系统尚未授予通知监听权限，开启总开关将自动发起授权。',
        needsHonestEmptyNotice: false,
      };
    case 'unknown':
    default:
      return {
        label: '待检查',
        variant: 'neutral',
        message: diag.detail || '尚未检测系统通知监听状态，可点击「扫描本机软件」或「运行 4 项诊断」。',
        needsHonestEmptyNotice: false,
      };
  }
}

export interface WinNotifyDiagnosticRow {
  id: 'permission' | 'snapshot' | 'subscription' | 'observed';
  title: string;
  badge: string;
  variant: 'neutral' | 'info' | 'success' | 'warning' | 'error';
  summary: string;
}

export function getWinNotifyDiagnosticRows(
  diag: AnnouncerWinNotifyDiagnostics,
): WinNotifyDiagnosticRow[] {
  const perm = getWinNotifyPermissionSummary(diag);
  const snapshotTime = diag.snapshot_last_at_ms
    ? ` · 最近抓取 ${new Date(diag.snapshot_last_at_ms).toLocaleTimeString()}`
    : '';
  const hasObserved = diag.observed_sources.length > 0;
  return [
    {
      id: 'permission',
      title: '1. 系统权限状态',
      badge: perm.label,
      variant: perm.variant,
      summary: `${diag.hresult ? `HRESULT ${diag.hresult} · ` : ''}${perm.message}`,
    },
    {
      id: 'snapshot',
      title: '2. 快照降级模式',
      badge: diag.snapshot_fallback ? '快照差分中' : '事件优先',
      variant: diag.snapshot_fallback ? 'warning' : 'info',
      summary: `${diag.snapshot_fallback ? '活跃 0.7 秒 / 空闲退避 1.5 秒 · ' : ''}上次抓取 ${diag.snapshot_last_count} 条${snapshotTime}`,
    },
    {
      id: 'subscription',
      title: '3. 事件订阅状态',
      badge: diag.subscription_active ? '订阅生效' : '未订阅',
      variant: diag.subscription_active ? 'success' : 'neutral',
      summary: diag.subscription_active
        ? 'NotificationChanged 事件监听已激活。'
        : '当前未激活实时事件订阅。',
    },
    {
      id: 'observed',
      title: '4. 已观测到的真实来源',
      badge: hasObserved ? `${diag.observed_sources.length} 个来源` : '暂无样本',
      variant: hasObserved ? 'success' : 'neutral',
      summary: hasObserved
        ? diag.observed_sources
            .map((src) => `${src.display_name || src.app_id} (${src.aumid}) ×${src.count}`)
            .join('、')
        : diag.permission === 'allowed'
          ? '已获系统权限，尚未观测到真实通知样本（若应用为自绘弹窗或关闭消息预览则无法捕获）'
          : '尚未观测到真实系统通知。',
    },
  ];
}

export function formatQuietRemaining(
  quietUntilMs: number | null,
  nowMs = Date.now(),
): { active: boolean; untilText: string; remainingText: string } {
  if (!quietUntilMs || quietUntilMs <= nowMs) {
    return { active: false, untilText: '', remainingText: '' };
  }
  const remainMins = Math.max(1, Math.ceil((quietUntilMs - nowMs) / 60000));
  const untilText = new Date(quietUntilMs).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
  });
  return {
    active: true,
    untilText,
    remainingText:
      remainMins >= 60
        ? `约 ${Math.floor(remainMins / 60)} 小时 ${remainMins % 60} 分钟后恢复`
        : `约 ${remainMins} 分钟后恢复`,
  };
}

export function formatCategoryLabel(category: AnnouncerCategory): string {
  switch (category) {
    case 'approval':
      return '审批请求';
    case 'failure':
      return '执行失败';
    case 'task_done':
      return '任务完成';
    case 'im_notice':
      return '即时消息';
    case 'system_notice':
      return '系统通知';
  }
}

export function getCategoryVariant(
  category: AnnouncerCategory,
): 'warning' | 'error' | 'success' | 'info' | 'neutral' {
  switch (category) {
    case 'approval':
      return 'warning';
    case 'failure':
      return 'error';
    case 'task_done':
      return 'success';
    case 'im_notice':
      return 'info';
    case 'system_notice':
      return 'neutral';
  }
}

const ACTION_LABELS: Record<string, string> = {
  queued: '已排队',
  merged: '已合并',
  ready: '待播报',
  spoken: '已播报',
  test_spoken: '模拟试播',
  queued_reminder: '超时提醒',
  cancelled: '已撤销',
  cancelled_busy: '忙碌撤销',
  failed_tts: '播报失败',
  cleared: '已清空',
  blocked_source: '来源已拦截',
  dropped_expired: '过期丢弃',
  dropped_queue_full: '队列满丢弃',
  dropped_duplicate: '重复忽略',
};

export function formatHistoryActionLabel(action: string): string {
  return ACTION_LABELS[action] ?? action;
}

export function formatSourceLabel(sourceKind: string, sourceId: string): string {
  if (sourceKind === 'test') return '模拟测试';
  if (sourceKind === 'control') return '播报控制';
  if (sourceKind === 'webhook') return `Webhook · ${sourceId}`;
  if (sourceId in ANNOUNCER_CLI_META) {
    return ANNOUNCER_CLI_META[sourceId as AnnouncerCliId].name;
  }
  const app = DEFAULT_WIN_NOTIFY_APPS.find((item) => item.app_id === sourceId);
  if (app) return app.display_name;
  return sourceId || sourceKind;
}

export function isSimulatedRecord(item: { simulated?: boolean } | null | undefined): boolean {
  return Boolean(item?.simulated);
}

/** 新增桌面应用（自动发现一键添加 / 高级手动输入共用）：默认仅来源与计数，沿用当前搭档音色（allow_cloud_tts: true）。 */
export function buildWinAppEntry(
  rawAppId: string,
  rawDisplayName: string,
  existing: AnnouncerWinNotifyApp[],
  rawCandidates?: string,
): AnnouncerWinNotifyApp {
  const app_id = rawAppId.trim();
  if (!app_id || app_id.length > 128) {
    throw new Error('announcer_invalid_win_app');
  }
  if (existing.some((item) => item.app_id.toLowerCase() === app_id.toLowerCase())) {
    throw new Error('announcer_invalid_win_app');
  }
  const parsedCandidates = (rawCandidates ?? '')
    .split(/[,，\n]/)
    .map((item) => item.trim())
    .filter(Boolean);
  const aumid_candidates = parsedCandidates.length > 0 ? [...new Set(parsedCandidates)] : [app_id];
  return {
    app_id,
    display_name: rawDisplayName.trim() || app_id,
    enabled: true,
    mode: 'source_count_only',
    allow_cloud_summary: false,
    allow_cloud_tts: true,
    aumid_candidates,
    learned_aumid: null,
  };
}

export function applyWinNotifyAppsPreserveLearned(
  nextApps: AnnouncerWinNotifyApp[],
  prevApps: AnnouncerWinNotifyApp[],
): AnnouncerWinNotifyApp[] {
  const prevById = new Map(prevApps.map((item) => [item.app_id, item]));
  return nextApps.map((item) => ({
    ...item,
    learned_aumid: item.learned_aumid ?? prevById.get(item.app_id)?.learned_aumid ?? null,
  }));
}

export interface DiffLineItem {
  kind: 'same' | 'add' | 'remove';
  text: string;
}

export function computeSimpleDiff(before: string, after: string): DiffLineItem[] {
  const a = before ? before.replace(/\r\n/g, '\n').split('\n') : [];
  const b = after ? after.replace(/\r\n/g, '\n').split('\n') : [];
  if (a.length === 0 && b.length === 0) return [];
  if (a.length === 0) return b.map((text) => ({ kind: 'add', text }));
  if (b.length === 0) return a.map((text) => ({ kind: 'remove', text }));

  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length - 1;
  let endB = b.length - 1;
  while (endA >= start && endB >= start && a[endA] === b[endB]) {
    endA--;
    endB--;
  }

  const lines: DiffLineItem[] = [];
  const prefixStart = Math.max(0, start - 2);
  for (let i = prefixStart; i < start; i++) lines.push({ kind: 'same', text: a[i] });
  for (let i = start; i <= endA; i++) lines.push({ kind: 'remove', text: a[i] });
  for (let i = start; i <= endB; i++) lines.push({ kind: 'add', text: b[i] });
  const suffixEnd = Math.min(a.length - 1, endA + 2);
  for (let i = endA + 1; i <= suffixEnd; i++) lines.push({ kind: 'same', text: a[i] });
  return lines;
}

export function maskWebhookTokenDisplay(tokenConfigured: boolean): string {
  return tokenConfigured ? '已安全加密保存（隐藏）' : '未配置令牌';
}

export function generateRandomWebhookToken(): string {
  const bytes = new Uint8Array(24);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

export function validateTimingDraft(draft: {
  idle_pause_secs: number;
  approval_reminder_secs: number;
  cooldown_secs: number;
  merge_window_secs: number;
  event_ttl_secs: number;
}): string | null {
  if (!Number.isInteger(draft.idle_pause_secs) || draft.idle_pause_secs < 0 || draft.idle_pause_secs > 60) {
    return '输入停顿等待时间需为 0–60 秒整数。';
  }
  if (
    !Number.isInteger(draft.approval_reminder_secs) ||
    draft.approval_reminder_secs < 10 ||
    draft.approval_reminder_secs > 600
  ) {
    return '审批超时提醒时间需为 10–600 秒整数。';
  }
  if (!Number.isInteger(draft.cooldown_secs) || draft.cooldown_secs < 0 || draft.cooldown_secs > 300) {
    return '全局冷却时间需为 0–300 秒整数。';
  }
  if (!Number.isInteger(draft.merge_window_secs) || draft.merge_window_secs < 0 || draft.merge_window_secs > 30) {
    return '同来源合并窗口需为 0–30 秒整数。';
  }
  if (!Number.isInteger(draft.event_ttl_secs) || draft.event_ttl_secs < 10 || draft.event_ttl_secs > 600) {
    return '事件过期时长需为 10–600 秒整数。';
  }
  return null;
}

export function isWinNotifyRequestEligible(state: AnnouncerState): boolean {
  return Boolean(
    state.config.enabled && state.config.desktop_mode_enabled && state.config.win_notify_enabled,
  );
}
