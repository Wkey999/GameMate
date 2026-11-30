# GameMate 离线只读遥测 Mod（ModEngine 2 一键安装指南）

`gamemate_er_telemetry.dll` 是一个**纯只读、零修改游戏数值**的《艾尔登法环》离线遥测插件：
- 每 `500ms` 读取一次当前 `MapId`（区块号）、区块/世界坐标、血蓝、是否处于 Boss 战以及 Boss 血条名字，写入 `%LOCALAPPDATA%\GameJarvis\telemetry\elden_ring.json`。
- GameMate 检测到 `6` 秒内的新鲜数据后，主界面顶部会自动亮起 **`T0+ 实时遥测`** 绿色徽章，不再受 `ER0000.sl2` 存档落盘延迟影响。
- 未用 ModEngine 2 启动（例如平时直接从 Steam 开正版联机）时，GameMate 会自动退回原本的 100% 零注入模式，无需任何设置切换。

---

## 三步接入（离线单机）

### 第 1 步：准备 ModEngine 2
1. 下载最新版 **ModEngine 2**（`ModEngine-2.1.0.0-win64` 或更高），解压到任意英文路径（例如 `D:\ModEngine2\`）。
2. 确保里面能看到 `launchmod_eldenring.bat` 和 `config_eldenring.toml`。

### 第 2 步：放入 DLL 并配置 `config_eldenring.toml`
1. 把本目录下的产物复制到 `ModEngine 2` 文件夹：
   - 从本仓库根目录编译：`cargo build --manifest-path mod/Cargo.toml --release --locked`
   - 源路径：`mod/target/release/gamemate_er_telemetry.dll`
   - 目标路径：`D:\ModEngine2\gamemate_er_telemetry.dll`
2. 用记事本打开 `D:\ModEngine2\config_eldenring.toml`，在 `[modengine]` 下加入一行（参考同目录下的 `config_eldenring.example.toml`）：
   ```toml
   external_dlls = [
       "gamemate_er_telemetry.dll"
   ]
   ```

### 第 3 步：启动游戏与排查日志
1. 确保 **Steam 客户端已在后台登录**，直接双击 `D:\ModEngine2\launchmod_eldenring.bat` 启动《艾尔登法环》（会自动以离线模式绕过 EAC 并加载本插件）。
2. 进图后几秒，打开 GameMate，顶部状态栏出现绿色 **`T0+ 实时遥测 · ...`** 即代表打通。
3. 若未亮起，请查看日志和实时帧目录：
   - 日志文件：`%LOCALAPPDATA%\GameJarvis\telemetry\mod.log`
   - 遥测数据：`%LOCALAPPDATA%\GameJarvis\telemetry\elden_ring.json`

## 法环主动搭话

- 在伴随主台开启语音伴随后，可分别调整「闲置时主动搭话」和「拾取新装备时主动提一句」。两项都需要新鲜的离线遥测，脱战且麦克风空闲时才会触发。
- 拾取提示需要遥测协议 v2，读取本机角色的背包变化。同批装备只提醒一件。图鉴未收录物品 ID 时，只报物品类别，可以用名称或详情截图继续问。
- 旧协议仍可用于地图等既有功能。拾取提示只处理装备和背包关键道具栏的物品，普通消耗品不参与。
