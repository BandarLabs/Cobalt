"""JMdict, indexed by every written form, for finding the entry of a word."""

import re
import xml.etree.ElementTree as ET
from collections import defaultdict
from dataclasses import dataclass

COMMON = {"news1", "ichi1", "spec1", "spec2", "gai1"}


@dataclass
class Entry:
    seq: int
    kanji: list  # (form, tags)
    kana: list  # (form, restricted to kanji forms, tags)
    senses: list  # (pos, misc, glosses, stagk, stagr, field, info)
    common: bool

    @property
    def usually_kana(self):
        return any("uk" in s[1] for s in self.senses[:1])


def katakana(text):
    return "".join(chr(ord(c) + 0x60) if "ぁ" <= c <= "ゖ" else c for c in text)


def hiragana(text):
    return "".join(chr(ord(c) - 0x60) if "ァ" <= c <= "ヶ" else c for c in text)


class Dictionary:
    def __init__(self, path):
        text = open(path, encoding="utf8").read()
        self.date = re.search(r"JMdict created: ([\d-]+)", text).group(1)
        self.names = dict(re.findall(r'<!ENTITY (\S+) "([^"]+)">', text))
        # Entities are kept as their short codes: the app words them itself.
        text = re.sub(r"<!DOCTYPE.*?\]>", "", text, count=1, flags=re.S)
        text = re.sub(r"&([\w-]+);", lambda m: m.group(0) if m.group(1) in
                      ("amp", "lt", "gt", "quot", "apos") else m.group(1), text)
        self.entries = {}
        self.index = defaultdict(list)
        for node in ET.fromstring(text).iter("entry"):
            entry = self.entry(node)
            self.entries[entry.seq] = entry
            for form, _ in entry.kanji:
                self.index[form].append(entry)
            for form, _, _ in entry.kana:
                self.index[form].append(entry)

    @staticmethod
    def entry(node):
        texts = lambda parent, tag: [x.text for x in parent.findall(tag)]
        kanji = [(k.find("keb").text, texts(k, "ke_inf")) for k in node.findall("k_ele")]
        kana = [
            (r.find("reb").text, texts(r, "re_restr"), texts(r, "re_inf"))
            for r in node.findall("r_ele")
        ]
        senses, pos = [], []
        for sense in node.findall("sense"):
            # A sense with no part of speech keeps the one before it.
            pos = texts(sense, "pos") or pos
            senses.append((
                pos,
                texts(sense, "misc"),
                texts(sense, "gloss"),
                texts(sense, "stagk"),
                texts(sense, "stagr"),
                texts(sense, "field"),
                texts(sense, "s_inf"),
            ))
        marks = {x.text for x in node.iter() if x.tag in ("ke_pri", "re_pri")}
        return Entry(int(node.find("ent_seq").text), kanji, kana, senses, bool(marks & COMMON))


# How the analyser's word classes line up with JMdict's.
CLASSES = {
    "動詞": lambda p: p.startswith("v") and p not in ("vi", "vt"),
    "形容詞": lambda p: p.startswith("adj-i") or p in ("aux-adj", "adj-ku", "adj-shiku"),
    "形状詞": lambda p: p.startswith("adj-na") or p in ("adj-no", "n", "adv", "adj-t"),
    "名詞": lambda p: p.startswith("n") or p in ("adj-no", "adj-na", "vs", "ctr", "num", "suf", "adv"),
    "代名詞": lambda p: p in ("pn", "n"),
    "副詞": lambda p: p.startswith("adv") or p in ("n", "adj-na", "adj-no"),
    "連体詞": lambda p: p in ("adj-pn", "adj-f"),
    "接続詞": lambda p: p in ("conj", "adv", "exp"),
    "感動詞": lambda p: p in ("int", "exp"),
    "助詞": lambda p: p in ("prt", "conj", "exp"),
    "助動詞": lambda p: p.startswith("aux") or p in ("cop", "cop-da", "exp"),
    "接頭辞": lambda p: p in ("pref", "n-pref", "adj-f"),
    "接尾辞": lambda p: p in ("suf", "n-suf", "ctr", "n", "aux-adj", "suf-adj") or p.startswith("v"),
}


def is_kana(text):
    return all("ぁ" <= c <= "ヿ" for c in text)


def score(entry, form, reading, word_class):
    """How well `entry` answers for `form`, read `reading`, used as `word_class`."""
    points = 0
    fits = CLASSES.get(word_class)
    first = entry.senses[0][0]
    if fits:
        if any(fits(p) for p in first):
            points += 6
        elif any(fits(p) for s in entry.senses for p in s[0]):
            points += 4
        else:
            points -= 4
    readings = [hiragana(r) for r, _, _ in entry.kana]
    if reading:
        if hiragana(reading) == readings[0]:
            points += 6
        elif hiragana(reading) in readings:
            points += 5
        else:
            points -= 6
    for place, (written, tags) in enumerate(entry.kanji):
        if written == form:
            points += 3 if place == 0 else 2
            if set(tags) & {"sK", "rK", "iK", "oK"}:
                points -= 1
    if is_kana(form):
        if not entry.kanji:
            points += 3
        elif entry.usually_kana:
            points += 3
        else:
            points -= 1
    if entry.common:
        points += 2
    # Between two that fit alike, the one with more to say is the everyday
    # word: みる is 見る long before it is 看る.
    points += min(len(entry.senses), 9) / 10
    if set(entry.senses[0][1]) & {"arch", "obs", "rare", "dated", "sl", "vulg", "net-sl"}:
        points -= 3
    return points


def best(dictionary, form, reading, word_class, least=4):
    found = [
        (score(e, form, reading, word_class), -place, e)
        for place, e in enumerate(dictionary.index.get(form, []))
    ]
    if not found:
        return None
    points, _, entry = max(found, key=lambda x: x[:2])
    return entry if points >= least else None
