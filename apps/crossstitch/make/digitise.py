#!/usr/bin/env python3
"""Reads the sample chart off the page it was printed on.

The chart is figure 288, "Pattern for borders or groundings", in Encyclopedia
of Needlework by Therese de Dillmont (1886), Project Gutenberg ebook 20776:

    https://www.gutenberg.org/cache/epub/20776/images/full_297.jpg

Every square of the printed chart carries one of eight signs. This finds the
72 by 40 lattice, compares each square with one known square of each sign, and
writes the chart as an OXS file. The key under the figure gives the thread for
seven of the signs. The eighth, upright lines, is in the drawing and not in
the key, so the chart says so instead of choosing a thread for it.

Usage: digitise.py full_297.jpg ../data/dillmont-288.oxs [check.png]
Needs Pillow and numpy.
"""

import sys
from xml.sax.saxutils import quoteattr

import numpy as np
from PIL import Image

COLUMNS, ROWS = 72, 40
# Corners of the lattice in the 1500 by 838 scan: top left, top right, bottom
# left, bottom right. The page was scanned a little askew.
CORNERS = ((18.0, 12.5), (1487.0, 12.0), (18.0, 826.0), (1487.0, 825.0))
SIDE = 18
SLACK = 5

# sign: (a square that carries it, number and name as the book prints them,
# a screen colour chosen by eye from the name, since the book prints none).
SIGNS = {
    "diamond": ((42, 19), "346", "Rouge-Cardinal", "A52A2A"),
    "cross": ((27, 9), "449", "Rouge-Cornouille", "8C4A4A"),
    "dot": ((5, 8), "311", "Bleu-Indigo", "1C2F4F"),
    "blank": ((5, 2), "322", "Bleu-Indigo", "5A7CA5"),
    "point": ((53, 9), "414", "Gris-Cendre", "8C8C8C"),
    "lattice": ((2, 10), "585", "Bronze doré", "8A6D2F"),
    "star": ((5, 0), "470", "Vert-Mousse", "6B7F3A"),
    "lines": ((16, 19), "", "Not in the book's key", "C9B48C"),
}


def corner(column, row):
    """Top left of a square, between the four measured corners."""
    (ax, ay), (bx, by), (cx, cy), (dx, dy) = CORNERS
    u, v = column / COLUMNS, row / ROWS
    x = (1 - v) * ((1 - u) * ax + u * bx) + v * ((1 - u) * cx + u * dx)
    y = (1 - v) * ((1 - u) * ay + u * by) + v * ((1 - u) * cy + u * dy)
    return x, y


def patch(page, column, row, across=0, down=0):
    x, y = corner(column, row)
    x, y = int(round(x)) + 1 + across, int(round(y)) + 1 + down
    cut = page[max(0, y):y + SIDE, max(0, x):x + SIDE]
    if cut.shape != (SIDE, SIDE):
        return None
    return cut


def closest(page, column, row, pattern):
    """The least difference from a sign, and the square as cut where it fell.

    The page was drawn by hand and has stretched, so a square may lie a few
    pixels from where the lattice puts it.
    """
    best, kept = 1e9, None
    for down in range(-SLACK, SLACK + 1):
        for across in range(-SLACK, SLACK + 1):
            cut = patch(page, column, row, across, down)
            if cut is not None:
                cost = float(np.mean((cut - pattern) ** 2))
                if cost < best:
                    best, kept = cost, cut
    return best, kept


def main():
    page = np.asarray(Image.open(sys.argv[1]).convert("L"), dtype=float)
    page = np.where(page < 128, 0.0, 255.0)
    names = list(SIGNS)
    patterns = [patch(page, *SIGNS[name][0]) for name in names]
    chart = np.zeros((ROWS, COLUMNS), dtype=int)
    margin = []
    for row in range(ROWS):
        for column in range(COLUMNS):
            found = [closest(page, column, row, pattern) for pattern in patterns]
            costs = [cost for cost, _ in found]
            # An empty square and one with a small point differ by a dozen
            # pixels, fewer than an uneven outline does, so those two are told
            # apart by the ink in the middle and nothing else.
            if names[int(np.argmin(costs))] in ("blank", "point"):
                square = found[names.index("blank")][1]
                pointed = (square[6:12, 6:12] == 0).sum() >= 4
                kept = "point" if pointed else "blank"
                costs = [cost if name == kept else cost + 1e6
                         for name, cost in zip(names, costs)]
            order = np.argsort(costs)
            chart[row, column] = order[0] + 1
            margin.append((costs[order[0]] / max(costs[order[1]], 1), column, row,
                           names[order[0]], names[order[1]]))
    # The point of this one square did not print. Every other square in its row
    # and the row above belongs to a repeat of four that puts a point here.
    chart[7, 30] = names.index("point") + 1
    margin.sort(reverse=True)
    print("least certain squares:")
    for ratio, column, row, first, second in margin[:12]:
        print(f"  column {column + 1} row {row + 1}: {first} over {second} ({ratio:.2f})")
    for index, name in enumerate(names):
        print(f"{name}: {(chart == index + 1).sum()} stitches")

    lines = ['<?xml version="1.0" encoding="UTF-8"?>', "<chart>",
             f'<properties oxsversion="1.0" chartheight="{ROWS}" chartwidth="{COLUMNS}" '
             'charttitle="Border from an oriental carpet" author="Thérèse de Dillmont" '
             'copyright="Public domain" instructions="Figure 288 of Encyclopedia of '
             'Needlework, 1886. Thread numbers as printed in the book." '
             f'stitchesperinch="14" palettecount="{len(names)}"/>', "<palette>",
             '<palette_item index="0" number="cloth" name="cloth" color="FFFFFF"/>']
    for index, name in enumerate(names):
        _, number, thread, colour = SIGNS[name]
        lines.append(f'<palette_item index="{index + 1}" '
                     f'number={quoteattr(("DMC " + number) if number else "")} '
                     f'name={quoteattr(thread)} color="{colour}"/>')
    lines += ["</palette>", "<fullstitches>"]
    for row in range(ROWS):
        lines.append("".join(f'<stitch x="{column}" y="{row}" palindex="{chart[row, column]}"/>'
                             for column in range(COLUMNS)))
    lines += ["</fullstitches>", "<backstitches/>", "</chart>", ""]
    with open(sys.argv[2], "w", encoding="utf-8") as out:
        out.write("\n".join(lines))

    if len(sys.argv) > 3:
        redrawn = np.full((ROWS * 20, COLUMNS * 20), 255.0)
        for row in range(ROWS):
            for column in range(COLUMNS):
                y, x = row * 20 + 1, column * 20 + 1
                redrawn[y:y + SIDE, x:x + SIDE] = patterns[chart[row, column] - 1]
        Image.fromarray(redrawn.astype("uint8")).save(sys.argv[3])


if __name__ == "__main__":
    main()
