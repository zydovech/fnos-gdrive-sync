#!/usr/bin/env python3
"""Generate crisp anti-aliased 64x64 and 256x256 RGBA PNG icons for fnOS FPK without external deps."""

import math
import os
import struct
import zlib


def write_png(path: str, width: int, height: int, rgba: bytearray) -> None:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)
        raw.extend(rgba[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(png)


def clamp(v: float, lo: float = 0.0, hi: float = 1.0) -> float:
    return lo if v < lo else (hi if v > hi else v)


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    t = clamp((x - edge0) / (edge1 - edge0))
    return t * t * (3.0 - 2.0 * t)


def sd_rounded_box(px: float, py: float, bx: float, by: float, r: float) -> float:
    qx = abs(px) - bx + r
    qy = abs(py) - by + r
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def sd_segment(px: float, py: float, ax: float, ay: float, bx: float, by: float) -> float:
    pax, pay = px - ax, py - ay
    bax, bay = bx - ax, by - ay
    h = clamp((pax * bax + pay * bay) / (bax * bax + bay * bay + 1e-9))
    return math.hypot(pax - bax * h, pay - bay * h)


def blend(dst, sr, sg, sb, sa):
    da = dst[3]
    out_a = sa + da * (1.0 - sa)
    if out_a <= 1e-6:
        return (0.0, 0.0, 0.0, 0.0)
    r = (sr * sa + dst[0] * da * (1.0 - sa)) / out_a
    g = (sg * sa + dst[1] * da * (1.0 - sa)) / out_a
    b = (sb * sa + dst[2] * da * (1.0 - sa)) / out_a
    return (r, g, b, out_a)


def render_icon(size: int) -> bytearray:
    buf = bytearray(size * size * 4)
    aa = 1.6 / size

    for y in range(size):
        ny = (y + 0.5) / size * 2.0 - 1.0
        for x in range(size):
            nx = (x + 0.5) / size * 2.0 - 1.0

            # Outer squircle background
            d_box = sd_rounded_box(nx, ny, 0.90, 0.90, 0.36)
            bg_alpha = 1.0 - smoothstep(-aa, aa, d_box)
            if bg_alpha <= 0.001:
                continue

            # Diagonal vibrant blue -> cyan gradient
            grad = clamp((nx + ny + 2.0) / 4.0)
            r = 28 + (14 - 28) * grad
            g = 94 + (165 - 94) * grad
            b = 235 + (233 - 235) * grad

            # Subtle top-left gloss highlight
            gloss = clamp(1.0 - math.hypot(nx + 0.45, ny + 0.55) * 0.95) * 0.18
            col = (
                clamp((r + 255 * gloss) / 255.0),
                clamp((g + 255 * gloss) / 255.0),
                clamp((b + 255 * gloss) / 255.0),
                bg_alpha,
            )

            # Stylized Drive-inspired Sync Ribbon Triangle (3 crisp geometric bars)
            # Left rising bar (pure white)
            d_left = sd_segment(nx, ny, -0.46, 0.30, -0.06, -0.44) - 0.135
            a_left = (1.0 - smoothstep(-aa, aa, d_left)) * bg_alpha
            col = blend(col, 1.0, 1.0, 1.0, a_left * 0.98)

            # Right descending bar (warm golden-amber accent)
            d_right = sd_segment(nx, ny, 0.06, -0.44, 0.46, 0.30) - 0.135
            a_right = (1.0 - smoothstep(-aa, aa, d_right)) * bg_alpha
            col = blend(col, 0.99, 0.85, 0.32, a_right * 0.96)

            # Bottom horizontal bar (fresh emerald/mint accent)
            d_bot = sd_segment(nx, ny, -0.38, 0.40, 0.38, 0.40) - 0.125
            a_bot = (1.0 - smoothstep(-aa, aa, d_bot)) * bg_alpha
            col = blend(col, 0.42, 0.96, 0.78, a_bot * 0.96)

            # Subtle center sync ring dot
            d_ring = abs(math.hypot(nx, ny - 0.06) - 0.13) - 0.032
            a_ring = (1.0 - smoothstep(-aa, aa, d_ring)) * bg_alpha
            col = blend(col, 1.0, 1.0, 1.0, a_ring * 0.85)

            idx = (y * size + x) * 4
            buf[idx] = int(clamp(col[0]) * 255)
            buf[idx + 1] = int(clamp(col[1]) * 255)
            buf[idx + 2] = int(clamp(col[2]) * 255)
            buf[idx + 3] = int(clamp(col[3]) * 255)

    return buf


def main() -> None:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    fpk_dir = os.path.join(root, "fpk")
    ui_img_dir = os.path.join(fpk_dir, "app", "ui", "images")

    img64 = render_icon(64)
    img256 = render_icon(256)

    write_png(os.path.join(fpk_dir, "ICON.PNG"), 64, 64, img64)
    write_png(os.path.join(fpk_dir, "ICON_256.PNG"), 256, 256, img256)
    write_png(os.path.join(ui_img_dir, "icon_64.png"), 64, 64, img64)
    write_png(os.path.join(ui_img_dir, "icon_256.png"), 256, 256, img256)
    print("Generated 64x64 and 256x256 PNG icons successfully.")


if __name__ == "__main__":
    main()
