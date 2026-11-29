import { Theme } from '@astryxdesign/core';
import { neutralTheme } from '@astryxdesign/theme-neutral';
import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import {
  applyNativeMaterial,
  applyNativeWindowTheme,
  syncAppearanceToNative,
} from './native';

export type ThemePreference = 'auto' | 'light' | 'dark';

/** 原生窗口材质：system = 亚克力/云母透出桌面；none = 关闭。 */
export type WindowMaterial = 'system' | 'none';

/** 界面外观偏好与性能开关。 */
export interface AppearancePreferences {
  theme: ThemePreference;
  /** 手动关闭所有透明/模糊效果（等同 data-perf="low"）。 */
  reduceTransparency: boolean;
  /** 游戏附着时自动降级为实色，减少界面渲染开销。 */
  autoDegrade: boolean;
}

const STORAGE_KEY = 'gamemate_theme_preference';
const EFFECTS_KEY = 'gamemate_appearance_effects';

const DEFAULT_EFFECTS = { reduceTransparency: false, autoDegrade: true };

function readEffects(): { reduceTransparency: boolean; autoDegrade: boolean } {
  try {
    const raw = localStorage.getItem(EFFECTS_KEY);
    if (!raw) return DEFAULT_EFFECTS;
    const parsed = JSON.parse(raw) as Partial<typeof DEFAULT_EFFECTS>;
    return {
      reduceTransparency: parsed.reduceTransparency === true,
      autoDegrade: parsed.autoDegrade !== false,
    };
  } catch {
    return DEFAULT_EFFECTS;
  }
}

export function loadEffectsPreference(): { reduceTransparency: boolean; autoDegrade: boolean } {
  return readEffects();
}

function writeEffects(next: { reduceTransparency: boolean; autoDegrade: boolean }): void {
  try {
    localStorage.setItem(EFFECTS_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage write errors.
  }
}

/** 读取持久化主题偏好；默认夜间（迁移约定：老用户升级后外观不变）。 */
export function loadThemePreference(): ThemePreference {
  try {
    // gm_theme 查询参数优先（用于回归截图验证与排查）。
    const q = new URLSearchParams(window.location.search).get('gm_theme');
    if (q === 'light' || q === 'dark' || q === 'auto') {
      return q;
    }
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw === 'light' || raw === 'dark' || raw === 'auto' ? raw : 'dark';
  } catch {
    return 'dark';
  }
}

export function saveThemePreference(preference: ThemePreference): void {
  try {
    localStorage.setItem(STORAGE_KEY, preference);
  } catch {
    // Ignore storage write errors.
  }
}

/** 映射到 astryx Theme 的 mode：auto → system，由 OS 决定明暗。 */
export function resolveThemeMode(preference: ThemePreference): 'light' | 'dark' | 'system' {
  return preference === 'auto' ? 'system' : preference;
}

/** 首帧前同步 <html data-theme>，防止启动闪错主题；auto 时交给 reset.css 的 light dark。 */
export function applyPrePaintTheme(preference: ThemePreference): void {
  if (preference === 'light' || preference === 'dark') {
    document.documentElement.dataset.theme = preference;
  } else {
    document.documentElement.removeAttribute('data-theme');
  }
}

function setRootFlag(name: string, value: string): void {
  const root = document.documentElement;
  if (root.dataset[name] !== value) {
    root.dataset[name] = value;
  }
}

/**
 * 性能档位：data-perf="low" 让整套令牌换成实色、零模糊、关色斑与噪点。
 * 只在值变化时写 DOM，避免每次状态刷新都触发样式重算。
 */
export function applyPerfMode(low: boolean): void {
  setRootFlag('perf', low ? 'low' : 'full');
}

interface AppearanceContextValue {
  preferences: AppearancePreferences;
  setTheme: (next: ThemePreference) => void;
  setEffects: (next: { reduceTransparency: boolean; autoDegrade: boolean }) => void;
  /** 当前实际生效的原生材质。 */
  material: WindowMaterial;
  /** 是否处于降级档（手动减少透明效果，或游戏附着 + 自动降级）。 */
  perfLow: boolean;
  /** 由 App 在游戏附着状态变化时调用。 */
  setGameAttached: (attached: boolean) => void;
}

const AppearanceContext = createContext<AppearanceContextValue | null>(null);

export function useAppearance(): AppearanceContextValue {
  const ctx = useContext(AppearanceContext);
  if (!ctx) {
    throw new Error('useAppearance 必须在 GamemateThemeProvider 内使用');
  }
  return ctx;
}

/**
 * 根主题 Provider：管理外观偏好，解析后驱动 astryx Theme 与原生窗口。
 *
 * 两条独立管线：
 * - 主题：astryx mode + <html data-theme> + 系统标题栏明暗
 * - 材质：perfLow → data-perf="low"（令牌降级）+ 关闭原生材质 + data-material="none"
 */
export function GamemateThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setThemeState] = useState<ThemePreference>(() => loadThemePreference());
  const [effects, setEffectsState] = useState(() => readEffects());
  const [attached, setAttached] = useState(false);
  const [material, setMaterial] = useState<WindowMaterial>('none');
  const materialQueue = useRef<Promise<void>>(Promise.resolve());
  const transitionTimer = useRef<number | null>(null);

  const setTheme = (next: ThemePreference) => {
    if (next === theme) return;
    const root = document.documentElement;
    root.classList.add('gm-theme-switching');
    if (transitionTimer.current !== null) {
      window.clearTimeout(transitionTimer.current);
    }
    transitionTimer.current = window.setTimeout(() => {
      root.classList.remove('gm-theme-switching');
      transitionTimer.current = null;
    }, 320);
    saveThemePreference(next);
    syncAppearanceToNative({ theme: next, effects, material: 'system' });
    applyPrePaintTheme(next);
    setThemeState(next);
  };

  const setEffects = (next: { reduceTransparency: boolean; autoDegrade: boolean }) => {
    writeEffects(next);
    syncAppearanceToNative({ theme, effects: next, material: 'system' });
    setEffectsState(next);
  };

  useEffect(() => () => {
    if (transitionTimer.current !== null) {
      window.clearTimeout(transitionTimer.current);
      transitionTimer.current = null;
    }
    document.documentElement.classList.remove('gm-theme-switching');
  }, []);

  const perfLow =
    effects.reduceTransparency || (effects.autoDegrade && attached);

  // 性能档位：低档时令牌整组降级（实色、零模糊、关色斑与噪点）。
  useEffect(() => {
    applyPerfMode(perfLow);
  }, [perfLow]);

  // 原生窗口材质：降级或材质不可用时关闭；页面根背景随之透明或实色。
  const requestedMaterial: WindowMaterial = perfLow ? 'none' : 'system';
  useEffect(() => {
    let cancelled = false;
    if (requestedMaterial === 'none') setRootFlag('material', 'none');
    // 串行处理原生窗口调用，快速切换时旧请求不会覆盖新设置。
    materialQueue.current = materialQueue.current.then(async () => {
      if (cancelled) return;
      const enabled = await applyNativeMaterial(requestedMaterial);
      if (cancelled) return;
      const effectiveMaterial = enabled ? 'system' : 'none';
      setMaterial(effectiveMaterial);
      setRootFlag('material', effectiveMaterial);
    });
    return () => {
      cancelled = true;
    };
  }, [requestedMaterial]);

  // auto 清除原生窗口明暗覆盖，页面也由系统配色媒体查询接管。
  useEffect(() => {
    applyNativeWindowTheme(theme === 'auto' ? null : theme);
  }, [theme]);

  const preferences = useMemo<AppearancePreferences>(
    () => ({ theme, ...effects }),
    [theme, effects],
  );
  const value = useMemo<AppearanceContextValue>(
    () => ({
      preferences,
      setTheme,
      setEffects,
      material: perfLow ? 'none' : material,
      perfLow,
      setGameAttached: setAttached,
    }),
    [preferences, material, perfLow],
  );

  return (
    <AppearanceContext value={value}>
      <Theme theme={neutralTheme} mode={resolveThemeMode(theme)}>
        {children}
      </Theme>
    </AppearanceContext>
  );
}
