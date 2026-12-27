#!/usr/bin/env python3
"""Makes src/picks.txt, the entries of the memos the first screen offers.

    python3 -I tools/picks.py rfc-index.txt

The list comes from https://www.rfc-editor.org/rfc-index.txt. The numbers are
chosen by hand and kept in src/picks.rs; everything said about them is copied
from the list. Run it again when a memo here has been replaced by a newer one:
it stops and says so.
"""
import os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.join(HERE, "..", "src", "picks.rs")
OUT = os.path.join(HERE, "..", "src", "picks.txt")
# Kept although it has been replaced, because it is read for its history.
OLD = {793}


def entries(text):
    for paragraph in re.split(r"\n\s*\n", text.replace("\r\n", "\n")):
        joined = re.sub(r"(?<=[A-Za-z0-9])-\s*\n\s+(?=\S)", "-", paragraph)
        number, _, rest = " ".join(joined.split()).partition(" ")
        cut = rest.find(" (Format:")
        if paragraph[:1] == " " or not number.isdigit() or cut < 0:
            continue
        yield int(number), rest[:cut].rstrip(". "), rest[cut:]


def names_apart(body):
    end = len(body)
    while (at := body.rfind(". ", 0, end)) >= 0:
        end = at
        word = body[:at].split(" ")[-1]
        before = body[: at - len(word)]
        initial = all(len(p) == 1 and p.isupper() for p in re.split(r"[.\-]", word))
        run = 0 < len(word) <= 3 and word.isalpha() and word.isupper() and before.endswith(", ")
        if not (initial or run or word in ("Ed", "Jr", "Sr", "St")):
            return body[:at], body[at + 2 :]
    return body, ""


def main():
    source = open(SOURCE, encoding="utf-8").read()
    table = source[source.index("SHELVES") :]
    wanted = {int(n) for run in re.findall(r"&\[([\d,\s]+)\]", table) for n in re.findall(r"\d+", run)}
    text = open(sys.argv[1], encoding="utf-8").read()
    month, day, year = re.search(r"CREATED ON: (\d+)/(\d+)/(\d+)", text).groups()
    months = "January February March April May June July August September October November December".split()
    lines = []
    for number, body, tail in entries(text):
        if number not in wanted:
            continue
        body, _, date = body.rpartition(". ")
        title, authors = names_apart(body)

        def memos(name):
            found = re.search(r"\(" + name + r" ([^)]*)\)", tail)
            return ",".join(str(int(n)) for n in re.findall(r"RFC(\d+)", found.group(1))) if found else ""

        if memos("Obsoleted by") and number not in OLD:
            sys.exit(f"RFC {number} has been replaced by {memos('Obsoleted by')}")
        status = re.search(r"\(Status: ([^)]*)\)", tail).group(1)
        lines.append("\t".join([str(number), title, authors, date, status, memos("Obsoletes"), memos("Obsoleted by"), memos("Updates"), memos("Updated by"), "t" if "TXT" in tail else ""]))
    missing = wanted - {int(line.split("\t")[0]) for line in lines}
    if missing:
        sys.exit(f"not in the list: {sorted(missing)}")
    with open(OUT, "w", encoding="utf-8") as out:
        out.write(f"rfc-list-1\t{int(day)} {months[int(month) - 1]} {year}\n")
        out.write("".join(line + "\n" for line in lines))
    print(len(lines), "memos,", os.path.getsize(OUT), "bytes")


main()
