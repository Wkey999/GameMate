# GameMate 迭代路线图（ROADMAP）

> **更新日期**：2026-12-07  
> **当前版本**：v1.6.6（v2.0 Stage 1 原生 Function Calling 与 Stage 2 标准 MCP 客户端已落地本地实测，未发布）  
> **定位说明**：本文档汇总 GameMate 接下来的待办路线图（v1.x 收尾 → v2.0 核心大版本 → 中长期储备），与架构红线契约（`PROJECT_SPEC.md`）配合使用；已完成至 v1.6.0 的核心能力仅作极简归档，具体发版顺序按实机反馈动态调整。

---

## 〇、截至 v1.6.0 已落地底座（简档）

- **语音与配置（v1.5.1–v1.5.4）**：阿里云百炼 `CosyVoice-v3.5-Plus`、小米 MiMo 试听、Fish Audio 24 kHz 无损 WAV 缓存、硅基流动一 Key 通（聊天 + 云识别 + CosyVoice2 + 16 元体验券）与四标签设置页。
- **人性、查证与记忆（v1.5.4–v1.6.0）**：53 条中文热梗/经典老梗反串词库（支持热更新）、联网搜索 0ms 缓存语音垫词与 10 分钟热点缓存、追问上下文与语音同音纠偏、通用查证命中率优化、**SQLite 本机轻量长期记忆（方案 A：静默自动记 + 设置页可视增删与级联清理）**。

---

## 一、v2.0 核心主线（一脑多手 + 独立通道 Bot）

> 详细架构草案见 `docs/drafts/V2_BLUEPRINT.md`。原规划中的「自研 Edge 浏览器受控实时查证」已取消，统一收口到 **M1 外部 Agent / MCP 委派**，避免重复造浏览器轮子；无外部 Agent 的普通玩家继续由内置 `web_lookup` 兜底。

1. **v2.0-M1 · 统一工具手底座 + 外部 Agent 异步联动桥（已落地 v1.6.1 本地实测，未发布）**
   - **`ToolRegistry + ActionGate`**：在 `jarvis-core` 建统一工具调度与两级审批（L0 只读/播控静默直通；L1 改代码/写文件/发消息需口头或弹窗二次确认）。
   - **`AgentBridgeTool`**：对接 **WorkBuddy（可白嫖免费模型与内置浏览器）/ Orca CLI / 标准 MCP Server** 及白名单本地 CLI；支持语音派单后立刻回执释放通道，后台完成后回调 `jarvis-daemon`（补齐本地 Bearer Token 鉴权），在非 Boss 战间隙语音播报摘要。
   - **落地现状（v1.6.1 / v1.6.3 / v1.6.5 / v1.6.6）**：v1.6.1 交付 CodeBuddy / Antigravity / Codex 只读异步查证与 Orca 审批派单、`jarvis-daemon` 鉴权回调；v1.6.3（M1.5）补上口语派单识别与 L1 受控桌面 Markdown 导出；v1.6.5（M2.6）补上句内槽位提取、上一轮回复直接「存到桌面」、闭集 JSON 语义路由兜底；v1.6.6 把工具层换成模型原生 Function Calling，并接入官方 `rmcp` 3.12.1 标准 MCP 客户端与 Goose / OpenCode / OpenClaw Harness。真实服务互操作与更多 Agent 适配仍待验证。
2. **v2.0-M2 · 音乐手（QQ 音乐点歌 + 全软件 SMTC 播控）（已落地 v1.6.3 本地实测，未发布）**
   - **`MediaTool` 三级自动路由**：① 本机 `songs/` 歌单优先（0ms / F9 秒断）→ ② 按歌名查 ID 后唤起 QQ 音乐/网易云播放（全屏游戏态走后台网页播歌不切屏）→ ③ 播放后暂停/切歌/调音量全走 **Windows 原生 SMTC**（通吃 QQ 音乐/网易云/Spotify/B站，零逆向）。
   - **落地现状（v1.6.3 / v1.6.4）**：v1.6.3 交付点歌查询与 SMTC 播控、全屏游戏内不切屏策略、受保护游戏态下的深链开关；v1.6.4（M2.5）补上可选 musicdl 下载通道（用户自备 exe、默认关、只写本地歌单）与「扩展与插件（作者推荐）」独立页。三平台深链的实际可用性仍按机型与版本实测。
3. **v2.0-M3 · OOPZ 小号语音频道常驻 Bot + 赛后 AI 裁判（独立外挂插件）**
   - 独立子项目 `oopz-voice-bridge`（不打进主安装包，明确标为实验性非官方网页协议插件、需自备 OOPZ 小号），基于社区 `oopz-sdk` + Playwright WebRTC 常驻 OOPZ 语音频道，通过 `jarvis-daemon` 复用全部大脑、人设、梗库、TTS 与 SQLite 记忆。
   - **局内静默记账 + 赛后一秒开庭**：严守 PvP 零外挂红线（绝不读《Apex》/《无畏契约》内存或局内高频看屏报点）；局内仅转写队友语音做事件记账，打完丢 **1 张赛后结算面板截图** + 喊「开庭复盘」，AI 对照语音与真实伤害/KDA 当庭公开审判头号战犯，并可选写入 SQLite 损友黑历史档案。

---

## 二、v1.x 体验补齐与既有中期项（按需穿插）

1. **国内云播报小项收尾**
   - 按语音服务商隔离保存角色自定义音色绑定（硅基流动 `speech:...`、百炼 `voice_id`、Fish 32 位 ID 互不覆盖）；
   - 按实际使用反馈决定是否为小米 MiMo / 硅基流动补齐流式切句与边收边播。
2. **跨天主动搭话与事件调度（承接 v1.6.0 SQLite 底座）**
   - 上线自然提起前一天卡关的 Boss / 约定事项，补齐事件调度表与删源对话级联擦除待触发提醒的完整闭环。
3. **展示文本与播报语气指令分离**
   - 解耦屏幕展示文案（含引用来源）与喂给 TTS 的口语/情感指令（适配小米 MiMo / 百炼 `CosyVoice-v3.5`）。
4. **游戏拓展与检索底座（按需）**
   - **《影之刃零》专精适配**：基于插件化 `SaveAdapter` 接入 UE5 `GVAS`（`.sav`）只读存档解析与攻略源（或按社区/抖音投票决定下一个单机专精游戏）；
   - **检索底座按需升级**：结合离线评测收益决定是否在现有 BM25 + 门控上引入「向量 + RRF」混合检索。

---

## 三、远期备选（起量后再议）

1. **微信消息轻融合**：游戏伴随场景下重要消息低干扰语音提醒。
2. **小白开箱轻商业化形态**：如自然流量起量，采用 **无 GPU 轻量云后端**（账号、统一额度中转、跨端云记忆、热点共享缓存），底层推理与 TTS 仍按量调大厂 API；账单未明显超过显卡包月前绝不自租云 GPU。

---

## 四、持续守住的工程与合规红线

- **轻量化底盘不妥协**：坚持 Rust 无界面核心 + Tauri 轻量壳 + 云端流式 TTS，**不引入 5 GB 显存级的本地 GPU TTS**，避免与 3A 游戏抢显存和算力导致掉帧。
- **协议与素材合规**：外部 GPL 项目只借鉴架构思路、绝不复制源码；公开仓库与安装包不收录未经授权的第三方声线母带或版权音频。
- **反作弊与安全底线不变**：**强竞技 PvP（如《无畏契约》《Apex》）严守局内自动休眠、绝不做局内实时看屏报点或内存读取**（竞技类仅允许合法的赛后截图/语音复盘）；存档只读解析、桌面端不注入游戏进程（法环离线遥测仅限离线单机）；用户 API Key 使用 Windows DPAPI 本地加密保存。

## 百炼单角色验证

先选一段有权用于复刻的清晰单人 WAV，推荐 10～20 秒。已有合适的原始录音可直接使用。只有 Fish Audio 音色 ID 时，若该声线允许跨平台复刻，可先用 Fish 朗读一段话并保存成 WAV。百炼保存复刻后的 ID，合成时只需要 ID 和文字。

在仓库根目录使用 PowerShell 7。先在百炼控制台检查华北 2（北京）的 `cosyvoice-v3.5-plus` 额度，需要限免费时开启「用完即停」。

```powershell
# 本地检查 WAV 标识、大小与指纹，无网络请求
./tools/test_bailian_voice.ps1 -AudioPath 'D:/audio/authorized.wav'

# 上传一段参考音频创建音色，同一业务空间重复运行会尝试复用
./tools/test_bailian_voice.ps1 -Model cosyvoice-v3.5-plus -Enroll -WorkspaceId '<业务空间 ID>' -AudioPath 'D:/audio/authorized.wav'

# 用返回的 VoiceId 试听，等待审核通过后再执行
./tools/test_bailian_voice.ps1 -Model cosyvoice-v3.5-plus -WorkspaceId '<业务空间 ID>' -VoiceId '<返回的 VoiceId>' -OutWav './bailian-preview.wav'
```

两条联网命令均在本机终端隐藏输入 Key。试听限制为一条短句，输出 WAV、从 WebSocket 建连起计算的首包与完成耗时，以及服务端返回的计费字符数。复刻不收创建费，合成按字符计费。[声音复刻指南](https://help.aliyun.com/zh/model-studio/voice-cloning-user-guide) · [实时合成说明](https://help.aliyun.com/zh/model-studio/realtime-tts-user-guide)
