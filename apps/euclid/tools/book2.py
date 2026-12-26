"""The figures of Book II. Every one is a line cut in two, with squares and
rectangles standing on the parts, so each is built from two lengths."""

from plane import *

O = V(0, 0)


@figure("2.1")
def _(f):
    a, b, c, d = 7.4, 6.2, 4.4, 3.0
    f.put(B=O, D=V(b, 0), E=V(b + c, 0), C=V(b + c + d, 0))
    f.put(F=V(0, a), G=V(b, a), H=V(b + c, a), K=V(b + c + d, a))
    f.seg("BDEC")
    f.dash("BF FGHK DG EH CK")
    f.put(A=V(-3.4, a), A2=V(-3.4, 0))
    f.hide("A A2")
    f.seg("AA2")
    f.word("A", V(-4.5, a / 2))
    f.fill(BK="BCKF", BG="BDGF", DH="DEHG", EK="ECKH")
    f.eq("L:BF", "L:AA2", "L:DG", "L:EH")
    f.eq("A:FBC", "C:90")
    f.eq("P:BCKF", "R:AA2.BC", "P:BDGF+P:DEHG+P:ECKH")
    f.eq("P:BDGF", "R:AA2.BD")
    f.eq("P:DEHG", "R:AA2.DE")
    f.eq("P:ECKH", "R:AA2.EC")


@figure("2.2")
def _(f):
    s, c = 10.0, 5.8
    f.put(A=V(0, s), B=V(s, s), C=V(c, s), F=O, D=V(s, 0), E=V(c, 0))
    f.seg("ACB")
    f.dash("AF FED BD CE")
    f.fill(AE="ACEF", CD="CBDE", AD="ABDF")
    f.eq("L:AB", "L:AF")
    f.par("CE", "AF")
    f.eq("P:ACEF", "R:AB.AC")
    f.eq("P:CBDE", "R:AB.CB")
    f.eq("R:AB.AC+R:AB.CB", "Q:AB", "P:ABDF")


@figure("2.3")
def _(f):
    c, r = 8.4, 6.8
    f.put(A=O, C=V(c, 0), B=V(c + r, 0), F=V(0, r), D=V(c, r), E=V(c + r, r))
    f.seg("ACB")
    f.dash("CD BE FDE AF")
    f.fill(AD="ACDF", CE="CBED", AE="ABEF")
    f.eq("L:CB", "L:CD", "L:BE")
    f.eq("P:ACDF", "R:AC.CB")
    f.eq("P:CBED", "Q:CB")
    f.eq("P:ABEF", "R:AB.CB", "R:AC.CB+Q:CB")


@figure("2.4")
def _(f):
    s, c = 10.0, 6.0
    f.put(A=V(0, s), B=V(s, s), E=O, D=V(s, 0), C=V(c, s), F=V(c, 0))
    f["G"] = meet(f["B"], f["E"], f["C"], f["F"])
    f["H"], f["I"] = V(0, f["G"].y), V(s, f["G"].y)
    f.seg("ACB")
    f.dash("AHE EFD BID CGF HGI EGB")
    f.fill(AG="ACGH", GD="GIDF", HF="HGFE", CI="CBIG", AD="ABDE", CBIG="CBIG", EFGH="EFGH")
    f.eq("A:ABE", "A:AEB", "A:CGB", "A:CBG")
    f.eq("L:CG", "L:CB", "L:BI", "L:GI")
    f.eq("P:ACGH", "R:AC.CB", "P:GIDF")
    f.eq("P:HGFE", "Q:AC")
    f.eq("P:CBIG", "Q:CB")
    f.eq("Q:AB", "Q:AC+Q:CB+2*R:AC.CB")


@figure("2.5")
def _(f):
    half, d = 9.0, 5.2
    f.put(A=O, C=V(half, 0), B=V(2 * half, 0), D=V(half + d, 0))
    f.put(F=V(half, half), E=V(2 * half, half), G=V(half + d, half))
    f["H"] = meet(f["B"], f["F"], f["D"], f["G"])
    h = f["H"].y
    f.put(K=V(0, h), L=V(half, h), M=V(2 * half, h))
    f.seg("ACDB")
    f.dash("CLF FGE BME BHF DHG KLHM AK")
    f.fill(AL="ACLK", CM="CBML", DE="DBEG", CH="CDHL", AH="ADHK", LG="LHGF", CBEF="CBEF")
    f.fill(CMG="CBEGHL")
    f.eq("P:CBML", "P:DBEG", "P:ACLK")
    f.eq("P:ADHK", "P:CBEGHL", "R:AD.DB")
    f.eq("L:DH", "L:DB")
    f.eq("P:LHGF", "Q:CD")
    f.eq("R:AD.DB+Q:CD", "Q:CB", "P:CBEF")


@figure("2.6")
def _(f):
    half, d = 6.6, 4.4
    f.put(A=O, C=V(half, 0), B=V(2 * half, 0), D=V(2 * half + d, 0))
    s = half + d
    f.put(E=V(half, s), F=V(2 * half + d, s), G=V(2 * half, s))
    f["H"] = meet(f["D"], f["E"], f["B"], f["G"])
    h = f["H"].y
    f.put(K=V(0, h), L=V(half, h), M=V(2 * half + d, h))
    f.seg("ACBD")
    f.dash("CLE EGF DMF EHD BHG KLHM AK")
    f.fill(AL="ACLK", CH="CBHL", HF="HMFG", CM="CDML", LG="LHGE", AM="ADMK", CDFE="CDFE")
    f.eq("P:ACLK", "P:CBHL", "P:HMFG")
    f.eq("P:ADMK", "R:AD.DB")
    f.eq("L:DB", "L:DM")
    f.eq("P:LHGE", "Q:CB")
    f.eq("P:ADMK+P:LHGE", "P:CDFE")
    f.eq("R:AD.DB+Q:CB", "Q:CD")


@figure("2.7")
def _(f):
    s, c = 10.0, 6.2
    f.put(A=O, B=V(s, 0), D=V(s, s), E=V(0, s), C=V(c, 0), G=V(c, s))
    f["F"] = meet(f["B"], f["E"], f["C"], f["G"])
    f["H"], f["K"] = V(0, f["F"].y), V(s, f["F"].y)
    f.seg("ACB")
    f.dash("AHE EGD BKD CFG HFK EFB")
    f.fill(AK="ABKH", FD="FKDG", GH="HFGE", CK="CBKF", AD="ABDE", CD="CBDG")
    f.eq("P:ABDE", "P:ABKH+P:FKDG+P:HFGE")
    f.eq("P:CBDG", "P:ABKH", "R:AB.BC")
    f.eq("L:BK", "L:BC")
    f.eq("P:HFGE", "Q:AC")
    f.eq("Q:AB+Q:BC", "2*R:AB.BC+Q:AC")


@figure("2.8")
def _(f):
    ac, cb = 6.0, 3.0
    s = ac + 2 * cb
    f.put(A=V(0, s), C=V(ac, s), B=V(ac + cb, s), D=V(s, s), E=O, F=V(s, 0))
    f.put(H=V(ac, 0), L=V(ac + cb, 0))
    f["K"] = meet(f["D"], f["E"], f["B"], f["L"])
    f["I"] = meet(f["D"], f["E"], f["C"], f["H"])
    f.put(M=V(0, f["K"].y), G=V(ac, f["K"].y), N=V(s, f["K"].y))
    f.put(P=V(0, f["I"].y), J=V(ac + cb, f["I"].y), O=V(s, f["I"].y))
    f.seg("ACB")
    f.dash("BD AMPE EHLF DNOF CGIH BKJL MGKN PIJO DKIE")
    f.fill(CO="CDOI", CK="CBKG", AG="ACGM", MI="MGIP", IL="IJLH", JF="JOFL", AK="ABKM")
    f.fill(PH="PIHE", AF="ADFE", AOH="ADFHIP", CG="CBKG", GI="GKJI")
    f.eq("L:BD", "L:BC", "L:BK")
    f.eq("P:CDOI", "4*P:CBKG")
    f.eq("P:ACGM", "P:MGIP", "P:IJLH", "P:JOFL")
    f.eq("P:ADFHIP", "4*R:AB.BC", "4*P:ABKM")
    f.eq("P:PIHE", "Q:AC")
    f.eq("P:ADFE", "Q:AD", "4*R:AB.BC+Q:AC")
    f.eq("P:ADFE-P:PIHE", "4*R:AB.BC")


@figure("2.9")
def _(f):
    half, d = 9.0, 3.4
    f.put(A=O, C=V(half, 0), B=V(2 * half, 0), D=V(half + d, 0), E=V(half, half))
    f["F"] = meet(f["D"], f["D"] + V(0, 1), f["E"], f["B"])
    f["G"] = V(half, f["F"].y)
    f.seg("ACDB")
    f.dash("CGE AE EFB DF GF AF")
    f.eq("L:AC", "L:CE", "L:CB")
    f.eq("A:ACE", "A:EGF", "A:AEF", "C:90")
    f.eq("A:CEA", "A:CEB", "A:CBE", "A:GFE", "C:45")
    f.eq("L:GE", "L:GF")
    f.eq("L:FD", "L:DB")
    f.eq("Q:AE", "2*Q:AC")
    f.eq("Q:EF", "2*Q:CD")
    f.eq("Q:AF", "Q:AD+Q:DB", "2*Q:AC+2*Q:CD")


@figure("2.10")
def _(f):
    half, d = 6.6, 4.0
    f.put(A=O, C=V(half, 0), B=V(2 * half, 0), D=V(2 * half + d, 0), E=V(half, half))
    f["F"] = meet(f["D"], f["D"] + V(0, 1), f["E"], f["B"])
    f["G"] = V(half, f["F"].y)
    f.seg("ACBD")
    f.dash("ECG AE EBF DF GF AF")
    f.eq("L:AC", "L:CE", "L:CB")
    f.eq("A:BDF", "A:BCE", "A:EGF", "A:AEF", "C:90")
    f.eq("A:DBF", "A:EBC", "A:GFE", "C:45")
    f.eq("L:GE", "L:GF")
    f.eq("L:FD", "L:DB")
    f.eq("Q:AE", "2*Q:AC")
    f.eq("Q:EF", "2*Q:CD")
    f.eq("Q:AF", "Q:AD+Q:DB", "2*Q:AC+2*Q:CD")


@figure("2.11")
def _(f):
    s = 10.0
    # A stands left of B and the square ABDC hangs below the line.
    f.put(A=O, B=V(s, 0), D=V(s, -s), C=V(0, -s))
    f["E"] = mid(f["A"], f["C"])
    f["F"] = cut(f["E"], f["A"], dist(f["E"], f["B"]))
    af = f["F"].y
    f.put(G=V(af, af), H=V(af, 0), K=V(af, -s))
    f.seg("AHB")
    f.dash("AEC CKD BD EB AF FG GHK")
    f.fill(CG="CKGF", AD="ABDC", AK="AHKC", FH="AHGF", HD="HBDK")
    f.eq("L:AE", "L:EC")
    f.eq("L:EF", "L:EB")
    f.eq("R:CF.AF+Q:EA", "Q:EF")
    f.eq("R:CF.AF", "Q:AB", "P:CKGF", "P:ABDC")
    f.eq("P:AHGF", "P:HBDK")
    f.eq("R:AB.BH", "Q:AH")


@figure("2.12")
def _(f):
    f.put(B=O, C=V(9, 0), A=V(14.4, 9.6))
    f["D"] = foot(f["A"], f["B"], f["C"])
    f.poly("ABC")
    f.dash("CD AD")
    f.gt("A:ACB", "C:90")
    f.eq("A:ADB", "C:90")
    f.eq("Q:BD", "Q:BC+Q:CD+2*R:BC.CD")
    f.eq("Q:AB", "Q:BD+Q:AD", "Q:BC+Q:CA+2*R:BC.CD")


@figure("2.13")
def _(f):
    f.put(C=O, B=V(16, 0), A=V(7.4, 10))
    f["D"] = foot(f["A"], f["B"], f["C"])
    f.poly("ABC")
    f.seg("CDB")
    f.dash("AD")
    f.gt("C:90", "A:ACB")
    f.eq("A:ADB", "C:90")
    f.eq("Q:BC+Q:CD", "Q:BD+2*R:BC.CD")
    f.eq("Q:BC+Q:AC", "Q:AB+2*R:BC.CD")


@figure("2.14")
def _(f):
    # The given figure, and the rectangle of the same area made by I. 45.
    f.put(P=V(-14, 0), Q=V(-6.2, 0), R=V(-5, 7.6), S=V(-12.2, 10.4))
    f.hide("P Q R S")
    f.poly("PQRS")
    f.word("X", V(-9.4, 4.6))
    bc = 5.6
    ab = area(f.pts("PQRS")) / bc
    f.put(A=O, B=V(ab, 0), C=V(ab, -bc), D=V(0, -bc), E=V(ab + bc, 0))
    f["F"] = mid(f["A"], f["E"])
    r = f.L("FE")
    f["G"] = line_circle(f["C"], f["B"], f["F"], r)[1]
    f.seg("AB BC CD DA")
    f.dash("BE BG FG")
    f.seg("AFB")
    f.arc("AGE", f["F"], f["E"], f["A"], "d")
    f.fill(AC="ABCD", X="PQRS")
    f.eq("P:PQRS", "P:ABCD", "R:AB.BC")
    f.eq("L:BE", "L:BC")
    f.eq("L:AF", "L:FE", "L:FG")
    f.eq("R:AB.BE+Q:FB", "Q:FE", "Q:FB+Q:BG")
    f.eq("Q:BG", "P:ABCD", "R:AB.BE")
