/**
 * 「关于 GameMate」页面文案配置。
 * 后续只需直接编辑下方的 title / subtitle / storyParagraphs 即可更新正文，无需修改界面组件。
 */
export interface AboutContentConfig {
  title: string;
  subtitle: string;
  storyHeading: string;
  storyParagraphs: string[];
  footerNote: string;
}

export const ABOUT_CONTENT: AboutContentConfig = {
  title: 'GameMate',
  subtitle: '离线优先的游戏语音伴随助手',
  storyHeading: '项目故事与初衷',
  storyParagraphs: [
    '这里预留给作者讲述建立 GameMate 的故事与初衷，待后续补充。',
  ],
  footerNote: '代码以 MIT 许可开源，角色立绘、音色与第三方游戏资料仅作个人非商业交流演示。',
};
