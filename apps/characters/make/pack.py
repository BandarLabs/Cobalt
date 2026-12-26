"""Packs the lists that examples/casts.rs wrote into data/novels.bin.

    python3 -I pack.py FOLDER [OLDER]

FOLDER holds a list for each line of novels.tsv, named by its number, and a
list it does not have yet is taken from OLDER. A list with nobody to speak of
in it is left out, and so is one that is in neither. The novels of short/ are
kept however few people they have, because somebody read them to find out.

The ten novels in casts/ keep their own lists. What is packed for them is only
what reading the text adds: a sentence of the book for each person, and how
often they are named in each chapter.
"""
import pathlib, re, struct, sys, unicodedata, zlib

HERE = pathlib.Path(__file__).resolve().parent
DATA = HERE.parent / "data"
FEWEST_PEOPLE = 5
# As in src/extract/quote.rs, and one for the name they are shown by.
MOST_NAMES = 5
SHORT = {path.stem for path in (HERE / "short").glob("*.txt")}
WITH_RULES = {number for number in SHORT if "\nwith: rules\n" in "\n" + (HERE / "short" / f"{number}.txt").read_text(encoding="utf-8")}
WRITTEN = {
    "1399": "anna-karenina", "1023": "bleak-house", "28054": "brothers-karamazov",
    "1184": "monte-cristo", "2554": "crime-and-punishment", "2638": "the-idiot",
    "145": "middlemarch", "135": "les-miserables", "599": "vanity-fair", "2600": "war-and-peace",
}
# Its contents page is run into its first chapter, so people would be shown
# before they are met.
UNSURE = {"3350"}
LINE = re.compile(r'(\d+) (?:([=:"+!]) )?(.*)')


def folded(text):
    text = unicodedata.normalize("NFD", text.lower().replace("\u2019", "'"))
    return "".join(c for c in text if not unicodedata.combining(c)).replace(".", "").strip()


def spoken(filed):
    """ "Austen, Jane" as it is said."""
    last, *rest = [part.strip() for part in filed.split(",")]
    if not rest:
        return last
    given = rest[0]
    return given if given.split()[-1] == last else f"{given} {last}"


def people(text):
    """The people of a list, as dictionaries, and the lines before them."""
    head, found = [], []
    for line in text.splitlines():
        match = LINE.fullmatch(line)
        if not match:
            if line and not found:
                head.append(line)
            continue
        chapter, mark, words = int(match[1]), match[2], match[3]
        if mark is None:
            found.append({"names": [(chapter, words)], "quotes": [], "seen": []})
        elif mark == "=":
            found[-1]["names"].append((chapter, words))
        elif mark == '"':
            found[-1]["quotes"].append((chapter, words))
        elif mark == "+":
            found[-1]["seen"] = [int(count) for count in words.split()]
    return head, found


def added(written, read):
    """What reading a novel adds to the list somebody wrote for it."""
    head, by_hand = people(written)
    _, by_rule = people(read)
    owners = {}
    for number, person in enumerate(by_hand):
        for chapter, name in person["names"]:
            owners.setdefault(folded(name), {})[number] = chapter
    chosen = {}
    for person in by_rule:
        shared = {}
        for _, name in person["names"]:
            holders = owners.get(folded(name), {})
            if len(holders) == 1:
                (number, chapter), = holders.items()
                shared[number] = min(chapter, shared.get(number, chapter))
        # Somebody who answers to two people of the list answers to neither.
        if len(shared) == 1:
            (number, chapter), = shared.items()
            if sum(person["seen"]) > sum(chosen.get(number, ({"seen": []}, 0))[0]["seen"]):
                chosen[number] = (person, chapter)
    out = [line for line in head if line.startswith(("title", "part"))]
    for number, (person, chapter) in sorted(chosen.items()):
        met = min(first for first, _ in by_hand[number]["names"])
        since = max(met, chapter)
        out += ["", f"{by_hand[number]['names'][0][0]} {by_hand[number]['names'][0][1]}"]
        out += [f'{at} " {words}' for at, words in person["quotes"] if at >= since and len(words) > 60]
        seen = [count if at >= since else 0 for at, count in enumerate(person["seen"], 1)]
        out.append("0 + " + " ".join(map(str, seen)))
    return "\n".join(out) + "\n"


# What `is_one_name` in src/extract/mod.rs refuses, for lists made before it.
NOT_ONE = re.compile(r'^\d+ (?:= )?((?![":!+=])(?:Misses .*|H\u00f4tel .*|Ch\u00e2teau .*|Mother Church|Quoth .*|(?:Luckily|Unluckily|Happily|Fortunately|Unfortunately|Instantly|Suddenly|Presently|Accordingly|Thence)(?: .*)?|(?!M).* (?:Street|Castle|College)|.*(?:--|[\u2014\u201c\u201d?!]).*))$', re.M)


def apart(text, names):
    """The list without these names, which belong to other people."""
    out = []
    for block in text.split("\n\n"):
        lines = block.split("\n")
        for name in names:
            for at, line in enumerate(lines):
                match = LINE.fullmatch(line)
                if not match or match[3] != name or match[2] not in (None, "="):
                    continue
                others = [n for n, l in enumerate(lines) if n != at and LINE.fullmatch(l) and LINE.fullmatch(l)[2] == "="]
                if match[2] is None and not others:
                    # Nobody of the novel's, such as its author.
                    lines = []
                    used.add(name)
                    break
                if match[2] is None:
                    # Another name of theirs heads the entry in its place.
                    lines[at] = lines.pop(others[0]).replace(" = ", " ", 1)
                else:
                    lines.pop(at)
                used.add(name)
                break
        if lines:
            out.append("\n".join(lines))
    return "\n\n".join(out)


# Andrews and Williams are what one person is called.
GIVEN = set("""Adam Andrew Daniel David Edmund Edward Evan George Harri Henry
    Hugh Jacob James John Matthew Morgan Peter Philip Richard Robert Roger
    Stephen Tom Walter William""".split())


def of_a_family(text):
    """Names that mean several people: "Miss Bennets" beside Miss Bennet."""
    names = [m[1] for m in re.finditer(r'^\d+ (?:= )?((?![":+!=] ).+)$', text, re.M)]
    surnames = {name.split()[-1] for name in names if len(name.split()) > 1}
    return [name for name in names
            if name.endswith("s") and name.split()[-1][:-1] in surnames - GIVEN
            and (len(name.split()) == 1 or name.split()[0] in ("Miss", "Mr.", "Mr", "Don"))]


def joined(text, wanted):
    """The list with the entries put together that are one person."""
    head, *blocks = text.strip().split("\n\n")
    names_of = lambda block: [(m[1], int(m[0].split()[0])) for m in re.finditer(r'^\d+ (?:= )?((?![":+!=] ).+)$', block, re.M)]
    for names in wanted:
        theirs = [at for at, block in enumerate(blocks) if any(name in names for name, _ in names_of(block))]
        if not theirs:
            print("nobody to put together:", " = ".join(names))
            continue
        # Who is named most is who the sentences are taken from first.
        entries = [people(blocks[at])[1][0] for at in theirs]
        entries.sort(key=lambda entry: -sum(entry["seen"]))
        held = {}
        for entry in entries:
            for chapter, name in entry["names"]:
                held[name] = min(chapter, held.get(name, chapter))
        met = min(held.values())
        lead = (held.pop(names[0], met), names[0])
        rest = [(chapter, name) for name, chapter in held.items()]
        # The first sentence of all, and then the best of the one named most.
        quotes = [quote for entry in entries for quote in entry["quotes"]]
        first = min(quotes, default=None, key=lambda quote: quote[0])
        chosen = sorted({first, *[quote for quote in quotes if quote != first][:1]} - {None})
        counts = [sum(column) for column in zip(*(entry["seen"] for entry in entries))]
        lines = [f"{lead[0]} {lead[1]}"] + [f"{chapter} = {name}" for chapter, name in rest[:MOST_NAMES]]
        lines += [f'{chapter} " {words}' for chapter, words in chosen]
        lines.append("0 + " + " ".join(map(str, counts)))
        blocks[theirs[0]] = "\n".join(lines)
        for at in reversed(theirs[1:]):
            blocks.pop(at)
    blocks.sort(key=lambda block: min(chapter for _, chapter in names_of(block)))
    return "\n\n".join([head, *blocks]) + "\n"


used = set()


def main():
    wrong = {}
    for line in (HERE / "apart.txt").read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            number, name = line.split(" ", 1)
            wrong.setdefault(number, []).append(name)
    same = {}
    for line in (HERE / "same.txt").read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            number, names = line.split(" ", 1)
            same.setdefault(number, []).append(names.split(" = "))
    folders = [pathlib.Path(folder) for folder in sys.argv[1:]]
    table, blocks, total = [], [], 0
    for line in (HERE / "novels.tsv").read_text(encoding="utf-8").splitlines():
        number, filed, title = line.split("\t")
        if number in UNSURE:
            continue
        paths = [folder / f"{number}.txt" for folder in folders]
        text = next((path.read_text(encoding="utf-8") for path in paths if path.exists()), "")
        if not text:
            continue
        # Mas'r is one name, whichever apostrophe an edition has in it.
        text = re.sub(r'^\d+ (?!["!:+]).+$', lambda line: line[0].replace("\u2019", "'"), text, flags=re.M)
        if number not in SHORT or number in WITH_RULES:
            text = apart(text, wrong.get(number, []) + [m[1] for m in NOT_ONE.finditer(text)] + of_a_family(text))
            text = joined(text, same.get(number, []))
        # One edition numbers its paragraphs in the middle of the lines.
        text = re.sub(r"\{\d+\} ?", "", text)
        if number in WRITTEN:
            name = WRITTEN[number]
            written = (DATA / f"{name}.txt").read_text(encoding="utf-8")
            text, count = added(written, text), len(people(written)[1])
        else:
            name = "pg" + number.replace("+", "-")
            head, count = people(text)
            count = len(count)
            if count < FEWEST_PEOPLE and number not in SHORT:
                continue
            text = re.sub(r"^title: .*\nauthor: .*\n", lambda _: f"title: {title}\nauthor: {spoken(filed)}\n", text)
        chapters = sum(int(part) for part in re.findall(r"^part: .*= (\d+)$", text, re.M))
        packer = zlib.compressobj(9, zlib.DEFLATED, -15)
        block = packer.compress(text.encode()) + packer.flush()
        table.append("\t".join([name, title, spoken(filed), filed, str(chapters), str(len(block))]))
        blocks.append(block)
        total += count
    packer = zlib.compressobj(9, zlib.DEFLATED, -15)
    front = packer.compress(("\n".join(table) + "\n").encode()) + packer.flush()
    out = b"COBCAST1" + struct.pack("<I", len(front)) + front + b"".join(blocks)
    (DATA / "novels.bin").write_bytes(out)
    print(len(table), "novels", total, "people", len(out), "bytes")
    for name in sorted({name for names in wrong.values() for name in names} - used):
        print("not found to take off:", name)


main()
