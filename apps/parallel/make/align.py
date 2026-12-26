"""Two editions of one chapter matched sentence by sentence.

The method is the one crates/kobo-parallel-host uses, so what is bundled and
what an owner makes on a computer are matched alike. Three published ideas, in
our own code:

* sentence lengths, W. A. Gale and K. W. Church, "A Program for Aligning
  Sentences in Bilingual Corpora", Computational Linguistics 19 (1993);
* words that look alike in both languages, M. Simard, G. F. Foster and
  P. Isabelle, "Using Cognates to Align Sentences in Bilingual Corpora" (1992);
* a second pass that uses the word pairs the first pass found, the idea of
  D. Varga and others, "Parallel corpora for medium density languages" (2005).
"""

import math
import re
import unicodedata
from collections import Counter, defaultdict

# How many sentences each side gives to one pair, and how likely that is. The
# first six are Gale and Church's figures. The three-sentence shapes are ours:
# nineteenth-century translators join short sentences freely.
SHAPES = [
    ((1, 1), 0.89),
    ((1, 0), 0.00495),
    ((0, 1), 0.00495),
    ((2, 1), 0.0445),
    ((1, 2), 0.0445),
    ((2, 2), 0.011),
    ((3, 1), 0.006),
    ((1, 3), 0.006),
    ((3, 2), 0.002),
    ((2, 3), 0.002),
    ((4, 1), 0.001),
    ((1, 4), 0.001),
]
VARIANCE = 6.8
# What a pair pays for running across a paragraph that ends on one side only,
# and what two paragraphs ending together earn, in the units of the length cost
# (a hundred times the natural logarithm).
CROSSING = 60
ONE_ENDS = 45
BOTH_END = -90
WORD = re.compile(r"[^\W\d_]+|\d+", re.UNICODE)

ABBREVIATIONS = {
    "mr", "mrs", "ms", "dr", "st", "m", "mm", "mme", "mlle", "sr", "sra",
    "srta", "d", "sig", "hr", "fr", "prof", "rev", "gen", "col", "capt",
    "lieut", "esq", "messrs", "jr", "etc", "no", "vol", "p", "pp", "cf",
    "usted", "ud", "uds", "vd", "vds", "bzw", "usw", "z", "dott",
}
ABBREVIATIONS.discard("usted")
CLOSERS = "\"'”’»)]_"
OPENERS = "\"'“‘«„¿¡([_—–-»"


def sentences(paragraph):
    """Cuts a paragraph after a full stop that really ends a sentence."""
    out = []
    start = 0
    index = 0
    text = paragraph
    while index < len(text):
        if text[index] not in ".!?…":
            index += 1
            continue
        stop = index
        while index < len(text) and text[index] in ".!?…":
            index += 1
        while index < len(text) and text[index] in CLOSERS:
            index += 1
        # A closing dash belongs to the speech it ends in Italian print.
        rest = text[index:]
        if rest.startswith(" —") and (len(rest) == 2 or rest[2] == " "):
            after = rest[2:].lstrip()
            if after[:1].isupper() or not after:
                index += 2
                rest = text[index:]
        if not rest:
            break
        if not rest[0].isspace():
            continue
        after = rest.lstrip().lstrip(OPENERS).lstrip()
        if not after or not (after[0].isupper() or after[0].isdigit()):
            continue
        before = re.search(r"([^\W\d_]+)$", text[start:stop])
        if text[stop] == "." and index - stop == 1 and before:
            word = before.group(1)
            if word.lower() in ABBREVIATIONS or (len(word) == 1 and word.isupper()):
                continue
        out.append(text[start:index].strip())
        start = index
    tail = text[start:].strip()
    if tail:
        out.append(tail)
    return out


def fold(word):
    plain = unicodedata.normalize("NFD", word.lower())
    return "".join(c for c in plain if not unicodedata.combining(c))


def words(text):
    return [fold(w) for w in WORD.findall(text)]


def key(word):
    """What two languages' spellings of one word have in common."""
    return word if word.isdigit() else word[:4]


def running(values):
    out = [0]
    for value in values:
        out.append(out[-1] + value)
    return out


def tail_cost(delta):
    p = max(math.erfc(abs(delta) / math.sqrt(2)), 1e-12)
    return -100 * math.log(p)


class Side:
    def __init__(self, paragraphs):
        self.text = []
        self.ends = []  # this sentence closes its paragraph
        for paragraph in paragraphs:
            cut = sentences(paragraph)
            for place, sentence in enumerate(cut):
                self.text.append(sentence)
                self.ends.append(place + 1 == len(cut))
        self.length = [len(t) for t in self.text]
        self.words = [words(t) for t in self.text]


def align(first, second, ratio, rarity, lexicon):
    """The cheapest list of (i, j, i2, j2) pairs that covers both sides."""
    n, m = len(first.text), len(second.text)
    inf = float("inf")
    best = [[inf] * (m + 1) for _ in range(n + 1)]
    back = [[None] * (m + 1) for _ in range(n + 1)]
    best[0][0] = 0.0
    priors = [(shape, -100 * math.log(p)) for shape, p in SHAPES]
    left_keys = [{key(w) for w in ws if len(w) >= 4 or w.isdigit()} for ws in first.words]
    right_keys = [{key(w) for w in ws if len(w) >= 4 or w.isdigit()} for ws in second.words]
    left_words = [set(ws) for ws in first.words]
    right_words = [set(ws) for ws in second.words]
    worth = {}

    def shared(i, j):
        got = worth.get((i, j))
        if got is None:
            got = sum(rarity.get(k, 0) for k in left_keys[i] & right_keys[j])
            if lexicon:
                found = 0.0
                there = right_words[j]
                for w in left_words[i]:
                    choices = lexicon.get(w)
                    if choices:
                        found += max((s for t, s in choices.items() if t in there), default=0)
                got += 55 * found
            worth[(i, j)] = got
        return got

    # Running totals, so what a pair holds is two subtractions.
    l_sum = running(first.length)
    r_sum = running(second.length)
    l_ends = running(first.ends)
    r_ends = running(second.ends)
    scale = [1 / math.sqrt(max(k, 1)) for k in range(6)]
    band = abs(n - m) + max(30, (n + m) // 16)
    for i in range(n + 1):
        middle = i * m // max(n, 1)
        for j in range(max(0, middle - band), min(m, middle + band) + 1):
            here = best[i][j]
            if here == inf:
                continue
            for (a, b), prior in priors:
                x, y = i + a, j + b
                if x > n or y > m:
                    continue
                l1 = l_sum[x] - l_sum[i]
                l2 = r_sum[y] - r_sum[j]
                mean = (l1 + l2 / ratio) / 2
                delta = (l2 - l1 * ratio) / math.sqrt(max(mean, 1) * VARIANCE)
                cost = here + prior + min(tail_cost(delta), 900)
                if a and b:
                    gain = 0
                    for p in range(i, x):
                        for q in range(j, y):
                            gain += shared(p, q)
                    # Two long sentences share small words by chance, so what
                    # they share counts for less the more of them there are.
                    cost -= gain * scale[max(a, b)]
                    cost += CROSSING * (l_ends[x - 1] - l_ends[i])
                    cost += CROSSING * (r_ends[y - 1] - r_ends[j])
                    one, two = first.ends[x - 1], second.ends[y - 1]
                    if one and two:
                        cost += BOTH_END
                    elif one or two:
                        cost += ONE_ENDS
                if cost < best[x][y]:
                    best[x][y] = cost
                    back[x][y] = (i, j)
    pairs = []
    i, j = n, m
    while (i, j) != (0, 0):
        if back[i][j] is None:
            raise ValueError("no path through a chapter; the band is too narrow")
        x, y = back[i][j]
        pairs.append((x, y, i, j))
        i, j = x, y
    pairs.reverse()
    return pairs


def rarity_of(chapters):
    """How much one shared spelling is worth: a rare one says more."""
    seen = Counter()
    count = 0
    for first, second in chapters:
        for side in (first, second):
            for ws in side.words:
                count += 1
                seen.update({key(w) for w in ws if len(w) >= 4 or w.isdigit()})
    return {
        k: min(12 * math.log(count / c), 90)
        for k, c in seen.items()
        if count / c > 20
    }


def lexicon_of(chapters, matched):
    """Words that keep turning up opposite each other in the plain pairs."""
    left, right, both = Counter(), Counter(), defaultdict(Counter)
    for (first, second), pairs in zip(chapters, matched):
        for i, j, x, y in pairs:
            if x - i != 1 or y - j != 1:
                continue
            a, b = set(first.words[i]), set(second.words[j])
            left.update(a)
            right.update(b)
            for w in a:
                both[w].update(b)
    out = {}
    for w, there in both.items():
        if left[w] < 3:
            continue
        good = {
            t: 2 * c / (left[w] + right[t])
            for t, c in there.items()
            if c >= 3 and 2 * c / (left[w] + right[t]) >= 0.35
        }
        if good:
            out[w] = good
    return out


def match(chapters):
    """Pairs for every chapter, each given as two lists of paragraphs."""
    sides = [(Side(a), Side(b)) for a, b in chapters]
    ratio = sum(sum(b.length) for _, b in sides) / max(1, sum(sum(a.length) for a, _ in sides))
    rarity = rarity_of(sides)
    matched = [align(a, b, ratio, rarity, None) for a, b in sides]
    for _ in range(2):
        lexicon = lexicon_of(sides, matched)
        matched = [align(a, b, ratio, rarity, lexicon) for a, b in sides]
    return sides, matched, ratio


def unsure(first, second, pair, ratio):
    """A pair whose two sides differ so much in length that one may be wrong."""
    i, j, x, y = pair
    if i == x or j == y:
        return True
    l1, l2 = sum(first.length[i:x]), sum(second.length[j:y])
    mean = (l1 + l2 / ratio) / 2
    return abs(l2 - l1 * ratio) / math.sqrt(max(mean, 1) * VARIANCE) > 3.5
