"""The figures of Book I, each built the way its proposition builds it."""

from plane import *

O = V(0, 0)


@figure("1.1")
def _(f):
    f.put(A=O, B=V(10, 0))
    f["C"] = circles(f["A"], 10, f["B"], 10)[0]
    f.circle("BCD", f["A"], 10, "d")
    f.circle("ACE", f["B"], 10, "d")
    f["D"], f["E"] = V(-10, 0), V(20, 0)
    f.seg("AB CA CB")
    f.eq("L:AB", "L:BC", "L:CA")
    f.on("BCD", "BCD")
    f.on("ACE", "ACE")


@figure("1.2")
def _(f):
    f.put(B=O, A=V(5.2, 3.4))
    f["C"] = V(-8, 0)
    r = f.L("BC")
    f["D"] = apex(f["A"], f["B"], left=False)
    if f["D"].y < f["B"].y:
        raise ValueError("the triangle fell on the wrong side")
    f["E"] = beyond(f["D"], f["B"], r)
    big = f.L("DE")
    f["F"] = cut(f["D"], f["A"], big)
    f["H"] = polar(r, 75)
    f["G"] = f["D"] + polar(big, 140)
    f.circle("ECH", f["B"], r, "d")
    f.circle("EFG", f["D"], big, "d")
    f.seg("BC AF")
    f.dash("AB DB BE DA")
    f.eq("L:AB", "L:BD", "L:DA")
    f.eq("L:DF", "L:DE")
    f.eq("L:AF", "L:BE", "L:BC")
    f.on("ECH", "ECH")
    f.on("EFG", "EFG")


@figure("1.3")
def _(f):
    f.put(A=O, B=V(15, 0))
    f["D"] = polar(9, 48)
    f["E"] = V(9, 0)
    f["F"] = polar(9, 100)
    f["C"], f["C2"] = V(-14, -4.5), V(-14, 4.5)
    f.hide("C C2")
    f.word("C", V(-15.4, 0))
    f.circle("EDF", O, 9, "d")
    f.seg("AB CC2")
    f.dash("AD")
    f.eq("L:AE", "L:CC2", "L:AD")
    f.on("EDF", "EDF")


def two_triangles(f, base=9.0, ab=8.0, ac=10.0, gap=5.0, second=None):
    """Two triangles side by side, ABC and DEF, sides given."""
    f.put(B=O, C=V(base, 0))
    f["A"] = triangle(f["B"], f["C"], ab, ac)
    x = base + gap
    b2, ab2, ac2 = second or (base, ab, ac)
    f.put(E=V(x, 0), F=V(x + b2, 0))
    f["D"] = triangle(f["E"], f["F"], ab2, ac2)


@figure("1.4")
def _(f):
    two_triangles(f, 9, 8, 10)
    f.poly("ABC")
    f.poly("DEF")
    f.at(A="BAC", B="ABC", C="ACB", D="EDF", E="DEF", F="DFE")
    f.eq("L:AB", "L:DE")
    f.eq("L:AC", "L:DF")
    f.eq("A:BAC", "A:EDF")
    f.eq("L:BC", "L:EF")
    f.eq("A:ABC", "A:DEF")
    f.eq("A:ACB", "A:DFE")
    f.eq("P:ABC", "P:DEF")


@figure("1.5")
def _(f):
    f["A"] = V(0, 0)
    legs = 9
    f["B"], f["C"] = polar(legs, -112), polar(legs, -68)
    f["F"], f["G"] = cut(O, f["B"], 14), cut(O, f["C"], 14)
    f["D"], f["E"] = cut(O, f["B"], 17.5), cut(O, f["C"], 17.5)
    f.seg("ABFD ACGE BC")
    f.dash("BG CF")
    f.eq("L:AB", "L:AC")
    f.eq("L:AF", "L:AG")
    f.eq("L:BF", "L:CG")
    f.eq("L:FC", "L:GB")
    f.eq("A:ABC", "A:ACB")
    f.eq("A:DBC", "A:ECB")
    f.eq("A:FBC", "A:GCB")
    f.eq("A:AFC", "A:AGB")
    f.eq("A:ACF", "A:ABG")
    f.eq("A:BFC", "A:CGB")
    f.eq("A:FCB", "A:GBC")


@figure("1.6")
def _(f):
    f.put(B=O, C=V(9, 0))
    f["A"] = triangle(f["B"], f["C"], 11, 11)
    # The proof supposes AB the greater and cuts BD equal to AC; since the
    # sides are in truth equal, D is drawn short of A to have somewhere to be.
    f["D"] = between(f["B"], f["A"], 0.74)
    f.poly("ABC")
    f.seg("BDA")
    f.dash("CD")
    f.at(B="ABC", C="ACB")
    f.eq("A:ABC", "A:ACB")
    f.eq("L:AB", "L:AC")
    f.gt("P:ACB", "P:DBC")


@figure("1.7")
def _(f):
    f.put(A=O, B=V(10, 0))
    f["C"] = polar(13, 36)
    f["D"] = polar(13, 66)
    f.poly("ACB")
    f.poly("ADB")
    f.dash("CD")
    f.eq("L:AC", "L:AD")
    f.eq("A:ACD", "A:ADC")
    f.gt("A:ADC", "A:BDC")
    f.gt("A:BCD", "A:BDC")
    f.gt("L:BD", "L:BC")


@figure("1.7b")
def _(f):
    f.put(A=O, B=V(17, 0))
    f["C"] = polar(10, 47)
    f["D"] = polar(10, 16)
    f["E"] = cut(O, f["C"], 15)
    f["F"] = cut(O, f["D"], 15)
    f.poly("ACB")
    f.poly("ADB")
    f.dash("CD CE DF")
    f.eq("L:AC", "L:AD")
    f.eq("A:ECD", "A:FDC")
    f.gt("A:ECD", "A:BCD")
    f.gt("A:BDC", "A:BCD")
    f.gt("L:BC", "L:BD")


@figure("1.8")
def _(f):
    two_triangles(f, 9, 9, 10, gap=6)
    f["G"] = f["D"] + V(2.4, -0.9)
    f.poly("ABC")
    f.poly("DEF")
    f.dash("EGF")
    f.at(A="BAC", B="ABC", C="ACB", D="EDF", E="DEF", F="DFE")
    f.eq("L:AB", "L:DE")
    f.eq("L:AC", "L:DF")
    f.eq("L:BC", "L:EF")
    f.eq("A:BAC", "A:EDF")
    f.eq("A:ABC", "A:DEF")
    f.eq("A:ACB", "A:DFE")
    f.eq("P:ABC", "P:DEF")


@figure("1.9")
def _(f):
    f["A"] = O
    f["D"], f["E"] = polar(9, -112), polar(9, -64)
    f["B"], f["C"] = cut(O, f["D"], 16.5), cut(O, f["E"], 16.5)
    f["F"] = apex(f["D"], f["E"], left=False)
    f.seg("ADB AEC AF")
    f.dash("DE DF EF")
    f.eq("L:AD", "L:AE")
    f.eq("L:DE", "L:EF", "L:FD")
    f.eq("A:DAF", "A:EAF")
    f.eq("A:BAF", "A:CAF")


@figure("1.10")
def _(f):
    f.put(A=O, B=V(12, 0))
    f["C"] = apex(f["A"], f["B"])
    # The bisector of the angle at C, by the construction of I. 9.
    one, two = cut(f["C"], f["A"], 5), cut(f["C"], f["B"], 5)
    f["D"] = meet(f["C"], apex(one, two, left=False), f["A"], f["B"])
    f.seg("ADB")
    f.dash("AC CB CD")
    f.eq("L:AC", "L:CB", "L:AB")
    f.eq("A:ACD", "A:BCD")
    f.eq("L:AD", "L:DB")


@figure("1.11")
def _(f):
    f.put(A=O, B=V(20, 0), C=V(9, 0))
    f["D"] = V(4, 0)
    f["E"] = beyond(f["D"], f["C"], f.L("CD"))
    f["F"] = apex(f["D"], f["E"])
    f.seg("ADCEB CF")
    f.dash("DF EF")
    f.eq("L:CD", "L:CE")
    f.eq("L:DF", "L:EF", "L:DE")
    f.eq("A:DCF", "A:ECF", "C:90")


@figure("1.12")
def _(f):
    f.put(A=V(-11, 0), B=V(11, 0), C=V(0, 7))
    f["D"] = f["C"] + polar(9.4, -72)
    r = f.L("CD")
    f["F"], f["G"] = line_circle(f["A"], f["B"], f["C"], r)
    f["H"] = mid(f["F"], f["G"])
    f.arcdeg("FDG", f["C"], r, 205, 130, "d")
    f.seg("AFHGB CH")
    f.dash("CF CG")
    f.eq("L:CF", "L:CG", "L:CD")
    f.eq("L:FH", "L:GH")
    f.eq("A:CHF", "A:CHG", "C:90")
    f.on("FDG", "FDG")


@figure("1.13")
def _(f):
    f.put(C=V(-7, 0), B=O, D=V(7, 0), A=V(0, 9))
    f.seg("CBD AB")
    f.word("Fig. 1", V(0, -3.4))
    f.put(C2=V(12, 0), B2=V(19, 0), D2=V(26, 0))
    f["A2"] = f["B2"] + polar(9.2, 66)
    f["E2"] = f["B2"] + V(0, 9)
    f.seg("C2B2D2 A2B2")
    f.dash("B2E2")
    f.word("Fig. 2", V(19, -3.4))
    f.eq("A:ABC", "A:ABD", "C:90")
    f.eq("A:C2B2E2", "A:E2B2D2", "C:90")
    f.eq("A:C2B2A2", "A:C2B2E2+A:E2B2A2")
    f.eq("A:C2B2E2+A:E2B2D2", "A:C2B2E2+A:E2B2A2+A:A2B2D2")
    f.eq("A:C2B2A2+A:A2B2D2", "C:180")


@figure("1.14")
def _(f):
    f.put(C=V(-9, 0), B=O, D=V(11, 0))
    f["A"] = polar(10, 76)
    f["E"] = polar(11, 14)
    f.seg("CB BA BD")
    f.dash("BE")
    f.eq("A:CBA+A:ABD", "C:180")
    f.gt("A:ABD", "A:ABE")


@figure("1.15")
def _(f):
    f["E"] = O
    f["A"], f["B"] = polar(9, 152), polar(9, -28)
    f["C"], f["D"] = polar(9, 36), polar(9, 216)
    f.seg("AEB CED")
    f.eq("A:CEA", "A:DEB")
    f.eq("A:BEC", "A:AED")
    f.eq("A:CEA+A:AED", "C:180")
    f.eq("A:BEC+A:CEA", "C:180")


@figure("1.16")
def _(f):
    f.put(B=O, C=V(10, 0), D=V(17, 0), A=V(6.6, 11))
    f["E"] = mid(f["A"], f["C"])
    f["F"] = beyond(f["B"], f["E"], f.L("BE"))
    f["G"] = beyond(f["A"], f["C"], 6)
    f.seg("AB BCD AEC")
    f.dash("BEF CF CG")
    f.at(A="BAC", B="ABC")
    f.eq("L:AE", "L:EC")
    f.eq("L:BE", "L:EF")
    f.eq("A:CEF", "A:AEB")
    f.eq("A:ECF", "A:EAB")
    f.gt("A:ACD", "A:ECF")
    f.gt("A:ACD", "A:BAC")
    f.eq("A:BCG", "A:ACD")
    f.gt("A:BCG", "A:ABC")
    f.eq("P:BCF", "P:ABC")


@figure("1.17")
def _(f):
    f.put(B=O, C=V(10, 0), D=V(17, 0), A=V(6.2, 10.5))
    f.poly("ABC")
    f.seg("CD")
    f.at(A="BAC", B="ABC", C="ACB")
    f.gt("A:ACD", "A:ABC")
    f.eq("A:ACD+A:ACB", "C:180")
    f.gt("C:180", "A:ABC+A:ACB")
    f.gt("C:180", "A:ABC+A:BAC")
    f.gt("C:180", "A:BAC+A:ACB")


@figure("1.18")
def _(f):
    f.put(C=O, B=V(16, 0))
    f["A"] = triangle(f["C"], f["B"], 14, 9.5)
    f["D"] = cut(f["A"], f["C"], f.L("AB"))
    f.poly("ABC")
    f.seg("ADC")
    f.dash("BD")
    f.eq("L:AD", "L:AB")
    f.gt("L:AC", "L:AB")
    f.eq("A:ADB", "A:ABD")
    f.gt("A:ADB", "A:ACB")
    f.gt("A:ABC", "A:ACB")


@figure("1.19")
def _(f):
    f.put(C=O, B=V(15, 0))
    f["A"] = triangle(f["C"], f["B"], 14, 10)
    f.poly("ABC")
    f.at(B="ABC", C="ACB")
    f.gt("A:ABC", "A:ACB")
    f.gt("L:AC", "L:AB")


@figure("1.20")
def _(f):
    f.put(B=O, C=V(12, 0))
    f["A"] = triangle(f["B"], f["C"], 11.5, 7.2)
    f["D"] = beyond(f["B"], f["A"], f.L("AC"))
    f.poly("ABC")
    f.dash("AD CD")
    f.seg("BA")
    f.eq("L:AD", "L:AC")
    f.eq("A:ACD", "A:ADC")
    f.gt("A:BCD", "A:BDC")
    f.gt("L:BD", "L:BC")
    f.eq("L:BD", "L:BA+L:AC")
    f.gt("L:BA+L:AC", "L:BC")


@figure("1.21")
def _(f):
    f.put(B=O, C=V(15, 0), A=V(9.6, 12))
    f["D"] = V(8.6, 5)
    f["E"] = meet(f["B"], f["D"], f["A"], f["C"])
    f.seg("AB BC AEC BD DC")
    f.dash("DE")
    f.gt("L:BA+L:AE", "L:BE")
    f.gt("L:BA+L:AC", "L:BE+L:EC")
    f.gt("L:DE+L:EC", "L:DC")
    f.gt("L:BE+L:EC", "L:BD+L:DC")
    f.gt("L:BA+L:AC", "L:BD+L:DC")
    f.gt("A:BDC", "A:BEC")
    f.gt("A:BEC", "A:BAC")


@figure("1.22")
def _(f):
    a, b, c = 8.0, 6.4, 5.4
    f.put(D=O, E=V(22.6, 0), F=V(a, 0), G=V(a + b, 0), H=V(a + b + c, 0))
    f["K"], f["L"] = circles(f["F"], a, f["G"], c)
    f.circle("KDL", f["F"], a, "d")
    f.circle("KHL", f["G"], c, "d")
    f.seg("DFGHE KF KG")
    for k, (name, length) in enumerate((("A", a), ("B", b), ("C", c))):
        y = 4.4 - 4.4 * k
        one, two = f"{name}", f"{name}2"
        f.put(**{one: V(-13, y), two: V(-13 + length, y)})
        f.hide(one + two)
        f.word(name, V(-14.6, y))
        f.seg(one + two)
    f.eq("L:FK", "L:FD", "L:AA2")
    f.eq("L:GK", "L:GH", "L:CC2")
    f.eq("L:FG", "L:BB2")
    f.on("KDL", "KDL")
    f.on("KHL", "KHL")


@figure("1.23")
def _(f):
    f["E"] = V(17, 0)
    f["D"] = f["E"] + V(8.4, 0)
    f["F"] = f["E"] + polar(9.2, 47)
    f["D2"], f["F2"] = beyond(f["E"], f["D"], 3.2), beyond(f["E"], f["F"], 3.2)
    f.hide("D2 F2")
    f.seg("ED ED2 EF EF2")
    f.dash("DF")
    f["A"] = O
    f["B"] = V(f.L("ED"), 0)
    f["C"] = triangle(f["A"], f["B"], f.L("EF"), f.L("FD"))
    f["B2"] = V(12, 0)
    f.hide("B2")
    f.seg("AB BB2")
    f.dash("AC CB")
    f.eq("L:AB", "L:ED")
    f.eq("L:AC", "L:EF")
    f.eq("L:CB", "L:FD")
    f.eq("A:BAC", "A:DEF")


@figure("1.24")
def _(f):
    f.put(A=V(0, 10), B=O)
    f["C"] = V(11.4, 0)
    ac = f.L("AC")
    want = 30.0
    f["H"] = f["A"] + polar(ac, -90 + want)
    f["G"] = meet(f["A"], f["H"], f["B"], f["C"])
    f.seg("AB AC BGC")
    f.dash("AGH BH CH")
    f.put(D=V(17, 10), E=V(17, 0))
    f["F"] = f["D"] + polar(ac, -90 + want)
    f.poly("DEF")
    f.eq("L:AB", "L:DE")
    f.eq("L:AC", "L:DF", "L:AH")
    f.eq("A:BAG", "A:EDF", "A:BAH")
    f.gt("A:BAC", "A:EDF")
    f.gt("L:AC", "L:AG")
    f.eq("L:BH", "L:EF")
    f.eq("A:ACH", "A:AHC")
    f.gt("A:ACH", "A:BCH")
    f.gt("A:BHC", "A:BCH")
    f.gt("L:BC", "L:BH")
    f.gt("L:BC", "L:EF")


@figure("1.25")
def _(f):
    f.put(A=V(0, 9), B=O, C=V(10.4, 0))
    f.poly("ABC")
    ac = f.L("AC")
    f.put(D=V(16, 9), E=V(16, 0))
    f["F"] = f["D"] + polar(ac, -57)
    f.poly("DEF")
    f.at(A="BAC", D="EDF")
    f.eq("L:AB", "L:DE")
    f.eq("L:AC", "L:DF")
    f.gt("L:BC", "L:EF")
    f.gt("A:BAC", "A:EDF")


@figure("1.26")
def _(f):
    two_triangles(f, 9, 10, 12.4, gap=5)
    f["G"] = between(f["E"], f["D"], 0.72)
    f.poly("ABC")
    f.poly("DEF")
    f.seg("EGD")
    f.dash("GF")
    f.at(B="ABC", C="ACB", E="DEF", F="DFE")
    f.eq("A:ABC", "A:DEF", "A:GEF")
    f.eq("A:ACB", "A:DFE")
    f.eq("L:BC", "L:EF")
    f.eq("L:AB", "L:DE")
    f.eq("L:AC", "L:DF")
    f.eq("A:BAC", "A:EDF")
    f.gt("A:DFE", "A:GFE")


@figure("1.26b")
def _(f):
    two_triangles(f, 9, 10, 12.4, gap=5)
    f["G"] = V(6.6, 0)
    f.poly("ABC")
    f.seg("BGC")
    f.poly("DEF")
    f.dash("AG")
    f.eq("A:ABC", "A:DEF", "A:ABG")
    f.eq("A:ACB", "A:DFE")
    f.eq("L:AB", "L:DE")
    f.eq("L:BC", "L:EF")
    f.eq("L:AC", "L:DF")
    f.gt("A:AGB", "A:ACB")


@figure("1.27")
def _(f):
    f.put(A=V(-9, 5), E=V(0, 5), B=V(8, 5), C=V(-9, 0), F=V(-0.9, 0), D=V(8, 0))
    f["E2"], f["F2"] = beyond(f["F"], f["E"], 3), beyond(f["E"], f["F"], 3)
    f.hide("E2 F2")
    f["G"] = V(15.5, 2.5)
    f.seg("AEB CFD E2EFF2")
    f.dash("BG DG")
    f.fill(EGF="EBGDF")
    f.par("AB", "CD")
    f.eq("A:AEF", "A:EFD")


def transversal(f, y, tilt=86.0, reach=9.0, out=4.0):
    """Parallels at the heights y, crossed by one line through the origin."""
    points = [V(h / math.tan(math.radians(tilt)), h) for h in y]
    return points


@figure("1.28")
def _(f):
    g, h = transversal(f, (6, 0), 78)
    f.put(G=g, H=h, A=V(-9, 6), B=V(11, 6), C=V(-9, 0), D=V(11, 0))
    f["E"], f["F"] = beyond(h, g, 4), beyond(g, h, 4)
    f.seg("AGB CHD EGHF")
    f.par("AB", "CD")
    f.eq("A:EGB", "A:GHD", "A:AGH")
    f.eq("A:BGH+A:GHD", "C:180")
    f.eq("A:AGH+A:BGH", "C:180")


@figure("1.29")
def _(f):
    g, h = transversal(f, (6, 0), 78)
    f.put(G=g, H=h, A=V(-9, 6), B=V(11, 6), C=V(-9, 0), D=V(11, 0))
    f["E"], f["F"] = beyond(h, g, 4), beyond(g, h, 4)
    f.seg("AGB CHD EGHF")
    f.par("AB", "CD")
    f.eq("A:AGH", "A:GHD", "A:EGB")
    f.eq("A:BGH+A:GHD", "C:180")


@figure("1.30")
def _(f):
    g, h, k = transversal(f, (10, 5.6, 0), 78)
    f.put(G=g, H=h, K=k)
    f.put(A=V(-9, 10), B=V(12, 10), E=V(-9, 5.6), F=V(12, 5.6), C=V(-9, 0), D=V(12, 0))
    f.put(X=beyond(k, g, 2.6), Y=beyond(g, k, 2.6))
    f.hide("X Y")
    f.seg("AGB EHF CKD XGHKY")
    f.par("AB", "EF", "CD")
    f.eq("A:AGH", "A:GHF", "A:HKD", "A:GKD", "A:AGK")


@figure("1.31")
def _(f):
    f.put(A=O, B=V(18, 0), D=V(7, 0), C=V(9.6, 7.4))
    f["E"] = f["C"] + V(9, 0)
    f["E2"] = f["C"] - V(9, 0)
    f.hide("E2")
    f.seg("ADB E2CE")
    f.dash("CD")
    f.par("CE", "AB")
    f.eq("A:DCE", "A:ADC")


@figure("1.32")
def _(f):
    f.put(A=O, B=V(9, 0), D=V(17, 0), C=V(5.6, 10.4))
    f["E"] = f["B"] + (f["C"] - f["A"]) * 0.92
    f.poly("ABC")
    f.seg("BD")
    f.dash("BE")
    f.at(A="BAC", C="ACB")
    f.par("BE", "AC")
    f.eq("A:EBC", "A:ACB")
    f.eq("A:EBD", "A:BAC")
    f.eq("A:CBD", "A:ACB+A:BAC")
    f.eq("A:CBD+A:ABC", "C:180")
    f.eq("A:ACB+A:BAC+A:ABC", "C:180")


def slanted(f, wide=13.0, tall=8.4, lean=2.6):
    """The parallelogram of I. 33 and I. 34, lettered A B over C D."""
    f.put(C=O, D=V(wide, 0), A=V(lean, tall), B=V(wide + lean, tall))


@figure("1.33")
def _(f):
    slanted(f)
    f.seg("AB CD AC BD")
    f.dash("BC")
    f.par("AB", "CD")
    f.eq("L:AB", "L:CD")
    f.eq("A:ABC", "A:DCB")
    f.eq("L:AC", "L:BD")
    f.eq("A:ACB", "A:CBD")
    f.par("AC", "BD")


@figure("1.34")
def _(f):
    slanted(f)
    f.seg("AB CD AC BD")
    f.dash("BC")
    f.at(A="BAC", D="BDC", B="ABD", C="ACD")
    f.par("AB", "CD")
    f.par("AC", "BD")
    f.eq("A:ABC", "A:BCD")
    f.eq("A:ACB", "A:CBD")
    f.eq("L:AB", "L:CD")
    f.eq("L:AC", "L:BD")
    f.eq("A:BAC", "A:BDC")
    f.eq("P:ABC", "P:BDC")
    f.eq("A:ACD", "A:ABD")


@figure("1.35")
def _(f):
    f.put(B=O, C=V(9, 0), A=V(1, 8), D=V(10, 8))
    f["F"] = f["D"] + V(9, 0)
    f.seg("BC AB CD ADF BD CF")
    f.fill(AC="ABCD", BF="BCFD", BCD="BCD")
    f.eq("P:ABCD", "2*P:BCD", "P:BCFD")
    f.par("BD", "CF")


@figure("1.35b")
def _(f):
    # On the left the upper sides overlap, on the right they stand apart.
    f.put(B=O, C=V(9, 0), A=V(0.8, 8), D=V(9.8, 8), E=V(4.4, 8), F=V(13.4, 8))
    f.seg("AEDF BC AB CD EB FC")
    f.word("Fig. 1", V(5, -3.6))
    s = V(17.5, 0)
    f.put(B2=s, C2=s + V(6.6, 0), A2=s + V(0.8, 8), D2=s + V(7.4, 8))
    f.put(E2=s + V(10.4, 8), F2=s + V(17, 8))
    f.seg("A2D2E2F2 B2C2 A2B2 C2D2 E2B2 F2C2")
    f.word("Fig. 2", s + V(8, -3.6))
    for k in ("", "2"):
        a, b, c, d, e, g = (n + k for n in "ABCDEF")
        f.par(b + c, a + g)
        f.eq(f"L:{a}{e}", f"L:{d}{g}")
        f.eq(f"L:{a}{b}", f"L:{c}{d}")
        f.eq(f"A:{b}{a}{e}", f"A:{c}{d}{g}")
        f.eq(f"P:{b}{a}{e}", f"P:{c}{d}{g}")
        f.eq(f"P:{b}{c}{g}{e}", f"P:{a}{b}{c}{d}")


@figure("1.36")
def _(f):
    f.put(B=O, C=V(7, 0), F=V(12.6, 0), G=V(19.6, 0))
    f.put(A=V(0.7, 8), D=V(7.7, 8), E=V(14, 8), H=V(21, 8))
    f.seg("ADEH BCFG AB CD FE GH")
    f.dash("BE CH")
    f.fill(BD="ABCD", FH="EFGH", BH="BCHE", HB="BCHE", HF="EFGH")
    f.par("AH", "BG")
    f.eq("L:BC", "L:FG", "L:EH")
    f.eq("L:BE", "L:CH")
    f.par("BE", "CH")
    f.eq("P:ABCD", "P:BCHE", "P:EFGH")


@figure("1.37")
def _(f):
    f.put(B=O, C=V(9, 0), A=V(3, 8), D=V(8.4, 8))
    f["E"] = f["A"] - V(9, 0)
    f["F"] = f["D"] + V(9, 0)
    f.seg("AB AC DB DC BC AD")
    f.dash("EA DF EB FC")
    f.par("AD", "BC")
    f.par("BE", "AC")
    f.par("CF", "BD")
    f.eq("P:AEBC", "P:DBCF")
    f.eq("2*P:ABC", "P:AEBC")
    f.eq("2*P:DBC", "P:DBCF")
    f.eq("P:ABC", "P:DBC")


@figure("1.38")
def _(f):
    f.put(B=O, C=V(7, 0), E=V(11.6, 0), F=V(18.6, 0), A=V(2.4, 8), D=V(16.4, 8))
    f.put(G=V(2.4 - 7, 8), H=V(16.4 + 7, 8))
    f.seg("ABC AC DEF DF BCEF AD")
    f.dash("GA GB DH HF")
    f.par("AD", "BF")
    f.eq("L:BC", "L:EF")
    f.par("GB", "AC")
    f.par("HF", "DE")
    f.eq("P:GBCA", "P:DEFH", "2*P:ABC")
    f.eq("P:ABC", "P:DEF")


@figure("1.39")
def _(f):
    # AD is in truth parallel to BC; AE is the parallel the proof supposes
    # and is drawn a little off so that E can be seen.
    f.put(B=O, C=V(11, 0), A=V(-0.6, 8), D=V(13.6, 8))
    f["E"] = between(f["B"], f["D"], 0.79)
    f.poly("BAC")
    f.seg("BED DC")
    f.dash("AD AE EC")
    f.par("AD", "BC")
    f.eq("P:BAC", "P:BDC")
    f.gt("P:BDC", "P:BEC")


@figure("1.40")
def _(f):
    f.put(B=O, C=V(6.4, 0), E=V(10.6, 0), F=V(17, 0), A=V(0.6, 8), D=V(15, 8))
    f["G"] = between(f["E"], f["D"], 0.76)
    f.seg("ABCEF AC EGD DF")
    f.dash("AD AG GF")
    f.par("AD", "BF")
    f.eq("L:BC", "L:EF")
    f.eq("P:ABC", "P:DEF")
    f.gt("P:DEF", "P:GEF")


@figure("1.41")
def _(f):
    f.put(B=O, C=V(9, 0), A=V(-2.4, 8), D=V(6.6, 8), E=V(12.6, 8))
    f.seg("AB BC CD ADE EB EC")
    f.dash("AC")
    f.par("AE", "BC")
    f.eq("P:ABCD", "2*P:ABC", "2*P:EBC")
    f.eq("P:ABC", "P:EBC")


@figure("1.42")
def _(f):
    f.put(A=O, B=V(13, 0), C=V(4.4, 8.4))
    f["E"] = mid(f["A"], f["B"])
    want = 74.0
    f["F"] = meet(f["E"], f["E"] + polar(5, want), f["C"], f["C"] + V(1, 0))
    f["G"] = f["F"] + (f["B"] - f["E"])
    f.seg("AEB AC CB")
    f.dash("CE EF CFG BG")
    f.put(D=V(19.4, 0), M=V(25, 0), N=V(19.4, 0) + polar(8, want))
    f.hide("D M N")
    f.seg("DM DN")
    f.word("D", V(21.6, 1.7))
    f.at(D="MDN")
    f.fill(EG="EBGF")
    f.eq("L:AE", "L:EB")
    f.eq("A:BEF", "A:MDN")
    f.par("CG", "AB")
    f.par("BG", "EF")
    f.eq("P:AEC", "P:EBC")
    f.eq("P:ABC", "2*P:EBC", "P:EBGF")


@figure("1.43")
def _(f):
    f.put(B=O, C=V(15, 0), A=V(2.2, 10), D=V(17.2, 10))
    f["K"] = between(f["A"], f["C"], 0.42)
    side, up = f["C"] - f["B"], f["A"] - f["B"]
    f["E"] = meet(f["K"], f["K"] + side, f["A"], f["B"])
    f["F"] = meet(f["K"], f["K"] + side, f["D"], f["C"])
    f["G"] = meet(f["K"], f["K"] + up, f["B"], f["C"])
    f["H"] = meet(f["K"], f["K"] + up, f["A"], f["D"])
    f.seg("AEB BGC CFD DHA AKC EKF GKH")
    f.fill(BK="BEKG", KB="BEKG", KD="KFDH", DK="KFDH", AC="ABCD", AK="AEKH", KC="KGCF")
    f.fill(BH="ABGH", AF="AEFD", BF="BEFC", HC="HGCD")
    f.par("EF", "BC", "AD")
    f.par("GH", "AB")
    f.eq("P:ADC", "P:ABC")
    f.eq("P:AHK", "P:AEK")
    f.eq("P:KFC", "P:KGC")
    f.eq("P:BEKG", "P:KFDH")
    f.eq("P:ABGH", "P:AEFD")
    f.eq("P:BEFC", "P:HGCD")


@figure("1.44")
def _(f):
    want = 76.0
    f["B"] = O
    be, tall = 5.4, 5.0
    f["E"] = V(be, 0)
    f["G"] = meet(O, polar(1, want), V(0, tall), V(1, tall))
    f["F"] = f["E"] + f["G"]
    f["A"] = V(-7.4, 0)
    f["H"] = f["A"] + f["G"]
    f["K"] = meet(f["H"], f["B"], f["F"], f["E"])
    f["L"] = meet(f["K"], f["K"] + V(1, 0), f["H"], f["A"])
    f["M"] = meet(f["K"], f["K"] + V(1, 0), f["G"], f["B"])
    f.seg("AB")
    f.dash("BE HGF HAL GBM FEK HBK LMK")
    # The given triangle: base twice BE, standing between the same heights.
    f.put(X=V(-22, 0), Y=V(-22 + 2 * be, 0), Z=V(-17.4, tall))
    f.hide("X Y Z")
    f.poly("XYZ")
    f.word("C", V(-17.2, 1.6))
    f.put(P=V(-20, -6.4), Q=V(-14.6, -6.4), R=V(-20, -6.4) + polar(4.8, want))
    f.hide("P Q R")
    f.seg("PQ PR")
    f.word("D", V(-17.9, -4.9))
    f.at(D="QPR", B="EBG")
    f.fill(AM="ABML", GE="BEFG", C="XYZ")
    f.eq("P:XYZ", "P:BEFG", "P:ABML")
    f.eq("A:EBG", "A:QPR", "A:ABM")
    f.eq("A:AHF+A:HFE", "C:180")
    f.par("KL", "AB")


@figure("1.45")
def _(f):
    want = 80.0
    f.put(A=O, D=V(9, 0), B=V(2, 9.4), C=V(11.4, 7))
    f.poly("ABCD")
    f.dash("BD")
    tall = 8.0
    one, two = area(f.pts("ABD")) / tall, area(f.pts("BCD")) / tall
    f["E"] = V(20.4, 0)
    up = polar(tall / math.sin(math.radians(want)), want)
    f["H"] = f["E"] + V(one, 0)
    f["K"] = f["H"] + V(two, 0)
    f.put(F=f["E"] + up, G=f["H"] + up, I=f["K"] + up)
    f.seg("EHK FGI EF HG KI")
    f.put(P=V(14.4, 0), Q=V(18, 0), R=V(14.4, 0) + polar(4.4, want))
    f.hide("P Q R")
    f.seg("PQ PR")
    f.word("X", V(16.2, 1.4))
    f.at(X="QPR", E="FEH")
    f.fill(EG="EFGH", HI="HGIK", EI="EFIK")
    f.eq("P:EFGH", "P:ABD")
    f.eq("P:HGIK", "P:BCD")
    f.eq("P:EFIK", "P:ABCD")
    f.eq("A:GHK", "A:FEH", "A:QPR")
    f.eq("A:GHK+A:GHE", "C:180")
    f.eq("A:FGH", "A:GHK")
    f.eq("A:FGH+A:HGI", "C:180")
    f.par("EF", "HG", "KI")
    f.par("EK", "FI")


@figure("1.46")
def _(f):
    f.put(A=O, B=V(10, 0))
    f["D"] = turn(f["B"], O, 90)
    f["C"] = f["D"] + f["B"]
    f.seg("AB")
    f.dash("AD DC BC")
    f.at(A="BAD")
    f.fill(AC="ABCD")
    f.eq("L:AB", "L:BC", "L:CD", "L:DA")
    f.eq("A:BAD", "C:90")
    f.eq("A:ABC", "C:90")
    f.par("DC", "AB")


@figure("1.47")
def _(f):
    f.put(A=O, B=V(10, 0))
    f["C"] = line_circle(V(6.2, 0), V(6.2, 9), V(5, 0), 5)[1]
    a, b, c = f["A"], f["B"], f["C"]
    f["G"], f["F"] = turn(b, a, -90), turn(a, b, 90)
    f["K"], f["H"] = turn(c, a, 90), turn(a, c, -90)
    f["D"], f["E"] = turn(b, c, 90), turn(c, b, -90)
    f["L"] = meet(c, c + (f["G"] - a), f["G"], f["F"])
    f["O"] = meet(c, f["L"], a, b)
    f.poly("ABC")
    f.seg("AOB AGLFB AKHC BEDC")
    f.dash("COL CG BK")
    f.fill(AL="AGLO", BL="OLFB", AH="AKHC", BD="BEDC", AF="AGFB", BG="AGFB", CK="AKHC")
    f.eq("A:ACB", "C:90")
    f.eq("A:ACB+A:ACH", "C:180")
    f.eq("A:BAG", "A:CAK", "C:90")
    f.eq("A:CAG", "A:KAB")
    f.eq("L:BA", "L:AG")
    f.eq("L:CA", "L:AK")
    f.eq("P:CAG", "P:KAB")
    f.eq("P:AGLO", "2*P:CAG", "P:AKHC")
    f.eq("P:OLFB", "P:BEDC")
    f.eq("Q:AB", "Q:AC+Q:BC")
    f.eq("P:AGFB", "P:AKHC+P:BEDC")


@figure("1.48")
def _(f):
    f.put(A=O, B=V(13, 0))
    f["C"] = line_circle(V(4, 0), V(4, 9), V(6.5, 0), 6.5)[1]
    f["D"] = turn(f["A"], f["C"], 180)
    f.poly("ABC")
    f.dash("CD BD")
    f.at(C="ACB")
    f.eq("Q:AB", "Q:AC+Q:CB")
    f.eq("A:DCB", "A:ACB", "C:90")
    f.eq("L:CD", "L:CA")
    f.eq("L:AB", "L:BD")
