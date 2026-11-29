# 角色母带来源与移除通道

本目录（以及安装包里的 `voice_masters/`）的音色素材来自 **公开音色广场**（Fish Audio 社区的公开音色），
仅用于个人、非商业的同人作品演示。

## 单项清单

| 文件 | 对应角色 | 素材性质 | 风险等级 |
|---|---|---|---|
| `claude.wav` | Claude 娘 | 平台合成音色 | 中（平台条款：一般不允许再分发） |
| `deepseek.wav` | DeepSeek 娘 | 平台合成音色 | 中 |
| `gemini.wav` | Gemini 娘 | 平台合成音色 | 中 |
| `gpt.wav` | GPT 娘 | 平台合成音色 | 中 |
| `grok.wav` | Grok 娘 | 平台合成音色 | 中 |
| `thanos.wav` | 灭霸 | 角色 IP（漫威/迪士尼）+ 声音 | **高**（声音权 + 角色 IP 双重风险） |

## 移除通道

- 权利人如认为本仓库或发布包中的素材侵犯其权益，请在本仓库提交 ISSUE 说明文件名与权利依据，核实后**立即删除**对应文件。
- 本项目不以音色素材获利；母带仅作为 TTS 的参考音频（voice cloning reference）使用。
- 架构上母带始终按**目录查找**（`crates/jarvis-core/src/audio/masters.rs`），不做 `include_bytes!` 内嵌，
  因此替换或删除文件无需重新发版，删掉文件后自动回落到 Edge 免费音色。

## 与 MIT 的关系

仓库代码为 MIT 许可；**本目录下的音频素材不在 MIT 覆盖范围内**，版权归原权利人。
新增素材请勿提交进代码仓库（`.gitignore` 已排除 `resources/` 与母带目录）。
