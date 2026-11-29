import io
import json
import sys
import wave

# Windows 下 stdout 走管道时默认 locale 编码（cp936），必须锁定 UTF-8，
# 否则 Rust 侧 from_utf8_lossy 会拿到乱码。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")

import numpy as np
import sherpa_onnx

recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
    model=sys.argv[1],
    tokens=sys.argv[2],
    num_threads=2,
    use_itn=True,
    language="zh",
    provider="cpu",
)


def transcribe(data):
    with wave.open(io.BytesIO(data), "rb") as wav:
        if wav.getnchannels() != 1 or wav.getsampwidth() != 2:
            raise ValueError("expected mono PCM16 WAV")
        rate = wav.getframerate()
        pcm = np.frombuffer(wav.readframes(wav.getnframes()), dtype="<i2")
    stream = recognizer.create_stream()
    stream.accept_waveform(rate, pcm.astype(np.float32) / 32768.0)
    recognizer.decode_stream(stream)
    return stream.result.text


if len(sys.argv) == 4:
    with open(sys.argv[3], "rb") as wav:
        print(transcribe(wav.read()))
else:
    print("READY", flush=True)
    source = sys.stdin.buffer
    for header in source:
        length = int(header)
        data = source.read(length)
        if len(data) != length:
            break
        try:
            text = transcribe(data)
        except (ValueError, EOFError, RuntimeError, wave.Error):
            text = ""
        print(json.dumps(text), flush=True)
