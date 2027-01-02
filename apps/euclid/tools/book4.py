"""The figures of Book IV: figures in circles and circles in figures."""

from plane import *

O = V(0, 0)


@figure("4.1")
def _(f):
    r, d = 8.4, 7.2
    f.circle("ABC", O, r)
    f.put(A=V(-r, 0), C=V(r, 0))
    f["E"] = cut(f["A"], f["C"], d)
    f.circle("EBF", f["A"], d, "d")
    f["B"], f["F"] = circles(f["A"], d, O, r)
    f.put(D=V(-20, -d / 2), D2=V(-20, d / 2))
    f.hide("D D2")
    f.seg("DD2")
    f.word("D", V(-21.4, 0))
    f.seg("AB")
    f.dash("AEC")
    f.eq("L:AB", "L:AE", "L:DD2")
    f.on("ABC", "ABC")
    f.on("EBF", "EBF")


@figure("4.2")
def _(f):
    r = 8.0
    f.circle("ABC", O, r)
    # The given triangle first; its angles are then carried to A.
    f.put(E=V(14, 4.2), F=V(25.4, 6.0), D=V(19.6, -6.0))
    f.poly("DEF")
    f.at(E="DEF", F="DFE", D="EDF")
    e, x = angle(f["D"], f["E"], f["F"]), angle(f["D"], f["F"], f["E"])
    f.put(A=V(0, -r), G=V(-10, -r), H=V(10, -r))
    f["C"] = line_circle(f["A"], f["A"] + polar(1, e), O, r)[1]
    f["B"] = line_circle(f["A"], f["A"] + polar(1, 180 - x), O, r)[1]
    f.dash("GAH AC AB BC")
    f.eq("A:HAC", "A:DEF", "A:ABC")
    f.eq("A:GAB", "A:DFE", "A:ACB")
    f.eq("A:EDF", "A:BAC")


@figure("4.3")
def _(f):
    r = 4.6
    f.circle("ABC", O, r)
    f.put(E=V(14, -r), D=V(20, -r))
    f["F"] = V(18.6, 4.4)
    f["G"], f["H"] = V(11, -r), V(23, -r)
    f.poly("DEF")
    f.dash("GE DH")
    f.at(D="EDF", E="DEF", F="DFE")
    out_e, out_d = angle(f["G"], f["E"], f["F"]), angle(f["H"], f["D"], f["F"])
    f.put(O=O, A=V(0, -r))
    f["B"] = turn(f["A"], O, -out_e)
    f["C"] = turn(f["A"], O, out_d)

    def touch(one, two):
        return meet(one, one + one * 1j, two, two + two * 1j)

    f["M"], f["L"], f["N"] = touch(f["A"], f["B"]), touch(f["A"], f["C"]), touch(f["B"], f["C"])
    f.dash("OA OB OC MAL MBN LCN")
    f.eq("A:AOB", "A:GEF")
    f.eq("A:AOC", "A:HDF")
    f.eq("A:OAM", "A:OBM", "A:OCL", "C:90")
    f.eq("A:AOB+A:AMB", "C:180", "A:GEF+A:FED")
    f.eq("A:AMB", "A:FED")
    f.eq("A:ALC", "A:EDF")
    f.eq("A:BNC", "A:DFE")


@figure("4.4")
def _(f):
    f.put(A=O, B=V(17, 0), C=V(11.4, 13.4))
    a, b, c = f["A"], f["B"], f["C"]
    f["O"] = meet(
        a, a + polar(1, angle(b, a, c) / 2), b, b + polar(1, 180 - angle(a, b, c) / 2)
    )
    f["D"], f["E"], f["F"] = foot(f["O"], b, c), foot(f["O"], a, b), foot(f["O"], a, c)
    f.circle("DEF", f["O"], f.L("OE"), "d")
    f.seg("AEB BDC AFC")
    f.dash("AO BO OD OE OF")
    f.at(A="BAC", B="ABC")
    f.eq("A:OAE", "A:OAF")
    f.eq("A:OBE", "A:OBD")
    f.eq("A:AEO", "A:AFO", "A:BDO", "C:90")
    f.eq("L:OD", "L:OE", "L:OF")


@figure("4.5")
def _(f):
    f.put(A=O, B=V(16, 0), C=V(11.2, 12.6))
    f["D"], f["E"] = mid(f["B"], f["C"]), mid(f["A"], f["C"])
    f["O"] = meet(
        f["D"],
        f["D"] + (f["C"] - f["B"]) * 1j,
        f["E"],
        f["E"] + (f["C"] - f["A"]) * 1j,
    )
    f.circle("ABC", f["O"], f.L("OA"), "d")
    f.seg("AB BDC AEC")
    f.dash("DO EO OA OB OC")
    f.eq("L:BD", "L:CD")
    f.eq("A:BDO", "A:CDO", "A:AEO", "C:90")
    f.eq("L:OA", "L:OB", "L:OC")


def square_in_circle(f, r=10.0):
    f.put(O=O, A=V(-r, 0), B=V(0, r), C=V(r, 0), D=V(0, -r))


@figure("4.6")
def _(f):
    f.circle("ABCD", O, 10)
    square_in_circle(f)
    f.dash("AOC BOD")
    f.seg("ABCDA")
    f.eq("L:AB", "L:BC", "L:CD", "L:DA")
    f.eq("A:ABC", "A:BCD", "A:CDA", "A:DAB", "C:90")
    f.eq("A:AOB", "C:90")


def square_about_circle(f):
    r = 10.0
    square_in_circle(f, r)
    f.put(E=V(-r, r), F=V(r, r), G=V(r, -r), H=V(-r, -r))
    f.fill(AOBE="AOBE", BC="BOCF", CD="CODG", DA="DOAH")
    f.eq("A:EAO", "A:BOC", "A:AOB", "C:90")
    f.eq("L:HE", "L:EF", "L:FG", "L:GH")
    f.eq("L:AO", "L:EB", "L:OB", "L:OC", "L:OD")
    f.par("AE", "OB")
    f.par("EB", "AO")


@figure("4.7")
def _(f):
    f.circle("ABCD", O, 10)
    square_about_circle(f)
    f.dash("AOC BOD HAEBFCGDH")


@figure("4.8")
def _(f):
    f.circle("ABCD", O, 10, "d")
    square_about_circle(f)
    f.dash("AOC BOD")
    f.seg("HAEBFCGDH")


@figure("4.9")
def _(f):
    f.circle("ABCD", O, 10, "d")
    square_in_circle(f)
    f.dash("AOC BOD")
    f.seg("ABCDA")
    f.eq("A:BAO", "A:ABO", "C:45")
    f.eq("L:OA", "L:OB", "L:OC", "L:OD")


@figure("4.10")
def _(f):
    ab = 12.0
    # II. 11 divides the line so that AB.BC is the square on AC.
    ac = math.sqrt(ab * ab + ab * ab / 4) - ab / 2
    f["A"] = O
    f["B"] = polar(ab, 238)
    f["C"] = cut(O, f["B"], ac)
    f["D"] = turn(f["B"], O, 2 * math.degrees(math.asin(ac / 2 / ab)))
    f.arcdeg("BDE", O, ab, 205, 135, "d")
    a, c, d = f["A"], f["C"], f["D"]
    m, n = mid(a, c), mid(a, d)
    centre = meet(m, m + (c - a) * 1j, n, n + (d - a) * 1j)
    r = dist(centre, a)
    f.circle("CDE ACD", centre, r, "d")
    f["E"] = max(circles(O, ab, centre, r), key=lambda q: dist(q, d))
    f.seg("ACB")
    f.dash("BD AD CD")
    f.at(A="BAD")
    f.eq("R:AB.BC", "Q:AC", "Q:BD")
    f.eq("L:BD", "L:AC", "L:CD")
    f.eq("A:BDC", "A:BAD", "A:CDA")
    f.eq("A:BDA", "A:ABD", "A:BCD", "2*A:BAD")
    f.on("BDE", "BDE")
    f.on("ACDE", "CDE")


def five(names, r=10.0, start=90, step=72):
    return {n: polar(r, start + step * k) for k, n in enumerate(names)}


@figure("4.11")
def _(f):
    f.circle("ABCDE", O, 10)
    f.put(**five("DEABC"))
    f.dash("DAB DB AC BE")
    f.seg("AEDCBA")
    f.way("AB DE BCD ABCD BCDE", O)
    f.eq("A:BAD", "A:ABD", "2*A:ADB")
    f.eq("A:BAC", "A:CAD", "A:ADB", "A:DBE", "A:EBA")
    f.eq("L:AB", "L:BC", "L:CD", "L:DE", "L:EA")
    f.eq("A:AED", "A:BAE", "A:ABC", "A:BCD", "A:CDE")


@figure("4.12")
def _(f):
    r = 10.0
    f.circle("ABCDE", O, r)
    f["O"] = O
    f.put(**five("ABCDE", r, 270))
    out = r / math.cos(math.radians(36))
    f.put(**five("GHIJF", out, 270 + 36))
    f.dash("FAGBHCIDJEF OE OA OB OF OG")
    f.way("AE AB", O)
    f.eq("A:OAF", "A:OEF", "A:OBG", "C:90")
    f.eq("A:AOE", "A:AOB")
    f.eq("A:AFE", "A:AGB", "A:GHI", "A:HIJ", "A:IJF")
    f.eq("A:AFO", "A:EFO", "A:AGO")
    f.eq("L:AF", "L:AG", "L:EF")
    f.eq("L:GF", "L:JF", "L:GH", "L:HI", "L:IJ")


@figure("4.13")
def _(f):
    r = 10.0
    out = r / math.cos(math.radians(36))
    f["O"] = O
    # A, B, C, D, E run clockwise from the lower right, as in the edition.
    corners = {n: polar(out, 306 - 72 * k) for k, n in enumerate("ABCDE")}
    f.put(**corners)
    feet = {n: polar(r, 270 - 72 * k) for k, n in enumerate("FGHIJ")}
    f.put(**feet)
    f.circle("FGHIJ", O, r, "d")
    f.seg("AFBGCHDIEJA")
    f.dash("AO BO CO DO EO OF OG OH OI OJ")
    f.at(A="BAE", B="ABC", D="CDE", E="DEA", F="OFB", G="OGB")
    f.eq("A:ABO", "A:CBO", "A:BAO", "A:BCO")
    f.eq("A:OFB", "A:OGB", "C:90")
    f.eq("L:OF", "L:OG", "L:OH", "L:OI", "L:OJ")
    f.eq("L:AB", "L:BC", "L:CD", "L:DE", "L:EA")


@figure("4.14")
def _(f):
    f.circle("ABCDE", O, 10, "d")
    f["O"] = O
    f.put(**five("DCBAE"))
    f.seg("ABCDEA")
    f.dash("AO BO CO DO EO")
    f.at(A="BAE", B="ABC")
    f.eq("A:ABO", "A:CBO", "A:BAO", "A:BCO")
    f.eq("A:BAE", "A:BCD", "A:ABC")
    f.eq("L:OA", "L:OB", "L:OC", "L:OD", "L:OE")
    f.eq("L:AB", "L:BC", "L:CD", "L:DE", "L:EA")


@figure("4.15")
def _(f):
    r = 8.0
    f.circle("ABCDEF", O, r)
    f.put(O=O, A=V(r, 0))
    f.circle("OBF", f["A"], r, "d")
    f["F"], f["B"] = sorted(circles(O, r, f["A"], r), key=lambda q: q.y)
    f.put(D=-f["A"], E=-f["B"], C=-f["F"])
    f.dash("AOD BOE FOC")
    f.seg("ABCDEFA")
    f.way("AF ED ABCD FABCD ABCDE", O)
    f.fill(ABCDEF="ABCDEF")
    f.eq("L:AB", "L:BC", "L:CD", "L:DE", "L:EF", "L:FA", "L:AO")
    f.eq("A:AOB", "A:AOF", "A:EOF", "A:BOC", "A:COD", "A:DOE", "C:60")
    f.eq("A:DEF", "A:EFA", "A:FAB", "A:ABC", "C:120")
    f.on("OBF", "OBF")


@figure("4.16")
def _(f):
    r = 10.0
    f.circle("ABCDE", O, r)
    f.put(**five("ABCDE"))
    f.put(G=polar(r, 210), H=polar(r, 330))
    f.dash("ABCDEA AGHA")
    f.seg("CG")
    f.way("ABC ABG GC", O)
    f.fill(ABCDE="ABCDE")
    f.eq("L:AB", "L:BC", "L:CD", "L:DE", "L:EA")
    f.eq("L:AG", "L:GH", "L:HA")
    # Twice the angle at the circumference is the angle at the centre, and a
    # fifteenth part of four right angles is 24 degrees.
    f.eq("2*A:CAG", "C:24")
