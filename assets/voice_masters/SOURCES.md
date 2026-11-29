# 音色母带说明

本目录（以及安装包里的 `voice_masters/`）存放 TTS 使用的参考音频（voice cloning reference），
服务于个人、非商业的同人作品演示。

## 文件清单

| 文件 | 对应角色 |
|---|---|
| `claude.wav` | Claude 娘 |
| `deepseek.wav` | DeepSeek 娘 |
| `gemini.wav` | Gemini 娘 |
| `gpt.wav` | GPT 娘 |
| `grok.wav` | Grok 娘 |
| `thanos.wav` | 灭霸 |

`manifest.json` 中另有三个角色条目（qwen / glm / kimi）暂未附带音频文件，这些角色会回落到 Edge 免费音色。

## 移除通道

- 权利人如认为本仓库或发布包中的内容存在问题，请在本仓库提交 ISSUE 说明文件名与依据，核实后**立即删除**对应文件。
- 本项目不以音色素材获利。
- 架构上母带始终按**目录查找**（`crates/jarvis-core/src/audio/masters.rs`），不做 `include_bytes!` 内嵌，
  因此替换或删除文件无需重新发版，删掉文件后自动回落到 Edge 免费音色。

## 与 MIT 的关系

- 仓库代码为 MIT 许可；本目录下的音频母带不在该许可范围内，不随代码一并授权给第三方商用。
- 角色名称与设定归各自权利人，本项目仅在同人语境下使用，与官方无关。
- 如需复用本项目代码，请自行替换这些音频素材。
