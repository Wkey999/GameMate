import '@astryxdesign/core/reset.css';
import '@astryxdesign/core/astryx.css';
import '@astryxdesign/theme-neutral/theme.css';
import '../../src/theme/tokens.css';
import '../../src/app.css';

import { Button, Heading, HStack, Text, Theme, Token, VStack } from '@astryxdesign/core';
import { neutralTheme } from '@astryxdesign/theme-neutral';
import React, { useEffect, useState } from 'react';
import ReactDOM from 'react-dom/client';
import GameContinuityPanel, {
  type GameContinuityAction,
  type GameContinuityPayload,
} from '../../src/components/GameContinuityPanel';

interface MockRecord {
  gameLabel: string;
  progress: string;
  goal: string;
  source: string;
  updatedAt: string;
  muted: boolean;
}

const INITIAL_GAMES: Record<string, MockRecord> = {
  elden: {
    gameLabel: '艾尔登法环',
    progress: '停在宁姆格福关前废墟赐福点，已拿到灵马哨笛，尚未进入史东薇尔城。',
    goal: '先探索南边啜泣半岛收集黄金种子，再回来挑战噩兆。',
    source: '隔离模拟 · 手动记录',
    updatedAt: '2026-12-26 19:00',
    muted: false,
  },
  wukong: {
    gameLabel: '黑神话：悟空',
    progress: '第一回黑风山 · 翠竹林白雾泽土地庙附近，刚解锁定身术进阶。',
    goal: '完成白衣秀士战斗并前往观音禅院。',
    source: '隔离模拟 · 离线快照',
    updatedAt: '2026-12-25 22:35',
    muted: true,
  },
  empty: {
    gameLabel: '',
    progress: '',
    goal: '',
    source: '',
    updatedAt: '',
    muted: false,
  },
};

function PreviewApp() {
  const [theme, setTheme] = useState<'light' | 'dark'>('dark');
  const [gameKey, setGameKey] = useState<'elden' | 'wukong' | 'empty'>('elden');
  const [records, setRecords] = useState<Record<string, MockRecord>>(INITIAL_GAMES);
  const [busy, setBusy] = useState(false);
  const [failNextSave, setFailNextSave] = useState(false);
  const [error, setError] = useState('');
  const [lastLog, setLastLog] = useState<string>('尚未触发操作');
  const [actionCount, setActionCount] = useState(0);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  const current = records[gameKey];

  function handleAction(action: GameContinuityAction, payload?: GameContinuityPayload) {
    setActionCount((n) => n + 1);
    setLastLog(
      payload
        ? `${action}: progress="${payload.progress}" | goal="${payload.goal}"`
        : `${action} (${current.gameLabel || 'empty'})`,
    );

    if (action === 'diagnose') {
      setError('');
      return;
    }

    setBusy(true);
    window.setTimeout(() => {
      if (action === 'save' && failNextSave) {
        setError('模拟保存失败：本机记录暂不可写，请重试。');
        setFailNextSave(false);
        setBusy(false);
        return;
      }

      setError('');
      setRecords((prev) => {
        const cur = prev[gameKey];
        if (!cur || !cur.gameLabel) return prev;
        if (action === 'save' && payload) {
          return {
            ...prev,
            [gameKey]: {
              ...cur,
              progress: payload.progress,
              goal: payload.goal,
              source: '隔离模拟 · 手动保存',
              updatedAt: '刚刚',
            },
          };
        }
        if (action === 'complete') {
          return {
            ...prev,
            [gameKey]: {
              ...cur,
              progress: cur.goal || cur.progress,
              goal: '',
              updatedAt: '刚刚（已标记完成）',
            },
          };
        }
        if (action === 'forget') {
          return {
            ...prev,
            [gameKey]: { ...cur, progress: '', goal: '', source: '', updatedAt: '' },
          };
        }
        if (action === 'mute') {
          return { ...prev, [gameKey]: { ...cur, muted: true } };
        }
        if (action === 'unmute') {
          return { ...prev, [gameKey]: { ...cur, muted: false } };
        }
        return prev;
      });
      setBusy(false);
    }, 60);
  }

  return (
    <Theme theme={neutralTheme} mode={theme}>
      <div
        style={{
          height: '100%',
          padding: '16px',
          background: 'var(--gm-bg)',
          color: 'var(--gm-text)',
          overflowY: 'auto',
          boxSizing: 'border-box',
        }}
      >
        <div style={{ maxWidth: 820, margin: '0 auto' }}>
          <VStack gap={3}>
            <HStack justify="between" align="center" wrap="wrap" gap={2}>
              <HStack gap={2} align="center" wrap="wrap">
                <Heading level={4}>GameContinuityPanel 预览</Heading>
                <Token label="组件模拟 · 隔离数据" size="sm" color="orange" />
              </HStack>
              <HStack gap={2} wrap="wrap">
                <Button
                  size="sm"
                  label={theme === 'dark' ? '切浅色' : '切深色'}
                  onClick={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
                />
                <Button
                  size="sm"
                  variant={gameKey === 'elden' ? 'primary' : 'secondary'}
                  label="艾尔登法环"
                  onClick={() => {
                    setError('');
                    setGameKey('elden');
                  }}
                />
                <Button
                  size="sm"
                  variant={gameKey === 'wukong' ? 'primary' : 'secondary'}
                  label="黑神话：悟空"
                  onClick={() => {
                    setError('');
                    setGameKey('wukong');
                  }}
                />
                <Button
                  size="sm"
                  variant={gameKey === 'empty' ? 'primary' : 'secondary'}
                  label="空态"
                  onClick={() => {
                    setError('');
                    setGameKey('empty');
                  }}
                />
                <Button
                  size="sm"
                  variant={failNextSave ? 'destructive' : 'ghost'}
                  label={failNextSave ? '下次保存将报错' : '模拟保存报错'}
                  onClick={() => setFailNextSave((f) => !f)}
                />
              </HStack>
            </HStack>

            <GameContinuityPanel
              gameLabel={current.gameLabel}
              progress={current.progress}
              goal={current.goal}
              source={current.source}
              updatedAt={current.updatedAt}
              muted={current.muted}
              busy={busy}
              error={error}
              onAction={handleAction}
            />

            <Text type="supporting" size="sm">
              <span data-testid="action-count">{actionCount}</span> 次回调 ·{' '}
              <span data-testid="action-log">{lastLog}</span>
            </Text>
          </VStack>
        </div>
      </div>
    </Theme>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <PreviewApp />
  </React.StrictMode>,
);
