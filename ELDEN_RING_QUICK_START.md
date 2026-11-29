# GameMate 法环离线伴随 Mod 安装指南

## 选择启动方式

- **聊天和查攻略**。打开 GameMate 后，照常从 Steam 库启动《艾尔登法环》，或者从「游戏启动台」点「从 Steam 启动」。进入主窗口后，GameMate 会自动识别游戏。这种方式无需安装 Mod。
- **读取实时位置和战斗状态**。安装本包里的法环离线伴随 Mod，然后从 GameMate 的「游戏启动台 → 启动离线伴随」进入。这个模式仅用于离线单机。准备玩联机时，先退出离线游戏，再从 Steam 库普通启动。

## 安装离线伴随

1. 在 Steam 里安装《艾尔登法环》，打开并登录 Steam。下载并解压 [Mod Engine 2](https://github.com/soulsmods/ModEngine2/releases)。解压后的文件夹里应有 `launchmod_eldenring.bat` 和 `config_eldenring.toml`。
2. 把解压出来的 `gamemate_er_telemetry.dll` 放进这个文件夹。用记事本打开 `config_eldenring.toml`，在 `[modengine]` 下现有的 `external_dlls` 列表里加入 `"gamemate_er_telemetry.dll"`。例如，安装前列表为空时，修改成下面这样并保存。

   ```toml
   external_dlls = ["gamemate_er_telemetry.dll"]
   ```

3. 从 GameMate 打开「游戏启动台 → 安装与配置 Mod」，点「选择启动脚本」，选中 Mod Engine 2 文件夹里的 `launchmod_eldenring.bat`。等界面显示「已找到启动脚本和 Mod 文件」后，点「启动离线伴随」。
4. 进入一个存档。主台出现绿色「实时遥测」即表示 Mod 已接通。

找不到启动脚本时，确认已经解压 Mod Engine 2。找不到 Mod 时，确认 DLL 和启动脚本在同一个文件夹，再点「检查安装」。进图后一直没有绿色状态时，核对配置里的 DLL 名称，退出游戏并重试离线启动。
