"""The figures of Book III: circles, their chords, angles and tangents."""

from plane import *

O = V(0, 0)


def tangent(p, o, r):
    """Both points where a line from p touches the circle, by III. 17."""
    return circles(o, r, mid(p, o), dist(p, o) / 2)


@figure("3.1")
def _(f):
    r = 10.0
    f.circle("ADB", O, r)
    f.put(A=polar(r, 216), B=polar(r, 324))
    f["C"] = mid(f["A"], f["B"])
    up = f["C"] + V(0, 1)
    f["E"], f["D"] = line_circle(f["C"], up, O, r)
    f["F"] = mid(f["D"], f["E"])
    f["G"] = V(3.6, 0.8)
    f.seg("ACB")
    f.dash("DFCE GA GC GB")
    f.eq("L:AC", "L:CB")
    f.eq("A:ACD", "C:90")
    f.eq("L:FD", "L:FE", "L:FA", "L:FB")


@figure("3.2")
def _(f):
    r = 10.0
    f.circle("ABC", O, r)
    f["C"] = O
    f.put(A=polar(r, 212), B=polar(r, 328))
    f["D"] = between(f["A"], f["B"], 0.6)
    f["E"] = beyond(f["A"], f["B"], 5)
    f.seg("ADBE")
    f.dash("CA CD CB CE")
    f.eq("L:CA", "L:CB")
    f.eq("A:ABC", "A:CAB")
    f.gt("A:ADC", "A:ABC")
    f.gt("L:AC", "L:CD")
    f.gt("A:ABC", "A:AEC")
    f.gt("L:CE", "L:CA")


@figure("3.3")
def _(f):
    r = 10.0
    f.circle("ACBD", O, r)
    f.put(O=O, A=V(0, r), B=V(0, -r), C=polar(r, 210), D=polar(r, 330))
    f["E"] = meet(f["A"], f["B"], f["C"], f["D"])
    f.seg("AOEB CED")
    f.dash("OC OD")
    f.eq("L:CE", "L:ED")
    f.eq("L:OC", "L:OD")
    f.eq("A:CEO", "A:DEO", "C:90")
    f.eq("A:OCD", "A:ODC")


@figure("3.4")
def _(f):
    r = 10.0
    f.circle("ACBD", O, r)
    f.put(O=O, A=polar(r, 214), B=polar(r, 326), D=polar(r, 6))
    f["E"] = foot(O, f["A"], f["B"])
    f["C"] = line_circle(f["D"], f["E"], O, r)[1]
    f.seg("AEB CED")
    f.dash("OE")
    f.eq("L:AE", "L:EB")
    f.eq("A:AEO", "C:90")
    f.gt("C:90", "A:DEO")
    f.gt("L:ED", "L:CE")


@figure("3.5")
def _(f):
    r1, r2 = 10.0, 8.0
    one, two = V(0, 0), V(5, 0)
    f.circle("ABD", one, r1)
    f.circle("ABC", two, r2)
    f["B"], f["A"] = circles(two, r2, one, r1)
    f["O"] = V(2.6, 0)
    f["C"] = V(10, 0)
    far = line_circle(f["O"], f["O"] + V(1, 0.0), two, r2)[1]
    near = V(r1, 0)
    # The outer meeting is with the circle that reaches further right.
    f.p["C"], f.p["D"] = near, far
    f.arcs[0] = (["ABC"],) + f.arcs[0][1:]
    f.arcs[1] = (["ABD"],) + f.arcs[1][1:]
    f.seg("OCD")
    f.dash("OA")
    f.on("ABC", "ABC")
    f.on("ABD", "ABD")
    f.gt("L:OD", "L:OC")


@figure("3.6")
def _(f):
    r1, r2 = 10.0, 6.6
    f.circle("ADE", O, r1)
    f.circle("ABC", V(0, r1 - r2), r2)
    f["A"] = V(0, r1)
    f["O"] = V(0, 1.6)
    way = f["O"] + polar(1, -24)
    f["B"] = line_circle(f["O"], way, V(0, r1 - r2), r2)[1]
    f["D"] = line_circle(f["O"], way, O, r1)[1]
    f["C"] = V(0, r1 - r2) + polar(r2, 215)
    f["E"] = polar(r1, 235)
    f.dash("OA OBD")
    f.on("ABC", "ABC")
    f.on("ADE", "ADE")
    f.gt("L:OD", "L:OB")


@figure("3.7")
def _(f):
    r = 10.0
    f.circle("ADE", O, r)
    f.put(O=O, A=V(0, r), E=V(0, -r), P=V(0, -4))
    f["B"], f["C"], f["D"] = polar(r, 118), polar(r, 164), polar(r, 226)
    f["F"] = polar(r, 314)
    f["G"] = polar(r, 338)
    f.seg("AOPE PB PC PD")
    f.dash("OB OC OD OF PF PG")
    f.eq("L:OA", "L:OB", "L:OC", "L:OD", "L:OE")
    f.gt("L:PA", "L:PB")
    f.gt("L:PB", "L:PC")
    f.gt("L:PC", "L:PD")
    f.gt("L:PD", "L:PE")
    f.eq("A:POF", "A:POD")
    f.eq("L:PD", "L:PF")
    f.eq("A:OPD", "A:OPF")
    f.gt("L:PG", "L:PF")
    f.gt("A:POB", "A:POC")


@figure("3.8")
def _(f):
    # Laid on its side, so that the lines from P have the width of the page.
    r = 8.0
    f.circle("ADE HDE", O, r)
    f.put(O=O, P=V(16.6, 0), A=V(-r, 0), E=V(r, 0))
    f["B"], f["C"], f["D"] = polar(r, 160), polar(r, 135), polar(r, 109)
    # Near the circle the lines go to the lower side, clear of the first three.
    for name, turned in (("F", -19), ("G", -35), ("H", -53), ("I", 19), ("K", 42)):
        f[name] = polar(r, turned)
    f.seg("AOEP PB PC PD PF PG PH")
    f.dash("OB OC OD OF OG OH OI PI PK")
    f.gt("L:PA", "L:PB")
    f.gt("L:PB", "L:PC")
    f.gt("L:PC", "L:PD")
    f.gt("L:PF", "L:PE")
    f.gt("L:PG", "L:PF")
    f.gt("L:PH", "L:PG")
    f.eq("A:POI", "A:POF")
    f.eq("L:PI", "L:PF")
    f.gt("L:PK", "L:PI")
    f.eq("L:OA", "L:OB", "L:OE", "L:OF")
    f.gt("A:BOP", "A:COP")
    f.gt("A:GOP", "A:FOP")
    f.gt("A:HOP", "A:GOP")


@figure("3.9")
def _(f):
    r = 10.0
    f.circle("ABC", O, r)
    # P is in truth the centre; O is the other centre the proof supposes.
    f.put(P=O, O=V(0, 2.8))
    f["D"], f["E"] = V(0, r), V(0, -r)
    f["A"], f["B"], f["C"] = polar(r, 200), polar(r, 230), polar(r, 318)
    f.seg("PA PB PC")
    f.dash("DOPE")
    f.eq("L:PA", "L:PB", "L:PC")


@figure("3.10")
def _(f):
    r = 10.0
    f.circle("X", O, r)
    f.put(P=O, A=polar(r, 172), B=polar(r, 258), C=polar(r, 36))
    f.dash("PA PB PC")
    # Y is supposed to meet X three times. No circle does, so it is drawn as
    # what it would have to be: arcs that pass through A, B and C by turns
    # inside and outside the first circle.
    for name, after, bow in (("A", "B", 9.3), ("B", "C", 11.2), ("C", "A", 9.1)):
        a, b = f[name], f[after]
        span = (heading(O, b) - heading(O, a)) % 360
        top = polar(bow, heading(O, a) + span / 2)
        # The circle through a, b and the top of the bow.
        m, n = mid(a, top), mid(b, top)
        c = meet(m, m + (top - a) * 1j, n, n + (b - top) * 1j)
        f.arc(f"Y{name} Y", c, a, b, "d")
    f.word("X", polar(7.0, 100))
    f.word("Y", polar(13.0, 326))
    f.eq("L:PA", "L:PB", "L:PC")
    f.on("ABC", "X")


@figure("3.11")
def _(f):
    r1, r2 = 10.0, 7.0
    f.circle("APB", O, r1)
    f["H"] = V(0, r1 - r2)
    f.circle("CPD", f["H"], r2)
    f.put(O=O, P=V(0, r1), E=polar(3.6, 128))
    f["C"], f["D"] = line_circle(f["E"], O, f["H"], r2)
    f["A"], f["B"] = line_circle(f["E"], O, O, r1)
    f.dash("OHP EP ACEODB")
    f.on("P", "APB")
    f.on("PCD", "CPD")
    f.on("AB", "APB")
    f.gt("L:EP", "L:EA")
    f.eq("L:HP", "L:HC", "L:HD")


@figure("3.12")
def _(f):
    r1, r2 = 8.0, 6.6
    f.circle("PCF", O, r1)
    f["G"] = V(r1 + r2, 0)
    f.circle("PDE", f["G"], r2)
    f.put(A=O, P=V(r1, 0), E=V(r1 + 2 * r2, 0), F=polar(r1, 238))
    f["B"] = V(13.6, -4.2)
    f["C"] = line_circle(O, f["B"], O, r1)[1]
    f["D"] = line_circle(O, f["B"], f["G"], r2)[0]
    f.dash("APGE ACDB BP")
    f.on("PCF", "PCF")
    f.on("PDE", "PDE")
    f.eq("L:AP", "L:AC")
    f.gt("L:AB", "L:AC+L:DB")
    f.gt("L:AP+L:PB", "L:AB")


@figure("3.13")
def _(f):
    r = 10.0
    f.circle("C", O, r)
    f.put(A=V(-r, 0), B=V(r, 0), E=O)
    # The second circle cannot be drawn: it is shown as two flatter arcs.
    c = 5.0
    big = math.hypot(r, c)
    f.arc("D", V(0, -c), f["B"], f["A"], "d")
    f.arc("D", V(0, c), f["A"], f["B"], "d")
    f.word("C", V(0, r + 1.5))
    f.word("D", V(0, big - c + 1.5))
    f.dash("AEB")
    f.eq("L:AE", "L:EB")
    f.on("AB", "C")
    f.on("AB", "D")


@figure("3.14")
def _(f):
    r = 10.0
    f.circle("ABDC", O, r)
    f.put(O=O, A=polar(r, 116), B=polar(r, 226), C=polar(r, 64), D=polar(r, 314))
    f["E"], f["F"] = foot(O, f["A"], f["B"]), foot(O, f["C"], f["D"])
    f.seg("AEB CFD")
    f.dash("OE OF AO CO")
    f.eq("L:AB", "L:CD")
    f.eq("L:OE", "L:OF")
    f.eq("L:AE", "L:EB", "L:CF", "L:FD")
    f.eq("A:AEO", "A:CFO", "C:90")
    f.eq("Q:AO", "Q:AE+Q:EO")


@figure("3.15")
def _(f):
    r = 10.0
    f.circle("ACEBDF", O, r)
    f.put(O=O, A=V(-r, 0), B=V(r, 0), C=polar(r, 156), D=polar(r, 24))
    f.put(E=polar(r, 222), F=polar(r, 318))
    f["G"], f["H"] = foot(O, f["C"], f["D"]), foot(O, f["E"], f["F"])
    f.seg("AOB CGD EHF")
    f.dash("OC OD OE OG OH")
    f.gt("L:AB", "L:CD")
    f.gt("L:CD", "L:EF")
    f.gt("L:OH", "L:OG")
    f.eq("L:AB", "L:OC+L:OD")
    f.eq("L:CD", "2*L:GC")
    f.eq("L:EF", "2*L:HE")
    f.eq("Q:OC", "Q:OG+Q:GC")
    f.eq("Q:OE", "Q:OH+Q:HE")


@figure("3.16")
def _(f):
    r = 10.0
    f.circle("AHB", O, r)
    f.put(C=O, A=V(-r, 0), B=V(r, 0), I=V(r, 7.4))
    f["J"] = V(r, -9)
    f.hide("J")
    f["H"] = polar(r, 252)
    f["G"] = foot(O, f["B"], f["H"])
    f.seg("ACB JBI HGB")
    f.dash("CI CG")
    f.eq("A:CBI", "C:90")
    f.eq("Q:CI", "Q:CB+Q:BI")
    f.gt("L:CI", "L:CB")
    f.eq("Q:BC", "Q:CG+Q:GB")
    f.gt("L:BC", "L:CG")


@figure("3.17")
def _(f):
    r, far = 6.4, 10.0

    def both(at, k, second):
        o = at
        f.circle(f"BCD{k} BCD", o, r)
        f.circle(f"APE{k} APE", o, far, "d")
        f["O" + k] = o
        f["P" + k] = o + polar(far, 38)
        f["C" + k] = cut(o, f["P" + k], r)
        side = f["C" + k] + (f["P" + k] - o) * 1j
        ends = line_circle(f["C" + k], side, o, far)
        a = min(ends, key=lambda q: q.y)
        e = max(ends, key=lambda q: q.y)
        f["A" + k] = a
        f["B" + k] = cut(o, a, r)
        f.dash(f"O{k}C{k}P{k} O{k}B{k}A{k} C{k}A{k} P{k}B{k}")
        if second:
            f["E" + k], f["D" + k] = e, cut(o, e, r)
            f.dash(f"C{k}E{k} O{k}D{k}E{k} P{k}D{k}")
            f.eq(f"A:O{k}D{k}P{k}", "C:90")
            f.eq(f"L:P{k}D{k}", f"L:P{k}B{k}")
        else:
            f["D" + k], f["E" + k] = o + polar(r, 180), o + polar(far, 180)
        f.eq(f"A:O{k}C{k}A{k}", f"A:O{k}B{k}P{k}", "C:90")
        f.eq(f"L:O{k}A{k}", f"L:O{k}P{k}")
        f.eq(f"L:O{k}C{k}", f"L:O{k}B{k}")
        f.word("Fig. 2" if second else "Fig. 1", o + V(0, -far - 1.6))

    both(O, "", False)
    both(V(24, 0), "2", True)


@figure("3.18")
def _(f):
    r = 10.0
    f.circle("AB", O, r)
    f.put(O=O, C=V(0, -r), D=V(13, -r), G=V(4.4, -r))
    f["C2"] = V(-12, -r)
    f.hide("C2")
    f["F"] = cut(O, f["G"], r)
    f.seg("C2CGD OC")
    f.dash("OFG")
    f.eq("A:OCD", "C:90")
    f.eq("L:OC", "L:OF")
    f.gt("L:OG", "L:OF")


@figure("3.19")
def _(f):
    r = 10.0
    f.circle("AC", O, r)
    f.put(A=V(0, -r), C=V(0, r), B=V(12, -r), O=V(3.8, -0.4))
    f["B2"] = V(-12, -r)
    f.hide("B2")
    f.seg("B2AB AC")
    f.dash("AO")
    f.eq("A:CAB", "C:90")
    f.eq("L:AC", f"2*C:{r}")


@figure("3.20")
def _(f):
    r = 6.0
    cases = (
        ("", O, 214, 322, 84, "Fig. 1"),
        ("2", V(14.2, 0), 172, 6, 84, "Fig. 2"),
        ("3", V(28.4, 0), 236, 312, 24, "Fig. 3"),
    )
    for k, o, a, b, c, name in cases:
        f.circle(f"ACB{k}", o, r)
        f.put(**{"O" + k: o, "A" + k: o + polar(r, a), "B" + k: o + polar(r, b)})
        f["C" + k] = o + polar(r, c)
        f["E" + k] = o - (f["C" + k] - o)
        f.seg(f"A{k}C{k}B{k} A{k}O{k}B{k}")
        f.dash(f"C{k}O{k}E{k}")
        f.word(name, o + V(0, -r - 4.0))
        for n in "AB":
            f.eq(f"A:{n}{k}O{k}E{k}", f"2*A:{n}{k}C{k}O{k}")
            f.eq(f"A:{n}{k}C{k}O{k}", f"A:O{k}{n}{k}C{k}")
    f.eq("A:AOB", "2*A:ACB")
    f.eq("C:360-A:A2O2B2", "2*A:A2C2B2")
    f.eq("A:A3O3B3", "2*A:A3C3B3")


@figure("3.21")
def _(f):
    r = 8.0
    f.circle("ACDB", O, r)
    f.put(O=O, A=polar(r, 216), B=polar(r, 324), C=polar(r, 116), D=polar(r, 62))
    f.seg("ACB ADB")
    f.dash("OA OB")
    f.eq("A:ACB", "A:ADB")
    f.eq("A:AOB", "2*A:ACB")


@figure("3.21b")
def _(f):
    r = 8.0
    f.circle("ACDB", O, r)
    f.put(O=O, A=polar(r, 164), B=polar(r, 10), C=polar(r, 112), D=polar(r, 64))
    f["E"] = -f["C"]
    f.seg("ACB ADB")
    f.dash("COE DE")
    f.way("AB", O)
    f.eq("A:ACB", "A:ADB")
    f.eq("A:ACE", "A:ADE")
    f.eq("A:ECB", "A:EDB")


@figure("3.22")
def _(f):
    r = 10.0
    f.circle("ABCD", O, r)
    f.put(A=polar(r, 320), B=polar(r, 52), C=polar(r, 136), D=polar(r, 216))
    f.poly("ABCD")
    f.dash("AC BD")
    f.eq("A:ABD", "A:ACD")
    f.eq("A:DBC", "A:DAC")
    f.eq("A:ABC", "A:ACD+A:DAC")
    f.eq("A:ABC+A:CDA", "C:180")
    f.eq("A:BAD+A:BCD", "C:180")
    f.eq("A:ACD+A:DAC+A:CDA", "C:180")


def bow(f, a, b, rise, called, style="s"):
    """The arc standing on a b whose middle is `rise` above it."""
    half = dist(a, b) / 2
    r = (half * half + rise * rise) / (2 * rise)
    c = mid(a, b) + (b - a) * 1j / dist(a, b) * (rise - r)
    f.arc(called, c, b, a, style)
    return c, r


@figure("3.23")
def _(f):
    f.put(A=O, B=V(20, 0))
    c1, r1 = bow(f, f["A"], f["B"], 8.4, "ACB")
    c2, r2 = bow(f, f["A"], f["B"], 5.6, "ADB")
    f["D"] = line_circle(O, polar(1, 25), c2, r2)[1]
    f["C"] = line_circle(O, polar(1, 25), c1, r1)[1]
    f.seg("AB")
    f.dash("ADC BC BD")
    f.on("C", "ACB")
    f.on("D", "ADB")
    f.gt("A:ADB", "A:ACB")


@figure("3.24")
def _(f):
    f.put(A=O, B=V(12, 0), C=V(16, 0), D=V(28, 0))
    c1, _ = bow(f, f["A"], f["B"], 5, "AEB")
    c2, _ = bow(f, f["C"], f["D"], 5, "CFD")
    f["E"] = V(6, 5)
    f["F"] = V(22, 5)
    f.seg("AB CD")
    f.eq("L:AB", "L:CD")
    f.on("E", "AEB")
    f.on("F", "CFD")


@figure("3.25")
def _(f):
    r = 10.0
    a, b, c = polar(r, 188), polar(r, 74), polar(r, 340)
    f.put(A=a, B=b, C=c)
    f.arc("ABC", O, c, a)
    f["D"], f["E"] = mid(a, b), mid(b, c)
    f["F"] = meet(f["D"], f["D"] + (b - a) * 1j, f["E"], f["E"] + (c - b) * 1j)
    f.dash("ADB BEC DF EF")
    f.arc("rest", O, a, c, "d")
    f.dash("FA")
    f.eq("L:AD", "L:DB")
    f.eq("L:BE", "L:EC")
    f.eq("A:BDF", "A:BEF", "C:90")
    f.eq("L:FA", "L:FB", "L:FC")


def pair(f, a=210, b=330, c=84, r=8.0, chords=True, lower=True):
    """The two equal circles that III. 26 to III. 29 share."""
    s = V(2 * r + 5, 0)
    f.circle("ACB AGBC", O, r)
    f.circle("DFE DKEF", s, r)
    f.put(O=O, H=s, A=polar(r, a), B=polar(r, b), C=polar(r, c))
    f.put(D=s + f["A"], E=s + f["B"], F=s + f["C"])
    if lower:
        f.put(G=V(0, -r), K=s + V(0, -r))


@figure("3.26")
def _(f):
    pair(f)
    f.seg("AOB DHE ACB DFE")
    f.dash("AB DE")
    f.way("AGB ACB AGBC", O)
    f.way("DKE DFE DKEF", f["H"])
    f.eq("A:AOB", "A:DHE")
    f.eq("A:ACB", "A:DFE")
    f.eq("A:AOB", "2*A:ACB")
    f.eq("L:AB", "L:DE")
    f.eq("L:AO", "L:DH")


@figure("3.27")
def _(f):
    pair(f)
    f["L"] = polar(8.0, 312)
    f.seg("AOB DHE ACB DFE")
    f.dash("OL")
    f.way("AB AL", O)
    f.way("DE", f["H"])
    f.eq("A:AOB", "A:DHE")
    f.eq("A:ACB", "A:DFE")
    f.gt("A:AOB", "A:AOL")


@figure("3.28")
def _(f):
    pair(f)
    f.seg("AB DE")
    f.dash("AOB DHE")
    f.way("AGB ACB AGBC", O)
    f.way("DKE DFE DKEF", f["H"])
    f.eq("L:AB", "L:DE")
    f.eq("A:AOB", "A:DHE")
    f.eq("L:AO", "L:OB", "L:DH", "L:HE")


@figure("3.29")
def _(f):
    pair(f)
    f.seg("AB DE")
    f.dash("AOB DHE")
    f.way("AGB ACB AGBC", O)
    f.way("DKE DFE DKEF", f["H"])
    f.eq("L:AB", "L:DE")
    f.eq("A:AOB", "A:DHE")


@figure("3.30")
def _(f):
    f.put(A=O, B=V(20, 0))
    c, r = bow(f, f["A"], f["B"], 7.6, "ACB")
    f["D"] = mid(f["A"], f["B"])
    f["C"] = line_circle(f["D"], f["D"] + V(0, 1), c, r)[1]
    f.dash("ADB DC AC BC")
    f.way("ACB AC BC", c)
    f.eq("L:AD", "L:DB")
    f.eq("A:ADC", "A:BDC", "C:90")
    f.eq("L:AC", "L:BC")
    f.on("C", "ACB")


@figure("3.31")
def _(f):
    r = 10.0
    f.circle("ACB", O, r)
    f.put(O=O, A=V(-r, 0), B=V(r, 0), C=polar(r, 62), D=polar(r, 26), E=polar(r, 312))
    f["F"] = beyond(f["A"], f["C"], 7)
    f.seg("AOB AC CB")
    f.dash("CF OC CE CD")
    f.way("ACE ACD", O)
    f.eq("A:ACB", "A:FCB", "C:90")
    f.eq("A:ACO", "A:OAC")
    f.eq("A:OCB", "A:CBO")
    f.eq("A:ACB", "A:BAC+A:CBA")
    f.gt("C:90", "A:ACE")
    f.gt("A:ACD", "C:90")


@figure("3.32")
def _(f):
    r = 10.0
    f.circle("ABC", O, r)
    f.put(A=V(0, -r), B=V(0, r), C=polar(r, 20), D=polar(r, 324))
    f.put(E=V(-11, -r), F=V(13, -r))
    f.seg("EAF AC")
    f.dash("AB BC CD AD")
    f.way("AC", O)
    f.eq("A:BAF", "A:ACB", "C:90")
    f.eq("A:ABC", "A:FAC")
    f.eq("A:ABC+A:CDA", "C:180")
    f.eq("A:CDA", "A:CAE")
    f.eq("A:ABC+A:CAB", "C:90")


@figure("3.33")
def _(f):
    # AB is given on a slope so that AE can lie level, as the tangent does.
    x = 42.0
    f["A"] = O
    ab = 11.0
    f["B"] = polar(ab, x)
    f["C"] = meet(O, V(0, 1), f["B"], f["B"] + f["B"] * 1j)
    f["E"] = V(13, 0)
    f["E2"] = V(-7, 0)
    f.hide("E2")
    centre = mid(f["A"], f["C"])
    r = f.L("AC") / 2
    f.circle("ABC", centre, r, "d")
    f.seg("AB")
    f.dash("E2AE AC BC")
    f.put(P=V(17.5, 0), Q=V(24, 0), R=V(17.5, 0) + polar(7, x))
    f.hide("P Q R")
    f.seg("PQ PR")
    f.word("X", V(21.4, 1.6))
    f.at(X="QPR")
    f.eq("A:BAE", "A:QPR")
    f.eq("A:CAE", "A:ABC", "C:90")
    f.eq("A:ACB", "A:QPR")
    f.on("ABC", "ABC")


@figure("3.34")
def _(f):
    r = 9.0
    x = 58.0
    f.circle("ABC", O, r)
    f.put(A=V(0, -r), D=V(12, -r))
    f["D2"] = V(-9, -r)
    f.hide("D2")
    f["C"] = line_circle(f["A"], f["A"] + polar(1, x), O, r)[1]
    f["B"] = polar(r, 106)
    f.dash("D2AD AC BA BC")
    f.put(P=V(16.4, -r), Q=V(23, -r), R=V(16.4, -r) + polar(8, x))
    f.hide("P Q R")
    f.seg("PQ PR")
    f.word("X", V(19.6, -r + 2.1))
    f.at(X="QPR")
    f.eq("A:DAC", "A:QPR", "A:ABC")


@figure("3.35")
def _(f):
    r = 10.0
    f.circle("ACBD", O, r)
    f.put(O=O, A=V(-r, 0), B=V(r, 0), E=V(4.6, 0))
    f["D"], f["C"] = line_circle(f["E"], f["E"] + V(0, 1), O, r)
    f.seg("AOEB CED")
    f.dash("OC")
    f.eq("L:CE", "L:ED")
    f.eq("A:CEO", "C:90")
    f.eq("R:AE.EB+Q:OE", "Q:OB", "Q:OC")
    f.eq("R:AE.EB", "Q:CE", "R:CE.ED")


@figure("3.35b")
def _(f):
    r = 10.0
    f.circle("ACBD", O, r)
    f.put(O=O, A=polar(r, 124), B=polar(r, 304), C=polar(r, 208), D=polar(r, 332))
    f["F"] = foot(O, f["C"], f["D"])
    f["E"] = meet(f["A"], f["B"], f["C"], f["D"])
    f.seg("AOEB CFED")
    f.dash("OF OC OD")
    f.eq("L:CF", "L:FD")
    f.eq("A:OFD", "C:90")
    f.eq("R:CE.ED+Q:FE", "Q:FD")
    f.eq("R:CE.ED+Q:OE", "Q:OD", "Q:OB")
    f.eq("R:AE.EB+Q:OE", "Q:OB")
    f.eq("R:CE.ED", "R:AE.EB")


@figure("3.35c")
def _(f):
    r = 10.0
    f.circle("ACBD", O, r)
    f["A"], f["B"] = polar(r, 172), polar(r, 300)
    f["C"], f["D"] = polar(r, 236), polar(r, 4)
    f["E"] = meet(f["A"], f["B"], f["C"], f["D"])
    f["G"], f["F"] = line_circle(f["E"], O, O, r)
    f.seg("AEB CED")
    f.dash("FEG")
    f.eq("R:FE.EG", "R:AE.EB", "R:CE.ED")
    f.eq("L:FG", f"2*C:{r}")


@figure("3.36")
def _(f):
    r = 9.0
    f.circle("ATB", O, r)
    f.put(O=O, A=V(-r, 0), B=V(r, 0), P=V(18, 0))
    f["T"] = max(tangent(f["P"], O, r), key=lambda q: q.y)
    f.seg("AOBP PT")
    f.dash("OT")
    f.eq("A:OTP", "C:90")
    f.eq("R:AP.BP+Q:OB", "Q:OP", "Q:OT+Q:PT")
    f.eq("R:AP.BP", "Q:PT")


@figure("3.36b")
def _(f):
    r = 9.0
    f.circle("ATB", O, r)
    f.put(O=O, P=V(18, 0), A=polar(r, 124))
    f["B"] = line_circle(f["P"], f["A"], O, r)[0]
    f["C"] = foot(O, f["A"], f["B"])
    f["T"] = max(tangent(f["P"], O, r), key=lambda q: q.y)
    f.seg("ACBP PT")
    f.dash("OC OT OB OP")
    f.eq("L:AC", "L:CB")
    f.eq("A:OCP", "A:OTP", "C:90")
    f.eq("R:AP.BP+Q:CB", "Q:CP")
    f.eq("R:AP.BP+Q:OB", "Q:OP", "Q:OT+Q:PT")
    f.eq("R:AP.BP", "Q:PT")


@figure("3.37")
def _(f):
    r = 9.0
    f.circle("ATBQ", O, r)
    f.put(O=O, P=V(18, 0), A=polar(r, 146))
    f["B"] = line_circle(f["P"], f["A"], O, r)[0]
    f["T"], f["Q"] = sorted(tangent(f["P"], O, r), key=lambda q: -q.y)
    f.seg("ABP PT")
    f.dash("PQ OP OQ OT")
    f.eq("R:AP.BP", "Q:PT", "Q:PQ")
    f.eq("L:PT", "L:PQ")
    f.eq("L:OT", "L:OQ")
    f.eq("A:OTP", "A:OQP", "C:90")
