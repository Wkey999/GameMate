# MCP 标准客户端（v2.0-MCP Stage 2 源码里程碑）

使用官方 [Rust SDK rmcp](https://github.com/modelcontextprotocol/rust-sdk/blob/main/crates/rmcp/Cargo.toml)，Apache-2.0，精确锁定 `3.12.1`（MSRV 1.88）。关闭默认 features，仅开启 `client`、`transport-child-process`、`transport-streamable-http-client-reqwest`、`reqwest`；最后一项显式选择 Rustls。依赖锁文件包含跨平台证书探测依赖，但 Windows 构建不需要 OpenSSL DLL。HTTP 不使用系统代理、不跟随任何跳转，不自动重放过期会话中的工具调用。

配置位于 `AdvancedSettings.mcp`，缺省为 `{"enabled":true,"servers":[]}`。示例：

```json
{"enabled":true,"servers":[{"id":"local_status","name":"本机状态服务","enabled":true,"transport":{"kind":"stdio","command":"C:\\tools\\status-server.exe","args":[]},"trusted_l0_tools":[]}]}
```

支持 `stdio` 的 `command/args/env` 和 `streamable_http` 的 `url/headers`。ID 唯一，1–32 位 ASCII 字母、数字、下划线或横线；最多 32 个服务器。stdio 直接 argv 启动，只搜索绝对 PATH 中的 `.exe`，拒绝命令解释器和批处理，清除继承环境后只保留基础 OS 变量及用户显式配置的 env。Windows 使用无窗口、kill-on-close Job 回收整棵进程树。HTTP 仅回环地址和 localhost 可使用明文，其它目标要求 HTTPS，拒绝 userinfo、fragment 和非 HTTP 协议。

配置通过既有原子配置保存路径落盘；env/headers 放进同一配置文件内的 DPAPI 密文，面向 UI 的快照清空这两个映射。UI 编辑仅在 ID 和传输目标完全相同时保留已配置鉴权；改变 URL、命令或参数不会向新目标复制旧凭据。SDK 网络任务运行于没有日志订阅器的专用运行时，远端协议错误、通知和 stderr 不进入日志。错误状态使用固定本地代码；发现元数据若包含配置中的秘密则拒绝，返回数据中的已知秘密会遮盖。

连接流程为官方 `initialize → tools/list（有界分页）→ tools/call`。连接与全部发现共 15 秒，最多 16 页、256 个工具，schema 上限 64KB，拒绝外部引用。原始合法 inputSchema 直接投影并用 JSON Schema 校验参数，保留 required、枚举、数值范围和 additionalProperties 等边界。wire name 用服务 ID 和原工具名的确定性 SHA-256 派生，满足 64 字符限制，与内置工具隔离；主机反查保留精确原名、服务器、审批级别和连接代次。

远端只读注解不改变权限。工具默认 L1，仅 `trusted_l0_tools` 明确列出的原名为 L0。L1 使用现有 ActionGate 单槽、120 秒、语音和 UI 审批；提示为服务器名、工具名及有界参数。F9、话题/游戏状态改变、禁用、断开、移除、配置或信任改变均使旧候选与审批失效。网络等待不持运行时状态锁；连接代次保证取消后的发现结果不能重新连接。每轮只执行第一个合法暴露工具，单次调用 30 秒硬等待，取消/超时会断开会话。

工具结果最多 16KB，保持 UTF-8 边界，标注为不可信数据，仅进入本轮最近对话回执。结果不进入模型历史、自动记忆、Agent 整理上下文或保存上一轮正式回答的来源，不解析为后续动作；脱战门禁只播报固定的本地完成提示。

扩展页提供总开关、刷新、逐服务器连接/断开/重连/删除、逐工具默认关闭的 L0 信任，以及两种传输的保存并连接测试。浏览器全部为内存夹具；输入 `MCP 读取测试状态` 可展示合成的审批卡片，不产生 MCP 网络请求或启动进程。

离线测试使用 fake 后端、当前测试程序内的合成 stdio 服务器及回环 HTTP 服务器，不读取用户配置、凭据、存档或桌面。测试覆盖握手、分页、工具调用、会话删除、进程树回收、跳转鉴权隔离、schema、FC/审批和取消竞态。真实服务互操作、实际 CLI 版本、WebView2 IPC、语音听感与游戏性能仍需实机验收；此源码里程碑不升版、打包、安装或发布。
