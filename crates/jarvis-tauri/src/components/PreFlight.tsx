//! 启动准备助手与独立报告窗共用准备状态。

import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import {
  Badge,
  Button,
  Card,
  Divider,
  HStack,
  Heading,
  ProgressBar,
  Text,
  TextInput,
  Token,
  VStack,
} from '@astryxdesign/core';
import { modelDownloadActive, subscribeModelDownload, fetchSystemReadings, openPreparationReport, type ApiKeyProvider } from '../services/coreBridge';
import { PREPARATION_QUESTION_LIMIT, type usePreparationChat } from '../services/preparationChat';
import { isCoreRuntimeConnected } from '../services/coreBridge';
import { useDraftNavigation } from './SettingsPanels';
import { MicrophoneCheck } from './MicrophoneCheck';
import type {
  LocalAsrKind,
  ModelDownloadFinished,
  ModelDownloadProgress,
  SnapshotStatus,
} from '../types/protocol';
import { localAsrKind } from '../types/protocol';

type BadgeVariant = 'success' | 'warning' | 'error' | 'neutral' | 'info';

const ASR_BADGE: Record<LocalAsrKind, { label: string; variant: BadgeVariant }> = {
  ready: { label: '就绪', variant: 'success' },
  spawning: { label: '加载中', variant: 'info' },
  disabled: { label: '已关闭', variant: 'neutral' },
  worker_missing: { label: '组件缺失', variant: 'error' },
  model_missing: { label: '待下载', variant: 'warning' },
  interpreter_missing: { label: '组件缺失', variant: 'error' },
  model_downloading: { label: '下载中', variant: 'info' },
  model_verifying: { label: '校验中', variant: 'info' },
  model_corrupted: { label: '校验失败', variant: 'error' },
  start_failed: { label: '启动失败', variant: 'error' },
  crashed: { label: '已退出', variant: 'warning' },
};

function formatSize(bytes: number): string {
  if (bytes <= 0) return '0 MB';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function formatEta(secs: number): string {
  if (secs <= 0 || !Number.isFinite(secs)) return '—';
  if (secs < 60) return `${Math.round(secs)} 秒`;
  return `${Math.floor(secs / 60)} 分 ${Math.round(secs % 60)} 秒`;
}

export interface PreFlightProps {
  status: SnapshotStatus;
  chat?: ReturnType<typeof usePreparationChat>;
  onCheckResult?: (phase: string) => void;
  isDesktop: boolean;
  onProbeLocalAsr: () => Promise<void>;
  onStartModelDownload: () => Promise<void>;
  onPauseModelDownload: () => void;
  onImportModel: () => Promise<string | null>;
  onUseFreeVoice: () => Promise<boolean>;
  onOpenApiKey: (provider: ApiKeyProvider) => void;
  onOpenModels: () => void;
  onPrepareTelemetry: () => Promise<string | null>;
  onSelectLauncher: () => void;
  onOpenModDownload: () => void;
  onOpenModPackage: () => void;
  onEnterDeck?: () => void;
  onCloseReport?: () => void;
  /** 对话模型 Key 直接在本页保存（复用 update_advanced_settings，不走新接口）。 */
  onSaveApiKey: (key: string) => Promise<boolean>;
}

/* ── 系统读数：全部由后端 system_readings 命令实测（电源 / 供电 / 内存 / 磁盘 / 屏幕）── */

type SysState = 'good' | 'warn' | 'fail' | 'skip' | 'checking';

interface SysCheck {
  id: string;
  label: string;
  state: SysState;
  value: string;
  detail?: string;
}

const SYS_BADGE: Record<SysState, { label: string; variant: BadgeVariant }> = {
  good: { label: '正常', variant: 'success' },
  warn: { label: '建议', variant: 'warning' },
  fail: { label: '待处理', variant: 'error' },
  skip: { label: '未读取', variant: 'neutral' },
  checking: { label: '检测中', variant: 'info' },
};

const SYS_ITEMS: { id: string; label: string }[] = [
  { id: 'power_plan', label: '电源计划' },
  { id: 'power_source', label: '供电方式' },
  { id: 'memory', label: '内存' },
  { id: 'disk', label: '磁盘空间' },
  { id: 'display', label: '屏幕与限帧' },
];

const CHECKING_SYSTEM: SysCheck[] = SYS_ITEMS.map((c) => ({ ...c, state: 'checking' as const, value: '…' }));

/* ── 助手 ── */

const QUICK_ASKS = ['我还缺什么？', '法环 Mod 怎么装？', '画面帧数怎么优化？'];

export function PreFlight({
  status,
  chat,
  isDesktop, onCheckResult,
  onProbeLocalAsr,
  onStartModelDownload,
  onPauseModelDownload,
  onImportModel,
  onUseFreeVoice,
  onOpenApiKey,
  onOpenModels,
  onPrepareTelemetry,
  onSelectLauncher,
  onOpenModDownload,
  onOpenModPackage,
  onEnterDeck,
  onCloseReport,
  onSaveApiKey,
}: PreFlightProps) {
  /* 语音识别 / 模型下载（自 FirstRunSetup 合并） */
  const [probing, setProbing] = useState(false);
  const [voiceSaving, setVoiceSaving] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const [starting, setStarting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [keySaving, setKeySaving] = useState(false);
  const [keyInput, setKeyInput] = useState('');
  const [keyError, setKeyError] = useState<string | null>(null);
  const [editingKey, setEditingKey] = useState(false);
  const [telemetryNotice, setTelemetryNotice] = useState<string | null>(null);
  const [telemetryError, setTelemetryError] = useState<string | null>(null);
  const [showManual, setShowManual] = useState(false);
  const [importNotice, setImportNotice] = useState<string | null>(null);
  const [downloadNotice, setDownloadNotice] = useState<string | null>(null);
  const [progress, setProgress] = useState<ModelDownloadProgress | null>(null);
  const [paused, setPaused] = useState(false);

  const [sysChecks, setSysChecks] = useState<SysCheck[]>(CHECKING_SYSTEM);
  const [openingReport, setOpeningReport] = useState(false);
  const [reportError, setReportError] = useState<string | null>(null);
  const chatEndRef = useRef<HTMLDivElement | null>(null);

  const asr = status.local_asr;
  const api = status.advanced_settings.api;
  const cloudOnly = api.asr_mode === 'cloud_only';
  const kind = cloudOnly ? 'disabled' : localAsrKind(asr?.state);
  const asrBadge = cloudOnly
    ? { label: api.asr_api_key_configured ? '仅云端 · Key 已保存' : '仅云端 · 待配置 Key', variant: api.asr_api_key_configured ? 'info' : 'warning' } as const
    : ASR_BADGE[kind] ?? ASR_BADGE.worker_missing;
  const downloading = kind === 'model_downloading' || kind === 'model_verifying';
  const needDownload = kind === 'model_missing' || kind === 'model_corrupted' || kind === 'worker_missing';
  const percent =
    progress && progress.overall_total > 0
      ? Math.min(100, Math.round((progress.overall_received / progress.overall_total) * 1000) / 10)
      : 0;

  useEffect(() => {
    if (!isDesktop) return;
    let cancelled = false;
    void modelDownloadActive().then((active) => {
      if (!cancelled && active) setStarting(true);
    }, () => {});
    return () => {
      cancelled = true;
    };
  }, [isDesktop]);

  const finishHandler = useRef<(f: ModelDownloadFinished) => void>(() => {});
  finishHandler.current = (finished) => {
    setStarting(false);
    setPaused(false);
    setProgress(null);
    setDownloadNotice(finished.message);
  };

  useEffect(() => {
    if (!isDesktop) return;
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void subscribeModelDownload(
      (next) => setProgress(next),
      (finished) => finishHandler.current(finished),
    ).then((off) => {
      if (disposed) off();
      else unlisten = off;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [isDesktop]);

  const apiKeyReady = api.api_key_configured;
  const chatProvider = api.base_url === 'https://api.siliconflow.cn/v1' ? 'siliconflow' : 'deepseek';
  const chatProviderLabel = chatProvider === 'siliconflow' ? '硅基流动' : 'DeepSeek';
  const usingEdge = api.tts_provider === 'edge-tts';
  const usingWindowsVoice = api.tts_provider === 'local-sapi';
  const ttsReady = usingEdge || usingWindowsVoice || api.tts_api_key_configured;
  const telemetryReady =
    (status.env_health?.mod_launcher_ready ?? false) && (status.env_health?.mod_dll_ready ?? false);
  const showFailExits = kind === 'model_corrupted' || kind === 'start_failed' || kind === 'crashed';
  const asrHasFault = showFailExits || kind === 'worker_missing' || kind === 'interpreter_missing';

  // 首次进入自动扫一遍系统读数（后端实测）。
  useEffect(() => {
    let disposed = false;
    void fetchSystemReadings().then((readings) => {
      if (!disposed) setSysChecks(readings);
    });
    return () => {
      disposed = true;
    };
  }, []);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [chat?.turns, chat?.thinking]);

  /* 待办汇总 */
  const todos = useMemo(() => {
    const list: { label: string; fail: boolean }[] = [];
    if (!apiKeyReady) list.push({ label: '对话模型 Key', fail: true });
    if (cloudOnly && !api.asr_api_key_configured)
      list.push({ label: '云端语音识别 Key', fail: true });
    if (needDownload) list.push({ label: '语音模型下载', fail: false });
    if (asrHasFault)
      list.push({ label: '语音组件修复', fail: true });
    if (!ttsReady) list.push({ label: '语音声线', fail: false });
    if (!telemetryReady) list.push({ label: '法环 Mod（可选）', fail: false });
    const powerPlan = sysChecks.find((c) => c.id === 'power_plan');
    const powerSource = sysChecks.find((c) => c.id === 'power_source');
    const disk = sysChecks.find((c) => c.id === 'disk');
    if (powerPlan?.state === 'warn') list.push({ label: '电源计划切平衡以上', fail: false });
    if (powerSource?.state === 'warn') list.push({ label: '插电游玩', fail: false });
    if (disk?.state === 'fail') list.push({ label: '清理数据盘空间', fail: true });
    else if (disk?.state === 'warn') list.push({ label: '磁盘空间偏紧', fail: false });
    return list;
  }, [apiKeyReady, cloudOnly, api.asr_api_key_configured, needDownload, asrHasFault, ttsReady, telemetryReady, sysChecks]);

  const summaryText = useMemo(() => {
    if (downloading) return kind === 'model_verifying' ? '正在校验语音模型' : `语音模型下载中 · ${percent}%`;
    const fails = todos.filter((t) => t.fail).length;
    if (todos.length === 0) return '全部就绪，可以开玩了。';
    return fails > 0 ? `${fails} 项必须处理，${todos.length - fails} 项建议。` : `${todos.length} 项建议，不挡开玩。`;
  }, [todos, downloading, kind, percent]);

  /* 助手规则应答 */
  function assistantReply(question: string): string | null {
    const q = question.trim();
    if (/装了.{0,6}(什么|哪些)|(什么|哪些).{0,4}mod/i.test(q) && /mod|遥测/i.test(q)) {
      return telemetryReady
        ? '已检测到 Mod Engine 2 和 GameMate 法环遥测组件的就绪状态。其他 Mod 需要看你自己的 Mod 列表。'
        : '还没有检测到就绪的法环遥测配置。其他 Mod 需要看你自己的 Mod 列表。';
    }
    if (/\bmod\b|遥测|启动.{0,6}法环|法环.{0,6}(离线|启动|安装)/i.test(q)) {
      return telemetryReady
        ? '法环 Mod 已就绪。想用遥测，从主台游戏启动台选「启动离线伴随」；联机直接用 Steam 正常启动。'
        : '想用法环离线遥测，点「查看报告」，在「法环实时遥测」卡点「一键准备」。完成后从主台游戏启动台进入离线伴随。联机直接用 Steam 正常启动。';
    }
    if (/我(还)?(缺|差)什么|缺什么配置|待办|体检结果/.test(q)) {
      if (todos.length === 0) return '看了一遍：该装的都装齐了，直接开玩。';
      const must = todos.filter((t) => t.fail).map((t) => `「${t.label}」`);
      const rest = todos.filter((t) => !t.fail).map((t) => `「${t.label}」`);
      let text = '';
      if (must.length) text += `必须处理的：${must.join('、')}。`;
      if (rest.length) text += `${must.length ? '另外还有' : '建议处理'}：${rest.join('、')}。`;
      text += '都在下面的报告里，点开就能办。';
      return text;
    }
    if (/帧数|帧率|刷新率|限帧/.test(q)) {
      const display = sysChecks.find((c) => c.id === 'display');
      const power = sysChecks.find((c) => c.id === 'power_plan');
      let text = display?.state === 'good'
        ? `检测到 ${display.value}。游戏实际帧数要看游戏内的帧数显示。`
        : display?.state === 'checking'
          ? '正在读取主屏刷新率，稍后再问。'
          : '这次没读到主屏刷新率，可以在 Windows 的高级显示设置里确认。';
      if (power?.state === 'warn') text += ` 当前使用${power.value}，可以切到平衡模式后观察游戏帧数。`;
      return text;
    }
    if (/(对话|大模型|deepseek).{0,6}(key|密钥)|(key|密钥).{0,6}(对话|配置)/i.test(q)) {
      return apiKeyReady
        ? '对话 Key 已配好，直接开聊就行。'
        : '缺对话模型 Key——没有它 AI 说不了话。展开报告，第一张卡里贴上 Key 或点链接去拿。';
    }
    if (/语音组件|语音模型|语音识别|语音合成|声线.(好|可)用/.test(q)) {
      if (cloudOnly && !api.asr_api_key_configured)
        return '去「模型与语音」填写云端语音识别 Key，使用仅云端识别无需下载模型。';
      if (cloudOnly)
        return '已保存云端语音识别 Key，开启语音伴随后可说一句测试转写。';
      if (needDownload) return '本地语音还差一个 229 MB 的模型，报告里点「下载语音模型」即可，可暂停续传。';
      if (kind !== 'ready' && kind !== 'disabled') return '语音组件有点问题，报告里有修复提示。';
      return ttsReady ? '语音没问题，识别和发声都就绪了。' : '发声还没配声线，先用免费音色顶着也行，报告里一键切换。';
    }
    return null;
  }

  function sendQuestion(text: string) {
    const q = text.trim();
    if (!chat || !q || chat.thinking || q.length > PREPARATION_QUESTION_LIMIT) return;
    const report: [string, string][] = sysChecks.map(({ label, state, value }) => [
      label, state === 'checking' ? '检测中' : value,
    ]);
    report.push(
      ['法环遥测', telemetryReady ? '已检测到配套组件就绪' : '未检测到组件就绪'],
      ['语音识别', asrBadge.label],
      ['语音合成', ttsReady ? '已配置' : '未配置'],
      ['启动准备待办', todos.map(({ label }) => label).join('、') || '暂无'],
    );
    void chat.send(q, isDesktop, report, () => assistantReply(q));
  }

  async function handleOpenReport() {
    setReportError(null);
    setOpeningReport(true);
    try {
      await openPreparationReport();
    } catch (error) {
      setReportError(typeof error === 'string' ? error
        : error instanceof Error ? error.message : '无法打开报告小窗，请重试。');
    } finally {
      setOpeningReport(false);
    }
  }

  /* 报告内各卡的处理函数（自 FirstRunSetup 平移） */
  async function handleProbe() {
    setProbing(true);
    try {
      await onProbeLocalAsr();
    } finally {
      setProbing(false);
    }
  }

  async function handleDownload() {
    setDownloadNotice(null);
    setStarting(true);
    setPaused(false);
    try {
      await onStartModelDownload();
    } catch {
      setStarting(false);
      setDownloadNotice('无法开始下载，改用离线导入。');
    }
  }

  function handlePause() {
    setPaused(true);
    setStarting(false);
    onPauseModelDownload();
    setDownloadNotice('已暂停，点继续从断点续传。');
  }

  async function handleImport() {
    setImporting(true);
    setImportNotice(null);
    try {
      const notice = await onImportModel();
      if (notice) setImportNotice(notice);
    } catch (error) {
      setImportNotice(typeof error === 'string' ? error : '导入失败，请重试。');
    } finally {
      setImporting(false);
    }
  }

  async function handleFreeVoice() {
    setVoiceSaving(true);
    try {
      await onUseFreeVoice();
    } finally {
      setVoiceSaving(false);
    }
  }

  async function handleSaveKey() {
    const trimmed = keyInput.trim();
    if (!trimmed) {
      setKeyError('请先粘贴 API Key。');
      return;
    }
    setKeySaving(true);
    setKeyError(null);
    try {
      const ok = await onSaveApiKey(trimmed);
      if (ok) {
        setKeyInput('');
        setEditingKey(false);
        return true;
      } else {
        setKeyError('保存未完成，请查看错误提示，核对配置后重试。');
      }
    } catch {
      setKeyError('保存失败，请重试。');
    } finally {
      setKeySaving(false);
    }
  }

  async function handlePrepare() {
    setPreparing(true);
    setTelemetryNotice(null);
    setTelemetryError(null);
    try {
      const notice = await onPrepareTelemetry();
      if (notice) {
        setTelemetryNotice(notice);
      } else {
        setTelemetryError('一键准备没有完成。可以直接用手动安装，或稍后重试。');
        setShowManual(true);
      }
    } catch (error) {
      setTelemetryError(typeof error === 'string' ? error : '法环遥测准备失败，请重试。');
      setShowManual(true);
    } finally {
      setPreparing(false);
    }
  }

  const { navigate, dialog } = useDraftNavigation(Boolean(keyInput), keySaving, handleSaveKey,
    () => { setKeyInput(''); setKeyError(null); });
  return (
    <VStack gap={3} style={{ minHeight: '100%' }}>
      {dialog}
      {chat && (
        <>
      {/* 摘要条：扫一眼就够 */}
      <Card padding={3}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <VStack gap={1}>
            <Heading level={3}>启动准备</Heading>
            <Text size="sm">
              {summaryText}
              {todos.length > 0 && (
                <Text type="supporting" size="sm">
                  {' '}
                  （{todos.map((t) => t.label).join('、')}）
                </Text>
              )}
            </Text>
          </VStack>
          <HStack gap={2} wrap="wrap">
            {!apiKeyReady && <Button variant="primary" size="sm" label="配置对话 Key" onClick={() => navigate(onOpenModels)} />}
            <Button
              variant="ghost"
              size="sm"
              label="查看报告"
              isLoading={openingReport}
              onClick={() => void handleOpenReport()}
            />
          </HStack>
        </HStack>
      </Card>
      {reportError && <Text type="supporting" size="sm">{reportError}</Text>}
      <MicrophoneCheck onResult={onCheckResult} status={status} desktop={isDesktop} openModels={onOpenModels} />

      {/* 助手：页面主体 */}
      <Card padding={4}>
        <VStack gap={2}>
          <HStack gap={2} align="center" justify="between" wrap="wrap">
            <HStack gap={2} align="center">
              <Heading level={4}>准备助手</Heading>
              <Badge variant="neutral" label={apiKeyReady ? '模型优先' : '待配置模型'} />
            </HStack>
            <Button variant="ghost" size="sm" label={chat.speak ? '语音播报已开 · F9 打断' : '开启语音播报'} isDisabled={!isDesktop} onClick={chat.toggleVoice} />
          </HStack>
          <div className="gm-preflight-chat is-hero">
            <div className="gm-preflight-msg is-assistant">我是启动准备助手。缺什么、装什么，问我就行。</div>
            {chat.turns.map((turn, i) => (
              <Fragment key={i}>
                <div className="gm-preflight-msg is-user">{turn.question}</div>
                <div className="gm-preflight-msg is-assistant">
                  {turn.answer ?? (chat.thinking && i === chat.turns.length - 1 ? '正在等模型回答…' : '上次退出时还未收到答复。')}
                </div>
              </Fragment>
            ))}
            <div ref={chatEndRef} />
          </div>
          {chat.storageFailed && <Text type="supporting" size="xsm">本地记录暂时无法保存，这次对话仍可继续。</Text>}
          <HStack gap={1} wrap="wrap">
            {QUICK_ASKS.map((q) => (
              <Button key={q} variant="ghost" size="sm" label={q} isDisabled={chat.thinking} onClick={() => sendQuestion(q)} />
            ))}
          </HStack>
          <HStack gap={2} align="end">
            <div style={{ flex: 1, minWidth: 0 }}>
              <TextInput
                label="问助手"
                placeholder="例如：我还缺什么？"
                description={chat.draft.trim().length > PREPARATION_QUESTION_LIMIT ? '请把问题缩短到 1500 字以内。' : undefined}
                value={chat.draft}
                onChange={chat.setDraft}
                onKeyDown={(e: React.KeyboardEvent<HTMLInputElement>) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing) sendQuestion(chat.draft);
                }}
              />
            </div>
            <Button
              variant="secondary"
              label="发送"
              isDisabled={!chat.draft.trim() || chat.draft.trim().length > PREPARATION_QUESTION_LIMIT || chat.thinking}
              onClick={() => sendQuestion(chat.draft)}
            />
          </HStack>
        </VStack>
      </Card>
        </>
      )}

      {!chat && (
        <>
          <Card padding={3}>
            <HStack justify="between" align="center" wrap="wrap" gap={2}>
              <Heading level={3}>启动准备报告</Heading>
              <Button variant="secondary" size="sm" label="关闭报告" onClick={() => navigate(() => onCloseReport?.())} />
            </HStack>
          </Card>
          {/* 系统读数 */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack gap={2} align="center">
                <Heading level={4}>系统读数</Heading>
                <Badge variant="neutral" label={isCoreRuntimeConnected() ? '本机实测' : '预览演示数据'} />
              </HStack>
              <VStack gap={1}>
                {sysChecks.map((c) => {
                  const badge = SYS_BADGE[c.state];
                  return (
                    <HStack key={c.id} justify="between" align="center" wrap="wrap" gap={2}>
                      <HStack gap={1.5} align="center">
                        <Text size="sm" weight="semibold">{c.label}</Text>
                        <Badge variant={badge.variant} label={badge.label} />
                      </HStack>
                      <Text size="sm">{c.value}</Text>
                    </HStack>
                  );
                })}
              </VStack>
            </VStack>
          </Card>

          {/* 对话模型（必填） */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center">
                  <Heading level={4}>对话模型</Heading>
                  <Badge variant={apiKeyReady ? 'success' : 'error'} label={apiKeyReady ? '已配置' : '云端对话待配置'} />
                </HStack>
                {apiKeyReady && !editingKey && (
                  <Button variant="ghost" size="sm" label="更换 Key" onClick={() => setEditingKey(true)} />
                )}
              </HStack>
              {apiKeyReady && !editingKey ? (
                <Text size="sm">已加密保存在本机，服务是否可用请通过首次问答确认。</Text>
              ) : (
                <>
                  <Text size="sm">{chatProvider === 'siliconflow' ? '贴一次硅基流动 Key 即可问答。选用硅基流动云识别时也能沿用。' : '填入对话 Key 即可问答。可在「模型与语音」切换服务商。'}</Text>
                  <HStack gap={2} wrap="wrap" align="end">
                    <div style={{ flex: 1, minWidth: 260 }}>
                      <TextInput
                        type="password"
                        label={`${chatProviderLabel} API Key`}
                        value={keyInput}
                        placeholder="sk-... 开头的 Key"
                        description="保存在本机，调用时仅发送给该服务商。"
                        width="100%"
                        autoComplete="off"
                        isDisabled={keySaving}
                        onChange={value => { setKeyInput(value); setKeyError(null); }}
                      />
                    </div>
                    <Button
                      variant="secondary"
                      label={keySaving ? '保存中…' : '保存'}
                      isLoading={keySaving}
                      isDisabled={!isDesktop}
                      onClick={() => void handleSaveKey()}
                    />
                    <Button variant="ghost" size="sm" label={`获取 ${chatProviderLabel} Key ↗`} onClick={() => onOpenApiKey(chatProvider)} />
                  </HStack>
                  {keyError ? <Text role="alert">{keyError}</Text> : keyInput && <Text role="status">未保存</Text>}
                </>
              )}
            </VStack>
          </Card>

          {/* 语音识别 */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center">
                  <Heading level={4}>语音识别</Heading>
                  <Badge variant={asrBadge.variant} label={asrBadge.label} />
                </HStack>
                <HStack gap={1} wrap="wrap">
                  {needDownload && (
                    <Button
                      variant="secondary"
                      size="sm"
                      label={paused ? '继续下载' : '下载语音模型 · 229 MB'}
                      isLoading={starting && !downloading}
                      isDisabled={!isDesktop || downloading}
                      onClick={() => void handleDownload()}
                    />
                  )}
                  {downloading && !paused && <Button variant="secondary" size="sm" label="暂停" onClick={handlePause} />}
                  {cloudOnly ? (
                    <Button variant="secondary" size="sm" label="识别设置" onClick={() => navigate(onOpenModels)} />
                  ) : !downloading && !needDownload && (
                    <Button
                      variant="secondary"
                      size="sm"
                      label={probing ? '检测中…' : '重新检测'}
                      isLoading={probing}
                      isDisabled={!isDesktop}
                      onClick={() => void handleProbe()}
                    />
                  )}
                </HStack>
              </HStack>

              <Text size="sm">
                {cloudOnly ? '仅使用云端转写，无需加载本地识别模型。' : asr?.detail ?? '本地语音组件缺失，请重新安装或点击修复'}
              </Text>
              {(needDownload || downloading) && (
                <Text type="supporting" size="sm">
                  229 MB 模型仅用于本地语音识别；也可先在「模型与语音」选择云端识别，或直接在伴随主台打字聊天，无需等待下载完成。
                </Text>
              )}

              {downloading && (
                <VStack gap={1}>
                  <ProgressBar
                    label={kind === 'model_verifying' ? '校验模型' : `下载 ${progress?.file ?? ''}`}
                    value={kind === 'model_verifying' ? 100 : percent}
                    max={100}
                    variant="accent"
                    hasValueLabel
                  />
                  <HStack gap={2} wrap="wrap">
                    <Token
                      size="sm"
                      color="blue"
                      label={`${formatSize(progress?.overall_received ?? 0)} / ${formatSize(progress?.overall_total ?? 0)}`}
                    />
                    <Token size="sm" color="green" label={`${formatSize(progress?.bytes_per_sec ?? 0)}/s`} />
                    <Token size="sm" color="orange" label={`剩 ${formatEta(progress?.eta_secs ?? 0)}`} />
                  </HStack>
                </VStack>
              )}

              {!cloudOnly && !downloading && kind !== 'ready' && (
                <HStack gap={2} wrap="wrap" align="center">
                  <Button
                    variant="ghost"
                    size="sm"
                    label={importing ? '导入中…' : '离线导入'}
                    isLoading={importing}
                    isDisabled={!isDesktop}
                    onClick={() => void handleImport()}
                  />
                  {downloadNotice && <Text type="supporting" size="xsm">{downloadNotice}</Text>}
                  {importNotice && <Text type="supporting" size="xsm">{importNotice}</Text>}
                </HStack>
              )}

              {showFailExits && (
                <Text type="supporting" size="xsm">
                  可选「sensevoice-model.zip」，或含 model.int8.onnx 与 tokens.txt 的目录，程序会自校验哈希。
                </Text>
              )}

              <HStack gap={1} wrap="wrap" align="center">
                <Text type="supporting" size="xsm">云端识别服务：</Text>
                <Button variant="ghost" size="sm" label="硅基流动 ↗" onClick={() => onOpenApiKey('siliconflow')} />
              </HStack>
            </VStack>
          </Card>

          {/* 语音合成 */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center">
                  <Heading level={4}>语音合成</Heading>
                  <Badge
                    variant={ttsReady ? 'success' : 'warning'}
                    label={usingWindowsVoice ? 'Windows 离线播报' : usingEdge ? 'Edge 免 Key 播报' : ttsReady ? '可用' : '未配置'}
                  />
                </HStack>
                <HStack gap={1} wrap="wrap">
                  <Button variant="ghost" size="sm" label="配角色声线" onClick={() => navigate(onOpenModels)} />
                  <Button
                    variant="ghost"
                    size="sm"
                    label="用 Windows 离线播报"
                    isLoading={voiceSaving}
                    isDisabled={!isDesktop || usingWindowsVoice}
                    onClick={() => void handleFreeVoice()}
                  />
                </HStack>
              </HStack>
              <Text size="sm">
                {usingWindowsVoice
                  ? '使用系统自带的语音，无需联网或 API Key。'
                  : usingEdge
                    ? '使用 Edge 在线播报，无需 API Key。'
                    : ttsReady
                      ? '已保存语音服务的 Key。'
                      : '可以先用 Windows 离线播报，想换角色声线时再配置。'}
              </Text>
            </VStack>
          </Card>

          {/* 法环遥测（可选） */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack gap={2} align="center">
                  <Heading level={4}>法环实时遥测</Heading>
                  <Badge variant={telemetryReady ? 'success' : 'neutral'} label={telemetryReady ? '已就绪' : '可选'} />
                </HStack>
                <Button
                  variant={telemetryReady ? 'ghost' : 'secondary'}
                  size="sm"
                  label={preparing ? '准备中…' : telemetryReady ? '重新检查' : '一键准备'}
                  isLoading={preparing}
                  isDisabled={!isDesktop}
                  onClick={() => void handlePrepare()}
                />
              </HStack>
              <Text size="sm">
                {telemetryReady ? '已就绪，仅限离线单机' : '自动装 Mod Engine 2、放好遥测 DLL 并写好配置。'}
              </Text>

              {telemetryError && <span className="gm-inline-error">{telemetryError}</span>}
              {telemetryNotice && <Text type="supporting" size="xsm">{telemetryNotice}</Text>}

              <button
                type="button"
                className="gm-manual-toggle"
                aria-expanded={showManual}
                onClick={() => setShowManual(!showManual)}
              >
                {showManual ? '收起手动步骤' : '手动安装（一般不需要）'}
              </button>

              {showManual && (
                <VStack gap={1.5}>
                  <Text type="supporting" size="xsm">
                    1. 安装《艾尔登法环》，打开并登录 Steam。<br />
                    2. 下载 Mod Engine 2 解压到任意目录，选里面的 launchmod_eldenring.bat。<br />
                    3. 回到这里点「一键准备」，把遥测 DLL 放进去并写好配置。
                  </Text>
                  <HStack gap={2} wrap="wrap">
                    <Button variant="ghost" size="sm" label="选择启动脚本" onClick={onSelectLauncher} />
                    <Button variant="ghost" size="sm" label="下载 Mod Engine 2 ↗" onClick={onOpenModDownload} />
                    <Button variant="ghost" size="sm" label="打开 Mod 压缩包" onClick={onOpenModPackage} />
                  </HStack>
                </VStack>
              )}

              <Divider />
              <Text type="supporting" size="xsm">
                仅限离线单机，联机请用 Steam 正常启动；检测到在线启动会自动关闭遥测。
              </Text>
            </VStack>
          </Card>
        </>
      )}

      {chat && <div className="gm-setup-footer">
        <Text type="supporting" size="xsm">配置与 Key 都存在本机，换机需重配。</Text>
        <Button variant="primary" label="进入主台" onClick={onEnterDeck} />
      </div>}
    </VStack>
  );
}
