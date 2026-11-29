import eldenRingIcon from '../assets/games/elden-ring-256.png';

/**
 * 已适配游戏的注册表。新增一款游戏 = 往这里加一条 + 在启动台里接上对应的启动动作，
 * 界面结构、按钮层级、状态徽标都由同一套组件渲染，不需要改布局。
 */
export interface GameDefinition {
  id: string;
  name: string;
  studio: string;
  /** 接入后能给玩家什么，一句话说清 */
  tagline: string;
  icon: string;
  /** 主按钮：离线伴随启动 */
  offlineLabel: string;
  /** 主按钮下方的前置条件说明 */
  offlineHint: string;
  /** 启动方式说明，展示在按钮旁 */
  modeLabel: string;
  /** 离线伴随是否依赖 Mod */
  requiresMod: boolean;
  /** 游戏主题色，用于图标外圈光晕 */
  accent: string;
  /** 是否已完成接入（false 时卡片置灰显示「适配中」） */
  implemented: boolean;
}

export const GAME_CATALOG: GameDefinition[] = [
  {
    id: 'elden-ring',
    name: '艾尔登法环',
    studio: 'FromSoftware',
    tagline: '实时位置、战斗状态，以及死一次吐槽一次的陪伴',
    icon: eldenRingIcon,
    offlineLabel: '启动离线伴随',
    offlineHint: '需安装 Mod Engine 2 · 仅离线单机可用',
    modeLabel: '离线伴随',
    requiresMod: true,
    accent: '#d3ab63',
    implemented: true,
  },
];

export const IMPLEMENTED_GAME_COUNT = GAME_CATALOG.filter((game) => game.implemented).length;
