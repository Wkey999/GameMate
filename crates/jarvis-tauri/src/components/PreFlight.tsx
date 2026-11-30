//! 启动准备（合并原「开箱准备」）：Agent 对话为主体，体检收成一份可点开的报告。
//! 报告默认收起，扫一眼顶部摘要即可；下载中或出现故障时自动展开。
//! 助手先走本地规则应答（基于真实快照 + 系统读数拼答案），后端接 QA 管线后 UI 不变。

import { useEffect, useMemo, useRef, useState } from 'react';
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
import { modelDownloadActive, subscribeModelDownload, fetchSystemReadings, type ApiKeyProvider } from '../services/coreBridge';
import { isTauri } from '../theme/native';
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
  onEnterDeck: () => void;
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

interface ChatMessage {
  role: 'user' | 'assistant';
  text: string;
}

const QUICK_ASKS = ['我还缺什么？', '法环 Mod 怎么装？', '画面帧数怎么优化？'];

export function PreFlight({
  status,
  isDesktop,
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

  /* 页面级：报告展开 / 系统读数 / 助手 */
  // URL 带 gm_report=1 时初始展开报告（截图回归用，与 gm_tab 同款）。
  const [reportOpen, setReportOpen] = useState(() =>
    new URLSearchParams(window.location.search).has('gm_report'),
  );
  const [sysChecks, setSysChecks] = useState<SysCheck[]>(CHECKING_SYSTEM);
  const [sysScaned, setSysScaned] = useState(false);
  const [messages, setMessages] = useState<ChatMessage[]>([
    { role: 'assistant', text: '我是启动准备助手。缺什么、装什么，问我就行。' },
  ]);
  const [draft, setDraft] = useState('');
  const [thinking, setThinking] = useState(false);
  const chatEndRef = useRef<HTMLDivElement | null>(null);

  const asr = status.local_asr;
  const kind = localAsrKind(asr?.state);
  const asrBadge = ASR_BADGE[kind] ?? ASR_BADGE.worker_missing;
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

  const api = status.advanced_settings.api;
  const apiKeyReady = api.api_key_configured;
  const usingEdge = api.tts_provider === 'edge-tts';
  const ttsReady = usingEdge || api.tts_api_key_configured;
  const telemetryReady =
    (status.env_health?.mod_launcher_ready ?? false) && (status.env_health?.mod_dll_ready ?? false);
  const showFailExits = kind === 'model_corrupted' || kind === 'start_failed' || kind === 'crashed';

  // 下载中或组件故障时自动展开报告，避免进度被收起来。
  useEffect(() => {
    if (downloading || kind === 'worker_missing' || kind === 'model_corrupted' || kind === 'start_failed') {
      setReportOpen(true);
    }
  }, [downloading, kind]);

  // 首次进入自动扫一遍系统读数（后端实测）。
  useEffect(() => {
    if (sysScaned) return;
    setSysScaned(true);
    const timer = window.setTimeout(() => {
      void fetchSystemReadings().then((next) => setSysChecks(next));
    }, 600);
    return () => window.clearTimeout(timer);
  }, [sysScaned]);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [messages, thinking]);

  /* 待办汇总 */
  const todos = useMemo(() => {
    const list: { label: string; fail: boolean }[] = [];
    if (!apiKeyReady) list.push({ label: '对话模型 Key', fail: true });
    if (needDownload) list.push({ label: '语音模型下载', fail: false });
    if (kind === 'worker_missing' || kind === 'interpreter_missing' || kind === 'start_failed' || kind === 'model_corrupted')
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
  }, [apiKeyReady, needDownload, kind, ttsReady, telemetryReady, sysChecks]);

  const summaryText = useMemo(() => {
    if (downloading) return '语音模型下载中…';
    const fails = todos.filter((t) => t.fail).length;
    if (todos.length === 0) return '全部就绪，可以开玩了。';
    return fails > 0 ? `${fails} 项必须处理，${todos.length - fails} 项建议。` : `${todos.length} 项建议，不挡开玩。`;
  }, [todos, downloading]);

  /* 助手规则应答 */
  function assistantReply(question: string): string {
    const q = question.trim();
    if (/mod|伴随|遥测/.test(q)) {
      return telemetryReady
        ? '法环 Mod 已装好，不用再动。进游戏后主台出现绿色「实时遥测」即接通。'
        : '法环 Mod 还没装：点「查看报告」展开，「法环实时遥测」卡上有个「一键准备」，点一下自动装 Mod Engine、放 DLL、写配置。仅限离线单机。';
    }
    if (/缺|准备|检查|体检|还差/.test(q)) {
      if (todos.length === 0) return '看了一遍：该装的都装齐了，直接开玩。';
      const must = todos.filter((t) => t.fail).map((t) => `「${t.label}」`);
      const rest = todos.filter((t) => !t.fail).map((t) => `「${t.label}」`);
      let text = '';
      if (must.length) text += `必须处理的：${must.join('、')}。`;
      if (rest.length) text += `${must.length ? '另外还有' : '建议处理'}：${rest.join('、')}。`;
      text += '都在下面的报告里，点开就能办。';
      return text;
    }
    if (/帧|流畅|画面|优化|卡/.test(q)) {
      const display = sysChecks.find((c) => c.id === 'display');
      const power = sysChecks.find((c) => c.id === 'power_plan');
      let text = display
        ? `${display.value}。想更顺滑就把游戏内帧率上限调高些；喜欢稳定低延迟就保持 60——按你自己的偏好来。`
        : '先让我读一下屏幕信息（体检中），稍后再问。';
      if (power && power.state === 'warn') text += ` 另外检测到${power.value}，这会拖慢整体性能，切到平衡以上会好很多。`;
      return text;
    }
    if (/key|密钥|模型|对话/.test(q)) {
      return apiKeyReady
        ? '对话 Key 已配好，直接开聊就行。'
        : '缺对话模型 Key——没有它 AI 说不了话。展开报告，第一张卡里贴上 Key 或点链接去拿。';
    }
    if (/语音|说话|识别|声线/.test(q)) {
      if (needDownload) return '本地语音还差一个 229 MB 的模型，报告里点「下载语音模型」即可，可暂停续传。';
      if (kind !== 'ready' && kind !== 'disabled') return '语音组件有点问题，报告里有修复提示。';
      return ttsReady ? '语音没问题，识别和发声都就绪了。' : '发声还没配声线，先用免费音色顶着也行，报告里一键切换。';
    }
    return '接上大模型后我能答得更好。现在先看待办：' + (todos.length ? `${todos.length} 项，点「查看报告」处理。` : '目前全部就绪。');
  }

  function sendQuestion(text: string) {
    const q = text.trim();
    if (!q || thinking) return;
    setMessages((prev) => [...prev, { role: 'user', text: q }]);
    setDraft('');
    setThinking(true);
    window.setTimeout(() => {
      const reply = assistantReply(q);
      setMessages((prev) => [...prev, { role: 'assistant', text: reply }]);
      setThinking(false);
    }, 400);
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
      } else {
        setKeyError('保存失败，请重试。Key 没有被写入。');
      }
    } catch (error) {
      setKeyError(typeof error === 'string' ? error : '保存失败，请重试。');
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

  return (
    <VStack gap={3} style={{ minHeight: '100%' }}>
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
          <Button
            variant={reportOpen ? 'ghost' : 'secondary'}
            size="sm"
            label={reportOpen ? '收起报告' : '查看报告'}
            onClick={() => setReportOpen(!reportOpen)}
          />
        </HStack>
      </Card>

      {/* 助手：页面主体 */}
      <Card padding={4}>
        <VStack gap={2}>
          <HStack gap={2} align="center">
            <Heading level={4}>准备助手</Heading>
            <Badge variant="neutral" label="规则应答 · 后端待接" />
          </HStack>
          <div className="gm-preflight-chat is-hero">
            {messages.map((msg, i) => (
              <div key={i} className={`gm-preflight-msg is-${msg.role}`}>
                {msg.text}
              </div>
            ))}
            {thinking && <div className="gm-preflight-msg is-assistant is-typing">正在看体检结果…</div>}
            <div ref={chatEndRef} />
          </div>
          <HStack gap={1} wrap="wrap">
            {QUICK_ASKS.map((q) => (
              <Button key={q} variant="ghost" size="sm" label={q} isDisabled={thinking} onClick={() => sendQuestion(q)} />
            ))}
          </HStack>
          <HStack gap={2} align="end">
            <div style={{ flex: 1, minWidth: 0 }}>
              <TextInput
                label="问助手"
                placeholder="例如：我还缺什么？"
                value={draft}
                onChange={setDraft}
                onKeyDown={(e: React.KeyboardEvent<HTMLInputElement>) => {
                  if (e.key === 'Enter') sendQuestion(draft);
                }}
              />
            </div>
            <Button
              variant="secondary"
              label="发送"
              isDisabled={!draft.trim() || thinking}
              onClick={() => sendQuestion(draft)}
            />
          </HStack>
        </VStack>
      </Card>

      {/* 完整报告：默认收起 */}
      {reportOpen && (
        <>
          {/* 系统读数 */}
          <Card padding={3}>
            <VStack gap={2}>
              <HStack gap={2} align="center">
                <Heading level={4}>系统读数</Heading>
                <Badge variant="neutral" label={isTauri() ? '本机实测' : '预览演示数据'} />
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
                  <Badge variant={apiKeyReady ? 'success' : 'error'} label={apiKeyReady ? '已配置' : '未配置 · 必填'} />
                </HStack>
                {apiKeyReady && !editingKey && (
                  <Button variant="ghost" size="sm" label="更换 Key" onClick={() => setEditingKey(true)} />
                )}
              </HStack>
              {apiKeyReady && !editingKey ? (
                <Text size="sm">已加密保存在本机，可以直接问答。</Text>
              ) : (
                <>
                  <Text size="sm">没有它，问什么都不会回答；语音识别只是把你的话变成字。</Text>
                  <HStack gap={2} wrap="wrap" align="end">
                    <div style={{ flex: 1, minWidth: 260 }}>
                      <TextInput
                        type="password"
                        label="DeepSeek API Key"
                        value={keyInput}
                        placeholder="sk-... 开头的 Key"
                        description="只在当前 Windows 用户下加密保存，不会上传。"
                        width="100%"
                        onChange={setKeyInput}
                      />
                    </div>
                    <Button
                      variant="secondary"
                      label={keySaving ? '保存中…' : '保存'}
                      isLoading={keySaving}
                      isDisabled={!isDesktop}
                      onClick={() => void handleSaveKey()}
                    />
                    <Button variant="ghost" size="sm" label="拿 Key：DeepSeek ↗" onClick={() => onOpenApiKey('deepseek')} />
                  </HStack>
                  {keyError && <span className="gm-inline-error">{keyError}</span>}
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
                  {!downloading && !needDownload && (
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

              <Text size="sm">{asr?.detail ?? '本地语音组件缺失，请重新安装或点击修复'}</Text>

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

              {!downloading && kind !== 'ready' && (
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
                <Text type="supporting" size="xsm">云端识别兜底（可选）：</Text>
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
                    variant={usingEdge ? 'neutral' : ttsReady ? 'success' : 'warning'}
                    label={usingEdge ? '免费音色' : ttsReady ? '可用' : '未配置'}
                  />
                </HStack>
                <HStack gap={1} wrap="wrap">
                  <Button variant="ghost" size="sm" label="配角色声线" onClick={onOpenModels} />
                  <Button
                    variant="ghost"
                    size="sm"
                    label="用免费音色"
                    isLoading={voiceSaving}
                    isDisabled={!isDesktop || usingEdge}
                    onClick={() => void handleFreeVoice()}
                  />
                </HStack>
              </HStack>
              <Text size="sm">
                {usingEdge
                  ? '当前用 Edge 免费音色，够用；配好声线会更像。'
                  : ttsReady
                    ? '已配置自己的声线，角色出声走你配的服务。'
                    : '还没配声线。可先用免费音色顶上，或配 Fish Audio 的 Key。'}
              </Text>
              <HStack gap={1} wrap="wrap" align="center">
                <Text type="supporting" size="xsm">拿 Key：</Text>
                <Button variant="ghost" size="sm" label="Fish Audio ↗" onClick={() => onOpenApiKey('fishaudio')} />
              </HStack>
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

      <div className="gm-setup-footer">
        <Text type="supporting" size="xsm">配置与 Key 都存在本机，换机需重配。</Text>
        <Button variant="primary" label="进入主台" onClick={onEnterDeck} />
      </div>
    </VStack>
  );
}
