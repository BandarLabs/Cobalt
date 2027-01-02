#!/usr/bin/env python3
"""Cuts the White Rabbit for the page a reader restarts on.

John Tenniel's drawing for the 1890 "Nursery Alice", which is in the public
domain, is stood on one flat ground, so that only the grass and the rabbit are
drawn, and its stepped edges are smoothed. It is made as wide as the widest
panel, once in greys and once in colour, into crates/kobo-ui/art.

Usage: python3 tools/restart-art/make.py
"""

import os

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "..", "crates", "kobo-ui", "art")
WIDE = 1440
# How much larger than the scan the drawing is on a page 1072 wide, and how
# much of its left side is off that page.
SCALE = 1.25 * WIDE / 1072
LEFT = 170
# The ground, as crates/kobo-ui/src/restart.rs fills the rest of the page.
GREY = (170, 170, 170)
TINT = (102, 153, 221)
WHITE = (255, 255, 255)
BLACK = (0, 0, 0)


def outside(scan, ink):
    """The white around the rabbit, and among the grass."""
    colours = np.ptp(np.asarray(scan).astype(int), axis=2) > 20
    coloured = Image.fromarray((colours * 255).astype("uint8"))
    wall = ImageChops.lighter(ink, coloured).filter(ImageFilter.MaxFilter(5))
    mask = Image.new("L", (scan.width + 2, scan.height + 2), 0)
    mask.paste(wall, (1, 1))
    ImageDraw.floodfill(mask, (0, 0), 128)
    found = mask.point(lambda v: 255 if v == 128 else 0)
    found = found.crop((1, 1, scan.width + 1, scan.height + 1))
    found = found.filter(ImageFilter.MaxFilter(5))
    found = ImageChops.subtract(ImageChops.subtract(found, ink), coloured)
    draw = ImageDraw.Draw(found)
    draw.rectangle((893, 560, scan.width, scan.height), fill=255)
    draw.rectangle((880, 640, scan.width, 712), fill=255)
    grass = [(0, 560), (200, 560), (200, 700), (272, 790), (362, 884), (446, 912), (446, 953), (0, 953)]
    draw.polygon(grass, fill=255)
    return ImageChops.subtract(found, ink)


def smooth(ink, size):
    """The ink at its new size, without the square steps of the scan."""
    large = ink.resize((ink.width * 4, ink.height * 4), Image.BICUBIC)
    large = large.filter(ImageFilter.GaussianBlur(4.6))
    large = large.point(lambda v: min(255, max(0, (v - 104) * 5)))
    return large.resize(size, Image.LANCZOS)


def under_ink(flat, ink):
    """Runs each flat colour on under the ink, so that no edge of it shows."""
    colours = np.asarray(flat).copy()
    covered = np.asarray(ink) > 0
    for _ in range(9):
        for step in ((0, 1), (0, -1), (1, 0), (-1, 0)):
            beside = np.roll(colours, step, (0, 1))
            hidden = np.roll(covered, step, (0, 1))
            takes = covered & ~hidden
            colours[takes] = beside[takes]
            covered &= hidden
    return Image.fromarray(colours)


def page(colour):
    scan = Image.open(os.path.join(HERE, "rabbit.png")).convert("RGB")
    ink = scan.convert("L").point(lambda v: 255 if v < 60 else 0)
    around = outside(scan, ink)
    if colour:
        flat = scan.copy()
        flat.paste(TINT, (0, 0), around)
        base = under_ink(flat, ink)
    else:
        spread = around.filter(ImageFilter.MaxFilter(3))
        base = Image.composite(
            Image.new("RGB", scan.size, GREY), Image.new("RGB", scan.size, WHITE), spread
        )
    size = (round(scan.width * SCALE), round(scan.height * SCALE))
    drawn = base.resize(size, Image.BICUBIC)
    drawn.paste(BLACK, (0, 0), smooth(ink, size))
    left = round(LEFT * SCALE)
    drawn = drawn.crop((left, 12, left + WIDE, size[1]))
    # What a panel can show, which also packs small.
    return drawn.point(lambda v: round(v / 17) * 17)


def main():
    os.makedirs(OUT, exist_ok=True)
    page(False).convert("L").save(os.path.join(OUT, "rabbit-grey.png"), optimize=True)
    whole = page(True)
    whole = whole.quantize(128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
    whole.save(os.path.join(OUT, "rabbit-colour.png"), optimize=True)


main()
