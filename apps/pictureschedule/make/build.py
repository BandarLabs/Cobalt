#!/usr/bin/env python3
"""Turns the chosen Mulberry symbols into the grey pictures the app bundles.

    git clone --depth 1 https://github.com/mulberrysymbols/mulberry-symbols
    python3 -I build.py mulberry-symbols/EN

Needs rsvg-convert, Pillow and NumPy. Writes ../data/symbols.bin, which is
one small PNG after another, and ../data/symbols.tsv, which says what each is
called and where it lies.

Every symbol is cut to its drawing, sized to the room the page gives it on a
six inch panel, and brought down to the sixteen greys that panel has. Nothing
is redrawn.
"""

import io
import re
import struct
import subprocess
import sys
import zlib
from pathlib import Path

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
OUT = HERE.parent / "data"
WIDE, HIGH = 800, 640


def chosen():
    group = None
    for line in (HERE / "symbols.txt").read_text(encoding="utf-8").splitlines():
        if line.startswith("# ") and "\t" not in line:
            group = line[2:]
        elif line.strip():
            name, word = line.split("\t")
            yield group, name, word


def key(name):
    """The name the app saves: letters, figures and single underscores."""
    name = name.replace("_,_to", "").replace("_,_go_to_the", "")
    return re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")


def drawn(path):
    image = subprocess.run(
        ["rsvg-convert", "-a", "-w", "1200", "-h", "1200", "--background-color=white", path],
        capture_output=True,
        check=True,
    ).stdout
    grey = Image.open(io.BytesIO(image)).convert("L")
    ink = np.array(grey) < 250
    down, across = np.flatnonzero(ink.any(1)), np.flatnonzero(ink.any(0))
    grey = grey.crop((across[0], down[0], across[-1] + 1, down[-1] + 1))
    share = min(WIDE / grey.width, HIGH / grey.height)
    size = (max(1, round(grey.width * share)), max(1, round(grey.height * share)))
    return np.round(np.array(grey.resize(size, Image.LANCZOS)) / 17).astype(np.uint8)


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))


def png(levels):
    """A grey PNG of four bits a dot, half of what Pillow would write."""
    high, wide = levels.shape
    if wide % 2:
        levels = np.pad(levels, ((0, 0), (0, 1)), constant_values=15)
    rows = (levels[:, ::2] << 4 | levels[:, 1::2]).astype(np.uint8)
    above = np.vstack([np.zeros((1, rows.shape[1]), np.uint8), rows[:-1]])
    plain = np.hstack([np.zeros((high, 1), np.uint8), rows]).tobytes()
    # Subtracting the row above leaves nothing where a line runs straight down.
    lifted = np.hstack([np.full((high, 1), 2, np.uint8), rows - above]).tobytes()
    body = min((zlib.compress(raw, 9) for raw in (plain, lifted)), key=len)
    head = struct.pack(">IIBBBBB", wide, high, 4, 0, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", body) + chunk(b"IEND", b"")
    )


def main(source):
    OUT.mkdir(exist_ok=True)
    pack, table, seen = bytearray(), [], set()
    for group, name, word in chosen():
        path = Path(source) / f"{name}.svg"
        picture = png(drawn(path))
        assert key(name) not in seen, name
        seen.add(key(name))
        table.append((key(name), word, group, len(pack), len(picture)))
        pack += picture
    (OUT / "symbols.bin").write_bytes(pack)
    lines = ("\t".join(str(cell) for cell in row) + "\n" for row in table)
    (OUT / "symbols.tsv").write_text("".join(lines), encoding="utf-8")
    print(len(table), "symbols,", len(pack), "bytes")


main(sys.argv[1])
