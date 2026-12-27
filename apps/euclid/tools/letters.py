"""The outlines of the letters that stand on the figures.

    python3 -I letters.py Literata-Italic.ttf > ../assets/letters.txt

A figure is a picture, so its letters have to be drawn into it. They are the
capitals of Literata Italic, and what "Fig. 1" needs besides, the same face the step's text is set in, taken
from crates/kobo-text/fonts (SIL Open Font License 1.1) and flattened to short
straight lines. One line of output is one letter: the letter, how far it moves
the pen, and its contours, in thousandths of the size of the type.
"""

import struct
import sys

WANTED = "ABCDEFGHIJKLMNOPQRSTUVWXYZ" + "Fig.123"[1:]


class Font:
    def __init__(self, data):
        self.d = data
        count = struct.unpack(">H", data[4:6])[0]
        self.t = {}
        for k in range(count):
            tag, _, at, size = struct.unpack(">4sLLL", data[12 + 16 * k : 28 + 16 * k])
            self.t[tag.decode()] = (at, size)
        head = self.t["head"][0]
        self.em = self.u16(head + 18)
        self.long = self.u16(head + 50)
        self.metrics = self.u16(self.t["hhea"][0] + 34)
        self.cmap = self.read_cmap()

    def u16(self, at):
        return struct.unpack(">H", self.d[at : at + 2])[0]

    def i16(self, at):
        return struct.unpack(">h", self.d[at : at + 2])[0]

    def read_cmap(self):
        base = self.t["cmap"][0]
        for k in range(self.u16(base + 2)):
            at = base + struct.unpack(">L", self.d[base + 8 + 8 * k : base + 12 + 8 * k])[0]
            if self.u16(at) == 4:
                break
        else:
            raise ValueError("no plain character map")
        n = self.u16(at + 6) // 2
        ends, starts = at + 14, at + 16 + 2 * n
        out = {}
        for k in range(n):
            end, start = self.u16(ends + 2 * k), self.u16(starts + 2 * k)
            delta, place = self.u16(starts + 2 * n + 2 * k), starts + 4 * n + 2 * k
            step = self.u16(place)
            for c in range(start, min(end, 0xFFFE) + 1):
                g = c if not step else self.u16(place + step + 2 * (c - start))
                if g or not step:
                    out[c] = (g + delta) & 0xFFFF
        return out

    def advance(self, glyph):
        return self.u16(self.t["hmtx"][0] + 4 * min(glyph, self.metrics - 1))

    def contours(self, glyph):
        loca, glyf = self.t["loca"][0], self.t["glyf"][0]
        if self.long:
            a, b = struct.unpack(">LL", self.d[loca + 4 * glyph : loca + 4 * glyph + 8])
        else:
            a, b = 2 * self.u16(loca + 2 * glyph), 2 * self.u16(loca + 2 * glyph + 2)
        if a == b:
            return []
        at = glyf + a
        count = self.i16(at)
        at += 10
        if count < 0:
            return self.compound(at)
        ends = [self.u16(at + 2 * k) for k in range(count)]
        at += 2 * count
        at += 2 + self.u16(at)
        flags = []
        while len(flags) <= ends[-1]:
            f = self.d[at]
            at += 1
            flags.append(f)
            if f & 8:
                flags += [f] * self.d[at]
                at += 1
        tracks = []
        for short, same in ((2, 16), (4, 32)):
            v, track = 0, []
            for f in flags:
                if f & short:
                    v += self.d[at] if f & same else -self.d[at]
                    at += 1
                elif not f & same:
                    v += self.i16(at)
                    at += 2
                track.append(v)
            tracks.append(track)
        out, first = [], 0
        for e in ends:
            out.append([(tracks[0][k], tracks[1][k], flags[k] & 1) for k in range(first, e + 1)])
            first = e + 1
        return out

    def compound(self, at):
        out = []
        while True:
            flags, glyph = self.u16(at), self.u16(at + 2)
            at += 4
            if flags & 1:
                dx, dy = self.i16(at), self.i16(at + 2)
                at += 4
            else:
                dx, dy = struct.unpack(">bb", self.d[at : at + 2])
                at += 2
            if flags & (8 | 64 | 128):
                raise ValueError("a scaled part, which no letter wanted here has")
            out += [[(x + dx, y + dy, on) for x, y, on in c] for c in self.contours(glyph)]
            if not flags & 32:
                return out


def flat(points, steps=5):
    """A contour of lines and quadratic curves as straight lines alone."""
    full = []
    for k, (x, y, on) in enumerate(points):
        px, py, pon = points[k - 1]
        if not on and not pon:
            full.append(((x + px) / 2, (y + py) / 2, 1))
        full.append((x, y, on))
    first = next(k for k, p in enumerate(full) if p[2])
    full = full[first:] + full[:first]
    out, k = [], 0
    while k < len(full):
        x, y, on = full[k]
        if on:
            out.append((x, y))
        else:
            ax, ay = out[-1]
            bx, by, _ = full[(k + 1) % len(full)]
            for s in range(1, steps):
                t = s / steps
                u = 1 - t
                out.append((u * u * ax + 2 * u * t * x + t * t * bx, u * u * ay + 2 * u * t * y + t * t * by))
        k += 1
    return out


def main():
    font = Font(open(sys.argv[1], "rb").read())
    for c in WANTED:
        glyph = font.cmap.get(ord(c))
        if not glyph:
            sys.exit(f"the face has no {c!r}")
        size = 1000 / font.em
        shapes = [
            ",".join(f"{round(x * size)} {round(y * size)}" for x, y in flat(contour))
            for contour in font.contours(glyph)
        ]
        print(c, round(font.advance(glyph) * size), ";".join(shapes), sep="|")


if __name__ == "__main__":
    main()
