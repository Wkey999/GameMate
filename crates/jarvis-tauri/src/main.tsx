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
import { bootstrapAppearanceFromNative, isTauri } from './theme/native.ts';

const params = new URLSearchParams(window.location.search);
const view = isTauri() ? getCurrentWebviewWindow().label
  : params.get('view') ?? (params.get('gm_report') === '1' ? 'preparation-report' : 'main');
const isSubtitleView = view === 'subtitle';
const isPreparationReport = view === 'preparation-report';
if (isPreparationReport) document.title = 'GameMate · 启动准备报告';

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
          <App isPreparationReport={isPreparationReport} />
        </GamemateThemeProvider>
      )}
    </React.StrictMode>,
  );
}

void bootstrap();
