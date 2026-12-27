"""Reads the old English chess notation, in which each player counts ranks
from their own side and names files after the pieces that start on them.

A written move such as "Kt - B 3" can mean several moves. `moves` returns
every legal move that fits, and the callers decide between them.
"""

import re

from rules import name

SIDE = r"(?:[KQ]\s?(?=[KQRB]))"
PIECE = r"(?:Kt|[KQRB])"
RANK = r"(?:\s?[1-8](?![0-9])|\s?sq\b\.?)"
SQUARE = rf"(?:[KQ]\s?)?(?:Kt|[KQRB]){RANK}"
PAWN = rf"(?:(?:[KQ]\s?)?{PIECE}\s?)?P(?!(?!ch\b)[a-wyz])"
MAN = rf"(?:{PAWN}|{SIDE}(?:Kt|[RB])(?!(?!ch\b)[a-wyz])|(?:Kt|[KQRB])(?!(?!ch\b)[a-wyz]))"
PLACE = rf"(?:\s*\(\s*(?:at\s+)?{SQUARE}\s*\))"
# "P x Kt  P x P" is two moves, so a captured man never swallows the next one.
TAKEN = rf"(?:{PAWN}(?!\s*(?:{PLACE})?\s*[x-])|{SIDE}(?:Kt|[RB])(?!(?!ch\b)[a-wyz])(?!\s*[x-])|(?:Kt|[KQRB])(?!(?!ch\b)[a-wyz])|P)"
MOVE = re.compile(
    rf"""(?<![A-Za-z])(?:
      (?P<castle>[O0]\s?-\s?[O0](?:\s?-\s?[O0])?(?![A-Za-z])|Castles\s*\(?\s*(?:[KQ]\s?R?|Q\s?side|K\s?side)\s*\)?(?![a-z])|Castles)
      |(?P<man>{MAN})(?P<place>{PLACE})?
        (?:\s*-\s*(?P<square>{SQUARE}|(?:[KQ]\s?)?(?:Kt|[KQRB])(?![A-Za-z0-9]|\s?[x-]))
          |\s*[x×X]\s*(?P<taken>{TAKEN})(?P<at>{PLACE})?)
        (?P<promotion>\s*(?:\(\s*(?:Q|R|B|Kt)\s*\)|=\s*(?:Q|R|B|Kt)|\s+queens?\b))?
    )
    (?P<passing>\s*(?:\(?\s*(?:e\.\s?p\.|en\s+passant)\s*\)?))?
    (?P<check>\s*,?\s*(?:(?:dis\.?|dbl\.?|double|discovered|disc\.?)\s*)?(?:checkmate|mate|ch\b\.?|check\b)(?:\s*\(?(?:dis|dbl)\.?\)?)?)?
    (?P<mark>\s*[!?]{{1,2}})?""",
    re.X,
)
FILES = {"QR": 0, "QKt": 1, "QB": 2, "Q": 3, "K": 4, "KB": 5, "KKt": 6, "KR": 7}
BOTH = {"R": (0, 7), "Kt": (1, 6), "B": (2, 5)}


def squeeze(text):
    return re.sub(r"\s", "", text or "")


def files(text):
    """The files a name such as "Kt" or "Q B" can mean."""
    text = squeeze(text)
    return (FILES[text],) if text in FILES else BOTH[text]


def squares(text, white):
    match = re.fullmatch(r"((?:[KQ])?(?:Kt|[RB])|[KQ])(?:([1-8])|sq\.?)?", squeeze(text))
    if not match:
        return ()
    rank = int(match.group(2) or 1)
    rank = rank - 1 if white else 8 - rank
    return tuple(8 * rank + file for file in files(match.group(1)))


def man(text):
    """The kind of man and which side or file it is named after."""
    text = squeeze(text)
    if text.endswith("P"):
        return "p", text[:-1]
    for ending, kind in (("Kt", "n"), ("R", "r"), ("B", "b")):
        if text.endswith(ending):
            return kind, text[: -len(ending)]
    return text.lower(), ""


def fits(position, square, text, place, white):
    """Whether the man on a square can be the one the words name."""
    piece = position.board[square]
    kind, side = man(text)
    if piece is None or piece.lower() != kind:
        return False
    if place and square not in squares(place.strip().strip("()").replace("at ", ""), white):
        return False
    if not side:
        return True
    if kind == "p":
        return square % 8 in files(side)
    origin = position.origin[square]
    return origin >= 4 if side == "K" else origin <= 3


def moves(position, match):
    white, found = position.white, []
    castle = match.group("castle")
    promotion = squeeze(match.group("promotion")).strip("()=")
    promotion = {"": None, "Q": "q", "R": "r", "B": "b", "Kt": "n"}.get(promotion, "q")
    for move in position.legal():
        if castle:
            long = squeeze(castle).count("O") + squeeze(castle).count("0") == 3 or "Q" in castle
            named = bool(re.search(r"[KQ0-]", castle.replace("Castles", "")))
            if move.castle and (not named or (move.castle == "q") == long):
                found.append(move)
            continue
        if move.castle:
            continue
        if not fits(position, move.start, match.group("man"), match.group("place"), white):
            continue
        if move.promotion and move.promotion != (promotion or "q"):
            continue
        if promotion and not move.promotion:
            continue
        taken = position.board[move.end]
        if match.group("square"):
            if taken or move.passing or move.end not in squares(match.group("square"), white):
                continue
        elif move.passing:
            if man(match.group("taken"))[0] != "p":
                continue
        elif not taken or not fits(position, move.end, match.group("taken"), match.group("at"), white):
            continue
        found.append(move)
    if len(found) > 1 and match.group("check"):
        checking = [move for move in found if position.play(move).check()]
        found = checking or found
    if len(found) > 1 and not match.group("check"):
        quiet = [move for move in found if not position.play(move).check()]
        found = quiet or found
    return found


def plain(position, match):
    """Every way the words can be read by the empty lines of the board alone, for
    a move that is only talked about: a plan, or a threat out of turn."""
    white, found = position.white, set()
    kind, _ = man(match.group("man") or "K")
    letter = "" if kind == "p" else kind.upper()
    if match.group("castle"):
        return {"O-O-O" if "Q" in match.group("castle") or squeeze(match.group("castle")).count("O") == 3 else "O-O"}
    if match.group("square"):
        ends = squares(match.group("square"), white)
    else:
        ends = [
            at
            for at in range(64)
            if position.board[at]
            and position.board[at].isupper() != white
            and fits(position, at, match.group("taken"), match.group("at"), white)
        ]
    for start in range(64):
        piece = position.board[start]
        if not position.mine(piece) or not fits(position, start, match.group("man"), match.group("place"), white):
            continue
        for end in ends:
            df, dr = abs(end % 8 - start % 8), end // 8 - start // 8
            ahead = dr if white else -dr
            reach = {
                "p": df == 1 if match.group("taken") else df == 0 and ahead > 0,
                "n": {df, abs(dr)} == {1, 2},
                "b": df == abs(dr) and df > 0,
                "r": (df == 0) != (dr == 0),
                "q": (df == 0) != (dr == 0) or df == abs(dr) > 0,
                "k": max(df, abs(dr)) == 1,
            }[kind]
            if reach and kind != "n":
                step = ((dr > 0) - (dr < 0)) * 8 + ((end % 8 > start % 8) - (end % 8 < start % 8))
                reach = all(position.board[at] is None for at in range(start + step, end, step))
            if reach:
                takes = "x" if match.group("taken") else ""
                before = name(start)[0] if kind == "p" and takes else letter
                found.add(before + takes + name(end))
    return found
