"""Where the app's text departs from the printed text of 1885, and why.

Each entry is (what the edition has, what the app has). Three kinds of change
are made and no others: faults of the press and of the author are put right,
displayed equations are put into the line, and a proof that sends the reader
to the diagram of another proposition is told that the figure is its own.
"""

FIXES = {
    # A displayed line is taken into the sentence before it.
    "1.1": [
        ("Hence we have proved.\nD _AC_ = _AB_, and _BC_ = _AB_.\nD But things", "Hence we have proved _AC_ = _AB_, and _BC_ = _AB_. But things"),
    ],
    "1.2": [("(Def.\\ XXXII.)", "(Def. XXXII.)"), ("(Post III.)", "(Post. III.)"), ("_F_. _AF_ /is", "_F_. Then _AF_ /is")],
    "1.3": [("been out off", "been cut off"), ("_E_. _AE_ shall", "_E_. Then _AE_ shall")],
    # "From AE, the greater": AE is greater than AF only when F is taken near.
    "1.5": [
        ("[III]", "[III.]"),
        ("(Axiom III)", "(Axiom III.)"),
        ("the angle _FCB_ equal", "the angle _FCB_ is equal"),
        ("N /A line in any figure, such as _AC_ in the preceding diagram, which", "N /A line in any figure which"),
    ],
    "1.6": [("(hyp)", "(hyp.)")],
    "1.7": [("much, more", "much more"), ("_E_ and _F_.\nD Then", "_E_ and _F_. Then")],
    "1.9": [("[I.] Join", "[I.]. Join")],
    # Definition XIII. is of supplements; the right angle is Definition XIV.
    "1.11": [("(Def. XIII.)", "(Def. XIV.)")],
    "1.12": [("(Def. XIII.)", "(Def. XIV.)")],
    # Definition XI. is how an angle is named; the sum of angles is XII.
    "1.13": [("(Def. XI.)", "(Def. XII.)"), ("as in fig. 1,", "as in Fig. 1,"), ("If not, draw", "If not, as in Fig. 2, draw")],
    "1.14": [("(XIII.)", "[XIII.]")],
    "1.16": [("[III]", "[III.]")],
    "1.18": [("[III]", "[III.]")],
    "1.19": [("which it opposite", "which is opposite"), ("each case:— 1.", "each case.\nD 1.")],
    "1.20": [("(V.)", "[V.]")],
    "1.22": [("_K_. Join _KF_, _KG_. _KFG_ /is", "_K_. Join _KF_, _KG_. Then _KFG_ /is"), ("(const.) /Hence", "(const.). /Hence")],
    "1.24": [("_AC_ [XIX., Exer. 6].\nD Produce", "_AC_. Produce"), ("Join _BH_, _CH_.\nD In", "Join _BH_, _CH_. In")],
    "1.25": [("greater them", "greater than"), ("each case:— 1.", "each case.\nD 1.")],
    "1.26": [("those opposite equal angles", "those opposite to equal angles")],
    "1.27": [("(_AB_,\\ _CD_)", "(_AB_, _CD_)")],
    "1.28": [("we have _AGH_ equal _GHD_", "we have _AGH_ equal to _GHD_")],
    "1.29": [("D If the angle", "D 1. If the angle")],
    "1.31": [("P Through a given point (_C_) to draw a right line parallel to a given right line.", "P Through a given point (_C_) to draw a right line parallel to a given right line (_AB_).")],
    "1.32": [("is equal 2(", "is equal to 2(")],
    "1.35": [
        ("(figures (\\alpha), (\\beta))", "(Figs. 1 and 2)"),
        ("same point.\nD Then", "same point. Then"),
        ("(see fig. (\\alpha)) take", "in Fig. 1 take"),
        ("in fig. (\\beta) add", "in Fig. 2 add"),
    ],
    "1.37": [("[XXXI.] Then", "[XXXI.]. Then"), ("_BC_, _EF_ they", "_BC_, _EF_, they")],
    # The edition gives this Proposition no figure and so no letters.
    "1.38": [
        ("P Two triangles on equal bases and between the same parallels are equal.", "P Two triangles (_ABC_, _DEF_) on equal bases (_BC_, _EF_) and between the same parallels (_AD_, _BF_) are equal."),
        ("D By a construction similar to the last, we see that the triangles are the halves of parallelograms, on", "D Produce _AD_ both ways. Draw _BG_ parallel to _AC_, and _FH_ parallel to _DE_ [XXXI.]. By this construction, similar to the last, we see that the triangles are the halves of the parallelograms _GBCA_, _DEFH_ [XXXIV.], on"),
    ],
    "1.39": [("whole which", "whole, which")],
    "1.42": [("_BG_ parallel to _EF_. _EG_ is /a", "_BG_ parallel to _EF_. Then _EG_ /is a"), ("[XXXVIII.], therefore", "[XXXVIII.]; therefore")],
    "1.44": [("To a given, right", "To a given right")],
    "1.48": [("[XLVI., Ex. 1]", "[XLVI.]")],
    "2.1": [
        ("[I., XI.]", "[I. XI.]"),
        ("Hence we have the following identities:— But", "But"),
        ("(I., Axiom IX.)", "(Axiom IX.)"),
        ("each of the others./", "each of the others."),
        ("base and perpendicular./", "base and perpendicular."),
    ],
    "2.2": [("/Hence the rectangle contained by _AB_ and _AC_ is equal to _AE_. In", "Hence the rectangle contained by _AB_ and _AC_ is equal to _AE_. In"), ("figure _CD_. Therefore", "figure _CD_. /Therefore")],
    "2.4": [
        ("square on its half./\nC For let _AB_ = 2_AC_, then _AB_²= 4_AC_².", "square on its half./ For let _AB_ = 2_AC_, then _AB_² = 4_AC_²."),
        ("(I., Def. XXX.)", "(I. Def. XXX.)"),
    ],
    "2.5": [("[I. XLIII., /Cor./ 2]", "[I. XLIII., Cor. 2]"), ("[IV., /Cor./ 1]", "[IV., Cor. 1]")],
    # The figures there are CK and GI; the edition has CG, GI, and the equal
    # sides are wanted for the parallelograms AG, MI on them.
    "2.8": [("[IV., /Cor./ 1]", "[IV., Cor. 2]"), ("[I. XLVI., /Cor./ 1]", "[I. XLVI.]")],
    "2.10": [("_BDF_ is = to _BCE_", "_BDF_ is equal to _BCE_"), ("_DBF_ is = to _EBC_", "_DBF_ is equal to _EBC_"), ("[I., Axiom XII.]", "[Axiom XII.]")],
    "2.11": [("The line C_F_", "The line _CF_"), ("_AFGH_. _H_ /is the point required/.", "_AFGH_. Then _H_ /is the point required./"), ("on it a part equal to the difference, and so on, and so on", "on it a part equal to the difference, and so on")],
    "2.12": [
        ("we have _BD_²=_BC_² + _CD_² + 2_BC_._CD_ [IV.] and", "we have _BD_² = _BC_² + _CD_² + 2_BC_._CD_ [IV.], and"),
        ("_AD_² = _AD_².\nD Hence, adding,", "_AD_² = _AD_². Hence, adding,"),
        ("2_BC_._CD_.\nD /Therefore", "2_BC_._CD_. /Therefore"),
    ],
    "2.13": [
        ("the rectangle (_BC_, _CD_)", "the rectangle (_BC_._CD_)"),
        ("_AD_² = _AD_².\nD Hence, adding,", "_AD_² = _AD_². Hence, adding,"),
        ("2_BC_._CD_.\nD /Therefore", "2_BC_._CD_. /Therefore"),
    ],
    "2.14": [("(_X_)./\nC", "_X_./\nC"), ("with _FB_² is", "with _FB_², is")],
    "3.1": [("[I. Def. XIII.]", "[I. Def. XIV.]")],
    # "Greater than CAD" is the angle CAB; the remark on inside and outside
    # stands after I. Def. XXXIV.
    "3.2": [
        ("(note on I. Def. XXXIII.)", "(I. Def. XXXIV.)"),
        ("within the circle (I. Def. XXXIV.).\nD In the same", "within the circle (I. Def. XXXIV.). In the same"),
    ],
    "3.3": [("P If a line", "P 1. If a line"), ("[I. Def. XIII.]", "[I. Def. XIV.]")],
    # The circle and its equal radii are Definition XXXII., not XXX.
    "3.7": [
        ("[I. Def. XXX.]. Therefore", "[I. Def. XXXII.]. Therefore"),
        ("[I. Def. XXX.], and _OP_", "[I. Def. XXXII.], and _OP_"),
        ("then two triangles", "then the two triangles"),
        ("/greater than _PE_./", "/is greater than _PE_./"),
        ("_PC_ is /greater", "_PC_ /is greater"),
    ],
    "3.8": [("[I. Def. XXX.]", "[I. Def. XXXII.]"), ("equal _POF_ [I. XXIII.]", "equal to _POF_ [I. XXIII.]")],
    "3.10": [("Compare I., Axiom X., that", "Compare Axiom X., that")],
    "3.11": [("less than _EP_ [VII. 2]", "less than _EP_ [VII.]"), ("_EC_; which", "_EC_, which")],
    "3.12": [
        ("other two–which", "other two—which"),
        ("any other common point. For, since two circles cannot have more than two points common [X.], and that the point of contact is equivalent to two common points, circles that touch cannot have any other point common.", "any other common point."),
        (" The following is a formal proof of this Proposition:—Let _O_, _O_' be the centres of the two circles, _A_ the point of contact, and let _O_' lie between _O_ and _A_; take any other point _B_ in the circumference of _O_. Join _O_'_B_; then [VII.] _O_'_B_ is greater than _O_'_A_; therefore the point _C_ is outside the circumference of the smaller circle. Hence _B_ cannot be common to both circles. In like manner, they cannot have any other common point but _A_.", ""),
    ],
    "3.13": [("double contact, that it, cannot", "double contact, that is, cannot"), ("concentric—/which/ [V.] /is impossible./", "concentric, /which/ [VI.] /is impossible./")],
    "3.14": [("the centre. 2. chords", "the centre; 2. chords"), ("[I., Axiom VII.]", "[Axiom VII.]")],
    "3.15": [("[I., Def. XXXII.]", "[I. Def. XXXII.]"), ("less than _OH_.\nD As before", "less than _OH_. As before"), ("greater than _HE_, but", "greater than _HE_; but")],
    "3.16": [("point _I_ [note on I., Def. XXXII.]", "point _I_ [I. Def. XXXIV.]"), ("Hence [note on I., Def. XXXII.]", "Hence [I. Def. XXXIV.]")],
    "3.17": [("(fig. 1)", "(Fig. 1)"), ("(fig. 2)", "(Fig. 2)")],
    "3.20": [("in figs. (\\alpha), (\\beta), and subtracting in (\\gamma)", "in Figs. 1 and 2, and subtracting in Fig. 3")],
    "3.21": [("semicircle, without using angles greater than two right angles:— Let", "semicircle, without using angles greater than two right angles. Let"), ("first case, fig. (\\alpha), the", "first case, the")],
    "3.23": [("_ACB_, _ADB_, be two", "_ACB_, _ADB_ be two")],
    "3.25": [("[I., /Cor./ 1]", "[I., Cor. 1]")],
    "3.26": [("P /In equal", "P In equal"), ("equal arcs./\n", "equal arcs.\n"), ("[I. Axiom VII.]", "[Axiom VII.]"), ("_DE_.\nD Again, since", "_DE_. Again, since"), ("C If two chords intersect at any point within a circle, the", "C 1. If two chords intersect at any point within a circle, the")],
    "3.27": [("D If possible", "D 1. If possible")],
    # The edition letters the second arc DCK, which no figure has.
    "3.29": [("_DCK_", "_DKE_"), (" (/see/ last fig.)", "")],
    "3.31": [
        ("[I. Def. XIII.]", "[I. Def. XIV.]"),
        ("right angle./\nD For let", "right angle./ For let"),
        ("In a circle—(1). The", "In a circle—1. The"),
        ("(2). The angle", "2. The angle"),
        ("(3). The angle", "3. The angle"),
        ("D (1). Let", "D 1. Let"),
        ("D (2). Let", "D 2. Let"),
        ("D (3). Let", "D 3. Let"),
        ("from (1), /the", "from 1, /the"),
    ],
    "3.32": [("through this centre", "through the centre"), ("D (1). If", "D 1. If"), ("D (2). Take", "D 2. Take"), ("to _CDA_.\nD Since", "to _CDA_. Since"), ("equal (1). Reject", "equal, by 1. Reject")],
    "3.33": [("right [XXXI.] and touches", "right [XXXI.], and touches")],
    "3.34": [("angle _X_. _AC_ will", "angle _X_. Then _AC_ will")],
    "3.35": [
        ("[I. XLVII.] Therefore _AE_", "[I. XLVII.]. Therefore _AE_"),
        ("_OE_² + _EC_².\nD Reject", "_OE_² + _EC_². Reject"),
        ("the centre obliquely. Let", "the centre, obliquely. Let"),
        ("the centre at right angles, it bisects", "the centre, at right angles, it bisects"),
        ("_OF_² = _OF_².\nD Hence, adding", "_OF_² = _OF_². Hence, adding"),
        ("= _OD_ or _OB_².\nD Again", "= _OD_² or _OB_². Again"),
    ],
    "3.36": [
        ("the rectangle (_AP_, _BP_)", "the rectangle (_AP_._BP_)"),
        ("equal to _OP_².\nD Therefore", "equal to _OP_². Therefore"),
        ("the centre at right angles, it bisects", "the centre, at right angles, it bisects"),
        ("_OC_² = _OC_².\nD Hence", "_OC_² = _OC_². Hence"),
        ("\\multispan{2}{/Hence the rectangle \\hfill __AP__.__BP__/} = _PT_².", "/Hence the rectangle _AP_._BP_ is equal to _PT_²./"),
        ("/we have the rectangle/\nD _AP_._BP_ = _PT_².", "/we have the rectangle _AP_._BP_ equal to _PT_²./"),
        ("(compare XXXV., /Cor./ 2)", "[compare XXXV., Cor. 2]"),
        (" (compare XVII., Ex. 6)", ""),
        (" (compare XVII., Ex. 7)", ""),
    ],
    "3.37": [("side _OT_ equal _OQ_, _TP_ equal _QP_", "side _OT_ equal to _OQ_, _TP_ equal to _QP_")],
    "4.2": [("[I. XXIII.] Join _BC_. /_ABC_ is", "[I. XXIII.]. Join _BC_. /Then _ABC_ is")],
    "4.5": [("_BD_ equal _CD_", "_BD_ equal to _CD_")],
    # The square is EFGH; ABCD, as printed, are the points of contact.
    "4.8": [("given square (_ABCD_)", "given square (_EFGH_)"), ("Bisect (/see/ last diagram) two", "Bisect two")],
    "4.9": [(" (/see/ diagram to Proposition VI.)", ""), ("angle _BAO_ equal _ABO_", "angle _BAO_ is equal to _ABO_")],
    "4.10": [("(const.), and that _AC_ is equal to _BD_ (const.); therefore", "(const.), and _AC_ is equal to _BD_ (const.), therefore")],
    "4.12": [("[III. XVII., Ex. 1]", "[III. XVII.]"), ("regular pentagon: at", "regular pentagon; at"), ("_JF_: /the figure", "_JF_; /the figure")],
    "4.13": [("\nD In the same manner", "\nC In the same manner")],
    "4.14": [("\nD In the same manner", "\nC In the same manner")],
    "4.15": [("(/see/ Dem., I. I.)", "[I. I.]"), ("If three alternate angles of a hexagon", "If three alternate angles of the hexagon")],
    # The triangle of three equal sides is inscribed by II.; its arcs follow.
    "4.16": [
        ("is \\frac{2}{5}ths of", "is two-fifths of"),
        ("is \\frac{1}{3}rd of", "is one-third of"),
        ("is equal to \\frac{2}{5}ths - \\frac{1}{3}rd, or \\frac{1}{15}th of", "is equal to two-fifths less one-third, or one-fifteenth of"),
    ],
}  # fmt: skip
