"""Reads the printed chess diagrams of Chess Fundamentals from their scans.

    python3 make/diagrams.py IMAGE_FOLDER known.txt diagrams.txt

`known.txt` holds "number position" for diagrams whose position is already
certain, because they fall inside a complete game. Each square of an unknown
diagram is compared with the squares of the known ones of the same colour.
Leaving each known diagram out in turn, 2 squares in 3392 were read wrongly.
Needs Pillow and numpy, so it is not run with -I.
"""

import re
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

COLOUR = np.array([(i // 8 + i % 8) % 2 for i in range(64)])


def frame(a):
    h,w=a.shape; out=[]
    for ax,n in ((1,h),(0,w)):
        m=(a < 120).mean(axis=ax)
        # The thick frame is a dark line on each side, about 581 apart.
        best=None
        for lo in range(8,int(n*.12)):
            for d in range(574,592):
                if lo+d<n:
                    s=m[lo-2:lo+1].sum()+m[lo+d:lo+d+3].sum() - 0.8*(m[lo+1:lo+4].sum()+m[lo+d-3:lo+d].sum())
                    if best is None or s>best[0]: best=(s,lo,lo+d)
        out.append(best)
    return out


def squares(path):
    """The 64 squares of a scan, as small pictures of the same size."""
    picture = Image.open(path).convert("L")
    (_, top, bottom), (_, left, right) = frame(np.asarray(picture).astype(float))
    soft = picture.filter(ImageFilter.GaussianBlur(2.2))
    top, bottom, left, right = top + 9, bottom - 8, left + 9, right - 8
    high, wide = (bottom - top) / 8, (right - left) / 8
    out = []
    for index in range(64):
        y, x = top + index // 8 * high, left + index % 8 * wide
        box = (x + wide * 0.06, y + high * 0.06, x + wide * 0.94, y + high * 0.94)
        out.append(np.asarray(soft.resize((30, 30), Image.BILINEAR, box=box)).astype(float))
    return np.array(out)


def small(cells, down=0, across=0):
    moved = np.roll(np.roll(cells, down, -2), across, -1)[..., 3:27, 3:27]
    return moved.reshape(*moved.shape[:-2], 12, 2, 12, 2).mean(axis=(-3, -1)).reshape(-1, 144).astype("float32")


def spread(placement):
    return "".join("." * int(c) if c.isdigit() else c for c in placement if c != "/")


def gather(men):
    rows = "/".join(men[i : i + 8] for i in range(0, 64, 8))
    return re.sub(r"\.+", lambda m: str(len(m.group())), rows)


def main():
    folder = Path(sys.argv[1])
    known = dict(line.split() for line in Path(sys.argv[2]).read_text().splitlines() if line)
    count = len(list(folder.glob("Fig*.jpg")))
    pictures = {n: squares(folder / f"Fig{n}.jpg") for n in range(1, count + 1)}
    lines = []
    taught = {}
    for colour in (0, 1):
        shapes, names = [], []
        for n, placement in known.items():
            men = [m for m, c in zip(spread(placement), COLOUR) if c == colour]
            for down in (-2, 0, 2):
                for across in (-2, 0, 2):
                    shapes.append(small(pictures[int(n)][COLOUR == colour], down, across))
                    names += men
        taught[colour] = np.concatenate(shapes), np.array(names)
    for n, cells in pictures.items():
        men = [""] * 64
        for colour in (0, 1):
            shapes, names = taught[colour]
            asked = small(cells[COLOUR == colour])
            far = (asked**2).sum(1)[:, None] + (shapes**2).sum(1)[None] - 2 * asked @ shapes.T
            kinds = np.unique(names)
            close = np.stack([np.partition(far[:, names == k], 3, axis=1)[:, :4].mean(1) for k in kinds], 1)
            for where, best in zip(np.where(COLOUR == colour)[0], close.argmin(1)):
                men[where] = str(kinds[best])
        lines.append(f"{n} {gather(''.join(men))}")
    Path(sys.argv[3]).write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
