"""Writes assets/layouts.txt: the six layouts, worked out in half tiles.

Each layer is a list of rows. `o` is the top left corner of a tile, which
covers that place and the next, on that row and the one below. A tile can so
rest half over its neighbours, as it can on a table.
"""
import pathlib

COLUMNS, ROWS = 18, 14  # nine tiles across and seven down


def block(z, x0, y0, wide, high):
    return {(x0 + 2 * i, y0 + 2 * j, z) for i in range(wide) for j in range(high)}


def ring(z, x0, y0, wide, high):
    return block(z, x0, y0, wide, high) - block(z, x0 + 2, y0 + 2, wide - 2, high - 2)


def diamond(z, widths, y0):
    out = set()
    for row, wide in enumerate(widths):
        out |= block(z, 9 - wide, y0 + 2 * row, wide, 1)
    return out


LAYOUTS = [
    ("diamond", "Diamond",
     diamond(0, [3, 5, 7, 9, 7, 5, 3], 0) | diamond(1, [1, 3, 5, 7, 5, 3, 1], 0)
     | diamond(2, [1, 3, 5, 3, 1], 2) | diamond(3, [1, 3, 1], 4)),
    ("courtyard", "Courtyard",
     (block(0, 0, 0, 9, 7) - ring(0, 4, 4, 5, 3)) | ring(1, 0, 0, 9, 7) | block(1, 6, 6, 3, 1)
     | block(2, 0, 0, 2, 1) | block(2, 14, 0, 2, 1) | block(2, 0, 12, 2, 1) | block(2, 14, 12, 2, 1)
     | block(2, 7, 6, 2, 1) | block(3, 8, 6, 1, 1) | block(2, 8, 0, 1, 1)),
    ("crossing", "Crossing",
     block(0, 6, 0, 3, 7) | block(0, 0, 4, 9, 3) | block(1, 6, 0, 3, 7) | block(1, 2, 4, 7, 3)
     | block(2, 7, 2, 2, 5) | block(2, 3, 6, 2, 1) | block(2, 11, 6, 2, 1) | block(3, 8, 4, 1, 3) | block(4, 8, 6, 1, 1)),
    ("terrace", "Terrace",
     block(0, 0, 0, 9, 7) | block(1, 2, 2, 7, 5) | block(2, 4, 4, 5, 3) | block(3, 6, 5, 3, 2)
     | block(4, 8, 6, 1, 1)),
    ("two-hills", "Two hills",
     block(0, 0, 0, 4, 7) | block(0, 10, 0, 4, 7) | block(0, 8, 6, 1, 1)
     | block(1, 1, 1, 3, 6) | block(1, 11, 1, 3, 6) | block(1, 8, 6, 1, 1)
     | block(2, 2, 2, 2, 5) | block(2, 12, 2, 2, 5) | block(3, 3, 4, 1, 3) | block(3, 13, 4, 1, 3)),
    ("steps", "Steps",
     block(0, 0, 0, 9, 7) | block(1, 0, 0, 7, 5) | block(2, 0, 0, 5, 4) | block(3, 0, 0, 3, 3)
     | block(4, 0, 0, 2, 2) | block(5, 0, 0, 1, 1)),
]


def main():
    lines = ["# Made by tools/layouts.py. `o` is the top left corner of a tile, in half tiles.", ""]
    for key, name, tiles in LAYOUTS:
        lines.append(f"[{key}] {name}")
        for z in range(max(t[2] for t in tiles) + 1):
            lines.append(f"layer {z}")
            rows = ["".join("o" if (x, y, z) in tiles else "." for x in range(COLUMNS)) for y in range(ROWS)]
            lines += [r for r in rows]
        lines.append("")
    path = pathlib.Path(__file__).resolve().parent.parent / "assets" / "layouts.txt"
    path.write_text("\n".join(lines))
    for key, name, tiles in LAYOUTS:
        for x, y, z in tiles:
            assert 0 <= x <= COLUMNS - 2 and 0 <= y <= ROWS - 2, (key, x, y, z)
            same = [(a, b) for a, b, c in tiles if c == z and (a, b) != (x, y) and abs(a - x) < 2 and abs(b - y) < 2]
            assert not same, (key, x, y, z, same)
            if z:
                under = {(x + i, y + j) for i in (0, 1) for j in (0, 1)}
                held = {(a + i, b + j) for a, b, c in tiles if c == z - 1 for i in (0, 1) for j in (0, 1)}
                assert under & held, (key, "nothing under", x, y, z)
        free = sum(is_free(t, tiles) for t in tiles)
        print(f"{name}: {len(tiles)} tiles, {free} free at the start")
        assert len(tiles) % 2 == 0 and len(tiles) <= 136, (key, len(tiles))


def is_free(tile, tiles):
    x, y, z = tile
    if any(c == z + 1 and abs(a - x) < 2 and abs(b - y) < 2 for a, b, c in tiles):
        return False
    left = any(c == z and a == x - 2 and abs(b - y) < 2 for a, b, c in tiles)
    right = any(c == z and a == x + 2 and abs(b - y) < 2 for a, b, c in tiles)
    return not (left and right)


if __name__ == "__main__":
    main()
