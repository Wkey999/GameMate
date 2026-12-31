import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { hasNativeWindowShell } from '../services/coreBridge';
import { isTauri } from '../theme/native';

/** 自绘窗口控制按钮（主窗口去掉了系统标题栏，标题栏区域透明以露出材质）。 */
export function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  const [supported, setSupported] = useState(false);

  useEffect(() => {
    if (!hasNativeWindowShell() || !isTauri()) return;
    let unlisten: (() => void) | undefined;
    let active = true;
    void (async () => {
      try {
        const win = getCurrentWindow();
        const [flag, fn] = await Promise.all([
          win.isMaximized(),
          win.onResized(() => {
            void win.isMaximized().then((m) => active && setMaximized(m));
          }),
        ]);
        if (!active) {
          fn();
          return;
        }
        setMaximized(flag);
        setSupported(true);
        unlisten = fn;
      } catch {
        // Browser preview: no window controls.
      }
    })();
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  if (!supported) return null;

  async function run(action: 'minimize' | 'toggleMaximize' | 'close') {
    if (!isTauri()) return;
    try {
      const win = getCurrentWindow();
      if (action === 'minimize') await win.minimize();
      else if (action === 'toggleMaximize') await win.toggleMaximize();
      else await win.close();
    } catch {
      // Ignore window command failures.
    }
  }

  return (
    <div className="gm-caption" onDoubleClick={(e) => e.stopPropagation()}>
      <button
        type="button"
        className="gm-caption-btn"
        onClick={() => void run('minimize')}
        aria-label="最小化"
        title="最小化"
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden>
          <path d="M0 5h10" stroke="currentColor" strokeWidth="1" />
        </svg>
      </button>
      <button
        type="button"
        className="gm-caption-btn"
        onClick={() => void run('toggleMaximize')}
        aria-label={maximized ? '还原' : '最大化'}
        title={maximized ? '还原' : '最大化'}
      >
        {maximized ? (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden>
            <path d="M2.5 2.5v-2h7v7h-2" fill="none" stroke="currentColor" strokeWidth="1" />
            <rect x="0.5" y="2.5" width="7" height="7" fill="none" stroke="currentColor" strokeWidth="1" />
          </svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden>
            <rect x="0.5" y="0.5" width="9" height="9" fill="none" stroke="currentColor" strokeWidth="1" />
          </svg>
        )}
      </button>
      <button
        type="button"
        className="gm-caption-btn is-close"
        onClick={() => void run('close')}
        aria-label="关闭"
        title="关闭"
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden>
          <path d="M0 0l10 10M10 0L0 10" stroke="currentColor" strokeWidth="1" />
        </svg>
      </button>
    </div>
  );
}
