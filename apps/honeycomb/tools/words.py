"""The word lists this app's puzzles are made from, and how they are sorted.

Four files are fetched, each held to the SHA-256 below, so a list that has
changed since stops the build instead of quietly changing the puzzles:

- ENABLE, the word list that says what counts as a word (public domain).
- 12dicts by Alan Beale (public domain, but for the 2+2+3 lists, which come
  with the notices in ../licenses/AGID.txt). Three of its lists are used: 3of6game,
  words found in at least three of six learner's dictionaries; 3esl, the words
  a learner of English is expected to know; and 2+2+3frq, which sorts the words
  into bands by how often they are met, each with its own forms under it.
- Book frequencies: how often each word is printed, from the Google Books
  Ngram corpus as ranked by the gwordlist project (CC BY 3.0).
- A list of offensive words used only to leave words out (CC BY 4.0). None of
  it is copied into the app.

A word a player has to find must be an everyday one: in 3of6game, with a
headword in 3esl that is in the first fifteen bands, and printed often enough
that the form itself is met. Printed frequency alone asked for "agar" and left
out "steak". Everything else in ENABLE is still taken when it is typed.
"""

import codecs
import hashlib
import io
import pathlib
import re
import urllib.request
import zipfile
from collections import defaultdict

SOURCES = {
    "enable1.txt": (
        "https://norvig.com/ngrams/enable1.txt",
        "61ba1392a5b6199dd161fae7b483cd262fb8a88c0d49bd2c9ecb6753e755697f",
    ),
    "12dicts.zip": (
        "https://downloads.sourceforge.net/wordlist/12dicts-6.0.2.zip",
        "64ac1d35acb66b550c7ebc56e080b62e0bad8f5984d72059dc2e05ac48780e52",
    ),
    "frequency.txt": (
        "https://raw.githubusercontent.com/hackerb9/gwordlist/master/"
        "frequency-alpha-alldicts.txt",
        "4ba1c1e1fe8eb29eed128bb906bb6ee11ed40c19233321b6ad75cbd7139702d6",
    ),
    "offensive.txt": (
        "https://raw.githubusercontent.com/LDNOOBW/"
        "List-of-Dirty-Naughty-Obscene-and-Otherwise-Bad-Words/master/en",
        "af851ecef1d5f212caba17339b12ac39cc2fef7d78c74876f67237644fcee8bd",
    ),
}

# The last band of headwords a puzzle asks for. Fifteen has "toad" and "parrot"
# in it; sixteen begins with words like "lathe".
LAST_BAND = 15
# The rank in print a form must reach: one the bands name themselves, and one
# that is only a regular ending on a word they name.
NAMED_RANK = 45_000
FORMED_RANK = 20_000

HERE = pathlib.Path(__file__).resolve().parent


def fetch(name, folder):
    """The bytes of one source, downloaded once and always checked."""
    address, expected = SOURCES[name]
    path = folder / name
    if not path.exists():
        request = urllib.request.Request(address, headers={"User-Agent": "word-lists"})
        with urllib.request.urlopen(request, timeout=120) as reply:
            path.write_bytes(reply.read())
    data = path.read_bytes()
    found = hashlib.sha256(data).hexdigest()
    if found != expected:
        raise SystemExit(f"{name} has changed: expected {expected}, found {found}")
    return data


def fingerprint(word):
    """FNV-1a in 32 bits, the same sum the app works out for a typed word."""
    value = 0x811C9DC5
    for byte in word.encode("ascii"):
        value = ((value ^ byte) * 0x01000193) & 0xFFFFFFFF
    return value


def lines(path):
    """The entries of a hand-kept list, without its comments."""
    kept = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.split("#", 1)[0]
        kept.extend(line.split())
    return kept


def headed(text):
    """Each word of a 12dicts lemma list with its headword and its band.

    A headword stands at the margin, with its forms indented under it. Only
    the list sorted by frequency has bands, each opened by its number between
    dashes.
    """
    head, band = "", 0
    for line in text:
        opening = re.match(r"-+ *(\d+) *-+", line)
        if opening:
            band = int(opening.group(1))
        elif not line.startswith(" "):
            match = re.match(r"[a-z]+", line)
            head = match.group(0) if match else line.strip()
            if match and re.fullmatch(r"[a-z]+\*?", line.split(" ")[0]):
                yield head, head, band
        else:
            for word in re.findall(r"[a-z]+", line):
                yield head, word, band


class Words:
    """Every ENABLE word, sorted into needed, taken and unlisted."""

    def __init__(self, folder):
        folder.mkdir(parents=True, exist_ok=True)
        valid = set(fetch("enable1.txt", folder).decode("ascii").split())

        archive = zipfile.ZipFile(io.BytesIO(fetch("12dicts.zip", folder)))
        read = lambda name: archive.read(name).decode("latin-1").splitlines()
        # A mark after a word says it was let in on fewer than three
        # dictionaries, so marked words are not asked for.
        learners = {
            word
            for line in read("International/3of6game.txt")
            for word in line.split()
            if re.fullmatch("[a-z]+", word)
        }
        known = {line.strip() for line in read("American/3esl.txt")}
        named, forms = {}, defaultdict(set)
        for head, word, band in headed(read("Lemmatized/2+2+3frq.txt")):
            named.setdefault(word, set()).add((head, band))
        for head, word, _ in headed(read("Lemmatized/2+2+3lem.txt")):
            forms[word].add(head)
        bands = defaultdict(lambda: LAST_BAND + 1)
        for pairs in named.values():
            for head, band in pairs:
                bands[head] = min(band, bands[head])

        rank = {}
        for line in fetch("frequency.txt", folder).decode("utf-8").splitlines():
            fields = line.split()
            if len(fields) < 2 or not fields[0].isdigit():
                continue
            word = fields[1].lower()
            if re.fullmatch("[a-z]+", word):
                rank.setdefault(word, int(fields[0]))

        self.unlisted = self._unlisted(valid, folder)
        set_aside = set(lines(HERE / "set-aside.txt"))
        unknown = set_aside - valid
        if unknown:
            raise SystemExit(f"set-aside.txt has words ENABLE does not: {sorted(unknown)}")
        self.valid = valid
        self.rank = rank

        def band(word):
            """The band of the word's best headword, or none worth having."""
            printed = rank.get(word, NAMED_RANK + 1)
            found = [LAST_BAND + 1]
            if printed <= NAMED_RANK:
                found += [band for head, band in named.get(word, ()) if head in known]
            if printed <= FORMED_RANK:
                found += [bands[head] for head in forms[word] if head in known]
            return min(found)

        # Each word a puzzle may ask for, with its band. A lower one is met
        # more often.
        self.common = {
            word: band(word)
            for word in (valid & learners) - self.unlisted - set_aside
            if band(word) <= LAST_BAND
        }
        for word in lines(HERE / "asked.txt"):
            if word not in valid or word in self.unlisted | set_aside:
                raise SystemExit(f"asked.txt has {word}, which cannot be asked for")
            self.common.setdefault(word, LAST_BAND)

    @staticmethod
    def _unlisted(valid, folder):
        """Words that are taken when typed but never asked for or shown."""
        found = set()
        for entry in fetch("offensive.txt", folder).decode("utf-8").splitlines():
            entry = entry.strip().lower()
            if not re.fullmatch("[a-z]+", entry):
                continue
            found.update((entry, entry + "s"))
        # The list of our own is kept in ROT13, so nobody opening the file, or
        # a search of the source, is shown the words it exists to hide.
        ordinary = set()
        for entry in lines(HERE / "unlisted.rot13"):
            word = codecs.decode(entry, "rot13")
            if word.startswith("!"):
                ordinary.add(word[1:])
            elif word.endswith("*"):
                stem = word[:-1]
                found.update(known for known in valid if known.startswith(stem))
            else:
                found.add(word)
        return (found - ordinary) & valid
