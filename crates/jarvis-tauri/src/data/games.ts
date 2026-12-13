import eldenRingIcon from '../assets/games/elden-ring-256.png';
import minecraftIcon from '../assets/games/minecraft-256.png';
import phantomBladeZeroIcon from '../assets/games/phantom-blade-zero-256.png';
import wutheringWavesIcon from '../assets/games/wuthering-waves-256.png';

/**
 * 已适配游戏的注册表。新增一款游戏 = 往这里加一条 + 按需接入启动动作，
 * 界面结构、按钮层级、状态徽标都由同一套组件渲染。
 */
export interface GameDefinition {
  id: string;
  matchGameId: string;
  name: string;
  /** 核心能力短定位（6-10 字） */
  tagline: string;
  icon: string;
  /** 主按钮文案（仅需专用离线启动时提供） */
  offlineLabel?: string;
  /** 离线伴随是否依赖 Mod */
  requiresMod: boolean;
  /** 游戏主题色，用于图标外圈光晕 */
  accent: string;
  /** 是否已完成接入 */
  implemented: boolean;
}

export const GAME_CATALOG: GameDefinition[] = [
  {
    id: 'elden-ring',
    matchGameId: 'elden_ring',
    name: '艾尔登法环',
    tagline: '离线遥测 · 实时报点',
    icon: eldenRingIcon,
    offlineLabel: '启动离线伴随',
    requiresMod: true,
    accent: '#d3ab63',
    implemented: true,
  },
  {
    id: 'phantom-blade-zero',
    matchGameId: 'phantom_blade_zero',
    name: '影之刃零',
    tagline: '单机实况 · 百科问答',
    icon: phantomBladeZeroIcon,
    requiresMod: false,
    accent: '#c94a4a',
    implemented: true,
  },
  {
    id: 'wuthering-waves',
    matchGameId: 'wuthering_waves',
    name: '鸣潮',
    tagline: '看屏问答 · 声骸 · 打牌指导',
    icon: wutheringWavesIcon,
    requiresMod: false,
    accent: '#4da8da',
    implemented: true,
  },
  {
    id: 'minecraft',
    matchGameId: 'minecraft_java',
    name: '我的世界',
    tagline: '整合包任务书 · 光影 · 崩溃排查',
    icon: minecraftIcon,
    requiresMod: false,
    accent: '#58b368',
    implemented: true,
  },
];

export const IMPLEMENTED_GAME_COUNT = GAME_CATALOG.filter((game) => game.implemented).length;
