"""Finds clock times written in English prose, in words or in figures.

Used by the script that searches the novels and by the script that checks the
finished set, so a line is held to the same reading both times.
"""

import re

ONES = "one two three four five six seven eight nine".split()
TEENS = (
    "ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen"
).split()
TENS = {"twenty": 20, "thirty": 30, "forty": 40, "fourty": 40, "fifty": 50}

NUMBERS = {}
for value, word in enumerate(ONES, 1):
    NUMBERS[word] = value
for value, word in enumerate(TEENS, 10):
    NUMBERS[word] = value
for word, tens in TENS.items():
    NUMBERS[word] = tens
    for value, one in enumerate(ONES, 1):
        NUMBERS[f"{word}-{one}"] = tens + value
        NUMBERS[f"{word} {one}"] = tens + value
        NUMBERS[f"{one}-and-{word}"] = tens + value
        NUMBERS[f"{one} and {word}"] = tens + value

HOURS = {word: NUMBERS[word] for word in ONES + ["ten", "eleven", "twelve"]}
HOURS.update({str(hour): hour for hour in range(1, 13)})

_words = sorted(NUMBERS, key=len, reverse=True)
MINUTE = r"(?:" + "|".join(re.escape(word) for word in _words) + r"|[1-5]?\d)"
HOUR = r"(?:eleven|twelve|three|seven|eight|four|five|nine|one|two|six|ten|1[0-2]|[1-9])"
# Words that may follow an hour. Without this "ten minutes after two men had
# left" would read as ten past two.
AFTER_HOUR = (
    r"(?=\s*(?:[.,;:!?)\]\"'”’_—-]|$|o['’]\s?clock|[ap]\.? ?m\b|in the|at night|"
    r"by |when |on |that |and |the |to-?night|this |I |he |she |we |they |it |"
    r"exactly|precisely|before |as |a |an |last |yesterday|to-?morrow|there |"
    r"his |her |my |our |Mr|Miss|but |if |until |with |was |is |had |for |of a |"
    r"Greenwich|Standard|sharp|or |from |Sunday|Monday|Tuesday|Wednesday|"
    r"Thursday|Friday|Saturday))"
)
JOIN_PAST = r"(?:past|after|to|before|of|till|until)"

PAST = re.compile(
    rf"\b(?P<min>{MINUTE}|a|half|half[- ]a|(?:a |the |one )?quarter|(?:the )?half)"
    rf"(?P<unit>[- ]minutes?|[- ]mins?\.?)?[- ](?P<join>{JOIN_PAST})[- ]"
    rf"(?P<hour>{HOUR}|noon|midnight|midday|mid-day)\b(?!-)" + AFTER_HOUR,
    re.I,
)
# "Nine forty-seven", "the ten-fifteen". The minute has to be ten or more, or
# to be said with "oh", because "nine two" is not how a time is spoken.
SPOKEN = re.compile(
    rf"\b(?P<hour>eleven|twelve|three|seven|eight|four|five|nine|one|two|six|ten)"
    r"[- ](?P<min>(?:oh?|nought|naught|ought)[- ](?:"
    + "|".join(ONES)
    + r")|(?:ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen)"
    r"|(?:twenty|thirty|forty|fifty)(?:[- ](?:"
    + "|".join(ONES)
    + r"))?)\b(?![- ](?:hundred|thousand|million|pounds|dollars|years|men|miles|feet|cents|degrees|per|minutes|yards|guineas|shillings))",
    re.I,
)
QUICK_SPOKEN = re.compile(
    r"(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)[- ]"
    r"(?:oh?[- ]|n[ao]ught|ought|ten|eleven|twelve|thir|for|fif|six|seven|eight|nine|twen)"
)
FIGURES = re.compile(
    r"(?<![\d.:£$/])(?P<hour>1[0-2]|[1-9])(?P<sep>[.:])(?P<min>[0-5]\d)(?![\d%]|[.:]\d)"
)
CLOCK = re.compile(rf"\b(?P<hour>{HOUR})\s+o['’]\s?clock\b", re.I)
NAMED = re.compile(r"\b(?P<name>midnight|noon|midday|mid-day|noonday)\b", re.I)

# What has to stand near a spoken or figured time for it to be one: "John
# 8.47" and "the odds were nine fifteen" are not clock times.
CONTEXT_BEFORE = re.compile(
    r"(?:\b(?:at|the|by|until|till|from|was|is|exactly|precisely|just|to|and|since|"
    r"past|say|said|says|read|marked|showed|pointed to|time|clock|watch|a|this|that|her|his)[,:—\"“‘' -]*)$",
    re.I,
)
CONTEXT_FIGURE = re.compile(
    r"train|express|a\. ?m|p\. ?m|\bA\.?M|\bP\.?M|o['’]clock|clock|watch|time|"
    r"station|arriv|depart|left|leave|minutes|start|sharp|precisely|exactly|"
    r"morning|evening|night|afternoon|hour",
    re.I,
)
INEXACT = re.compile(
    r"(?:\b(?:about|nearly|almost|towards?|around|some|near|roughly|or|between|"
    r"approximately|not quite|perhaps|hardly|scarcely|within|well|long|soon|"
    r"shortly|close (?:on|upon)|near upon|nigh|somewhere|say|over|under|more than|"
    r"less than|till|until|only a few|a few|few|several|maybe|probably|"
    r"possibly|round|against|circa|before|after|by|hard on|upon|going on|every|"
    r"and|seconds?|half)\s+(?:a\s+|the\s+)?)$",
    re.I,
)
SECONDS = re.compile(r"\bseconds?\b", re.I)


def number(text):
    text = re.sub(r"\s+", " ", text.lower()).strip()
    if text.isdigit():
        return int(text)
    return NUMBERS.get(text)


def _hour(text):
    text = text.lower()
    if text in ("noon", "midday", "mid-day"):
        return 12, "pm"
    if text == "midnight":
        return 12, "am"
    return HOURS[text], None


def _half_of(name_half, minutes_before):
    """The half of the day of a time told from noon or midnight."""
    if name_half is None:
        return None
    if not minutes_before:
        return name_half
    return "am" if name_half == "pm" else "pm"


def find(text):
    """Every time in `text` as (start, end, hour 1..12, minute, half, shape).

    `half` is only set here when the time itself settles it, as "ten minutes to
    midnight" does. `shape` says how the time is written.
    """
    found = []
    taken = []
    low = text.lower()

    def free(start, end):
        return not any(start < b and end > a for a, b in taken)

    # The long patterns are slow, so each runs only over text that holds a word
    # it cannot match without.
    joined = "minute" in low or "min" in low or "quarter" in low or "past" in low or "ty to " in low
    joined = joined or "five to " in low or "ten to " in low or "ty-five to " in low
    for match in PAST.finditer(text) if joined else ():
        raw, unit = match["min"].lower(), match["unit"]
        join = match["join"].lower()
        if raw in ("half", "the half", "half a", "half-a"):
            minute = 30
            if join != "past" and not (join == "after" and not unit):
                continue
        elif raw.endswith("quarter"):
            minute = 15
        elif raw == "a":
            if not unit:
                continue
            minute = 1
        else:
            minute = number(raw)
            if minute is None or not 1 <= minute <= 59:
                continue
            # "Five past nine" is a time; "seven to nine" is a range.
            if not unit and not (join == "past" or (join == "to" and minute in (5, 10, 20, 25))):
                continue
            if not unit and minute % 5 and join != "past":
                continue
        if join in ("till", "until", "of", "before", "after") and not (
            unit or raw.endswith("quarter") or raw == "half"
        ):
            continue
        before = join in ("to", "before", "of", "till", "until")
        hour, half = _hour(match["hour"])
        half = _half_of(half, before)
        if before:
            hour = 12 if hour == 1 else hour - 1
            minute = 60 - minute
        found.append((match.start(), match.end(), hour, minute, half, "past"))
        taken.append((match.start(), match.end()))
    for match in SPOKEN.finditer(text) if QUICK_SPOKEN.search(low) else ():
        if not free(match.start(), match.end()):
            continue
        raw = re.sub(r"^(?:oh?|nought|naught|ought)[- ]", "", match["min"].lower())
        minute = number(raw)
        found.append(
            (match.start(), match.end(), HOURS[match["hour"].lower()], minute, None, "spoken")
        )
        taken.append((match.start(), match.end()))
    for match in FIGURES.finditer(text):
        if free(match.start(), match.end()):
            found.append(
                (match.start(), match.end(), int(match["hour"]), int(match["min"]), None, "figures")
            )
            taken.append((match.start(), match.end()))
    for match in CLOCK.finditer(text) if "clock" in low else ():
        if free(match.start(), match.end()):
            found.append(
                (match.start(), match.end(), HOURS[match["hour"].lower()], 0, None, "clock")
            )
            taken.append((match.start(), match.end()))
    for match in NAMED.finditer(text) if "noon" in low or "mid" in low else ():
        if free(match.start(), match.end()):
            half = "am" if match["name"].lower() == "midnight" else "pm"
            found.append((match.start(), match.end(), 12, 0, half, "named"))
    return sorted(found)


def plausible(text, item):
    """Whether what stands round a time says that it is one, and exact."""
    start, end, _, _, _, shape = item
    before, after = text[:start], text[end:]
    if INEXACT.search(before[-40:]):
        return False
    if re.match(r"\s*(?:or|to)\s+(?:\w+\s+)?(?:minutes?|two|three|half|quarter|so)\b", after, re.I):
        return False
    near = before[-60:] + " " + after[:60]
    if shape == "spoken":
        return bool(CONTEXT_BEFORE.search(before[-20:])) and bool(CONTEXT_FIGURE.search(near))
    if shape == "figures":
        return bool(CONTEXT_FIGURE.search(near))
    return True


# Words close to a time that settle which half of the day it is in.
AM_AFTER = re.compile(
    r"^[\s,\"”’)—-]*(?:o['’]\s?clock)?[\s,]*(?:exactly|precisely|sharp)?[\s,]*(?:"
    r"\(?a\. ?m\b|\(?am\b|\(?A\.? ?M\b|(?:o['’]clock )?(?:in|of) the (?:\w+ )?morning|"
    r"(?:on )?(?:this|that|the next|the following|to-?morrow|yesterday|next) morning|"
    r"(?:on )?(?:Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday) morning)",
)
PM_AFTER = re.compile(
    r"^[\s,\"”’)—-]*(?:o['’]\s?clock)?[\s,]*(?:exactly|precisely|sharp)?[\s,]*(?:"
    r"\(?p\. ?m\b|\(?pm\b|\(?P\.? ?M\b|(?:in|of) the (?:\w+ )?(?:evening|afternoon)|"
    r"(?:on )?(?:this|that|the next|the following|to-?morrow|yesterday|next) (?:evening|afternoon)|"
    r"(?:on )?(?:Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday) (?:evening|afternoon))",
)
NIGHT_AFTER = re.compile(
    r"^[\s,\"”’)—-]*(?:o['’]\s?clock)?[\s,]*(?:exactly|precisely|sharp)?[\s,]*(?:at night|"
    r"to-?night|last night|that night|(?:on )?(?:Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday) night)",
    re.I,
)


def settled_by_words(text, item):
    """The half of the day the words joined to the time give it, if they do."""
    _, end, hour, _, half, _ = item
    if half:
        return half
    after = text[end : end + 60]
    if AM_AFTER.match(after):
        return "am"
    if PM_AFTER.match(after):
        return "pm"
    # "At night" is the evening for six to eleven. For the small hours the
    # books use both, so those are left to be read.
    if NIGHT_AFTER.match(after) and 6 <= hour <= 11:
        return "pm"
    return None
