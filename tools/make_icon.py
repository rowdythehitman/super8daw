#!/usr/bin/env python3
"""Generate the SUPER8 app icon (32x32 pixel art, scaled up with nearest neighbour).

    python3 tools/make_icon.py      (needs Pillow)

Writes assets/icon_{32,64,128,256,512}.png
"""
import os
from PIL import Image

PAL = {
    ".": (0, 0, 0, 0),
    "k": (0x00, 0x00, 0x00, 255),
    "b": (0x1D, 0x2B, 0x53, 255),
    "d": (0x11, 0x1D, 0x35, 255),
    "r": (0xFF, 0x00, 0x4D, 255),
    "p": (0xFF, 0x77, 0xA8, 255),
    "y": (0xFF, 0xEC, 0x27, 255),
    "w": (0xFF, 0xF1, 0xE8, 255),
    "g": (0xC2, 0xC3, 0xC7, 255),
    "c": (0x29, 0xAD, 0xFF, 255),
}

S = ["###", "#..", "###", "..#", "###"]
EIGHT = ["###", "#.#", "###", "#.#", "###"]


def build():
    n = 32
    img = [["." for _ in range(n)] for _ in range(n)]

    def rect(x, y, w, h, c):
        for yy in range(y, y + h):
            for xx in range(x, x + w):
                if 0 <= xx < n and 0 <= yy < n:
                    img[yy][xx] = c

    # rounded tile with a pink rim
    rect(2, 1, 28, 30, "r")
    rect(1, 2, 30, 28, "r")
    rect(3, 2, 26, 28, "b")
    rect(2, 3, 28, 26, "b")
    # scanline-ish header strip
    rect(3, 3, 26, 2, "d")
    # "S8" in 3x5 glyphs at 3x scale, yellow with a dark drop shadow
    for gi, glyph in enumerate([S, EIGHT]):
        ox = 6 + gi * 11
        for ry, row in enumerate(glyph):
            for rx, ch in enumerate(row):
                if ch == "#":
                    rect(ox + rx * 3 + 1, 6 + ry * 3 + 1, 3, 3, "k")
                    rect(ox + rx * 3, 6 + ry * 3, 3, 3, "y")
    # little piano keyboard along the bottom
    rect(4, 23, 24, 6, "w")
    for x in range(4, 28, 4):
        rect(x + 3, 23, 1, 6, "g")
    for x in [6, 10, 18, 22, 26]:
        if x < 27:
            rect(x, 23, 2, 3, "k")
    # one key "pressed"
    rect(12, 26, 3, 3, "c")
    return img


def main():
    px = build()
    base = Image.new("RGBA", (32, 32))
    for y, row in enumerate(px):
        for x, c in enumerate(row):
            base.putpixel((x, y), PAL[c])
    out = os.path.join(os.path.dirname(__file__), "..", "assets")
    for size in (32, 64, 128, 256, 512):
        base.resize((size, size), Image.NEAREST).save(os.path.join(out, f"icon_{size}.png"))
    print("wrote icons to", os.path.abspath(out))


if __name__ == "__main__":
    main()
