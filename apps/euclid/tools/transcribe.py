"""Turns the TeX of Casey's Elements into the plain text the app is built from.

    python3 -I transcribe.py casey.tex > casey.txt

casey.tex is the LaTeX of Project Gutenberg's edition 21076, John Casey, "The
First Six Books of the Elements of Euclid", Dublin, 1885. The author died in
1891, and the book is in the public domain.

What is kept: each proposition of Books I to IV with its construction, its
proof and its corollaries, and the definitions among them. What is left out:
second proofs, remarks to teachers, exercises, and corollaries that lean on a
diagram of their own. Faults of the printed text are put right in FIXES, and
nothing else in the wording is changed there except as its comments say.

In the text that comes out _AB_ is a name of points, and /so/ is italic.
"""

import re
import sys

BOOKS = [
    r"\mybook{BOOK I}",
    r"{\LARGE BOOK II\@.}",
    r"\mybook{BOOK III}",
    r"\mybook{BOOK IV}",
    r"\mybook{BOOK V}",
]

# Paragraphs left out, by book, proposition and place in the proposition.
LEAVE = {
    "1.2": [6], "1.5": [5, 6, 7, 8, 10, 11], "1.8": [2, 4], "1.13": [3], "1.15": [2],
    "1.18": [3], "1.20": [2], "1.21": [3], "1.24": [4, 5, 6], "1.25": [5, 6],
    "1.26": [6], "1.27": [2], "1.35": [5, 6, 7], "1.36": [2], "1.43": [3],
    "1.45": [6], "1.47": [3, 5, 6], "1.48": [3],
    "2.1": [3, 5, 6, 7, 8, 9, 10, 14], "2.2": [3, 4], "2.3": [3, 4],
    "2.4": [5, 6, 7, 12, 13, 14, 15], "2.5": [4], "2.6": [3, 5, 6, 7, 8],
    "2.7": list(range(5, 16)), "2.8": list(range(5, 13)), "2.9": [5],
    "2.10": list(range(6, 12)), "2.11": [6, 7], "2.12": [7, 8, 9], "2.13": [8, 9],
    "3.1": [3], "3.2": [4], "3.3": [3, 4, 5], "3.7": [9], "3.9": [1], "3.11": [2],
    "3.12": [3, 4, 6, 7, 9], "3.13": [4, 5], "3.16": list(range(3, 10)), "3.18": [2],
    "3.19": [3], "3.21": [8], "3.22": [3, 4], "3.24": [2], "3.29": [1],
    "3.32": [6, 8, 9], "3.35": [17, 18, 20], "3.36": [11],
    "4.12": [5, 6], "4.14": [4, 5], "4.16": [3],
}  # fmt: skip


def braces(s, i):
    depth = 0
    for j in range(i, len(s)):
        depth += {"{": 1, "}": -1}.get(s[j], 0)
        if not depth:
            return s[i + 1 : j], j + 1
    raise ValueError(s[i : i + 80])


def arguments(s, i, count):
    out = []
    for _ in range(count):
        while s[i] in " \n%":
            i = s.index("\n", i) if s[i] == "%" else i
            i += 1
        one, i = braces(s, i)
        out.append(one)
    return out, i


def command(s, name, count, put=lambda a: ""):
    while m := re.search(r"\\" + name + r"(?![A-Za-z])", s):
        got, end = arguments(s, m.end(), count)
        s = s[: m.start()] + put(got) + s[end:]
    return s


def mathematics(m):
    body = m.group(1)
    return re.sub(r"(?<![A-Za-z\\])([A-Z]+)(?![a-z])", r"_\1_", body)


def plain(s):
    s = re.sub(r"(?<!\\)%.*", "", s)
    for name, count in (("index", 1), ("label", 1), ("addcontentsline", 3), ("phantom", 1)):
        s = command(s, name, count)
    s = command(s, "imgflow", 3, lambda a: "\n\n<<figure>>\n\n")
    s = command(s, "imgcent", 2, lambda a: "\n\n<<figure>>\n\n")
    s = command(s, "textsc", 1, lambda a: a[0])
    s = command(s, "textbf", 1, lambda a: "*" + a[0] + "*")
    s = command(s, "emph", 1, lambda a: "/" + a[0] + "/")
    s = command(s, "textit", 1, lambda a: "/" + a[0] + "/")
    for name in ("textsf", "textrm"):
        s = command(s, name, 1, lambda a: a[0])
    s = re.sub(r"\\exhead(in)?\{(.*?)\}", r"\n\n## \2\n\n", s, flags=re.S)
    s = re.sub(r"\\begin\{(footnotesize|small)\}", "", s)
    s = re.sub(r"(\\par)?\\end\{(footnotesize|small)\}", "\n\n", s)
    s = s.replace("\\par", "\n\n")
    s = re.sub(r"\\(medskip|smallskip|bigskip|noindent|indent|displaystyle|q?quad)\b", "", s)
    s = s.replace("\\@", "").replace("\\triangle", "triangle ").replace("\\angle", "angle ")
    s = s.replace("\\therefore", "therefore").replace("\\,.\\,", "·").replace("\\pgram", "parallelogram")
    s = s.replace("---", "—").replace("--", "–").replace("``", "“").replace("''", "”").replace("~", " ")
    s = re.sub(r"\^\{?2\}?", "²", s)
    s = s.replace("\\ ", " ").replace("\\&c.", "and so on").replace("\\&", "and ")
    # Displayed equations: the names in them are marked, the setting is dropped.
    kinds = r"(?:flalign|align|gather|equation|alignat|tabular|array)\*?"

    def display(m):
        body = re.sub(r"\\text\{([^}]*)\}", lambda k: "@" + k.group(1) + "@", m.group(1))
        parts = body.split("@")
        parts[::2] = [re.sub(r"(?<![A-Za-z\\])([A-Z]+)(?![a-z])", r"_\1_", p) for p in parts[::2]]
        body = "".join(parts)
        return " " + re.sub(r"(?<!\\)&", "", body).replace("\\\\", " ") + " "

    s = re.sub(r"\\begin\{" + kinds + r"\}(.*?)\\end\{" + kinds + r"\}", display, s, flags=re.S)
    s = re.sub(r"\\\[(.*?)\\\]", display, s, flags=re.S)
    s = re.sub(r"\\begin\{center\}|\\end\{center\}", "", s)
    s = re.sub(r"\$([^$]*)\$", mathematics, s)
    s = re.sub(r"\\text\{([^}]*)\}", r"\1", s)
    s = re.sub(r"\\[,;!:]", "", s)
    s = re.sub(r"\{\}|\\noindent", "", s)
    return s


def paragraphs(body):
    c = re.split(r"\n## Ex|\n## Q|\n## Mis", plain(body))[0]
    c = re.sub(r"[ \t]*\n[ \t]*", "\n", c)
    c = re.sub(r"(?<!\n)\n(?!\n)", " ", c)
    c = re.sub(r"\n{2,}", "\n", c)
    c = re.sub(r" {2,}", " ", c)
    return [p.strip() for p in c.split("\n") if p.strip()]


def propositions(tex):
    starts = [tex.index(b) for b in BOOKS]
    for book in range(1, 5):
        part = tex[starts[book - 1] : starts[book]]
        found = list(re.finditer(r"\\(myprop|mypropl|mypropflow|mypropflot)(?=\{)", part))
        number = 0
        for k, m in enumerate(found):
            count = 5 if "flo" in m.group(1) else 2
            got, end = arguments(part, m.end(), count)
            stop = found[k + 1].start() if k + 1 < len(found) else len(part)
            number += 1
            says = " ".join(paragraphs(got[1]))
            body = paragraphs(part[end:stop])
            kind = "Problem" if "roblem" in got[0] else "Theorem"
            if (book, number) == (3, 25):
                # III. 26 is set by hand in the body of III. 25.
                cut = next(i for i, p in enumerate(body) if p.startswith("PROP. XXVI"))
                yield f"{book}.{number}", kind, says, body[:cut]
                number += 1
                yield f"{book}.{number}", "Theorem", body[cut + 3], body[cut + 4 :]
                continue
            yield f"{book}.{number}", kind, says, body


def tidy(p):
    p = re.sub(r"\s+", " ", p).strip()
    p = re.sub(r" +([,.;:)])(?!\d)", r"\1", p)
    p = re.sub(r" ?· ?", ".", p)
    # Every number of a proposition, a definition or a postulate in capitals.
    p = re.sub(r"\b(?=[ivxl])x{0,3}(?:xl)?x{0,3}(?:ix|iv|v?i{0,3})\b", lambda m: m.group().upper(), p)
    p = p.replace("/ .", "/.")
    return p


TAGS = (
    ("S", r"^\*Sol\.?\*\.?—"),
    ("D", r"^\*Dem\.?\*\.?—"),
    ("C", r"^/Cor\.? ?/?\.? ?(?:\d+\.?)?/?\.?—"),
    ("N", r"^Def\.—"),
)


def steps(key, body):
    """The kept paragraphs, each as (tag, text), broken lines rejoined."""
    out = []
    for place, p in enumerate(body):
        if place in LEAVE.get(key, []) or p.startswith(("<<figure>>", "\\newpage", "\\Needspace")):
            continue
        for tag, start in TAGS:
            if m := re.match(start, p):
                out.append([tag, p[m.end() :]])
                break
        else:
            # A figure set in the margin splits a paragraph in the TeX.
            joined = out and (not re.search(r"[.:;/)]$", out[-1][1]) or p[0].islower())
            if joined:
                out[-1][1] += " " + p
            else:
                out.append([out[-1][0] if out else "D", p])
    return [(tag, tidy(p)) for tag, p in out]


from fixes import FIXES  # noqa: E402


def main():
    tex = open(sys.argv[1], encoding="utf8").read()
    used = set()
    for key, kind, says, body in propositions(tex):
        lines = [f"== {key} {kind}", f"P {tidy(says)}"]
        lines += [f"{tag} {text}" for tag, text in steps(key, body)]
        whole = "\n".join(lines)
        for k, (old, new) in enumerate(FIXES.get(key, [])):
            if whole.count(old) != 1:
                sys.exit(f"{key}: fix {k} matches {whole.count(old)} times: {old!r}")
            whole = whole.replace(old, new)
        used.add(key)
        print(whole + "\n")
    if set(FIXES) - used:
        sys.exit(f"no such propositions: {set(FIXES) - used}")


if __name__ == "__main__":
    main()
