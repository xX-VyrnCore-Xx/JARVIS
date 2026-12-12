#!/usr/bin/env python3
"""Writes the background of the install window: a dark panel with an arrow from the app to Applications.
No dependencies (a PNG is written by hand), so the release job needs nothing extra for it.
Usage: make-background.py OUT.png   (600 x 400, the size of the window in settings.py)"""
import struct
import sys
import zlib

W, H = 600, 400
TOP, BOTTOM = (9, 14, 26), (206, 220, 238)  # dark at the top, light where the black Finder labels are drawn
ARROW = (255, 255, 255)
GLOW = (56, 189, 248)
SS = 4  # samples per side for every pixel, so the edges are smooth


def smooth(t: float) -> float:
    return t * t * (3 - 2 * t)


def arrow_cover(x: float, y: float) -> float:
    """1 inside the arrow (a rounded shaft and a wide head), else 0. The icons sit on y = 190."""
    cy = 190.0
    if 232 <= x <= 346 and abs(y - cy) <= 4.5:
        return 1.0
    if 346 < x <= 392 and abs(y - cy) <= (392 - x) * 0.62:
        return 1.0
    # round cap on the left end of the shaft
    return 1.0 if (x - 232) ** 2 + (y - cy) ** 2 <= 4.5 ** 2 else 0.0


def pixel(x: int, y: int):
    t = smooth(y / (H - 1))
    base = [TOP[i] + (BOTTOM[i] - TOP[i]) * t for i in range(3)]
    # a soft glow behind the arrow
    d = (((x - 312) / 120) ** 2 + ((y - 190) / 55) ** 2) ** 0.5
    if d < 1:
        g = (1 - d) ** 2 * 0.25
        base = [base[i] * (1 - g) + GLOW[i] * g for i in range(3)]
    n = 0
    for sy in range(SS):
        for sx in range(SS):
            n += arrow_cover(x + (sx + 0.5) / SS, y + (sy + 0.5) / SS)
    a = n / (SS * SS)
    return tuple(round(base[i] * (1 - a) + ARROW[i] * a) for i in range(3))


def png(path: str) -> None:
    raw = b"".join(b"\x00" + bytes(c for x in range(W) for c in pixel(x, y)) for y in range(H))

    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)))
        f.write(chunk(b"IDAT", zlib.compress(raw, 9)))
        f.write(chunk(b"IEND", b""))


if __name__ == "__main__":
    png(sys.argv[1])
