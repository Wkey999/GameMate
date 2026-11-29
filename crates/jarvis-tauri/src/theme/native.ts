import { invoke } from '@tauri-apps/api/core';

/** 与 Rust 侧持久化的外观配置（appearance.json）。 */
export interface NativeAppearanceConfig {
  theme: 'auto' | 'light' | 'dark';
  effects: { reduceTransparency: boolean; autoDegrade: boolean };
  material: 'system' | 'none';
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function invokeOrIgnore<T>(cmd: string, args?: Record<string, unknown>): Promise<T | undefined> {
  if (!isTauri()) return Promise.resolve(undefined);
  return invoke<T>(cmd, args).catch(() => undefined);
}

/** 启动时从 Rust 读取外观配置，写回 localStorage 种子（清缓存后外观不丢）。 */
export async function bootstrapAppearanceFromNative(): Promise<void> {
  if (!isTauri()) return;
  const saved = await Promise.race([
    invokeOrIgnore<NativeAppearanceConfig>('get_appearance'),
    new Promise<undefined>((resolve) => window.setTimeout(() => resolve(undefined), 800)),
  ]);
  if (!saved) return;
  try {
    if (saved.theme) localStorage.setItem('gamemate_theme_preference', saved.theme);
    if (saved.effects) {
      localStorage.setItem('gamemate_appearance_effects', JSON.stringify(saved.effects));
    }
  } catch {
    // Ignore storage write errors.
  }
}

let appearanceSaveQueue = Promise.resolve();

export function syncAppearanceToNative(config: NativeAppearanceConfig): void {
  appearanceSaveQueue = appearanceSaveQueue.then(async () => {
    await invokeOrIgnore('save_appearance', { config });
  });
}

/** 设置原生窗口材质，返回是否真正启用成功（失败则前端退回实色背景）。 */
export async function applyNativeMaterial(material: 'system' | 'none'): Promise<boolean> {
  const ok = await invokeOrIgnore<boolean>('apply_window_material', { material });
  return ok === true;
}

/** 让系统标题栏明暗跟随应用主题；null = 跟随系统。 */
export function applyNativeWindowTheme(theme: 'light' | 'dark' | null): void {
  void invokeOrIgnore('set_window_theme', { theme });
}

/** 首绘完成后显示窗口。 */
export function revealMainWindow(): void {
  void invokeOrIgnore('show_main_window');
}
