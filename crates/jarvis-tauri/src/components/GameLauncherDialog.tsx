import {
  Badge,
  Banner,
  Button,
  Card,
  Dialog,
  DialogHeader,
  Divider,
  HStack,
  ProgressBar,
  Text,
  VStack,
} from '@astryxdesign/core';
import { OfflineGameBinding } from './OfflineGameBinding';
import { useEffect, useState } from 'react';
import { GAME_CATALOG, IMPLEMENTED_GAME_COUNT, type GameDefinition } from '../data/games';
import {
  pickMinecraftInstance,
  installEldenRingCompanion,
  openEldenRingModPackage,
  openModEngineDownload,
  selectEldenRingModLauncher,
  subscribeCompanionInstall,
  type CompanionInstallProgress,
} from '../services/coreBridge';
import type { EnvironmentHealthReport, MinecraftPack } from '../types/protocol';

import { SaveBackup } from './SaveBackup';

interface GameLauncherDialogProps {
  backupSource?: string | null;
  onBackupSource: (path: string | null) => Promise<boolean>;
  isDesktop: boolean;
  isEldenRingRunning: boolean;
  activeGameId?: string | null;
  isPvpPaused: boolean;
  pack?: MinecraftPack | null;
  instance?: string | null;
  onInstance: (path: string | null) => Promise<boolean>;
  launcherPath?: string;
  launcherNotice?: string | null;
  setup?: EnvironmentHealthReport;
  onClose: () => void;
  onLaunchMod: () => Promise<boolean>;
  onSelectLauncher: (path: string) => Promise<boolean>;
  onCheckInstallation: () => Promise<boolean>;
}

/**
 * 游戏启动台：按 GAME_CATALOG 渲染已适配游戏与快速启动/配置入口。
 */
export function GameLauncherDialog({
  isDesktop,
  isEldenRingRunning,
  activeGameId,
  isPvpPaused,
  pack,
  instance,
  backupSource, onBackupSource,
  onInstance,
  launcherPath,
  launcherNotice,
  setup,
  onClose,
  onLaunchMod,
  onSelectLauncher,
  onCheckInstallation,
}: GameLauncherDialogProps) {
  const [configToggle, setConfigToggle] = useState<boolean | null>(null);
  const [showInstallation, setShowInstallation] = useState(false);
  const [notice, setNotice] = useState<{ error: boolean; text: string } | null>(null);
  const [launchPending, setLaunchPending] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<CompanionInstallProgress | null>(null);
  const filesReady = Boolean(setup?.mod_launcher_ready && setup.mod_dll_ready);
  const configOpen = configToggle ?? !filesReady;
  const preventLaunch = !isDesktop || isEldenRingRunning || isPvpPaused || launchPending || installing;

  useEffect(() => {
    if (!isDesktop) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void subscribeCompanionInstall((next) => setProgress(next)).then((off) => {
      if (disposed) off();
      else unlisten = off;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [isDesktop]);

  const [choosing, setChoosing] = useState(false);
  async function changeInstance(clear: boolean) {
    setChoosing(true);
    try {
      const path = clear ? null : await pickMinecraftInstance();
      if (!clear && !path) return;
      const saved = await onInstance(path);
      setNotice(saved ? null : { error: true, text: '实例目录保存失败。' });
    } catch {
      setNotice({ error: true, text: '无法选择实例目录。' });
    } finally {
      setChoosing(false);
    }
  }

  async function runOneClick() {
    setNotice(null);
    setInstalling(true);
    setProgress({ stage: 'checking', message: '正在检查 Mod Engine 2…', received: 0, total: 0 });
    try {
      const result = await installEldenRingCompanion(launcherPath ?? '');
      const saved = await onSelectLauncher(result.launcher_path);
      const ready = await onCheckInstallation();
      if (!saved || !ready) {
        setNotice({ error: true, text: '已装好文件，但保存/校验启动脚本失败，请手动选择脚本。' });
        setConfigToggle(true);
        setShowInstallation(true);
      } else {
        setNotice({ error: false, text: result.notice });
      }
    } catch (error) {
      setNotice({ error: true, text: typeof error === 'string' ? error : '一键配置失败，请按手动步骤操作。' });
      setConfigToggle(true);
      setShowInstallation(true);
    } finally {
      setInstalling(false);
      setProgress(null);
    }
  }

  async function launchOffline() {
    setNotice(null);
    setLaunchPending(true);
    try {
      if (!await onLaunchMod()) {
        setNotice({ error: true, text: '离线启动请求失败，请检查安装后重试。' });
      }
    } catch (error) {
      setNotice({ error: true, text: typeof error === 'string' ? error : '启动请求失败，请重试。' });
    } finally {
      setLaunchPending(false);
    }
  }

  async function chooseScript() {
    try {
      const path = await selectEldenRingModLauncher();
      if (!path) return;
      if (!await onSelectLauncher(path)) setNotice({ error: true, text: '无法保存启动脚本的位置，请重试。' });
      else setNotice(null);
    } catch (error) {
      setNotice({ error: true, text: typeof error === 'string' ? error : '无法选择启动脚本。' });
    }
  }

  const blockedReason = !isDesktop
    ? '请在 GameMate 桌面版启动游戏和选择脚本。'
    : isPvpPaused
      ? '竞技保护已开启，退出竞技游戏后即可启动。'
      : isEldenRingRunning
        ? '《艾尔登法环》正在运行，退出后可切换启动方式。'
        : null;

  return (
    <Dialog
      isOpen
      onOpenChange={onClose}
      width={640}
      maxHeight="88dvh"
      padding={4}
      className="gm-game-launcher-dialog"
    >
      <DialogHeader
        title="游戏启动台"
        subtitle={`${IMPLEMENTED_GAME_COUNT} 款专属适配 · 其他单机可自动识别或手动绑定`}
        onOpenChange={onClose}
      />
      <VStack gap={2} paddingBlockStart={3} isScrollable>
        {blockedReason && <Banner status="info" title={blockedReason} />}

        {isDesktop && <OfflineGameBinding paused={isPvpPaused} />}
        <SaveBackup source={backupSource} onSource={onBackupSource} disabled={!isDesktop || isPvpPaused} onClose={onClose} />
        <Divider />
        {GAME_CATALOG.map((game) => (
          <GameLaunchCard
            key={game.id}
            game={game}
            details={game.id === 'minecraft' && (
              <VStack gap={1} paddingBlockStart={2}>
                <Text size="sm" wordBreak="break-all">
                  {instance ? '手选' : '自动识别'} · {pack?.directory || instance || (isDesktop ? '尚未识别实例' : '桌面端可选择实例')}
                </Text>
                {pack?.directory && <Text size="sm">{pack.name ? pack.name + '（' + pack.name_source + '）' : '整合包名未知'} · {pack.version} · {pack.loader} · {pack.mod_count} 个 Mod · {pack.chapters} 章 · 光影前置 {pack.engine}</Text>}
                {pack?.notice && <Text size="sm">{pack.notice}</Text>}
                <HStack gap={2} wrap="wrap">
                  <Button label="选择实例目录" size="sm" isDisabled={!isDesktop || choosing || isPvpPaused} clickAction={() => changeInstance(false)} />
                  <Button label="恢复自动识别" size="sm" variant="ghost" isDisabled={!instance || !isDesktop || choosing || isPvpPaused} clickAction={() => changeInstance(true)} />
                </HStack>
                <Text size="xsm" color="secondary">这包下一步干嘛 · 帮我看下 MC 怎么崩了 · 帮我装个轻量光影</Text>
              </VStack>
            )}
            isActive={activeGameId === game.matchGameId}
            filesReady={filesReady}
            preventLaunch={preventLaunch}
            launchPending={launchPending}
            onToggleConfig={game.id === 'elden-ring' ? () => setConfigToggle(!configOpen) : null}
            onLaunchOffline={game.id === 'elden-ring' ? launchOffline : null}
          />
        ))}

        {configOpen && (
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <Text size="sm" weight="semibold">
                  {installing ? '正在配置离线伴随…' : filesReady ? '离线伴随已装好' : '一键装好艾尔登法环离线伴随'}
                </Text>
                <Button
                  label={filesReady ? '重新配置' : '一键配置'}
                  size="sm"
                  variant={filesReady ? 'ghost' : 'primary'}
                  isLoading={installing}
                  isDisabled={!isDesktop}
                  clickAction={runOneClick}
                />
              </HStack>

              {installing && (
                <VStack gap={1}>
                  <ProgressBar
                    label="安装进度"
                    value={
                      progress && progress.total > 0
                        ? Math.min(100, Math.round((progress.received / progress.total) * 100))
                        : progress?.stage === 'extracting' || progress?.stage === 'configuring'
                          ? 100
                          : 8
                    }
                    max={100}
                    variant="accent"
                    hasValueLabel={Boolean(progress && progress.total > 0)}
                  />
                  <Text size="xsm" color="secondary">{progress?.message ?? '正在准备…'}</Text>
                </VStack>
              )}

              <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <button
                  type="button"
                  className="gm-manual-toggle"
                  aria-expanded={showInstallation}
                  onClick={() => setShowInstallation(!showInstallation)}
                >
                  {showInstallation ? '收起手动步骤' : '手动安装'}
                </button>
                {setup?.mod_launcher_ready && launcherPath && !showInstallation && (
                  <Text size="xsm" color="secondary" wordBreak="break-all" style={{ flex: 1, minWidth: 0 }}>
                    {launcherPath}
                  </Text>
                )}
              </div>

              {showInstallation && (
                <>
                  <Divider />
                  <VStack gap={1.5}>
                    <Text size="sm">1. 安装并登录 Steam，下载解压 Mod Engine 2。</Text>
                    <Text size="sm">2. 选择解压目录里的 launchmod_eldenring.bat，点「检查安装」。</Text>
                    {setup?.mod_launcher_ready && launcherPath && (
                      <Text size="xsm" color="secondary" wordBreak="break-all">{launcherPath}</Text>
                    )}
                    <HStack gap={2} wrap="wrap">
                      <Button label="下载 Mod Engine 2 ↗" size="sm" clickAction={async () => {
                        try { await openModEngineDownload(); }
                        catch { setNotice({ error: true, text: '无法打开 Mod Engine 2 发布页。' }); }
                      }} />
                      <Button label="打开随附 Mod 包" size="sm" isDisabled={!isDesktop} clickAction={async () => {
                        try { await openEldenRingModPackage(); }
                        catch (error) {
                          setNotice({ error: true, text: typeof error === 'string' ? error : '无法打开随附 Mod 包。' });
                        }
                      }} />
                      <Button label="选择启动脚本" size="sm" isDisabled={!isDesktop} clickAction={chooseScript} />
                      <Button label="检查安装" size="sm" isDisabled={!isDesktop} clickAction={async () => {
                        setNotice(await onCheckInstallation() ? null : { error: true, text: '检查安装失败，请重试。' });
                      }} />
                    </HStack>
                  </VStack>
                </>
              )}
            </VStack>
          </Card>
        )}

        {notice ? (
          <Banner status={notice.error ? 'error' : 'info'} title={notice.text} />
        ) : launcherNotice ? (
          <Banner status="info" title={launcherNotice} />
        ) : null}
      </VStack>
    </Dialog>
  );
}

interface GameLaunchCardProps {
  details?: React.ReactNode;
  game: GameDefinition;
  isActive: boolean;
  filesReady: boolean;
  preventLaunch: boolean;
  launchPending: boolean;
  onToggleConfig: (() => void) | null;
  onLaunchOffline: (() => Promise<void>) | null;
}

function GameLaunchCard({
  details,
  game,
  isActive,
  filesReady,
  preventLaunch,
  launchPending,
  onToggleConfig,
  onLaunchOffline,
}: GameLaunchCardProps) {
  const isModGame = game.requiresMod && Boolean(onLaunchOffline);
  const offlineReady = isModGame && filesReady;
  const badge = isModGame
    ? { variant: (offlineReady ? 'success' : 'warning') as 'success' | 'warning', label: offlineReady ? 'Mod 就绪' : '待配置' }
    : { variant: (isActive ? 'success' : 'neutral') as 'success' | 'neutral', label: isActive ? '运行中' : '自动跟随' };

  return (
    <Card padding={3}>
      <HStack gap={3} align="center" wrap="nowrap">
        <span className="gm-game-icon" style={{ ['--game-accent' as string]: game.accent }}>
          <img src={game.icon} alt={`${game.name} 图标`} width={44} height={44} draggable={false} />
        </span>
        <VStack gap={0.5} style={{ flex: 1, minWidth: 0 }}>
          <HStack gap={2} align="center" wrap="wrap">
            <Text size="lg" weight="semibold">{game.name}</Text>
            <Badge variant={badge.variant} label={badge.label} />
          </HStack>
          <Text size="xsm" color="secondary">{game.tagline}</Text>
        </VStack>
        <HStack gap={1.5} align="center" wrap="nowrap">
          {onToggleConfig && (
            <Button
              label="配置"
              size="sm"
              variant="ghost"
              clickAction={onToggleConfig}
            />
          )}
          {isModGame && onLaunchOffline && (
            <Button
              label={game.offlineLabel ?? '启动离线伴随'}
              size="sm"
              variant="primary"
              isDisabled={preventLaunch || !offlineReady}
              isLoading={launchPending}
              clickAction={() => { void onLaunchOffline(); }}
            />
          )}
        </HStack>
      </HStack>
      {details}
    </Card>
  );
}
