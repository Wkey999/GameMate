# GameMate 实机性能与法环映射验收指南

本文档描述如何用**零侵入只读采样**对比 GameMate 伴随前后的游戏开销，并给出达标判定门槛与法环区域/赐福映射覆盖盘点结论。采样工具仅通过 `Get-Process` 读取进程的 CPU 时间与内存，普通用户权限即可运行，不注入 DLL、不挂钩渲染、不读存档，全程不影响游戏运行。

## 一、三阶段对比基线测量流程

按以下三个场景依次采样，**每个场景都建议分别测 `idle`（角色站街/挂机）与 `active`（战斗、跑图或与 GameMate 语音问答）两种负载**：

1. `game-only`：只开游戏（基线，用于对照 Mod 与 GameMate 的增量开销）。
2. `game-with-mod`：游戏 + 法环离线遥测 Mod（Mod Engine 2 + 遥测 DLL 已挂载）。
3. `game-with-mod-and-GameMate`：游戏 + Mod + GameMate 全家桶（含 `sensevoice-worker` 本地语音）。

三阶段除被测项外，其余环境保持一致：同一位角色、同一张地图、相同后台程序、相同电源模式。每个组合建议至少采 2 次取平均，单次采样时长建议 60 秒以上（`idle` 可适当延长）。

## 二、采样与对比命令

采样（以第三阶段、`idle` 负载为例）：

```powershell
pwsh -NoProfile -File tools\measure_overhead.ps1 -Scenario game-with-mod-and-GameMate -Workload idle -DurationSec 60 -IntervalMs 1000 -GameProcess eldenring -OutDir "$env:TEMP\gamemate-bench"
```

三个场景依次替换 `-Scenario game-only` / `game-with-mod` / `game-with-mod-and-GameMate`；`active` 负载把 `-Workload idle` 换成 `-Workload active`。`-GameProcess` 默认 `eldenring`，测其他游戏改进程名即可。

汇总对比（对同一 `OutDir` 内的全部采样 JSON 按 `Scenario × Workload` 出对比表）：

```powershell
pwsh -NoProfile -File tools\measure_overhead.ps1 -CompareDir "$env:TEMP\gamemate-bench"
```

输出 Markdown 表格到标准输出，并落盘 `comparison-summary.md`。

## 三、达标判定门槛（对照 `AGENTS.md`）

| 指标 | 门槛 | 判定方式 |
| --- | --- | --- |
| GameMate 套件伴随平均 CPU | `<= 3.0%`（`GameMate` + `sensevoice-worker` 合计） | 采样 JSON `thresholds.verdict` 自动判 PASS / FAIL |
| 显存占用 | 0 MB VRAM（本地语音架构承诺） | 只读采样标记 `N/A`，架构层面保证，无需实机测 |
| 游戏 FPS | 三阶段差值在正常波动内（建议掉幅 `<= 3%`） | 实机手动记录，对比表留白栏位自行填写 |
| 卡顿 / 掉帧 | 无可感知卡顿、无新增掉帧尖刺 | 实机体验 + 可选 FPS 叠加工具记录 |

`idle` 与 `active` 分开判定；`active` 下语音问答触发的瞬时 CPU 尖峰以 P95 而非 Max 为参考更合理。

## 四、法环区域 / Boss 映射覆盖盘点（只读结论，未改动映射代码）

以下为对 `crates/jarvis-core/src/save/elden_ring.rs` 与 `crates/jarvis-core/src/telemetry.rs` 的只读核查结论（不含任何未核实的新增 ID）：

**已有覆盖**

1. **区域映射（`map_id_to_region_name`，`elden_ring.rs`）**：按 `MapId` 首段覆盖本体主要区域（史东薇尔、王城罗德尔/灰烬王城、圆桌厅堂、地下世界各族、天空城、魔法学院、圣树、火山官邸、黄金树内部）与幽影地 DLC（塔之镇、艾尼尔·伊利姆、幽影城、墓地平原、幽影亚坛、谷底、尖刺山、青蓝海岸、劳弗古遗迹），交界地野外按 `(b, c)` 坐标细分为宁姆格福/啜泣半岛/利耶尼亚/盖利德/格密尔火山/亚坛高原/王城外围/化圣雪原/巨人山顶等子区域，未命中坐标有 `"交界地野外"` / `"黄金树幽影之地"` 兜底，未知首段返回 `None`。既有单测 `maps_elden_ring_map_ids_to_chinese_regions` 覆盖了约 15 组代表坐标（含本体与 DLC）。
2. **赐福名映射（`elden_ring_grace_name`，`telemetry.rs`）**：约 45 个精选赐福 ID（含引导之始、艾雷教堂、玛尔基特/葛瑞克/满月女王/拉塔恩等 Boss 赐福、王城线与幽影地 DLC 关键赐福），未命中返回 `None`。
3. **官方中文名兜底（`zh_name_tables`，`telemetry.rs`）**：从 `elden_ring_zh_names.json` 资产加载 FMG `PlaceName` / `NPC Name` 表，赐福表未命中时按 FMG ID 兜底显示官方简中地名。
4. **Boss 信息来源**：`active_boss_name` / `active_boss_hp_ratio` 直接取自遥测 Mod 上报字段（Mod 侧识别），核心侧无需维护独立 Boss ID 表。

**待实机验证 / 已知边界（均未写入代码）**

1. 赐福精选表只覆盖常用点，未收录的赐福依赖 FMG 兜底；个别赐福 ID（如 `61000~61002` 双 ID 兼容写法）需实机复核是否随版本变化。
2. `map_id_to_region_name` 对本体小型地牢（`m30~m43` 段）只做粗分类（地下墓地/坑道/洞窟），不区分具体哪一座；`m39` 已按交界地古遗迹断崖特判，其余幽影地小地牢段（`m22/25/28`、`m40~43`）的归属划分建议随实机样本继续校准。
3. NPC 名称兜底表只含友方角色名（敌对 Boss 显示 ID 未收录，避免误标），Boss 识别完全依赖 Mod 遥测，DLC Boss 在无遥测时不可见。
4. 上述边界均属「等实机样本再补」项，本次未凭猜测新增任何 Map ID / 赐福 ID / Boss ID。
