import type { AnnouncerCliId } from '../types/announcer';

/**
 * 纯白浅色风格的极简矢量图标组件：
 * 每个 AI 工具 / 桌面应用配备专属柔和色调底板 + 清晰几何线条图形。
 */

interface IconProps {
  id: string;
  size?: number;
}

interface IconPalette {
  bg: string;
  fg: string;
}

const PALETTES: Record<string, IconPalette> = {
  // AI CLI / Harness
  workbuddy: { bg: '#e8f3ff', fg: '#1677ff' },
  workbuddy_ai: { bg: '#f0eaff', fg: '#6b46f5' },
  codebuddy: { bg: '#e6f7f2', fg: '#0d9488' },
  codex: { bg: '#eff3f8', fg: '#1e293b' },
  antigravity: { bg: '#e8f0fe', fg: '#2563eb' },
  claude: { bg: '#fef2e8', fg: '#c25e1e' },
  dsh: { bg: '#f1f5f9', fg: '#475569' },

  // 桌面软件与聊天提醒
  weixin: { bg: '#e8f8ee', fg: '#07a354' },
  teams: { bg: '#eceeff', fg: '#4b53bc' },
  qq: { bg: '#e6f4ff', fg: '#1296db' },
  feishu: { bg: '#e6f5ff', fg: '#0f73ee' },
  dingtalk: { bg: '#e6f2ff', fg: '#1677ff' },
  chatgpt: { bg: '#e8f7f3', fg: '#0f766e' },
  orca: { bg: '#eef2ff', fg: '#3b4fd4' },
  muse: { bg: '#fcecf5', fg: '#c0267a' },
  default: { bg: '#f1f5f9', fg: '#475569' },
};

function resolveIconKey(raw: string): string {
  const s = raw.trim().toLowerCase();
  if (s === 'workbuddy_ai' || s.includes('workbuddyai') || s.includes('workbuddy ai')) return 'workbuddy_ai';
  if (s.includes('workbuddy')) return 'workbuddy';
  if (s.includes('codebuddy')) return 'codebuddy';
  if (s.includes('chatgpt') || s.includes('openai.codex') || s.includes('openai.chatgpt')) return 'chatgpt';
  if (s === 'codex') return 'codex';
  if (s.includes('antigravity')) return 'antigravity';
  if (s.includes('claude')) return 'claude';
  if (s === 'dsh') return 'dsh';
  if (s.includes('weixin') || s.includes('wechat') || s.includes('微信')) return 'weixin';
  if (s.includes('teams')) return 'teams';
  if (s === 'qq' || s.includes('tencent.qq')) return 'qq';
  if (s.includes('feishu') || s.includes('lark') || s.includes('飞书')) return 'feishu';
  if (s.includes('dingtalk') || s.includes('钉钉')) return 'dingtalk';
  if (s.includes('orca')) return 'orca';
  if (s.includes('muse')) return 'muse';
  return 'default';
}

function renderGlyph(key: string) {
  switch (key) {
    case 'workbuddy':
      return (
        <>
          <rect x="4" y="6" width="16" height="12" rx="4" />
          <circle cx="9.2" cy="12" r="1.2" fill="currentColor" stroke="none" />
          <circle cx="14.8" cy="12" r="1.2" fill="currentColor" stroke="none" />
          <path d="M9.5 15.2c1.4 1 3.6 1 5 0" />
        </>
      );
    case 'workbuddy_ai':
      return (
        <>
          <path d="M12 3.8l2 5 5 2-5 2-2 5-2-5-5-2 5-2z" />
          <circle cx="18.2" cy="6.2" r="1.1" fill="currentColor" stroke="none" />
        </>
      );
    case 'codebuddy':
      return (
        <>
          <path d="M8.5 8.5L5 12l3.5 3.5" />
          <path d="M15.5 8.5L19 12l-3.5 3.5" />
          <path d="M13.2 7l-2.4 10" />
        </>
      );
    case 'codex':
      return (
        <>
          <rect x="4" y="5" width="16" height="14" rx="3" />
          <path d="M8.5 10l2.8 2-2.8 2" />
          <path d="M13 14h3" />
        </>
      );
    case 'antigravity':
      return (
        <>
          <path d="M12 4.2l6.2 14.2-2.8 1-3.4-7.6-3.4 7.6-2.8-1z" />
          <path d="M9.2 14.6h5.6" />
        </>
      );
    case 'claude':
      return (
        <>
          <path d="M12 4.5v15M4.5 12h15M6.7 6.7l10.6 10.6M17.3 6.7L6.7 17.3" />
        </>
      );
    case 'dsh':
      return (
        <>
          <path d="M12 4.5l7 3.8-7 3.8-7-3.8z" />
          <path d="M5 12.2l7 3.8 7-3.8" />
          <path d="M5 16l7 3.8 7-3.8" />
        </>
      );
    case 'weixin':
      return (
        <>
          <path d="M10 6.2c-3.1 0-5.6 2-5.6 4.5 0 1.3.7 2.5 1.9 3.3l-.5 2 2-.9c.7.2 1.4.3 2.2.3" />
          <path d="M14.5 10.4c2.7 0 4.9 1.7 4.9 3.8 0 1.1-.6 2.1-1.6 2.8l.4 1.6-1.7-.8c-.6.2-1.3.3-2 .3-2.7 0-4.9-1.7-4.9-3.9 0-2.1 2.2-3.8 4.9-3.8z" />
        </>
      );
    case 'teams':
      return (
        <>
          <rect x="4" y="7" width="11" height="11" rx="2.5" />
          <path d="M7.5 10.8h4M9.5 10.8v4.2" />
          <circle cx="17.5" cy="9.2" r="2.1" />
          <path d="M15.4 17.5c.8-.9 2-.9 4.2-.2" />
        </>
      );
    case 'qq':
      return (
        <>
          <path d="M12 5.2c-2.6 0-4.3 2.1-4.3 5 0 2.7.5 5.8 1.7 6.8.7.6 1.5 1 2.6 1s1.9-.4 2.6-1c1.2-1 1.7-4.1 1.7-6.8 0-2.9-1.7-5-4.3-5z" />
          <circle cx="10.4" cy="10.2" r="0.8" fill="currentColor" stroke="none" />
          <circle cx="13.6" cy="10.2" r="0.8" fill="currentColor" stroke="none" />
          <path d="M9.6 12.6c1.5.9 3.3.9 4.8 0" />
        </>
      );
    case 'feishu':
      return (
        <>
          <path d="M5.5 16.5L11 5.5l4.2 5.5 3.3-2.2-3 7.7H5.5z" />
          <path d="M9.5 16.5l3.5-4.2" />
        </>
      );
    case 'dingtalk':
      return (
        <>
          <path d="M18.2 6.2L5.2 11.4l4.7 2.2 1.8 4.8 2.8-3.2 3.7-9z" />
          <path d="M9.9 13.6l5-4.2" />
        </>
      );
    case 'chatgpt':
      return (
        <>
          <circle cx="12" cy="12" r="6.8" />
          <path d="M8.8 12.2c0-1.9 1.4-3.4 3.2-3.4s3.2 1.5 3.2 3.4-1.4 3.4-3.2 3.4" />
          <circle cx="12" cy="12" r="1.2" fill="currentColor" stroke="none" />
        </>
      );
    case 'orca':
      return (
        <>
          <path d="M4.5 14c1.6-4.2 4.9-6.8 9.2-6.8 2.2 0 4.2.9 5.8 2.4-1.5 3.6-4.7 6.2-9 6.2-2.2 0-4.3-.6-6-1.8z" />
          <circle cx="14.5" cy="10.8" r="1" fill="currentColor" stroke="none" />
        </>
      );
    case 'muse':
      return (
        <>
          <path d="M6.5 16.5V8.8l3.5 4.4 2-2.6 2 2.6 3.5-4.4v7.7" />
        </>
      );
    default:
      return (
        <>
          <rect x="4.5" y="4.5" width="15" height="15" rx="4" />
          <path d="M9 12h6M12 9v6" />
        </>
      );
  }
}

export function AnnouncerAppIcon({ id, size = 38 }: IconProps) {
  const key = resolveIconKey(id);
  const palette = PALETTES[key] ?? PALETTES.default;
  const glyphSize = Math.round(size * 0.56);
  return (
    <span
      className="gm-announcer-app-icon"
      style={{
        width: size,
        height: size,
        background: palette.bg,
        color: palette.fg,
      }}
      aria-hidden="true"
    >
      <svg
        width={glyphSize}
        height={glyphSize}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.9"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        {renderGlyph(key)}
      </svg>
    </span>
  );
}

export function AnnouncerCliIcon({ cliId, size = 38 }: { cliId: AnnouncerCliId; size?: number }) {
  return <AnnouncerAppIcon id={cliId} size={size} />;
}
