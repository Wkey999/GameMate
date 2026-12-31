import {
  Badge,
  Banner,
  Button,
  Collapsible,
  Divider,
  EmptyState,
  Heading,
  HStack,
  NumberInput,
  SegmentedControl,
  SegmentedControlItem,
  Selector,
  Switch,
  Text,
  TextInput,
  VStack,
} from '@astryxdesign/core';
import { useEffect, useState } from 'react';
import {
  ANNOUNCER_CLI_DISPLAY_ORDER,
  ANNOUNCER_CLI_META,
  DEFAULT_ANNOUNCER_STATE,
  applyWinNotifyAppsPreserveLearned,
  buildAnnouncerTestSpeakCommand,
  buildMasterEnablePatch,
  buildPrivacyTierPatch,
  buildWinAppEntry,
  computeSimpleDiff,
  evaluateHookActionResult,
  filterDiscoveredApps,
  formatAnnouncerError,
  formatCategoryLabel,
  formatHistoryActionLabel,
  formatQuietRemaining,
  formatSourceLabel,
  generateRandomWebhookToken,
  getCategoryVariant,
  getLatestHookResult,
  getSimpleCliCardBadge,
  getWinNotifyDiagnosticRows,
  getWinNotifyPermissionSummary,
  isCliMissingOnDisk,
  isRevisionConflictError,
  isSimulatedRecord,
  isWinNotifyRequestEligible,
  maskWebhookTokenDisplay,
  resolveConflictRefreshNotice,
  runOneClickCliMount,
  sanitizeAnnouncerPatch,
  validateTimingDraft,
  type AnnouncerCliId,
  type AnnouncerCommand,
  type AnnouncerConfigPatch,
  type AnnouncerState,
  type AnnouncerTestSampleKind,
  type AnnouncerVerbosity,
  type AnnouncerWinNotifyApp,
  type AnnouncerWinNotifyMode,
  type DiscoveredWinApp,
} from '../types/announcer';
import type { SnapshotStatus } from '../types/protocol';
import { AnnouncerAppIcon, AnnouncerCliIcon } from './AnnouncerIcons';
import './AnnouncerPanel.css';

export interface AnnouncerPanelProps {
  status: SnapshotStatus;
  onCommand: (cmd: AnnouncerCommand) => Promise<SnapshotStatus>;
  onBack?: () => void;
  /** 测试/受控预览时跳过挂载自动拉取 */
  skipInitialFetch?: boolean;
  /** 仅用于测试或截图直达时控制高级设置折叠区初始展开态（默认 false 收起） */
  defaultAdvancedOpen?: boolean;
}

const TEST_SAMPLE_OPTIONS: { value: AnnouncerTestSampleKind; label: string }[] = [
  { value: 'approval', label: '审批请求' },
  { value: 'failure', label: '执行失败' },
  { value: 'task_done', label: '任务完成' },
  { value: 'im', label: '即时消息' },
  { value: 'system', label: '系统通知' },
];

function extractErrorCode(err: unknown): string | null {
  if (typeof err === 'string') return err;
  if (err && typeof err === 'object' && 'message' in err && typeof err.message === 'string') {
    return err.message;
  }
  return null;
}

function resolveDefaultAdvancedOpen(): boolean {
  try {
    return new URLSearchParams(window.location.search).get('gm_announcer_adv') === '1';
  } catch {
    return false;
  }
}

export function AnnouncerPanel({
  status,
  onCommand,
  onBack,
  skipInitialFetch = false,
  defaultAdvancedOpen,
}: AnnouncerPanelProps) {
  const announcer: AnnouncerState = status.announcer ?? DEFAULT_ANNOUNCER_STATE;
  const config = announcer.config;

  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [notice, setNotice] = useState<{
    kind: 'info' | 'warning' | 'error' | 'success';
    text: string;
  } | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState<boolean>(
    () => defaultAdvancedOpen ?? resolveDefaultAdvancedOpen(),
  );
  const [openPreviewCli, setOpenPreviewCli] = useState<AnnouncerCliId | null>(null);

  // 高级防打扰与节流草稿
  const [idlePauseDraft, setIdlePauseDraft] = useState(config.idle_pause_secs);
  const [approvalReminderDraft, setApprovalReminderDraft] = useState(config.approval_reminder_secs);
  const [mergeWindowDraft, setMergeWindowDraft] = useState(config.merge_window_secs);
  const [cooldownDraft, setCooldownDraft] = useState(config.cooldown_secs);
  const [eventTtlDraft, setEventTtlDraft] = useState(config.event_ttl_secs);

  // Webhook 本地草稿（后端不回显明文 Token；sessionWebhookToken 仅暂存当次页面会话）
  const [webhookPortDraft, setWebhookPortDraft] = useState(config.webhook_port);
  const [webhookTokenDraft, setWebhookTokenDraft] = useState('');
  const [sessionWebhookToken, setSessionWebhookToken] = useState<string | null>(null);
  const [showTokenInput, setShowTokenInput] = useState(false);
  const [copiedFlag, setCopiedFlag] = useState<'url' | 'token' | null>(null);

  // 高级手动添加 AUMID 兜底表单
  const [customAppId, setCustomAppId] = useState('');
  const [customAppName, setCustomAppName] = useState('');
  const [customAppCandidates, setCustomAppCandidates] = useState('');

  // 试听类别
  const [sampleKind, setSampleKind] = useState<AnnouncerTestSampleKind>('approval');

  useEffect(() => {
    setIdlePauseDraft(config.idle_pause_secs);
    setApprovalReminderDraft(config.approval_reminder_secs);
    setMergeWindowDraft(config.merge_window_secs);
    setCooldownDraft(config.cooldown_secs);
    setEventTtlDraft(config.event_ttl_secs);
    setWebhookPortDraft(config.webhook_port);
  }, [
    config.idle_pause_secs,
    config.approval_reminder_secs,
    config.merge_window_secs,
    config.cooldown_secs,
    config.event_ttl_secs,
    config.webhook_port,
  ]);

  useEffect(() => {
    if (skipInitialFetch) return;
    let cancelled = false;
    void onCommand({ cmd: 'announcer_get_state' }).catch((err) => {
      if (!cancelled) {
        setNotice({
          kind: 'error',
          text: formatAnnouncerError(err, '暂时无法读取播报官状态，请稍后重试。'),
        });
      }
    });
    return () => {
      cancelled = true;
    };
    // 仅在首次挂载进入面板时主动同步一次最新状态
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [skipInitialFetch]);

  const busy = busyKey !== null;

  async function runAction(
    key: string,
    cmd: AnnouncerCommand,
    options?: { successText?: string; fallbackError?: string },
  ): Promise<SnapshotStatus | null> {
    setBusyKey(key);
    setNotice(null);
    try {
      const snapshot = await onCommand(cmd);
      if (options?.successText) {
        setNotice({ kind: 'success', text: options.successText });
      }
      return snapshot;
    } catch (err) {
      const code = extractErrorCode(err);
      if (isRevisionConflictError(code)) {
        let refreshed = false;
        try {
          await onCommand({ cmd: 'announcer_get_state' });
          refreshed = true;
        } catch {
          refreshed = false;
        }
        setNotice(resolveConflictRefreshNotice(refreshed));
        return null;
      }
      setNotice({
        kind: 'error',
        text: formatAnnouncerError(err, options?.fallbackError ?? '操作未能完成，请重试。'),
      });
      return null;
    } finally {
      setBusyKey(null);
    }
  }

  async function updateConfig(
    key: string,
    patch: AnnouncerConfigPatch,
    successText?: string,
  ): Promise<SnapshotStatus | null> {
    const safePatch = sanitizeAnnouncerPatch(patch as Record<string, unknown>);
    return runAction(
      key,
      {
        cmd: 'announcer_update_config',
        payload: {
          expected_revision: announcer.revision,
          patch: safePatch,
        },
      },
      { successText, fallbackError: '保存设置失败，请重试。' },
    );
  }

  async function handleToggleMaster(checked: boolean) {
    const patch = buildMasterEnablePatch(checked, config.desktop_mode_enabled);
    await updateConfig(
      'master-enabled',
      patch,
      checked ? '已开启 AI 播报官（无游戏时桌面模式已自动就绪）。' : '已暂停 AI 播报官。',
    );
  }

  async function handleToggleCliCard(cliId: AnnouncerCliId, turnOn: boolean) {
    setBusyKey(`cli-card:${cliId}`);
    setNotice(null);
    try {
      if (turnOn) {
        const result = await runOneClickCliMount(cliId, onCommand);
        setNotice({ kind: result.kind, text: result.text });
      } else {
        const snapshot = await onCommand({
          cmd: 'announcer_remove_hook_install',
          payload: { cli_id: cliId },
        });
        const outcome = evaluateHookActionResult(
          snapshot.announcer,
          cliId,
          'remove',
          ANNOUNCER_CLI_META[cliId].name,
        );
        setNotice({ kind: outcome.kind, text: outcome.text });
        if (outcome.ok && openPreviewCli === cliId) {
          setOpenPreviewCli(null);
        }
      }
    } catch (err) {
      const code = extractErrorCode(err);
      if (isRevisionConflictError(code)) {
        let refreshed = false;
        try {
          await onCommand({ cmd: 'announcer_get_state' });
          refreshed = true;
        } catch {
          refreshed = false;
        }
        setNotice(resolveConflictRefreshNotice(refreshed));
      } else {
        setNotice({
          kind: 'error',
          text: formatAnnouncerError(err, `切换 ${ANNOUNCER_CLI_META[cliId].name} 失败，请重试。`),
        });
      }
    } finally {
      setBusyKey(null);
    }
  }

  async function handleEnableAllInstalledCli() {
    const targets = ANNOUNCER_CLI_DISPLAY_ORDER.filter((cliId) => {
      if (cliId === 'dsh') return false;
      const st = announcer.cli_statuses.find((s) => s.cli_id === cliId);
      if (!st) return false;
      return st.state === 'not_installed' && !isCliMissingOnDisk(st);
    });
    if (targets.length === 0) {
      setNotice({ kind: 'info', text: '所有已检测到的本机 AI 工具都已开启，或尚未安装。' });
      return;
    }
    setBusyKey('cli-enable-all');
    setNotice(null);
    const succeeded: string[] = [];
    const failed: string[] = [];
    let needsCodexTrust = false;
    try {
      for (const cliId of targets) {
        const res = await runOneClickCliMount(cliId, onCommand);
        if (res.ok) {
          succeeded.push(ANNOUNCER_CLI_META[cliId].name);
          if (cliId === 'codex') needsCodexTrust = true;
        } else {
          failed.push(`${ANNOUNCER_CLI_META[cliId].name}（${res.text}）`);
        }
      }
      if (failed.length === 0) {
        setNotice({
          kind: 'success',
          text: `已一键开启 ${succeeded.length} 款 AI 工具：${succeeded.join('、')}${needsCodexTrust ? '（Codex 请在终端执行 /hooks 确认信任）' : ''}。`,
        });
      } else if (succeeded.length > 0) {
        setNotice({
          kind: 'warning',
          text: `已开启 ${succeeded.join('、')}；另有 ${failed.length} 项未完成：${failed[0]}`,
        });
      } else {
        setNotice({
          kind: 'error',
          text: `未能开启所选工具：${failed[0]}`,
        });
      }
    } catch (err) {
      setNotice({
        kind: 'error',
        text: formatAnnouncerError(err, '批量开启过程中出现异常，请稍后重试。'),
      });
    } finally {
      setBusyKey(null);
    }
  }

  async function handleToggleWinNotifyMaster(enabled: boolean) {
    const snap = await updateConfig(
      'win-notify-master',
      enabled
        ? { win_notify_enabled: true, ...(!config.desktop_mode_enabled ? { desktop_mode_enabled: true } : {}) }
        : { win_notify_enabled: false },
    );
    if (!snap || !enabled) return;
    // 打开桌面通知总开关时，若权限尚未 allowed，顺手自动申请系统权限
    const nextAnnouncer = snap.announcer;
    if (nextAnnouncer && nextAnnouncer.win_notify.permission !== 'allowed' && isWinNotifyRequestEligible(nextAnnouncer)) {
      await runAction(
        'win-access-auto',
        { cmd: 'announcer_request_win_notify_access' },
        { fallbackError: '已开启开关，但自动申请系统通知权限失败，可在「高级设置与诊断」中重试。' },
      );
    } else {
      setNotice({ kind: 'success', text: '已开启桌面软件与聊天提醒。' });
    }
  }

  async function handleScanLocalApps() {
    const snap = await runAction(
      'win-scan',
      { cmd: 'announcer_run_win_notify_diagnostics' },
      { fallbackError: '扫描本机软件失败，请重试。' },
    );
    if (!snap) return;
    const discovered = filterDiscoveredApps(
      snap.announcer?.win_notify.discovered_apps,
      snap.announcer?.config.win_notify_apps ?? config.win_notify_apps,
    );
    setNotice({
      kind: 'info',
      text:
        discovered.length > 0
          ? `已扫描完成，发现 ${discovered.length} 款可一键添加的本机软件。`
          : '已扫描完成，暂未发现预设之外的新通知软件。',
    });
  }

  async function handleUpdateWinApp(appId: string, patch: Partial<AnnouncerWinNotifyApp>) {
    const nextApps = applyWinNotifyAppsPreserveLearned(
      config.win_notify_apps.map((item) => (item.app_id === appId ? { ...item, ...patch } : item)),
      config.win_notify_apps,
    );
    await updateConfig(`win-app:${appId}`, { win_notify_apps: nextApps });
  }

  async function handleRemoveWinApp(appId: string) {
    const nextApps = applyWinNotifyAppsPreserveLearned(
      config.win_notify_apps.filter((item) => item.app_id !== appId),
      config.win_notify_apps,
    );
    await updateConfig(`win-app-rm:${appId}`, { win_notify_apps: nextApps }, '已移除该应用提醒。');
  }

  async function handleAddDiscoveredApp(item: DiscoveredWinApp) {
    try {
      const entry = buildWinAppEntry(item.aumid, item.display_name, config.win_notify_apps, item.aumid);
      const nextApps = applyWinNotifyAppsPreserveLearned(
        [...config.win_notify_apps, entry],
        config.win_notify_apps,
      );
      await updateConfig(
        `win-add:${item.aumid}`,
        { win_notify_apps: nextApps },
        `已添加「${entry.display_name}」（默认仅提醒有新消息，使用当前搭档音色）。`,
      );
    } catch (err) {
      setNotice({ kind: 'error', text: formatAnnouncerError(err, '添加该软件失败。') });
    }
  }

  async function handleAddCustomWinApp() {
    try {
      const entry = buildWinAppEntry(
        customAppId,
        customAppName,
        config.win_notify_apps,
        customAppCandidates,
      );
      const nextApps = applyWinNotifyAppsPreserveLearned(
        [...config.win_notify_apps, entry],
        config.win_notify_apps,
      );
      const ok = await updateConfig(
        'win-app-add',
        { win_notify_apps: nextApps },
        `已添加「${entry.display_name}」（默认仅提醒有新消息，使用当前搭档音色）。`,
      );
      if (ok) {
        setCustomAppId('');
        setCustomAppName('');
        setCustomAppCandidates('');
      }
    } catch (err) {
      setNotice({ kind: 'error', text: formatAnnouncerError(err, '请填写唯一且合法的应用标识。') });
    }
  }

  async function handleSaveTiming() {
    const timingErr = validateTimingDraft({
      idle_pause_secs: idlePauseDraft,
      approval_reminder_secs: approvalReminderDraft,
      cooldown_secs: cooldownDraft,
      merge_window_secs: mergeWindowDraft,
      event_ttl_secs: eventTtlDraft,
    });
    if (timingErr) {
      setNotice({ kind: 'error', text: timingErr });
      return;
    }
    await updateConfig(
      'timing',
      {
        idle_pause_secs: idlePauseDraft,
        approval_reminder_secs: approvalReminderDraft,
        cooldown_secs: cooldownDraft,
        merge_window_secs: mergeWindowDraft,
        event_ttl_secs: eventTtlDraft,
      },
      '防打扰与节流参数已保存。',
    );
  }

  async function handlePreviewHook(cliId: AnnouncerCliId) {
    const snapshot = await runAction(
      `hook-preview:${cliId}`,
      { cmd: 'announcer_preview_hook_install', payload: { cli_id: cliId } },
      { fallbackError: '生成 Hook 变更预览失败。' },
    );
    if (!snapshot) return;
    setOpenPreviewCli(cliId);
    const preview = snapshot.announcer?.hook_previews.find((p) => p.cli_id === cliId);
    if (preview?.error) {
      setNotice({
        kind: 'error',
        text: `${ANNOUNCER_CLI_META[cliId].name} 无法挂载：${formatAnnouncerError(preview.error, '请查看预览说明。')}`,
      });
    } else if (preview && !preview.can_apply) {
      setNotice({
        kind: 'warning',
        text: `${ANNOUNCER_CLI_META[cliId].name} 当前预览不可直接写入，请核对提示。`,
      });
    }
  }

  async function handleSaveWebhook() {
    if (!Number.isInteger(webhookPortDraft) || webhookPortDraft < 1 || webhookPortDraft > 65535) {
      setNotice({ kind: 'error', text: 'Webhook 端口必须是 1–65535 之间的整数。' });
      return;
    }
    const trimmedToken = webhookTokenDraft.trim();
    if (trimmedToken && (trimmedToken.length < 16 || trimmedToken.length > 128 || /\s/.test(trimmedToken))) {
      setNotice({ kind: 'error', text: 'Webhook 令牌需为 16–128 位不含空白的可见字符。' });
      return;
    }
    const patch: AnnouncerConfigPatch = {
      webhook_port: webhookPortDraft,
    };
    if (trimmedToken.length > 0) {
      patch.webhook_token = trimmedToken;
    }
    const ok = await updateConfig('webhook-save', patch, 'Webhook 配置已保存。');
    if (ok && trimmedToken.length > 0) {
      setSessionWebhookToken(trimmedToken);
      setWebhookTokenDraft('');
      setShowTokenInput(false);
    }
  }

  async function handleCopyValue(kind: 'url' | 'token', value: string) {
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
      setCopiedFlag(kind);
      window.setTimeout(() => setCopiedFlag((curr) => (curr === kind ? null : curr)), 1800);
    } catch {
      setNotice({ kind: 'warning', text: '无法自动复制，请手动选择复制。' });
    }
  }

  const quietInfo = formatQuietRemaining(config.quiet_until);
  const isQuiet = announcer.quiet_active || quietInfo.active;
  const legacyDesktopOff = config.enabled && !config.desktop_mode_enabled;
  const discoveredApps = filterDiscoveredApps(
    announcer.win_notify.discovered_apps,
    config.win_notify_apps,
  );
  const permSummary = getWinNotifyPermissionSummary(announcer.win_notify);
  const diagnosticRows = getWinNotifyDiagnosticRows(announcer.win_notify);
  const requestEligible = isWinNotifyRequestEligible(announcer);

  return (
    <div className="gm-announcer-root" aria-label="AI 播报官">
      {/* 1. 顶部极简主控卡 */}
      <section className="gm-announcer-hero" aria-label="总控与话风">
        <VStack gap={3}>
          <HStack justify="between" align="center" wrap="wrap" gap={3}>
            <HStack align="center" gap={2} wrap="wrap">
              {onBack && (
                <Button label="← 返回扩展" size="sm" variant="ghost" onClick={onBack} />
              )}
              <Heading level={3}>AI 播报官</Heading>
              <Badge
                variant={isQuiet ? 'warning' : config.enabled ? 'success' : 'neutral'}
                label={isQuiet ? '静音中' : config.enabled ? '已开启' : '已关闭'}
              />
            </HStack>

            <HStack align="center" gap={3} wrap="wrap">
              <Switch
                label="开启 AI 播报官"
                labelPosition="start"
                value={config.enabled}
                isLoading={busyKey === 'master-enabled'}
                isDisabled={busy}
                onChange={(checked) => void handleToggleMaster(checked)}
              />
              <Button
                label="试听一句"
                size="sm"
                variant="secondary"
                isLoading={busyKey === 'test-speak'}
                isDisabled={busy}
                onClick={() =>
                  void runAction(
                    'test-speak',
                    buildAnnouncerTestSpeakCommand({ sample_kind: 'approval' }),
                    {
                      successText: '已触发 [模拟] 试听，不会冒充真实通知。',
                      fallbackError: '试听未能启动，请稍后重试。',
                    },
                  )
                }
              />
            </HStack>
          </HStack>

          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <SegmentedControl
              label="播报话风"
              value={config.verbosity}
              isDisabled={busy}
              onChange={(val) =>
                void updateConfig('verbosity', { verbosity: val as AnnouncerVerbosity })
              }
            >
              <SegmentedControlItem value="normal" label="自然口语" />
              <SegmentedControlItem value="brief" label="极简播报" />
              <SegmentedControlItem value="muted" label="静音" />
            </SegmentedControl>

            <Text className="gm-announcer-hint-line">
              默认用当前搭档音色播报 · 也可直接说「以后说短点」「太吵了」「别播报微信了」「安静半小时」
            </Text>
          </HStack>

          {legacyDesktopOff && (
            <Banner
              status="warning"
              container="section"
              title="当前为旧版配置，桌面独立播报模式尚未开启"
              description="无游戏时需开启桌面模式才会实时提醒，开启后游戏内依然保持战斗 / PvP 保护。"
              collapsible={false}
              endContent={
                <Button
                  label="一键开启桌面模式"
                  size="sm"
                  variant="primary"
                  isLoading={busyKey === 'desktop-mode-fix'}
                  isDisabled={busy}
                  onClick={() =>
                    void updateConfig(
                      'desktop-mode-fix',
                      { desktop_mode_enabled: true },
                      '已开启桌面播报模式。',
                    )
                  }
                />
              }
            />
          )}

          {isQuiet && (
            <Banner
              status="warning"
              container="section"
              title={`安静窗口生效中${quietInfo.untilText ? ` · 预计 ${quietInfo.untilText} 自动恢复` : ''}`}
              description={quietInfo.remainingText || '期间所有来源暂时静音，到期自动恢复原话风。'}
              collapsible={false}
              endContent={
                <Button
                  label="立刻恢复"
                  size="sm"
                  variant="primary"
                  isLoading={busyKey === 'quiet-restore'}
                  isDisabled={busy}
                  onClick={() =>
                    void updateConfig(
                      'quiet-restore',
                      { quiet_until: null },
                      '已退出安静窗口，恢复播报。',
                    )
                  }
                />
              }
            />
          )}

          {announcer.subtitle && (
            <div className="gm-announcer-subtitle-live" role="status">
              <HStack gap={2} align="center" wrap="wrap">
                <Badge variant="info" label="当前字幕" />
                {isSimulatedRecord(announcer.last_spoken) &&
                  announcer.last_spoken?.playback_id === announcer.subtitle.playback_id && (
                    <Badge variant="warning" label="[模拟]" />
                  )}
                <Text size="sm">{announcer.subtitle.text}</Text>
              </HStack>
            </div>
          )}

          {notice && (
            <Banner
              status={notice.kind}
              container="section"
              title={notice.text}
              isDismissable
              dismissLabel="关闭提示"
              onDismiss={() => setNotice(null)}
            />
          )}

          {announcer.last_error && (
            <Banner
              status="warning"
              container="section"
              title={`异常提示：${formatAnnouncerError(announcer.last_error, announcer.last_error)}`}
            />
          )}
        </VStack>
      </section>

      {/* 2. 第一排图标卡片墙：本机 AI 工具（7 张卡片，一键开关） */}
      <section className="gm-announcer-card" aria-label="本机 AI 工具">
        <VStack gap={3}>
          <div className="gm-announcer-section-head">
            <VStack gap={0.5}>
              <Heading level={4}>本机 AI 工具</Heading>
              <Text type="supporting" size="sm">
                打开开关即可自动接入完成、报错与审批提醒；关闭即无损移除。
              </Text>
            </VStack>
            <Button
              label="一键开启全部已装 AI"
              size="sm"
              variant="secondary"
              isLoading={busyKey === 'cli-enable-all'}
              isDisabled={busy}
              onClick={() => void handleEnableAllInstalledCli()}
            />
          </div>

          <div className="gm-announcer-cli-grid">
            {ANNOUNCER_CLI_DISPLAY_ORDER.map((cliId) => {
              const meta = ANNOUNCER_CLI_META[cliId];
              const statusItem = announcer.cli_statuses.find((s) => s.cli_id === cliId) ?? {
                cli_id: cliId,
                state: 'not_installed' as const,
                detail: '未找到配置文件',
                hook_path: null,
                last_event_at_ms: null,
              };
              const badge = getSimpleCliCardBadge(statusItem);
              const isCardBusy = busyKey === `cli-card:${cliId}` || busyKey === 'cli-enable-all';

              return (
                <div
                  key={cliId}
                  className={`gm-announcer-icon-card${badge.isOn ? ' is-active' : ''}${badge.isMissing ? ' is-disabled' : ''}`}
                  data-cli-card={cliId}
                >
                  <div className="gm-announcer-card-top">
                    <div className="gm-announcer-card-identity">
                      <AnnouncerCliIcon cliId={cliId} />
                      <div className="gm-announcer-card-text">
                        <span className="gm-announcer-card-name">{meta.name}</span>
                        <span className="gm-announcer-card-sub">{meta.shortSub}</span>
                      </div>
                    </div>
                    <Switch
                      label={`切换 ${meta.name}`}
                      isLabelHidden
                      size="sm"
                      value={badge.isOn}
                      isLoading={isCardBusy && busyKey === `cli-card:${cliId}`}
                      isDisabled={busy || badge.isMissing}
                      onChange={(checked) => void handleToggleCliCard(cliId, checked)}
                    />
                  </div>
                  <HStack justify="between" align="center" gap={2}>
                    <Badge variant={badge.variant} label={badge.label} />
                    {cliId === 'codex' && statusItem.state === 'pending_trust' && (
                      <Text type="supporting" size="xsm">
                        输入 /hooks 信任
                      </Text>
                    )}
                    {cliId === 'dsh' && badge.isOn && (
                      <Text type="supporting" size="xsm">
                        独立 overlay
                      </Text>
                    )}
                  </HStack>
                </div>
              );
            })}
          </div>
        </VStack>
      </section>

      {/* 3. 第二排图标卡片墙：桌面软件与聊天提醒（10 预设 + 自动发现本机应用） */}
      <section className="gm-announcer-card" aria-label="桌面软件与聊天提醒">
        <VStack gap={3}>
          <div className="gm-announcer-section-head">
            <VStack gap={0.5}>
              <Heading level={4}>桌面软件与聊天提醒</Heading>
              <Text type="supporting" size="sm">
                窗口切到后台弹系统通知时实时播报；微信等聊天默认只提醒有新消息，AI 工具默认口语概括内容，全部使用当前搭档音色。
              </Text>
            </VStack>
            <HStack gap={2} align="center" wrap="wrap">
              <Button
                label="扫描本机软件"
                size="sm"
                variant="ghost"
                isLoading={busyKey === 'win-scan'}
                isDisabled={busy}
                onClick={() => void handleScanLocalApps()}
              />
              <Switch
                label="启用桌面提醒"
                labelPosition="start"
                value={config.win_notify_enabled}
                isLoading={busyKey === 'win-notify-master' || busyKey === 'win-access-auto'}
                isDisabled={busy}
                onChange={(checked) => void handleToggleWinNotifyMaster(checked)}
              />
            </HStack>
          </div>

          <div className="gm-announcer-app-grid">
            {config.win_notify_apps.map((app) => {
              const isBody = app.mode === 'summary_with_body';
              return (
                <div
                  key={app.app_id}
                  className={`gm-announcer-icon-card${app.enabled ? ' is-active' : ''}`}
                  data-app-card={app.app_id}
                >
                  <div className="gm-announcer-card-top">
                    <div className="gm-announcer-card-identity">
                      <AnnouncerAppIcon id={app.app_id} />
                      <div className="gm-announcer-card-text">
                        <span className="gm-announcer-card-name">{app.display_name}</span>
                        <span className="gm-announcer-card-sub">
                          {app.enabled ? (isBody ? '口语概括内容' : '仅提醒有新消息') : '已暂停提醒'}
                        </span>
                      </div>
                    </div>
                    <Switch
                      label={`切换 ${app.display_name}`}
                      isLabelHidden
                      size="sm"
                      value={app.enabled}
                      isDisabled={busy}
                      onChange={(enabled) => void handleUpdateWinApp(app.app_id, { enabled })}
                    />
                  </div>

                  <div
                    className="gm-announcer-tier-toggle"
                    role="group"
                    aria-label={`${app.display_name} 提醒隐私级别`}
                  >
                    <button
                      type="button"
                      className={`gm-announcer-tier-btn${!isBody ? ' is-selected' : ''}`}
                      disabled={busy}
                      aria-pressed={!isBody}
                      onClick={() =>
                        void handleUpdateWinApp(
                          app.app_id,
                          buildPrivacyTierPatch('source_count_only'),
                        )
                      }
                    >
                      仅提醒有新消息
                    </button>
                    <button
                      type="button"
                      className={`gm-announcer-tier-btn${isBody ? ' is-selected' : ''}`}
                      disabled={busy}
                      aria-pressed={isBody}
                      onClick={() =>
                        void handleUpdateWinApp(
                          app.app_id,
                          buildPrivacyTierPatch('summary_with_body'),
                        )
                      }
                    >
                      口语概括内容
                    </button>
                  </div>
                </div>
              );
            })}
          </div>

          {discoveredApps.length > 0 && (
            <VStack gap={2}>
              <div className="gm-announcer-sub-divider">本机自动发现的其他软件</div>
              <div className="gm-announcer-discovered-grid">
                {discoveredApps.map((item) => (
                  <div key={item.aumid} className="gm-announcer-discovered-card">
                    <div className="gm-announcer-card-identity">
                      <AnnouncerAppIcon id={item.display_name || item.aumid} size={32} />
                      <span className="gm-announcer-card-name">{item.display_name}</span>
                    </div>
                    <Button
                      label="+ 一键添加"
                      size="sm"
                      variant="secondary"
                      isLoading={busyKey === `win-add:${item.aumid}`}
                      isDisabled={busy}
                      onClick={() => void handleAddDiscoveredApp(item)}
                    />
                  </div>
                ))}
              </div>
            </VStack>
          )}
        </VStack>
      </section>

      {/* 4. 底部默认收起折叠抽屉：高级设置与诊断 */}
      <section className="gm-announcer-advanced-shell" aria-label="高级设置与诊断">
        <Collapsible
          trigger="高级设置与诊断"
          isOpen={advancedOpen}
          onOpenChange={setAdvancedOpen}
          defaultIsOpen={false}
        >
          <VStack gap={4} paddingBlockStart={3}>
            {/* A. 播报策略与防打扰节流 */}
            <VStack gap={2}>
              <Heading level={5}>播报策略与防打扰</Heading>
              <div className="gm-announcer-grid-2">
                <div className="gm-announcer-soft-box">
                  <Switch
                    label="快模型自然口语总结"
                    description="调 1 次已配国内快模型压成口语；无 Key 或超时自动降级零模型模板。"
                    value={config.use_fast_model}
                    labelPosition="start"
                    labelSpacing="spread"
                    width="100%"
                    isDisabled={busy}
                    onChange={(use_fast_model) =>
                      void updateConfig('use_fast_model', { use_fast_model })
                    }
                  />
                </div>
                <div className="gm-announcer-soft-box">
                  <Switch
                    label="桌面播报独立模式"
                    description="无游戏时独立生效；游戏内始终保持战斗 / PvP 保护。"
                    value={config.desktop_mode_enabled}
                    labelPosition="start"
                    labelSpacing="spread"
                    width="100%"
                    isDisabled={busy}
                    onChange={(desktop_mode_enabled) =>
                      void updateConfig('desktop_mode_enabled', { desktop_mode_enabled })
                    }
                  />
                </div>
              </div>

              <div className="gm-announcer-grid-2">
                <div className="gm-announcer-soft-box">
                  <Switch
                    label="输入停顿后补播"
                    description="键鼠活跃时延后非审批提醒，避免打断打字。"
                    value={config.idle_defer_enabled}
                    labelPosition="start"
                    labelSpacing="spread"
                    width="100%"
                    isDisabled={busy}
                    onChange={(idle_defer_enabled) =>
                      void updateConfig('idle_defer_enabled', { idle_defer_enabled })
                    }
                  />
                </div>
                <div className="gm-announcer-soft-box">
                  <Switch
                    label="审批超时补提醒"
                    description="仍在等待审批时仅补提醒一次，状态变化自动撤销。"
                    value={config.approval_reminder_enabled}
                    labelPosition="start"
                    labelSpacing="spread"
                    width="100%"
                    isDisabled={busy}
                    onChange={(approval_reminder_enabled) =>
                      void updateConfig('approval_reminder_enabled', { approval_reminder_enabled })
                    }
                  />
                </div>
              </div>

              <div className="gm-announcer-grid-3">
                <NumberInput
                  label="输入停顿等待 (0–60 秒)"
                  value={idlePauseDraft}
                  min={0}
                  max={60}
                  step={1}
                  isIntegerOnly
                  hasNumberSteppers
                  units="秒"
                  isDisabled={busy}
                  onChange={setIdlePauseDraft}
                />
                <NumberInput
                  label="审批补提醒 (10–600 秒)"
                  value={approvalReminderDraft}
                  min={10}
                  max={600}
                  step={5}
                  isIntegerOnly
                  hasNumberSteppers
                  units="秒"
                  isDisabled={busy}
                  onChange={setApprovalReminderDraft}
                />
                <NumberInput
                  label="同来源合并 (0–30 秒)"
                  value={mergeWindowDraft}
                  min={0}
                  max={30}
                  step={1}
                  isIntegerOnly
                  hasNumberSteppers
                  units="秒"
                  isDisabled={busy}
                  onChange={setMergeWindowDraft}
                />
                <NumberInput
                  label="全局冷却 (0–300 秒)"
                  value={cooldownDraft}
                  min={0}
                  max={300}
                  step={5}
                  isIntegerOnly
                  hasNumberSteppers
                  units="秒"
                  isDisabled={busy}
                  onChange={setCooldownDraft}
                />
                <NumberInput
                  label="事件过期 (10–600 秒)"
                  value={eventTtlDraft}
                  min={10}
                  max={600}
                  step={10}
                  isIntegerOnly
                  hasNumberSteppers
                  units="秒"
                  isDisabled={busy}
                  onChange={setEventTtlDraft}
                />
              </div>
              <HStack justify="end">
                <Button
                  label="保存节流参数"
                  size="sm"
                  variant="primary"
                  isLoading={busyKey === 'timing'}
                  isDisabled={busy}
                  onClick={() => void handleSaveTiming()}
                />
              </HStack>
            </VStack>

            <Divider />

            {/* B. 按应用限制仅本地离线语音 & 管理白名单 */}
            <VStack gap={2}>
              <Heading level={5}>按应用语音通道与管理</Heading>
              <Text type="supporting" size="xsm">
                所有应用默认跟随当前搭档音色（允许云端 TTS）。如仅希望某应用走本地离线语音，可在此单独关闭。
              </Text>
              <div className="gm-announcer-grid-2">
                {config.win_notify_apps.map((app) => (
                  <div key={`tts-${app.app_id}`} className="gm-announcer-tts-row">
                    <VStack gap={0}>
                      <Text size="sm" weight="semibold">
                        {app.display_name}
                      </Text>
                      <Text className="gm-announcer-mono" size="xsm">
                        {app.learned_aumid ? `${app.app_id} → ${app.learned_aumid}` : app.app_id}
                      </Text>
                    </VStack>
                    <HStack gap={2} align="center">
                      <Switch
                        label="允许云端 TTS"
                        size="sm"
                        value={app.allow_cloud_tts}
                        isDisabled={busy}
                        onChange={(allow_cloud_tts) =>
                          void handleUpdateWinApp(app.app_id, { allow_cloud_tts })
                        }
                      />
                      <Button
                        label="移除"
                        size="sm"
                        variant="ghost"
                        isDisabled={busy}
                        onClick={() => void handleRemoveWinApp(app.app_id)}
                      />
                    </HStack>
                  </div>
                ))}
              </div>
              <Collapsible trigger="手动输入 AUMID 添加（兜底入口）" defaultIsOpen={false}>
                <VStack gap={2} paddingBlockStart={2}>
                  <div className="gm-announcer-grid-3">
                    <TextInput
                      label="应用标识 app_id"
                      value={customAppId}
                      placeholder="如 Slack 或自定义 AUMID"
                      width="100%"
                      isDisabled={busy}
                      onChange={setCustomAppId}
                    />
                    <TextInput
                      label="显示名称"
                      value={customAppName}
                      placeholder="如 Slack"
                      width="100%"
                      isDisabled={busy}
                      onChange={setCustomAppName}
                    />
                    <TextInput
                      label="候选 AUMID（逗号分隔）"
                      value={customAppCandidates}
                      placeholder="留空默认使用 app_id"
                      width="100%"
                      isDisabled={busy}
                      onChange={setCustomAppCandidates}
                    />
                  </div>
                  <HStack justify="end">
                    <Button
                      label="添加到白名单"
                      size="sm"
                      variant="primary"
                      isLoading={busyKey === 'win-app-add'}
                      isDisabled={busy || !customAppId.trim()}
                      onClick={() => void handleAddCustomWinApp()}
                    />
                  </HStack>
                </VStack>
              </Collapsible>
            </VStack>

            <Divider />

            {/* C. Windows 通知 4 项独立诊断 */}
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center" wrap="wrap">
                  <Heading level={5}>Windows 通知 4 项诊断</Heading>
                  <Badge variant={permSummary.variant} label={permSummary.label} />
                </HStack>
                <HStack gap={2} wrap="wrap">
                  <Button
                    label="申请系统权限"
                    size="sm"
                    variant="secondary"
                    isLoading={busyKey === 'win-access'}
                    isDisabled={busy || !requestEligible}
                    onClick={() =>
                      void runAction(
                        'win-access',
                        { cmd: 'announcer_request_win_notify_access' },
                        { fallbackError: '申请系统通知权限失败。' },
                      )
                    }
                  />
                  <Button
                    label="运行 4 项诊断"
                    size="sm"
                    variant="secondary"
                    isLoading={busyKey === 'win-diag'}
                    isDisabled={busy}
                    onClick={() =>
                      void runAction(
                        'win-diag',
                        { cmd: 'announcer_run_win_notify_diagnostics' },
                        { successText: '已完成 4 项诊断。', fallbackError: '运行诊断失败。' },
                      )
                    }
                  />
                </HStack>
              </HStack>

              {permSummary.needsHonestEmptyNotice && (
                <Banner
                  status="info"
                  container="section"
                  title="已获系统权限，尚未观测到真实通知样本"
                  description="若应用为自绘弹窗或关闭消息预览则无法捕获；系统授权仅代表权限本身，不代表已观测到通知。"
                />
              )}

              <div className="gm-announcer-grid-2" role="region" aria-label="4 项独立诊断结果">
                {diagnosticRows.map((row) => (
                  <div key={row.id} className="gm-announcer-diag-card">
                    <HStack justify="between" align="center" gap={2} wrap="wrap">
                      <Text weight="semibold" size="sm">
                        {row.title}
                      </Text>
                      <Badge variant={row.variant} label={row.badge} />
                    </HStack>
                    <Text type="supporting" size="xsm" wordBreak="break-word">
                      {row.summary}
                    </Text>
                  </div>
                ))}
              </div>
              {announcer.win_notify.detail && (
                <Text type="supporting" size="xsm" wordBreak="break-word">
                  诊断详情：{announcer.win_notify.detail}
                </Text>
              )}
            </VStack>

            <Divider />

            {/* D. Hook 变更预览 diff 查看 */}
            <VStack gap={2}>
              <Heading level={5}>CLI Hook 变更预览与路径详情</Heading>
              <VStack gap={2}>
                {ANNOUNCER_CLI_DISPLAY_ORDER.map((cliId) => {
                  const meta = ANNOUNCER_CLI_META[cliId];
                  const statusItem = announcer.cli_statuses.find((s) => s.cli_id === cliId);
                  const preview = announcer.hook_previews.find((p) => p.cli_id === cliId);
                  const latestResult = getLatestHookResult(announcer, cliId);
                  return (
                    <div key={`adv-cli-${cliId}`} className="gm-announcer-soft-box">
                      <VStack gap={2}>
                        <HStack justify="between" align="center" wrap="wrap" gap={2}>
                          <VStack gap={0.5}>
                            <Text weight="semibold" size="sm">
                              {meta.name}
                            </Text>
                            <Text className="gm-announcer-mono" size="xsm">
                              {statusItem?.hook_path ?? meta.configHint}
                            </Text>
                          </VStack>
                          <HStack gap={2}>
                            <Button
                              label="预览 diff"
                              size="sm"
                              variant="ghost"
                              isLoading={busyKey === `hook-preview:${cliId}`}
                              isDisabled={busy}
                              onClick={() => void handlePreviewHook(cliId)}
                            />
                          </HStack>
                        </HStack>
                        <Text type="supporting" size="xsm">
                          {statusItem?.detail || meta.guidance}
                        </Text>
                        {latestResult && (
                          <Text type="supporting" size="xsm" role="status">
                            最近操作：{latestResult.action} · {latestResult.ok ? '成功' : '未完成'} ·{' '}
                            {latestResult.ok
                              ? latestResult.message
                              : formatAnnouncerError(latestResult.message, latestResult.message)}
                          </Text>
                        )}
                        {openPreviewCli === cliId && preview && (
                          <VStack gap={1}>
                            {preview.error && (
                              <Banner
                                status="warning"
                                container="section"
                                title={formatAnnouncerError(preview.error, preview.error)}
                              />
                            )}
                            {preview.files.map((file) => {
                              const lines = computeSimpleDiff(file.before, file.after);
                              return (
                                <VStack key={file.path} gap={1}>
                                  <HStack gap={2} align="center" wrap="wrap">
                                    <Text className="gm-announcer-mono" size="xsm">
                                      {file.path}
                                    </Text>
                                    <Badge
                                      variant={file.create ? 'success' : file.changed ? 'info' : 'neutral'}
                                      label={file.create ? '新建文件' : file.changed ? '增量修改' : '无变化'}
                                    />
                                  </HStack>
                                  <div className="gm-announcer-diff-box">
                                    {lines.length === 0 ? (
                                      <span className="gm-announcer-diff-line is-same">（无内容变化）</span>
                                    ) : (
                                      lines.map((line, idx) => (
                                        <span
                                          key={idx}
                                          className={`gm-announcer-diff-line ${
                                            line.kind === 'add'
                                              ? 'is-add'
                                              : line.kind === 'remove'
                                                ? 'is-remove'
                                                : 'is-same'
                                          }`}
                                        >
                                          {line.kind === 'add' ? '+ ' : line.kind === 'remove' ? '- ' : '  '}
                                          {line.text}
                                        </span>
                                      ))
                                    )}
                                  </div>
                                </VStack>
                              );
                            })}
                          </VStack>
                        )}
                      </VStack>
                    </div>
                  );
                })}
              </VStack>
            </VStack>

            <Divider />

            {/* E. 通用回环 Webhook */}
            <Collapsible trigger="通用回环 Webhook（127.0.0.1 本地接入，可选）" defaultIsOpen={false}>
              <VStack gap={3} paddingBlockStart={2}>
                <div className="gm-announcer-soft-box">
                  <VStack gap={2}>
                    <HStack justify="between" align="center" wrap="wrap" gap={2}>
                      <Switch
                        label="启用回环 Webhook"
                        description="仅监听 127.0.0.1，校验 Bearer Token、Host/Origin 与防重放 nonce。"
                        value={config.webhook_enabled}
                        isDisabled={busy}
                        onChange={(webhook_enabled) =>
                          void updateConfig('webhook-toggle', { webhook_enabled })
                        }
                      />
                      <Badge
                        variant={announcer.webhook.running ? 'success' : 'neutral'}
                        label={announcer.webhook.running ? '运行中' : '未运行'}
                      />
                    </HStack>

                    {announcer.webhook.last_error && (
                      <Banner status="error" container="section" title={announcer.webhook.last_error} />
                    )}

                    <div className="gm-announcer-grid-2">
                      <NumberInput
                        label="监听端口 (1–65535)"
                        value={webhookPortDraft}
                        min={1}
                        max={65535}
                        step={1}
                        isIntegerOnly
                        width="100%"
                        isDisabled={busy}
                        onChange={setWebhookPortDraft}
                      />
                      <VStack gap={1}>
                        <Text size="sm" weight="semibold">
                          访问令牌状态
                        </Text>
                        <HStack align="center" gap={2} wrap="wrap">
                          <Badge
                            variant={announcer.webhook.token_configured ? 'success' : 'warning'}
                            label={announcer.webhook.token_configured ? '已配置' : '未配置'}
                          />
                          <Text type="supporting" size="xsm">
                            {maskWebhookTokenDisplay(announcer.webhook.token_configured)}
                          </Text>
                        </HStack>
                      </VStack>
                    </div>

                    {announcer.webhook.url && (
                      <HStack justify="between" align="center" wrap="wrap" gap={2}>
                        <Text className="gm-announcer-mono" size="xsm">
                          {announcer.webhook.url}
                        </Text>
                        <Button
                          label={copiedFlag === 'url' ? '已复制地址' : '复制地址'}
                          size="sm"
                          variant="ghost"
                          onClick={() => void handleCopyValue('url', announcer.webhook.url)}
                        />
                      </HStack>
                    )}

                    <HStack gap={2} align="center" wrap="wrap">
                      <Button
                        label="生成新随机令牌"
                        size="sm"
                        variant="secondary"
                        isDisabled={busy}
                        onClick={() => {
                          const generated = generateRandomWebhookToken();
                          setWebhookTokenDraft(generated);
                          setSessionWebhookToken(generated);
                          setShowTokenInput(true);
                        }}
                      />
                      <Button
                        label={showTokenInput ? '收起令牌输入' : '覆盖输入新令牌'}
                        size="sm"
                        variant="ghost"
                        isDisabled={busy}
                        onClick={() => {
                          setShowTokenInput((open) => !open);
                          if (showTokenInput) setWebhookTokenDraft('');
                        }}
                      />
                      {sessionWebhookToken && (
                        <Button
                          label={copiedFlag === 'token' ? '已复制本次新令牌' : '复制本次新令牌'}
                          size="sm"
                          variant="ghost"
                          isDisabled={busy}
                          onClick={() => void handleCopyValue('token', sessionWebhookToken)}
                        />
                      )}
                      <Button
                        label="保存 Webhook"
                        size="sm"
                        variant="primary"
                        isLoading={busyKey === 'webhook-save'}
                        isDisabled={busy}
                        onClick={() => void handleSaveWebhook()}
                      />
                    </HStack>

                    {(showTokenInput || !announcer.webhook.token_configured) && (
                      <TextInput
                        label="新 Bearer 令牌（16–128 位非空白字符，留空保留现有令牌）"
                        type="password"
                        value={webhookTokenDraft}
                        placeholder={
                          announcer.webhook.token_configured
                            ? '输入新令牌以覆盖保存（保存后不再回显明文）'
                            : '输入或点击上方「生成新随机令牌」'
                        }
                        width="100%"
                        isDisabled={busy}
                        onChange={setWebhookTokenDraft}
                      />
                    )}
                    {sessionWebhookToken && (
                      <Text type="supporting" size="xsm">
                        本次新令牌仅暂存于当前页面内存，刷新或关闭后不再显示，请及时复制保存。
                      </Text>
                    )}
                  </VStack>
                </div>
              </VStack>
            </Collapsible>

            <Divider />

            {/* F. 最近 20 条脱敏播报历史 & 队列管理 */}
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center" wrap="wrap">
                  <Heading level={5}>最近 20 条脱敏播报记录</Heading>
                  <Text type="supporting" size="xsm">
                    队列 {announcer.queue_len} · 版本 r{announcer.revision}
                  </Text>
                </HStack>
                <HStack gap={2} align="center" wrap="wrap">
                  <div style={{ minWidth: 124 }}>
                    <Selector
                      label="试听类别"
                      isLabelHidden
                      size="sm"
                      value={sampleKind}
                      options={TEST_SAMPLE_OPTIONS}
                      isDisabled={busy}
                      onChange={(value) => {
                        if (value) setSampleKind(value as AnnouncerTestSampleKind);
                      }}
                    />
                  </div>
                  <Button
                    label="按类别试听"
                    size="sm"
                    variant="secondary"
                    isLoading={busyKey === 'test-speak-adv'}
                    isDisabled={busy}
                    onClick={() =>
                      void runAction(
                        'test-speak-adv',
                        buildAnnouncerTestSpeakCommand({ sample_kind: sampleKind }),
                        { successText: '已触发 [模拟] 试听，不会冒充真实通知。', fallbackError: '试听未能启动。' },
                      )
                    }
                  />
                  <Button
                    label={`清空排队 (${announcer.queue_len})`}
                    size="sm"
                    variant="ghost"
                    isLoading={busyKey === 'clear-queue'}
                    isDisabled={busy}
                    onClick={() =>
                      void runAction(
                        'clear-queue',
                        { cmd: 'announcer_clear_queue' },
                        { successText: '已清空待播队列并清除当前字幕。', fallbackError: '清空队列失败。' },
                      )
                    }
                  />
                  <Button
                    label="刷新状态"
                    size="sm"
                    variant="ghost"
                    isLoading={busyKey === 'refresh'}
                    isDisabled={busy}
                    onClick={() => void runAction('refresh', { cmd: 'announcer_get_state' })}
                  />
                </HStack>
              </HStack>

              {announcer.history.length === 0 ? (
                <EmptyState
                  isCompact
                  title="暂无播报记录"
                  description="触发一次「试听一句」或等待真实事件到达后，这里保留最近 20 条脱敏记录。"
                />
              ) : (
                <VStack gap={1.5}>
                  {announcer.history.slice(0, 20).map((item) => {
                    const simulated = isSimulatedRecord(item);
                    return (
                      <div
                        key={item.id}
                        className={`gm-announcer-history-item${simulated ? ' is-simulated' : ''}`}
                      >
                        <HStack justify="between" align="center" wrap="wrap" gap={2}>
                          <HStack gap={1.5} align="center" wrap="wrap">
                            {simulated && <Badge variant="warning" label="[模拟]" />}
                            <Badge
                              variant={getCategoryVariant(item.category)}
                              label={formatCategoryLabel(item.category)}
                            />
                            <Text weight="semibold" size="sm">
                              {formatSourceLabel(item.source_kind, item.source_id)}
                            </Text>
                            <Badge variant="neutral" label={formatHistoryActionLabel(item.action)} />
                            {item.count > 1 && <Badge variant="info" label={`×${item.count}`} />}
                          </HStack>
                          <Text type="supporting" size="xsm">
                            {new Date(item.at_ms).toLocaleTimeString()}
                          </Text>
                        </HStack>
                        <Text size="sm" wordBreak="break-word">
                          {item.summary}
                        </Text>
                      </div>
                    );
                  })}
                </VStack>
              )}
            </VStack>
          </VStack>
        </Collapsible>
      </section>
    </div>
  );
}
