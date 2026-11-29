import React from 'react';
import ReactDOM from 'react-dom/client';
import '@astryxdesign/core/reset.css';
import '@astryxdesign/core/astryx.css';
import '@astryxdesign/theme-neutral/theme.css';
import './theme/tokens.css';
import './app.css';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import App from './App.tsx';
import { SubtitleOverlay } from './components/SubtitleOverlay.tsx';
import {
  applyPerfMode,
  applyPrePaintTheme,
  GamemateThemeProvider,
  loadEffectsPreference,
  loadThemePreference,
} from './theme/ThemeProvider.tsx';
import { bootstrapAppearanceFromNative } from './theme/native.ts';

let isSubtitleView = new URLSearchParams(window.location.search).get('view') === 'subtitle';
try {
  if (getCurrentWebviewWindow().label === 'subtitle') {
    isSubtitleView = true;
  }
} catch {
  // Browser preview mode falls back to query string.
}

// 首帧前同步主题与性能档位，防止启动闪白/闪错主题（Provider 挂载后接管维护）。
async function bootstrap() {
  if (!isSubtitleView) {
    // 先从 Rust 侧读回外观（最多等 800ms），写进 localStorage 作为同步加载的种子。
    await bootstrapAppearanceFromNative();
    applyPrePaintTheme(loadThemePreference());
    applyPerfMode(loadEffectsPreference().reduceTransparency);
  }

  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      {isSubtitleView ? (
        <SubtitleOverlay />
      ) : (
        <GamemateThemeProvider>
          <App />
        </GamemateThemeProvider>
      )}
    </React.StrictMode>,
  );
}

void bootstrap();
