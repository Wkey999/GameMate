import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';
import {
  ANNOUNCER_CLI_DISPLAY_ORDER,
  ANNOUNCER_CLI_IDS,
  ANNOUNCER_CLI_META,
  ANNOUNCER_ERROR_MESSAGES,
  ANNOUNCER_PATCH_FIELDS,
  DEFAULT_ANNOUNCER_CONFIG,
  DEFAULT_ANNOUNCER_STATE,
  acceptAnnouncerState,
  applyWinNotifyAppsPreserveLearned,
  buildAnnouncerTestSpeakCommand,
  buildMasterEnablePatch,
  buildPrivacyTierPatch,
  buildWinAppEntry,
  computeSimpleDiff,
  evaluateHookActionResult,
  filterDiscoveredApps,
  formatAnnouncerError,
  formatQuietRemaining,
  getCliStatusMeta,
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
  type AnnouncerCommand,
  type AnnouncerState,
} from '../src/types/announcer.ts';

test('v2 协议对齐：7 款 CLI（WorkBuddy 置顶）、desktop_mode_enabled 默认开启与补丁白名单', () => {
  assert.deepEqual(
    [...ANNOUNCER_CLI_IDS],
    ['codebuddy', 'workbuddy', 'workbuddy_ai', 'codex', 'antigravity', 'claude', 'dsh'],
  );
  assert.equal(ANNOUNCER_CLI_DISPLAY_ORDER[0], 'workbuddy');
  assert.equal(ANNOUNCER_CLI_DISPLAY_ORDER[1], 'workbuddy_ai');
  assert.equal(ANNOUNCER_CLI_META.workbuddy.configHint, '~/.workbuddy/settings.json');
  assert.equal(ANNOUNCER_CLI_META.workbuddy_ai.configHint, '~/.workbuddy-ai/settings.json');
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.desktop_mode_enabled, true);
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.version, 2);
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.idle_defer_enabled, false);
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.idle_pause_secs, 2);
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.merge_window_secs, 1);
  assert.equal(DEFAULT_ANNOUNCER_CONFIG.cooldown_secs, 5);
  const feishu = DEFAULT_ANNOUNCER_CONFIG.win_notify_apps.find((a) => a.app_id === 'Feishu');
  assert.ok(feishu?.aumid_candidates.includes('com.electron.Feishu'));

  assert.deepEqual(buildMasterEnablePatch(true, false), { enabled: true, desktop_mode_enabled: true });
  assert.deepEqual(buildMasterEnablePatch(true, true), { enabled: true });
  assert.deepEqual(buildMasterEnablePatch(false, false), { enabled: false });

  assert.equal(ANNOUNCER_PATCH_FIELDS.includes('version' as never), false);
  assert.equal(ANNOUNCER_PATCH_FIELDS.includes('revision' as never), false);
  assert.equal(ANNOUNCER_PATCH_FIELDS.length, 18);

  const cleaned = sanitizeAnnouncerPatch({
    enabled: true,
    version: 99,
    revision: 42,
    unknown_key: 'bad',
    webhook_token: '   ',
    verbosity: 'brief',
  });
  assert.deepEqual(cleaned, { enabled: true, verbosity: 'brief' });
  assert.throws(() => sanitizeAnnouncerPatch({ revision: 1, version: 1 }), /announcer_invalid_patch/);
  assert.throws(() => sanitizeAnnouncerPatch({ webhook_token: '' }), /announcer_invalid_patch/);
});

test('10 款桌面预设分层隐私默认 allow_cloud_tts=true，自动发现应用去重过滤', () => {
  const apps = DEFAULT_ANNOUNCER_CONFIG.win_notify_apps;
  assert.equal(apps.length, 10);
  for (const app of apps) {
    assert.equal(app.allow_cloud_tts, true, `${app.display_name} 应默认沿用当前搭档音色`);
  }

  for (const id of ['Weixin', 'MSTeams_8wekyb3d8bbwe!MSTeams', 'QQ', 'Feishu', 'DingTalk']) {
    const app = apps.find((a) => a.app_id === id);
    assert.ok(app, `缺少 IM 预设 ${id}`);
    assert.equal(app.mode, 'source_count_only');
    assert.equal(app.allow_cloud_summary, false);
  }
  for (const id of [
    'WorkBuddy.WorkBuddy',
    'WorkBuddy.WorkBuddyAI',
    'OpenAI.Codex_2p2nqsd0c76g0!App',
    'com.stablyai.orca',
    'Facebook.Muse_8xx8rvfyw5nnt!App',
  ]) {
    const app = apps.find((a) => a.app_id === id);
    assert.ok(app, `缺少 AI 工具预设 ${id}`);
    assert.equal(app.mode, 'summary_with_body');
    assert.equal(app.allow_cloud_summary, true);
  }

  assert.deepEqual(buildPrivacyTierPatch('source_count_only'), {
    mode: 'source_count_only',
    allow_cloud_summary: false,
  });
  assert.deepEqual(buildPrivacyTierPatch('summary_with_body'), {
    mode: 'summary_with_body',
    allow_cloud_summary: true,
  });

  const custom = buildWinAppEntry('com.slack.Slack', 'Slack', apps, 'com.slack.Slack');
  assert.equal(custom.mode, 'source_count_only');
  assert.equal(custom.allow_cloud_summary, false);
  assert.equal(custom.allow_cloud_tts, true);

  assert.throws(() => buildWinAppEntry('weixin', '重复微信', apps), /announcer_invalid_win_app/);

  const prev = [{ ...apps[0], learned_aumid: 'Tencent.Weixin_123' }];
  const next = [{ ...apps[0], mode: 'summary_with_body' as const, learned_aumid: null }];
  assert.equal(applyWinNotifyAppsPreserveLearned(next, prev)[0].learned_aumid, 'Tencent.Weixin_123');

  const discovered = filterDiscoveredApps(
    [
      { aumid: 'Weixin', display_name: '微信' },
      { aumid: 'D:\\program\\Weixin\\Weixin.exe', display_name: '微信路径' },
      { aumid: 'com.slack.Slack', display_name: 'Slack' },
      { aumid: 'com.slack.Slack', display_name: 'Slack 重复' },
      { aumid: 'com.squirrel.Discord.Discord', display_name: 'Discord' },
    ],
    apps,
  );
  assert.deepEqual(
    discovered.map((d) => d.display_name),
    ['Slack', 'Discord'],
  );
});

test('一键挂载闭环严格走 preview_id 并校验 hook_results.ok', async () => {
  const calls: AnnouncerCommand[] = [];
  const base = structuredClone(DEFAULT_ANNOUNCER_STATE);

  const okRes = await runOneClickCliMount('codex', async (cmd) => {
    calls.push(cmd);
    if (cmd.cmd === 'announcer_preview_hook_install') {
      return {
        announcer: {
          ...base,
          hook_previews: [
            {
              cli_id: 'codex',
              preview_id: 'prev-123',
              state: 'not_installed',
              files: [],
              notes: [],
              can_apply: true,
              error: null,
            },
          ],
        },
      };
    }
    return {
      announcer: {
        ...base,
        hook_results: [
          {
            cli_id: 'codex',
            action: 'apply',
            ok: true,
            changed: true,
            message: 'ok',
            state: 'pending_trust',
            at_ms: 1000,
          },
        ],
      },
    };
  });
  assert.equal(okRes.ok, true);
  assert.match(okRes.text, /\/hooks/);
  assert.deepEqual(calls, [
    { cmd: 'announcer_preview_hook_install', payload: { cli_id: 'codex' } },
    { cmd: 'announcer_apply_hook_install', payload: { cli_id: 'codex', preview_id: 'prev-123' } },
  ]);

  // 缺 preview_id 或 can_apply=false 时严禁继续调 apply
  const blockedCalls: AnnouncerCommand[] = [];
  const blockedRes = await runOneClickCliMount('claude', async (cmd) => {
    blockedCalls.push(cmd);
    return {
      announcer: {
        ...base,
        hook_previews: [
          {
            cli_id: 'claude',
            preview_id: null,
            state: 'not_installed',
            files: [],
            notes: [],
            can_apply: false,
            error: 'hook_relay_missing',
          },
        ],
      },
    };
  });
  assert.equal(blockedRes.ok, false);
  assert.match(blockedRes.text, /gamemate-hook-relay\.exe/);
  assert.equal(blockedCalls.length, 1);

  // apply 返回 Ok 但 hook_results.ok === false 时严禁误报成功
  const staleRes = await runOneClickCliMount('workbuddy', async (cmd) => {
    if (cmd.cmd === 'announcer_preview_hook_install') {
      return {
        announcer: {
          ...base,
          hook_previews: [
            {
              cli_id: 'workbuddy',
              preview_id: 'prev-wb',
              state: 'not_installed',
              files: [],
              notes: [],
              can_apply: true,
              error: null,
            },
          ],
        },
      };
    }
    return {
      announcer: {
        ...base,
        hook_results: [
          {
            cli_id: 'workbuddy',
            action: 'apply',
            ok: false,
            changed: false,
            message: 'preview_stale',
            state: 'not_installed',
            at_ms: 2000,
          },
        ],
      },
    };
  });
  assert.equal(staleRes.ok, false);
  assert.equal(staleRes.kind, 'error');
  assert.match(staleRes.text, /预览已过期/);
});

test('CLI 图标卡徽章准确区分未安装、未开启、待信任、已开启与已收到', () => {
  assert.equal(getCliStatusMeta('not_installed').label, '未发现');
  assert.equal(getCliStatusMeta('pending_trust').label, '待信任');
  assert.equal(getCliStatusMeta('configured').label, '已配置');
  assert.equal(getCliStatusMeta('receiving').label, '已收到');

  const missing = { cli_id: 'claude' as const, state: 'not_installed' as const, detail: '未检测到 Claude Code', hook_path: null, last_event_at_ms: null };
  assert.equal(isCliMissingOnDisk(missing), true);
  assert.deepEqual(getSimpleCliCardBadge(missing), { label: '未安装', variant: 'neutral', isOn: false, isMissing: true });

  const installedOff = { cli_id: 'workbuddy_ai' as const, state: 'not_installed' as const, detail: '尚未安装', hook_path: '~/.workbuddy-ai/settings.json', last_event_at_ms: null };
  assert.equal(isCliMissingOnDisk(installedOff), false);
  assert.equal(getSimpleCliCardBadge(installedOff).label, '未开启');

  const dshOff = { cli_id: 'dsh' as const, state: 'not_installed' as const, detail: '未生成 DSH overlay', hook_path: null, last_event_at_ms: null };
  assert.equal(isCliMissingOnDisk(dshOff), false);

  assert.equal(getSimpleCliCardBadge({ ...installedOff, state: 'configured' }).label, '已开启');
  assert.equal(getSimpleCliCardBadge({ ...installedOff, state: 'pending_trust' }).label, '待信任');
  assert.equal(getSimpleCliCardBadge({ ...installedOff, state: 'receiving' }).label, '已收到');
});

test('Windows 通知 allowed 空样本诚实提示、错误码兼容与防旧 revision 回退', () => {
  const emptyAllowed = {
    permission: 'allowed' as const,
    hresult: null,
    snapshot_fallback: true,
    snapshot_last_count: 2,
    snapshot_last_at_ms: null,
    subscription_active: true,
    observed_sources: [],
    detail: '',
  };
  const summary = getWinNotifyPermissionSummary(emptyAllowed);
  assert.equal(summary.needsHonestEmptyNotice, true);
  assert.match(summary.message, /尚未观测到真实通知样本/);
  assert.doesNotMatch(summary.message, /已开始接收/);

  const rows = getWinNotifyDiagnosticRows(emptyAllowed);
  assert.match(rows[1].summary, /0\.7 秒/);
  assert.match(rows[1].summary, /1\.5 秒/);
  assert.doesNotMatch(rows[1].summary, /1\.2 秒/);
  assert.doesNotMatch(rows[1].summary, /6 秒/);

  assert.equal(isSimulatedRecord({ simulated: true }), true);
  assert.equal(maskWebhookTokenDisplay(true), '已安全加密保存（隐藏）');
  assert.equal(isRevisionConflictError('revision_conflict'), true);
  assert.equal(isRevisionConflictError('announcer_revision_conflict'), true);
  assert.match(ANNOUNCER_ERROR_MESSAGES.get('persist_failed') ?? '', /落盘失败/);
  assert.match(ANNOUNCER_ERROR_MESSAGES.get('not_running') ?? '', /语音伴随|桌面模式/);
  assert.match(ANNOUNCER_ERROR_MESSAGES.get('quiet') ?? '', /安静窗口|静音/);
  assert.match(ANNOUNCER_ERROR_MESSAGES.get('pvp_protection') ?? '', /PvP|战斗/);
  assert.match(formatAnnouncerError('symlink_rejected'), /符号链接/);

  const rev5: AnnouncerState = { ...structuredClone(DEFAULT_ANNOUNCER_STATE), revision: 5 };
  const rev4: AnnouncerState = { ...structuredClone(DEFAULT_ANNOUNCER_STATE), revision: 4 };
  assert.equal(acceptAnnouncerState(rev5, rev4), rev5);
  assert.equal(resolveConflictRefreshNotice(false).kind, 'error');
  assert.doesNotMatch(resolveConflictRefreshNotice(false).text, /已自动刷新/);
  assert.deepEqual(buildAnnouncerTestSpeakCommand(), { cmd: 'announcer_test_speak', payload: {} });
  assert.equal(evaluateHookActionResult(DEFAULT_ANNOUNCER_STATE, 'codex', 'remove', 'Codex CLI').kind, 'warning');
  assert.ok(computeSimpleDiff('{\n  "a": 1\n}', '{\n  "a": 2\n}').some((l) => l.kind === 'add'));
  assert.equal(formatQuietRemaining(Date.now() + 30 * 60 * 1000).active, true);
  assert.equal(validateTimingDraft({ idle_pause_secs: 5, approval_reminder_secs: 60, cooldown_secs: 20, merge_window_secs: 3, event_ttl_secs: 120 }), null);
  assert.equal(isWinNotifyRequestEligible({
    ...DEFAULT_ANNOUNCER_STATE,
    config: { ...DEFAULT_ANNOUNCER_CONFIG, enabled: true, desktop_mode_enabled: true, win_notify_enabled: true },
  }), true);
});

test('AnnouncerPanel v2 SSR：默认收起高级区，展开后展示诚实诊断、脱敏令牌与 [模拟] 标记', async (t) => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { AnnouncerPanel } = await server.ssrLoadModule('/src/components/AnnouncerPanel.tsx');

  const now = Date.now();
  const fixtureStatus = {
    announcer: {
      ...structuredClone(DEFAULT_ANNOUNCER_STATE),
      revision: 3,
      quiet_active: true,
      effective_verbosity: 'muted' as const,
      config: {
        ...structuredClone(DEFAULT_ANNOUNCER_CONFIG),
        revision: 3,
        enabled: true,
        desktop_mode_enabled: true,
        win_notify_enabled: true,
        webhook_token: '',
        quiet_until: now + 20 * 60 * 1000,
      },
      webhook: {
        enabled: true,
        running: true,
        port: 18765,
        url: 'http://127.0.0.1:18765/v1/announcer/event',
        token_configured: true,
        last_error: null,
      },
      cli_statuses: [
        { cli_id: 'workbuddy' as const, state: 'configured' as const, detail: '已配置', hook_path: '~/.workbuddy/settings.json', last_event_at_ms: null },
        { cli_id: 'workbuddy_ai' as const, state: 'not_installed' as const, detail: '尚未安装', hook_path: '~/.workbuddy-ai/settings.json', last_event_at_ms: null },
        { cli_id: 'codebuddy' as const, state: 'receiving' as const, detail: '已收到事件', hook_path: '~/.codebuddy/settings.json', last_event_at_ms: now },
        { cli_id: 'codex' as const, state: 'pending_trust' as const, detail: '待 /hooks 审阅信任', hook_path: '~/.codex/hooks.json', last_event_at_ms: null },
        { cli_id: 'antigravity' as const, state: 'not_installed' as const, detail: '尚未安装', hook_path: '~/.gemini/config/hooks.json', last_event_at_ms: null },
        { cli_id: 'claude' as const, state: 'not_installed' as const, detail: '未检测到 Claude Code', hook_path: null, last_event_at_ms: null },
        { cli_id: 'dsh' as const, state: 'not_installed' as const, detail: '未生成 DSH overlay', hook_path: null, last_event_at_ms: null },
      ],
      win_notify: {
        permission: 'allowed' as const,
        hresult: null,
        snapshot_fallback: false,
        snapshot_last_count: 0,
        snapshot_last_at_ms: now,
        subscription_active: true,
        observed_sources: [],
        discovered_apps: [{ aumid: 'com.slack.Slack', display_name: 'Slack' }],
        detail: '',
      },
      history: [
        {
          id: 'sim-1',
          at_ms: now,
          source_kind: 'test',
          source_id: 'test',
          category: 'approval' as const,
          action: 'test_spoken',
          summary: '测试播报：审批请求在等你确认。',
          simulated: true,
          count: 1,
        },
      ],
    },
  };

  // 默认收起：只呈现极简主控 + 7 AI 图标卡 + 10 桌面图标卡 + 自动发现卡片
  const collapsedHtml = renderToStaticMarkup(
    createElement(AnnouncerPanel, {
      status: fixtureStatus,
      onCommand: async () => fixtureStatus,
      skipInitialFetch: true,
    }),
  );
  assert.match(collapsedHtml, /开启 AI 播报官/);
  assert.match(collapsedHtml, /试听一句/);
  assert.match(collapsedHtml, /立刻恢复/);
  assert.match(collapsedHtml, /一键开启全部已装 AI/);
  assert.match(collapsedHtml, /前后台实时提醒/);
  assert.ok(collapsedHtml.indexOf('data-cli-card="workbuddy"') < collapsedHtml.indexOf('data-cli-card="codebuddy"'));
  assert.match(collapsedHtml, /仅提醒有新消息/);
  assert.match(collapsedHtml, /口语概括内容/);
  assert.match(collapsedHtml, /本机自动发现的其他软件/);
  assert.match(collapsedHtml, /Slack/);
  assert.match(collapsedHtml, /\+ 一键添加/);
  assert.match(collapsedHtml, /高级设置与诊断/);
  const [simplePart, advancedPart] = collapsedHtml.split('aria-label="高级设置与诊断"');
  assert.ok(simplePart && advancedPart);
  assert.doesNotMatch(simplePart, />MSTeams_8wekyb3d8bbwe/);
  assert.doesNotMatch(simplePart, /允许云端 TTS/);
  assert.doesNotMatch(simplePart, /已获系统权限，尚未观测到真实通知样本/);
  assert.doesNotMatch(simplePart, /已开始接收/);
  assert.match(advancedPart, /aria-expanded="false"/);

  // 展开高级设置与诊断：诚实诊断、脱敏令牌、[模拟] 历史、离线语音切换全部就绪
  const expandedHtml = renderToStaticMarkup(
    createElement(AnnouncerPanel, {
      status: fixtureStatus,
      onCommand: async () => fixtureStatus,
      skipInitialFetch: true,
      defaultAdvancedOpen: true,
    }),
  );
  assert.match(expandedHtml, /aria-expanded="true"/);
  assert.match(expandedHtml, /已获系统权限，尚未观测到真实通知样本/);
  assert.doesNotMatch(expandedHtml, /已开始接收/);
  assert.match(expandedHtml, /允许云端 TTS/);
  assert.match(expandedHtml, /\[模拟\]/);
  assert.match(expandedHtml, /已安全加密保存（隐藏）/);
  assert.match(expandedHtml, /生成新随机令牌/);
  assert.match(expandedHtml, /手动输入 AUMID 添加/);
});

test('coreBridge 浏览器预览 mock 支持 7 CLI、10 预设、discovered_apps 与一次性 preview_id', async (t) => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { dispatchCoreCommand } = await server.ssrLoadModule('/src/services/coreBridge.ts');

  const initial = await dispatchCoreCommand({ cmd: 'announcer_get_state' });
  assert.equal(initial.announcer.cli_statuses.length, 7);
  assert.equal(initial.announcer.config.win_notify_apps.length, 10);
  assert.ok(initial.announcer.win_notify.discovered_apps.length >= 1);

  const preview = await dispatchCoreCommand({
    cmd: 'announcer_preview_hook_install',
    payload: { cli_id: 'workbuddy_ai' },
  });
  const pv = preview.announcer.hook_previews.find((p: { cli_id: string }) => p.cli_id === 'workbuddy_ai');
  assert.ok(pv.preview_id);

  const applied = await dispatchCoreCommand({
    cmd: 'announcer_apply_hook_install',
    payload: { cli_id: 'workbuddy_ai', preview_id: pv.preview_id },
  });
  const res1 = applied.announcer.hook_results.find((r: { cli_id: string; action: string }) => r.cli_id === 'workbuddy_ai' && r.action === 'apply');
  assert.equal(res1.ok, true);

  // 一次性 preview_id 重放必须失败并报 preview_required / preview_stale
  const replayed = await dispatchCoreCommand({
    cmd: 'announcer_apply_hook_install',
    payload: { cli_id: 'workbuddy_ai', preview_id: pv.preview_id },
  });
  const res2 = replayed.announcer.hook_results.find((r: { cli_id: string; action: string }) => r.cli_id === 'workbuddy_ai' && r.action === 'apply');
  assert.equal(res2.ok, false);

  const tested = await dispatchCoreCommand(buildAnnouncerTestSpeakCommand({ sample_kind: 'approval' }));
  assert.equal(tested.announcer.last_spoken.simulated, true);

  const rev = tested.announcer.revision;
  const withToken = await dispatchCoreCommand({
    cmd: 'announcer_update_config',
    payload: { expected_revision: rev, patch: { webhook_token: 'strong-demo-token-12345678' } },
  });
  assert.equal(withToken.announcer.config.webhook_token, '');
  assert.equal(withToken.announcer.webhook.token_configured, true);

  await assert.rejects(
    () => dispatchCoreCommand({
      cmd: 'announcer_update_config',
      payload: { expected_revision: rev, patch: { verbosity: 'brief' } },
    }),
    (err: unknown) => err === 'revision_conflict',
  );
});

test('ExtensionsPanel 小黑盒隔离：isHeyboxRuntime() 隐藏 AI 播报官入口并阻断 ?gm_ext=announcer，桌面端正常展示', async (t) => {
  const server = await createServer({
    root: fileURLToPath(new URL('..', import.meta.url)),
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { ExtensionsPanel } = await server.ssrLoadModule('/src/components/ExtensionsPanel.tsx');
  const { setHeyboxHostMode, isHeyboxMiniappHost } = await server.ssrLoadModule('/src/services/coreBridge.ts');

  const statusFixture = {
    advanced_settings: {},
    mcp_statuses: [],
    announcer: structuredClone(DEFAULT_ANNOUNCER_STATE),
  };
  const props = {
    onSongs: () => {},
    status: statusFixture,
    onSaveSettings: async () => true,
    onMediaCommand: async () => true,
    onAgentCommand: async () => true,
    onMcpCommand: async () => true,
    onAnnouncerCommand: async () => statusFixture,
  };

  // 1) 普通桌面端：正常展示「AI 播报官」卡片
  setHeyboxHostMode(false);
  assert.equal(isHeyboxMiniappHost(), false);
  const desktopHtml = renderToStaticMarkup(createElement(ExtensionsPanel, props));
  assert.match(desktopHtml, /AI 播报官/);
  assert.match(desktopHtml, /听歌与电台/);
  assert.match(desktopHtml, /外部 AI 帮手/);

  // 2) 小黑盒运行时：隐藏「AI 播报官」卡片并阻断 ?gm_ext=announcer 直达
  const prevWindow = (globalThis as { window?: unknown }).window;
  (globalThis as { window?: unknown }).window = { location: { search: '?gm_ext=announcer' } };
  try {
    setHeyboxHostMode(true);
    assert.equal(isHeyboxMiniappHost(), true);
    const heyboxHtml = renderToStaticMarkup(createElement(ExtensionsPanel, props));
    assert.doesNotMatch(heyboxHtml, /AI 播报官/);
    assert.doesNotMatch(heyboxHtml, /开启 AI 播报官/);
    assert.match(heyboxHtml, /听歌与电台/);
    assert.match(heyboxHtml, /外部 AI 帮手/);
  } finally {
    setHeyboxHostMode(false);
    if (prevWindow === undefined) {
      delete (globalThis as { window?: unknown }).window;
    } else {
      (globalThis as { window?: unknown }).window = prevWindow;
    }
  }
});
