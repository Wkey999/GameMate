# 外部 Agent 联动（v2.0-M1 源码里程碑）

本功能通过现有 `dispatch_core_command` / `jarvis-core-event` 通道连接 Tauri。工具执行、审批、输出隔离和播报策略均在 `jarvis-core`，daemon 与桌面共用同一状态机。此里程碑不修改发布版本。

## 本机入口

只检测绝对 PATH 目录中的七个固定名字：`codebuddy.exe/.ps1`、`agy.exe/.ps1`、`codex.exe/.ps1`、`orca.exe/.ps1`、`goose.exe/.ps1`、`opencode.exe/.ps1`、`openclaw.exe/.ps1`。检测只检查文件存在，不执行 CLI（包括 `--version`）。不接收可执行路径，不运行 `.cmd/.bat`，不调用 `cmd /c`。

- CodeBuddy：`-p <task> --output-format text --permission-mode plan --model <model>`，模型默认 `hy4flash-free`。
- Antigravity：`--print <task> --output-format text --mode plan --sandbox --print-timeout 120s`。
- Codex：`exec --sandbox read-only -- <task>`。
- Orca：`orchestration send --to bot:<target> --type handoff --subject "GameMate <task_id>" --body <task>`，默认目标 `龙娘的后端构建`。
- Goose：`run --no-session --text <task>`，默认 L1；口语别名 Goose / 大鹅。[官方命令说明](https://goose-docs.ai/docs/guides/goose-cli-commands/)。
- OpenCode：`run <task>`，默认 L1。[官方命令说明](https://opencode.ai/docs/cli/commands/)。
- OpenClaw：`agent --agent main --message <task>`，默认 L1；口语别名 OpenClaw / 龙虾。固定 `--agent main` 是因为官方命令要求显式会话选择；不追加 `--deliver`，不允许任务文本改变 flags。[官方命令说明](https://docs.openclaw.ai/cli/agent)。

新增三个 Agent 没有在此声明只读沙箱保证，因此每次先审批，权限由用户安装的对应 CLI 决定。它们沿用原有的进程超时、取消、Job 回收、任务历史和结果播报门禁，不走 Orca 回调状态机。

任务始终占一个 argv 值。拒绝空任务、NUL、超过 16KB 或前导横线的任务。模型保持原有字母、数字、点、横线、下划线校验；仅 Orca 机器人目标额外接受中文全角括号 `（` / `）`（U+FF08 / U+FF09），例如 `Gemini（主控）` 作为单个 `bot:Gemini（主控）` 参数传递。模型和目标均拒绝空串、超过 160 UTF-8 字节、前导横线、NUL、空格及半角 shell 特殊字符；目标不接受用户提供的 `bot:` 前缀或附加参数。工具是用户信任的本机安装；只读由上述固定 CLI 模式约束。

可信 PATH 入口为 `.ps1` 时，优先选择 PATH 中的 `pwsh.exe`，仅在缺失时回退 PATH 中的 `powershell.exe`（Windows PowerShell 5.1）；二者都缺失则该脚本入口不可用，原生 `.exe` 不受影响。不接受以 `.ps1/.cmd/.bat` 冒充的 PowerShell 宿主。

PowerShell `-File` 会将 `--` 原样传给脚本。核心在临时目录生成内容固定的 UTF-8 BOM 参数适配脚本，以 `<host.exe> -NoProfile -NonInteractive -File <adapter.ps1> -- <trusted-script> <args...>` 固定参数数组启动，只移除一个边界标记，再用数组 splatting 调用 PATH 脚本；任务与路径不插入脚本源码。适配器将控制台输入/输出及 `$OutputEncoding` 固定为无 BOM UTF-8，保持中文输出。Windows 子进程挂入 kill-on-close Job，挂入之前保持 suspended，并使用 `CREATE_NO_WINDOW`。

Windows PowerShell 5.1 将无 BOM 的脚本按本机 ANSI 编码读取；可信入口脚本若含中文等非 ASCII 源码，应自身使用 UTF-8 BOM，核心不会改写已安装的脚本。ASCII 脚本无需 BOM，中文、空格、引号及元字符参数通过 Unicode argv 原样到达脚本。这个保证止于脚本入口；5.1 脚本内部再次调用原生 CLI 时仍有旧版引号转发规则，需要该 CLI 的 shim 自行兼容或使用 `pwsh.exe`。[脚本编码说明](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_character_encoding)、[原生参数规则](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_parsing)。

## 审批与结果

`external_agents` 配置缺失时自动采用默认值（enabled=true，preferred_agent=codebuddy）。L0 登记为 Running；Orca、Goose、OpenCode、OpenClaw 为 L1，登记 PendingApproval；一次只允许一项待审批，默认 120 秒过期。语音和按钮共享 ActionGate（也与 MCP、桌面保存和 musicdl 共享）；取消、过期和重复决议都不能重新启动。运行和回调同样有 120 秒上限。

stdout/stderr 同时排空，共享 16KB 保存预算，非 UTF-8 经有界替换。原始输出仅保存在核心任务条目中，摘要最多 120 字并标明未核实；不写入 QA、长期记忆或后续模型上下文。输出从不解析为工具动作。任务历史为当前进程内最近 64 项，前端显示最近 5 项；重启后旧 ID 不再可回调。

完成摘要在伴随启用、无战斗/Boss、无 PvP 休眠、当前没有问答/录音/播报且未触发开黑保护时播报。阻塞期间保留任务结果，脱战后再播；沿用 speech_generation、proactive 所有权及现有 F9 播放取消通道。已结束审批的旧语音询问会被丢弃。

## daemon 回调契约

默认地址仍为 `127.0.0.1:17420`。设置非空 `JARVIS_DAEMON_TOKEN` 后，`/status`、`/command`、`/callback/*` 需要 `Authorization: Bearer <token>`；`GET /health` 不需要。未设置 Token 时保留本机旧调用方式。Token 不自动传给外部工具。

外部集成使用已有受控回调通道提交：

```json
POST /callback/agent-result
{"task_id":"agent-...","output":"外部结果文本","success":true}
```

只接受本进程已审批启动的 Orca 任务；允许发送回执返回前的快速回调，拒绝未知、待审批、取消、过期和其它 Agent 的 ID。重复成功/失败回调返回 `{"accepted":false}`，不会重复播报。请求不允许额外字段，output 不超过 16KB；日志不记录 Token、请求正文或原始输出。Orca handoff 的 subject 包含关联 ID，接收方需由集成方配置回调通道，此版本不会启动额外网络服务或自动配置机器人。

## 离线验证边界

Rust 测试使用注入执行器、合成 CLI 子程序和临时脚本；隔离 PATH 覆盖两个 PowerShell 宿主同时存在、仅 Windows PowerShell 及都缺失，Windows 5.1 合成入口实测逐字参数转发与 UTF-8 输出。daemon 测试调用内存路由及 duplex 流，不监听端口。浏览器预览的四项探测和任务均为模拟状态。以上不等于真实 CLI、实际麦克风/音频、游戏战斗、Token 部署或发布安装包验收。
