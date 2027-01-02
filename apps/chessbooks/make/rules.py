"""Chess rules for checking the bundled books.

Written for this app so that the check needs nothing outside Python itself.
The app replays the same games through its own rules in Rust, so a mistake
here and a mistake there would both have to agree before a bad move got in.

Squares are 0 to 63 from a1, b1 ... h8. Pieces are letters, capitals White.
"""

START = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
KNIGHT = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)]
KING = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)]
LINES = {"r": KING[0::2], "b": KING[1::2], "q": KING}


def name(square):
    return "abcdefgh"[square % 8] + str(square // 8 + 1)


def square(text):
    return "abcdefgh".index(text[0]) + 8 * (int(text[1]) - 1)


class Move:
    __slots__ = ("start", "end", "promotion", "castle", "passing")

    def __init__(self, start, end, promotion=None, castle=None, passing=False):
        self.start, self.end = start, end
        self.promotion, self.castle, self.passing = promotion, castle, passing

    def __eq__(self, other):
        return (self.start, self.end, self.promotion) == (other.start, other.end, other.promotion)

    def __hash__(self):
        return hash((self.start, self.end, self.promotion))

    def __repr__(self):
        return name(self.start) + name(self.end) + (self.promotion or "")


class Position:
    def __init__(self, fen=START):
        board, side, castling, passing = fen.split()[:4]
        self.board = [None] * 64
        self.origin = [None] * 64
        rank, file = 7, 0
        for letter in board:
            if letter == "/":
                rank, file = rank - 1, 0
            elif letter.isdigit():
                file += int(letter)
            else:
                self.board[rank * 8 + file] = letter
                self.origin[rank * 8 + file] = file
                file += 1
        self.white = side == "w"
        self.castling = set(castling) - {"-"}
        self.passing = None if passing == "-" else square(passing)
        parts = fen.split()
        self.clock = int(parts[4]) if len(parts) > 4 else 0
        self.number = int(parts[5]) if len(parts) > 5 else 1

    def copy(self):
        other = object.__new__(Position)
        other.board, other.origin = self.board[:], self.origin[:]
        other.white, other.castling = self.white, set(self.castling)
        other.passing, other.clock, other.number = self.passing, self.clock, self.number
        return other

    def placement(self):
        rows = []
        for rank in range(7, -1, -1):
            row, empty = "", 0
            for file in range(8):
                piece = self.board[rank * 8 + file]
                if piece is None:
                    empty += 1
                else:
                    row += (str(empty) if empty else "") + piece
                    empty = 0
            rows.append(row + (str(empty) if empty else ""))
        return "/".join(rows)

    def fen(self):
        castling = "".join(c for c in "KQkq" if c in self.castling) or "-"
        passing = "-" if self.passing is None else name(self.passing)
        side = "w" if self.white else "b"
        return f"{self.placement()} {side} {castling} {passing} {self.clock} {self.number}"

    def mine(self, piece):
        return piece is not None and piece.isupper() == self.white

    def attacked(self, target, by_white):
        file, rank = target % 8, target // 8
        ahead = -1 if by_white else 1
        for df in (-1, 1):
            f, r = file + df, rank + ahead
            if 0 <= f < 8 and 0 <= r < 8 and self.board[r * 8 + f] == ("P" if by_white else "p"):
                return True
        for steps, letter in ((KNIGHT, "n"), (KING, "k")):
            for df, dr in steps:
                f, r = file + df, rank + dr
                if 0 <= f < 8 and 0 <= r < 8:
                    piece = self.board[r * 8 + f]
                    if piece and piece.lower() == letter and piece.isupper() == by_white:
                        return True
        for letter in "rb":
            for df, dr in LINES[letter]:
                f, r = file + df, rank + dr
                while 0 <= f < 8 and 0 <= r < 8:
                    piece = self.board[r * 8 + f]
                    if piece:
                        if piece.lower() in (letter, "q") and piece.isupper() == by_white:
                            return True
                        break
                    f, r = f + df, r + dr
        return False

    def king(self, white):
        letter = "K" if white else "k"
        return self.board.index(letter) if letter in self.board else None

    def check(self):
        king = self.king(self.white)
        return king is not None and self.attacked(king, not self.white)

    def reach(self):
        """Moves that obey how each piece moves, before looking at the king."""
        for start in range(64):
            piece = self.board[start]
            if not self.mine(piece):
                continue
            file, rank, kind = start % 8, start // 8, piece.lower()
            if kind == "p":
                ahead = 1 if self.white else -1
                last, home = (7, 1) if self.white else (0, 6)
                ends = []
                if self.board[start + 8 * ahead] is None:
                    ends.append((start + 8 * ahead, False))
                    if rank == home and self.board[start + 16 * ahead] is None:
                        ends.append((start + 16 * ahead, False))
                for df in (-1, 1):
                    if 0 <= file + df < 8:
                        end = start + 8 * ahead + df
                        taken = self.board[end]
                        if taken is not None and not self.mine(taken):
                            ends.append((end, False))
                        elif end == self.passing:
                            ends.append((end, True))
                for end, passing in ends:
                    if end // 8 == last:
                        for promotion in "qrbn":
                            yield Move(start, end, promotion)
                    else:
                        yield Move(start, end, passing=passing)
                continue
            steps = KNIGHT if kind == "n" else KING if kind == "k" else LINES[kind]
            for df, dr in steps:
                f, r = file + df, rank + dr
                while 0 <= f < 8 and 0 <= r < 8:
                    end = r * 8 + f
                    taken = self.board[end]
                    if not self.mine(taken):
                        yield Move(start, end)
                    if taken is not None or kind in "nk":
                        break
                    f, r = f + df, r + dr
        home = 4 if self.white else 60
        for right, end, clear, safe in (("k", home + 2, (1, 2), (0, 1, 2)), ("q", home - 2, (-1, -2, -3), (0, -1, -2))):
            letter = right.upper() if self.white else right
            if letter not in self.castling or self.board[home] != ("K" if self.white else "k"):
                continue
            corner = home + (3 if right == "k" else -4)
            if self.board[corner] != ("R" if self.white else "r"):
                continue
            if all(self.board[home + step] is None for step in clear) and not any(
                self.attacked(home + step, not self.white) for step in safe
            ):
                yield Move(home, end, castle=right)

    def legal(self):
        for move in self.reach():
            after = self.play(move)
            king = after.king(self.white)
            if king is None or not after.attacked(king, not self.white):
                yield move

    def play(self, move):
        after = self.copy()
        piece = after.board[move.start]
        taken = after.board[move.end]
        after.board[move.start] = None
        origin, after.origin[move.start] = after.origin[move.start], None
        if move.promotion:
            piece = move.promotion.upper() if self.white else move.promotion
        after.board[move.end], after.origin[move.end] = piece, origin
        if move.passing:
            after.board[move.end + (-8 if self.white else 8)] = None
        if move.castle:
            corner, beside = (move.start + 3, move.start + 1) if move.castle == "k" else (move.start - 4, move.start - 1)
            after.board[beside], after.board[corner] = after.board[corner], None
            after.origin[beside], after.origin[corner] = after.origin[corner], None
        for corner, letter in ((0, "Q"), (7, "K"), (56, "q"), (63, "k")):
            if corner in (move.start, move.end):
                after.castling.discard(letter)
        if piece == "K":
            after.castling -= {"K", "Q"}
        if piece == "k":
            after.castling -= {"k", "q"}
        after.passing = None
        if piece in "Pp" and abs(move.end - move.start) == 16:
            after.passing = (move.start + move.end) // 2
        after.clock = 0 if taken or piece in "Pp" or move.promotion else self.clock + 1
        after.white = not self.white
        after.number = self.number + (0 if self.white else 1)
        return after

    def san(self, move):
        after = self.play(move)
        suffix = ""
        if after.check():
            suffix = "+" if any(True for _ in after.legal()) else "#"
        if move.castle:
            return ("O-O" if move.castle == "k" else "O-O-O") + suffix
        piece = self.board[move.start].upper()
        takes = "x" if self.board[move.end] or move.passing else ""
        if piece == "P":
            text = (name(move.start)[0] + "x" if takes else "") + name(move.end)
            return text + (f"={move.promotion.upper()}" if move.promotion else "") + suffix
        rivals = [
            other.start
            for other in self.legal()
            if other.end == move.end and other.start != move.start and self.board[other.start] == self.board[move.start]
        ]
        which = ""
        if rivals:
            if all(rival % 8 != move.start % 8 for rival in rivals):
                which = name(move.start)[0]
            elif all(rival // 8 != move.start // 8 for rival in rivals):
                which = name(move.start)[1]
            else:
                which = name(move.start)
        return piece + which + takes + name(move.end) + suffix


def perft(position, depth):
    if depth == 0:
        return 1
    return sum(perft(position.play(move), depth - 1) for move in position.legal())


if __name__ == "__main__":
    # The usual counts for these positions, so the rules above are known good
    # before any game is judged by them.
    assert perft(Position(), 3) == 8902
    kiwi = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"
    assert perft(Position(kiwi), 3) == 97862
    assert perft(Position("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1"), 4) == 43238
    assert perft(Position("rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8"), 3) == 62379
    print("rules agree with the published move counts")
