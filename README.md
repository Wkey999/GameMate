# GameMate

GameMate 是 Windows 游戏语音伴侣，支持日常聊天、搭档和音色选择、语音问答、F9 打断、截图提问和联网查证。程序可识别部分运行中的 Steam 游戏，并根据当前游戏调整主台与攻略查询。

《艾尔登法环》提供离线专精模式。安装配套遥测 Mod 后，可在离线单机中读取实时游戏状态。法环 Mod 是独立 Rust 工程，源码在 [`mod/`](mod/)，安装步骤见 [ELDEN_RING_QUICK_START.md](ELDEN_RING_QUICK_START.md)。

## 下载

在 Releases 页面下载 v1.0.0：

- `GameMate-v1.0.0.exe` —— 桌面程序
- `GameMate-EldenRing-Offline-Mod.zip` —— 法环遥测 Mod（可选）

两者放在同一文件夹时，程序内的「打开随附 Mod 包」才能找到压缩包。

## 开始使用

1. 打开 GameMate，在「模型与语音」中配置自己的大模型、语音识别与语音合成服务。
2. 选择搭档并启动语音伴随，再从 Steam 启动游戏；也可在主台的「游戏启动台」启动法环。
3. 使用文字或语音提问，按 F9 打断播报。

密钥只保存在本机（Windows DPAPI 加密），不会上传。本地 SenseVoice 识别额外依赖 Python、numpy、sherpa-onnx 和模型文件；缺少本地组件时可改用云端识别，不同服务需要各自的 API 配置。

## 法环离线模式

1. 准备 Mod Engine 2，按 [安装说明](ELDEN_RING_QUICK_START.md) 与 Mod 压缩包内文档安装。
2. 在主台「游戏启动台」的安装说明中选择启动脚本，再用「启动离线伴随」。
3. 仅用于离线单机，请勿在联机环境使用。

## 从源码构建

需要 Windows、Rust、Node.js、pnpm 和 Tauri 的 Windows 构建环境。

```bash
cd crates/jarvis-tauri
pnpm install
pnpm run build:desktop   # 输出 target/release/jarvis-tauri.exe
```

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
assets/voice_masters    角色音频母带与配置（见下方授权说明）
docs/design-history.md  历史设计与性能验收方案
```

## 素材与授权

- 代码以 MIT 许可发布，见 [LICENSE](LICENSE)。
- 角色立绘、头像、`assets/voice_masters` 中的音频母带属于产品素材，**不在 MIT 许可范围内**，其分发与商用权限由发布者自行确认。复用本项目代码时请替换掉这些素材。
- 《艾尔登法环》相关名称与资料归 FromSoftware / 万代南梦宫所有，本项目与官方无关，Mod 仅限离线单机使用。
- 若相关权利人认为本仓库分发的素材侵犯其权益，可通过 ISSUE 提出，核实后立即移除对应文件。本项目为非商业的个人作品，不对第三方素材主张任何权利。

## 当前状态

版本 1.0.2，基于 v0.1.33 整理。仍待验收：法环本体与 DLC 的进档遥测回归、低开销性能对照（目标：游戏帧率损耗 ≤ 3%）、新机器首次安装流程、长期稳定性。
