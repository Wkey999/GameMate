# GameMate 2.1.0 本机验证说明

## 实机验收

1. 在法环离线单机里启用原有遥测。打开主动搭话和拾取提醒，捡到新装备后，听到提醒的 35 秒内问“这个有什么用”。再换地图或换话题，检查是否仍错误引用旧提醒。
2. 让中文 Boss 名称和血条出现，问“这是什么 Boss”，接着说“你再看一眼”“现在呢”。移动相机或等血条消失，检查回答是否根据新画面变化。没有拿到新图时应明确告知。可查看来源“连续看屏 · Boss”和“本地 OCR · Boss 血条”。后者只在识别成功时出现。
3. 说“我打算剪个游戏视频，预算一百”，聊一会儿别的，再问“还记得我之前要做视频的事情吗”。同一人格在当前话题内可检索最近 45 分钟的玩家原话。换游戏只允许部分个人计划和偏好跨场景使用。清空或明确重置话题后检查旧内容不再召回。
4. 默认闲聊间隔 180 秒。安静赶路时，有机会在安静满 75 秒后提早说一次。检查战斗、Boss 在场、45 米内有存活威胁、录音或正在答题时不会插入闲聊。自定义间隔仍按原设置。
5. 同分辨率、同图形设置、同录制状态，用相同路线比较关闭助手和打开助手。分别测静止、跑图、战斗、连续看屏和鸣潮看号。每轮至少 60 秒，记录平均 FPS、1% low 和卡顿时间点。单独记录第一次提问的冷启动。离线截屏回放不能替代帧时间实测。

## 可选模型包

构建时将环境变量 `GAMEMATE_LOCAL_PYTHON` 指向受信任的 Python 绝对路径。此次本机使用 Python 3.14、onnxruntime、numpy、Pillow 和 tokenizers。将以下文件放在运行程序旁的 `resources/local-models-v1/`，包括单独运行测试程序时。正式安装包尚未捆绑解释器和模型。

| 本地文件 | 来源 |
| --- | --- |
| bge.onnx | [Xenova/bge-small-zh-v1.5 量化模型](https://huggingface.co/Xenova/bge-small-zh-v1.5/resolve/75c43b069aac4d136ba6bc1122f995fedcfd2781/onnx/model_quantized.onnx) |
| tokenizer.json | [同版本分词器](https://huggingface.co/Xenova/bge-small-zh-v1.5/resolve/75c43b069aac4d136ba6bc1122f995fedcfd2781/tokenizer.json) |
| rec.onnx | [RapidOCR PP-OCRv5 中文移动识别模型](https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_mobile.onnx) |

模型加载前由 `crates/jarvis-core/src/local_models.py` 验证 SHA-256。运行时不自动下载。两个模型共用一个低优先级进程，CPU 单线程推理，忙时跳过，单次读写等待上限 1250 毫秒，空闲 60 秒释放。回忆优先用 SQLite FTS5，未命中才取最多 24 个候选进行语义比较。血条识别只处理近 16:9、宽度不超过 1920 的内部截图，两个裁剪区域的结果一致且置信度足够才采用。缺模型、超时或不确定时保留原有问答路径。

设置 `GAMEMATE_REPLAY_FRAME` 为测试 PNG 的绝对路径，`GAMEMATE_REPLAY_NAME` 为预期名称片段，再运行已编译的核心测试程序并附带 `--ignored --exact local_models::local_model_pack_replay --nocapture`，可检查冷、热识别以及语义排序。

法环使用按需抓图和原有遥测、死亡检测。鸣潮缓存采样最短间隔为看号时 250 毫秒、平时 950 毫秒，录音和答题时暂停采样。通用适配只为已挂接的游戏提供明确看屏请求入口，影之刃零和 Minecraft 的专属事件仍需单独实现。
