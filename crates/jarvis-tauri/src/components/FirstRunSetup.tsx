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
  /** 对话模型 Key 直接在本页保存（复用 update_advanced_settings，不走新接口）。 */
  onSaveApiKey: (key: string) => Promise<boolean>;
}

/**
 * 首次启动引导：对话模型（必填）、语音识别、语音合成、法环遥测。
 *
 * 顺序有讲究——「对话模型」必须排第一：它是唯一「不配就完全不能用」的项，
 * 语音识别只是把话变成字，不配也照样能打字提问。
 * 任何一项失败都不阻塞进入主台，失败原因就地写清，不静默降级。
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
  onSaveApiKey,
}: FirstRunSetupProps) {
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
  const apiKeyReady = api.api_key_configured;
  const usingEdge = api.tts_provider === 'edge-tts';
  const ttsReady = usingEdge || api.tts_api_key_configured;
  const masterCount = (status.mimo_master_personas ?? []).length;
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
        // 后端把具体原因写在顶部错误条里；这里给出就地提示并把手动入口铺开。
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
      <Text type="supporting" size="sm">
        语音组件随包自带，模型首次下载一次即可（229 MB，可暂停续传）；没配好的项不挡你进主台。
      </Text>

      {/* 0 · 对话模型（必填，唯一「不配就完全不能用」的项） */}
      <Card padding={3}>
        <VStack gap={2}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={2} align="center">
              <Heading level={4}>对话模型</Heading>
              <Badge
                variant={apiKeyReady ? 'success' : 'error'}
                label={apiKeyReady ? '已配置' : '未配置 · 必填'}
              />
            </HStack>
            {apiKeyReady && !editingKey && (
              <Button variant="ghost" size="sm" label="更换 Key" onClick={() => setEditingKey(true)} />
            )}
          </HStack>

          {apiKeyReady && !editingKey ? (
            <Text size="sm">已加密保存在本机，可以直接问答。</Text>
          ) : (
            <>
              <Text size="sm">
                没有它，问什么都不会回答；语音识别只是把你的话变成字。
              </Text>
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
                <Button
                  variant="ghost"
                  size="sm"
                  label="拿 Key：DeepSeek ↗"
                  onClick={() => onOpenApiKey('deepseek')}
                />
              </HStack>
              {keyError && <span className="gm-inline-error">{keyError}</span>}
            </>
          )}
        </VStack>
      </Card>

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
                  variant="secondary"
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
              可选「sensevoice-model.zip」，或含 model.int8.onnx 与 tokens.txt 的目录，程序会自校验哈希。
            </Text>
          )}

          <HStack gap={1} wrap="wrap" align="center">
            <Text type="supporting" size="xsm">云端识别兜底（可选，不配也能本地识别）：</Text>
            <Button
              variant="ghost"
              size="sm"
              label="硅基流动 ↗"
              onClick={() => onOpenApiKey('siliconflow')}
            />
          </HStack>
        </VStack>
      </Card>

      {/* 2 · 语音合成 */}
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
                ? `已配置自己的声线${masterCount > 0 ? `，${masterCount} 位角色有专属音色` : ''}。`
                : '还没配声线。可以先用免费音色顶上，或在「配角色声线」里配 Fish Audio 的 Key。'}
          </Text>
          <HStack gap={1} wrap="wrap" align="center">
            <Text type="supporting" size="xsm">拿 Key：</Text>
            <Button
              variant="ghost"
              size="sm"
              label="Fish Audio ↗"
              onClick={() => onOpenApiKey('fishaudio')}
            />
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
            {telemetryReady
              ? '已就绪，仅限离线单机'
              : '自动获取 Mod Engine 2、放好遥测 DLL 并写好配置，不用你自己改 toml。'}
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

      <div className="gm-setup-footer">
        <Text type="supporting" size="xsm">配置与 Key 都存在本机，换机需重配。</Text>
        <Button variant="primary" label="进入主台" onClick={onEnterDeck} />
      </div>
    </VStack>
  );
}
