"""Prints the passages to be read, a minute at a time.

    python3 -I candidates.py WORK_FOLDER FROM TO HOW_MANY [odd|even]

FROM and TO are minutes on the face of the clock, 0 to 719. For each minute the
best passages are printed with what settles their half of the day, or with the
words near them that might, so that whoever reads them can decide. "odd" is
for the minutes that are not a multiple of five and "even" for those that are.
What has been printed once is noted in shown.tsv and is not printed again, and
the picks made so far, in picks.txt, count towards HOW_MANY.
"""

import collections
import json
import pathlib
import re
import sys

# Words that suggest a half of the day without settling it.
CUES = re.compile(
    r"\b(?:morning|breakfast|dawn|sunrise|evening|night|to-?night|afternoon|dinner|supper|dusk|sunset|"
    r"moonlight|moon|dark|darkness|lunch|luncheon|tea|bed|sun|a\. ?m|p\. ?m|midnight|noon|asleep|"
    r"theatre|lamps?|school|office)\b",
    re.I,
)


# What reading turned up often enough to be left out before it: the odds on a
# horse, office hours, collections whose authors the catalogue does not give,
# and regimental histories shelved with the novels.
ODDS = re.compile(
    r"\bodds\b|\bbet(?:ting|s)?\b|\bchances?\b|\bI.ll lay\b|\bfrom (?:five|ten|twenty|half|a quarter)|"
    r"\b(?:five|ten|twenty|twenty-five) to (?:one|two|three|four|five|six|ten)\b(?! by| when| that)",
    re.I,
)
COLLECTION = re.compile(r"best short stor|great short stor|lock and key|historical record|battalion|history of the|"
    r"masterpieces|library of|stories by english|famous .* stories|stories by modern", re.I)


def main():
    folder = pathlib.Path(sys.argv[1])
    first, last = int(sys.argv[2]), int(sys.argv[3])
    many = int(sys.argv[4])
    kind = sys.argv[5] if len(sys.argv) > 5 else ""
    noted = folder / "shown.tsv"
    before = set(noted.read_text().splitlines()) if noted.exists() else set()
    note = open(noted, "a")
    picked = collections.Counter()
    picks = folder / "picks.txt"
    for line in picks.read_text(encoding="utf-8").splitlines() if picks.exists() else ():
        hour, minute = line.split()[0].split(":")
        picked[int(hour) % 12 * 60 + int(minute)] += 1
    faces = collections.defaultdict(list)
    for line in open(folder / "passages.jsonl", encoding="utf-8"):
        passage = json.loads(line)
        faces[passage["hour"] % 12 * 60 + passage["minute"]].append(passage)
    for face in range(first, last + 1):
        if kind and (kind == "odd") != bool(face % 5):
            continue
        shown, books = 0, collections.Counter()
        # Those that settle a half are wanted as well as the best ones.
        ordered = sorted(faces[face], key=lambda p: -p["score"] - (0.8 if p["half"] else 0))
        for passage in ordered:
            if COLLECTION.search(passage["title"]) or not passage["said"].lower().count("minute") and ODDS.search(passage["text"]):
                continue
            mark = f"{face} {passage['book']}.{passage['at']}"
            if shown + picked[face] >= many or books[passage["book"]] or mark in before:
                continue
            note.write(mark + "\n")
            shown += 1
            books[passage["book"]] += 1
            near = passage["before"][-250:] + " " + passage["paragraph"] + " " + passage["after"][:150]
            cues = sorted({cue.lower() for cue in CUES.findall(near)})
            half = passage["half"] or "?"
            print(
                f"{face // 60 or 12}:{face % 60:02}|{passage['book']}.{passage['at']}|{half}|{passage['text']}"
                f"|{passage['title'].splitlines()[0][:32]}" + ("" if passage["half"] else f"|{','.join(cues)}")
            )


if __name__ == "__main__":
    main()
