#!/usr/bin/env python3
"""Writes the shelf that drive-sent.kobo starts from.

It is what `kobo send` would leave: a list, one chart with every kind of
stitch in it, and one file that is not a chart. The chart is a plain heart
worked out here, not anybody's pattern.

Usage: fixtures.py   (writes ../fixtures/sent)
"""

import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
SHELF = HERE.parent / "fixtures" / "sent" / "cobalt-sim-data" / "crossstitch"
WIDTH, HEIGHT = 44, 40


def inside(column, row):
    x = (column - (WIDTH - 1) / 2) / 13
    y = -(row - 21) / 12
    return (x * x + y * y - 1) ** 3 - x * x * y ** 3 <= 0


def chart():
    lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        "<chart>",
        f'<properties oxsversion="1.0" chartwidth="{WIDTH}" chartheight="{HEIGHT}" '
        'charttitle="Heart with a border" author="Cobalt" copyright="" '
        'instructions="Two strands for the crosses and one for the outline." stitchesperinch="16"/>',
        "<palette>",
        '<palette_item index="0" number="cloth" name="cloth" color="FFFFFF"/>',
        '<palette_item index="1" number="" name="Red" color="B81E32" strands="2"/>',
        '<palette_item index="2" number="" name="Pale pink" color="F0B4BE" strands="2"/>',
        '<palette_item index="3" number="" name="Dark green" color="1E4628" strands="2"/>',
        '<palette_item index="4" number="" name="Black" color="101010" strands="1"/>',
        "</palette>",
        "<fullstitches>",
    ]
    parts = []
    for row in range(HEIGHT):
        for column in range(WIDTH):
            edge = min(column, row, WIDTH - 1 - column, HEIGHT - 1 - row)
            thread = 0
            if edge == 1 or (edge == 3 and (column + row) % 2 == 0):
                thread = 3
            elif inside(column, row):
                thread = 2 if 13 <= column <= 16 and 11 <= row <= 14 else 1
                if not inside(column - 1, row) and not inside(column, row + 1):
                    parts.append((column, row, 0, 1, 2))
                    thread = 0
                elif not inside(column + 1, row) and not inside(column, row + 1):
                    parts.append((column, row, 1, 0, 1))
                    thread = 0
            if thread:
                marked = ' marked="true"' if row == 1 and column < 24 else ""
                lines.append(f'<stitch x="{column}" y="{row}" palindex="{thread}"{marked}/>')
    lines += ["</fullstitches>", "<partstitches>"]
    lines += [
        f'<partstitch x="{x}" y="{y}" palindex1="{a}" palindex2="{b}" direction="{d}"/>'
        for x, y, a, b, d in parts
    ]
    lines += ["</partstitches>", "<backstitches>"]
    for row in range(HEIGHT):
        for column in range(WIDTH):
            here = inside(column, row)
            if here != inside(column + 1, row):
                lines.append(f'<backstitch x1="{column + 1}" y1="{row}" x2="{column + 1}" '
                             f'y2="{row + 1}" palindex="4"/>')
            if here != inside(column, row + 1):
                lines.append(f'<backstitch x1="{column}" y1="{row + 1}" x2="{column + 1}" '
                             f'y2="{row + 1}" palindex="4"/>')
    lines += ["</backstitches>", "<ornaments_inc_knots_and_beads>",
              '<object x1="22" y1="30.5" palindex="4" objecttype="knot"/>',
              "</ornaments_inc_knots_and_beads>", "</chart>", ""]
    return "\n".join(lines).encode()


def main():
    SHELF.mkdir(parents=True, exist_ok=True)
    listed = []
    for title, data in (("heart", chart()), ("Shopping list", b"eggs, milk, thread\n")):
        digest = hashlib.sha256(data).hexdigest()
        name = f"sent-{digest[:16]}.oxs"
        (SHELF / name).write_bytes(data)
        listed.append({"file": name, "title": title, "kind": "oxs",
                       "bytes": str(len(data)), "sha256": digest})
    listing = {"format": "app-inbox", "version": "1", "files": listed}
    (SHELF / "inbox.v1").write_text(json.dumps(listing))


if __name__ == "__main__":
    main()
