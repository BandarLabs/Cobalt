"""Cuts short passages round the times that harvest.py found.

    python3 -I excerpts.py WORK_FOLDER

Reads found.jsonl and adds to passages.jsonl. A passage is one to three whole
sentences of one paragraph and tells one time only. Nothing is rewritten: line breaks become spaces, the underscores
that mark italics are left out, and the typewriter quotes and dashes of the
transcription become printed ones. check.py proves the words against the
source.

The score only decides which passages are read first. Which are used is decided
by reading them, and is written down in chosen.tsv.
"""

import collections
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import harvest  # noqa: E402
import times  # noqa: E402

SHORTEST, LONGEST = 45, 330

ABBREVIATION = re.compile(
    r"(?:\b(?:Mr|Mrs|Ms|Dr|St|Messrs|Mlle|Mme|M|MM|No|Nos|Capt|Col|Gen|Lieut|Lt|Sergt|Sgt|Maj|"
    r"Prof|Rev|Hon|Sr|Jr|Esq|Co|Ltd|Inc|vs|etc|viz|i\.e|e\.g|cf|Supt|Insp|Gov|Pres|Sen|Rep|"
    r"Jan|Feb|Mar|Apr|Aug|Sept|Oct|Nov|Dec|Ave|Bros|ult|inst|prox|[A-Z])|\b[ap]\. ?m)\.$"
)
END = re.compile(r"[.!?…][\"'”’)]*(?=\s+[\"'“‘(—]*[A-Z])")

# A passage with any of these in it is a table, a note or a heading, or leans
# on something printed beside it.
UNFIT = re.compile(
    r"[\[\]{}|=*#<>~^/\\@]|\bIllustration\b|\bFootnote\b|\bchapter\b|\bibid\b|\bvol\.|"
    r"\bpage \d|\b[A-Z]{3,}\b.*\b[A-Z]{3,}\b|\. \. \. \.|\ufffd"
)
# Words the set does without, whatever the passage they are in.
UNKIND = re.compile(
    r"nigg|negro|darky|darkie|coolie|\bcoon\b|chinam|chink|\bjap\b|\bjaps\b|savage|half-breed|"
    r"squaw|redskin|\bsheeny|\bjew|\bkike|\bdago|hottentot|kaffir|cripple|idiot|imbecile|"
    r"lunatic|retard|\brape|raped|harlot|whore|\bslut|bastard|suicide|hanged himself|"
    r"cut his throat|gipsy|gypsy|mulatto|octoroon|heathen|\bfat\b.*\bwoman|\bslave|lynch|"
    r"\bboche|\bhun\b|\bhuns\b|scalp",
    re.I,
)
STOPS = re.compile(r"\btrain|\bexpress\b|station|time-?table|arriv", re.I)

def sentences(text):
    """Where each sentence of a paragraph starts and ends."""
    spans, start = [], 0
    for match in END.finditer(text):
        end = match.end()
        word = text[start : match.start() + 1]
        if text[match.start()] == "." and ABBREVIATION.search(word):
            # "At ten a.m. The door" does end there, and is left whole all the
            # same: a passage a sentence too long is better than half of one.
            continue
        spans.append((start, end))
        start = end + (len(text[end:]) - len(text[end:].lstrip()))
    if text[start:].strip():
        spans.append((start, len(text.rstrip())))
    return spans


def balanced(text):
    """Whether every quotation that opens in the passage closes in it."""
    if text.count('"') % 2 or text.count("“") != text.count("”"):
        return False
    if text.count("(") != text.count(")"):
        return False
    plain = re.sub(r"['’](?:em|tis|twas|till|twere|twill|un|bout|cause|round)\b", "", text, flags=re.I)
    if '"' in text or "“" in text:
        return True
    opened = len(re.findall(r"(?:^|(?<=[\s—(-]))['‘](?=\w)", plain))
    closed = len(re.findall(r"(?<=[.,!?;—-])['’](?=\s|$|[—-])", plain))
    return opened == closed


def printed(text):
    """The passage with the quotes and dashes a printer would use."""
    text = re.sub(r"(?<!\w)_|_(?!\w)", "", text)
    text = re.sub(r"\s*(?:-{2,}|―+)\s*", "—", text)
    text = re.sub(r"(^|[\s—(‘'])\"", r"\1“", text).replace('"', "”")
    text = re.sub(r"(^|[\s—(“])'(?=(?:em|tis|twas|till|twere|twill|un|bout|cause|round)\b)", r"\1’", text, flags=re.I)
    text = re.sub(r"(^|[\s—(“])'", r"\1‘", text).replace("'", "’").replace("ʼ", "’")
    return text


def score(passage, item, entry, count):
    points = 0.0
    length = len(passage)
    points -= abs(length - 170) / 60
    points += {"past": 2, "spoken": 1, "clock": 0.5, "named": 0.5, "figures": 0}[item[5]]
    if harvest.KNOWN.search(entry["authors"]):
        points += 1.5
    if re.search(r"\b(?:clock|watch|exactly|precisely|struck|chimed|looked)\b", passage, re.I):
        points += 0.7
    if STOPS.search(passage):
        points -= 0.8
    if re.match(r"[\"“]?(?:And|But|He|She|It|They|This|That|These|Then|So)\b", passage):
        points -= 0.4
    points -= 0.8 * len(re.findall(r"\d+", passage[: item[0]] + passage[item[1] :]))
    points -= 0.25 * max(0, count - 1)
    points -= 0.3 * max(0, len(re.findall(r"\b[A-Z][a-z]+", passage)) - 6)
    return points


def passages(entry):
    flat = re.sub(r"\s+", " ", entry["text"]).strip()
    spans = sentences(flat)
    all_times = times.find(flat)
    for item in all_times:
        if not times.plausible(flat, item):
            continue
        holds = [i for i, (a, b) in enumerate(spans) if a <= item[0] and item[1] <= b]
        if not holds:
            continue
        here = holds[0]
        best = None
        for first in range(max(0, here - 2), here + 1):
            for last in range(here, min(len(spans), here + 3)):
                if last - first > 2:
                    continue
                a, b = spans[first][0], spans[last][1]
                cut = flat[a:b]
                if not SHORTEST <= len(cut) <= LONGEST or UNFIT.search(cut) or UNKIND.search(cut):
                    continue
                if not re.match(r"[\"“'‘_]*[A-Z]", cut) or not re.search(r"[.!?][\"”'’_)]*$", cut):
                    continue
                if not balanced(cut):
                    continue
                inside = [other for other in all_times if a <= other[0] < b]
                if any(other[2:4] != item[2:4] for other in inside):
                    continue
                moved = (item[0] - a, item[1] - a) + item[2:]
                points = score(cut, moved, entry, last - first + 1)
                if best is None or points > best[0]:
                    best = (points, cut, moved, a)
        if best:
            points, cut, moved, _ = best
            yield {
                "hour": item[2],
                "minute": item[3],
                "half": times.settled_by_words(flat, item),
                "shape": item[5],
                "said": cut[moved[0] : moved[1]],
                "text": printed(cut),
                "raw": cut,
                "score": round(points, 2),
                "book": entry["book"],
                "file": entry["file"],
                "title": entry["title"],
                "authors": entry["authors"],
                "sha256": entry["sha256"],
                "at": entry["at"],
                "before": entry["before"],
                "after": entry["after"],
                "paragraph": flat,
            }


def main():
    """Takes up found.jsonl where the last run left it, as the search goes on
    for hours and reading can start before it ends."""
    folder = pathlib.Path(sys.argv[1])
    found, made, mark = (folder / name for name in ("found.jsonl", "passages.jsonl", "passages.at"))
    start = int(mark.read_text()) if mark.exists() else 0
    seen, faces = set(), collections.Counter()
    if start:
        for line in open(made, encoding="utf-8"):
            passage = json.loads(line)
            seen.add(re.sub(r"\W+", "", passage["raw"].lower()))
            faces[passage["hour"], passage["minute"]] += 1
    with open(found, "rb") as lines, open(made, "a" if start else "w", encoding="utf-8") as out:
        lines.seek(start)
        for line in lines:
            if not line.endswith(b"\n"):
                break
            start += len(line)
            for passage in passages(json.loads(line)):
                key = re.sub(r"\W+", "", passage["raw"].lower())
                if key not in seen:
                    seen.add(key)
                    faces[passage["hour"], passage["minute"]] += 1
                    out.write(json.dumps(passage, ensure_ascii=False) + "\n")
    mark.write_text(str(start))
    print(sum(faces.values()), "passages,", len(faces), "of 720 faces,", sum(1 for f in faces if f[1] % 5), "not on a five")


if __name__ == "__main__":
    main()
