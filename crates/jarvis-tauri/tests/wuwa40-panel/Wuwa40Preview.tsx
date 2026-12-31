import '@astryxdesign/core/reset.css';
import '@astryxdesign/core/astryx.css';
import '@astryxdesign/theme-neutral/theme.css';
import '../../src/theme/tokens.css';
import '../../src/app.css';

import { Button, HStack, Text, Theme, Token, VStack } from '@astryxdesign/core';
import { neutralTheme } from '@astryxdesign/theme-neutral';
import React, { useEffect, useState } from 'react';
import ReactDOM from 'react-dom/client';
import Wuwa40Panel from '../../src/components/Wuwa40Panel';

function Preview() {
  const [theme, setTheme] = useState<'light' | 'dark'>('dark');
  const [diceCalls, setDiceCalls] = useState(0);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  return (
    <Theme theme={neutralTheme} mode={theme}>
      <div
        style={{
          height: '100%',
          overflowY: 'auto',
          padding: '16px',
          background: 'var(--gm-bg)',
          color: 'var(--gm-text)',
          boxSizing: 'border-box',
        }}
      >
        <div style={{ maxWidth: 960, margin: '0 auto' }}>
          <VStack gap={3}>
            <HStack justify="between" align="center" wrap="wrap" gap={2}>
              <HStack gap={2} align="center" wrap="wrap">
                <Token label="独立测试夹具 · 非正式数据" size="sm" color="orange" />
                <Text size="sm" type="supporting">
                  <span data-testid="dice-calls">{diceCalls}</span> 次打开骰子实战
                </Text>
              </HStack>
              <Button
                size="sm"
                label={theme === 'dark' ? '切浅色' : '切深色'}
                onClick={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
              />
            </HStack>

            <Wuwa40Panel onOpenDice={() => setDiceCalls((n) => n + 1)} />
          </VStack>
        </div>
      </div>
    </Theme>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Preview />
  </React.StrictMode>,
);
