/**
 * 「关于 GameMate」页面文案配置。
 * 后续只需直接编辑下方的 title / subtitle / storyParagraphs 即可更新正文，无需修改界面组件。
 */
export interface AboutContentConfig {
  title: string;
  subtitle: string;
  storyHeading: string;
  storyParagraphs: string[];
  creditsHeading: string;
  creditsParagraphs: string[];
  sponsorTrigger: string;
  sponsorLines: string[];
  sponsorQrAlt: string;
  footerNote: string;
}

export const ABOUT_CONTENT: AboutContentConfig = {
  title: 'GameMate',
  subtitle: '离线优先的游戏语音伴随助手',
  storyHeading: '项目故事与初衷',
  storyParagraphs: [
    '这个项目，说到底是填补一下自己的空虚吧。',
    '现实里我目前仍在寻找自己的第二份实习，看着也是寥寥无期。闲聊无事，便制作了这么一个项目——算是找一个陪伴。现在它刚刚发布出来，确实耗费了很大的精力，就是希望你们用得愉快。虽然我感觉没什么人会用它，但我真觉得这个项目还挺好玩的。',
    '整套系统是我用 GPT、Gemini、DeepSeek、GLM 忙前忙后，一点一点拼起来的——贵的 token、便宜的 token、白嫖的 token 都用上了，项目的后期还拉了一个 ORCA 的 agent 群聊，还挺好用的。基于一些考虑，除了后台的主脑 DeepSeek 这个模型之外，其他所有模型 API 都是能白嫖的就白嫖（但是还是要你们自己去注册一下），所以整体消费应该是低成本的，就付大肥鱼一家的 token 钱。本人测下来，你要是正常晚上、周末打打游戏，每天花不了几角钱。',
    '有什么问题、想法的，可以加我微信：boyxy111。',
  ],
  creditsHeading: '署名与来源',
  creditsParagraphs: [
    '原形象：上善无形 / ZipZipPipe。',
    '像素图：B 站的牢大百科（在 Zip 的形象基础上二创出的像素图）。',
    '图鉴补全：我借鉴了他们，在二创的二创基础上再二创，补全了剩下的图鉴。',
    'AI 声源来源：音色来自 Fish Audio 在线音色服务的音色广场，来源于网络，侵权立删。',
  ],
  sponsorTrigger: '赞助作者一点 token？',
  sponsorLines: [
    '与其说是赞助，不如说是让我知道——真的有人在用它。',
    '纯自愿，不影响任何功能。',
    '（赞赏码 · 微信扫一扫）',
  ],
  sponsorQrAlt: 'WKEY666 的赞赏码',
  footerNote: '代码以 MIT 许可开源，角色立绘、音色与第三方游戏资料仅作个人非商业交流演示。',
};
