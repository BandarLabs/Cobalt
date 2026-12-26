"""Makes assets/courts.* and assets/tiles.* from the drawings they come from.

    python3 tools/art.py COURTS TILES

COURTS is a folder with the twelve court cards of the English pattern drawn by
Dmitry Fomin, as `king_of_spades.svg` and so on. They are on Wikimedia Commons
as "English pattern king of spades.svg" and so on, under CC0 1.0.

TILES is the `Regular` folder of the riichi-mahjong-tiles set by FluffyStuff,
under CC0 1.0. The set used is commit 26e127ba2117f45cdce5ea0225748cc0cfad3169.

The colours become greys that still tell the parts of a costume apart. Lines
are made heavier, because a card here is about eleven millimetres wide and a
line as thin as the drawing's own would come out grey. The red suits are
printed lighter all over than the black ones, so a red king is known from a
black one before its corner is read.

Each picture is stored as a PNG of sixteen greys, one after another in a .bin,
with a .txt that gives the name, width, height, first byte and length. A court
is the same either way up, so only its upper half is kept.

Needs NumPy, Pillow and rsvg-convert.
"""
import io, pathlib, re, subprocess, sys
import numpy as np
from PIL import Image

ASSETS = pathlib.Path(__file__).resolve().parent.parent / "assets"
SCALE = 2
# The frame the figure stands in, in the units of the drawing.
FRAME = (30, 30, 330, 510)
HEAVIER = 1.6

BLACK_SUIT = {"ffff55": "e8e8e8", "ff5555": "a8a8a8", "ff5556": "a8a8a8", "5555aa": "505050", "000000": "000000"}
RED_SUIT = {"ffff55": "eeeeee", "ff5555": "b8b8b8", "ff5556": "b8b8b8", "5555aa": "7c7c7c", "000000": "4a4a4a"}
# Some shapes of the drawings are a shade off the four colours they are in.
CLOSE = {"000004": "000000", "ff5455": "ff5555", "ffff57": "ffff55", "ffff58": "ffff55"}
TILE_RED = {"b93c3c", "a53c3c", "822600", "ff5c00"}


def drawn(svg, width):
    out = subprocess.run(["rsvg-convert", "-w", str(width), "-b", "white"],
                         input=svg.encode(), capture_output=True, check=True).stdout
    return np.array(Image.open(io.BytesIO(out)).convert("L"))


def court(path, red):
    tones, line = (RED_SUIT, "222222") if red else (BLACK_SUIT, "000000")

    def style(match):
        text = match.group(1)
        stroke = re.search(r"stroke:#([0-9a-f]{6})", text)
        if stroke:
            outline = stroke.group(1) == "5555aa"
            by = HEAVIER if outline else 1 + (HEAVIER - 1) * 0.3
            text = text.replace(stroke.group(0), "stroke:#" + (line if outline else tones.get(stroke.group(1), stroke.group(1))))
            text = re.sub(r"stroke-width:([0-9.]+)(px)?", lambda m: f"stroke-width:{float(m.group(1)) * by:.3f}", text)
        if "fill:" not in text:
            text = "fill:#000000;" + text
        text = re.sub(r"fill:#([0-9a-f]{6})", lambda m: "fill:#" + tones.get(m.group(1), m.group(1)), text)
        return f'style="{text}"'

    svg = re.sub(r"#([0-9a-f]{6})", lambda m: "#" + CLOSE.get(m.group(1), m.group(1)), path.read_text())
    svg = re.sub(r'style="([^"]*)"', style, svg)
    # A shape that names no colour is black, which a red suit has none of.
    svg = re.sub(r"<(path|rect|circle|ellipse)\b(?![^>]*style=)", rf'<\1 style="fill:#{tones["000000"]}"', svg)
    grey = drawn(svg, 360 * SCALE)
    # The corners have marks of their own, which the app draws instead. White
    # surrounds them, so clearing from a point inside one takes all of it.
    for x, y in ((90, 90), (30, 55), (30, 103)):
        for dx in range(-14, 15, 2):
            for dy in range(-22, 23, 2):
                clear(grey, (y + dy) * SCALE, (x + dx) * SCALE)
    left, top, right, foot = (edge * SCALE for edge in FRAME)
    grey = grey[top:(top + foot) // 2, left:right].copy()
    # The frame's own line goes, where nothing of the figure touches it.
    edge = 3 * SCALE
    for y in range(grey.shape[0]):
        for near, inner in ((slice(0, edge), edge), (slice(-edge, None), -edge - 1)):
            if grey[y, inner] > 250:
                grey[y, near] = 255
    for x in range(grey.shape[1]):
        if grey[edge, x] > 250:
            grey[:edge, x] = 255
    return grey


def clear(grey, y, x):
    todo = [(y, x)]
    while todo:
        y, x = todo.pop()
        if grey[y, x] > 235:
            continue
        grey[y, x] = 255
        todo += [(y + 1, x), (y - 1, x), (y, x + 1), (y, x - 1)]


def tile(path):
    def tone(match):
        colour = match.group(1)
        if colour == "ffffff":
            return "#ffffff"
        return "#707070" if colour in TILE_RED else "#000000"

    return drawn(re.sub(r"#([0-9a-f]{6})", tone, path.read_text()), 300)


def packed(grey):
    levels = Image.fromarray(np.round(grey / 17).astype(np.uint8))
    out = Image.new("P", levels.size)
    out.frombytes(levels.tobytes())
    out.putpalette([level * 17 for level in range(16) for _ in range(3)])
    data = io.BytesIO()
    out.save(data, "PNG", bits=4, optimize=True)
    return data.getvalue()


def write(name, pictures):
    data, index = b"", ""
    for title, grey in pictures:
        png = packed(grey)
        index += f"{title} {grey.shape[1]} {grey.shape[0]} {len(data)} {len(png)}\n"
        data += png
    (ASSETS / f"{name}.bin").write_bytes(data)
    (ASSETS / f"{name}.txt").write_text(index)
    print(name, len(pictures), len(data))


if __name__ == "__main__":
    courts, tiles = map(pathlib.Path, sys.argv[1:3])
    write("courts", [(f"{rank}-{suit}", court(courts / f"{rank}_of_{suit}.svg", suit in ("hearts", "diamonds")))
                     for rank in ("jack", "queen", "king") for suit in ("clubs", "diamonds", "hearts", "spades")])
    names = [f"{suit}{n}" for suit in ("Man", "Pin", "Sou") for n in range(1, 10)] + ["Ton", "Nan", "Shaa", "Pei", "Chun", "Hatsu"]
    write("tiles", [(str(at), tile(tiles / f"{name}.svg")) for at, name in enumerate(names)])
