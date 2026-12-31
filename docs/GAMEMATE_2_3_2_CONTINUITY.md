# GameMate 2.3.2 本机验收 · 2026-12-26

本机 main、origin/main、工作树起点均为 890706b（2.3.1）。当前分支 Wkey999/gm-continuity，未覆盖安装、未推送、未发版。工作树上级没有 PROJECT_SPEC.md，读取仓库上级目录的 PROJECT_SPEC.md。复用现有 MemoryStore、BossAttempts、ToolRegistry、Tauri dispatch_core_command 和 Astryx 组件。参考本机依赖中的 Tauri 2.12.7 test 模块示例和 Astryx CLI 规则。未新增生产依赖。

## 体验

打开 target/GameMate-2.3.2/GameMate.exe，保留旁边的 resources 文件夹。这是带内嵌前端的 Windows 开发构建，沿用已有配置路径。测试流程没有启动真实桌面会话。应用内进入「个性化设置 → 记忆管理 → 续玩备忘」。识别当前游戏后可编辑、完成、静默、忘记和检查本机助手。打开游戏后七天内的未完成目标可在前台且会话运行时显示，一款游戏在本次运行内间隔至少 30 分钟。未达到主动提示条件时仍可主动查询。

| 示例 | 行为 |
|---|---|
| 记住进度到达王城，下次目标打恶兆 | 写入当前游戏的本地 SQLite 记录，标注玩家确认和时间 |
| 目标改为探索下水道 | 保留进度，替换目标 |
| 我接下来该干嘛？ | 直接查本机记录，回执在主界面显示 15 秒 |
| 完成目标、静默续玩提醒、恢复续玩提醒、忘掉游戏进度 | 每次说一条。完成清空目标，忘记清空当前游戏笔记并保留静默设置 |
| 诊断本地工具 | 扫描 PATH 和常用安装目录。缺少程序时给出恢复方法，未启动工具、验证账号或申请写权限 |

口令沿用原有唤醒及输入判断，续玩回执使用本机文字，不额外合成语音。每项上限 240 字，过滤常见凭证、隐私、长标识符，不保存图片、原音或历史对话。过滤是启发式的，请勿填写秘密。SQLite 删除为逻辑删除，无磁盘覆写承诺。全局清空记忆会清除所有游戏笔记。旧库不会被擅自分配游戏归属。旧条目在游戏内只选取具有个人偏好特征且无已知游戏进度标记的 profile，不能保证识别全部自然语言。续玩笔记仅用于本地口令和面板，不会拼入系统提示词。

## 评审与回归

* 手动绑定以会话编号区分窗口，以已验证可执行路径的 SHA-256 摘要索引持久记录。修正切到 GameMate 后原 target 转入 controls 导致无法保存的问题。controls 只给出记录索引，不授予截图权。路径改变后不会自动合并。稳定商店 ID 与专用游戏 ID 分开，不按显示名匹配。未按角色或存档槽进一步细分。
* 每次写入检查当前身份和记录版本，异步返回比对版本。重复读取和诊断不产生无意义广播。单测覆盖重启、同名游戏、取消、过期请求、敏感输入、临时目录作为错误数据库后的重试。语音测试使用合成识别文本，查询先返回「打恶兆」，更正后查到「探索下水道」。未用真人麦克风。
* 法环复用已有新鲜 Mod 遥测。只对可识别最终胜利标记的同一 Boss 检测独立血量边沿，第三次给出本地建议，不自动替玩家写入目标，不宣称死亡次数。按旧逻辑七天去重、次日上午十点跟进、超过两天过期。胜利标记撤销跟进。完成、静默、忘记取消未触发 Boss 跟进，保留显式闹钟。补充提醒准备前与激活前的当前游戏、前台、录音、静默和遥测新鲜度判断。低分辨率死亡回退与原有看屏流程增加许可检查，未增加采样、模型或付费调用。连续遥测、失焦、跨天、切游戏和 PvP 用模拟状态或固定时钟验证，没有真实游戏或前台切换录音验收。
* 旧倒计时测试混用固定日期和 FC 当前时间，导致已有两条计时器被清理。改用同一当天时钟，保留三条断言。跨天测试另用固定时间。
* 插件审批过期原先吞错，现返回失败。音乐和插件待确认补入状态查询。模糊应答不授权委派与写盘，保留重复确认的幂等性。模拟执行器验证不越权。视频工具在解析和启动前复核会话，失败返回 Blocked，成功只报告实际启动动作。跑过取消和非法参数，未访问视频网站、启动播放器或执行真实外部任务，未验证第三方窗口实际播放。
* 真实 React 记忆卡经 Playwright 无头 Chromium、测试传输层、独立 Rust 测试进程、真实 CoreCommand 与临时 SQLite 联测。覆盖保存、修改、过滤保留草稿、同名切换、编辑和忘记确认重置、诊断同游戏刷新保留和跨游戏清除、延迟诊断和保存返回、忘记后不复活、静默和完成。诊断实测发现 CodeBuddy、豆包 CLI、Antigravity、Codex、Orca。截图见 target/acceptance/diagnostic.png、filtered.png、completed.png。前端组件预览截图另在 crates/jarvis-tauri/tests/preview/screenshots。
* Tauri MockRuntime 经真实 dispatch_core_command 验证没有当前游戏时拒绝读取、写入、诊断和忘记。正向联测使用测试传输层，未在真实 WebView2 中操作用户窗口。未使用真实密钥、付费接口或真实存档。未测原生热键、听感、帧率、安装包或签名。

## 命令与结果

| 检查 | 结果 | 日志在 target/acceptance |
|---|---|---|
| cargo test --offline --locked -p jarvis-core --lib continuity_acceptance -- --nocapture --test-threads=1 | 10 通过，各用例独立临时目录 | qa-serial.log |
| 同一套件默认并行 | 10 通过 | qa-parallel.log |
| cargo test --offline --locked -p jarvis-core --lib -- --test-threads=4 | 852 通过，0 失败，32 跳过，含上述十例 | core.log |
| cargo test --offline --locked -p jarvis-tauri -p jarvis-daemon | 桌面壳 18 通过、2 跳过，daemon 5 通过 | host-results.log |
| pnpm run build、node --test tests/*.test.mts | 类型检查、打包通过，22 项通过，Vite 有大分块提示 | ui-cont.log、ui-tests.log |
| pnpm exec astryx doctor --built dist | 15 通过，0 警告、0 失败；CLI 无法用 TS7 API 扫描组件属性，另用 tsc 检查 | astryx.log |
| python target/acceptance/check.py | 记忆页真实 Rust 联测通过。应先构建本机核心测试程序，保持本地 14688 端口空闲 | ui-final.log |
| git diff --check | 通过 | Git 工作区 |

桌面壳及 daemon 测试在最后一次核心补测前启动。最终核心增加了相同毫秒重复保存的版本保护、Boss 建立跟进前的笔记版本检查、遥测存在时禁止回退截图，并补测 7 秒过期、无焦点 PID、录音中、手动绑定时的拦截。对应核心回归和前端联测已复跑。跳过项包括真实服务、真实游戏、交互桌面等条件性测试，以及仅供手动启动的测试进程入口。未执行所有 ignored 项。模拟进程入口单独通过页面联测执行。

### 对照用例

* controls_preserve_local_identity_without_a_capture_lease 检查控制台保留身份但没有截图租约。qa_game_identity_validation_auto_vs_manual 检查无法确定路径时拒绝操作。未启动带手动绑定的真实游戏进程。
* read_and_diagnose_do_not_publish_or_mutate 检查读和诊断不变更版本，且当前游戏目标可以直接回答下一步。attached_legacy_game_facts_are_not_cross_game_preferences 验证保留全局偏好、排除旧进度。
* qa_telemetry_streak_suggests_goal_once_and_never_writes_note、boss_edges_win_and_restart、only_matching_final_flags_confirm_a_victory、boss_requires_fresh_foreground_game_and_no_recording 检查连续证据、去重、胜利撤销和失效信号。
* expired_plugin_is_not_a_success_receipt、tools_guided_ui_voice_and_fc_all_require_approval_without_execution、cancelled_video_does_not_start_a_player 检查失败回执和不越权。视频切换窗口的保护基于会话与游戏身份检查，未做真实播放器中途切窗测试。
* continuity_ipc_requires_current_game 验证真实 Tauri 命令反序列化及错误回执。浏览器正向传输不等于 WebView2 端到端。
### 构建与启动探测

cargo build --offline --locked -p jarvis-tauri --features custom-protocol 成功。复制内嵌前端的可执行文件和 399 个配套资源到 target/GameMate-2.3.2。Windows 文件属性 ProductName 为 GameMate，FileVersion 与 ProductVersion 均为 2.3.2，Cargo 与 Tauri 配置一致。GameMate.exe 的 SHA-256 为 8C469F8D635F4B2C88D1DC8714A8F2BAF428E3F6427855DA07BE54F8BBC939FD。

隐藏运行 GameMate.exe --probe-local-asr 返回 0 和 ready。检测到随附 worker 和本机已有 SenseVoice 模型文件。探测只检查文件存在性，未启动识别或使用麦克风，本机已有模型不在交付目录中。探测输出定向到 target/acceptance/probe.log。真实运行主应用时会沿用已有设置和权限，本次未启动主窗口、安装、推送或修改存档。
