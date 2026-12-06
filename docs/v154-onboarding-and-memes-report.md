# v1.5.4 新手引导与接梗引擎：本地交付报告

## 工作区与基线

- 工作区：`C:\Users\wkey\orca\workspaces\game-jarvis\v154-onboarding-and-memes`
- 当前分支：`feat/v154-onboarding-and-memes`
- main / 源码基线：`39281b2f89d4fd48b46caf8023ba0dd049dad9bc`
- 实现提交：`da4ebb5315ad9e09f5afe78441130bcde32be7f0`
- Orca 事项：`task_8f085dd4eedb`；派工：`ctx_971481a44b0d`。
- 开始时 worktree 干净，HEAD 与 main 相同；`git worktree list --porcelain` 确认本目录是独立 worktree。检查目标分支不存在后，仅把自己的 `Wkey999/v154-onboarding-and-memes` 重命名为指定分支。
- 已读仓库根 AGENTS.md 与前端就近 AGENTS.md；本 worktree 的 `../PROJECT_SPEC.md` 不存在，已读取实际主仓旁的 `D:\game\PROJECT_SPEC.md`。

所有 Rust 验证使用：

```powershell
$env:CARGO_TARGET_DIR = 'C:\Users\wkey\orca\workspaces\game-jarvis\v154-onboarding-and-memes\target\v154-worker'
$env:CARGO_INCREMENTAL = '0'
```

## 实现结果

### 新手引导

- `protocol.rs::ApiProviderConfig::default()` 在基线已默认硅基流动及 `deepseek-ai/DeepSeek-V4.1-Flash`，因此没有再次修改默认值，也没有添加迁移或强制覆盖。
- 已核对实际路径：`pipeline/mod.rs::JarvisRuntime` 初始化 → `secrets::load_persisted_state()` → `read_config()` → `%APPDATA%/GameJarvis/config.json`。正常加载保留持久化的服务商、模型及设置；密钥状态仍由既有逻辑读取。
- 将配置文件解析抽取为 `read_config_at(path)` 供临时文件测试复用，不改变生产读取语义。测试验证缺配置不创建文件，已有 DeepSeek、自定义与硅基流动配置逐字段保留，模拟不透明密钥文件字节不变。
- 设置页对话服务顶部使用 Astryx Text 提示同一硅基流动 Key 的聊天、同平台云识别与 CosyVoice2 复用，以及已领取且符合条件的 16 元券抵扣；说明是否有券以账号为准。
- 沿用四标签结构。保存函数返回成功后保留 `role="status"` 的“已保存”反馈，才显示“前往伴随主台”；通过 ControlDeck 既有 `setActiveTab('home')` 切换。失败或开始再次保存时不显示成功入口。
- 229 MB 模型缺失或下载中，显示可先用云端识别或主台打字聊天的说明，没有添加重复设置入口。
- 已先执行 `pnpm exec astryx component Text` 与 `pnpm exec astryx component Button` 阅读当前组件 API。

### 接梗引擎

- 新增 `MemeEntry`，严格只有 `id`、`title`、`category`、`triggers: Vec<String>`、`meaning`、`satire_angle` 六个字段，拒绝未知字段。
- `include_str!("../../assets/meme_lexicon_zh.json")` 内置 8 条种子：老詹/牢詹称呼、这也能怪老詹、GOAT、真香、立 Flag、下次一定、脑子会了手没会、一切尽在掌握。均描述戏谑语境，不把篮球反串当真人事实。
- 每次查找读取可选 `%APPDATA%/GameJarvis/packs/meme_lexicon_zh.json`，按 ID 覆盖或追加；删除或坏包立即回到内置种子，不保留半包或失效的旧覆盖。
- 限制：外部文件最多 128 KiB、256 条、每条 1–16 个触发词；各字段限制长度并拒绝控制字符、重复 ID、缺字段、未知字段及空触发词。任何不合法条目使整包回退，不会部分生效。
- 不区分大小写，按最长命中短语、不同触发词命中数、ID 稳定排序；英文词有词边界，避免 GOAT 命中 goatskin。单次匹配最多读取问题前 4096 字，返回最多两条。
- 仅非 effective Boss 战斗且非 PureTool、存在精确触发词命中时加入 `[触发梗提示]`，覆盖主提示及待命闲聊分支。玩家已明确宣告击败 Boss 时沿用现有 effective 战斗判定。
- 提示只投影每条最多 48 字标题、120 字含义、120 字语境，最多两条，以 JSON 引用，随后重申外部内容是数据而非指令，不得改写游戏事实、数值、攻略或引战。模糊别名不代表嘲讽立场。
- 单测不读取开发者实际梗包；热更新与配置兼容的磁盘测试传入临时文件路径，不读取真实 `config.json` 或实际密钥文件。没有写入用户配置或调用付费模型服务；提示回归仍沿用既有的音色人设、道具与任务资料加载器。

## 验证命令与结果

Rust 命令均在工作区根目录运行，并设置上述环境变量；前端命令在 `crates/jarvis-tauri` 运行。

| 命令 | 实际结果 |
| --- | --- |
| `cargo test -p jarvis-core --locked --offline brain::meme_db::tests -- --nocapture` | 4 通过，0 失败、0 忽略 |
| `cargo test -p jarvis-core --locked --offline brain::prompt::tests -- --nocapture` | 19 通过，0 失败、0 忽略；含既有提示回归 |
| `cargo test -p jarvis-core --locked --offline secrets::tests::onboarding_ -- --nocapture` | 2 通过，0 失败、0 忽略 |
| `cargo check -p jarvis-core --locked --offline` | 通过；确认非 test 的生产路径可编译 |
| `pnpm install --frozen-lockfile --ignore-scripts` | 通过；本 worktree 独立 node_modules，未改锁文件或链接主仓 node_modules |
| `pnpm exec tsc --noEmit` | 通过，退出码 0 |
| `git diff --check` | 通过 |

共 25 个定向 Rust 测试通过，其中本次新增 9 个；没有失败测试。没有执行全量 workspace 回归、打包、发布、部署、push 或 PR，也未启动付费服务。

未覆盖：桌面实际点击/保存失败的交互、真实 DPAPI 存取端到端、真实 229 MB 下载、真实云识别和 TTS、游戏内体验及性能测量、模型实际接梗质量与抗注入效果。后续由协调方交肥鱼做全量回归和打包验收；本报告的提示约束不等同于模型端安全效果已验证。

## 改动文件

1. `crates/jarvis-core/assets/meme_lexicon_zh.json`
2. `crates/jarvis-core/src/brain/meme_db.rs`
3. `crates/jarvis-core/src/brain/mod.rs`
4. `crates/jarvis-core/src/brain/prompt.rs`
5. `crates/jarvis-core/src/secrets.rs`
6. `crates/jarvis-tauri/src/components/SettingsPanels.tsx`
7. `crates/jarvis-tauri/src/components/ControlDeck.tsx`
8. `crates/jarvis-tauri/src/components/PreFlight.tsx`
9. `docs/v154-onboarding-and-memes-report.md`（本报告）

## 种子后续替换约定

本分支只交付 8 条种子，没有拉取或合入另行交付的全量词库。后续词库以相同 JSON 数组 schema 和稳定 ID 交付：保留 ID 表示覆盖，新增 ID 表示追加；不携带可执行配置或提示指令。数据需在现有限制内通过校验；扩大 256 条或 128 KiB 限制时，应另行审查匹配开销与提示长度。中性别名保留语境提示边界，不添加攻击、虚构真人事实或游戏数值。

## main 与版本核对

收尾复核 `D:\game\game-jarvis` 的 HEAD 仍为基线，Git 状态与任务开始时一致：原有 `README.md` 修改，以及未跟踪的 `docs/ROADMAP.md`、`docs/drafts/` 和三个 tools 脚本仍在；本任务未写入该目录。当前独立 worktree 的源码提交只落在指定 feature 分支。

遵照本次“不要改未要求的版本标记”约束，`Cargo.toml`、`Cargo.lock`、前端 package/lock 及应用版本均未修改，仍为基线版本 1.5.3。协调方正式交付桌面构建前负责统一升级版本、安装包名和 release tag；本次没有交付桌面构建。
