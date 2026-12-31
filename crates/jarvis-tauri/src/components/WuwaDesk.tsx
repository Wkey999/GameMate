import { Button, Dialog, DialogHeader } from '@astryxdesign/core';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { dispatchCoreCommand } from '../services/coreBridge';
import type { DiceAuto, DiceBoard, DiceReport } from '../types/protocol';
import Wuwa40Panel from './Wuwa40Panel';
import './WuwaDesk.css';

type Props = { auto?: DiceAuto; initial: 'guide' | 'dice'; report?: DiceReport | null; game: string; close: () => void };
type UndoSnap = { board: DiceBoard; weights: string; label: string };
type ReportKind = 'none' | 'preview' | 'verified';

const FRESH_MS = 90_000;
const CAPTURE_SECONDS = 3;
const MAX_UNDO = 8;
// A dismissed snapshot can remain in the shell until Rust acknowledges the edit.
let dismissedAt = 0;
function dismiss(at?: number | null) {
  if (!at || at <= dismissedAt) return;
  dismissedAt = at;
  void dispatchCoreCommand({cmd: 'dismiss_dice', payload: at}).catch(() => {
    // Remain fenced locally even when the IPC channel has gone away.
  });
}

const blank: DiceBoard = { faces: '', mode: 'unknown' };
const EXAMPLE_BOARD: DiceBoard = { faces: '1153', mode: 'normal', bank: 500, enemy: 750 };

const MODE_LABELS: Record<string, string> = {
  unknown: '待确认',
  normal: '普通骰',
  rock1: '深岩Ⅰ',
  rock2: '深岩Ⅱ',
  rock: '深岩Ⅲ',
  copy: '暗金复制',
  fire: '焚燃Ⅴ',
  pairs: '聚响Ⅲ',
  balance: '衡平Ⅰ',
  pearl: '珠光贝母',
};

const isFresh = (r?: DiceReport | null, now = Date.now()) =>
  !!r && r.at > dismissedAt && r.at <= now + 2000 && now - r.at < FRESH_MS;

function cleanFaces(raw: string): string {
  return raw.replace(/[ ,，、]/g, '');
}

function replaceAt(s: string, index: number, ch: string): string {
  return s.slice(0, index) + ch + s.slice(index + 1);
}

function removeAt(s: string, index: number): string {
  return s.slice(0, index) + s.slice(index + 1);
}

function DiceForm({ report }: { report?: DiceReport | null }) {
  const initialFresh = isFresh(report) ? report! : null;
  const [b, setBoard] = useState<DiceBoard>(initialFresh?.board ?? blank);
  const [weights, setWeights] = useState(initialFresh?.board.weights?.join(' ') ?? '');
  const [msg, setMsg] = useState(initialFresh?.text ?? '');
  const [errorMsg, setErrorMsg] = useState('');
  const [spoken, setSpoken] = useState(initialFresh?.spoken ?? '');
  const [reportKind, setReportKind] = useState<ReportKind>(
    initialFresh ? (initialFresh.preview ? 'preview' : 'verified') : 'none',
  );
  const [reportAt, setReportAt] = useState<number | null>(initialFresh?.at ?? null);
  const [expiredHint, setExpiredHint] = useState(false);

  const [busy, setBusy] = useState(false);
  const [countdown, setCountdown] = useState<number | null>(null);
  const [activeSlot, setActiveSlot] = useState<number | null>(null);
  const [undoStack, setUndoStack] = useState<UndoSnap[]>([]);
  const [pending, setPending] = useState<DiceReport | null>(null);

  const seqRef = useRef(0);
  const editVerRef = useRef(0);
  const receivedRef = useRef<number>(initialFresh?.at ?? 0);
  const dirtyRef = useRef(false);
  const countdownDoneRef = useRef<(() => void) | null>(null);
  const countdownTimerRef = useRef<number | null>(null);

  function clearCountdownTimer() {
    if (countdownTimerRef.current !== null) {
      window.clearInterval(countdownTimerRef.current);
      countdownTimerRef.current = null;
      countdownDoneRef.current?.();
      countdownDoneRef.current = null;
    }
  }

  function clearAdvice(markDirty = true) {
    dismiss(pending?.at ?? reportAt);
    setPending(null);
    if (markDirty) dirtyRef.current = true;
    setSpoken('');
    setMsg('');
    setReportKind('none');
    setReportAt(null);
    setExpiredHint(false);
  }

  function pushUndo(label: string) {
    setUndoStack((prev) => [...prev.slice(-(MAX_UNDO - 1)), { board: b, weights, label }]);
  }

  function accept(r: DiceReport) {
    dirtyRef.current = false;
    editVerRef.current += 1;
    setPending(null);
    setUndoStack([]);
    setActiveSlot(null);
    setErrorMsg('');
    setExpiredHint(false);
    receivedRef.current = r.at;
    setBoard(r.board);
    setWeights(r.board.weights?.join(' ') ?? '');
    setMsg(r.text);
    setSpoken(r.spoken ?? '');
    setReportKind(r.preview ? 'preview' : 'verified');
    setReportAt(r.at);
  }

  // 监听来自主进程的实时 report 推送：手填中不覆盖，排队等待用户决定
  useEffect(() => {
    if (report && report.at > receivedRef.current && isFresh(report)) {
      receivedRef.current = report.at;
      // An explicit new match clears old drafts and undo history, even during a countdown.
      if (!report.preview && !report.board.faces) {
        seqRef.current += 1;
        clearCountdownTimer();
        setCountdown(null);
        setBusy(false);
        accept(report);
      } else if (dirtyRef.current) {
        setPending(report);
      } else {
        accept(report);
      }
    }
  }, [report]);

  // 自动清理超过 90 秒的失效旧口令，避免玩家误照旧建议点击
  useEffect(() => {
    if (reportAt === null) return;
    const waitMs = Math.max(0, reportAt + FRESH_MS - Date.now());
    const timer = window.setTimeout(() => {
      dismiss(reportAt);
      setSpoken('');
      setMsg('');
      setReportKind('none');
      setReportAt(null);
      setExpiredHint(true);
    }, waitMs);
    return () => window.clearTimeout(timer);
  }, [reportAt]);

  useEffect(() => {
    if (!pending) return;
    const timer = window.setTimeout(() => {
      dismiss(pending.at);
      setPending(null);
    }, Math.max(0, pending.at + FRESH_MS - Date.now()));
    return () => window.clearTimeout(timer);
  }, [pending]);

  // 卸载时作废所有在途请求与倒计时（防串局）
  useEffect(
    () => () => {
      seqRef.current += 1;
      clearCountdownTimer();
    },
    [],
  );

  // 若点数缩短导致选中槽位越界，自动取消选中
  useEffect(() => {
    if (activeSlot !== null && activeSlot >= b.faces.length) {
      setActiveSlot(null);
    }
  }, [b.faces.length, activeSlot]);

  // 单颗改错态下按 Esc 只退出改错，不关闭整个弹窗（原生 <dialog> 会跳过 React 合成 stopPropagation）
  useEffect(() => {
    if (activeSlot === null) return;
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        setActiveSlot(null);
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [activeSlot]);

  function edit(change: Partial<DiceBoard>, undoLabel?: string) {
    if (undoLabel) pushUndo(undoLabel);
    editVerRef.current += 1;
    setErrorMsg('');
    setBoard((prev) => ({
      ...prev,
      ...('faces' in change || 'mode' in change || 'disabled' in change ? { full_stop: null } : {}),
      ...change,
    }));
    clearAdvice(true);
  }

  function handleUndo() {
    if (busy || undoStack.length === 0) return;
    const last = undoStack[undoStack.length - 1];
    setUndoStack((prev) => prev.slice(0, -1));
    editVerRef.current += 1;
    setErrorMsg('');
    setBoard(last.board);
    setWeights(last.weights);
    setActiveSlot(null);
    clearAdvice(true);
    setMsg(`已撤销「${last.label}」，请核对后重新计算。`);
  }

  function cancelCountdown() {
    seqRef.current += 1;
    clearCountdownTimer();
    setCountdown(null);
    setBusy(false);
    setErrorMsg('');
    setMsg('已取消读帧，未读取画面，当前输入已保留。');
  }

  async function run(capture: boolean) {
    const n = ++seqRef.current;
    const verAtStart = editVerRef.current;
    clearCountdownTimer();
    clearAdvice(true);
    setBusy(true);
    setErrorMsg('');

    try {
      if (capture) {
        setCountdown(CAPTURE_SECONDS);
        let left = CAPTURE_SECONDS;
        await new Promise<void>((resolve) => {
          countdownDoneRef.current = resolve;
          countdownTimerRef.current = window.setInterval(() => {
            left -= 1;
            if (n !== seqRef.current) {
              clearCountdownTimer();
              resolve();
              return;
            }
            if (left <= 0) {
              clearCountdownTimer();
              setCountdown(null);
              resolve();
            } else {
              setCountdown(left);
            }
          }, 1000);
        });
        if (n !== seqRef.current) return;
      }

      const parts = weights.trim()
        ? weights.trim().replace(/\s*[,，]\s*/g, ',').split(/,|\s+/)
        : [];
      if (!capture && parts.some((v) => !/^\d+$/.test(v))) {
        throw new Error('权重必须是非负整数');
      }
      const values = parts.map(Number);
      if (
        !capture &&
        values.length &&
        (values.length !== 6 ||
          !values.every((v) => Number.isInteger(v) && v >= 0 && v <= 100) ||
          !values.some(Boolean))
      ) {
        throw new Error('请按 1 到 6 填六个 0–100 的整数权重，不能全零');
      }

      const res = await dispatchCoreCommand({
        cmd: 'dice',
        payload: capture
          ? { ...blank, capture: true }
          : { ...b, capture: false, weights: values },
      });
      const r = res.dice;
      if (n !== seqRef.current || !r) return;
      if (r.at < receivedRef.current || (r.at === receivedRef.current && !dirtyRef.current)) return;
      if (r.at <= dismissedAt) return;
      if (!isFresh(r)) {
        setExpiredHint(true);
        return;
      }
      // 已经改动过的请求不能复活成新的候选
      if (editVerRef.current !== verAtStart) {
        receivedRef.current = r.at;
        dismiss(r.at);
        return;
      }
      accept(r);
    } catch (e) {
      if (n === seqRef.current) {
        clearCountdownTimer();
        setCountdown(null);
        setErrorMsg(e instanceof Error ? e.message : String(e));
      }
    } finally {
      if (n === seqRef.current) {
        clearCountdownTimer();
        setCountdown(null);
        setBusy(false);
      }
    }
  }

  function removeSlot(index: number, label: string) {
    const shift = (pos?: number | null) =>
      pos == null || pos === index + 1 ? null : pos > index + 1 ? pos - 1 : pos;
    edit({
      faces: removeAt(b.faces, index), outside: null,
      laurel: shift(b.laurel), star: shift(b.star),
    }, label);
    setActiveSlot(null);
  }

  function handleSlotKeyDown(e: KeyboardEvent<HTMLButtonElement>, idx: number) {
    if (busy) return;
    if (e.key >= '1' && e.key <= '6') {
      e.preventDefault();
      edit({ faces: replaceAt(b.faces, idx, e.key), outside: null }, `改第 ${idx + 1} 颗`);
      setActiveSlot(null);
    } else if (e.key === 'Backspace' || e.key === 'Delete') {
      e.preventDefault();
      removeSlot(idx, `删第 ${idx + 1} 颗`);
    }
  }

  function handleKeyPad(v: number) {
    if (busy) return;
    if (activeSlot !== null && activeSlot < b.faces.length) {
      edit(
        { faces: replaceAt(b.faces, activeSlot, String(v)), outside: null },
        `改第 ${activeSlot + 1} 颗`,
      );
      setActiveSlot(null);
    } else if (b.faces.length < 6) {
      edit({ faces: b.faces + String(v), outside: null });
    }
  }

  function handleReset() {
    if (busy) return;
    if (b.faces || weights || b.bank != null || b.enemy != null || b.own != null) {
      pushUndo('重填');
    }
    editVerRef.current += 1;
    setErrorMsg('');
    setPending(null);
    setActiveSlot(null);
    setBoard(blank);
    setWeights('');
    clearAdvice(true);
  }

  function fillExample() {
    if (busy) return;
    pushUndo('填入示例');
    editVerRef.current += 1;
    setErrorMsg('');
    setPending(null);
    setActiveSlot(null);
    setBoard({ ...EXAMPLE_BOARD });
    setWeights('');
    clearAdvice(true);
    setMsg('已填入虚构示例（1153 · 累分 500 · 敌血 750），仅作体验，点「计算建议」试算。');
  }

  const field = (
    key: 'bank' | 'enemy' | 'own' | 'outside' | 'laurel' | 'star',
    label: string,
  ) => (
    <label>
      {label}
      <input
        inputMode="numeric"
        value={b[key] ?? ''}
        placeholder="未知"
        onChange={(e) => {
          if (/^\d{0,6}$/.test(e.target.value)) {
            edit({ [key]: e.target.value === '' ? null : Number(e.target.value) });
          } else {
            setErrorMsg('只接受最多六位的非负整数');
          }
        }}
      />
    </label>
  );

  const ruleSummary = `${MODE_LABELS[b.mode || 'unknown'] ?? '待确认'}${
    b.disabled ? ' · 已禁用' : ''
  }${b.settle ? ' · 可结算' : ' · 结算待核'}`;
  const lastUndo = undoStack[undoStack.length - 1] ?? null;

  return (
    <form className="gm-dice" onSubmit={(e) => e.preventDefault()}>
      {/* 1. 首屏核心：本手口令与下一步（严格区分候选待核 / 已核实 / 已失效） */}
      <div
        className={`gm-dice-spoken${
          reportKind === 'preview'
            ? ' is-preview'
            : reportKind === 'verified'
              ? ' is-verified'
              : ' is-idle'
        }`}
        role="status"
        aria-live="polite"
      >
        <div className="gm-dice-spoken-head">
          <div className="gm-dice-badges">
            <span className="gm-dice-spoken-tag">本手口令</span>
            {reportKind === 'preview' && (
              <span className="gm-dice-state-badge is-preview">候选待核对</span>
            )}
            {reportKind === 'verified' && (
              <span className="gm-dice-state-badge is-verified">{b.mode === 'unknown' || !b.mode ? '已按基础规则试算' : '已按输入计算'}</span>
            )}
          </div>
          {reportKind === 'preview' && b.faces.length > 0 && !busy && (
            <Button
              size="sm"
              variant="primary"
              label="核对无误，按此重算"
              onClick={() => void run(false)}
            />
          )}
        </div>
        {spoken ? (
          <strong>{spoken}</strong>
        ) : (
          <p className="gm-dice-spoken-sub">
            {expiredHint
              ? '上一条口令已超过 90 秒失效，请重新点「计算建议」或「3 秒后读一帧」。'
              : '点下方点数（或读一帧）后点「计算建议」。仅作手动参考，不会代点。'}
          </p>
        )}
        {reportKind === 'preview' && (
          <p className="gm-dice-spoken-sub">
            单帧识别仅供参考，请先对照下方槽位核实点数与规则再点击「核对无误，按此重算」。
          </p>
        )}
      </div>

      {/* 读帧倒计时：放在 fieldset 外，随时可取消且不丢失输入 */}
      {countdown !== null && (
        <div className="gm-dice-countdown" role="status" aria-live="polite">
          <span>请在 {countdown} 秒内切回鸣潮，保持游戏在前台。</span>
          <Button size="sm" variant="secondary" label="取消读帧" onClick={cancelCountdown} />
        </div>
      )}

      {/* 迟到/外部推送局面提示：绝不静默覆盖玩家正在修改的内容 */}
      {pending && (
        <div className="gm-dice-pending" role="status">
          <span>收到{pending.preview ? '新单帧候选' : '新局面'}，已保留你刚改的内容。</span>
          <div className="gm-dice-row">
            <Button
              size="sm"
              variant="secondary"
              label="用新局面替换手填"
              onClick={() => {
                if (isFresh(pending)) {
                  pushUndo('替换新局面');
                  accept(pending);
                } else {
                  setPending(null);
                  setExpiredHint(true);
                }
              }}
            />
            <Button size="sm" variant="ghost" label="忽略" onClick={() => { dismiss(pending.at); setPending(null); }} />
          </div>
        </div>
      )}

      {/* 错误提示（不伪装成口令，不清空草稿） */}
      {errorMsg && (
        <div className="gm-dice-alert" role="alert">
          <span>{errorMsg}</span>
          <Button size="sm" variant="ghost" label="知道了" onClick={() => setErrorMsg('')} />
        </div>
      )}

      <fieldset disabled={busy}>
        {/* 2. 左到右点数槽位：点击任意一颗即可原地改错 */}
        <div className="gm-dice-slots-wrap">
          <div className="gm-dice-slots-head">
            <span>
              <strong>场内点数</strong>（从左到右，点任意一颗直接改）
            </span>
            <span>{b.faces.length} / 6 颗</span>
          </div>
          <div className="gm-dice-slots" role="group" aria-label="从左到右的点数槽位">
            {[0, 1, 2, 3, 4, 5].map((idx) => {
              const ch = b.faces[idx];
              const active = activeSlot === idx;
              if (!ch) {
                return (
                  <div key={idx} className="gm-dice-slot is-empty" aria-hidden="true">
                    <span className="gm-dice-slot-idx">#{idx + 1}</span>
                    <span className="gm-dice-slot-val">—</span>
                  </div>
                );
              }
              return (
                <button
                  key={idx}
                  type="button"
                  className={`gm-dice-slot${active ? ' is-active' : ''}`}
                  aria-pressed={active}
                  aria-label={`第 ${idx + 1} 颗，当前 ${ch} 点，点击改错`}
                  onClick={() => setActiveSlot(active ? null : idx)}
                  onKeyDown={(e) => handleSlotKeyDown(e, idx)}
                >
                  <span className="gm-dice-slot-idx">第{idx + 1}颗</span>
                  <span className="gm-dice-slot-val">{ch}</span>
                </button>
              );
            })}
          </div>

          {activeSlot !== null && b.faces[activeSlot] && (
            <div className="gm-dice-slot-editor" role="region" aria-label="单颗改错">
              <div className="gm-dice-slot-editor-head">
                <span>
                  把第 {activeSlot + 1} 颗（{b.faces[activeSlot]} 点）改成：
                </span>
                <button
                  type="button"
                  className="gm-dice-key is-danger"
                  onClick={() => {
                    removeSlot(activeSlot, `删第 ${activeSlot + 1} 颗`);
                  }}
                >
                  移除这颗
                </button>
              </div>
              <div className="gm-dice-pad">
                {[1, 2, 3, 4, 5, 6].map((v) => (
                  <button
                    key={v}
                    type="button"
                    className="gm-dice-key"
                    onClick={() => handleKeyPad(v)}
                  >
                    {v}
                  </button>
                ))}
                <button
                  type="button"
                  className="gm-dice-key is-back"
                  onClick={() => setActiveSlot(null)}
                >
                  取消
                </button>
              </div>
            </div>
          )}

          {/* 快捷追加键（单颗改错时折叠避免双键盘重复）+ 直接输入框 */}
          {activeSlot === null && (
            <div className="gm-dice-pad" aria-label="快捷点数键盘">
              {[1, 2, 3, 4, 5, 6].map((v) => (
                <button
                  type="button"
                  key={v}
                  className="gm-dice-key"
                  onClick={() => handleKeyPad(v)}
                  disabled={b.faces.length >= 6}
                  aria-label={`追加 ${v}`}
                >
                  {v}
                </button>
              ))}
              <button
                type="button"
                className="gm-dice-key is-back"
                disabled={!b.faces.length}
                onClick={() => removeSlot(b.faces.length - 1, '退格')}
              >
                退格
              </button>
            </div>
          )}
          <label>
            手动输入或粘贴（1–6 点，最多六颗）
            <input
              autoFocus
              inputMode="numeric"
              value={b.faces}
              maxLength={18}
              placeholder="例如 1153"
              onChange={(e) => {
                const faces = cleanFaces(e.target.value);
                if (!/^[1-6]{0,6}$/.test(faces)) {
                  setErrorMsg('点数只能填 1 到 6，最多六颗');
                  return;
                }
                if (faces !== b.faces && (b.laurel || b.star)) {
                  edit({ faces, outside: null, laurel: null, star: null }, '修改点数');
                  setMsg('点数已重新输入，请重新核对桂冠、星痕位置。');
                } else {
                  edit({ faces, outside: null });
                }
              }}
            />
          </label>
        </div>

        {/* 3. 常用核心动作前置 */}
        <div className="gm-dice-row">
          <Button
            variant="primary"
            label="计算建议"
            isLoading={busy && countdown === null}
            onClick={() => void run(false)}
          />
          <Button
            label="3 秒后读一帧"
            variant="secondary"
            isDisabled={busy}
            onClick={() => void run(true)}
          />
          <Button label="重填" variant="ghost" onClick={handleReset} />
          {lastUndo && (
            <Button
              label={`撤销${lastUndo.label}`}
              variant="ghost"
              onClick={handleUndo}
            />
          )}
        </div>

        {/* 4. 常用数值 */}
        <div className="gm-dice-fields">
          {field('bank', '回合累分')}
          {field('enemy', '对手血量')}
          {field('own', '我方血量')}
          {field('outside', '场外数量（可留空）')}
        </div>

        {/* 5. 复杂规则、特殊位置与权重折叠（顶部实时回显摘要） */}
        <details className="gm-dice-fold">
          <summary>
            <span>规则、特殊位置与权重</span>
            <span className="gm-dice-fold-meta">{ruleSummary}</span>
          </summary>
          <div className="gm-dice-fold-body">
            <label>
              本局规则 · 仅选已确认生效的单项
              <select
                value={b.mode || 'unknown'}
                onChange={(e) => {
                  edit(
                    {
                      mode: e.target.value,
                      disabled: false,
                      settle: false,
                      star: null,
                      laurel: null,
                    },
                    '切规则',
                  );
                }}
              >
                <option value="unknown">效果或等级待确认 · 只查基础分</option>
                <option value="normal">普通骰 · 或仅下方指定的特殊位置</option>
                <option value="rock1">深岩徽记 Ⅰ · 单1和5加分</option>
                <option value="rock2">深岩徽记 Ⅱ · 另加四颗以上组合</option>
                <option value="copy">暗金 · 已完成复制，按显示点数</option>
                <option value="fire">环境 · 焚燃 Ⅴ（不足500清零）</option>
                <option value="rock">深岩徽记 Ⅲ</option>
                <option value="pairs">聚响徽记 Ⅲ · 对子候选</option>
                <option value="balance">环境 · 衡平 Ⅰ</option>
                <option value="pearl">珠光贝母 · 本回合尚未触发</option>
              </select>
            </label>
            {(b.mode.startsWith('rock') || b.mode === 'pairs') && (
              <label className="gm-dice-check">
                <input
                  type="checkbox"
                  checked={!!b.disabled}
                  onChange={(e) => edit({ disabled: e.target.checked, settle: false })}
                />
                <span>对手已完全禁用徽记，其余按普通规则</span>
              </label>
            )}
            <label className="gm-dice-check">
              <input
                type="checkbox"
                checked={!!b.settle}
                onChange={(e) => edit({ settle: e.target.checked })}
              />
              <span>确认可结算且按分数等额造成伤害</span>
            </label>
            <label>
              全选后结算按钮
              <select
                aria-label="全选后结算按钮"
                value={b.full_stop == null ? 'unknown' : String(b.full_stop)}
                onChange={(e) =>
                  edit({
                    full_stop: e.target.value === 'unknown' ? null : e.target.value === 'true',
                  })
                }
              >
                <option value="unknown">未确认 · 只给条件建议</option>
                <option value="true">确认能点</option>
                <option value="false">确认不能点</option>
              </select>
            </label>
            {b.mode === 'normal' && (
              <div className="gm-dice-fields">
                {field('laurel', '桂冠方块位置（从 1 起）')}
                {field('star', '星痕位置（1点且本轮可用）')}
              </div>
            )}
            <label>
              独立同分布的六面权重 · 按 1 到 6
              <input
                placeholder="例如 2 1 1 1 1 1"
                value={weights}
                onChange={(e) => {
                  editVerRef.current += 1;
                  setWeights(e.target.value);
                  setErrorMsg('');
                  clearAdvice(true);
                }}
              />
            </label>
            <p className="gm-dice-hint">
              普通骰留空按均匀计算。偏心未知、复制、额外骰或多重效果请选「待确认」。
            </p>
          </div>
        </details>
      </fieldset>

      {/* 详细算分说明（仅在有内容时展示） */}
      {msg && <output aria-live="polite">{msg}</output>}

      {/* 6. 首次上手：操作示例与语音播报条件（不未经探测声称可播） */}
      <details className="gm-dice-fold">
        <summary>
          <span>首次上手：操作示例与语音条件</span>
          <span className="gm-dice-fold-meta">缺模型仍可手动</span>
        </summary>
        <div className="gm-dice-fold-body">
          <div className="gm-dice-row">
            <Button size="sm" variant="secondary" label="填入示例局面" onClick={fillExample} />
            <span className="gm-dice-hint">仅作体验示例（1153），不代表当前对局。</span>
          </div>
          <ul>
            <li>
              <strong>怎么用：</strong>从左到右点出点数，填累分和敌血后点「计算建议」；看错某颗时直接点对应槽位单颗修改，不用重输。
            </li>
            <li>
              <strong>语音口令与条件：</strong>可说「鸣潮普通骰 1153，已攒500，对手血量750」，90 秒内可追问「第二颗改成五」「这把 15」「新开一局」。是否出声取决于本机语音模型/服务是否就绪，<strong>缺模型或未配置语音时仍可纯手动使用本界面</strong>。
            </li>
            <li>
              <strong>判定边界：</strong>仅比较下一投即停的均分（空掷按本回合归零），不是胜率；仅在前台读取一帧，文字和红底点阵候选需人工核对。本工具绝不代点、不模拟输入、不注入游戏。
            </li>
            <li>
              <strong>入门与规则来源：</strong>挑战艾莉盖特拿深岩、布里吉特拿聚响；挑战与对决分开，仅对决失败有旧瓶盖损失风险。规则参考国服徽记面板、NOD Wiki 和 Tooltip Square Up。
            </li>
          </ul>
        </div>
      </details>
    </form>
  );
}

export default function WuwaDesk({ initial, report, game, close, auto }: Props) {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState('');
  const [manual, setManual] = useState(false);
  async function changeAuto() {
    if (busy) return;
    setBusy(true);
    setFailure('');
    try {
      await dispatchCoreCommand({ cmd: 'dice_auto', payload: !auto?.enabled });
    } catch (e) {
      setFailure(e instanceof Error ? e.message : '无法更改自动指导设置，请重试');
    } finally {
      setBusy(false);
    }
  }
  const [dice, toggle] = useState(initial === 'dice');
  const lastGameRef = useRef(game);
  const lastAtRef = useRef<number | undefined>(report?.at);
  const switchedAtRef = useRef(0);
  const blockedAtsRef = useRef<Set<number>>(new Set());
  const origin = useRef<HTMLElement | null>(null);

  if (game !== lastGameRef.current) {
    if (lastAtRef.current !== undefined) blockedAtsRef.current.add(lastAtRef.current);
    lastGameRef.current = game;
    // 换局瞬间记下隔离时间点与已见旧时间戳，防止旧局回包或同毫秒残留串入新局
    switchedAtRef.current = Date.now();
  }
  const current =
    report &&
    report.at >= switchedAtRef.current &&
    !blockedAtsRef.current.has(report.at) &&
    isFresh(report)
      ? report
      : null;
  if (report?.at !== undefined) lastAtRef.current = report.at;

  const isGuiding = Boolean(auto?.active || auto?.cue?.trim());
  const isEnabled = Boolean(auto?.enabled);
  const cueText = auto?.cue?.trim() ?? '';
  const voiceChannelText =
    auto?.voice_source === 'sapi'
      ? '当前使用：本机中文语音兜底（配好搭档语音后自动切回搭档音色）'
      : '当前使用：当前搭档音色 + 电影字幕';

  const change = (open: boolean) => {
    if (!open) close();
  };

  return (
    <Dialog className="gm-wuwa-dialog" isOpen onOpenChange={change} width={780} maxHeight="90dvh" padding={4}>
      <DialogHeader
        title="鸣潮 4.0 · 游戏适配"
        onOpenChange={change}
      />
      <div className="gm-desk-body">
        <nav className="gm-wuwa-tabs" role="tablist" aria-label="鸣潮 4.0 适配视图">
          <button
            type="button"
            role="tab"
            aria-selected={dice}
            className={`gm-wuwa-tab${dice ? ' is-active' : ''}`}
            onClick={() => toggle(true)}
          >
            方块对决自动适配
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={!dice}
            className={`gm-wuwa-tab${!dice ? ' is-active' : ''}`}
            onClick={() => {
              toggle(false);
              requestAnimationFrame(() => origin.current?.focus());
            }}
          >
            4.0 活动与地图
          </button>
        </nav>

        <div hidden={dice} style={{ display: dice ? 'none' : undefined }}>
          <Wuwa40Panel
            onOpenDice={() => {
              origin.current = document.activeElement as HTMLElement;
              toggle(true);
            }}
          />
        </div>

        {dice && (
          <section className="gm-dice" aria-label="方块对决自动适配">
            <section
              className={`gm-dice-spoken ${isGuiding || isEnabled ? 'is-verified' : 'is-idle'}`}
            >
              <header className="gm-dice-spoken-head">
                <div className="gm-dice-badges">
                  <span className="gm-dice-spoken-tag">自动适配</span>
                  <span
                    className={`gm-dice-state-badge ${isGuiding || isEnabled ? 'is-verified' : 'is-idle'}`}
                  >
                    {isGuiding ? '方块对决指导中' : isEnabled ? '自动待机' : '已暂停'}
                  </span>
                </div>
                <Button
                  size="sm"
                  variant={isEnabled ? 'secondary' : 'primary'}
                  label={
                    busy
                      ? '切换中…'
                      : isEnabled
                        ? '自动指导：已开启（记住设置）'
                        : '自动指导：已暂停'
                  }
                  isDisabled={busy}
                  onClick={() => void changeAuto()}
                />
              </header>

              <p className="gm-dice-spoken-sub">
                {isEnabled
                  ? '已随《鸣潮》附着自动就绪，进方块对决自动以当前搭档音色播报并上屏电影字幕，无需打开此窗口。'
                  : '自动指导已暂停；点击右上角按钮开启后将记住设置，随《鸣潮》附着自动就绪。'}
              </p>

              <div className="gm-dice-channel">{voiceChannelText}</div>

              {cueText && (
                <div className="gm-dice-cue" role="status" aria-live="polite">
                  <span className="gm-dice-cue-label">实时口令</span>
                  <strong>{cueText}</strong>
                </div>
              )}

              {(failure || auto?.message) && (
                <output aria-live="polite">{failure || auto?.message}</output>
              )}

              {auto?.voice_error && (
                <div className="gm-dice-alert" role="alert">
                  <span>
                    当前语音通道不可用。请检查搭档语音配置，或在 Windows 语言设置中安装中文（简体）语音包并确认输出设备后重试。
                  </span>
                </div>
              )}
            </section>

            <p className="gm-dice-hint">
              仅识别前台鸣潮客户端的 16∶9 对局。切出即停，不保存或上传画面，按基础分估算，特殊效果以游戏为准，绝不代点或注入游戏。
            </p>

            <div className="gm-dice-troubleshoot">
              <Button
                size="sm"
                variant="ghost"
                label={manual ? '收起排查与手动纠错' : '排查与手动纠错'}
                aria-expanded={manual}
                onClick={() => setManual((prev) => !prev)}
              />
              {manual && <DiceForm key={game} report={current} />}
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}
