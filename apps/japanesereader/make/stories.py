"""Reads Aozora Bunko text files into paragraphs with their printed readings.

The notation is Aozora's own: 漢字《かんじ》 gives a reading for the kanji run
before it, ｜ marks where a run starts when it is not simply the kanji before
the bracket, and ［＃...］ carries everything the plain text could not: signs in
boxes, emphasis dots, headings and characters outside the usual sets.
"""

import re
from dataclasses import dataclass, field

# Order is the order of the contents page: shortest and plainest first, so a
# learner who starts at the top meets the easier texts before the harder ones.
# slug, file, English name, romanised name, author, author's years, first printed.
STORIES = [
    ("tebukuro", "637_ruby_4095", "Buying Mittens", "Tebukuro o kai ni", "Niimi Nankichi", "1913-1943", "1943"),
    ("yamanashi", "46605_ruby_29758", "Wild Pear", "Yamanashi", "Miyazawa Kenji", "1896-1933", "1923"),
    ("gon", "628_ruby_649", "Gon, the Little Fox", "Gongitsune", "Niimi Nankichi", "1913-1943", "1932"),
    ("ryoriten", "43754_ruby_17594", "The Restaurant of Many Orders", "Chūmon no ōi ryōriten", "Miyazawa Kenji", "1896-1933", "1924"),
    ("budo", "211_ruby_20471", "A Bunch of Grapes", "Hitofusa no budō", "Arishima Takeo", "1878-1923", "1920"),
    ("kumo", "92_ruby_164", "The Spider’s Thread", "Kumo no ito", "Akutagawa Ryūnosuke", "1892-1927", "1918"),
    ("torokko", "43016_ruby_16663", "The Truck", "Torokko", "Akutagawa Ryūnosuke", "1892-1927", "1922"),
    ("yume", "799_ruby_6024", "Ten Nights of Dreams", "Yume jūya", "Natsume Sōseki", "1867-1916", "1908"),
    ("lemon", "424_ruby_19825", "Lemon", "Remon", "Kajii Motojirō", "1901-1932", "1925"),
    ("takasebune", "45245_ruby_21882", "The Takase Boat", "Takasebune", "Mori Ōgai", "1862-1922", "1916"),
]

KANJI = r"[\u3400-\u9fff\uf900-\ufaff々〆ヶ〇]"


@dataclass
class Paragraph:
    text: str
    # (start, end, reading) in characters of `text`.
    ruby: list = field(default_factory=list)
    indent: int = 0
    heading: bool = False
    # Set for the signs on the doors of the restaurant, which the print sets
    # in a box, across the page and centred.
    sign: bool = False


def gaiji(note):
    """The character a ※［＃...］ note describes, from its JIS X 0213 place."""
    place = re.search(r"第[34]水準(\d)-(\d+)-(\d+)", note)
    if not place:
        raise ValueError(f"no JIS place in {note}")
    plane, row, cell = map(int, place.groups())
    lead = b"" if plane == 1 else b"\x8f"
    return (lead + bytes((row + 0xA0, cell + 0xA0))).decode("euc_jisx0213")


def body(raw):
    """The lines of the story itself, between the header and the colophon."""
    parts = re.split(r"^-{20,}$", raw, flags=re.M)
    text = parts[2] if len(parts) >= 3 else raw.split("\n\n", 1)[1]
    text = text.split("\n底本：")[0]
    return text.strip("\n").split("\n")


def colophon(raw):
    return "底本：" + raw.split("\n底本：", 1)[1].strip()


def title_and_author(raw):
    lines = raw.split("\n")
    return lines[0].strip(), lines[1].strip()


def inline(line):
    """Splits one line into plain text, its readings and its emphasis dots."""
    line = re.sub(r"※［＃([^］]*)］", lambda m: gaiji(m.group(1)), line)
    text, ruby = "", []
    start = None
    index = 0
    while index < len(line):
        character = line[index]
        if character == "｜":
            start = len(text)
            index += 1
        elif character == "《":
            end = line.index("》", index)
            reading = line[index + 1 : end]
            if start is None:
                # Never back over kanji that already have a reading.
                fresh = ruby[-1][1] if ruby else 0
                run = re.search(f"{KANJI}+$", text[fresh:])
                if run:
                    start = fresh + run.start()
                else:
                    # A reading over kana or letters covers the run of the
                    # same kind before it.
                    run = re.search(r"[ァ-ヶー]+$|[A-Za-z]+$|[Ａ-Ｚａ-ｚ]+$|[０-９]+$|[ぁ-ん]+$", text[fresh:])
                    start = fresh + run.start()
            ruby.append((start, len(text), reading))
            start = None
            index = end + 1
        elif line.startswith("［＃", index):
            end = line.index("］", index)
            note = line[index + 2 : end]
            dots = re.match(r"「(.+)」に傍点", note)
            if dots:
                word = dots.group(1)
                at = text.rindex(word)
                # Emphasis dots sit where a reading would, one to a character.
                ruby.append((at, at + len(word), "・" * len(word)))
            elif not re.match(r"(「.*」は中見出し|$)", note):
                raise ValueError(f"unread note {note}")
            index = end + 1
        else:
            text += character
            index += 1
    return text, sorted(ruby)


def paragraphs(raw):
    out, indent, sign = [], 0, False
    for line in body(raw):
        heading = "中見出し］" in line
        block = re.search(r"［＃ここから([０-９]+)字下げ([^］]*)］", line)
        if block:
            indent = int(block.group(1))
            sign = "罫囲み" in block.group(2)
            line = line.replace(block.group(0), "")
            if not line.strip():
                continue
        if "［＃ここで字下げ終わり］" in line:
            line = line.replace("［＃ここで字下げ終わり］", "")
            indent, sign, after = 0, False, True
            if not line.strip():
                continue
        own = re.match(r"［＃([０-９]+)字下げ］", line)
        here = indent
        if own:
            here = int(own.group(1))
            line = line[own.end() :]
        right = re.search(r"［＃地から[０-９]+字上げ］", line)
        if right:
            line = line.replace(right.group(0), "")
        text, ruby = inline(line)
        if not text.strip("　 "):
            # A blank line is kept as an empty paragraph: Sōseki's nights and
            # Miyazawa's scenes are parted by them.
            if out and out[-1].text:
                out.append(Paragraph(""))
            continue
        out.append(Paragraph(text, ruby, 0 if heading else here, heading, sign))
    while out and not out[-1].text:
        out.pop()
    return out
