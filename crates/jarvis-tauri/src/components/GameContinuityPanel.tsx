import {
  Button,
  Card,
  Divider,
  Heading,
  HStack,
  Text,
  TextArea,
  Token,
  VStack,
} from '@astryxdesign/core';
import {
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type FormEvent,
  type KeyboardEvent,
} from 'react';
import './GameContinuityPanel.css';

export type GameContinuityAction =
  | 'save'
  | 'complete'
  | 'forget'
  | 'mute'
  | 'unmute'
  | 'diagnose';

export interface GameContinuityPayload {
  progress: string;
  goal: string;
}

export interface GameContinuityPanelProps {
  gameLabel: string;
  progress?: string;
  goal?: string;
  source?: string;
  updatedAt?: string;
  muted: boolean;
  busy?: boolean;
  error?: string;
  onAction: (action: GameContinuityAction, payload?: GameContinuityPayload) => void;
}

const MAX_NOTE_LENGTH = 240;

const iconBase = (size = 16, style?: CSSProperties) => ({
  width: size,
  height: size,
  viewBox: '0 0 20 20',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.6,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
  'aria-hidden': true,
  style: { flexShrink: 0, ...style },
});

function IconCompass({ size = 16 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <circle cx="10" cy="10" r="7.2" />
      <path d="M12.9 7.1 11.1 11.1 7.1 12.9 8.9 8.9z" />
    </svg>
  );
}

function IconBookmark({ size = 14 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M5.2 3.2h9.6v13.6L10 13.6l-4.8 3.2z" />
    </svg>
  );
}

function IconTarget({ size = 14 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <circle cx="10" cy="10" r="6.8" />
      <circle cx="10" cy="10" r="3.1" />
      <circle cx="10" cy="10" r="0.6" fill="currentColor" stroke="none" />
    </svg>
  );
}

function IconClock({ size = 13 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <circle cx="10" cy="10" r="7" />
      <path d="M10 6.2V10l2.6 1.7" />
    </svg>
  );
}

function IconDatabase({ size = 13 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <ellipse cx="10" cy="5.4" rx="5.8" ry="2.2" />
      <path d="M4.2 5.4v9.2c0 1.2 2.6 2.2 5.8 2.2s5.8-1 5.8-2.2V5.4" />
      <path d="M4.2 10c0 1.2 2.6 2.2 5.8 2.2s5.8-1 5.8-2.2" />
    </svg>
  );
}

function IconEdit({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M4 13.4V16h2.6l7.8-7.8-2.6-2.6z" />
      <path d="m10.7 6.7 2.6 2.6" />
    </svg>
  );
}

function IconCheck({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="m4.2 10.4 3.6 3.6 8-8.2" />
    </svg>
  );
}

function IconBell({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M10 3.2a4.6 4.6 0 0 0-4.6 4.6v2.7L4 12.8h12l-1.4-2.3V7.8A4.6 4.6 0 0 0 10 3.2z" />
      <path d="M8.3 15.2a1.8 1.8 0 0 0 3.4 0" />
    </svg>
  );
}

function IconBellOff({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M6.4 6A4.6 4.6 0 0 1 14.6 7.8v2.7l.9 1.5" />
      <path d="M4 12.8h8.8M5.4 8.2v2.3L4 12.8" />
      <path d="M8.3 15.2a1.8 1.8 0 0 0 3.4 0" />
      <path d="M3.2 3.2 16.8 16.8" />
    </svg>
  );
}

function IconPulse({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M2.6 10h3.1l1.8-4.5 3.4 9 2-4.5h4.5" />
    </svg>
  );
}

function IconTrash({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M3.8 5.8h12.4M8 3.6h4M6 5.8v9.8a1.2 1.2 0 0 0 1.2 1.2h5.6a1.2 1.2 0 0 0 1.2-1.2V5.8" />
      <path d="M8.4 8.8v4.8M11.6 8.8v4.8" />
    </svg>
  );
}

function IconAlert({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M10 3.2 17 15.8H3z" />
      <path d="M10 8v3.6M10 13.7v.1" />
    </svg>
  );
}

function GameContinuityInner({
  gameLabel,
  progress,
  goal,
  source,
  updatedAt,
  muted,
  busy = false,
  error,
  onAction,
}: GameContinuityPanelProps) {
  const normalizedGame = gameLabel.trim();
  const hasGame = normalizedGame.length > 0;
  const savedProgress = progress ?? '';
  const savedGoal = goal ?? '';

  const [editing, setEditing] = useState(false);
  const [confirmingForget, setConfirmingForget] = useState(false);
  const [draftProgress, setDraftProgress] = useState(savedProgress);
  const [draftGoal, setDraftGoal] = useState(savedGoal);
  const [dismissedError, setDismissedError] = useState<string | null>(null);
  const [pendingAction, setPendingAction] = useState<GameContinuityAction | null>(null);

  const prevBusyRef = useRef(busy);
  const submittedRef = useRef<GameContinuityPayload | null>(null);
  const cancelConfirmRef = useRef<HTMLButtonElement | null>(null);
  const forgetBtnRef = useRef<HTMLButtonElement | null>(null);
  const editBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreFocusRef = useRef<'forget' | 'edit' | null>(null);
  const confirmTitleId = useId();
  const confirmDescId = useId();

  const trimmedError = error?.trim() ?? '';
  const visibleError = trimmedError && trimmedError !== dismissedError ? trimmedError : '';
  const hasUnsavedChanges =
    draftProgress.trim() !== savedProgress.trim() || draftGoal.trim() !== savedGoal.trim();

  // 当 error 改变（含父组件清空后再次报错）时重置忽略标记，确保错误可见
  useEffect(() => {
    if (!trimmedError) {
      setDismissedError(null);
    } else if (dismissedError && dismissedError !== trimmedError) {
      setDismissedError(null);
    }
  }, [trimmedError, dismissedError]);

  // 跟踪异步 busy 结束：无报错时自动收起已提交的编辑/确认面板；报错时保留草稿供重试
  useEffect(() => {
    const wasBusy = prevBusyRef.current;
    prevBusyRef.current = busy;

    if (wasBusy && !busy && pendingAction) {
      if (!trimmedError) {
        if (pendingAction === 'save') {
          setEditing(false);
          submittedRef.current = null;
          restoreFocusRef.current = 'edit';
        } else if (pendingAction === 'forget') {
          setConfirmingForget(false);
          setEditing(false);
          restoreFocusRef.current = 'forget';
        }
      }
      setPendingAction(null);
    }
  }, [busy, pendingAction, trimmedError]);

  // 兼容父组件同步更新 props（不经 busy 过渡）的受控场景
  useEffect(() => {
    if (pendingAction === 'save' && submittedRef.current && !trimmedError && !busy) {
      if (
        savedProgress.trim() === submittedRef.current.progress &&
        savedGoal.trim() === submittedRef.current.goal
      ) {
        setEditing(false);
        submittedRef.current = null;
        setPendingAction(null);
      }
    }
    if (pendingAction === 'forget' && !trimmedError && !busy) {
      if (!savedProgress.trim() && !savedGoal.trim()) {
        setConfirmingForget(false);
        setEditing(false);
        setPendingAction(null);
      }
    }
  }, [savedProgress, savedGoal, pendingAction, trimmedError, busy]);

  // 打开忘记确认时聚焦到安全默认项「取消」；关闭后将焦点归还触发按钮
  useEffect(() => {
    if (confirmingForget) {
      cancelConfirmRef.current?.focus();
    } else if (restoreFocusRef.current === 'forget') {
      restoreFocusRef.current = null;
      forgetBtnRef.current?.focus();
    }
  }, [confirmingForget]);

  useEffect(() => {
    if (!editing && restoreFocusRef.current === 'edit') {
      restoreFocusRef.current = null;
      editBtnRef.current?.focus();
    }
  }, [editing]);

  function openEdit() {
    if (!hasGame || busy) return;
    setConfirmingForget(false);
    setDraftProgress(savedProgress);
    setDraftGoal(savedGoal);
    setDismissedError(null);
    setEditing(true);
  }

  function cancelEdit() {
    if (busy) return;
    setDraftProgress(savedProgress);
    setDraftGoal(savedGoal);
    setEditing(false);
    setPendingAction(null);
    submittedRef.current = null;
    restoreFocusRef.current = 'edit';
  }

  function submitSave(e?: FormEvent) {
    e?.preventDefault();
    if (!hasGame || busy) return;
    const payload: GameContinuityPayload = {
      progress: draftProgress.trim(),
      goal: draftGoal.trim(),
    };
    submittedRef.current = payload;
    setDismissedError(null);
    setPendingAction('save');
    onAction('save', payload);
  }

  function triggerQuickAction(action: 'complete' | 'mute' | 'unmute' | 'diagnose') {
    if (!hasGame || busy) return;
    setConfirmingForget(false);
    setDismissedError(null);
    setPendingAction(action);
    onAction(action);
  }

  function openForgetConfirm() {
    if (!hasGame || busy) return;
    setDismissedError(null);
    setConfirmingForget(true);
  }

  function cancelForget() {
    if (busy) return;
    setConfirmingForget(false);
    restoreFocusRef.current = 'forget';
  }

  function confirmForget() {
    if (!hasGame || busy) return;
    setDismissedError(null);
    setPendingAction('forget');
    onAction('forget');
  }

  function handleContainerKeyDown(e: KeyboardEvent<HTMLElement>) {
    if (e.key === 'Escape') {
      if (confirmingForget && !busy) {
        e.stopPropagation();
        cancelForget();
      } else if (editing && !busy) {
        e.stopPropagation();
        cancelEdit();
      }
    } else if (editing && !busy && (e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      submitSave();
    }
  }

  const controlsDisabled = !hasGame || busy;
  const sourceText = source?.trim() || '未记录来源';
  const updatedText = updatedAt?.trim() || '尚未记录时间';
  const displayProgress = savedProgress.trim();
  const displayGoal = savedGoal.trim();

  return (
    <Card padding={3} width="100%">
      <section
        className="gm-continuity-root"
        aria-label="游戏续玩与快捷操作"
        aria-busy={busy || undefined}
        onKeyDown={handleContainerKeyDown}
      >
        <VStack gap={3}>
          {/* 标题栏：游戏名称与静默状态 */}
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack align="center" gap={2} wrap="wrap">
              <span className="gm-continuity-icon">
                <IconCompass size={16} />
              </span>
              <Heading level={5}>续玩备忘</Heading>
              {hasGame && <Token label={normalizedGame} size="sm" color="blue" />}
              {hasGame && (
                <Token
                  label={muted ? '已静默' : '提醒开启'}
                  size="sm"
                  color={muted ? 'gray' : 'green'}
                  icon={muted ? <IconBellOff size={12} /> : <IconBell size={12} />}
                />
              )}
            </HStack>
            {busy && (
              <span className="gm-continuity-status" role="status" aria-live="polite">
                <Text size="sm">正在同步…</Text>
              </span>
            )}
          </HStack>

          {/* 错误横幅（保留草稿，支持重试或关闭提示） */}
          {visibleError && (
            <div className="gm-continuity-alert" role="alert">
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <HStack align="center" gap={2}>
                  <IconAlert size={15} />
                  <Text size="sm" wordBreak="break-word">
                    {visibleError}
                  </Text>
                </HStack>
                <HStack gap={1}>
                  {editing && (
                    <Button
                      label="重试保存"
                      size="sm"
                      variant="secondary"
                      isDisabled={controlsDisabled}
                      onClick={() => submitSave()}
                    />
                  )}
                  <Button
                    label="知道了"
                    size="sm"
                    variant="ghost"
                    onClick={() => setDismissedError(trimmedError)}
                  />
                </HStack>
              </HStack>
            </div>
          )}

          {/* 空态：未关联当前游戏时清晰提示并禁用所有会误操作的按钮 */}
          {!hasGame ? (
            <div className="gm-continuity-empty">
              <VStack gap={1} align="center">
                <Text size="sm" weight="medium">
                  暂未关联当前游戏
                </Text>
                <Text type="supporting" size="sm">
                  选择或启动一款游戏后，可在此记录上次进度、下次目标并使用快捷操作。
                </Text>
              </VStack>
            </div>
          ) : (
            <>
              {/* 来源与更新时间 */}
              <div className="gm-continuity-meta">
                <HStack gap={3} wrap="wrap" align="center">
                  <span className="gm-continuity-meta-item">
                    <IconDatabase size={13} />
                    <Text type="supporting" size="sm">
                      来源：{sourceText}
                    </Text>
                  </span>
                  <span className="gm-continuity-meta-item">
                    <IconClock size={13} />
                    <Text type="supporting" size="sm">
                      更新：{updatedText}
                    </Text>
                  </span>
                </HStack>
              </div>

              {/* 展示态 vs 快速编辑态 */}
              {editing ? (
                <form className="gm-continuity-form" onSubmit={submitSave}>
                  <VStack gap={2}>
                    <TextArea
                      label="上次进度"
                      value={draftProgress}
                      onChange={setDraftProgress}
                      placeholder="例如：停在宁姆格福关前废墟赐福点，已拿到灵马哨笛"
                      rows={2}
                      maxLength={MAX_NOTE_LENGTH}
                      width="100%"
                      isDisabled={busy}
                      hasAutoFocus
                    />
                    <TextArea
                      label="下次目标"
                      value={draftGoal}
                      onChange={setDraftGoal}
                      placeholder="例如：先去南边探索啜泣半岛，提升等级后再挑战噩兆"
                      rows={2}
                      maxLength={MAX_NOTE_LENGTH}
                      width="100%"
                      isDisabled={busy}
                    />
                    <HStack justify="between" align="center" wrap="wrap" gap={2}>
                      <span className="gm-continuity-hint">
                        <Text type="supporting" size="sm">
                          {hasUnsavedChanges ? (
                            <span className="gm-continuity-dirty">有未保存修改 · </span>
                          ) : null}
                          Ctrl+Enter 保存，Esc 取消
                        </Text>
                      </span>
                      <HStack gap={2} wrap="wrap">
                        <Button
                          label="取消"
                          size="sm"
                          variant="secondary"
                          isDisabled={busy}
                          onClick={cancelEdit}
                        />
                        <Button
                          label="保存"
                          type="submit"
                          size="sm"
                          variant="primary"
                          icon={<IconCheck size={14} />}
                          isLoading={busy && pendingAction === 'save'}
                          isDisabled={controlsDisabled}
                        />
                      </HStack>
                    </HStack>
                  </VStack>
                </form>
              ) : (
                <div className="gm-continuity-inset">
                  <VStack gap={2}>
                    <VStack gap={1}>
                      <span className="gm-continuity-field-label">
                        <IconBookmark size={14} />
                        <Text type="supporting" size="sm">
                          上次进度
                        </Text>
                      </span>
                      <span className={`gm-continuity-value${displayProgress ? '' : ' is-empty'}`}>
                        <Text size="sm" wordBreak="break-word">
                          {displayProgress || '暂未记录上次进度'}
                        </Text>
                      </span>
                    </VStack>
                    <Divider />
                    <VStack gap={1}>
                      <span className="gm-continuity-field-label">
                        <IconTarget size={14} />
                        <Text type="supporting" size="sm">
                          下次目标
                        </Text>
                      </span>
                      <span className={`gm-continuity-value${displayGoal ? '' : ' is-empty'}`}>
                        <Text size="sm" wordBreak="break-word">
                          {displayGoal || '暂未设定下次目标'}
                        </Text>
                      </span>
                    </VStack>
                  </VStack>
                </div>
              )}

              {/* 忘记确认区（行内 alertdialog，默认聚焦「取消」防误删） */}
              {confirmingForget && (
                <div
                  className="gm-continuity-confirm"
                  role="alertdialog"
                  aria-modal="false"
                  aria-labelledby={confirmTitleId}
                  aria-describedby={confirmDescId}
                >
                  <VStack gap={2}>
                    <span id={confirmTitleId} className="gm-continuity-confirm-title">
                      <Text size="sm" weight="medium">
                        忘记「{normalizedGame}」的续玩记录？
                      </Text>
                    </span>
                    <span id={confirmDescId}>
                      <Text type="supporting" size="sm">
                        将清除该游戏的上次进度与下次目标，不会删除游戏本身或本机存档。按 Esc 可取消。
                      </Text>
                    </span>
                    <HStack justify="end" gap={2} wrap="wrap">
                      <Button
                        ref={cancelConfirmRef}
                        label="取消"
                        size="sm"
                        variant="secondary"
                        isDisabled={busy}
                        onClick={cancelForget}
                      />
                      <Button
                        label="确认忘记"
                        size="sm"
                        variant="destructive"
                        icon={<IconTrash size={14} />}
                        isLoading={busy && pendingAction === 'forget'}
                        isDisabled={controlsDisabled}
                        onClick={confirmForget}
                      />
                    </HStack>
                  </VStack>
                </div>
              )}
            </>
          )}

          {/* 快捷操作栏（无游戏时全部禁用防误操作） */}
          <Divider />
          <div className="gm-continuity-actions">
            <HStack gap={2} wrap="wrap" align="center" justify="between">
              <HStack gap={2} wrap="wrap">
                <Button
                  ref={editBtnRef}
                  label={editing ? '编辑中' : '快速编辑'}
                  size="sm"
                  variant={editing ? 'secondary' : 'primary'}
                  icon={<IconEdit size={14} />}
                  isDisabled={controlsDisabled || editing}
                  onClick={openEdit}
                />
                <Button
                  label="完成"
                  size="sm"
                  variant="secondary"
                  icon={<IconCheck size={14} />}
                  isLoading={busy && pendingAction === 'complete'}
                  isDisabled={controlsDisabled}
                  onClick={() => triggerQuickAction('complete')}
                />
                <Button
                  label={muted ? '取消静默' : '静默'}
                  size="sm"
                  variant="secondary"
                  icon={muted ? <IconBell size={14} /> : <IconBellOff size={14} />}
                  aria-pressed={muted}
                  isLoading={
                    busy && (pendingAction === 'mute' || pendingAction === 'unmute')
                  }
                  isDisabled={controlsDisabled}
                  onClick={() => triggerQuickAction(muted ? 'unmute' : 'mute')}
                />
                <Button
                  label="诊断"
                  size="sm"
                  variant="ghost"
                  icon={<IconPulse size={14} />}
                  isLoading={busy && pendingAction === 'diagnose'}
                  isDisabled={controlsDisabled}
                  onClick={() => triggerQuickAction('diagnose')}
                />
              </HStack>
              <Button
                ref={forgetBtnRef}
                label="忘记"
                size="sm"
                variant="destructive"
                icon={<IconTrash size={14} />}
                isDisabled={controlsDisabled || confirmingForget}
                onClick={openForgetConfirm}
              />
            </HStack>
          </div>
        </VStack>
      </section>
    </Card>
  );
}

/**
 * 游戏续玩与快捷操作受控面板。
 * 以 normalizedGame 作为内部 key，切换游戏时立即重置编辑草稿与确认态，彻底杜绝串草稿。
 */
export default function GameContinuityPanel(props: GameContinuityPanelProps) {
  const normalizedGame = props.gameLabel.trim();
  return <GameContinuityInner key={normalizedGame || '__empty__'} {...props} />;
}
