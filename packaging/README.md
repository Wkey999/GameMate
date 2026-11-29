# GameMate 一键到位 · 打包工具链

目标：用户只做两件事 —— 双击安装包、说话。不需要 Python、不需要手找模型文件、不需要改配置。

安装包 **不含模型**（229 MB 走首启一键下载），因此包体 ≤ 220 MB。

## 一次准备（开发机）

Python 3.11 / 3.12 x64（不要用 3.13+，onnxruntime 轮子未必齐）：

```bash
py -3.12 -m venv packaging/.venv-worker
packaging/.venv-worker/Scripts/pip install -r packaging/requirements-worker.txt
```

打 sidecar（PyInstaller **onedir**，不要 onefile：杀软误报 + 首启解压 150MB）：

```bash
cd packaging
./.venv-worker/Scripts/pyinstaller.exe --noconfirm --clean --onedir --console \
  --name sensevoice-worker \
  --collect-all sherpa_onnx --collect-all onnxruntime \
  --exclude-module tkinter --exclude-module matplotlib \
  --exclude-module scipy --exclude-module pandas \
  --distpath dist-w --workpath build-w \
  ../crates/jarvis-core/src/audio/sensevoice.py
```

实测体积：`dist-w/sensevoice-worker` ≈ 109 MB。

## 落位资源（每次发版前）

`crates/jarvis-tauri/src-tauri/resources/` 是打包载荷，**不进代码仓**（`.gitignore` 已排除）：

```
resources/
├─ sensevoice-worker/            # 上一步 dist-w 的产物
├─ voice_masters/                # 7 份母带 + manifest.json（第三方音色素材，MIT 不覆盖，见 assets/voice_masters/SOURCES.md）
├─ gamemate_er_telemetry.dll     # sha256 cf3c5761…，从 Mod 包解出
└─ GameMate-EldenRing-Offline-Mod.zip
```

**不要放 `models/`**：模型由首次启动的下载器落位到 `%LOCALAPPDATA%\GameJarvis\models\sensevoice`。
一旦 `models/` 被塞回去，安装包会重新涨到 400 MB 以上。

## 安装器皮肤（NSIS）

安装向导的品牌图是渲染出来的，不手绘：

```
packaging/nsis-art/
├─ sidebar.html / header.html   # 164×314 与 150×57 的设计稿（含 app-icon 同构 SVG）
├─ sidebar.png / header.png     # chromium 渲染（--disable-lcd-text 关次像素抗锯齿）
├─ png2bmp.py                   # PNG → 24 位 BMP（NSIS 只吃 BMP）
└─ welcome-preview.png          # 给产品看的首屏示意图
```

改了文案或配色后重新生成：

```bash
cd packaging/nsis-art
"<chromium>" --headless=new --disable-gpu --hide-scrollbars --disable-lcd-text \
  --force-device-scale-factor=1 --window-size=164,314 --virtual-time-budget=4000 \
  --screenshot=sidebar.png file:///<绝对路径>/sidebar.html
python png2bmp.py sidebar.png sidebar.bmp header.png header.bmp
cp sidebar.bmp header.bmp ../../crates/jarvis-tauri/src-tauri/installer/
```

`tauri.conf.json` 的 `bundle.windows.nsis` 引用了 `installer/sidebar.bmp`、`installer/header.bmp`、
`icons/icon.ico`（安装器/卸载器图标）与 `startMenuFolder: "GameMate"`。

注意：侧栏图刻意不写版本号（写死会过期），版本信息在标题栏与「应用和功能」里看。

## 出安装包

```bash
cd crates/jarvis-tauri
pnpm tauri build            # NSIS, installMode=currentUser（不弹 UAC）, lzma
```

产物：`target/release/bundle/nsis/GameMate_<version>_x64-setup.exe`
发布时另存为 `GameMate-Setup-<version>.exe`。

## 模型下载器（P0-4）自测

不启 GUI，直接跑真实下载链路（镜像优先 + `.part` 续传 + sha256 校验）：

```bash
# 正常下载
GAMEMATE_MODEL_DIR=D:\tmp\model-test ./GameMate.exe --download-model

# 断点续传：跑到一半 Ctrl+C，再跑同一条命令，会从 .part 的字节数继续
```

`GAMEMATE_MODEL_DIR` 只用于自测/便携调试，正常安装永远走 `%LOCALAPPDATA%\GameJarvis\models\sensevoice`。

## 运行时解析顺序（改这里前先读）

| 组件 | 顺序 |
|---|---|
| worker | `<exe>\resources\sensevoice-worker\` → `<exe>\sensevoice-worker\` → 遗留 `python`/`py` |
| 模型 | `%LOCALAPPDATA%\GameJarvis\models\sensevoice` → `<exe>\resources\models\sensevoice` → `<exe>\models\sensevoice` |
| 母带 | `GAMEMATE_VOICE_MASTERS` → `%LOCALAPPDATA%\GameJarvis\voice_masters` → `<exe>\voice_masters` → `<exe>\resources\voice_masters` |

开发机想直接用 `voice-lab` 的母带，设环境变量即可（代码里不再写死绝对路径）：

```
GAMEMATE_VOICE_MASTERS=D:\game\voice-lab\masters
```

## 验收（干净机）

- `where.exe python` / `where.exe py` 均应无输出。
- 安装目录里应能看到 `resources\sensevoice-worker\`、`resources\voice_masters\`，**不应有 `models\`**。
- 首启点「下载语音模型 · 229 MB」→ 进度、速度、剩余时间都在动；暂停后重开可续传。
- 下载完成 → 卡片变绿「本地识别就绪 · 断网也能用」。
- 删掉 `resources\sensevoice-worker` 后重启：卡片变红「组件缺失」+「重新检测」，不得静默降级。
- 命令行复核：`GameMate.exe --probe-local-asr` 会打印/落盘当前解析结果。
