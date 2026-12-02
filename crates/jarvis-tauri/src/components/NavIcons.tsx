import type { CSSProperties } from 'react';

/** 线宽 1.6、20 视窗的 SF Symbols 风格线性图标，跟随 currentColor。 */
const base = (props: { size?: number; style?: CSSProperties }) => ({
  width: props.size ?? 18,
  height: props.size ?? 18,
  viewBox: '0 0 20 20',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.6,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
  'aria-hidden': true,
  style: { flexShrink: 0, ...props.style },
});

type IconProps = { size?: number; style?: CSSProperties };

export function IconInfo(p: IconProps) {
  return (
    <svg {...base(p)}>
      <circle cx="10" cy="10" r="7.2" />
      <path d="M10 9v5M10 6.2v.1" />
    </svg>
  );
}

export function IconSpark(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M10 2.8l1.7 4.4 4.5 1.6-4.5 1.7L10 15l-1.7-4.5L3.8 8.8l4.5-1.6z" />
      <path d="M15.4 13.6l.8 2 2 .8-2 .8-.8 2-.8-2-2-.8 2-.8z" />
    </svg>
  );
}

export function IconHome(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M3.5 8.6 10 3.5l6.5 5.1v7.1a1.2 1.2 0 0 1-1.2 1.2H4.7a1.2 1.2 0 0 1-1.2-1.2z" />
      <path d="M7.8 16.9v-4.6h4.4v4.6" />
    </svg>
  );
}

export function IconPeople(p: IconProps) {
  return (
    <svg {...base(p)}>
      <circle cx="7.6" cy="6.8" r="2.6" />
      <path d="M2.8 16.2a4.8 4.8 0 0 1 9.6 0" />
      <path d="M13 4.6a2.4 2.4 0 0 1 0 4.5" />
      <path d="M14.2 11.7a4.3 4.3 0 0 1 3 4.5" />
    </svg>
  );
}

export function IconWaveform(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M2.5 10h1.6M6.2 6.4v7.2M9.6 3.8v12.4M13 6.4v7.2M15.9 10h1.6" />
    </svg>
  );
}

export function IconCaptions(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M3.2 4.8h13.6v8.4H9.3l-3.5 2.6v-2.6H3.2z" />
      <path d="M6.2 8.4h3M11 8.4h2.8M6.2 10.6h5.2" />
    </svg>
  );
}

export function IconPalette(p: IconProps) {
  return (
    <svg {...base(p)}>
      <circle cx="10" cy="10" r="7.2" />
      <path d="M10 2.8a7.2 7.2 0 0 0 0 14.4z" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IconShield(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M10 2.8 16.2 5v5c0 3.6-2.6 6.2-6.2 7.2C6.4 16.2 3.8 13.6 3.8 10V5z" />
      <path d="M7.3 9.9 9.2 11.8l3.6-3.6" />
    </svg>
  );
}

export function IconTray(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M3.2 12.2h13.6" />
      <path d="M3.2 12.2v2.2a1.2 1.2 0 0 0 1.2 1.2h11.2a1.2 1.2 0 0 0 1.2-1.2v-2.2" />
      <path d="M10 3.6v6.2M7.4 7.4 10 10l2.6-2.6" />
    </svg>
  );
}

export function IconClipboard(p: IconProps) {
  return (
    <svg {...base(p)}>
      <path d="M7.6 4.4H6.2a1.2 1.2 0 0 0-1.2 1.2v10.8a1.2 1.2 0 0 0 1.2 1.2h7.6a1.2 1.2 0 0 0 1.2-1.2V5.6a1.2 1.2 0 0 0-1.2-1.2h-1.4" />
      <rect x="7.6" y="3" width="4.8" height="2.8" rx="0.9" />
      <path d="M7.2 9h5.6M7.2 12h5.6M7.2 15h3.4" />
    </svg>
  );
}
