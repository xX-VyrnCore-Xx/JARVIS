#!/usr/bin/env python3
"""Writes the background of the install window: a dark panel with an arrow from the app to Applications.
No dependencies (a PNG is written by hand), so the release job needs nothing extra for it.
Usage: make-background.py OUT.png   (600 x 400, the size of the window in settings.py)"""
import struct
import sys
import zlib

W, H = 600, 400
TOP, BOTTOM, ARROW = (10, 14, 20), (23, 32, 51), (56, 189, 248)


def pixel(x: int, y: int):
    t = y / (H - 1)
    base = tuple(round(TOP[i] + (BOTTOM[i] - TOP[i]) * t) for i in range(3))
    cy = 190  # the icons sit on this line
    shaft = 235 <= x <= 345 and abs(y - cy) <= 5
    head = 345 < x <= 385 and abs(y - cy) <= (385 - x) * 0.9
    return ARROW if shaft or head else base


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
