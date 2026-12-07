# GameMate

GameMate 是 Windows 离线优先的游戏语音伴随助手，支持日常聊天、多搭档与音色选择、实时语音问答、F9 打断、截图提问、显式联网查证以及本地歌单彩蛋。程序可识别运行中的指定游戏，并按当前场景切换伴随与资料查证能力。

《艾尔登法环》提供离线专精模式。安装配套遥测 Mod 后，可在离线单机中读取实时游戏状态。法环 Mod 是独立 Rust 工程，源码在 [`mod/`](mod/)，说明见 [ELDEN_RING_QUICK_START.md](ELDEN_RING_QUICK_START.md)。

## 下载

在 [Releases](https://github.com/Wkey999/GameMate/releases/latest) 下载最新安装包：

- 当前版本为 **1.6.2**。Windows x64 安装包默认安装到 `%LOCALAPPDATA%\GameMate`。[下载安装包](https://github.com/Wkey999/GameMate/releases/download/v1.6.2/GameMate-Setup-1.6.2.exe) · [SHA256 校验文件](https://github.com/Wkey999/GameMate/releases/download/v1.6.2/SHA256SUMS.txt)
- 个人开源作品暂未购买商业代码签名证书；若 Windows SmartScreen 弹出提示，点击「**更多信息 → 仍要运行**」即可，可在 Release 页面核对安装包 SHA256。

本地语音识别组件已随包，无需安装 Python；语音模型（229 MB）在首次启动时下载，支持暂停、断点续传与离线导入。法环遥测 DLL 与随附 Mod 压缩包也在安装目录的 `resources\` 里。

## 1.6.2 更新

- **播报不再句间断档。** 修复阿里云百炼单 WebSocket 连续播报、Fish Audio 双路预取与整回合共享单个 PCM 播放器时的句间停顿，长回答听起来是连着说完的，不再一句一顿。
- **首句更早出声。** 首个短句会提前送进播报链路，并新增播报分段耗时探针，后面有卡顿能直接定位到是合成还是播放环节。

## 1.6.1 更新

- **外部 Agent 联动桥（v2.0-M1，先本地实测）。** 新增统一工具手底座与审批门：只读类动作直接放行，改代码、写文件、发消息这类要先确认。已支持把问题交给 CodeBuddy / Antigravity / Codex 做只读异步查证，也可经 Orca 审批派单；派出去后先给回执、不占着对话通道，后台完成再回调 `jarvis-daemon`（已补本地 Bearer Token 鉴权），回来播报摘要。没有配置外部 Agent 时，仍由内置联网查证兜底。

## 1.6.0 更新

- **联网查证更准也更跟得上话。** 语音转写截断或同音听错时，用 T=0 热缓存给检索词垫词纠偏，只补检索词、不改写你说的话。通用查证加了 10 分钟缓存，重复问不会白跑；追问会沿用刚说过的赛事、角色和阶段。查证过程可以取消，也会先说在进行中，查不到时给真实原因。
- **长期记忆落地。** 偏好改成本机 SQLite 记录集，聊天和语音共用；平时静默自动记，不再每次问你一遍。设置里能逐条增删，删掉时连带清理关联记录；老的长偏好会自动迁移，失败就整体回退旧方式。记忆只存本机，用云端模型时只按需随请求发送，密码、证件、地址、长数字这类敏感信息不落库。

## 1.5.4 更新

- **新手一 Key 通与保存引导。** 新用户只填一把硅基流动 Key，就能同时用上聊天与语音；已领取的 16 元体验券优先抵扣，账号是否有券以平台显示为准。设置页会提示同一把 Key 的复用范围，保存成功后可直接前往伴随主台。语音模型还在下载时，也可以先用云端识别或在主台打字聊天。
- **接梗与反串接梗引擎（#32）。** 内置 53 条中文热梗与经典老梗词库，闲聊时能顺着玩家玩梗、适度反串吐槽。梗只当语气素材，不当事实输出，不说教也不越界。

## 1.5.3 更新

- **简化 API 配置（#30）**。打开「模型与语音」即可切换对话服务、语音、联网查证和其他设置。硅基流动 Key 可在聊天、硅基流动云识别和 CosyVoice2 播报之间复用。已有 Key 留空沿用。
- **修复百炼音色偏差（#31）**。CosyVoice v3.5 Plus 按搭档使用已审核的复刻音色，按原句标点流式播报。需要配置百炼 Key 和业务空间的音色映射。[音色复刻说明](https://help.aliyun.com/zh/model-studio/voice-cloning-user-guide)

## 1.5.1 更新

这版主要降低语音和模型配置门槛，也处理了部分游戏在播报时出现的字幕掉帧。

- **播报服务多一个国内选项。** 支持小米 MiMo，填小米 Key 后，有本地参考音频的 6 位搭档可以试听。也可选择硅基流动 CosyVoice2。Fish 社区预设只保留原第一项，改名为「Fish Audio 来源（需要加速器）」。Fish 连不上时会切到 Windows 离线语音。
- **对话和识图可以用硅基流动。** DeepSeek 官方与硅基流动的 Key 分开保存。只配硅基流动就能聊天和截图问答，已领取的 16 元券可自动抵扣符合条件的用量。查询实时比分、最新公告等通用联网查证仍使用 DeepSeek 官方 Key，单独结算。
- **电影字幕默认关闭。** 部分游戏在语音播报时开启字幕会明显掉帧，需要时可在设置里手动开启。语音识别可选本地优先、本地离线或仅云端。

### 路线图

完整近期、中期与中长期规划见 [docs/ROADMAP.md](docs/ROADMAP.md)。

## 开始使用

1. 首次打开会进入「启动准备」。点「配置对话 Key」可直达对话服务设置。系统状态和法环离线遥测可在「查看报告」里按需配置。配置未完成时也能进入主台。
2. 在「模型与语音」里选择 DeepSeek 官方或硅基流动作为后台大模型，填所选服务商的 API Key。语音播报可在「语音」标签切换，支持阿里云百炼、小米 MiMo、Fish Audio、Edge、MiniMax、OpenAI 兼容服务和 Windows 离线语音。
3. 选择搭档并启动语音伴随，再从 Steam 启动游戏；也可在主台的「游戏启动台」启动法环。
4. 使用文字或语音提问，支持口语闲聊与声控接话，按 F9 可随时一键打断播报与背景音乐。

后台模型的 Key 按服务商分别保存在本机（Windows DPAPI 加密）。硅基流动账户已领取的 16 元通用代金券会自动优先抵扣符合条件的用量，可在该平台的「费用明细」查看。DeepSeek 官方模型和通用联网查证使用官方账户单独结算。[硅基流动代金券规则](https://www.siliconflow.cn/news/rtlosvhg5hy6p112rlrigoo7)

## 鸣潮看号与查证

可以在主台上传截图，或在识别到前台游戏后直接提问当前画面，支持两种查证与伴随模式（纯截图与公开资料，无需安装 Mod）：

- **角色属性与声骸连续看号**：可查看角色属性页与声骸总览面板，并在获得确认后开启连续看号追踪状态变化。
- **61 位共鸣者资料与剧情查证**：内置 61 位共鸣者本地养成面板与剧情资料索引；开启联网查证时，可按画面角色名或剧情线索补查公开机制、技能词条与社区攻略来源。

## 法环离线模式

1. 在「游戏启动台」点「一键配置」：自动下载 Mod Engine 2、解压、放入遥测 DLL 并写好 `config_eldenring.toml`。机器上已有 Mod Engine 2 时只补配置，不重复下载。
2. 点「启动离线伴随」进游戏，主台出现绿色「实时遥测」即接通。
3. 接入低频闲置搭话、新装备获取提示，以及连死被动触发本地歌单彩蛋（需在本地歌单中配置对应曲目）。
4. 仅用于离线单机，请勿在联机环境使用。

网络受限时可以用卡片里的「手动安装」，自行下载 Mod Engine 2 后选择 `launchmod_eldenring.bat`。

## 本地歌单彩蛋与双轨 BGM

GameMate 支持在 `%LOCALAPPDATA%\GameMate\songs\`（或通过环境变量 `GAMEMATE_SONGS_DIR` 指定）热加载自备的 `.mp3` / `.wav` 音频与 `songs.json` 曲库清单：

- 支持口语点歌（如「放一下某首歌」「来首歌」轮播）、隐藏暗号触发、法环连死被动曲目；
- 支持「0.001 秒故事暗号 / 新宿决战」彩蛋朗诵与 `rain_love` 双轨背景 BGM 同步播放（未配置音频时自动回退为纯朗诵，按 F9 或插话同时打断人声与 BGM）。
- 在设置页「模型与语音」内置本地歌单工作台，支持调节背景音音量滑块、平滑淡入淡出、端内可视化增删改曲目与 `.mp3` / `.wav` 安全导入、一键打开歌单目录、缺省生成 `songs.json` 模板与单曲试听；双轨 BGM 朗诵支持 Fish Audio 流式起播提速。

最小 `songs.json` 配置示例：

```json
{
  "schema_version": 1,
  "songs": [
    {
      "id": "demo_song",
      "title": "示例曲目",
      "aliases": ["示例", "跑图曲"],
      "default_file": "demo_song.mp3",
      "intro_line": "这就为你播放！（随时喊停或按 F9 打断）",
      "easter_egg_triggers": ["又回赐福了"],
      "game_filter": ["elden_ring"],
      "cooldown_secs": 240,
      "passive_death_trigger_at": 3
    }
  ]
}
```

## 从源码构建

需要 Windows、Rust、Node.js、pnpm 和 Tauri 的 Windows 构建环境。

```bash
cd crates/jarvis-tauri
pnpm install
pnpm exec tauri build     # 输出 target/release/GameMate.exe 与 NSIS 安装包
```

本地识别依赖随包 sidecar，需先按 [packaging/README.md](packaging/README.md) 用 PyInstaller 打出 `sensevoice-worker` 放进 `crates/jarvis-tauri/src-tauri/resources/`；没打时程序会回退到系统 `python` / `py`。

法环 Mod 为独立工程：

```bash
cd mod
cargo build --release
```

## 目录结构

```
crates/jarvis-core      Rust 无界面核心（协议、语音、检索、存档解析）
crates/jarvis-daemon    无界面宿主，供插件化嵌入
crates/jarvis-tauri     桌面外壳（Tauri 2 + React 19 + Astryx）
mod                     法环实时遥测 Mod（独立工程）
packaging               本地识别 sidecar 打包工具链与安装器素材
docs/ROADMAP.md         近期、中期与中长期迭代路线图
docs/design-history.md  历史设计与性能验收方案
tools/measure_overhead.ps1        零侵入只读进程性能采样与对比脚本
docs/performance-acceptance.md    三阶段性能验收指南与法环映射盘点
```

## 素材与授权

- **AI 形象署名**（这几个 AI 形象不是我自己画的，署名给原创的几位）：原形象来自「上善无形 / ZipZipPipe」；像素图由 B 站「牢大百科」在 Zip 的形象基础上二创；其余图鉴由本项目在其二创基础上参考补全。
- 代码以 MIT 许可发布，见 [LICENSE](LICENSE)。
- 角色立绘、头像属产品素材，**不在 MIT 许可范围内**。复用本项目代码时请替换掉这些素材。
- **AI 声源来源**：音色来自 [Fish Audio](https://fishaudio.com) 在线音色服务的音色广场，来源于网络，侵权立删；仅作个人非商业演示。
- 本仓库与安装包**不包含任何版权歌曲音频文件**；本地歌单与 BGM 功能仅在用户自行放置合法持有的 `.mp3` / `.wav` 文件至本地目录后生效。
- 《艾尔登法环》相关名称与资料归 FromSoftware / 万代南梦宫所有，本项目与官方无关，Mod 仅限离线单机使用。
- 《鸣潮》相关角色名称与世界观设定归库洛游戏（Kuro Games）所有，本项目为非官方粉丝辅助工具，角色与剧情资料仅作玩家查询与非商业学习演示。
- Mod Engine 2 为第三方开源项目（[soulsmods/ModEngine2](https://github.com/soulsmods/ModEngine2)），本项目不重分发其二进制，仅在用户机器上按需下载并校验哈希。
- 若相关权利人认为本仓库分发的素材侵犯其权益，可通过 ISSUE 提出，核实后立即移除对应文件。本项目为非商业的个人作品，不对第三方素材主张任何权利。

## 项目故事与初衷

这个项目，说到底是填补一下自己的空虚吧。

现实里我目前仍在寻找自己的第二份实习，看着也是寥寥无期。闲聊无事，便制作了这么一个项目——算是找一个陪伴。现在它刚刚发布出来，确实耗费了很大的精力，就是希望你们用得愉快。虽然我感觉没什么人会用它，但我真觉得这个项目还挺好玩的。

整套系统是我用 GPT、Gemini、DeepSeek、GLM 忙前忙后，一点一点拼起来的——贵的 token、便宜的 token、白嫖的 token 都用上了，项目的后期还拉了一个 ORCA 的 agent 群聊，还挺好用的。基于一些考虑，除了后台的主脑 DeepSeek 这个模型之外，其他所有模型 API 都是能白嫖的就白嫖（但是还是要你们自己去注册一下），所以整体消费应该是低成本的，就付大肥鱼一家的 token 钱。本人测下来，你要是正常晚上、周末打打游戏，每天花不了几角钱。

有什么问题、想法的，可以加我微信：boyxy111。
