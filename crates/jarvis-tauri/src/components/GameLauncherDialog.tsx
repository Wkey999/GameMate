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
import { useEffect, useState } from 'react';
import { GAME_CATALOG, IMPLEMENTED_GAME_COUNT, type GameDefinition } from '../data/games';
import {
  installEldenRingCompanion,
  openEldenRingModPackage,
  openModEngineDownload,
  selectEldenRingModLauncher,
  subscribeCompanionInstall,
  type CompanionInstallProgress,
} from '../services/coreBridge';
import type { EnvironmentHealthReport } from '../types/protocol';

interface GameLauncherDialogProps {
  isDesktop: boolean;
  isEldenRingRunning: boolean;
  isPvpPaused: boolean;
  launcherPath?: string;
  launcherNotice?: string | null;
  setup?: EnvironmentHealthReport;
  onClose: () => void;
  onLaunchMod: () => Promise<boolean>;
  onSelectLauncher: (path: string) => Promise<boolean>;
  onCheckInstallation: () => Promise<boolean>;
}

/**
 * 游戏启动台：按 GAME_CATALOG 渲染，新增游戏只需在数据表里加一条。
 * 主推离线伴随（本项目设计如此：Mod 才能拿到实时遥测），Steam 启动降为次要入口。
 */
export function GameLauncherDialog({
  isDesktop,
  isEldenRingRunning,
  isPvpPaused,
  launcherPath,
  launcherNotice,
  setup,
  onClose,
  onLaunchMod,
  onSelectLauncher,
  onCheckInstallation,
}: GameLauncherDialogProps) {
  const [showInstallation, setShowInstallation] = useState(false);
  const [notice, setNotice] = useState<{ error: boolean; text: string } | null>(null);
  const [launchPending, setLaunchPending] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<CompanionInstallProgress | null>(null);
  const filesReady = Boolean(setup?.mod_launcher_ready && setup.mod_dll_ready);
  const preventLaunch = !isDesktop || isEldenRingRunning || isPvpPaused || launchPending || installing;

  // 后端把下载/解压/写配置的进度推过来；弹窗关掉就退订，避免泄漏监听器。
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

  async function runOneClick() {
    setNotice(null);
    setInstalling(true);
    setProgress({ stage: 'checking', message: '正在检查 Mod Engine 2…', received: 0, total: 0 });
    try {
      const result = await installEldenRingCompanion(launcherPath ?? '');
      const saved = await onSelectLauncher(result.launcher_path);
      const ready = await onCheckInstallation();
      if (!saved || !ready) {
        setNotice({ error: true, text: '已装好文件，但保存/校验启动脚本失败。手动点「选择启动脚本」指一次即可。' });
        setShowInstallation(true);
      } else {
        setNotice({ error: false, text: result.notice });
      }
    } catch (error) {
      setNotice({ error: true, text: typeof error === 'string' ? error : '一键配置失败，请按手动步骤操作。' });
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
      ? '竞技保护已开启，退出竞技游戏后即可在这里启动。'
      : isEldenRingRunning
        ? '游戏正在运行，退出后即可切换启动方式。'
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
      <DialogHeader title="游戏启动台" subtitle="离线优先 · 装好 Mod 才有实时遥测" onOpenChange={onClose} />
      <VStack gap={3} paddingBlockStart={3} isScrollable>
        {blockedReason && <Banner status="info" title={blockedReason} />}

        {GAME_CATALOG.map((game) => (
          <GameLaunchCard
            key={game.id}
            game={game}
            filesReady={filesReady}
            preventLaunch={preventLaunch}
            launchPending={launchPending}
            onLaunchOffline={game.id === 'elden-ring' ? launchOffline : null}
          />
        ))}

        {GAME_CATALOG.some((game) => game.id === 'elden-ring') && (
          <Card padding={3}>
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <Text size="sm" weight="semibold">
                  {installing ? '正在配置离线伴随…' : filesReady ? '离线伴随已装好' : '一键装好离线伴随'}
                </Text>
                {filesReady ? (
                  <Button
                    label="重新配置"
                    size="sm"
                    variant="ghost"
                    isLoading={installing}
                    isDisabled={!isDesktop}
                    clickAction={runOneClick}
                  />
                ) : (
                  <Button
                    label="一键配置"
                    variant="primary"
                    isLoading={installing}
                    isDisabled={!isDesktop}
                    clickAction={runOneClick}
                  />
                )}
              </HStack>

              <Text size="xsm" color="secondary">
                {filesReady
                  ? '进游戏后主台显示绿色「实时遥测」即接通。仅限离线单机，联机请用 Steam 正常启动。'
                  : '自动下载 Mod Engine 2（约 6 MB）、解压到用户目录并写入遥测配置——不用你自己解压、改 toml。'}
              </Text>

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

              {/* 用原生 flex 而不是 HStack：stack 会把单个子项拉满整行，次要按钮不该占满宽。 */}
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
                    <Text size="sm">1. 安装《艾尔登法环》，打开并登录 Steam。</Text>
                    <Text size="sm">2. 下载 Mod Engine 2 压缩包并解压到任意目录。</Text>
                    <Text size="sm">3. 选择解压目录里的 launchmod_eldenring.bat，然后点「检查安装」。</Text>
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

        <Text size="xsm" color="secondary">
          已适配 {IMPLEMENTED_GAME_COUNT} 款游戏，更多正在接入。也可以在 Steam 库里直接开始游戏，GameMate 会在主窗口出现后自动跟随。
        </Text>
      </VStack>
    </Dialog>
  );
}

interface GameLaunchCardProps {
  game: GameDefinition;
  filesReady: boolean;
  preventLaunch: boolean;
  launchPending: boolean;
  onLaunchOffline: (() => Promise<void>) | null;
}

function GameLaunchCard({
  game,
  filesReady,
  preventLaunch,
  launchPending,
  onLaunchOffline,
}: GameLaunchCardProps) {
  const adapted = Boolean(onLaunchOffline);
  const offlineReady = adapted && (!game.requiresMod || filesReady);

  return (
    <Card padding={3}>
      <VStack gap={3}>
        <HStack gap={3} align="center" wrap="nowrap">
          <span className="gm-game-icon" style={{ ['--game-accent' as string]: game.accent }}>
            <img src={game.icon} alt={`${game.name} 图标`} width={48} height={48} draggable={false} />
          </span>
          <VStack gap={0.5} style={{ flex: 1, minWidth: 0 }}>
            <HStack gap={2} align="center" wrap="wrap">
              <Text size="lg" weight="semibold">{game.name}</Text>
              <Text size="xsm" color="secondary">{game.studio}</Text>
            </HStack>
            <Text size="sm" color="secondary">{game.tagline}</Text>
          </VStack>
          <Badge
            variant={!adapted ? 'neutral' : offlineReady ? 'success' : 'warning'}
            label={!adapted ? '适配中' : offlineReady ? 'Mod 就绪' : '待配置'}
          />
        </HStack>

        <div className="gm-game-primary">
          <HStack justify="between" align="center" gap={3} wrap="wrap">
            <VStack gap={1}>
              <HStack gap={1.5} align="center">
                <Badge variant="info" label="推荐" />
                <Text size="sm" weight="semibold">{game.modeLabel}</Text>
              </HStack>
              <Text size="xsm" color="secondary">{game.offlineHint}</Text>
            </VStack>
            <Button
              label={game.offlineLabel}
              variant="primary"
              isDisabled={preventLaunch || !offlineReady}
              isLoading={launchPending}
              clickAction={() => { if (onLaunchOffline) void onLaunchOffline(); }}
            />
          </HStack>
        </div>

      </VStack>
    </Card>
  );
}
