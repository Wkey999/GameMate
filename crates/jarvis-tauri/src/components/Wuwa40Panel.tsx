import {
  Button,
  Card,
  Divider,
  Heading,
  HStack,
  Text,
  TextInput,
  Token,
  VStack,
} from '@astryxdesign/core';
import { useEffect, useMemo, useState, type CSSProperties } from 'react';
import catalogData from '../wuwa40/catalog.json';
import guidesData from '../wuwa40/guides.json';
import './Wuwa40Panel.css';

export type WuwaEntryKind = 'event' | 'region' | 'mechanic' | 'build';
export type WuwaEntryVerified = 'official' | 'community' | 'pending';

export interface WuwaEntry {
  id: string;
  kind: WuwaEntryKind;
  title: string;
  aliases: string[];
  summary: string;
  requirements: string[];
  steps: string[];
  pitfalls: string[];
  sources: string[];
  verified: WuwaEntryVerified;
  start: string | null;
  end: string | null;
  permanent: boolean;
}

export interface Wuwa40PanelProps {
  onOpenDice: () => void;
}

type MainTab = 'events' | 'regions' | 'mechanics' | 'all';
type TimePhase = 'version' | 'maintenance' | 'active' | 'permanent' | 'upcoming' | 'ended' | 'unknown';
type TriState = 'unknown' | 'yes' | 'no';
type CompletionState = 'unknown' | 'in_progress' | 'done';
type RegionLayer = 'unknown' | 'surface' | 'underwater';
type RegionSeason = 'unknown' | 'dry' | 'wet' | 'storm';
type VerifiedFilter = 'all' | WuwaEntryVerified;
type MechFilter = 'all' | 'mechanic' | 'build';

type GuideRewardType = 'permanent' | 'limited' | 'unknown';

interface WuwaGuideStep {
  hint: string;
  next: string;
  success: string[];
  notFound: string[];
  byLayer?: Partial<Record<RegionLayer, string[]>>;
  bySeason?: Partial<Record<RegionSeason, string[]>>;
}

interface WuwaGuide {
  rewardType: GuideRewardType;
  alsoKnownAs?: string[];
  entry: string;
  next: string;
  success: string[];
  notFound: string[];
  byLayer?: Partial<Record<RegionLayer, string[]>>;
  bySeason?: Partial<Record<RegionSeason, string[]>>;
  steps?: WuwaGuideStep[];
  related?: string[];
  sources?: string[];
  gaps?: string[];
}

interface EntryPersonalState {
  unlocked: TriState;
  completion: CompletionState;
  claimed: TriState;
}

interface RegionGuideState {
  layer: RegionLayer;
  season: RegionSeason;
  stepIndex: number;
  showAllSteps: boolean;
  notice: string;
}

interface UndoSnapshot {
  label: string;
  personalStates: Record<string, EntryPersonalState>;
  regionStates: Record<string, RegionGuideState>;
  photoSteps: Record<string, number>;
  guideSteps: Record<string, number>;
  guideShowAll: Record<string, boolean>;
  selectedId: string | null;
  activeTab: MainTab;
}

const EMPTY_PERSONAL: EntryPersonalState = {
  unlocked: 'unknown',
  completion: 'unknown',
  claimed: 'unknown',
};

const EMPTY_REGION: RegionGuideState = {
  layer: 'unknown',
  season: 'unknown',
  stepIndex: 0,
  showAllSteps: false,
  notice: '',
};

const KIND_LABELS: Record<WuwaEntryKind, string> = {
  event: '活动',
  region: '区域',
  mechanic: '机制',
  build: '角色与配装',
};

const VERIFIED_META: Record<
  WuwaEntryVerified,
  { label: string; color: 'green' | 'orange' | 'gray' }
> = {
  official: { label: '官方核实', color: 'green' },
  community: { label: '社区线索', color: 'orange' },
  pending: { label: '待核实', color: 'gray' },
};

const PHASE_META: Record<
  TimePhase,
  { label: string; color: 'blue' | 'green' | 'purple' | 'gray' | 'yellow' }
> = {
  version: { label:'4.0 更新后开放',color:'blue' },
  maintenance: { label:'至 4.1 维护前',color:'yellow' },
  active: { label: '进行中', color: 'green' },
  permanent: { label: '常驻', color: 'blue' },
  upcoming: { label: '即将开放', color: 'purple' },
  ended: { label: '已结束', color: 'gray' },
  unknown: { label: '时间待核', color: 'yellow' },
};

const LAYER_OPTIONS: Array<{ value: RegionLayer; label: string }> = [
  { value: 'surface', label: '地表' },
  { value: 'underwater', label: '水下' },
  { value: 'unknown', label: '不确定' },
];

const SEASON_OPTIONS: Array<{ value: RegionSeason; label: string }> = [
  { value: 'dry', label: '枯水' },
  { value: 'wet', label: '丰水' },
  { value: 'storm', label: '暴雨' },
  { value: 'unknown', label: '不确定' },
];

const CATALOG: WuwaEntry[] = Array.isArray(catalogData)
  ? (catalogData as WuwaEntry[])
  : [];

const RAW_GUIDES = guidesData as unknown as { entries?: Record<string, WuwaGuide> };
const GUIDES: Record<string, WuwaGuide> =
  RAW_GUIDES && RAW_GUIDES.entries ? RAW_GUIDES.entries : {};

const CATALOG_IDS = new Set(CATALOG.map((e) => e.id));

/** 别名互跳索引：catalog 原别名优先，guides 补充别名只在该条目存在时加入。 */
const ALIAS_TARGETS: Record<string, string> = {};
for (const e of CATALOG) {
  for (const a of e.aliases) {
    if (!(a in ALIAS_TARGETS)) ALIAS_TARGETS[a] = e.id;
  }
}
for (const [id, g] of Object.entries(GUIDES)) {
  if (!CATALOG_IDS.has(id)) continue;
  for (const a of g.alsoKnownAs ?? []) {
    if (!(a in ALIAS_TARGETS)) ALIAS_TARGETS[a] = id;
  }
}

const REWARD_META: Record<
  GuideRewardType,
  { label: string; color: 'blue' | 'orange' | 'gray'; note: string }
> = {
  permanent: {
    label: '常驻内容',
    color: 'blue',
    note: '常驻内容：不随版本限时关闭；奖励与进度以游戏内为准。',
  },
  limited: {
    label: '限时奖励',
    color: 'orange',
    note: '限时奖励：倒计时只约束奖励窗口，玩法或主线是否保留看条目说明。',
  },
  unknown: {
    label: '奖励类型待核',
    color: 'gray',
    note: '奖励与时限待核：不按限时奖励催促，以游戏内公告为准。',
  },
};

const LAYER_LABEL: Record<RegionLayer, string> = {
  surface: '地表',
  underwater: '水下',
  unknown: '不确定',
};

const SEASON_LABEL: Record<RegionSeason, string> = {
  dry: '枯水',
  wet: '丰水',
  storm: '暴雨',
  unknown: '不确定',
};

const UNLOCKED_LABEL: Record<TriState, string> = {
  unknown: '未知',
  yes: '已解锁',
  no: '未解锁',
};

const CLAIMED_LABEL: Record<TriState, string> = {
  unknown: '未知',
  yes: '已领取',
  no: '未领取',
};

const COMPLETION_LABEL: Record<CompletionState, string> = {
  unknown: '未知',
  in_progress: '进行中',
  done: '做完了',
};

const iconBase = (size = 15, style?: CSSProperties) => ({
  width: size,
  height: size,
  viewBox: '0 0 20 20',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.6,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
  'aria-hidden': true,
  style: { flexShrink: 0, ...style },
});

function IconCompass({ size = 16 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <circle cx="10" cy="10" r="7.2" />
      <path d="M12.9 7.1 11.1 11.1 7.1 12.9 8.9 8.9z" />
    </svg>
  );
}

function IconDice({ size = 15 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <rect x="3.2" y="3.2" width="13.6" height="13.6" rx="3" />
      <circle cx="7" cy="7" r="1" fill="currentColor" stroke="none" />
      <circle cx="13" cy="13" r="1" fill="currentColor" stroke="none" />
      <circle cx="10" cy="10" r="1" fill="currentColor" stroke="none" />
    </svg>
  );
}

function IconBack({ size = 14 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M12.4 4.6 7 10l5.4 5.4" />
    </svg>
  );
}

function IconUndo({ size = 14 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M6.4 5.2 3.2 8.4l3.2 3.2" />
      <path d="M3.6 8.4h7.4a4.4 4.4 0 0 1 0 8.8H8.6" />
    </svg>
  );
}

function IconSwitch({ size = 14 }: { size?: number }) {
  return (
    <svg {...iconBase(size)}>
      <path d="M3.5 7h12.2l-2.6-2.6M16.5 13H4.3l2.6 2.6" />
    </svg>
  );
}

function parseIsoMs(iso: string | null): number | null {
  if (!iso) return null;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : null;
}

/** 契约规定 end 含该分钟：若为整分钟（:00.000），有效截止延至该分钟 59.999 秒。 */
function parseInclusiveEndMs(iso: string | null): number | null {
  const ms = parseIsoMs(iso);
  if (ms === null) return null;
  const d = new Date(ms);
  if (d.getUTCSeconds() === 0 && d.getUTCMilliseconds() === 0) {
    return ms + 59_999;
  }
  return ms;
}

/** 以国服东八区（+08:00）固定格式化时间，避免本机时区影响显示。 */
function formatCnTime(iso: string | null): string {
  const ms = parseIsoMs(iso);
  if (ms === null) return '待核 / 不适用';
  const cn = new Date(ms + 8 * 3600_000);
  const y = cn.getUTCFullYear();
  const m = String(cn.getUTCMonth() + 1).padStart(2, '0');
  const d = String(cn.getUTCDate()).padStart(2, '0');
  const hh = String(cn.getUTCHours()).padStart(2, '0');
  const mm = String(cn.getUTCMinutes()).padStart(2, '0');
  return `${y}-${m}-${d} ${hh}:${mm}`;
}

function formatCnNow(nowMs: number): string {
  const cn = new Date(nowMs + 8 * 3600_000);
  const y = cn.getUTCFullYear();
  const m = String(cn.getUTCMonth() + 1).padStart(2, '0');
  const d = String(cn.getUTCDate()).padStart(2, '0');
  const hh = String(cn.getUTCHours()).padStart(2, '0');
  const mm = String(cn.getUTCMinutes()).padStart(2, '0');
  return `${y}-${m}-${d} ${hh}:${mm} (UTC+8)`;
}

function formatRemaining(endMs: number, nowMs: number): string {
  const diff = endMs - nowMs;
  if (diff < 0) return '已过截止';
  const totalMin = Math.floor(diff / 60_000);
  if (totalMin < 1) return '本分钟内截止';
  if (totalMin < 60) return `剩 ${totalMin} 分钟`;
  const totalHours = Math.floor(totalMin / 60);
  if (totalHours < 24) {
    const remMin = totalMin % 60;
    return remMin > 0 ? `剩 ${totalHours} 小时 ${remMin} 分` : `剩 ${totalHours} 小时`;
  }
  const days = Math.floor(totalHours / 24);
  const remHours = totalHours % 24;
  return remHours > 0 ? `剩 ${days} 天 ${remHours} 小时` : `剩 ${days} 天`;
}

function getTimePhase(entry: WuwaEntry, nowMs: number): TimePhase {
  const startMs = parseIsoMs(entry.start);
  const endMs = parseInclusiveEndMs(entry.end);

  if (entry.permanent) {
    if (startMs !== null && nowMs < startMs) return 'upcoming';
    return 'permanent';
  }
  if (startMs === null && endMs === null) return 'unknown';
  if (startMs !== null && nowMs < startMs) return 'upcoming';
  if (endMs !== null && nowMs > endMs) return 'ended';
  if (entry.id === 'matrix' && startMs !== null) return 'maintenance';
  if (startMs === null && entry.verified==='official' && entry.requirements.some(r=>r.includes('更新后开放'))) return 'version';
  if (endMs === null || startMs === null) return 'unknown';
  return 'active';
}

function formatWindowText(entry: WuwaEntry, nowMs: number): string {
  const phase = getTimePhase(entry, nowMs);
  if (entry.permanent) {
    return entry.start ? `常驻 · 自 ${formatCnTime(entry.start)} 起` : '常驻开放';
  }
  const startLabel = entry.start ? formatCnTime(entry.start) : entry.requirements.some(r => r.includes('更新后开放')) ? '更新后开放 · 时刻待核' : '开始待核';
  const endLabel = entry.end ? `${formatCnTime(entry.end)}（含）` : '截止待核';
  if (phase === 'maintenance') return startLabel + ' 起，至 4.1 维护前 · 具体维护时刻以游戏内为准';
  if (phase !== 'ended' && phase !== 'upcoming' && entry.end) {
    const endMs = parseInclusiveEndMs(entry.end);
    if (endMs !== null) {
      return `${startLabel} – ${endLabel} · ${formatRemaining(endMs, nowMs)}`;
    }
  }
  return `${startLabel} – ${endLabel}`;
}

function matchesQuery(entry: WuwaEntry, rawQuery: string): boolean {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return true;
  if (['旧照片','老照片','照片'].includes(q) && isPhotoEntry(entry)) return true;
  if (ALIAS_TARGETS[q] === entry.id) return true;
  const guide = GUIDES[entry.id];
  const haystack = [
    entry.id,
    entry.title,
    entry.summary,
    ...entry.aliases,
    ...entry.requirements,
    ...(guide
      ? [
          guide.entry,
          guide.next,
          ...(guide.alsoKnownAs ?? []),
          ...guide.success,
          ...guide.notFound,
          ...(guide.gaps ?? []),
          ...(guide.steps ?? []).flatMap((st) => [
            st.hint,
            st.next,
            ...st.success,
            ...st.notFound,
            ...(st.byLayer ? Object.values(st.byLayer).flat() : []),
            ...(st.bySeason ? Object.values(st.bySeason).flat() : []),
          ]),
        ]
      : []),
  ]
    .join(' ')
    .toLowerCase();
  return haystack.includes(q);
}

function isPhotoEntry(entry: WuwaEntry): boolean {
  const text = [entry.id, entry.title, ...entry.aliases].join(' ');
  return /新邦旧痕|昔影寻踪|photo|留影|老照片|找景/i.test(text);
}

export default function Wuwa40Panel({ onOpenDice }: Wuwa40PanelProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    let timer: number;
    const refresh = () => {
      window.clearTimeout(timer);
      const now = Date.now();
      setNowMs(now);
      timer = window.setTimeout(refresh, 60000 - now % 60000);
    };
    refresh();
    document.addEventListener('visibilitychange', refresh);
    window.addEventListener('focus', refresh);
    window.addEventListener('pageshow', refresh);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener('visibilitychange', refresh);
      window.removeEventListener('focus', refresh);
      window.removeEventListener('pageshow', refresh);
    };
  }, []);
  const [activeTab, setActiveTab] = useState<MainTab>('events');
  const [query, setQuery] = useState('');
  const [verifiedFilter, setVerifiedFilter] = useState<VerifiedFilter>('all');
  const [mechFilter, setMechFilter] = useState<MechFilter>('all');
  const [showEnded, setShowEnded] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  // 个人临时会话状态：严禁持久化到 localStorage / 跨账号带入
  const [personalStates, setPersonalStates] = useState<Record<string, EntryPersonalState>>({});
  const [regionStates, setRegionStates] = useState<Record<string, RegionGuideState>>({});
  const [photoSteps, setPhotoSteps] = useState<Record<string, number>>({});
  const [guideSteps, setGuideSteps] = useState<Record<string, number>>({});
  const [guideShowAll, setGuideShowAll] = useState<Record<string, boolean>>({});
  const [undoStack, setUndoStack] = useState<UndoSnapshot[]>([]);

  const entryById = useMemo(() => {
    const map = new Map<string, WuwaEntry>();
    for (const item of CATALOG) map.set(item.id, item);
    return map;
  }, []);

  const dicePermanent = entryById.get('dice') ?? null;
  const diceBonus = entryById.get('dice-bonus') ?? null;
  const photoEntries = useMemo(
    () => CATALOG.filter((e) => e.kind === 'event' && isPhotoEntry(e)).slice(0, 2),
    [],
  );

  const selectedEntry = selectedId ? entryById.get(selectedId) ?? null : null;

  function pushUndo(label: string) {
    setUndoStack((prev) => [
      ...prev.slice(-14),
      {
        label,
        personalStates,
        regionStates,
        photoSteps,
        guideSteps,
        guideShowAll,
        selectedId,
        activeTab,
      },
    ]);
  }

  function handleUndo() {
    setUndoStack((prev) => {
      if (!prev.length) return prev;
      const last = prev[prev.length - 1];
      setPersonalStates(last.personalStates);
      setRegionStates(last.regionStates);
      setPhotoSteps(last.photoSteps);
      setGuideSteps(last.guideSteps);
      setGuideShowAll(last.guideShowAll);
      setSelectedId(last.selectedId);
      setActiveTab(last.activeTab);
      return prev.slice(0, -1);
    });
  }

  function updatePersonal(id: string, patch: Partial<EntryPersonalState>, label: string) {
    pushUndo(label);
    setPersonalStates((prev) => ({
      ...prev,
      [id]: { ...(prev[id] ?? EMPTY_PERSONAL), ...patch },
    }));
  }

  function resetPersonal(id: string) {
    pushUndo('重置为未知');
    setPersonalStates((prev) => ({
      ...prev,
      [id]: EMPTY_PERSONAL,
    }));
  }

  function updateRegion(id: string, patch: Partial<RegionGuideState>, label: string) {
    pushUndo(label);
    setRegionStates((prev) => ({
      ...prev,
      [id]: { ...(prev[id] ?? EMPTY_REGION), ...patch },
    }));
  }

  function switchPhotoPair(currentId: string) {
    const other = photoEntries.find((e) => e.id !== currentId);
    if (!other) return;
    pushUndo('切换留影活动');
    setSelectedId(other.id);
    setActiveTab('events');
  }

  function openEntry(entry: WuwaEntry) {
    setSelectedId(entry.id);
  }

  function updateGuideStep(id: string, nextIdx: number, label: string) {
    pushUndo(label);
    setGuideSteps((prev) => ({ ...prev, [id]: Math.max(0, nextIdx) }));
  }

  function toggleGuideShowAll(id: string, current: boolean) {
    pushUndo(current ? '收起全部卡点' : '展开全部卡点');
    setGuideShowAll((prev) => ({ ...prev, [id]: !current }));
  }

  function jumpToEntry(target: WuwaEntry, label = '跳转到相关条目') {
    pushUndo(label);
    setSelectedId(target.id);
    if (target.kind === 'event') setActiveTab('events');
    else if (target.kind === 'region') setActiveTab('regions');
    else setActiveTab('mechanics');
  }

  function closeDetail() {
    setSelectedId(null);
  }

  const eventsFiltered = useMemo(
    () =>
      CATALOG.filter(
        (e) =>
          e.kind === 'event' &&
          matchesQuery(e, query) &&
          (verifiedFilter === 'all' || e.verified === verifiedFilter),
      ),
    [query, verifiedFilter],
  );

  const eventGroups = useMemo(() => {
    const limited: WuwaEntry[] = [];
    const deadlines: WuwaEntry[] = [];
    const permanent: WuwaEntry[] = [];
    const upcomingOrUnknown: WuwaEntry[] = [];
    const ended: WuwaEntry[] = [];
    for (const e of eventsFiltered) {
      const phase = getTimePhase(e, nowMs);
      if (phase === 'active') limited.push(e);
      else if (phase==='version'||phase==='maintenance'||(phase==='unknown'&&e.end)) deadlines.push(e);
      else if (phase === 'permanent') permanent.push(e);
      else if (phase === 'ended') ended.push(e);
      else upcomingOrUnknown.push(e);
    }
    deadlines.sort((a,b)=>(parseIsoMs(a.end)??Infinity)-(parseIsoMs(b.end)??Infinity));
    return { limited, deadlines, permanent, upcomingOrUnknown, ended };
  }, [eventsFiltered, nowMs]);

  const regionsFiltered = useMemo(
    () =>
      CATALOG.filter(
        (e) =>
          e.kind === 'region' &&
          matchesQuery(e, query) &&
          (verifiedFilter === 'all' || e.verified === verifiedFilter),
      ),
    [query, verifiedFilter],
  );

  const mechFiltered = useMemo(
    () =>
      CATALOG.filter(
        (e) =>
          (e.kind === 'mechanic' || e.kind === 'build') &&
          (mechFilter === 'all' || e.kind === mechFilter) &&
          matchesQuery(e, query) &&
          (verifiedFilter === 'all' || e.verified === verifiedFilter),
      ),
    [mechFilter, query, verifiedFilter],
  );

  const allFiltered = useMemo(
    () =>
      CATALOG.filter(
        (e) =>
          matchesQuery(e, query) &&
          (verifiedFilter === 'all' || e.verified === verifiedFilter),
      ),
    [query, verifiedFilter],
  );

  const showPhotoPairBar =
    photoEntries.length === 2 &&
    (query.trim() === '' || photoEntries.some((e) => matchesQuery(e, query)));

  const lastUndo = undoStack[undoStack.length - 1] ?? null;

  function renderBadges(entry: WuwaEntry) {
    const phase = getTimePhase(entry, nowMs);
    const pm = PHASE_META[phase];
    const vm = VERIFIED_META[entry.verified];
    const ps = personalStates[entry.id] ?? EMPTY_PERSONAL;
    return (
      <HStack gap={1} wrap="wrap" align="center">
        <Token label={KIND_LABELS[entry.kind]} size="sm" color="default" />
        <Token label={pm.label} size="sm" color={pm.color} />
        <Token label={vm.label} size="sm" color={vm.color} />
        {ps.completion === 'done' && <Token label="已标记完成" size="sm" color="green" />}
        {ps.claimed === 'yes' && <Token label="已标记领取" size="sm" color="green" />}
      </HStack>
    );
  }

  function renderEventCard(entry: WuwaEntry) {
    const isDice = entry.id === 'dice' || entry.id === 'dice-bonus';
    const ps = personalStates[entry.id] ?? EMPTY_PERSONAL;
    const phase = getTimePhase(entry, nowMs);
    const pairedPhoto = isPhotoEntry(entry)
      ? photoEntries.find((p) => p.id !== entry.id) ?? null
      : null;

    return (
      <article
        key={entry.id}
        className={`gm-w40-item${selectedId === entry.id ? ' is-selected' : ''}`}
      >
        <HStack justify="between" align="start" gap={2} wrap="wrap">
          <Heading level={6}>{entry.title}</Heading>
          {entry.id === 'dice-bonus' && <Token label="限时奖励" size="sm" color="orange" />}
          {entry.id === 'dice' && <Token label="常驻玩法" size="sm" color="blue" />}
        </HStack>
        {renderBadges(entry)}
        <Text size="sm" type="supporting">
          <span className="gm-w40-meta">{formatWindowText(entry, nowMs)}</span>
        </Text>
        <Text size="sm">
          <span className="gm-w40-summary">{entry.summary}</span>
        </Text>
        {entry.kind === 'event' && phase !== 'upcoming' && (
          <HStack gap={1} wrap="wrap" align="center">
            <Button
              size="sm"
              label={ps.claimed === 'yes' ? '已领 ✓' : '领过了'}
              variant={ps.claimed === 'yes' ? 'primary' : 'secondary'}
              onClick={() => updatePersonal(entry.id, { claimed: 'yes' }, '标记已领取')}
            />
            <Button
              size="sm"
              label={ps.claimed === 'no' ? '未领 ·' : '还没'}
              variant={ps.claimed === 'no' ? 'primary' : 'secondary'}
              onClick={() => updatePersonal(entry.id, { claimed: 'no' }, '标记未领取')}
            />
            <Button
              size="sm"
              label="不确定"
              variant="ghost"
              onClick={() => updatePersonal(entry.id, { claimed: 'unknown' }, '设为不确定')}
            />
          </HStack>
        )}
        <HStack gap={1} wrap="wrap" align="center">
          <Button size="sm" label="查看步骤" variant="secondary" onClick={() => openEntry(entry)} />
          {isDice && (
            <Button
              size="sm"
              label="打开骰子实战"
              variant="primary"
              icon={<IconDice size={13} />}
              onClick={onOpenDice}
            />
          )}
          {pairedPhoto && (
            <Button
              size="sm"
              label="切到另一留影"
              variant="ghost"
              icon={<IconSwitch size={13} />}
              onClick={() => switchPhotoPair(entry.id)}
            />
          )}
        </HStack>
      </article>
    );
  }

  function renderSimpleCard(entry: WuwaEntry) {
    return (
      <article
        key={entry.id}
        className={`gm-w40-item${selectedId === entry.id ? ' is-selected' : ''}`}
      >
        <Heading level={6}>{entry.title}</Heading>
        {renderBadges(entry)}
        <Text size="sm" type="supporting">
          <span className="gm-w40-meta">{formatWindowText(entry, nowMs)}</span>
        </Text>
        <Text size="sm">
          <span className="gm-w40-summary">{entry.summary}</span>
        </Text>
        <HStack gap={1} wrap="wrap">
          <Button size="sm" label="展开详情" variant="secondary" onClick={() => openEntry(entry)} />
        </HStack>
      </article>
    );
  }

  function renderBranchLists(
    layerMap: Partial<Record<RegionLayer, string[]>> | undefined,
    seasonMap: Partial<Record<RegionSeason, string[]>> | undefined,
    rs: RegionGuideState,
    titlePrefix = '当前',
  ) {
    const layerItems = layerMap?.[rs.layer] ?? [];
    const seasonItems = seasonMap?.[rs.season] ?? [];
    if (!layerItems.length && !seasonItems.length) return null;
    return (
      <div className="gm-w40-guide-branch">
        <VStack gap={1}>
          {layerItems.length > 0 && (
            <>
              <Text size="sm">
                <strong>
                  {titlePrefix}层级（{LAYER_LABEL[rs.layer]}）排查
                </strong>
              </Text>
              <ul className="gm-w40-list">
                {layerItems.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </>
          )}
          {seasonItems.length > 0 && (
            <>
              <Text size="sm">
                <strong>
                  {titlePrefix}季节（{SEASON_LABEL[rs.season]}）排查
                </strong>
              </Text>
              <ul className="gm-w40-list">
                {seasonItems.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </>
          )}
        </VStack>
      </div>
    );
  }

  function renderGuideBox(entry: WuwaEntry, guide: WuwaGuide) {
    const rs = regionStates[entry.id] ?? EMPTY_REGION;
    const ps = personalStates[entry.id] ?? EMPTY_PERSONAL;
    const isRegion = entry.kind === 'region';
    const isPhoto = isPhotoEntry(entry);
    const usesCatalogStepper = isRegion || isPhoto;
    const steps = guide.steps ?? [];
    const stepIdx = Math.min(guideSteps[entry.id] ?? 0, Math.max(0, steps.length - 1));
    const showAll = guideShowAll[entry.id] ?? false;
    const current = steps.length > 0 ? steps[stepIdx] : null;
    const rm = REWARD_META[guide.rewardType] ?? REWARD_META.unknown;
    const hasBranch = Boolean(
      guide.byLayer ||
        guide.bySeason ||
        steps.some((st) => st.byLayer || st.bySeason),
    );
    const progressUnknown =
      ps.unlocked === 'unknown' ||
      ps.completion === 'unknown' ||
      (entry.kind === 'event' && ps.claimed === 'unknown');
    const progressText = progressUnknown
      ? '进度未知：未知只表示本次临时会话尚未记录，不等于未解锁、未完成或未领取；先按游戏内画面核对。'
      : `本次临时会话已记录：解锁=${UNLOCKED_LABEL[ps.unlocked]} · 完成=${COMPLETION_LABEL[ps.completion]}${
          entry.kind === 'event' ? ` · 领奖=${CLAIMED_LABEL[ps.claimed]}` : ''
        }。`;
    const aliases = Array.from(new Set([...entry.aliases, ...(guide.alsoKnownAs ?? [])]));
    const relatedTargets = (guide.related ?? [])
      .map((rid) => entryById.get(rid))
      .filter((x): x is WuwaEntry => Boolean(x))
      .map((target) => ({
        target,
        aliasText: (GUIDES[target.id]?.alsoKnownAs ?? []).slice(0, 2).join('、'),
      }));

    return (
      <div className="gm-w40-guide" aria-label={`${entry.title} 卡点指引`}>
        <VStack gap={2}>
          <HStack justify="between" align="center" wrap="wrap" gap={2}>
            <HStack gap={1} wrap="wrap" align="center">
              <Text size="sm">
                <strong>卡点指引</strong>
              </Text>
              <Token label={rm.label} size="sm" color={rm.color} />
            </HStack>
            <Text size="sm" type="supporting">
              <span className="gm-w40-guide-note">{rm.note}</span>
            </Text>
          </HStack>

          <Text size="sm" type="supporting">
            <span className="gm-w40-guide-progress">{progressText}</span>
          </Text>

          <div className="gm-w40-guide-field">
            <Text size="sm">
              <strong>入口</strong>
            </Text>
            <Text size="sm">
              <span className="gm-w40-guide-text">{guide.entry}</span>
            </Text>
          </div>

          <div className="gm-w40-guide-field">
            <Text size="sm">
              <strong>下一步</strong>
            </Text>
            <Text size="sm">
              <span className="gm-w40-guide-text">{guide.next}</span>
            </Text>
          </div>

          {aliases.length > 0 && (
            <Text size="sm" type="supporting">
              <span className="gm-w40-guide-alias">别名：{aliases.join('、')}</span>
            </Text>
          )}

          {guide.success.length > 0 && (
            <VStack gap={1}>
              <Text size="sm">
                <strong>成功信号</strong>
              </Text>
              <ul className="gm-w40-list">
                {guide.success.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </VStack>
          )}

          {guide.notFound.length > 0 && (
            <VStack gap={1}>
              <Text size="sm">
                <strong>没看到怎么办</strong>
              </Text>
              <ul className="gm-w40-list">
                {guide.notFound.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </VStack>
          )}

          {hasBranch && (
            <div className="gm-w40-guide-branch">
              <VStack gap={2}>
                {!isRegion && (
                  <>
                    <Text size="sm">
                      <strong>按当前层级 / 季节排查</strong>
                    </Text>
                    <div className="gm-w40-chips" role="group" aria-label="选择卡点排查层级">
                      {LAYER_OPTIONS.map((opt) => (
                        <button
                          key={opt.value}
                          type="button"
                          className={`gm-w40-chip${rs.layer === opt.value ? ' is-active' : ''}`}
                          aria-pressed={rs.layer === opt.value}
                          onClick={() =>
                            updateRegion(
                              entry.id,
                              {
                                layer: opt.value,
                                notice:
                                  opt.value === rs.layer
                                    ? rs.notice
                                    : `已切换为「${opt.label}」，请按当前画面重新核对。`,
                              },
                              '更改卡点层级',
                            )
                          }
                        >
                          {opt.label}
                        </button>
                      ))}
                    </div>
                    <div className="gm-w40-chips" role="group" aria-label="选择卡点排查季节">
                      {SEASON_OPTIONS.map((opt) => (
                        <button
                          key={opt.value}
                          type="button"
                          className={`gm-w40-chip${rs.season === opt.value ? ' is-active' : ''}`}
                          aria-pressed={rs.season === opt.value}
                          onClick={() =>
                            updateRegion(
                              entry.id,
                              {
                                season: opt.value,
                                notice:
                                  opt.value === rs.season
                                    ? rs.notice
                                    : `已切换为「${opt.label}」，请按当前画面重新核对。`,
                              },
                              '更改卡点季节',
                            )
                          }
                        >
                          {opt.label}
                        </button>
                      ))}
                    </div>
                    {rs.notice && (
                      <div className="gm-w40-alert" role="status">
                        <Text size="sm">{rs.notice}</Text>
                      </div>
                    )}
                  </>
                )}
                {renderBranchLists(guide.byLayer, guide.bySeason, rs, '当前')}
              </VStack>
            </div>
          )}

          {steps.length > 0 && !usesCatalogStepper && (
            <div className="gm-w40-guide-steps">
              <VStack gap={2}>
                <HStack justify="between" align="center" wrap="wrap" gap={2}>
                  <Text size="sm">
                    <strong>
                      卡点步骤（{stepIdx + 1} / {steps.length}）
                    </strong>
                  </Text>
                  <button
                    type="button"
                    className="gm-w40-toggle-btn"
                    onClick={() => toggleGuideShowAll(entry.id, showAll)}
                  >
                    {showAll ? '切回逐步' : '直接看全部'}
                  </button>
                </HStack>
                {showAll ? (
                  <ol className="gm-w40-list">
                    {steps.map((st, i) => (
                      <li key={i}>
                        {st.hint} → {st.next}
                      </li>
                    ))}
                  </ol>
                ) : current ? (
                  <>
                    <Text size="sm">
                      <span className="gm-w40-guide-text">{current.hint}</span>
                    </Text>
                    <Text size="sm" type="supporting">
                      <span className="gm-w40-guide-text">下一步：{current.next}</span>
                    </Text>
                    {current.success.length > 0 && (
                      <VStack gap={1}>
                        <Text size="sm">
                          <strong>这一步的成功信号</strong>
                        </Text>
                        <ul className="gm-w40-list">
                          {current.success.map((line, i) => (
                            <li key={i}>{line}</li>
                          ))}
                        </ul>
                      </VStack>
                    )}
                    {current.notFound.length > 0 && (
                      <VStack gap={1}>
                        <Text size="sm">
                          <strong>这一步没看到怎么办</strong>
                        </Text>
                        <ul className="gm-w40-list">
                          {current.notFound.map((line, i) => (
                            <li key={i}>{line}</li>
                          ))}
                        </ul>
                      </VStack>
                    )}
                    {renderBranchLists(current.byLayer, current.bySeason, rs, '这一步')}
                    <HStack gap={2} wrap="wrap">
                      <Button
                        size="sm"
                        label="上一步"
                        variant="secondary"
                        isDisabled={stepIdx <= 0}
                        onClick={() => updateGuideStep(entry.id, stepIdx - 1, '卡点退回上一步')}
                      />
                      <Button
                        size="sm"
                        label="下一步"
                        variant="primary"
                        isDisabled={stepIdx >= steps.length - 1}
                        onClick={() => updateGuideStep(entry.id, stepIdx + 1, '卡点前往下一步')}
                      />
                      <Button
                        size="sm"
                        label="重来"
                        variant="ghost"
                        onClick={() => updateGuideStep(entry.id, 0, '卡点重来')}
                      />
                    </HStack>
                    <Text size="sm" type="supporting">
                      <span className="gm-w40-guide-note">
                        标错了点顶部「撤销」退回；进度只在本次临时会话保留。
                      </span>
                    </Text>
                  </>
                ) : null}
              </VStack>
            </div>
          )}

          {steps.length > 0 && usesCatalogStepper && steps.length > entry.steps.length && (
            <div className="gm-w40-guide-extra">
              <VStack gap={2}>
                <Text size="sm">
                  <strong>补充卡点</strong>（不改变上方原步骤计数，可对照当前步骤查看）
                </Text>
                {steps.slice(entry.steps.length).map((st, i) => (
                  <div key={i} className="gm-w40-guide-extra-item">
                    <VStack gap={1}>
                      <Text size="sm">
                        <span className="gm-w40-guide-text">{st.hint}</span>
                      </Text>
                      <Text size="sm" type="supporting">
                        <span className="gm-w40-guide-text">下一步：{st.next}</span>
                      </Text>
                      {st.success.length > 0 && (
                        <ul className="gm-w40-list">
                          {st.success.map((line, j) => (
                            <li key={j}>{line}</li>
                          ))}
                        </ul>
                      )}
                      {st.notFound.length > 0 && (
                        <ul className="gm-w40-list">
                          {st.notFound.map((line, j) => (
                            <li key={j}>{line}</li>
                          ))}
                        </ul>
                      )}
                    </VStack>
                  </div>
                ))}
              </VStack>
            </div>
          )}

          {relatedTargets.length > 0 && (
            <VStack gap={1}>
              <Text size="sm">
                <strong>相关条目（别名互跳）</strong>
              </Text>
              <div className="gm-w40-chips" role="group" aria-label="相关条目互跳">
                {relatedTargets.map(({ target, aliasText }) => (
                  <button
                    key={target.id}
                    type="button"
                    className="gm-w40-chip gm-w40-jump"
                    onClick={() => jumpToEntry(target, `跳转到${target.title}`)}
                  >
                    去看：{target.title}
                    {aliasText ? `（${aliasText}）` : ''}
                  </button>
                ))}
              </div>
            </VStack>
          )}

          {guide.gaps && guide.gaps.length > 0 && (
            <details className="gm-w40-guide-gaps">
              <summary>待核缺口（{guide.gaps.length} 条，不作确定指引）</summary>
              <ul className="gm-w40-list">
                {guide.gaps.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </details>
          )}
        </VStack>
      </div>
    );
  }

  function renderDetail(entry: WuwaEntry) {
    const ps = personalStates[entry.id] ?? EMPTY_PERSONAL;
    const guide = GUIDES[entry.id] ?? null;
    const isPhoto = isPhotoEntry(entry);
    const otherPhoto = isPhoto ? photoEntries.find((e) => e.id !== entry.id) ?? null : null;
    const isRegion = entry.kind === 'region';
    const rs = regionStates[entry.id] ?? EMPTY_REGION;
    const photoStepIdx = photoSteps[entry.id] ?? 0;
    const stepList = entry.steps;
    const currentStepIdx = isRegion
      ? Math.min(rs.stepIndex, Math.max(0, stepList.length - 1))
      : Math.min(photoStepIdx, Math.max(0, stepList.length - 1));
    const guideStep =
      guide && (isRegion || isPhoto) ? guide.steps?.[currentStepIdx] ?? null : null;
    const usesCatalogStepper = isRegion || isPhoto;
    const allSources = Array.from(new Set([...entry.sources, ...(guide?.sources ?? [])]));
    const isDice = entry.id === 'dice' || entry.id === 'dice-bonus';
    const pairedDice =
      entry.id === 'dice' ? diceBonus : entry.id === 'dice-bonus' ? dicePermanent : null;

    return (
      <section className="gm-w40-detail" aria-label={`${entry.title} 详情`}>
        <VStack gap={3}>
          {/* 窄窗及详情顶部固定返回栏，操作不遮挡 */}
          <div className="gm-w40-sticky-bar">
            <HStack justify="between" align="center" gap={2} wrap="wrap">
              <HStack gap={2} align="center">
                <Button
                  size="sm"
                  label="返回列表"
                  variant="secondary"
                  icon={<IconBack size={13} />}
                  onClick={closeDetail}
                />
                <span className="gm-w40-sticky-title">
                  <Text size="sm">{entry.title}</Text>
                </span>
              </HStack>
              <HStack gap={1} wrap="wrap">
                {otherPhoto && (
                  <Button
                    size="sm"
                    label={`切到「${otherPhoto.title}」`}
                    variant="secondary"
                    icon={<IconSwitch size={13} />}
                    onClick={() => switchPhotoPair(entry.id)}
                  />
                )}
                {lastUndo && (
                  <Button
                    size="sm"
                    label="撤销"
                    variant="ghost"
                    icon={<IconUndo size={13} />}
                    onClick={handleUndo}
                  />
                )}
              </HStack>
            </HStack>
          </div>

          <VStack gap={2}>
            <Heading level={5}>{entry.title}</Heading>
            {renderBadges(entry)}
            <Text size="sm" type="supporting">
              <span className="gm-w40-meta">{formatWindowText(entry, nowMs)}</span>
            </Text>
            <Text size="sm">{entry.summary}</Text>
          </VStack>

          {(isDice || pairedDice) && (
            <div className="gm-w40-pair-banner">
              <HStack justify="between" align="center" gap={2} wrap="wrap">
                <Text size="sm">
                  {entry.id === 'dice-bonus'
                    ? '限时奖励到期后，方块对决常驻玩法仍可继续游玩。'
                    : '此处为常驻玩法，限时奖励窗口请单独查看。'}
                </Text>
                <HStack gap={1} wrap="wrap">
                  <Button
                    size="sm"
                    label="打开骰子实战"
                    variant="primary"
                    icon={<IconDice size={13} />}
                    onClick={onOpenDice}
                  />
                  {pairedDice && (
                    <Button
                      size="sm"
                      label={entry.id === 'dice-bonus' ? '看常驻条目' : '看限时奖励'}
                      variant="secondary"
                      onClick={() => setSelectedId(pairedDice.id)}
                    />
                  )}
                </HStack>
              </HStack>
            </div>
          )}

          {/* 七区地图：层级与季节单独纠错，保持同地标 */}
          {isRegion && (
            <div className="gm-w40-step-box">
              <VStack gap={2}>
                <Text size="sm">
                  <strong>先核对当前层级</strong>（更改层级保留当前地标，旧方向提示需重核）
                </Text>
                <div className="gm-w40-chips" role="group" aria-label="选择当前层级">
                  {LAYER_OPTIONS.map((opt) => (
                    <button
                      key={opt.value}
                      type="button"
                      className={`gm-w40-chip${rs.layer === opt.value ? ' is-active' : ''}`}
                      aria-pressed={rs.layer === opt.value}
                      onClick={() =>
                        updateRegion(
                          entry.id,
                          {
                            layer: opt.value,
                            notice:
                              opt.value === rs.layer
                                ? rs.notice
                                : `已切换为「${opt.label}」，请重新核对当前视野与入口方向。`,
                          },
                          '更改层级',
                        )
                      }
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
                <Text size="sm">
                  <strong>气候 / 季节条件</strong>（切换后水位与通路请以当前画面为准）
                </Text>
                <div className="gm-w40-chips" role="group" aria-label="选择当前季节">
                  {SEASON_OPTIONS.map((opt) => (
                    <button
                      key={opt.value}
                      type="button"
                      className={`gm-w40-chip${rs.season === opt.value ? ' is-active' : ''}`}
                      aria-pressed={rs.season === opt.value}
                      onClick={() =>
                        updateRegion(
                          entry.id,
                          {
                            season: opt.value,
                            notice:
                              opt.value === rs.season
                                ? rs.notice
                                : `已切换为「${opt.label}」，水位与可见通路请重新核实。`,
                          },
                          '更改季节',
                        )
                      }
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
                {rs.notice && (
                  <div className="gm-w40-alert" role="status">
                    <Text size="sm">{rs.notice}</Text>
                  </div>
                )}
              </VStack>
            </div>
          )}

          {/* 个人临时会话进度（未知不推断，支持撤销与重置） */}
          <div className="gm-w40-step-box">
            <VStack gap={2}>
              <HStack justify="between" align="center" wrap="wrap" gap={2}>
                <Text size="sm">
                  <strong>我的进度（仅本次临时会话）</strong>
                </Text>
                <Button
                  size="sm"
                  label="重置为未知"
                  variant="ghost"
                  onClick={() => resetPersonal(entry.id)}
                />
              </HStack>
              <HStack gap={2} wrap="wrap" align="center">
                <Text size="sm" type="supporting">
                  解锁：
                </Text>
                <Button
                  size="sm"
                  label="已解锁"
                  variant={ps.unlocked === 'yes' ? 'primary' : 'secondary'}
                  onClick={() => updatePersonal(entry.id, { unlocked: 'yes' }, '标记已解锁')}
                />
                <Button
                  size="sm"
                  label="未解锁"
                  variant={ps.unlocked === 'no' ? 'primary' : 'secondary'}
                  onClick={() => updatePersonal(entry.id, { unlocked: 'no' }, '标记未解锁')}
                />
                <Button
                  size="sm"
                  label="未知"
                  variant={ps.unlocked === 'unknown' ? 'primary' : 'ghost'}
                  onClick={() => updatePersonal(entry.id, { unlocked: 'unknown' }, '重置解锁为未知')}
                />
              </HStack>
              <HStack gap={2} wrap="wrap" align="center">
                <Text size="sm" type="supporting">
                  完成：
                </Text>
                <Button
                  size="sm"
                  label="做完了"
                  variant={ps.completion === 'done' ? 'primary' : 'secondary'}
                  onClick={() => updatePersonal(entry.id, { completion: 'done' }, '标记完成')}
                />
                <Button
                  size="sm"
                  label="进行中"
                  variant={ps.completion === 'in_progress' ? 'primary' : 'secondary'}
                  onClick={() =>
                    updatePersonal(entry.id, { completion: 'in_progress' }, '标记进行中')
                  }
                />
                <Button
                  size="sm"
                  label="未知"
                  variant={ps.completion === 'unknown' ? 'primary' : 'ghost'}
                  onClick={() =>
                    updatePersonal(entry.id, { completion: 'unknown' }, '重置完成为未知')
                  }
                />
              </HStack>
              {entry.kind === 'event' && (
                <HStack gap={2} wrap="wrap" align="center">
                  <Text size="sm" type="supporting">
                    领奖：
                  </Text>
                  <Button
                    size="sm"
                    label="已领取"
                    variant={ps.claimed === 'yes' ? 'primary' : 'secondary'}
                    onClick={() => updatePersonal(entry.id, { claimed: 'yes' }, '标记已领取')}
                  />
                  <Button
                    size="sm"
                    label="未领取"
                    variant={ps.claimed === 'no' ? 'primary' : 'secondary'}
                    onClick={() => updatePersonal(entry.id, { claimed: 'no' }, '标记未领取')}
                  />
                  <Button
                    size="sm"
                    label="未知"
                    variant={ps.claimed === 'unknown' ? 'primary' : 'ghost'}
                    onClick={() =>
                      updatePersonal(entry.id, { claimed: 'unknown' }, '重置领奖为未知')
                    }
                  />
                </HStack>
              )}
            </VStack>
          </div>

          {entry.requirements.length > 0 && (
            <VStack gap={1}>
              <Text size="sm">
                <strong>前置条件</strong>
              </Text>
              <ul className="gm-w40-list">
                {entry.requirements.map((req, i) => (
                  <li key={i}>{req}</li>
                ))}
              </ul>
            </VStack>
          )}

          {guide && renderGuideBox(entry, guide)}

          {/* 逐步引导：区域与双留影支持独立记忆当前步骤 */}
          {stepList.length > 0 && (!guide || usesCatalogStepper) && (
            <div className="gm-w40-step-box">
              <VStack gap={2}>
                <HStack justify="between" align="center" wrap="wrap" gap={2}>
                  <Text size="sm">
                    <strong>
                      {usesCatalogStepper
                        ? `逐步引导（第 ${currentStepIdx + 1} / ${stepList.length} 步）`
                        : '操作步骤'}
                    </strong>
                  </Text>
                  {isRegion && (
                    <button
                      type="button"
                      className="gm-w40-toggle-btn"
                      onClick={() =>
                        updateRegion(
                          entry.id,
                          { showAllSteps: !rs.showAllSteps },
                          rs.showAllSteps ? '收起全部步骤' : '展开全部步骤',
                        )
                      }
                    >
                      {rs.showAllSteps ? '切回逐步' : '直接看全部'}
                    </button>
                  )}
                </HStack>

                {(isRegion || isPhoto) && !rs.showAllSteps ? (
                  <>
                    <Text size="sm">{stepList[currentStepIdx]}</Text>
                    {guideStep && (
                      <div className="gm-w40-guide-step-detail">
                        <VStack gap={1}>
                          <Text size="sm" type="supporting">
                            <span className="gm-w40-guide-text">
                              卡点下一步：{guideStep.next}
                            </span>
                          </Text>
                          {guideStep.success.length > 0 && (
                            <>
                              <Text size="sm">
                                <strong>这一步的成功信号</strong>
                              </Text>
                              <ul className="gm-w40-list">
                                {guideStep.success.map((line, i) => (
                                  <li key={i}>{line}</li>
                                ))}
                              </ul>
                            </>
                          )}
                          {guideStep.notFound.length > 0 && (
                            <>
                              <Text size="sm">
                                <strong>这一步没看到怎么办</strong>
                              </Text>
                              <ul className="gm-w40-list">
                                {guideStep.notFound.map((line, i) => (
                                  <li key={i}>{line}</li>
                                ))}
                              </ul>
                            </>
                          )}
                          {renderBranchLists(
                            guideStep.byLayer,
                            guideStep.bySeason,
                            rs,
                            '这一步',
                          )}
                        </VStack>
                      </div>
                    )}
                    <HStack gap={2} wrap="wrap">
                      <Button
                        size="sm"
                        label="上一步"
                        variant="secondary"
                        isDisabled={currentStepIdx <= 0}
                        onClick={() => {
                          if (isRegion) {
                            updateRegion(
                              entry.id,
                              { stepIndex: Math.max(0, currentStepIdx - 1) },
                              '退回上一步',
                            );
                          } else {
                            pushUndo('退回上一步');
                            setPhotoSteps((prev) => ({
                              ...prev,
                              [entry.id]: Math.max(0, currentStepIdx - 1),
                            }));
                          }
                        }}
                      />
                      <Button
                        size="sm"
                        label="下一步"
                        variant="primary"
                        isDisabled={currentStepIdx >= stepList.length - 1}
                        onClick={() => {
                          if (isRegion) {
                            updateRegion(
                              entry.id,
                              { stepIndex: Math.min(stepList.length - 1, currentStepIdx + 1) },
                              '前往下一步',
                            );
                          } else {
                            pushUndo('前往下一步');
                            setPhotoSteps((prev) => ({
                              ...prev,
                              [entry.id]: Math.min(stepList.length - 1, currentStepIdx + 1),
                            }));
                          }
                        }}
                      />
                      {isRegion && (
                        <Button
                          size="sm"
                          label="没看到 / 回第 1 步"
                          variant="ghost"
                          onClick={() =>
                            updateRegion(
                              entry.id,
                              {
                                stepIndex: 0,
                                notice: '已退回第 1 步，请先确认层级与出发地标。',
                              },
                              '退回第 1 步',
                            )
                          }
                        />
                      )}
                    </HStack>
                  </>
                ) : (
                  <ol className="gm-w40-list">
                    {stepList.map((st, i) => (
                      <li key={i}>{st}</li>
                    ))}
                  </ol>
                )}
              </VStack>
            </div>
          )}

          {entry.pitfalls.length > 0 && (
            <VStack gap={1}>
              <Text size="sm">
                <strong>易错与排查</strong>
              </Text>
              <ul className="gm-w40-list">
                {entry.pitfalls.map((pit, i) => (
                  <li key={i}>{pit}</li>
                ))}
              </ul>
            </VStack>
          )}

          <VStack gap={1}>
            <Text size="sm">
              <strong>来源与可信度</strong>（{VERIFIED_META[entry.verified].label}）
            </Text>
            {allSources.length > 0 ? (
              <HStack gap={1} wrap="wrap">
                {allSources.map((src, i) => (
                  <span key={i} className="gm-w40-source">
                    {src}
                  </span>
                ))}
              </HStack>
            ) : (
              <Text size="sm" type="supporting">
                暂未录入来源，请以国服游戏内实际公告为准。
              </Text>
            )}
          </VStack>
        </VStack>
      </section>
    );
  }

  return (
    <Card padding={3} width="100%">
      <section className="gm-w40-root" aria-label="鸣潮 4.0 新联邦随行面板">
        <VStack gap={3}>
          {/* 顶部主标题 + 国服时间 + 首页首要按钮（打开骰子实战） */}
          <div className="gm-w40-hero">
            <HStack justify="between" align="center" wrap="wrap" gap={3}>
              <div className="gm-w40-hero-copy">
                <HStack align="center" gap={2} wrap="wrap">
                  <span className="gm-w40-icon">
                    <IconCompass size={16} />
                  </span>
                  <Heading level={5}>鸣潮 4.0 · 新联邦</Heading>
                  <Token label="国服" size="sm" color="blue" />
                </HStack>
                <Text size="sm" type="supporting">
                  <span className="gm-w40-meta">参考时钟：{formatCnNow(nowMs)} · 截止均含该分钟</span>
                </Text>
              </div>
              <div className="gm-w40-hero-cta">
                <Button
                  label="打开骰子实战"
                  variant="primary"
                  icon={<IconDice size={15} />}
                  onClick={onOpenDice}
                />
              </div>
            </HStack>
          </div>

          {/* 临时会话说明 & 全局撤销 */}
          <div className="gm-w40-notice">
            <HStack justify="between" align="center" gap={2} wrap="wrap">
              <Text size="sm" type="supporting">
                个人状态仅保留在本次临时会话，不写入本机、不跨账号或区服带入。
              </Text>
              {lastUndo && (
                <Button
                  size="sm"
                  label={`撤销：${lastUndo.label}`}
                  variant="ghost"
                  icon={<IconUndo size={13} />}
                  onClick={handleUndo}
                />
              )}
            </HStack>
          </div>

          {/* 四主分栏 */}
          <div className="gm-w40-tabs" role="tablist" aria-label="鸣潮 4.0 分区导航">
            {(
              [
                { id: 'events', label: '今日活动' },
                { id: 'regions', label: '七区地图' },
                { id: 'mechanics', label: '隧铠与角色' },
                { id: 'all', label: '全部条目' },
              ] as Array<{ id: MainTab; label: string }>
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={activeTab === tab.id}
                className={`gm-w40-tab${activeTab === tab.id ? ' is-active' : ''}`}
                onClick={() => {
                  setActiveTab(tab.id);
                  setSelectedId(null);
                }}
              >
                {tab.label}
              </button>
            ))}
          </div>

          {/* 搜索与可信度筛选（详情展开时收起以免占用窄窗首屏） */}
          {!selectedEntry && (
            <VStack gap={2}>
              <TextInput
                label="搜索活动、地区、机制或角色"
                isLabelHidden
                value={query}
                onChange={setQuery}
                placeholder="搜活动、旧照片、七区、隧铠、角色…"
                hasClear
                width="100%"
              />
              <div className="gm-w40-chips" role="group" aria-label="按来源可信度筛选">
                {(
                  [
                    { value: 'all', label: '全部可信度' },
                    { value: 'official', label: '官方核实' },
                    { value: 'community', label: '社区线索' },
                    { value: 'pending', label: '待核实' },
                  ] as Array<{ value: VerifiedFilter; label: string }>
                ).map((opt) => (
                  <button
                    key={opt.value}
                    type="button"
                    className={`gm-w40-chip${verifiedFilter === opt.value ? ' is-active' : ''}`}
                    aria-pressed={verifiedFilter === opt.value}
                    onClick={() => setVerifiedFilter(opt.value)}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </VStack>
          )}

          <Divider />

          {/* 主内容：详情优先，否则分栏列表 */}
          {selectedEntry ? (
            renderDetail(selectedEntry)
          ) : CATALOG.length === 0 ? (
            <div className="gm-w40-empty">
              <Text size="sm">暂未载入鸣潮 4.0 数据目录，请确认数据文件就绪后重试。</Text>
            </div>
          ) : activeTab === 'events' ? (
            <VStack gap={3}>
              {/* 两种照片活动一键切换条 */}
              {showPhotoPairBar && (
                <div className="gm-w40-pair-banner">
                  <VStack gap={2}>
                    <Text size="sm">
                      <strong>留影活动快速区分：</strong>两个活动彼此独立，可一键切换并保留各自步骤。
                    </Text>
                    <HStack gap={2} wrap="wrap">
                      {photoEntries.map((pe) => {
                        const phase = getTimePhase(pe, nowMs);
                        return (
                          <Button
                            key={pe.id}
                            size="sm"
                            variant={phase === 'upcoming' ? 'secondary' : 'primary'}
                            label={`${pe.title}（${PHASE_META[phase].label}）`}
                            onClick={() => openEntry(pe)}
                          />
                        );
                      })}
                    </HStack>
                  </VStack>
                </div>
              )}

              {/* 方块对决：常驻与限时奖励明确分开 */}
              {(dicePermanent || diceBonus) && query.trim() === '' && (
                <div className="gm-w40-pair-banner">
                  <HStack justify="between" align="center" gap={2} wrap="wrap">
                    <Text size="sm">
                      <strong>方块对决·命运博弈：</strong>限时奖励到期仅关闭奖池，常驻玩法保留。
                    </Text>
                    <HStack gap={1} wrap="wrap">
                      {diceBonus && (
                        <Button
                          size="sm"
                          label="限时奖励"
                          variant="secondary"
                          onClick={() => openEntry(diceBonus)}
                        />
                      )}
                      {dicePermanent && (
                        <Button
                          size="sm"
                          label="常驻玩法"
                          variant="secondary"
                          onClick={() => openEntry(dicePermanent)}
                        />
                      )}
                    </HStack>
                  </HStack>
                </div>
              )}

              {eventsFiltered.length === 0 ? (
                <div className="gm-w40-empty">
                  <Text size="sm">没有匹配的活动条目，试试清空搜索或切换筛选。</Text>
                </div>
              ) : (
                <>
                  {eventGroups.limited.length > 0 && (
                    <VStack gap={2}>
                      <div className="gm-w40-section-head">
                        <Heading level={6}>限时进行中（{eventGroups.limited.length}）</Heading>
                      </div>
                      <div className="gm-w40-grid">
                        {eventGroups.limited.map(renderEventCard)}
                      </div>
                    </VStack>
                  )}

                  {eventGroups.deadlines.length > 0 && (
                    <VStack gap={2}>
                      <Heading level={6}>版本开放与截止提醒（{eventGroups.deadlines.length}）</Heading>
                      <div className="gm-w40-grid">{eventGroups.deadlines.map(renderEventCard)}</div>
                    </VStack>
                  )}
                  {eventGroups.upcomingOrUnknown.length > 0 && (
                    <VStack gap={2}>
                      <div className="gm-w40-section-head">
                        <Heading level={6}>
                          即将开放 / 时间待核（{eventGroups.upcomingOrUnknown.length}）
                        </Heading>
                      </div>
                      <div className="gm-w40-grid">
                        {eventGroups.upcomingOrUnknown.map(renderEventCard)}
                      </div>
                    </VStack>
                  )}

                  {eventGroups.permanent.length > 0 && (
                    <VStack gap={2}>
                      <div className="gm-w40-section-head">
                        <Heading level={6}>常驻玩法（{eventGroups.permanent.length}）</Heading>
                      </div>
                      <div className="gm-w40-grid">
                        {eventGroups.permanent.map(renderEventCard)}
                      </div>
                    </VStack>
                  )}

                  {eventGroups.ended.length > 0 && (
                    <VStack gap={2}>
                      <HStack justify="between" align="center" wrap="wrap">
                        <Heading level={6}>已结束（{eventGroups.ended.length}）</Heading>
                        <button
                          type="button"
                          className="gm-w40-toggle-btn"
                          onClick={() => setShowEnded((v) => !v)}
                        >
                          {showEnded ? '收起已结束' : '展开已结束'}
                        </button>
                      </HStack>
                      {showEnded && (
                        <div className="gm-w40-grid">
                          {eventGroups.ended.map(renderEventCard)}
                        </div>
                      )}
                    </VStack>
                  )}
                </>
              )}
            </VStack>
          ) : activeTab === 'regions' ? (
            regionsFiltered.length === 0 ? (
              <div className="gm-w40-empty">
                <Text size="sm">没有匹配的区域，请检查搜索词或可信度筛选。</Text>
              </div>
            ) : (
              <VStack gap={2}>
                <Text size="sm" type="supporting">
                  点击任意区域进入逐步引导，可随时单独纠正「地表 / 水下」和「枯水 / 丰水 / 暴雨」。
                </Text>
                <div className="gm-w40-grid">{regionsFiltered.map(renderSimpleCard)}</div>
              </VStack>
            )
          ) : activeTab === 'mechanics' ? (
            <VStack gap={2}>
              <div className="gm-w40-chips" role="group" aria-label="筛选机制或角色">
                {(
                  [
                    { value: 'all', label: '全部' },
                    { value: 'mechanic', label: '隧铠与机制' },
                    { value: 'build', label: '角色与配装' },
                  ] as Array<{ value: MechFilter; label: string }>
                ).map((opt) => (
                  <button
                    key={opt.value}
                    type="button"
                    className={`gm-w40-chip${mechFilter === opt.value ? ' is-active' : ''}`}
                    aria-pressed={mechFilter === opt.value}
                    onClick={() => setMechFilter(opt.value)}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
              {mechFiltered.length === 0 ? (
                <div className="gm-w40-empty">
                  <Text size="sm">没有匹配的隧铠机制或角色配装条目。</Text>
                </div>
              ) : (
                <div className="gm-w40-grid">{mechFiltered.map(renderSimpleCard)}</div>
              )}
            </VStack>
          ) : allFiltered.length === 0 ? (
            <div className="gm-w40-empty">
              <Text size="sm">没有匹配的条目。</Text>
            </div>
          ) : (
            <div className="gm-w40-grid">
              {allFiltered.map((e) =>
                e.kind === 'event' ? renderEventCard(e) : renderSimpleCard(e),
              )}
            </div>
          )}
        </VStack>
      </section>
    </Card>
  );
}
