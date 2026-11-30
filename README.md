# GameMate

GameMate 是 Windows 游戏语音伴侣，支持日常聊天、搭档和音色选择、语音问答、F9 打断、截图提问和联网查证。程序可识别部分运行中的 Steam 游戏，并根据当前游戏调整主台与攻略查询。

《艾尔登法环》提供离线专精模式。安装配套遥测 Mod 后，可在离线单机中读取实时游戏状态。法环 Mod 是独立 Rust 工程，源码在 [`mod/`](mod/)，说明见 [ELDEN_RING_QUICK_START.md](ELDEN_RING_QUICK_START.md)。

## 下载

在 [Releases](https://github.com/Wkey999/GameMate/releases/latest) 下载最新安装包：

- `GameMate-Setup-1.2.7.exe` 是 Windows x64 安装包，安装到 `%LOCALAPPDATA%\GameMate`。

本地语音识别组件已随包，无需安装 Python；语音模型（229 MB）在首次启动时下载，支持暂停、断点续传与离线导入。法环遥测 DLL 与随附 Mod 压缩包也在安装目录的 `resources\` 里。

## 开始使用

1. 首次打开会进入「启动准备」。点「查看报告」可查本机读数、配置对话 Key 和语音，法环离线遥测可按需准备。配置未完成时也能进入主台。
2. 在「模型与语音」里配置自己的大模型与语音服务；页面顶部有 DeepSeek / 硅基流动 / Fish Audio 的一键取 Key 入口。
3. 选择搭档并启动语音伴随，再从 Steam 启动游戏；也可在主台的「游戏启动台」启动法环。
4. 使用文字或语音提问，按 F9 打断播报。

密钥只保存在本机（Windows DPAPI 加密），不会上传。

## 鸣潮看图与查证

可以在主台上传截图，或在识别到前台游戏后询问当前画面。GameMate 用图中的套装、声骸和角色名定位要查的内容，联网查证开启时补查公开机制和剧情来源。玩家自己的词条以画面中可辨认的内容为准。鸣潮使用截图与公开资料，无需装 Mod。

## 法环离线模式

1. 在「游戏启动台」点「一键配置」：自动下载 Mod Engine 2、解压、放入遥测 DLL 并写好 `config_eldenring.toml`。机器上已有 Mod Engine 2 时只补配置，不重复下载。
2. 点「启动离线伴随」进游戏，主台出现绿色「实时遥测」即接通。
3. 仅用于离线单机，请勿在联机环境使用。

网络受限时可以用卡片里的「手动安装」，自行下载 Mod Engine 2 后选择 `launchmod_eldenring.bat`。

## 从源码构建

需要 Windows、Rust、Node.js、pnpm 和 Tauri 的 Windows 构建环境。

```bash
cd crates/jarvis-tauri
pnpm install
pnpm tauri build          # 输出 target/release/GameMate.exe 与 NSIS 安装包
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
docs/design-history.md  历史设计与性能验收方案
```

## 素材与授权

- 代码以 MIT 许可发布，见 [LICENSE](LICENSE)。
- 角色立绘、头像属产品素材，**不在 MIT 许可范围内**。复用本项目代码时请替换掉这些素材。
- 角色音色来自 [Fish Audio](https://fishaudio.com) 在线音色服务，经本人调校生成，仅作个人非商业演示。
- 《艾尔登法环》相关名称与资料归 FromSoftware / 万代南梦宫所有，本项目与官方无关，Mod 仅限离线单机使用。
- Mod Engine 2 为第三方开源项目（[soulsmods/ModEngine2](https://github.com/soulsmods/ModEngine2)），本项目不重分发其二进制，仅在用户机器上按需下载并校验哈希。
- 若相关权利人认为本仓库分发的素材侵犯其权益，可通过 ISSUE 提出，核实后立即移除对应文件。本项目为非商业的个人作品，不对第三方素材主张任何权利。

## 当前状态

当前版本为 1.2.7。新增启动准备报告、鸣潮看图查证和更自然的日常聊天。法环已接入低频闲置搭话和新装备提示。法环本体与 DLC 的进档遥测、游戏内帧率损耗和长时间运行还需实机验收。

