#!/usr/bin/env python3
"""Draws the JARVIS identity from code: app icon (PNG sizes and .icns), the DMG background and the
volume icon. Run `python3 assets/make_brand.py` from the repository root (needs Pillow).

The mark: a squircle of deep navy, a cyan reactor ring made of three arcs with a gap at the top
(the "listening" opening), and a bold geometric J in its centre. Everything is derived from the
constants below so the icon and the screen's ring share one language.
"""
import math
import os
import sys
from PIL import Image, ImageDraw, ImageFilter, ImageFont

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "apps", "desktop", "src-tauri", "icons")
S = 2048  # supersampled canvas, reduced to 1024
CYAN = (56, 189, 248)
ICE = (186, 230, 253)
NAVY_TOP = (16, 28, 52)
NAVY_BOT = (4, 8, 18)


def squircle_mask(size, n=5.0, inset=0.0):
    """Superellipse (macOS-like continuous corner), antialiased by supersampling."""
    big = size * 2
    m = Image.new("L", (big, big), 0)
    px = m.load()
    c = big / 2
    r = big / 2 * (1 - inset)
    for y in range(big):
        dy = abs(y - c) / r
        if dy > 1:
            continue
        # solve |x|^n = 1 - |y|^n
        dx = (1 - dy ** n) ** (1 / n)
        x0, x1 = int(c - dx * r), int(c + dx * r)
        for x in range(max(0, x0), min(big, x1 + 1)):
            px[x, y] = 255
    return m.resize((size, size), Image.LANCZOS)


def vgrad(size, top, bot):
    g = Image.new("RGB", (size, size))
    d = ImageDraw.Draw(g)
    for y in range(size):
        t = y / (size - 1)
        d.line([(0, y), (size, y)], fill=tuple(int(top[i] + (bot[i] - top[i]) * t) for i in range(3)))
    return g


def arc(d, cx, cy, r, a0, a1, w, fill):
    d.arc([cx - r, cy - r, cx + r, cy + r], a0, a1, fill=fill, width=w)


def glow(layer, radius, strength=1.0):
    g = layer.filter(ImageFilter.GaussianBlur(radius))
    if strength != 1.0:
        a = g.getchannel("A").point(lambda v: min(255, int(v * strength)))
        g.putalpha(a)
    return g


def mark(size=S):
    """The glyph on a transparent layer: ring arcs plus the J."""
    L = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(L)
    cx = cy = size // 2
    # Outer ring: three arcs, the opening at the top (270 degrees in PIL = up).
    arc(d, cx, cy, int(size * 0.395), 300, 60, int(size * 0.028), CYAN + (255,))
    arc(d, cx, cy, int(size * 0.395), 75, 195, int(size * 0.028), CYAN + (255,))
    arc(d, cx, cy, int(size * 0.395), 210, 285, int(size * 0.028), CYAN + (255,))
    # Inner thin ring
    arc(d, cx, cy, int(size * 0.335), 0, 360, int(size * 0.007), CYAN + (150,))
    # Tick marks at the opening: two small bars
    for ang in (292, 248):
        a = math.radians(ang)
        r0, r1 = size * 0.355, size * 0.43
        d.line([(cx + r0 * math.cos(a), cy + r0 * math.sin(a)), (cx + r1 * math.cos(a), cy + r1 * math.sin(a))],
               fill=ICE + (255,), width=int(size * 0.012))
    # The J: one continuous stroke with round ends, stamped along its path so the curve is smooth.
    w = size * 0.085
    stem_x = cx + size * 0.05
    top = cy - size * 0.19
    r = size * 0.115                     # radius of the hook
    cy_hook = cy + size * 0.06           # where the stem turns into the hook
    pts = []
    n = 400
    for i in range(n + 1):               # stem
        pts.append((stem_x, top + (cy_hook - top) * i / n))
    for i in range(1, n + 1):            # hook: from 0 to 150 degrees around (stem_x - r, cy_hook)
        a_ = math.radians(150 * i / n)
        pts.append((stem_x - r + r * math.cos(a_), cy_hook + r * math.sin(a_)))
    for (x, y) in pts:
        d.ellipse([x - w / 2, y - w / 2, x + w / 2, y + w / 2], fill=ICE + (255,))
    # a short crossbar on top, as in a geometric capital J
    bar = size * 0.075
    for i in range(200):
        x = stem_x - bar + 2 * bar * i / 199
        d.ellipse([x - w / 2.6, top - w / 2.6, x + w / 2.6, top + w / 2.6], fill=ICE + (255,))
    return L


def icon_1024():
    size = S
    base = vgrad(size, NAVY_TOP, NAVY_BOT).convert("RGBA")
    # soft radial light behind the glyph
    rad = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    ImageDraw.Draw(rad).ellipse([size * .18, size * .12, size * .82, size * .76], fill=CYAN + (70,))
    base.alpha_composite(rad.filter(ImageFilter.GaussianBlur(size * 0.10)))
    g = mark(size)
    base.alpha_composite(glow(g, size * 0.018, 1.6))
    base.alpha_composite(g)
    # top edge highlight
    hl = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    ImageDraw.Draw(hl).ellipse([size * .05, -size * .55, size * .95, size * .22], fill=(255, 255, 255, 22))
    base.alpha_composite(hl)
    mask = squircle_mask(size, inset=0.0)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(base, (0, 0), mask)
    # leave the transparent margin macOS expects (about 100 px of 1024)
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    inner = int(size * 0.8)
    canvas.paste(out.resize((inner, inner), Image.LANCZOS), ((size - inner) // 2, (size - inner) // 2))
    return canvas.resize((1024, 1024), Image.LANCZOS)


def font(size, bold=True):
    for p in ["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc",
              "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf" if bold else "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
              "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf"]:
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def dmg_background(w=660, h=400, scale=2):
    W, H = w * scale, h * scale
    img = vgrad(max(W, H), (14, 24, 44), (5, 9, 20)).crop((0, 0, W, H)).convert("RGBA")
    d = ImageDraw.Draw(img)
    # faint concentric rings echoing the icon, centred between the two drop targets
    cx, cy = W // 2, int(H * 0.52)
    ov = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    od = ImageDraw.Draw(ov)
    for i, r in enumerate((120, 190, 260, 330)):
        od.ellipse([cx - r * scale, cy - r * scale, cx + r * scale, cy + r * scale],
                   outline=CYAN + (34 - i * 7,), width=2)
    img.alpha_composite(ov)
    d = ImageDraw.Draw(img)
    # title and instruction
    d.text((W // 2, int(H * 0.115)), "JARVIS", font=font(34 * scale // 2), fill=ICE + (255,), anchor="mm")
    d.text((W // 2, int(H * 0.2)), "Drag JARVIS into Applications", font=font(15 * scale // 2, False),
           fill=(159, 176, 198, 255), anchor="mm")
    # arrow between the targets (icons sit at x=170 and x=490, y=210 in points)
    ay = 210 * scale
    x0, x1 = 250 * scale, 410 * scale
    d.line([(x0, ay), (x1 - 14 * scale, ay)], fill=CYAN + (230,), width=4 * scale // 2)
    d.polygon([(x1, ay), (x1 - 22 * scale // 2 * 2, ay - 12 * scale), (x1 - 22 * scale // 2 * 2, ay + 12 * scale)], fill=CYAN + (230,))
    d.text((W // 2, int(H * 0.93)), "Unsigned preview  -  see READ ME FIRST.txt for the first launch",
           font=font(11 * scale // 2, False), fill=(120, 140, 166, 255), anchor="mm")
    return img.convert("RGB")


def main():
    os.makedirs(OUT, exist_ok=True)
    icon = icon_1024()
    icon.save(os.path.join(OUT, "icon.png"))
    for n in (32, 128, 256, 512):
        icon.resize((n, n), Image.LANCZOS).save(os.path.join(OUT, f"{n}x{n}.png"))
    icon.resize((256, 256), Image.LANCZOS).save(os.path.join(OUT, "128x128@2x.png"))
    icon.save(os.path.join(OUT, "icon.icns"), format="ICNS")
    dmg = os.path.join(os.path.dirname(os.path.abspath(__file__)), "dmg")
    os.makedirs(dmg, exist_ok=True)
    bg = dmg_background()
    bg.save(os.path.join(dmg, "background@2x.png"))
    bg.resize((660, 400), Image.LANCZOS).save(os.path.join(dmg, "background.png"))
    icon.save(os.path.join(dmg, "VolumeIcon.icns"), format="ICNS")
    print("brand assets written")


if __name__ == "__main__":
    sys.exit(main())
