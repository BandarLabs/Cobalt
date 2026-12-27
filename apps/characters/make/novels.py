"""Chooses the novels whose casts the app carries.

    python3 -I novels.py pg_catalog.csv.gz [most] > novels.tsv

The catalogue is Project Gutenberg's own list of its books. A book is taken
when its author is in authors.txt and the catalogue files it as a novel, or
when famous.txt names it. Nothing else decides what is famous, so both lists
are short enough to be read and argued with.
"""
import csv, gzip, pathlib, re, sys, unicodedata

HERE = pathlib.Path(__file__).resolve().parent
NOT_NOVELS = re.compile(
    r"\b(stories|tales|sketches|essays|poems|plays?|works of|complete works|letters|diary of samuel|"
    r"index|widger|quotations|lectures|memoirs? of the life|biograph|history of england|speeches|"
    r"short|abridg|simplified|syllable|illustrations|preface|appendix|review|autobiography of (mark|anthony|benvenuto)|"
    r"vol(ume)?s?\.? *([ivx]+|\d+)|v\. ?\d|part \d|book \d|omnibus|chronicles and|selections?|readings?)\b", re.I)
PIECE = re.compile(r"(\bvol(ume|\.)|, v\. ?\d|\bcomplete in|\(of \d|\bpart (\d|[ivx]+\b|one|two|three|first|second)|chapters? \d|—volume|, volume)", re.I)

# The ten with written lists, each with its place among the famous.
WRITTEN = [
    (5, ("2554", "Dostoevsky, Fyodor", "Crime and Punishment")),
    (8, ("1399", "Tolstoy, Leo", "Anna Karenina")),
    (9, ("2600", "Tolstoy, Leo", "War and Peace")),
    (11, ("1184", "Dumas, Alexandre", "The Count of Monte Cristo")),
    (13, ("28054", "Dostoevsky, Fyodor", "The Brothers Karamazov")),
    (15, ("135", "Hugo, Victor", "Les Misérables")),
    (17, ("145", "Eliot, George", "Middlemarch")),
    (20, ("599", "Thackeray, William Makepeace", "Vanity Fair")),
    (28, ("1023", "Dickens, Charles", "Bleak House")),
    (35, ("2638", "Dostoevsky, Fyodor", "The Idiot")),
]

def fold(text):
    text = "".join(c for c in unicodedata.normalize("NFD", text) if not unicodedata.combining(c))
    return re.sub(r"[^a-z0-9]+", " ", text.lower().replace("æ", "ae").replace("œ", "oe").replace("ø","o").replace("ł","l")).strip()

def short(title):
    title = re.split(r"[;:\n\r]|, or,|\bor,| — |--", title)[0]
    return re.sub(r"^(the|a|an) ", "", fold(title))

def lines(name):
    path = HERE / name
    for line in path.read_text(encoding="utf-8").splitlines() if path.exists() else []:
        if line.strip() and not line.startswith("#"):
            yield line.strip()

SMALL = set("a an and as at but by de des du for from in into la le of on or over the to under up with".split())

def named(title):
    """The title in the capitals English prints titles in."""
    words = title.split()
    out = []
    for at, word in enumerate(words):
        bare = re.sub(r"[^\w]", "", word)
        if at in (0, len(words) - 1) or bare not in SMALL:
            letter = next((n for n, c in enumerate(word) if c.isalpha()), None)
            if letter is not None and bare.islower() and not word.startswith("d'"):
                word = word[:letter] + word[letter].upper() + word[letter + 1:]
        out.append(word)
    return " ".join(out).replace("...", "").strip()

def filed(author):
    """Family name, then given names, without ranks."""
    author = re.sub(r"\([^)]*\)", "", author)
    author = re.sub(r"\s*,\s*(active |approximately )?(\d{2,4}\??( BCE)?)?-?(\d{2,4}\??)?$", "", " ".join(author.split())).strip(" ,")
    family, *given = [part.strip() for part in author.split(",")]
    family = {"Dostoyevsky": "Dostoevsky", "Lytton": "Bulwer-Lytton"}.get(family, family)
    given = [part for part in given if not re.match(r"(Mrs\.|Sir|Baron|Baroness|Earl .*|graf|Freiherr.*|Jr\.)$", part)]
    first = given[0] if given else ""
    first = {"Edward Bulwer Lytton": "Edward", "Emmuska Orczy": "Emmuska", "Friedrich Heinrich Karl": "Friedrich"}.get(first, first)
    # Those the catalogue has under a husband's name, or without their own.
    first = {
        "Wood, Henry": "Mrs. Henry", "Ward, Humphry": "Mrs. Humphry", "Rowson, ": "Susanna",
        "Oliphant, ": "Margaret", "Pr\u00e9vost, abb\u00e9": "Abb\u00e9",
    }.get(f"{family}, {first}", first)
    return f"{family}, {first}" if first else family

def main():
    rows = [r for r in csv.DictReader(gzip.open(sys.argv[1], "rt", encoding="utf-8"))
            if r["Type"] == "Text" and r["Language"] == "en"]
    by_id = {int(r["Text#"]): r for r in rows}
    left_out = {int(l.split()[0]) for l in lines("left-out.txt")}
    chosen, seen = [], set()
    def take(r, rank):
        key = (fold(r["Authors"].split(",")[0]), short(r["Title"]))
        if key in seen or int(r["Text#"]) in left_out:
            return False
        seen.add(key)
        chosen.append((rank, r))
        return True
    for line in lines("famous.txt"):
        numbers = [int(n) for n in line.split()[0].split("+")]
        if numbers[0] in by_id: take({**by_id[numbers[0]], "Volumes": numbers}, 0)
        else: print("not in the catalogue:", line, file=sys.stderr)
    editions, by_author = {}, {}
    for r in rows:
        key = (fold(r["Authors"].split(",")[0]), short(r["Title"]))
        editions[key] = editions.get(key, 0) + 1
        first = fold(r["Authors"].split(";")[0]).split()
        if first and "[" not in r["Authors"].split(";")[0]:
            by_author.setdefault(first[0], []).append((set(first), r))
    famous = len(chosen)
    rank = 0
    for line in lines("authors.txt"):
        rank += 1
        name, most = line.rsplit("=", 1)
        name, most = name.strip(), int(most)
        parts = fold(name).split()
        found = []
        for words, r in by_author.get(parts[0], []):
            if not words.issuperset(parts): continue
            shelf, subject, title = r["Bookshelves"], r["Subjects"], r["Title"]
            if "Category: Novels" not in shelf and "Best Books Ever" not in shelf: continue
            if NOT_NOVELS.search(title) or PIECE.search(title): continue
            if re.search(r"short stories|juvenile fiction -- pictures|poetry$|criticism|drama$", subject, re.I) and "Best Books Ever" not in shelf: continue
            key = (fold(r["Authors"].split(",")[0]), short(title))
            score = 4*("Classics of Lit" in shelf) + 6*("Best Books Ever" in shelf) + 4*("Harvard" in shelf) + 2*("Movie" in shelf or "Banned" in shelf) + 3*(editions[key]-1)
            found.append((-score, int(r["Text#"]), r))
        found.sort(key=lambda f: f[:2])
        got = 0
        for _, _, r in found:
            if got == most: break
            # An author's first novels come before the tenth of a greater one.
            got += take(r, rank + 25 * got)
        if not found: print("nothing by", name, file=sys.stderr)
    chosen[famous:] = sorted(chosen[famous:], key=lambda c: c[0])
    names = {line.split(" ", 1)[0]: line.split(" ", 1)[1] for line in lines("titles.txt")}
    out = []
    for _, r in chosen[: int(sys.argv[2]) if len(sys.argv) > 2 else None]:
        volumes = "+".join(map(str, r.get("Volumes", [r["Text#"]])))
        title = re.sub(r"^Tales and Novels — Volume \d+\n", "", r["Title"].strip())
        title = " ".join(title.split("\n")[0].split())
        title = re.split(r"[;:]|, or,|, Or,|\. Or,| — | - Complete|, (?:v\.|Vol|Complete)|, volume| \[| \(", title)[0].strip(" ,")
        title = names.get(volumes.split("+")[0]) or named(title)
        out.append((volumes, filed(r["Authors"].split(";")[0]), title))
    for place, book in WRITTEN:
        out.insert(place, book)
    for book in out:
        print(*book, sep="\t")

if __name__ == "__main__":
    main()
