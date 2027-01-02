"""Makes the app's assets from the figures and the text.

    python3 build.py [--report]

Reads book1.py to book4.py (the figures), casey.txt (the propositions, made by
transcribe.py) and front.txt (definitions, postulates and axioms), and writes
../assets/figures.txt and ../assets/elements.txt. Every claim of every figure
is checked first, and nothing is written when one fails.
"""

import math
import os
import re
import sys

import numpy as np

import book1  # noqa: F401
import book2  # noqa: F401
import book3  # noqa: F401
import book4  # noqa: F401
from plane import FIGURES, V, dist, heading, names, polar

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")

# The box a figure is fitted to, in millimetres: the width of the text column
# on a six inch reader, and what is left of the page above the step.
WIDE, TALL, EDGE = 82.0, 54.0, 5.0

# A step may start with a figure of its own, from the words it begins with.
SHOWS = {
    "1.7": [("D 2. Let the vertex", "1.7b")],
    "1.26": [("D 2. Let the sides", "1.26b")],
    "1.35": [("D 2. Let the sides", "1.35b")],
    "3.21": [("D The following", "3.21b")],
    "3.35": [("D 3. Let", "3.35b"), ("D 4. Let", "3.35c")],
    "3.36": [("D 2. If", "3.36b")],
}

ROMAN = {}
for number in range(1, 60):
    text, n = "", number
    for value, sign in ((50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")):
        while n >= value:
            text, n = text + sign, n - value
    ROMAN[text] = number
R = r"([IVXL]+)"


# Letters on the figures.

# How wide each letter stands, in millimetres, at the size the app draws it.
TYPE = 4.2
WIDTH = {
    line[0]: int(line.split("|")[1]) * TYPE / 1000
    for line in open(os.path.join(ASSETS, "letters.txt"), encoding="utf8")
}


def fitted(fig):
    x, y, w, h = fig.box()
    scale = min((WIDE - 2 * EDGE) / w, (TALL - 2 * EDGE) / h)
    return x, y, w, h, scale


def place_letters(fig):
    """Where each letter goes, as millimetres from its point: the nearest
    place that stands clear of every line, circle and earlier letter."""
    x, y, w, h, scale = fitted(fig)

    def mm(p):
        return V((p.x - x) * scale, (p.y - y) * scale)

    ink = []
    for a, b, _ in fig.lines:
        a, b = mm(fig.p[a]), mm(fig.p[b])
        ink.append(np.linspace([a.x, a.y], [b.x, b.y], max(2, int(dist(a, b) / 0.25))))
    for _, c, r, start, sweep, _ in fig.arcs:
        turns = np.radians(start + np.linspace(0, sweep, max(4, int(r * scale * sweep / 14))))
        c = mm(c)
        ink.append(np.stack([c.x + r * scale * np.cos(turns), c.y + r * scale * np.sin(turns)], 1))
    ink = np.concatenate(ink)
    points = np.array([[mm(q).x, mm(q).y] for q in fig.p.values()])
    middle = mm(V(x + w / 2, y + h / 2))
    boxes = [(mm(at), len(text) * 0.95, 1.7) for text, at in fig.words]
    placed = {}

    def room_for(c, spots, half):
        off = np.maximum(np.abs(spots - [c.x, c.y]) - [half, 1.45], 0)
        return float(np.sqrt((off**2).sum(1)).min())

    # The points with the least room choose first.
    def crowd(n):
        at = mm(fig.p[n])
        return -int((np.hypot(points[:, 0] - at.x, points[:, 1] - at.y) < 9).sum())

    for name in sorted((n for n in fig.p if n not in fig.quiet), key=crowd):
        p = mm(fig.p[name])
        half = WIDTH[name[0]] / 2 - 0.1
        others = points[np.hypot(points[:, 0] - p.x, points[:, 1] - p.y) > 1e-6]
        best = None
        for far in (2.5, 2.9, 3.4, 4.0, 4.8):
            for turn in range(0, 360, 15):
                if name in fig.sides and abs((turn - fig.sides[name] + 180) % 360 - 180) > 12:
                    continue
                c = p + polar(far, turn)
                room = min(room_for(c, ink, half), room_for(c, points, half))
                for d, hw, hh in boxes:
                    room = min(room, max(abs(d.x - c.x) - hw - half, abs(d.y - c.y) - hh - 1.45))
                # A letter nearer to another point would name that one.
                if len(others) and np.hypot(others[:, 0] - c.x, others[:, 1] - c.y).min() < far + 0.4:
                    room -= 0.5
                away = math.cos(math.radians(turn - heading(middle, p))) if dist(middle, p) > 0.1 else 0
                worth = min(room, 0.75) * 10 - far * 1.5 + away * 0.6
                if best is None or worth > best[0]:
                    best = (worth, room, polar(far, turn), (c, half, 1.45))
        placed[name] = best[2]
        boxes.append(best[3])
        if best[1] < 0.25:
            print(f"{fig.key}: {name} stands {best[1]:.2f} mm clear", file=sys.stderr)
    return placed


def figure_lines(fig):
    letters = place_letters(fig)
    out = [f"= {fig.key}"]
    for name, p in fig.p.items():
        d = letters.get(name)
        spot = f"{d.x:.1f} {d.y:.1f}" if d is not None else "- -"
        out.append(f"P {name} {p.x:.6f} {p.y:.6f} {spot}")
    seen = set()
    for a, b, style in fig.lines:
        if frozenset((a, b)) not in seen:
            seen.add(frozenset((a, b)))
            out.append(f"L {a} {b} {style}")
    for called, c, r, start, sweep, style in fig.arcs:
        out.append(f"O {','.join(called)} {c.x:.6f} {c.y:.6f} {r:.6f} {start:.4f} {sweep:.4f} {style}")
    for text, at in fig.words:
        out.append(f"W {at.x:.3f} {at.y:.3f} {text}")
    for kind, one, two in fig.claims:
        out.append(f"{kind} {one} {two}")
    return out


# The text.


def cited(words, book):
    """What a citation in brackets points at, or None."""
    w = words.replace("compare ", "").replace("see ", "").rstrip(".").strip()
    if m := re.fullmatch(r"Post\. " + R, w):
        return f"P{ROMAN[m[1]]}"
    if m := re.fullmatch(r"Axiom " + R, w):
        return f"A{ROMAN[m[1]]}"
    if m := re.fullmatch(r"(?:" + R + r"\.? )?Def\. " + R, w):
        return f"D{ROMAN[m[1]] if m[1] else book}.{ROMAN[m[2]]}"
    if m := re.fullmatch(R + r"\. " + R + r"(?:\., Cor\. \d+)?", w):
        return f"{ROMAN[m[1]]}.{ROMAN[m[2]]}"
    if m := re.fullmatch(R + r"(?:\., Cor\. \d+)?", w):
        return f"{book}.{ROMAN[m[1]]}"
    return None


PLAIN = {"hyp.", "const.", "hyp", "const"}


def linked(text, key):
    book = int(key.split(".")[0])

    def one(m):
        inside = m.group(2)
        target = cited(inside, book)
        if target:
            return "{" + target + "|" + m.group(0) + "}"
        if re.search(r"Def|Axiom|Post|\b[IVXL]{2,}\b", inside) or m.group(1) == "[":
            print(f"{key}: what is {m.group(0)}?", file=sys.stderr)
        return m.group(0)

    return re.sub(r"([\[(])([^\[\]()]*)[\])]", one, text)


def sentences(text):
    """Splits at full stops that end a sentence, never inside brackets."""
    out, depth, start = [], 0, 0
    for k, c in enumerate(text):
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        elif c == "." and not depth:
            end = k + 1
            while end < len(text) and text[end] in "/”":
                end += 1
            if end < len(text) and text[end] == " " and re.match(r" [/“]?_?[A-Z]", text[end:]):
                if re.fullmatch(r"\s*\d", text[start:k]) or text[k - 3 : k] == "Fig":
                    continue
                out.append(text[start:end].strip())
                start = end
    out.append(text[start:].strip())
    return [s for s in out if s]


def pieces(text, size=230, most=360):
    """Steps short enough to stand under the figure."""
    parts = []
    for s in sentences(text):
        while len(bare(s)) > most:
            cuts = [m.end() for m in re.finditer(r"[;:] ", s)]
            cuts = [c for c in cuts if 60 < c < len(s) - 60 and s[:c].count("[") == s[:c].count("]")]
            if not cuts:
                break
            half = min(cuts, key=lambda c: abs(c - min(len(s) / 2, size * 1.2)))
            parts.append(s[:half].strip())
            s = s[half:].strip()
        parts.append(s)
    out = []
    for p in parts:
        if out and len(bare(out[-1])) + len(bare(p)) < size:
            out[-1] += " " + p
        else:
            out.append(p)
    if len(out) > 1 and len(bare(out[-1])) < 60 and len(bare(out[-2])) < most:
        last = out.pop()
        out[-1] += " " + last
    # Italics that run over a break are closed and opened again.
    done, slope = [], False
    for p in out:
        full = ("/" if slope else "") + p
        slope = full.count("/") % 2 == 1
        done.append(full + ("/" if slope else ""))
    return done


def bare(s):
    return re.sub(r"[_/]", "", s)


NOUNS = {
    "angle": "A", "angles": "A", "triangle": "T", "triangles": "T", "circle": "O", "circles": "O",
    "arc": "W", "arcs": "W", "semicircle": "W", "segments": "W", "circumference": "O",
    "parallelogram": "P", "parallelograms": "P", "square": "P", "squares": "P", "figure": "P",
    "figures": "P", "gnomon": "P", "rectangle": "P", "quadrilateral": "P", "quadrilaterals": "P",
    "complements": "P", "lozenge": "P", "pentagon": "P", "hexagon": "P",
    "line": "L", "lines": "L", "side": "L", "sides": "L", "base": "L", "chord": "L", "chords": "L",
    "diameter": "L", "parallels": "L", "hypotenuse": "L", "vertex": "p", "point": "p", "centre": "p",
}  # fmt: skip


def joined(fig, a, b):
    """Whether drawn lines cover the whole way from a to b."""
    pa, pb = fig.p[a], fig.p[b]
    long = dist(pa, pb)
    if long < 1e-9:
        return False
    u = complex(pb - pa) / long
    spans = []
    for c, d, _ in fig.lines:
        ends = []
        for q in (fig.p[c], fig.p[d]):
            w = complex(q - pa) / u
            if abs(w.imag) > 1e-5:
                break
            ends.append(w.real)
        else:
            spans.append((min(ends), max(ends)))
    reach = 0.0
    for lo, hi in sorted(spans):
        if lo <= reach + 1e-5:
            reach = max(reach, hi)
    return reach >= long - 1e-5


# A gnomon is named by three of its corners. These are all six.
GNOMONS = {"2.5": {"CMG": "CBEGHL"}, "2.8": {"AOH": "ADFHIP"}}

# The angle EGF of I. 27 is in a triangle that the proof shows cannot be, so
# the figure has no true angle to mark there.
UNMARKED = {("1.27", "A:EGF")}


def around(fig, run):
    """The corners of a surface in order round it. The edition sometimes names
    a parallelogram by its corners out of turn, as BCEF for BCFE."""
    pts = [complex(fig.p[n]) for n in run]
    middle = sum(pts) / len(pts)
    turned = sorted(range(len(run)), key=lambda k: -math.atan2((pts[k] - middle).imag, (pts[k] - middle).real))
    return "".join(run[k] for k in turned) if len(run) == 4 else "".join(run)


def marks(text, fig, key, last=None):
    """What a step speaks of, for the figure to show: L a line, A an angle,
    P a surface, O a circle or an arc of one, p a point. `last` remembers from
    step to step whether three letters were an angle or a triangle."""
    out, noun = [], None
    last = [None] if last is None else last
    sets = sorted({re.sub(r"[A-Z]", "", n) for n in fig.p})
    square_on = False
    plain = re.sub(r"\{[^|]*\|[^}]*\}", "", text)
    for m in re.finditer(r"_([A-Z]+)_|([a-z]+)|([.;:])", plain):
        token, word, stop = m.groups()
        if stop:
            noun = noun if noun == "A" and stop != "." else None
            continue
        if word:
            if word in NOUNS:
                noun = NOUNS[word]
                last[0] = noun if noun in ("A", "T") else last[0]
            elif word in ("on", "by"):
                square_on = True
            continue
        found = False
        if token in fig.quiet and token + "2" in fig.p:
            # A line that has one letter to itself, such as the given lines
            # of 1.22, runs between two corners that have none.
            out.append(f"L:{token}{token}2")
            continue
        for tail in sets:
            run = [c + tail for c in token]
            if any(n not in fig.p for n in run):
                continue
            name = "".join(run)
            after = re.match(r"_[A-Z]*_? (?:is|be) (?:an?|the) (?:[a-z]+ ){0,2}triangle", plain[m.end() - 1 :])
            if len(run) == 1:
                if noun == "A" and token in fig.corner and tail == sets[0]:
                    out.append("A:" + fig.corner[token])
                elif token in fig.areas and noun in ("T", "P"):
                    out.append("P:" + fig.areas[token])
                else:
                    out.append("p:" + name)
            elif noun == "W" and any("a" + token in c[0] for c in fig.arcs):
                out.append("O:a" + token)
            elif key == "3.27" and len(run) == 2 and any("a" + token in c[0] for c in fig.arcs):
                # In this proposition two letters are always an arc.
                out.append("O:a" + token)
            elif len(run) == 2:
                area = fig.areas.get(name)
                if area and noun == "P" and not square_on:
                    out.append("P:" + area)
                elif joined(fig, *run):
                    out.append("L:" + name)
                elif area:
                    out.append("P:" + area)
                else:
                    continue
            else:
                circle = next((c for c in fig.arcs if token in c[0] or name in c[0]), None)
                if noun in ("O", "W") and circle:
                    out.append("O:" + (token if token in circle[0] else name))
                elif len(run) == 3:
                    if circle and noun not in ("A", "T", "P") and not after:
                        out.append("O:" + (token if token in circle[0] else name))
                        found = True
                        continue
                    if joined(fig, run[0], run[1]) and joined(fig, run[1], run[2]) and flat(fig, run):
                        # Three letters along one line, as BHG, are that line.
                        out.append("L:" + run[0] + run[2])
                        found = True
                        continue
                    if name in GNOMONS.get(key, {}):
                        out.append("P:" + GNOMONS[key][name])
                        found = True
                        continue
                    whole = all(joined(fig, run[k - 1], run[k]) for k in range(3))
                    if whole and (after or noun in ("T", "P") or (noun != "A" and last[0] != "A")):
                        out.append("P:" + name)
                    else:
                        out.append("A:" + name)
                elif name in fig.areas or noun == "P" or len(run) == 4:
                    out.append("P:" + fig.areas.get(name, around(fig, run)))
                else:
                    continue
            found = True
        if not found:
            if len(token) == 1 and any(token == t for t, _ in fig.words) and token not in fig.areas and token not in fig.corner:
                continue
            if len(token) == 1 and token in fig.areas:
                out.append("P:" + fig.areas[token])
            elif len(token) == 1 and token in fig.corner:
                out.append("A:" + fig.corner[token])
            else:
                print(f"{key}: the figure has no {token}: …{text[max(0, m.start() - 30) : m.end() + 20]}", file=sys.stderr)
        square_on = False
    seen = []
    for one in out:
        if one not in seen and (key, one) not in UNMARKED:
            seen.append(one)
    return apart(fig, seen)


def flat(fig, run):
    a, b, c = (complex(fig.p[n]) for n in run)
    return abs(((b - a) * (c - a).conjugate()).imag) < 1e-6 * abs(c - a) ** 2


def apart(fig, seen):
    """Leaves out a surface that is made up of others the same step names, so
    that the parts stay apart from each other instead of merging into grey."""
    shapes = {}
    for one in seen:
        if one.startswith("P:"):
            names = re.findall(r"[A-Z]\d*", one[2:])
            shapes[one] = [complex(fig.p[n]) for n in names]
    if len(shapes) < 3:
        return seen
    xs = [p.real for v in shapes.values() for p in v]
    ys = [p.imag for v in shapes.values() for p in v]
    n = 90
    spots = [
        complex(min(xs) + (max(xs) - min(xs)) * (i + 0.37) / n, min(ys) + (max(ys) - min(ys)) * (j + 0.41) / n)
        for i in range(n)
        for j in range(n)
    ]
    held = {one: {k for k, z in enumerate(spots) if inside(z, ring)} for one, ring in shapes.items()}
    for one in sorted(shapes, key=lambda o: -len(held[o])):
        rest = [held[o] for o in held if o != one and len(held[o] - held[one]) < 0.01 * len(held[o]) + 1]
        if rest and len(held[one] - set().union(*rest)) < 0.06 * len(held[one]) + 1:
            del held[one]
    return [o for o in seen if not o.startswith("P:") or o in held]


def inside(z, ring):
    """Whether a spot lies within a ring of corners."""
    hit = False
    for k in range(len(ring)):
        a, b = ring[k - 1], ring[k]
        if (a.imag > z.imag) != (b.imag > z.imag):
            if z.real < a.real + (b.real - a.real) * (z.imag - a.imag) / (b.imag - a.imag):
                hit = not hit
    return hit


def main():
    figures = {}
    lines = []
    for key, make in FIGURES.items():
        fig = make()
        fig.check()
        figures[key] = fig
        lines += figure_lines(fig)
    with open(os.path.join(ASSETS, "figures.txt"), "w", encoding="utf8") as f:
        f.write("\n".join(lines) + "\n")

    out, longest, count = [], 0, 0
    for line in open(os.path.join(HERE, "front.txt"), encoding="utf8"):
        if line.strip() and not line.startswith("#"):
            key, text = line.strip().split(" ", 1)
            out.append(f"{key}\t{text}")
    key = None
    for line in open(os.path.join(HERE, "casey.txt"), encoding="utf8"):
        line = line.rstrip("\n")
        if not line:
            continue
        if line.startswith("== "):
            _, key, kind = line.split()
            show = key
            out.append(f"= {key}\t{kind}")
            last = [None]
            continue
        tag, text = line.split(" ", 1)
        for start, other in SHOWS.get(key, []):
            if line.startswith(start):
                show = other
        fig = figures[show if tag in "SD" else key]
        whole = linked(text, key)
        if tag in "PCN":
            found = marks(whole, fig, key, last) if tag == "P" else []
            out.append(f"{tag}\t{fig.key}\t{' '.join(found)}\t{whole}")
            continue
        for piece in pieces(text):
            count += 1
            longest = max(longest, len(bare(piece)))
            piece = linked(piece, key)
            out.append(f"{tag}\t{fig.key}\t{' '.join(marks(piece, fig, key, last))}\t{piece}")
    with open(os.path.join(ASSETS, "elements.txt"), "w", encoding="utf8") as f:
        # An italic run that stops at a citation leaves one space, not two.
        f.write("\n".join(out).replace(" / {", "/ {") + "\n")
    print(f"{len(figures)} figures, {count} steps, the longest {longest} letters")


if __name__ == "__main__":
    main()
