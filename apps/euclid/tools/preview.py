"""Draws the figures as the app does, to be looked at.

    python3 preview.py OUT [KEY ...]            every figure, thirty to a sheet
    python3 preview.py OUT --steps KEY ...      a figure once for every step

Reads the assets, so what is seen is what is shipped. Line widths and sizes
are the ones in src/figure.rs.
"""

import math
import os
import re
import sys

from PIL import Image, ImageChops, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")
WIDE, TALL, EDGE = 82.0, 54.0, 5.0
DOT = 11.811 / 2  # half of 300 to the inch, in dots to the millimetre
OVER = 4
PER = 30
NAME = re.compile(r"[A-Z]\d*")


def letters():
    out = {}
    for line in open(os.path.join(ASSETS, "letters.txt"), encoding="utf8"):
        c, wide, shapes = line.rstrip("\n").split("|")
        out[c] = (int(wide), [[tuple(map(float, p.split())) for p in s.split(",")] for s in shapes.split(";") if s])
    return out


LETTERS = letters()


def figures():
    out, now = {}, None
    for line in open(os.path.join(ASSETS, "figures.txt"), encoding="utf8"):
        kind, rest = line.rstrip("\n").split(" ", 1)
        if kind == "=" and " " not in rest:
            now = out[rest] = {"P": {}, "L": [], "O": [], "W": []}
        elif kind == "P":
            n, x, y, dx, dy = rest.split()
            now["P"][n] = (float(x), float(y), None if dx == "-" else (float(dx), float(dy)))
        elif kind == "L":
            now["L"].append(rest.split())
        elif kind == "O":
            called, *n, style = rest.split()
            now["O"].append((called.split(","), *map(float, n), style))
        elif kind == "W":
            x, y, text = rest.split(" ", 2)
            now["W"].append((float(x), float(y), text))
    return out


def draw(fig, marks=()):
    pts = [p[:2] for n, p in fig["P"].items()]
    for _, cx, cy, r, start, sweep, style in fig["O"]:
        turns = max(2, int(sweep / 5))
        for k in range(turns + 1):
            a = math.radians(start + sweep * k / turns)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    pts += [w[:2] for w in fig["W"]]
    x0, x1 = min(p[0] for p in pts), max(p[0] for p in pts)
    y0, y1 = min(p[1] for p in pts), max(p[1] for p in pts)
    scale = min((WIDE - 2 * EDGE) / (x1 - x0), (TALL - 2 * EDGE) / (y1 - y0))
    ox = (WIDE - (x1 - x0) * scale) / 2
    oy = (TALL - (y1 - y0) * scale) / 2
    u = DOT * OVER
    size = (int(WIDE * u), int(TALL * u))
    img = Image.new("L", size, 255)
    d = ImageDraw.Draw(img)

    def at(x, y):
        return ((ox + (x - x0) * scale) * u, size[1] - (oy + (y - y0) * scale) * u)

    def named(n):
        return at(*fig["P"][n][:2])

    def line(a, b, wide, dash=False, ink=0):
        w = max(1, round(wide * u))
        long = math.hypot(b[0] - a[0], b[1] - a[1])
        if dash:
            on, step = 1.5 * u, 2.5 * u
            k = 0.0
            while k < long:
                e = min(long, k + on)
                p = [(a[0] + (b[0] - a[0]) * t / long, a[1] + (b[1] - a[1]) * t / long) for t in (k, e)]
                d.line(p, ink, w)
                k += step
        else:
            d.line([a, b], ink, w)

    def arc(cx, cy, r, start, sweep, wide, dash=False, ink=0):
        turns = max(8, int(sweep / 1.5))
        ring = []
        for k in range(turns + 1):
            a = math.radians(start + sweep * k / turns)
            ring.append(at(cx + r * math.cos(a), cy + r * math.sin(a)))
        if dash:
            unit = r * scale * math.radians(sweep / turns)
            gone = 0.0
            for a, b in zip(ring, ring[1:]):
                if gone % 2.5 < 1.5:
                    d.line([a, b], ink, max(1, round(wide * u)))
                gone += unit
        else:
            d.line(ring, ink, max(1, round(wide * u)), joint="curve")

    # Surfaces first, so that every line stands on them.
    shade = Image.new("L", size, 255)
    for m in marks:
        kind, name = m.split(":")
        if kind in "TP":
            one = Image.new("L", size, 255)
            ImageDraw.Draw(one).polygon([named(n) for n in NAME.findall(name)], 218)
            shade = ImageChops.multiply(shade, one)
    shade = shade.point(lambda v: max(v, 190))
    img = ImageChops.multiply(img, shade)
    d = ImageDraw.Draw(img)
    for m in marks:
        kind, name = m.split(":")
        if kind == "A":
            a, v, b = [fig["P"][n][:2] for n in NAME.findall(name)]
            ha = math.degrees(math.atan2(a[1] - v[1], a[0] - v[0]))
            hb = math.degrees(math.atan2(b[1] - v[1], b[0] - v[0]))
            sweep = (hb - ha) % 360
            if sweep > 180:
                ha, sweep = hb, 360 - sweep
            legs = [math.hypot(q[0] - v[0], q[1] - v[1]) * scale for q in (a, b)]
            r = min(6.0, 0.5 * min(legs)) / scale
            if abs(sweep - 90) < 0.01:
                r *= 0.6
                c1 = (v[0] + r * math.cos(math.radians(ha)), v[1] + r * math.sin(math.radians(ha)))
                c2 = (v[0] + r * math.cos(math.radians(ha + 90)), v[1] + r * math.sin(math.radians(ha + 90)))
                c = (c1[0] + c2[0] - v[0], c1[1] + c2[1] - v[1])
                d.polygon([at(*v), at(*c1), at(*c), at(*c2)], 172)
                line(at(*c1), at(*c), 0.3)
                line(at(*c), at(*c2), 0.3)
            else:
                ring = [at(*v)]
                for k in range(25):
                    t = math.radians(ha + sweep * k / 24)
                    ring.append(at(v[0] + r * math.cos(t), v[1] + r * math.sin(t)))
                d.polygon(ring, 172)
                arc(v[0], v[1], r, ha, sweep, 0.3)
    for a, b, style in fig["L"]:
        line(named(a), named(b), 0.25 if style == "s" else 0.2, style == "d")
    for called, cx, cy, r, start, sweep, style in fig["O"]:
        if style != "n":
            arc(cx, cy, r, start, sweep, 0.25 if style == "s" else 0.2, style == "d")
    for m in marks:
        kind, name = m.split(":")
        if kind == "L":
            a, b = NAME.findall(name)
            line(named(a), named(b), 0.6)
        elif kind == "O":
            for called, cx, cy, r, start, sweep, style in fig["O"]:
                if name in called:
                    arc(cx, cy, r, start, sweep, 0.55)
                    break
    for n, p in fig["P"].items():
        if p[2] is not None:
            x, y = at(*p[:2])
            r = (0.75 if f"p:{n}" in marks else 0.42) * u
            d.ellipse([x - r, y - r, x + r, y + r], 0)

    def write(text, x, y, em):
        total = sum(LETTERS[c][0] if c != " " else 280 for c in text) * em / 1000
        pen = x - total / 2
        base = y - em * 0.35
        for c in text:
            if c == " ":
                pen += 0.28 * em
                continue
            wide, shapes = LETTERS[c]
            # The letter is made on a small sheet of its own, then laid down.
            left, top = round(pen * u), round(size[1] - (base + em) * u)
            room = (round(em * 1.3 * u), round(em * 1.5 * u))
            glyph = Image.new("1", room, 0)
            for s in shapes:
                one = Image.new("1", room, 0)
                spots = [(px * em / 1000 * u, (em - py * em / 1000) * u) for px, py in s]
                ImageDraw.Draw(one).polygon(spots, 1)
                glyph = ImageChops.logical_xor(glyph, one)
            halo = round(0.35 * u)
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1), (0.7, 0.7), (0.7, -0.7), (-0.7, 0.7), (-0.7, -0.7)):
                img.paste(255, (left + round(dx * halo), top + round(dy * halo)), glyph)
            img.paste(0, (left, top), glyph)
            pen += wide * em / 1000

    for n, p in fig["P"].items():
        if p[2] is not None:
            write(n[0], ox + (p[0] - x0) * scale + p[2][0], oy + (p[1] - y0) * scale + p[2][1], 4.2)
    for x, y, text in fig["W"]:
        write(text, ox + (x - x0) * scale, oy + (y - y0) * scale, 4.2 if len(text) == 1 else 3.6)
    return img.resize((size[0] // OVER, size[1] // OVER), Image.LANCZOS)


def sheet(tiles, across, path):
    w, h = tiles[0][1].size
    down = math.ceil(len(tiles) / across)
    out = Image.new("L", (across * (w + 8), down * (h + 22)), 235)
    d = ImageDraw.Draw(out)
    for k, (name, tile) in enumerate(tiles):
        x, y = k % across * (w + 8), k // across * (h + 22)
        out.paste(tile, (x + 4, y + 18))
        d.text((x + 8, y + 4), name, 0)
    out.save(path)


def main():
    out, *keys = sys.argv[1:]
    figs = figures()
    if keys and keys[0] == "--steps":
        want = keys[1:]
        now, tiles = None, []
        for line in open(os.path.join(ASSETS, "elements.txt"), encoding="utf8"):
            bits = line.rstrip("\n").split("\t")
            if bits[0].startswith("= "):
                now, step = bits[0][2:], 0
            elif now in want and len(bits) == 4 and bits[0] in "PSD":
                step += 1
                tiles.append((f"{now} step {step} {bits[2][:80]}", draw(figs[bits[1]], bits[2].split())))
    else:
        tiles = [(k, draw(figs[k])) for k in keys or figs]
    for k in range(0, len(tiles), PER):
        sheet(tiles[k : k + PER], 5, os.path.join(out, f"sheet{k // PER:02d}.png"))
    print(math.ceil(len(tiles) / PER), "sheets")


if __name__ == "__main__":
    main()
