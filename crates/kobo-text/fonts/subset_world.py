"""Builds the faces for emoji, signs and the scripts that no other face here has.

Run with fontTools 4.25.0 and its brotli module:
    python subset_world.py FOLDER_WITH_THE_SOURCES world [NAME...]

What goes in, and why, is in NOTO-SUBSETS.md. Each face is written the packed
way of the web (WOFF 2), which is what the program holds.
"""

import hashlib
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

HERE = Path(__file__).parent
SOURCES = {
    "NotoEmoji": "de6c18832938afc99caf132b39d6a30a19bac7f2e812e28db2535b4608d27551",
    "NotoSansEthiopic": "0dbccc00b22d180ebd6a4bd8a733918a29e709fa6798023adc3e6cd40da65077",
    "NotoSansKR": "194018e6b2b293a7964f037b25c0249ce1418bc9ab3c971060a03aa57861e252",
    "NotoSansKhmer": "f37a8431a0c5d5ed2f81a767417546aca576a81fb7eff9c924d46aecf828f2ca",
    "NotoSansMath": "3f495fe933c06786e4d5f6d86b8ee70b6753a68ee3b9d87528726de0f6e2c47d",
    "NotoSansMyanmar": "7abbbfbe2514105d7ce94937aee3feb2ba89b73a256c8b77b5866bd9b83e32ec",
    "NotoSansOriya": "910342275d619081b896b4ed25fd9ad6ff320c25591b810de1fcc4beb153ba82",
    # The plain Noto Sans, for Latin, Greek and Cyrillic.
    "NotoSansSans": "bfb7bb691513f12e734dc346c03a03f784912432d7e3fa8e56efcf906fe86b3d",
    "NotoSansSinhala": "9bd93e407a278075be403324063bc94a7e306c44de4df81214e932330c22eecf",
    "NotoSansSymbols2": "7d5fb73b7ca67a6798101741f5d280a3d016a56a197afcd4199dbb57b4b82a21",
    "NotoSansSyriac": "775585cc3c12877115d588f70af3aa140c78cb440f9d42c98273bf05bed3f6b1",
    "NotoSansTC": "864727d210d54f2537bbe23b3a839436c3992af72de9322af5270897246bd44f",
    "NotoSansThai": "5a1c559bb539583c8a1fd99d1c5b9491e5e14478c9cd2bd0970d5c3096cc9ef8",
    "NotoSerifTibetan": "060ec022b04c306de3f58d051fb0e1cf81a5b610c5910fbfc43bba154c057cda",
}


def span(*pairs):
    return {c for a, b in pairs for c in range(a, b + 1)}


def two_bytes(encoding, first, last, seconds):
    """The characters of some rows of an encoding in which each has two bytes."""
    out = set()
    for a in range(first, last + 1):
        for b in seconds:
            out.update(map(ord, bytes((a, b)).decode(encoding, errors="ignore")))
    return out


BIG5 = [*range(0x40, 0x7F), *range(0xA1, 0xFF)]
SIGNS_OF_ASIA = span((0x3100, 0x312F), (0x31A0, 0x31BF), (0x3200, 0x33FF), (0xFE10, 0xFE1F), (0xFE30, 0xFE4F))


def han_supplement():
    """Common traditional characters and Japanese plane 1 kanji missing
    from the primary font, plus phonetic signs and units in one square."""
    has = set(TTFont(HERE / "CobaltHan-Regular.ttf").getBestCmap())
    common = two_bytes("big5", 0xA4, 0xC6, BIG5)
    # The first plane of JIS X 0213 includes less common literary kanji.
    common |= two_bytes("euc_jis_2004", 0xB0, 0xFE, range(0xA1, 0xFF))
    return {c for c in common if 0x2E7F < c <= 0x9FFF} - has | SIGNS_OF_ASIA


# Each face with its source and its characters. None is all of them.
FACES = {
    "Emoji": ("NotoEmoji", None),
    "Text": (
        "NotoSansSans",
        span(
            (0x20, 0x7E),
            (0xA0, 0x52F),
            (0x1AB0, 0x1AFF),
            (0x1C80, 0x1C8F),
            (0x1D00, 0x20CF),
            (0x20D0, 0x20FF),
            (0x2100, 0x218F),
            (0x2212, 0x2212),
            (0x25CC, 0x25CC),
            (0x2C60, 0x2C7F),
            (0x2DE0, 0x2E5F),
            (0xA640, 0xA69F),
            (0xA700, 0xA7FF),
            (0xAB30, 0xAB6F),
            (0xFB00, 0xFB06),
            (0xFE20, 0xFE2F),
        ),
    ),
    "Hangul": (
        "NotoSansKR",
        span((0x1100, 0x11FF), (0x2460, 0x24FF), (0x3130, 0x318F), (0x3200, 0x321E), (0x3260, 0x327F), (0xAC00, 0xD7A3)),
    ),
    "Hanzi": ("NotoSansTC", han_supplement),
    "Maths": (
        "NotoSansMath",
        span((0x2070, 0x209F), (0x20D0, 0x20FF), (0x2100, 0x23FF), (0x25A0, 0x25FF), (0x27C0, 0x27EF),
             (0x2900, 0x2BFF), (0x1D400, 0x1D7FF)),
    ),
    "Signs": (
        "NotoSansSymbols2",
        span((0x2190, 0x2BFF), (0x4DC0, 0x4DFF), (0x1F000, 0x1F0FF), (0x1F100, 0x1F1E5), (0x1F200, 0x1FAFF)),
    ),
    "Ethiopic": ("NotoSansEthiopic", None),
    "Khmer": ("NotoSansKhmer", None),
    "Myanmar": ("NotoSansMyanmar", None),
    "Odia": ("NotoSansOriya", None),
    "Sinhala": ("NotoSansSinhala", None),
    "Syriac": ("NotoSansSyriac", None),
    "Thai": ("NotoSansThai", None),
    "Tibetan": ("NotoSerifTibetan", None),
}
# Pairs that draw nearer are a large table for little, and lines here never go
# from top to bottom.
LEFT_OUT = {"kern", "vert", "vrt2", "vkrn", "vhal", "valt", "vpal", "vchw", "frac", "numr", "dnom", "hist"}
# Latin letters of the faces for one script. The text around them has its own.
LATIN = span((0x21, 0x7E), (0xA1, 0x24F), (0x1E00, 0x1EFF), (0x20A0, 0x20CF), (0x2C60, 0x2C7F), (0xA700, 0xA7FF))
KEEPS_LATIN = {"Emoji", "Text"}


def simplify_emoji(font):
    """Leaves out how a flag that is none of the drawn ones becomes a flag with
    a question mark, since its two letters say more. Skin tones are taken out
    of the text before it is drawn in black and white, so pictures are joined
    here as if they had none."""
    table = font["GSUB"].table
    joins, *_ = table.LookupList.Lookup
    for record in table.FeatureList.FeatureRecord:
        assert record.FeatureTag == "ccmp"
        record.Feature.LookupListIndex = [0]
        record.Feature.LookupCount = 1
    tones = {font.getBestCmap()[c] for c in range(0x1F3FB, 0x1F400)}
    for part in joins.SubTable:
        part = getattr(part, "ExtSubTable", part)
        for first, all_of_it in list(part.ligatures.items()):
            known = {tuple(x.Component) for x in all_of_it}
            kept = []
            for joined in all_of_it:
                bare = [part for part in joined.Component if part not in tones]
                if len(bare) < len(joined.Component):
                    if not bare or tuple(bare) in known:
                        continue
                    known.add(tuple(bare))
                    joined.Component = bare
                    joined.CompCount = len(bare) + 1
                kept.append(joined)
            # The first that fits is taken, so long ones go first.
            kept.sort(key=lambda x: -len(x.Component))
            part.ligatures[first] = kept
            if not kept:
                del part.ligatures[first]


def build(name, sources, out):
    source, wanted = FACES[name]
    path = sources / f"{source}.ttf"
    assert hashlib.sha256(path.read_bytes()).hexdigest() == SOURCES[source], path
    font = TTFont(path, recalcTimestamp=False)
    all_of_it = set(font.getBestCmap())
    chars = all_of_it if wanted is None else (wanted() if callable(wanted) else wanted) & all_of_it
    if name not in KEEPS_LATIN:
        chars -= LATIN
    chars |= {0x20} & all_of_it

    if name == "Emoji":
        simplify_emoji(font)
    options = subset.Options()
    options.hinting = False
    options.layout_features = [f for f in options.layout_features if f not in LEFT_OUT]
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.name_languages = [0x409]
    options.drop_tables += ["vhea", "vmtx", "VORG", "STAT", "MATH", "BASE", "gasp", "meta"]
    cutter = subset.Subsetter(options=options)
    cutter.populate(unicodes=chars)
    cutter.subset(font)
    if "fvar" in font:
        axes = {a.axisTag: {"wght": 400, "wdth": 100}[a.axisTag] for a in font["fvar"].axes}
        instantiateVariableFont(font, axes, inplace=True, overlap=True)
    family = f"Cobalt {name}"
    names = {1: family, 2: "Regular", 3: family, 4: family, 6: f"Cobalt{name}-Regular"}
    for record in font["name"].names:
        if record.nameID in names:
            record.string = names[record.nameID].encode(record.getEncoding())

    plain = out / f"Cobalt{name}.ttf"
    font.save(plain)
    size = plain.stat().st_size
    font = TTFont(plain, recalcTimestamp=False)
    font.flavor = "woff2"
    packed = out / f"Cobalt{name}.woff2"
    font.save(packed)
    if "--plain" not in sys.argv:
        plain.unlink()
    digest = hashlib.sha256(packed.read_bytes()).hexdigest()
    print(f"| {packed.name} | {source} | {len(chars)} | {size} | {packed.stat().st_size} | {digest} |", flush=True)


if __name__ == "__main__":
    sources, out, *some = [a for a in sys.argv[1:] if a != "--plain"]
    Path(out).mkdir(exist_ok=True)
    for face in some or FACES:
        build(face, Path(sources), Path(out))
