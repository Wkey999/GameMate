import { Badge, Button, Card, Divider, HStack, Heading, ProgressBar, Text, Token, VStack } from '@astryxdesign/core';
import { useEffect, useRef, useState } from 'react';
import { modelDownloadActive, subscribeModelDownload, type ApiKeyProvider } from '../services/coreBridge';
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

const KEY_PROVIDERS: { id: ApiKeyProvider; label: string }[] = [
  { id: 'deepseek', label: 'DeepSeek' },
  { id: 'siliconflow', label: '硅基流动' },
  { id: 'fishaudio', label: 'Fish Audio' },
];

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

interface FirstRunSetupProps {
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
}

/**
 * 首次启动引导：三张卡片 + 一行 Key 一键注册入口。
 * 失败只留红徽章，绝不阻塞进入主台；每次启动都重新探测。
 */
export function FirstRunSetup({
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
}: FirstRunSetupProps) {
  const [probing, setProbing] = useState(false);
  const [voiceSaving, setVoiceSaving] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const [starting, setStarting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [telemetryNotice, setTelemetryNotice] = useState<string | null>(null);
  const [importNotice, setImportNotice] = useState<string | null>(null);
  const [downloadNotice, setDownloadNotice] = useState<string | null>(null);
  const [progress, setProgress] = useState<ModelDownloadProgress | null>(null);
  const [paused, setPaused] = useState(false);

  const asr = status.local_asr;
  const kind = localAsrKind(asr?.state);
  const asrBadge = ASR_BADGE[kind] ?? ASR_BADGE.worker_missing;
  const downloading = kind === 'model_downloading' || kind === 'model_verifying';
  const needDownload =
    kind === 'model_missing' || kind === 'model_corrupted' || kind === 'worker_missing';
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
  const usingEdge = api.tts_provider === 'edge-tts';
  const ttsReady = usingEdge || api.tts_api_key_configured;
  const telemetryReady =
    (status.env_health?.mod_launcher_ready ?? false) && (status.env_health?.mod_dll_ready ?? false);
  const showFailExits =
    kind === 'model_corrupted' || kind === 'start_failed' || kind === 'crashed';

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

  async function handlePrepare() {
    setPreparing(true);
    setTelemetryNotice(null);
    try {
      const notice = await onPrepareTelemetry();
      setTelemetryNotice(notice ?? '已就绪，仅限离线单机');
    } finally {
      setPreparing(false);
    }
  }

  return (
    <VStack gap={3}>
      <Text type="supporting" size="sm">
        语音组件随包自带，模型首次下载一次即可；没配好的项不挡你进主台。
      </Text>

      {/* 1 · 语音识别 */}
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
                  variant="primary"
                  size="sm"
                  label={paused ? '继续下载' : '下载语音模型 · 229 MB'}
                  isLoading={starting && !downloading}
                  isDisabled={!isDesktop || downloading}
                  onClick={() => void handleDownload()}
                />
              )}
              {downloading && !paused && (
                <Button variant="secondary" size="sm" label="暂停" onClick={handlePause} />
              )}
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
              可选 `sensevoice-model.zip`，或含 model.int8.onnx 与 tokens.txt 的目录，程序会自校验哈希。
            </Text>
          )}
        </VStack>
      </Card>

      {/* 2 · 语音合成 + Key 一键注册 */}
      <Card padding={3}>
        <VStack gap={2}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={2} align="center">
              <Heading level={4}>语音合成</Heading>
              <Badge
                variant={usingEdge ? 'warning' : ttsReady ? 'success' : 'warning'}
                label={usingEdge ? '保底音色' : ttsReady ? '可用' : '未配置'}
              />
            </HStack>
            <HStack gap={1} wrap="wrap">
              <Button variant="primary" size="sm" label="配角色声线" onClick={onOpenModels} />
              <Button
                variant="ghost"
                size="sm"
                label={usingEdge ? '已用保底音色' : '免费音色（保底）'}
                isLoading={voiceSaving}
                isDisabled={!isDesktop || usingEdge}
                onClick={() => void handleFreeVoice()}
              />
            </HStack>
          </HStack>
          <Text size="sm">
            {usingEdge
              ? '当前是 Edge 免费音色：不推荐，仅作保底，配好声线后建议换掉。'
              : ttsReady
                ? '已配置自己的声线，9 位角色可听出差异。'
                : '还没配声线。建议先按下面的入口拿 Fish Audio Key，实在不想配再用免费音色顶着。'}
          </Text>
          <HStack gap={1} wrap="wrap" align="center">
            <Text type="supporting" size="xsm">拿 Key：</Text>
            {KEY_PROVIDERS.map((provider) => (
              <Button
                key={provider.id}
                variant="ghost"
                size="sm"
                label={`${provider.label} ↗`}
                onClick={() => onOpenApiKey(provider.id)}
              />
            ))}
            <Text type="supporting" size="xsm">拿到后粘到「模型与语音」，只存本机。</Text>
          </HStack>
        </VStack>
      </Card>

      {/* 3 · 法环遥测（可选） */}
      <Card padding={3}>
        <VStack gap={2}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={2} align="center">
              <Heading level={4}>法环实时遥测</Heading>
              <Badge
                variant={telemetryReady ? 'success' : 'neutral'}
                label={telemetryReady ? '已就绪' : '可选'}
              />
            </HStack>
            <HStack gap={1} wrap="wrap">
              <Button
                variant={telemetryReady ? 'secondary' : 'primary'}
                size="sm"
                label={preparing ? '准备中…' : telemetryReady ? '重新检查' : '一键准备'}
                isLoading={preparing}
                isDisabled={!isDesktop}
                onClick={() => void handlePrepare()}
              />
              <Button variant="ghost" size="sm" label="选择启动脚本" onClick={onSelectLauncher} />
            </HStack>
          </HStack>
          <Text size="sm">
            {telemetryReady
              ? '已就绪，仅限离线单机'
              : '一键对齐启动脚本与遥测 DLL；缺 Mod Engine 先下载官方包。'}
          </Text>
          <HStack gap={1} wrap="wrap" align="center">
            <Button variant="ghost" size="sm" label="下载 Mod Engine 2" onClick={onOpenModDownload} />
            <Button variant="ghost" size="sm" label="打开 Mod 压缩包" onClick={onOpenModPackage} />
            {telemetryNotice && <Text type="supporting" size="xsm">{telemetryNotice}</Text>}
          </HStack>
          <Divider />
          <Text type="supporting" size="xsm">
            仅限离线单机，联机请用 Steam 正常启动；检测到在线启动会自动关闭遥测。
          </Text>
        </VStack>
      </Card>

      <HStack justify="between" align="center" wrap="wrap" gap={2}>
        <Text type="supporting" size="xsm">
          配置与 Key 都存在本机，换机需重配。
        </Text>
        <Button variant="primary" label="进入主台" onClick={onEnterDeck} />
      </HStack>
    </VStack>
  );
}
