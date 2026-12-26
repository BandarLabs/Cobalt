"""Turns a chapter of an old chess book into annotated PGN.

The books number their moves, so a run of moves is placed by its number. A run
that carries on from the last move of the main line is the main line. A run
that starts earlier, or that the sentence makes conditional, is a variation.
Moves without a number are only mentioned: they are rewritten in the modern
way when the position leaves exactly one reading, and left as printed when it
does not. Every move that is played is checked by the rules of chess.
"""

import re

from descriptive import MOVE, SQUARE, man, moves, plain, squares, squeeze
from rules import Position, name, square as square_of

NUMBER = re.compile(r"(?<![\w-])(\d{1,2})\s*(?:\.\s*(\.(?:\s?\.)*)|(\.))?\s*$")
ANYKING = re.compile(r"(?:Black |White )?(?:K|King) moves\b")
DOUBT = re.compile(
    r"\b(if|should|had|would|could|might|instead|or|otherwise|either|e\.g|for instance|because|"
    r"against|alternative)\b[^.;]*$",
    re.I,
)
FLIP = re.compile(r"\b(because of|on account of|to prevent|prevents?|to stop|stops?|stopping|against|allow\w*|threat of|answered? (?:by|with)|met by|followed by)\b[^.;]{0,12}$", re.I)


class Trouble(Exception):
    pass


class Found:
    """One written move with the ply it was given, if its number says."""

    def __init__(self, match, ply, king=False):
        self.match, self.ply, self.king = match, ply, king
        self.start, self.end = match.start(), match.end()

    def options(self, position):
        if self.king:
            return [m for m in position.legal() if (position.board[m.start] or "").lower() == "k" and not m.castle]
        return moves(position, self.match)


def scan(text):
    """Splits a paragraph into words and runs of moves."""
    found, last = [], 0
    hits = sorted(
        [(m, False) for m in MOVE.finditer(text)] + [(m, True) for m in ANYKING.finditer(text)],
        key=lambda hit: hit[0].start(),
    )
    parts, run, words_from = [], [], 0
    for match, king in hits:
        if match.start() < last:
            continue
        gap = text[last : match.start()]
        number = NUMBER.search(gap)
        ply = None
        if number:
            ply = 2 * int(number.group(1)) - 2 + (1 if number.group(2) else 0)
            gap = gap[: number.start()]
        joined = run and re.fullmatch(r"[\s,;.:|]*", gap)
        if joined and "|" in gap and ply is not None and run[-1].ply is None:
            joined = False
        if joined and ply is not None and run[-1].ply is not None and ply != run[-1].ply + 1:
            joined = False
        if joined:
            if ply is None and run[-1].ply is not None:
                ply = run[-1].ply + 1
            if ply is not None and run[-1].ply is None:
                for back, item in enumerate(reversed(run)):
                    item.ply = ply - 1 - back
            run.append(Found(match, ply, king))
        else:
            if run:
                parts.append(("run", run))
            begin = last + (number.start() if number else len(gap))
            parts.append(("words", text[words_from:begin]))
            run = [Found(match, ply, king)]
            run[0].start = begin if number else run[0].start
        last = words_from = match.end()
    if run:
        parts.append(("run", run))
    parts.append(("words", text[words_from:]))
    return [p for p in parts if p[1]]


def play(position, run, best=None):
    """Every legal reading of a run, as lists of moves."""
    if not run:
        return [[]]
    out = []
    for move in run[0].options(position):
        for rest in play(position.play(move), run[1:]):
            out.append([move] + rest)
            if len(out) > 24:
                return out
    return out


def longest(position, run):
    for size in range(len(run), 0, -1):
        found = play(position, run[:size])
        if found:
            return size, found
    return 0, [[]]


class Line:
    def __init__(self, position, ply):
        self.first, self.ply = position, ply
        self.positions = [position]
        self.items = []

    def at(self, ply):
        index = ply - self.ply
        return self.positions[index] if 0 <= index < len(self.positions) else None

    @property
    def end(self):
        return self.ply + len(self.positions) - 1

    def add(self, move):
        here = self.positions[-1]
        self.items.append(("move", here.san(move), self.end))
        self.positions.append(here.play(move))

    def say(self, words):
        if words.strip() or (self.items and self.items[-1][0] == "say"):
            if self.items and self.items[-1][0] == "say":
                self.items[-1] = ("say", self.items[-1][1] + words)
            else:
                self.items.append(("say", words))


def mirror(position):
    other = position.copy()
    other.white, other.passing = not position.white, None
    return other


def numbered(sans, ply):
    out = []
    for index, san in enumerate(sans):
        at = ply + index
        if at % 2 == 0:
            out.append(f"{at // 2 + 1}. {san}")
        elif index == 0:
            out.append(f"{at // 2 + 1}... {san}")
        else:
            out.append(san)
    return " ".join(out)


class Entry:
    def __init__(self, title, fen=None, first=0, tags=None):
        self.title, self.tags = title, dict(tags or {})
        self.fen, self.first = fen, first
        self.board = None
        if fen is None or ("k" in fen.split()[0] and "K" in fen.split()[0]):
            self.board = Position(fen) if fen else Position()
        self.main = Line(self.board, first) if self.board else None
        self.stack = [self.main] if self.board else []
        self.log, self.words, self.kept, self.said = [], [], [], 0
        # How much of the stack a new paragraph leaves open: a table that
        # starts again from an earlier move stays open for its own comments.
        self.floor = 1
        # Squares settled by hand, taken in order.
        self.squares = []

    # The main line is settled first, because a comment can talk about moves
    # that are only played later.
    def settle(self, blocks):
        chosen, taken, expected, before = [], set(), self.first, ""
        # A move printed on a line of its own later on outranks one in a sentence.
        printed = [
            (index, value[0].ply)
            for index, (kind, body) in enumerate(blocks)
            if kind == "table"
            for what, value in scan(body)
            if what == "run"
        ]
        for index, (kind, body) in enumerate(blocks):
            if kind not in ("text", "table"):
                continue
            before = ""
            for number, (what, value) in enumerate(scan(body)):
                if what == "words":
                    before = value
                    continue
                forced = re.search(r"([@~])\s*$", before)
                start = value[0].ply
                if start is None:
                    before = "x if "
                    continue
                skip = expected - start
                same = 0 <= skip <= len(value) and all(
                    squeeze(value[i].match.group(0)) == squeeze(chosen[start - self.first + i].match.group(0))
                    for i in range(skip)
                    if 0 <= start - self.first + i < len(chosen)
                )
                if start < self.first:
                    same = False
                doubtful = kind == "text" and (DOUBT.search(before) or before.count("(") > before.count(")"))
                if kind == "text" and any(at > index and ply == start for at, ply in printed):
                    doubtful = True
                if forced:
                    doubtful = forced.group(1) == "~"
                if same and skip < len(value) and not doubtful:
                    chosen += value[skip:]
                    taken.update((index, item.start) for item in value)
                    expected = start + len(value)
                    before = ""
                elif same and skip == len(value) and not doubtful:
                    taken.update((index, item.start) for item in value)
                else:
                    before = "if "
        return chosen, taken

    def solve(self, chosen, figures):
        """Reads the main line, using what follows to decide each doubt."""
        best = [0]
        answers = []
        wanted = {}

        def go(index, position, line):
            if index > best[0]:
                best[0] = index
            if len(answers) > 3:
                return
            if index == len(chosen):
                answers.append(line)
                return
            for move in chosen[index].options(position):
                go(index + 1, position.play(move), line + [move])

        go(0, self.board, [])
        if not answers:
            raise Trouble(f"{self.title}: no legal reading after {best[0]} plies at {chosen[best[0]].match.group(0)!r} (ply {chosen[best[0]].ply})")
        if len(answers) > 1:
            spots = {next(i for i, (a, b) in enumerate(zip(answers[0], other)) if (a.start, a.end) != (b.start, b.end) or a.promotion != b.promotion) for other in answers[1:]}
            self.log.append(f"{self.title}: more than one reading at {[chosen[s].match.group(0) for s in spots]}")
        return answers[0]

    def build(self, blocks, figure=None):
        if not self.board:
            for kind, body in blocks:
                if kind != "fig":
                    self.words.append(clean(re.sub(r"[@~](?=\s*\d)", "", body)))
            return self
        chosen, taken = self.settle(blocks)
        line = self.solve(chosen, figure)
        self.whole = Line(self.board, self.first)
        for move in line:
            self.whole.add(move)
        for index, (kind, body) in enumerate(blocks):
            if kind == "fig":
                if figure:
                    figure(self, body)
                continue
            self.close(self.floor)
            self.paragraph(index, body, line, taken, kind)
        self.close(1)
        return self

    def close(self, depth):
        if len(self.stack) > depth:
            self.recent = self.stack[-1]
        del self.stack[depth:]

    def paragraph(self, index, body, line, taken, kind):
        self.now().say("\n\n")
        spoken = ""
        self.table = kind == "table"
        self.brackets = []
        self.recent = None
        for what, value in scan(body):
            if what == "words":
                words = re.sub(r"[@~]\s*$", "", value)
                self.words_in(words, spoken)
                spoken += words
                continue
            if all((index, item.start) in taken for item in value):
                self.floor = 1
                self.close(1)
                for item in value:
                    if item.ply >= self.main.end:
                        assert item.ply == self.main.end, (self.title, item.ply)
                        choice = len(item.options(self.main.positions[-1])) if item.king else 1
                        self.main.add(line[item.ply - self.first])
                        if choice > 1:
                            self.now().say(" (or any other king move) ")
                spoken = ""
                continue
            text = body[value[0].start : value[-1].end]
            if value[0].ply is not None:
                if self.branch(value):
                    spoken += " . "
                else:
                    self.now().say(text)
                    self.kept.append(f"{self.title}: {text!r} has no legal place")
                continue
            self.mention(value, spoken, text)
            # "ch." also ends a sentence, and the full stop went with it.
            if text.endswith(".") and re.match(r"\s+[A-Z(]|\s*$", body[value[-1].end :]):
                self.now().say(".")
            spoken += text

    def now(self):
        return self.stack[-1]

    def words_in(self, words, spoken):
        # A new sentence without moves in it goes back to the main line.
        if len(self.stack) > 1:
            cut = re.search(r"[.!?)]\s+(?=[A-Z(])", words)
            if words.lstrip()[:1] == ")":
                self.close(max(self.floor, self.brackets.pop() if self.brackets else 1))
            elif cut:
                self.now().say(rewrite(self, words[: cut.end()], spoken))
                self.close(self.floor)
                words = words[cut.end() :]
        self.now().say(rewrite(self, words, spoken))
        for mark in re.findall(r"[()]", words.lstrip().lstrip(")")):
            if mark == "(":
                self.brackets.append(len(self.stack))
            elif self.brackets:
                self.brackets.pop()

    def branch(self, run):
        """Places a numbered run on the board: on the open variation when it
        fits there, otherwise on the main line."""
        ply = run[0].ply
        tries = []
        for depth in range(len(self.stack) - 1, 0, -1):
            here = self.stack[depth].at(ply)
            if here:
                tries.append((depth, self.stack[depth], here))
        here = self.whole.at(ply)
        if here:
            tries.append((0, self.main, here))
        best = (0, None)
        for depth, parent, here in tries:
            size, found = longest(here, run)
            if size > best[0]:
                best = (size, (depth, parent, here, found[0], len(found)))
        size, choice = best
        if size < len(run) and self.recent and len(self.stack) == 1 and self.recent.at(ply) and ply > self.recent.ply:
            # "If instead 2 ..." after a variation has ended: its first moves
            # are shown again, so that the new line starts from the game.
            old = self.recent
            longer, found = longest(old.at(ply), run)
            if longer > size and self.main.at(old.ply):
                new = Line(old.first, old.ply)
                before = old.first
                for after in old.positions[1 : ply - old.ply + 1]:
                    new.add(next(m for m in before.legal() if before.play(m).fen() == after.fen()))
                    before = after
                self.main.items.append(("line", new))
                self.stack.append(new)
                for move in found[0]:
                    new.add(move)
                self.rest(new, run[longer:])
                return True
        if not size:
            self.log.append(f"{self.title}: not legal at {ply // 2 + 1}{'...' if ply % 2 else '.'} {run[0].match.group(0)!r}")
            return False
        if size < len(run):
            self.log.append(f"{self.title}: variation stops before {run[size].match.group(0)!r} at ply {run[size].ply}")
        depth, parent, here, found, count = choice
        if count > 1:
            self.log.append(f"{self.title}: variation {[r.match.group(0) for r in run]} has {count} readings")
        if depth and ply == parent.end:
            self.close(depth + 1)
            new = parent
        elif depth == 0 and ply > self.main.end:
            # The comment looks further ahead than the next move, so there is
            # no place in the game to hang the moves from. They stay as text.
            sans, at = [], here
            for move in found:
                sans.append(at.san(move))
                at = at.play(move)
            self.now().say(numbered(sans, ply))
            self.rest(self.now(), run[size:])
            return True
        else:
            self.close(depth + 1)
            same = 0
            while same < size - 1 and depth == 0 and self.whole.at(ply + same + 1) and self.whole.at(ply + same + 1).fen() == here.play(found[same]).fen():
                here = here.play(found[same])
                same += 1
            if same:
                # Moves the main line has already shown are named, not repeated.
                self.now().say(numbered([self.whole.at(ply + i).san(found[i]) for i in range(same)], ply) + ", ")
                found, ply = found[same:], ply + same
            new = Line(here, ply)
            self.stack[depth].items.append(("line", new))
            self.stack.append(new)
            if self.table:
                self.floor = len(self.stack)
        for move in found:
            new.add(move)
        self.rest(new, run[size:])
        return True

    def rest(self, line, run):
        if run:
            line.say(" " + ", ".join(item.match.group(0).strip() for item in run))

    def contexts(self, spoken):
        """The positions a bare move can belong to, likeliest first."""
        out = []
        if len(self.stack) > 1:
            here = self.now().positions
            out += [here[-1]] + ([here[-2]] if len(here) > 1 else [])
        end = self.main.positions
        after = [end[-1]]
        previous = [end[-2]] if len(end) > 1 else []
        whatif = re.search(r"\b(if|had|instead|better|alternative|not|should|best|might|would|could|also|loses|right|correct|proper)\b", spoken[-160:] or "if", re.I) or not spoken.strip()
        out += previous + after if whatif else after + previous
        ahead = self.whole.at(self.main.end + 1)
        out += [ahead] if ahead else []
        return out

    def mention(self, run, spoken, text):
        white = hinted(spoken)
        if white is None and FLIP.search(re.split(r"(?<=[.!?])\s+(?=[A-Z(])", spoken)[-1]):
            # "To prevent ..." after a move is about the other player's move.
            white = self.now().positions[-1].white
        contexts = self.contexts(spoken)
        both = contexts + [mirror(p) for p in contexts]
        orders = both if white is None else [p for p in both if p.white == white] + [p for p in both if p.white != white]
        flipped = None
        for position in orders:
            found = [line for line in play(position, run) if checks(position, run, line)]
            if found:
                sans, at = [], position
                readings = set()
                for line in found:
                    at, sans = position, []
                    for move in line:
                        sans.append(at.san(move))
                        at = at.play(move)
                    readings.add(" ".join(sans))
                if len(readings) == 1:
                    if len(run) > 1 and position in contexts:
                        at = next((p for p in range(self.main.end, self.first - 1, -1) if self.main.at(p) is position), None)
                        if at is not None and len(self.stack) == 1:
                            new = Line(position, at)
                            self.main.items.append(("line", new))
                            self.stack.append(new)
                            for move in found[0]:
                                new.add(move)
                            return
                    self.now().say(", ".join(readings.pop().split(" ")))
                    self.said += len(run)
                    return
                self.kept.append(f"{self.title}: {text!r} could be {sorted(readings)[:3]}")
                self.now().say(text)
                return
        if len(run) > 1:
            self.kept.append(f"{self.title}: {text!r} at ply {self.main.end}")
            self.now().say(text)
            return
        out = []
        for item in run:
            readings = set()
            for position in [p for p in orders if white is None or p.white == white][:2] if not item.king else []:
                readings = plain(position, item.match)
                if readings:
                    break
            if len(readings) == 1:
                out.append(readings.pop())
            else:
                out.append(item.match.group(0).strip())
                self.kept.append(f"{self.title}: {item.match.group(0)!r} at ply {self.main.end} hint {white} {sorted(readings)[:3]}")
        self.said += 1
        self.now().say(", ".join(out))


def checks(position, run, line):
    """The book marks its checks, so a reading that checks without the mark,
    or the other way round, is the wrong one."""
    for item, move in zip(run, line):
        position = position.play(move)
        if bool(position.check()) != bool(item.match.groupdict().get("check")) and not item.king:
            return False
    return True


def hinted(spoken):
    """The side the sentence is talking about, or None."""
    sentence = re.split(r"(?<=[.!?])\s+(?=[A-Z(])", spoken)[-1]
    names = list(re.finditer(r"\b(White|Black)\b(?! (?:King|square|Queen|Rook|Bishop|Knight|Pawn|piece|side)s?\b)", sentence))
    if not names:
        return None
    white = names[-1].group(1) == "White"
    if FLIP.search(sentence):
        white = not white
    return white


NAMED = re.compile(rf"(?<![A-Za-z0-9-])(?:{SQUARE})(?![A-Za-z0-9])")


def rewrite(entry, words, spoken):
    """Renames the squares in a sentence when the side is plain from it."""

    def one(match):
        if not re.search(r"\d", match.group(0)):
            return match.group(0)
        around = " ".join((spoken + words[: match.start()])[-60:].split()) + " [" + match.group(0) + "] " + " ".join(words[match.end() :][:25].split())
        white = hinted(spoken + words[: match.start()])
        after = re.match(r".{0,40}?\b(White|Black)'s\b", words[match.end():])
        own = re.search(r"\b(White|Black)'s\s*$", words[: match.start()])
        nearest = re.findall(r"\b(White|Black)\b( (?:King|Queen|Rook|Bishop|Knight|K|Q|R|B|Kt)\b)?", re.split(r"(?<=[.!?])\s+(?=[A-Z(])", spoken + words[: match.start()])[-1])
        if own:
            white = own.group(1) == "White"
        elif white is not None and nearest and nearest[-1][1] and (nearest[-1][0] == "White") != white:
            # "The White King at Q 4" counts from White's side whoever the
            # sentence is about.
            white = not white
            entry.log.append(f"{entry.title}: side taken from the nearest man: {around}")
        if white is None:
            found = ()
        else:
            found = squares(match.group(0), white)
        if len(found) == 1:
            entry.said += 1
            return name(found[0])
        if entry.squares:
            chosen = entry.squares.pop(0)
            if chosen != "-":
                assert square_of(chosen) in squares(match.group(0), True) + squares(match.group(0), False), (entry.title, chosen, around)
                return chosen
        entry.kept.append(f"{entry.title}: square: {around}")
        return match.group(0)

    return NAMED.sub(one, words)


def clean(text):
    text = text.replace("|", " ").replace("_", "").replace("--", ", ")
    text = re.sub(r"\[\d+\]", "", text)
    text = re.sub(r"\.{4,}", "", text)
    text = re.sub(r"[ \t]+", " ", text)
    text = re.sub(r" ([,;.:!?)])", r"\1", text)
    text = re.sub(r"\( ", "(", text)
    text = re.sub(r"([,;:])(?:\s*[,;:.])+", r"\1", text)
    text = re.sub(r"[ ]*\n\n[\s]*", "\n\n", text)
    return text.strip(" ")


def wrap(text, width=78):
    lines, line = [], ""
    for word in text.split(" "):
        if line and len(line) + 1 + len(word) > width:
            lines.append(line)
            line = word
        else:
            line = word if not line else line + " " + word
    return "\n".join(lines + [line])


def balance(text):
    """Drops a bracket whose other half went with a variation."""
    open_marks, drop = [], set()
    for index, letter in enumerate(text):
        if letter == "(":
            open_marks.append(index)
        elif letter == ")":
            if open_marks:
                open_marks.pop()
            else:
                drop.add(index)
    drop.update(open_marks)
    text = "".join(letter for index, letter in enumerate(text) if index not in drop)
    return re.sub(r"^[\s,;:.]+", "", text)


def written(line, root=True):
    """A line as PGN movetext pieces."""
    out, need = [], True
    for index, (kind, *body) in enumerate(line.items):
        if kind == "move":
            san, ply = body
            if ply % 2 == 0:
                out.append(f"{ply // 2 + 1}. {san}")
            elif need:
                out.append(f"{ply // 2 + 1}... {san}")
            else:
                out.append(san)
            need = False
        elif kind == "say":
            text = clean(body[0]).strip("\n") if root else clean(body[0]).strip()
            text = balance(re.sub(r"^[,;:.]+\s*", "", text))
            if re.search(r"\w", text):
                out.append("{" + text.strip() + "}")
                need = True
        else:
            inner = written(body[0], False)
            if inner:
                out.append("(" + " ".join(inner) + ")")
                need = True
    return out


def pgn(entry, result="*"):
    tags = dict(entry.tags)
    out = [f'[{key} "{value}"]' for key, value in tags.items()]
    if entry.fen:
        out += ['[SetUp "1"]', f'[FEN "{entry.fen}"]']
    out.append(f'[Result "{result}"]')
    body = written(entry.main) if entry.main else ["{" + "\n\n".join(w for w in entry.words if w) + "}"]
    body = [b for b in body if b != "{}"]
    text = []
    for piece in body + [result]:
        # Paragraph breaks inside a comment are kept as blank lines.
        text.append("\n\n".join(wrap(p.strip()) for p in re.split(r"\n\n+", piece)))
    joined, line = [], ""
    for piece in text:
        if "\n" in piece or len(line) + len(piece) > 78:
            if line:
                joined.append(line)
            line = ""
            if "\n" in piece:
                joined.append(piece)
                continue
        line = piece if not line else line + " " + piece
    joined.append(line)
    return "\n".join(out) + "\n\n" + "\n".join(j for j in joined if j) + "\n"


def tidy(line):
    """Takes "Resigns" out of the last remark, because the result says it."""
    for index in range(len(line.items) - 1, -1, -1):
        kind, *body = line.items[index]
        if kind == "move":
            break
        if kind == "say":
            words = re.sub(r"^\W*(?:\d+\. )?(?:(?:White|Black) )?[Rr]esigns\b\.?", "", clean(body[0]))
            line.items[index] = ("say", words)


def count(line):
    total = 0
    for kind, *body in line.items:
        total += 1 if kind == "move" else count(body[0]) if kind == "line" else 0
    return total
