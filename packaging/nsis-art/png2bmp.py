"""把 chromium 截的 PNG 转成 NSIS 需要的 24 位 BMP（无压缩、自底向上）。

只用标准库：zlib 解压 + 手工反滤波，够处理 chromium 输出的 RGBA/RGB PNG。
NSIS 的 MUI 侧栏图必须是 BMP；PNG 直接给它会报错。
"""

from __future__ import annotations

import struct
import sys
import zlib
from pathlib import Path


def read_png(path: Path) -> tuple[int, int, int, list[bytearray]]:
    raw = path.read_bytes()
    if raw[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path} 不是 PNG")
    pos = 8
    width = height = bit_depth = color_type = 0
    idat = bytearray()
    while pos < len(raw):
        length = struct.unpack(">I", raw[pos : pos + 4])[0]
        kind = raw[pos + 4 : pos + 8]
        body = raw[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, bit_depth, color_type = struct.unpack(">IIBB", body[:10])
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    if bit_depth != 8 or color_type not in (2, 6):
        raise SystemExit(f"不支持的 PNG 格式：bit_depth={bit_depth} color_type={color_type}")
    channels = 4 if color_type == 6 else 3
    data = zlib.decompress(bytes(idat))
    stride = width * channels
    rows: list[bytearray] = []
    prev = bytearray(stride)
    cursor = 0
    for _ in range(height):
        filter_type = data[cursor]
        cursor += 1
        line = bytearray(data[cursor : cursor + stride])
        cursor += stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = prev[i]
            c = prev[i - channels] if i >= channels else 0
            if filter_type == 1:
                line[i] = (line[i] + a) & 0xFF
            elif filter_type == 2:
                line[i] = (line[i] + b) & 0xFF
            elif filter_type == 3:
                line[i] = (line[i] + ((a + b) >> 1)) & 0xFF
            elif filter_type == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xFF
        rows.append(line)
        prev = line
    return width, height, channels, rows


def write_bmp(path: Path, width: int, height: int, channels: int, rows: list[bytearray]) -> None:
    row_bytes = width * 3
    padding = (4 - row_bytes % 4) % 4
    pixel_data = bytearray()
    for line in reversed(rows):  # BMP 自底向上
        for x in range(width):
            i = x * channels
            r, g, b = line[i], line[i + 1], line[i + 2]
            # 纯白底的 header 图：把半透明像素与白色混合，避免出现黑边
            if channels == 4:
                alpha = line[i + 3]
                if alpha != 255:
                    r = (r * alpha + 255 * (255 - alpha)) // 255
                    g = (g * alpha + 255 * (255 - alpha)) // 255
                    b = (b * alpha + 255 * (255 - alpha)) // 255
            pixel_data += bytes((b, g, r))
        pixel_data += b"\x00" * padding

    header_size = 40
    file_size = 14 + header_size + len(pixel_data)
    out = bytearray()
    out += b"BM" + struct.pack("<IHHI", file_size, 0, 0, 14 + header_size)
    out += struct.pack(
        "<IiiHHIIiiII",
        header_size,
        width,
        height,
        1,
        24,
        0,
        len(pixel_data),
        2835,
        2835,
        0,
        0,
    )
    out += pixel_data
    path.write_bytes(out)


def convert(src: Path, dest: Path) -> None:
    width, height, channels, rows = read_png(src)
    write_bmp(dest, width, height, channels, rows)
    print(f"{dest.name}: {width}x{height} <- {src.name}")


if __name__ == "__main__":
    pairs = sys.argv[1:]
    if len(pairs) % 2:
        raise SystemExit("用法：png2bmp.py <src.png> <dest.bmp> [...]")
    for i in range(0, len(pairs), 2):
        convert(Path(pairs[i]), Path(pairs[i + 1]))
