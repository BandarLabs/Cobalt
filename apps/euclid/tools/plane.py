"""Ruler and compass in the plane, and the figure a construction leaves behind.

Every figure of the app is built with this module: a few given points are put
down, and every other point is where two lines or circles meet, or a length or
an angle carried from one place to another, as the proposition's own
construction says. Nothing is placed by eye. What the proposition claims about
the figure is then checked against the finished points, here when the figures
are made and again by the app's own tests.
"""

import math
import re

EPS = 1e-7


class V(complex):
    """A point, as a complex number: adding and turning come for free."""

    x = property(lambda self: self.real)
    y = property(lambda self: self.imag)

    def __add__(self, other):
        return V(complex(self) + complex(other))

    def __sub__(self, other):
        return V(complex(self) - complex(other))

    def __mul__(self, other):
        return V(complex(self) * other)

    __rmul__ = __mul__

    def __truediv__(self, other):
        return V(complex(self) / other)

    def __neg__(self):
        return V(-complex(self))


def polar(length, degrees):
    a = math.radians(degrees)
    return V(length * math.cos(a), length * math.sin(a))


def dist(a, b):
    return abs(complex(a) - complex(b))


def heading(a, b):
    """The direction from a to b, in degrees anticlockwise from the right."""
    d = complex(b) - complex(a)
    return math.degrees(math.atan2(d.imag, d.real))


def cross(a, b, c):
    p, q = complex(b) - complex(a), complex(c) - complex(a)
    return p.real * q.imag - p.imag * q.real


def meet(a, b, c, d):
    """Where the line through a and b meets the line through c and d."""
    r, s = complex(b) - complex(a), complex(d) - complex(c)
    den = r.real * s.imag - r.imag * s.real
    if abs(den) < EPS:
        raise ValueError("these lines are parallel")
    w = complex(c) - complex(a)
    t = (w.real * s.imag - w.imag * s.real) / den
    return V(complex(a) + t * r)


def foot(p, a, b):
    """The foot of the perpendicular from p on the line through a and b."""
    r = complex(b) - complex(a)
    w = complex(p) - complex(a)
    t = (w.real * r.real + w.imag * r.imag) / abs(r) ** 2
    return V(complex(a) + t * r)


def mid(a, b):
    return V((complex(a) + complex(b)) / 2)


def cut(a, b, length):
    """The point on the ray from a through b that is `length` from a."""
    return V(complex(a) + (complex(b) - complex(a)) * (length / dist(a, b)))


def beyond(a, b, length):
    """a b produced past b by `length`."""
    return cut(a, b, dist(a, b) + length)


def between(a, b, t):
    return V(complex(a) + (complex(b) - complex(a)) * t)


def turn(p, about, degrees):
    return V(complex(about) + (complex(p) - complex(about)) * complex(polar(1, degrees)))


def circles(a, ra, b, rb):
    """Both meetings of two circles, the one on the left of a to b first."""
    d = dist(a, b)
    if d > ra + rb + EPS or d < abs(ra - rb) - EPS or d < EPS:
        raise ValueError("these circles do not meet")
    x = (d * d + ra * ra - rb * rb) / (2 * d)
    h = math.sqrt(max(0.0, ra * ra - x * x))
    u = (complex(b) - complex(a)) / d
    base = complex(a) + u * x
    return V(base + u * 1j * h), V(base - u * 1j * h)


def line_circle(a, b, c, r):
    """Both meetings of the line a b with a circle, in the order a to b."""
    f = foot(c, a, b)
    off = dist(f, c)
    if off > r + EPS:
        raise ValueError("the line misses the circle")
    h = math.sqrt(max(0.0, r * r - off * off))
    u = (complex(b) - complex(a)) / dist(a, b)
    return V(complex(f) - u * h), V(complex(f) + u * h)


def apex(a, b, left=True):
    """The third corner of the equilateral triangle on a b (I. 1)."""
    return circles(a, dist(a, b), b, dist(a, b))[0 if left else 1]


def triangle(b, c, ab, ac, left=True):
    """The corner a over b c with the sides given (I. 22)."""
    return circles(b, ab, c, ac)[0 if left else 1]


def angle(a, v, b):
    """The angle a v b, less than two right angles, in degrees."""
    d = abs(heading(v, a) - heading(v, b)) % 360
    return min(d, 360 - d)


def area(points):
    total = 0.0
    for k, p in enumerate(points):
        q = points[(k + 1) % len(points)]
        total += p.x * q.y - q.x * p.y
    return abs(total) / 2


NAME = re.compile(r"[A-Z]['\d]*")


def names(token):
    return NAME.findall(token)


class Fig:
    """One figure: its points, its lines and circles, and its claims."""

    def __init__(self, key):
        self.key = key
        self.p = {}
        self.lines = []  # (a, b, style)
        self.arcs = []  # (names, centre, radius, start, sweep, style)
        self.sides = {}
        self.quiet = set()
        self.claims = []
        self.areas = {}
        self.corner = {}
        self.words = []  # (text, point)

    # Points.
    def __getitem__(self, name):
        return self.p[name]

    def __setitem__(self, name, value):
        if name in self.p and dist(self.p[name], value) > EPS:
            raise ValueError(f"{self.key}: {name} is already somewhere else")
        self.p[name] = V(value)

    def put(self, **points):
        for name, value in points.items():
            self[name] = value

    def pts(self, token):
        return [self.p[n] for n in names(token)]

    def L(self, token):
        a, b = self.pts(token)
        return dist(a, b)

    # Drawing.
    def seg(self, tokens, style="s"):
        """Draws each token as a run of joined lines: "AB BCD" is AB, BC, CD."""
        for token in tokens.split():
            run = names(token)
            for a, b in zip(run, run[1:]):
                self.lines.append((a, b, style))

    def dash(self, tokens):
        self.seg(tokens, "d")

    def poly(self, token, style="s"):
        run = names(token)
        for a, b in zip(run, run[1:] + run[:1]):
            self.lines.append((a, b, style))

    def circle(self, called, centre, radius, style="s"):
        self.arcs.append((called.split(), V(centre), radius, 0.0, 360.0, style))

    def arc(self, called, centre, a, b, style="s"):
        """The arc from a to b, anticlockwise."""
        start = heading(centre, a)
        sweep = (heading(centre, b) - start) % 360
        self.arcs.append((called.split(), V(centre), dist(centre, a), start, sweep, style))

    def arcdeg(self, called, centre, radius, start, sweep, style="s"):
        self.arcs.append((called.split(), V(centre), radius, start, sweep, style))

    def way(self, tokens, centre):
        """Arcs that are parts of a circle already drawn. They carry no ink of
        their own, and are there for a step to mark. A token names its arc
        from first letter to last, through the letters between."""
        for token in tokens.split():
            run = [self.p[n] for n in names(token)]
            turns = [heading(centre, q) for q in run]
            left = [(b - a) % 360 for a, b in zip(turns, turns[1:])]
            right = [(a - b) % 360 for a, b in zip(turns, turns[1:])]
            # The shorter way round, when no letter between says which.
            back = sum(left) > 360 or (len(run) == 2 and left[0] > 180)
            start, sweep = (turns[-1], sum(right)) if back else (turns[0], sum(left))
            self.arcs.append((["a" + token], V(centre), dist(centre, run[0]), start, sweep, "n"))

    def label(self, **directions):
        """Where a letter stands from its point, in degrees, when the place
        found for it is not the best one."""
        self.sides.update(directions)

    def hide(self, tokens):
        """Points used by the construction that carry no letter."""
        self.quiet.update(names(tokens))

    def word(self, text, at):
        self.words.append((text, V(at)))

    # What the step text calls things.
    def fill(self, **shapes):
        self.areas.update(shapes)

    def at(self, **corners):
        """"The angle A" when a proposition names an angle by one letter."""
        self.corner.update(corners)

    # Claims.
    def eq(self, *terms):
        for other in terms[1:]:
            self.claims.append(("=", terms[0], other))

    def gt(self, big, small):
        self.claims.append((">", big, small))

    def par(self, *tokens):
        for other in tokens[1:]:
            self.claims.append(("|", tokens[0], other))

    def on(self, tokens, called):
        for name in names(tokens):
            self.claims.append(("o", name, called))

    def value(self, expression):
        total = 0.0
        for term in expression.replace(" ", "").replace("-", "+-").split("+"):
            if not term:
                continue
            m = re.fullmatch(r"(-?)(?:([\d.]+)\*)?([LRQPAC]):([A-Z'\d.]+)", term)
            if not m:
                raise ValueError(f"{self.key}: {term!r} is not a measure")
            sign, times, kind, token = m.groups()
            if kind == "C":
                v = float(token)
            elif kind == "R":
                one, two = token.split(".")
                v = self.L(one) * self.L(two)
            else:
                pts = self.pts(token)
                if kind == "L":
                    v = dist(*pts)
                elif kind == "Q":
                    v = dist(*pts) ** 2
                elif kind == "P":
                    v = area(pts)
                else:
                    v = angle(*pts)
            total += (-1 if sign else 1) * float(times or 1) * v
        return total

    def circled(self, called):
        for arc in self.arcs:
            if called in arc[0]:
                return arc
        raise KeyError(f"{self.key}: no circle {called}")

    def check(self):
        size = max(self.box()[2:])
        for kind, one, two in self.claims:
            if kind == "|":
                a, b = self.pts(one)
                c, d = self.pts(two)
                off = abs(math.sin(math.radians(heading(a, b) - heading(c, d))))
                good = off < 1e-6
            elif kind == "o":
                _, centre, radius, *_ = self.circled(two)
                good = abs(dist(self.p[one], centre) - radius) < 1e-6 * size
            else:
                x, y = self.value(one), self.value(two)
                room = 1e-6 * max(1.0, abs(x), abs(y))
                good = abs(x - y) < room if kind == "=" else x > y + room
            if not good:
                raise ValueError(f"{self.key}: {one} {kind} {two} does not hold")

    def outline(self):
        pts = [self.p[n] for a, b, _ in self.lines for n in (a, b)]
        pts += list(self.p.values()) + [at for _, at in self.words]
        for _, c, r, start, sweep, _ in self.arcs:
            steps = max(2, int(sweep / 5))
            pts += [c + polar(r, start + sweep * k / steps) for k in range(steps + 1)]
        return pts

    def box(self):
        pts = self.outline()
        x0, x1 = min(p.x for p in pts), max(p.x for p in pts)
        y0, y1 = min(p.y for p in pts), max(p.y for p in pts)
        return x0, y0, x1 - x0, y1 - y0


FIGURES = {}


def figure(key):
    """Files the figure a function draws under its proposition's number."""

    def keep(draw):
        def make():
            f = Fig(key)
            draw(f)
            return f

        if key in FIGURES:
            raise ValueError(f"{key} is drawn twice")
        FIGURES[key] = make
        return draw

    return keep
