"""The dictionary's own marks, put in the plain words the entries are set in."""

CLASSES = [
    (("v1", "v1-s"), "ichidan verb"),
    (("v5",), "godan verb"),
    (("vk",), "irregular verb"),
    (("vs-i", "vs-s", "vs-c"), "irregular verb"),
    (("vz",), "ichidan verb"),
    (("v2", "v4", "vn", "vr", "v-unspec"), "older verb"),
    (("vs",), "takes suru"),
    (("vt",), "transitive"),
    (("vi",), "intransitive"),
    (("adj-i", "adj-ix"), "adjective"),
    (("adj-na",), "adjective with na"),
    (("adj-no",), "takes no"),
    (("adj-pn", "adj-f"), "before a noun"),
    (("adj-t", "adj-nari", "adj-ku", "adj-shiku"), "older adjective"),
    (("adv-to",), "adverb with to"),
    (("adv",), "adverb"),
    (("aux", "aux-v", "aux-adj", "cop"), "auxiliary"),
    (("conj",), "conjunction"),
    (("ctr",), "counter"),
    (("exp",), "phrase"),
    (("int",), "interjection"),
    (("n-pref", "pref"), "prefix"),
    (("n-suf", "suf"), "suffix"),
    (("num",), "number"),
    (("pn",), "pronoun"),
    (("prt",), "particle"),
    (("n", "n-t", "n-adv", "n-pr"), "noun"),
]

NOTES = {
    "abbr": "short form", "arch": "archaic", "child": "children's word", "col": "spoken",
    "dated": "old-fashioned", "derog": "rude", "fam": "familiar", "fem": "said by women",
    "form": "formal", "hist": "historical", "hon": "honorific", "hum": "humble", "id": "idiom",
    "joc": "joking", "male": "said by men", "obs": "obsolete", "on-mim": "sound or manner",
    "poet": "poetic", "pol": "polite", "rare": "rare", "sl": "slang", "vulg": "vulgar", "euph": "euphemism",
    "proverb": "proverb", "yoji": "four-character word", "name": "a note by this app",
}


def label(pos, misc):
    """The classes of a sense in a few words, each said once."""
    out = []
    for code in pos:
        for codes, words in CLASSES:
            if code in codes or (codes == ("v5",) and code.startswith("v5")) or (
                codes[0] == "v2" and code[:2] in ("v2", "v4")
            ):
                if words not in out:
                    out.append(words)
                break
        else:
            if code != "name" and code != "unc":
                raise SystemExit(f"no words for the class {code}")
    for code in misc:
        if code in NOTES and NOTES[code] not in out:
            out.append(NOTES[code])
    return ", ".join(out)
