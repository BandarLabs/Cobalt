#!/usr/bin/env python3
"""Draws the picture the drive sends as somebody's own photo.

    python3 make/fixture.py

It is made here, not photographed, so that nobody's house is in it.
"""

import random
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent.parent / "fixtures" / "grandmas-house.jpg"
WIDE, HIGH = 1200, 900


def main():
    dice = random.Random(7)
    page = Image.new("RGB", (WIDE, HIGH))
    draw = ImageDraw.Draw(page)
    for y in range(HIGH):
        shade = 170 + 70 * y // HIGH
        draw.line([(0, y), (WIDE, y)], fill=(shade - 40, shade - 10, 240))
    draw.rectangle([0, 660, WIDE, HIGH], fill=(110, 140, 80))
    draw.rectangle([300, 340, 900, 720], fill=(200, 178, 150))
    draw.polygon([(250, 350), (600, 130), (950, 350)], fill=(110, 60, 50))
    draw.rectangle([760, 150, 820, 290], fill=(120, 75, 60))
    draw.rectangle([545, 520, 655, 720], fill=(50, 70, 100))
    for left in (370, 720):
        draw.rectangle([left, 430, left + 120, 540], fill=(240, 240, 235))
        draw.rectangle([left + 8, 438, left + 112, 532], fill=(70, 85, 100))
        draw.line([(left + 60, 430), (left + 60, 540)], fill=(240, 240, 235), width=8)
    draw.polygon([(545, 720), (655, 720), (760, HIGH), (440, HIGH)], fill=(170, 165, 155))
    draw.ellipse([20, 330, 260, 640], fill=(70, 105, 60))
    draw.rectangle([125, 600, 155, 720], fill=(90, 65, 45))
    page = page.filter(ImageFilter.GaussianBlur(1.5))
    dots = page.load()
    for y in range(HIGH):
        for x in range(WIDE):
            noise = dice.randint(-7, 7)
            dots[x, y] = tuple(max(0, min(255, part + noise)) for part in dots[x, y])
    OUT.parent.mkdir(exist_ok=True)
    page.save(OUT, quality=70)


if __name__ == "__main__":
    main()
