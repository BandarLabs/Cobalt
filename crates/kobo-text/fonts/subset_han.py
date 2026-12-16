"""Build Cobalt Han from Noto Sans SC. Run with fonttools 4.69.1.

Input https://raw.githubusercontent.com/google/fonts/a85815a42757630ce188fdad368c2dfc444d4773/ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf
Usage python subset_han.py NotoSansSC.ttf CobaltHan-Regular.ttf
The two encoded ranges select first-level GB 2312 and JIS X 0208 kanji.
"""

import hashlib
import sys
from pathlib import Path
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

path = Path(sys.argv[1])
assert (
    hashlib.sha256(path.read_bytes()).hexdigest()
    == "a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da"
)
chars = set(range(0x3000, 0x3100)) | set(range(0xFF01, 0xFFEF))
for enc, first, last in [("gb2312", 0xB0, 0xD7), ("euc_jp", 0xB0, 0xCF)]:
    for a in range(first, last + 1):
        for b in range(0xA1, 0xFF):
            chars.update(map(ord, bytes((a, b)).decode(enc, errors="ignore")))
font = TTFont(path, recalcTimestamp=False)
opts = subset.Options()
opts.hinting = False
opts.layout_features = []
opts.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
opts.drop_tables += ["GSUB", "GPOS", "GDEF", "BASE", "vhea", "vmtx", "VORG", "STAT"]
sub = subset.Subsetter(options=opts)
sub.populate(unicodes=chars)
sub.subset(font)
instantiateVariableFont(font, {"wght": 400}, inplace=True)
for rec in font["name"].names:
    name = {
        1: "Cobalt Han",
        2: "Regular",
        3: "Cobalt Han Regular",
        4: "Cobalt Han Regular",
        6: "CobaltHan-Regular",
    }.get(rec.nameID)
    if name:
        rec.string = name.encode(rec.getEncoding())
font.save(sys.argv[2])
print(len(font.getBestCmap()), Path(sys.argv[2]).stat().st_size)
