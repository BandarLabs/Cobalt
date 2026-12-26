"""Writes the stories Japanese Reader carries and the entries of their words.

    python make.py AOZORA_DIR JMDICT_E OUT_DIR

AOZORA_DIR holds the ten text files named in stories.py, as Aozora Bunko
publishes them, turned to UTF-8. The script needs sudachipy with its core
dictionary. It stops with a message rather than writing a file that does not
hold together: every story must read back as its source, and every word must
have its entry. kanji.py writes the kanji, and letters.py, run after both,
cuts the typeface with the function kept here.
"""

import os
import re
import sys

import placed
import stories
from dictionary import Dictionary, hiragana, is_kana
from labels import label
from words import morphemes, words

SENSES, GLOSSES = 6, 5

# Marks that turn on their side or move in a column. Their upright forms are
# kept at the start of the private use area, in this order; crates/kobo-gloss
# has the same list.
UPRIGHT = "、。，．ー―…‥「」『』（）〔〕［］｛｝〈〉《》【】：；～〜＝－ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ"


def plain(text):
    """Glosses in letters the text faces have: ellipses, quotes and all."""
    return re.sub(r"\s+", " ", text.replace("〜", "~")).strip()


class Entries:
    """The entries used, each numbered by its line."""

    def __init__(self):
        self.lines, self.numbers = [], {}

    def number(self, entry, form):
        head, reading, other = heading(entry, form)
        key = (entry.seq, head, reading)
        if key not in self.numbers:
            self.numbers[key] = len(self.lines)
            self.lines.append("\t".join([head, reading, other, "\t".join(senses(entry, head, reading))]))
        return self.numbers[key]


def heading(entry, form):
    """The spelling to put at the top: the one in the text where the
    dictionary has it, and kana where the word is usually written so."""
    kanji = [k for k, tags in entry.kanji if "sK" not in tags]
    kana = [(r, only) for r, only, tags in entry.kana if "sk" not in tags]
    written = [k for k, _ in entry.kanji]
    if form in written:
        head = form
    elif kanji and not (entry.kanji and entry.senses and "uk" in entry.senses[0][1]):
        head = kanji[0]
    else:
        same = [r for r, _ in kana if hiragana(r) == hiragana(form)]
        head = same[0] if same else (kana or [(entry.kana[0][0], [])])[0][0]
    if head in [r for r, _, _ in entry.kana]:
        return head, "", (kanji[0] if kanji else "")
    fits = [r for r, only in kana if not only or head in only] or [entry.kana[0][0]]
    if is_kana(form):
        fits.sort(key=lambda r: hiragana(r) != hiragana(form))
    return head, fits[0], ""


def senses(entry, head, reading):
    out = []
    for pos, misc, glosses, only_kanji, only_kana, _, _ in entry.senses:
        if only_kanji and head not in only_kanji:
            continue
        if only_kana and reading and reading not in only_kana:
            continue
        said = "; ".join(plain(g) for g in glosses[:GLOSSES])
        out.append(f"{label(pos, misc)}|{said}")
    if not out:
        raise SystemExit(f"no meaning left for {head}")
    return out[:SENSES]


def notation(paragraph, start, end):
    """The text from start to end with its readings as [kanji|kana]."""
    out, at = "", start
    for a, b, reading in paragraph.ruby:
        if a < start or b > end:
            if a < end and b > start:
                raise SystemExit(f"a reading runs over two words: {paragraph.text[a:b]}")
            continue
        out += paragraph.text[at:a] + f"[{paragraph.text[a:b]}|{reading}]"
        at = b
    return out + paragraph.text[at:end]


def readings_fit(paragraph, found):
    """Joins the words that one printed reading spans."""
    out = []
    for word in found:
        if out and any(a < word.start < b for a, b, _ in paragraph.ruby):
            out[-1].end = word.end
            out[-1].parts += ([word.entry] if word.entry else []) + word.parts
            out[-1].how = "pieces"
        else:
            out.append(word)
    return out


def set_line(paragraph, tokenizer, mode, dictionary, entries):
    if not paragraph.text:
        return ""
    # A space inside the text, as in RESTAURANT WILDCAT HOUSE, is kept as one
    # that cannot be taken for the space between two words.
    paragraph.text = paragraph.text.replace(" ", "\u00a0")
    if re.search(r"[ /\[\]|\t]", paragraph.text):
        raise SystemExit("a mark this format uses is in the text")
    found = readings_fit(paragraph, words(dictionary, morphemes(tokenizer, mode, paragraph.text), paragraph.ruby, paragraph.text))
    tokens = []
    for word in found:
        token = notation(paragraph, word.start, word.end)
        if word.entry:
            numbers = [entries.number(word.entry, word.base)]
            for part in word.parts:
                form = next((k for k, _ in part.kanji if k in paragraph.text), part.kana[0][0])
                number = entries.number(part, form)
                if number not in numbers:
                    numbers.append(number)
            # A plus in front says that the dictionary has the pieces of this
            # word and not the word.
            apart = word.how == "pieces" and len(numbers) > 1
            token += "/" + ("+" if apart else "") + "+".join(map(str, numbers))
        tokens.append(token)
    line = " ".join(tokens)
    back = re.sub(r"\[([^|\]]*)\|[^\]]*\]", r"\1", re.sub(r"/[\d+]+", "", line)).replace(" ", "")
    if back != paragraph.text:
        raise SystemExit(f"does not read back: {paragraph.text[:30]}")
    mark = "=" if paragraph.heading else ">" if paragraph.sign else str(min(paragraph.indent, 9))
    return mark + line


def typeface(source, characters, out, upright=UPRIGHT):
    from fontTools import subset
    from fontTools.ttLib import TTFont, newTable
    from fontTools.ttLib.tables._c_m_a_p import cmap_format_12
    from fontTools.varLib.instancer import instantiateVariableFont

    font = TTFont(source)
    names = font.getBestCmap()
    missing = sorted(c for c in characters if ord(c) not in names)
    if missing:
        raise SystemExit(f"not in the typeface: {''.join(missing)}")
    turned = {}
    for feature in font["GSUB"].table.FeatureList.FeatureRecord:
        if feature.FeatureTag != "vert":
            continue
        for at in feature.Feature.LookupListIndex:
            for table in font["GSUB"].table.LookupList.Lookup[at].SubTable:
                table = getattr(table, "ExtSubTable", table)
                turned.update(table.mapping)
    for place, character in enumerate(upright):
        names[0xE000 + place] = turned.get(names[ord(character)], names[ord(character)])
    wanted = [ord(c) for c in characters] + [0xE000 + n for n in range(len(upright))]
    table = cmap_format_12(12)
    table.platformID, table.platEncID, table.language, table.cmap = 3, 10, 0, names
    small = {k: v for k, v in names.items() if k < 0x10000}
    from fontTools.ttLib.tables._c_m_a_p import cmap_format_4
    basic = cmap_format_4(4)
    basic.platformID, basic.platEncID, basic.language, basic.cmap = 3, 1, 0, small
    font["cmap"].tables = [basic, table]
    options = subset.Options()
    options.layout_features = []
    options.hinting = False
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.drop_tables += ["GSUB", "GPOS", "GDEF", "BASE", "VORG", "vhea", "vmtx", "DSIG"]
    cutter = subset.Subsetter(options)
    cutter.populate(unicodes=wanted)
    cutter.subset(font)
    # Cut first and set the weight after: the other way round takes minutes.
    font = instantiateVariableFont(font, {"wght": 500})
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 6):
            record.string = "CobaltMincho" if record.nameID == 6 else "Cobalt Mincho"
    font.save(out)


def main(texts, jmdict, out):
    from sudachipy import Dictionary as Analyser, SplitMode

    os.makedirs(os.path.join(out, "stories"), exist_ok=True)
    tokenizer = Analyser().create()
    dictionary = Dictionary(jmdict)
    entries, count = Entries(), 0
    for slug, name, english, roman, author, years, printed in stories.STORIES:
        raw = open(os.path.join(texts, name + ".txt"), encoding="utf8").read().replace("\r\n", "\n")
        title, writer = stories.title_and_author(raw)
        head = stories.Paragraph(title, TITLES.get(slug, []))
        lines = [
            f"title {set_line(head, tokenizer, SplitMode.C, dictionary, entries)[1:]}",
            f"writer {writer}", f"english {english}", f"roman {roman}", f"author {author}",
            f"years {years}", f"printed {printed}",
        ]
        colophon = [l for l in stories.colophon(raw).split("\n") if l.strip()]
        lines += [f"source {l.strip()}" for l in colophon]
        told = stories.paragraphs(raw)
        lines.append(f"length {sum(len(re.sub(r'[　 ]', '', p.text)) for p in told)}")
        lines.append("---")
        for paragraph in told:
            line = set_line(paragraph, tokenizer, SplitMode.C, dictionary, entries)
            count += line.count("/")
            lines.append(line)
        body = "\n".join(lines) + "\n"
        with open(os.path.join(out, "stories", slug + ".txt"), "w", encoding="utf8") as file:
            file.write(body)
    if placed.unused():
        raise SystemExit("corrections that match nothing: " + ", ".join(placed.unused()))
    listed = "\n".join(entries.lines) + "\n"
    with open(os.path.join(out, "entries.txt"), "w", encoding="utf8") as file:
        file.write(f"{dictionary.date}\n{listed}")
    foreign = {c for l in entries.lines for part in l.split("\t")[3:] for c in part if ord(c) > 0x24F}
    print(f"{len(stories.STORIES)} stories, {count} words, {len(entries.lines)} entries, "
          f"dictionary of {dictionary.date}")
    print("beyond Latin in the meanings:", "".join(sorted(foreign)))


# The readings of the titles, from the romanised titles in the library's own
# catalogue: the files print titles without them.
TITLES = {
    "tebukuro": [(0, 2, "てぶくろ"), (3, 4, "か")], "ryoriten": [(0, 2, "ちゅうもん"), (3, 4, "おお"), (5, 8, "りょうりてん")],
    "budo": [(0, 2, "ひとふさ"), (3, 5, "ぶどう")], "kumo": [(0, 2, "くも"), (3, 4, "いと")],
    "gon": [(2, 3, "ぎつね")], "yume": [(0, 3, "ゆめじゅうや")], "lemon": [(0, 2, "れもん")], "takasebune": [(0, 3, "たかせぶね")],
}

if __name__ == "__main__":
    main(*sys.argv[1:])
