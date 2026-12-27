"""Writes the kanji Japanese Reader teaches: their strokes, parts and words.

    python kanji.py KANJIVG_XML KANJIDIC2_XML JMDICT_E NOTO_SERIF_JP_TTF OUT_DIR

The typeface is only read here, to leave out the parts it has no letter for;
letters.py cuts it. The script needs fonttools. It stops with a message if a
kanji has no strokes or no meaning, and reports a kanji without a word or one
whose strokes do not number what KANJIDIC counts.
"""

import os
import re
import sys
import xml.etree.ElementTree as ET

KVG = "{http://kanjivg.tagaini.net}"
COUNT = 1000
WORDS = 6

# KanjiVG names a few parts by characters that are not in the typeface, or
# that are drawn there as something else. They are shown by the kanji they
# stand for, and left out if they stand for none.
LEAVE = set("𠆢𠂉𠂇丶丿亅乀乁㇒㇏㇀")

# What a part means as a part, where KANJIDIC gives only the meaning of a rare
# kanji of the same shape, or has no entry. These are descriptions of shapes
# and the traditional names of the radicals.
SHAPES = {
    "⺌": "small, on top", "⺍": "three strokes on top", "⺕": "hand, sideways", "ハ": "legs, eight",
    "ノ": "slanting stroke", "マ": "katakana ma", "ユ": "katakana yu", "ヨ": "katakana yo",
    "ム": "katakana mu", "ネ": "altar", "⻌": "road, walking", "⺮": "bamboo", "⻖": "hill",
    "⻏": "town", "宀": "roof", "冖": "cover", "礻": "altar", "儿": "legs", "冫": "ice",
    "丨": "upright stroke", "一": "one", "彳": "going", "廴": "long stride", "几": "table", "匕": "spoon",
    "⺡": "water", "⺼": "flesh",
    "厂": "cliff", "厶": "private", "又": "right hand", "云": "cloud", "疋": "foot", "广": "lean-to roof",
    "酉": "wine jar", "艮": "stopping", "疒": "sickness", "癶": "feet, spread", "廾": "two hands",
    "禾": "grain", "䒑": "grass, short", "气": "steam", "彡": "bristles", "⺦": "split wood",
    "勹": "wrapping", "𠂊": "wrapping", "匸": "hiding", "凵": "open box", "匚": "box on its side",
    "巛": "river", "屮": "sprout", "虍": "tiger", "殳": "weapon", "弋": "stake", "隹": "short-tailed bird",
    "尢": "lame leg", "豕": "pig",
}


# Parts that KanjiVG calls forms of a kanji they only look like.
APART = set("儿毋冫卩⺍士川戌戍斉歯西")


def plain(meanings):
    """Meanings without the remarks on radicals and on other shapes, which are
    kept, cut short, only for a part that has nothing else."""
    own, cut = [], []
    for meaning in meanings:
        said = re.sub(r"\s*(\(.*|,? ?(as a |standing |showing )?radical\b.*|.*\bvariant\b.*|\d+\*\*.*)$", "", meaning).strip()
        kept = cut if "radical" in meaning or "variant" in meaning else own
        if said and said not in kept:
            kept.append(said)
    return own or cut


def numbers(text):
    return [float(n) for n in re.findall(r"-?(?:\d+\.\d+|\d+|\.\d+)", text)]


def curves(path):
    """The path as absolute cubic curves: a start, then three points each."""
    out, at, before = [], (0.0, 0.0), None
    for command, body in re.findall(r"([a-zA-Z])([^a-zA-Z]*)", path):
        values = numbers(body)
        moved = command.islower()
        points = [
            (x + at[0] * moved, y + at[1] * moved) for x, y in zip(values[::2], values[1::2])
        ]
        kind = command.upper()
        if kind == "M":
            if out:
                raise SystemExit("a stroke in two pieces")
            at = points[0]
            out.append(at)
            continue
        if kind not in "CS":
            raise SystemExit(f"a command this script does not know: {command}")
        size = 3 if kind == "C" else 2
        base = at
        for n in range(0, len(values) // 2, size):
            # Each curve of a long run starts where the last one ended.
            shift = ((at[0] - base[0]) * moved, (at[1] - base[1]) * moved)
            part = [(x + shift[0], y + shift[1]) for x, y in points[n : n + size]]
            if kind == "S":
                turn = before or at
                part.insert(0, (2 * at[0] - turn[0], 2 * at[1] - turn[1]))
            out += part
            before, at = part[1], part[2]
    return out


def strokes(node):
    made = []
    for path in node.iter("path"):
        points = curves(path.get("d"))
        if len(points) < 4:
            raise SystemExit("a stroke with no length")
        made.append(" ".join(str(max(0, min(1090, round(v * 10)))) for p in points for v in p))
    return ";".join(made)


def parts(node, shown):
    """The parts a kanji is made of, one level down, and every part inside it.
    Each is (as drawn, the kanji it is a form of). A part that `shown` refuses
    gives way to the parts inside it."""
    near, deep = [], []

    def name(group):
        element = group.get(KVG + "element")
        return element and (element, group.get(KVG + "original") or element)

    def walk(group, level):
        for child in group.findall("g"):
            found = name(child)
            if found and shown(*found):
                if level == 0 and found not in near:
                    near.append(found)
                if found not in deep:
                    deep.append(found)
                walk(child, level + 1)
            else:
                walk(child, level)

    top = node.find("g")
    walk(top, 0)
    own = top.get(KVG + "element")
    return [p for p in near if p[0] != own], [p for p in deep if p[0] != own]


def kanjidic(path):
    text = re.sub(r"<!DOCTYPE.*?\]>", "", open(path, encoding="utf8").read(), count=1, flags=re.S)
    root = ET.fromstring(text)
    made = {}
    for node in root.iter("character"):
        made[node.find("literal").text] = {
            "freq": int(node.findtext("misc/freq") or 0),
            "count": [int(s.text) for s in node.findall("misc/stroke_count")],
            "on": [r.text for r in node.iter("reading") if r.get("r_type") == "ja_on"],
            "kun": [r.text for r in node.iter("reading") if r.get("r_type") == "ja_kun"],
            "meanings": [m.text for m in node.iter("meaning") if not m.get("m_lang")],
        }
    return made, root.findtext("header/date_of_creation")


SMALL = {"unc", "arch", "obs", "rare", "vulg", "X", "derog", "sl", "net-sl", "dated", "joc", "sens"}


def common_words(path):
    """Words marked common, as (rank, written, read, meaning)."""
    text = open(path, encoding="utf8").read()
    date = re.search(r"JMdict created: ([\d-]+)", text).group(1)
    text = re.sub(r"<!DOCTYPE.*?\]>", "", text, count=1, flags=re.S)
    text = re.sub(r"&([\w-]+);", lambda m: m.group(0) if m.group(1) in ("amp", "lt", "gt", "quot", "apos") else m.group(1), text)
    out = []
    for node in ET.fromstring(text).iter("entry"):
        first = node.find("k_ele")
        if first is None:
            continue
        written = first.findtext("keb")
        marks = {m.text for m in first.findall("ke_pri")}
        if not marks & {"news1", "ichi1", "spec1"}:
            continue
        reading = next(
            (r for r in node.findall("r_ele")
             if r.find("re_nokanji") is None and (not r.findall("re_restr") or written in [x.text for x in r.findall("re_restr")])),
            None,
        )
        senses = [s for s in node.findall("sense") if not SMALL & {m.text for m in s.findall("misc")}]
        if reading is None or not senses or senses[0] is not node.find("sense"):
            continue
        if any(m.text == "uk" for m in senses[0].findall("misc")):
            continue
        rank = next((int(m[2:]) for m in marks if re.fullmatch(r"nf\d\d", m)), 49)
        # The list of basic words says more of what a learner meets than the
        # newspapers the ranks were counted in.
        rank -= 40 * ("ichi1" in marks)
        glosses = [g.text for g in senses[0].findall("gloss") if g.get("g_type") is None][:3]
        meaning = glosses[0]
        for gloss in glosses[1:]:
            if len(meaning) + len(gloss) < 52:
                meaning += "; " + gloss
        out.append((rank, written, reading.findtext("reb"), meaning))
    return out, date


def spoken(kun):
    """Japanese readings once each, with the kana written after the kanji in
    brackets."""
    out = []
    for reading in kun:
        stem, _, rest = reading.strip("-").partition(".")
        written = f"{stem}({rest})" if rest else stem
        # び is ひ as it sounds inside a word, and is not a reading to learn
        # by itself.
        soft = any(o == s + written[1:] for s, v in VOICED.items() if written[0] == v for o in out)
        if written not in out and not soft:
            out.append(written)
    return out[:5]


def hiragana(text):
    return "".join(chr(ord(c) - 0x60) if "ァ" <= c <= "ヶ" else c for c in text)


VOICED = dict(zip("かきくけこさしすせそたちつてとはひふへほ", "がぎぐげござじずぜぞだぢづでどばびぶべぼ"))
HALF = dict(zip("はひふへほ", "ぱぴぷぺぽ"))


def sounds(entry):
    """Every sound a kanji may have inside a word, with the reading it is."""
    out = {}
    for reading in entry["on"] + entry["kun"]:
        plain = hiragana(reading.strip("-").split(".")[0])
        if not plain:
            continue
        forms = {plain}
        for table in (VOICED, HALF):
            if plain[0] in table:
                forms.add(table[plain[0]] + plain[1:])
        if len(plain) > 1 and plain[-1] in "くつちき":
            forms |= {form[:-1] + "っ" for form in set(forms)}
        for form in forms:
            out.setdefault(form, plain)
    return sorted(out.items(), key=lambda item: -len(item[0]))


def chosen_words(kanji, entry, words):
    """The commonest words, each reading of the kanji heard before any twice."""
    heard = sounds(entry)
    left = []
    for rank, written, read, meaning in words.get(kanji, []):
        place, size = written.index(kanji) / len(written), len(read)
        near = [(abs(m.start() / size - place), -len(form), reading)
                for form, reading in heard for m in re.finditer(form, hiragana(read))]
        reading = min(near)[2] if near else ""
        left.append([rank + 3 * max(0, len(written) - 2), written, read, meaning, reading])
    # Past the first dozen the words are those of the law and of old customs.
    left = sorted(left)[:12]
    out, used = [], {}
    while left and len(out) < WORDS:
        best = min(left, key=lambda word: word[0] + 22 * used.get(word[4], 0))
        left.remove(best)
        used[best[4]] = used.get(best[4], 0) + 1
        out.append(best[1:4])
    return out


def main(kanjivg, kanjidic2, jmdict, noto, out):
    from fontTools.ttLib import TTFont

    letters = TTFont(noto).getBestCmap()
    known, made = kanjidic(kanjidic2)

    def meaning_of(element, original):
        if element in SHAPES:
            return SHAPES[element]
        own = plain(known.get(element, {"meanings": []})["meanings"])
        return "; ".join((own or plain(known.get(original, {"meanings": []})["meanings"]))[:2])

    def form(element, original):
        """The kanji a part is looked up by."""
        return element if element in wanted or element in APART or original not in wanted else original

    def shown(element, original):
        one = len(element) == 1 and element not in LEAVE and ord(element) in letters
        return one and len(original) == 1 and ord(original) in letters and bool(meaning_of(element, original))

    ranked = sorted((e["freq"], k) for k, e in known.items() if 0 < e["freq"] <= COUNT)
    wanted = {k for _, k in ranked}
    drawings = {}
    for node in ET.parse(kanjivg).getroot().iter("kanji"):
        drawings[chr(int(node.get("id").split("_")[1], 16))] = node
    everyday, date = common_words(jmdict)
    words = {}
    for word in everyday:
        for kanji in set(word[1]) & wanted:
            words.setdefault(kanji, []).append(word)

    near, deep = {}, {}
    for kanji in wanted:
        near[kanji], deep[kanji] = parts(drawings[kanji], shown)

    # A kanji comes after every kanji inside it, and otherwise by how often it
    # is used.
    order, seen = [], set()

    def add(kanji):
        if kanji in seen:
            return
        seen.add(kanji)
        for part in deep[kanji]:
            if form(*part) in wanted:
                add(form(*part))
        order.append(kanji)

    for _, kanji in ranked:
        add(kanji)

    lines, word_lines, shapes = [], [], {}
    for kanji in order:
        entry = known[kanji]
        drawing = strokes(drawings[kanji])
        count = drawing.count(";") + 1
        if count not in entry["count"]:
            print(f"{kanji}: {count} strokes drawn, KANJIDIC counts {entry['count']}")
        for element, original in near[kanji] + deep[kanji]:
            shapes[element] = (form(element, original), meaning_of(element, original))
        fields = [
            kanji, str(entry["freq"]), "; ".join(plain(entry["meanings"])[:5]), "、".join(dict.fromkeys(r.strip("-") for r in entry["on"][:4])),
            "、".join(spoken(entry["kun"])), "".join(e for e, _ in near[kanji]),
            "".join(dict.fromkeys(form(*p) for p in deep[kanji] if form(*p) != kanji)), drawing,
        ]
        if not entry["meanings"] or not (entry["on"] or entry["kun"]):
            raise SystemExit(f"no meaning or no reading: {kanji}")
        lines.append("\t".join(fields))
        found = chosen_words(kanji, entry, words)
        if not found:
            print("no word:", kanji)
        word_lines.append("\t".join("|".join(word) for word in found))
    part_lines = [f"{e}\t{o}\t{m}" for e, (o, m) in shapes.items()]
    with open(os.path.join(out, "kanji.txt"), "w", encoding="utf8") as file:
        file.write(f"{made}\n" + "\n".join(lines) + "\n")
    with open(os.path.join(out, "words.txt"), "w", encoding="utf8") as file:
        file.write(f"{date}\n" + "\n".join(word_lines) + "\n")
    with open(os.path.join(out, "parts.txt"), "w", encoding="utf8") as file:
        file.write("\n".join(part_lines) + "\n")
    print(f"{len(lines)} kanji, {sum(l.count('|') // 2 for l in word_lines)} words, {len(shapes)} parts")


if __name__ == "__main__":
    main(*sys.argv[1:])
