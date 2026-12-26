# Sudoku

600 original Sudoku puzzles and 120 Killer Sudoku puzzles, with pencil notes,
undo and saved games, playable offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/game.png" alt="An Easy puzzle with pencil notes and an answer"><br>An Easy puzzle with pencil notes and an answer</td>
<td width="50%" valign="top"><img width="300" src="screenshots/completed.png" alt="A completed puzzle"><br>A completed puzzle</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/killer.png" alt="A Killer Sudoku puzzle with notes in every square"><br>A Killer Sudoku puzzle with notes in every square</td>
<td width="50%" valign="top"><img width="300" src="screenshots/killer-step.png" alt="A step of the reasoning toward the next digit"><br>A step of the reasoning toward the next digit</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/landscape.png" alt="An Easy puzzle in landscape"><br>An Easy puzzle in landscape</td>
<td width="50%" valign="top"><img width="300" src="screenshots/recovery.png" alt="Retry saving in More after a save failed"><br>Retry saving in More after a save failed</td>
</tr>
</table>

## The two kinds

The app opens on the board you played last. The underlined words over the
board, **Killer Sudoku** or **Classic Sudoku**, open the other kind. Each kind
keeps its own game, notes, undo steps and settings. On a small panel with the
largest text there is no room over the board, and the same words are in
**More**.

Rules, More, Undo, Notes, Erase and the digit keys are in the same places in
both.

## Classic Sudoku

- 200 puzzles each at Easy, Medium and Hard. Every puzzle has exactly one
  solution.
- Tap a square, then a number. The selected row and column are shaded, and
  the 3×3 boxes are spaced apart.
- The bar at the foot holds **Undo**, **Notes** and **Erase**, in the same
  place as in the other Cobalt games. **Notes** switches to pencil notes, with
  a tick over it while it is on; tap it again for answers. **Erase** clears the
  selected square, so notes can go where an answer was.
- **Undo** reverses one edit, including an erase, reveal or restart, and keeps
  the last 64 edits after reopening.
- **Rules** in the top bar opens the rules in one tap.
- The three dots beside it open **More**: **New game**, **Restart puzzle**,
  **Show mistakes**, **Reveal square** and **Use landscape**.
- Mistakes are hidden by default. **Show mistakes** strikes through every
  wrong answer on the board without changing it, and the selected square
  says "Wrong answer" over the board. **Hide mistakes** turns that off again.
  A stroke goes when you change or erase the answer.
- **Reveal square** fills the selected square after asking, and can be
  undone. It counts as a hint, and the hint count shows when the puzzle is
  complete.
- **New game** starts the next puzzle at Easy, Medium or Hard, replacing the
  current game. Each difficulty keeps its own place, so a game of Hard does
  not skip any Easy puzzles. After the last puzzle, a difficulty starts again
  from the first.
- **Use landscape** shows the board with the digits beside it.
- Answers, notes, selection, orientation and settings are saved.

## Killer Sudoku

Use 1 to 9 once in each row, each column and each 3×3 box, as in the classic
kind, but no digit is given. Dashed lines mark the cages. The small number in a
cage is what its squares add up to, and no digit repeats inside a cage.

- 40 puzzles each at Easy, Medium and Hard. Each has one solution that can be
  reasoned out without a guess.
- Tap a square, then a digit. The square's cage is shaded, its row, column and
  box more lightly, and every square holding the same digit more darkly. That
  digit is also set bold wherever it stands in the notes.
- The small number under each digit key is how many of that digit are left. A
  digit whose nine are all on the board turns grey.
- The line over the board says what the chosen cage still needs, for example
  "Cage 17 needs 9 in 2 squares", and how many squares are empty.
- Tap the chosen square again for every set of digits that makes its cage's
  sum, with the ones the board has already ruled out kept apart.
- With no square chosen, a digit key shades every square that holds it.
- An answer is taken out of the notes in its row, column, box and cage as it
  goes in.
- **More** holds the rest:
  - **New game** opens the list, where every puzzle is a small map of its
    cages, easiest first, with a tick by each one solved. One that is started
    shows the squares filled so far. Every puzzle keeps its own place.
  - **Restart puzzle** clears the board after asking, and can be undone.
  - **Show mistakes** strikes through wrong digits.
  - **Show a step** gives the reasoning that leads to the next digit, one step
    to a page. The squares it rests on are shaded, the ones it settles are
    framed, and digits it rules out are crossed out. The number of times it was
    used is given when the puzzle is complete. Steps start from the digits on
    the board and pay no attention to notes. With a wrong digit on the board,
    it says so instead.
  - **Cage sums** opens the same sets as tapping the square again.
  - **Fill in notes** puts in each empty square the digits its row, column, box
    and cage still allow.
- The killer board is upright only.

## Difficulty

In the classic kind:

- **Easy**: each step has a square with only one possible number.
- **Medium**: also needs a number with only one possible place in a row,
  column or box.
- **Hard**: also needs pairs or pointing: naked or hidden pairs, or a number
  confined to one line of a box (pointing and box-line reduction). Every Hard
  puzzle past the original twelve can be finished with these techniques,
  without guessing.

This is a guide to technique, not solving time.

A Killer puzzle's grade is the hardest step it cannot be solved without. Inside
a grade the puzzles run from the least work to the most, counting a Medium step
as six Easy ones and a Hard step as twenty.

- **Easy**: a square with one digit left, a digit with one place left, cage
  sums, and one row, column or box of 45 with a single square left over.
- **Medium**: also a digit every way of making a cage uses, a digit held to one
  line, pairs, and 45 across two or three rows, columns or boxes.
- **Hard**: also 45 with two or three squares left over, and three squares that
  share three digits.

## Saving

Changes save automatically. If a save fails, the status line says **Not
saved**, your game stays in memory and **More → Retry saving** tries again.
Closing the app before a successful retry can lose those edits. A save that
cannot be read is kept. **Try again** reads it once more, and **Start over**
first keeps a copy of it on the reader, then begins a new game.

The classic game is the record `game`, in the form every released version has
written. The killer puzzles are in `killer`, and `kind` holds which of the two
was played last. A record of one kind that cannot be read leaves the other kind
open.

## The puzzles

[assets/puzzles.txt](assets/puzzles.txt) holds one puzzle per line as
`level|givens|solution`. The first 36 lines are the original pack and keep
their places, because a saved game names its puzzle by line. The rest were
generated for this app by [tools/generate.py](tools/generate.py) from a fixed
seed, using the Python standard library only.

The generator grades each puzzle with a logical solver: Easy is solvable with
naked singles alone, Medium needs hidden singles, and Hard needs a pair,
pointing or box-line reduction. It also counts every puzzle's solutions with a
separate search. `python3 tools/generate.py --check` checks the shipped file
without changing it, and a Rust test checks again that every puzzle has
exactly one solution that agrees with its givens.

Seven of the original twelve Hard puzzles (lines 27, 28, 31, 32, 33, 34 and
36) need harder techniques than the ones above: one falls to an X-wing and
the rest need chains or trial and error. They stay where they are so saved
games still open.

[assets/killer.txt](assets/killer.txt) (about 20 KB) holds the killer puzzles,
one to a line as `grade|cages|solution`, with a letter for the cage each square
is in. The sums are worked out from the solution. Saved games name a puzzle by
its line here too, so lines are never moved.

They were made for this app by
[tools/generate_killer.py](tools/generate_killer.py) from fixed seeds, with the
Python standard library only, and are under the same licence as the app. The
script works each puzzle with the named steps and nothing else, then counts its
solutions with a separate search that knows no steps. It also compares every
pair in all eight turns and reflections: the two most alike share 66% of their
cage lines, and no grid is used twice. `python3 tools/generate_killer.py
--check` checks the shipped file and changes nothing. The app's tests grade
every puzzle again with the steps in
[src/killer/steps.rs](src/killer/steps.rs), the same ones behind **Show a
step**.

## Permissions

None. Sudoku runs offline.

## Development

```sh
cargo test -p kobo-sudoku
python3 scripts/check-apps-sim.py sudoku
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`, then the other `drive-*.kobo` routes. `drive-released.kobo` starts
from a game that version 1.0.25 saved, kept in `fixtures/released-1.0.25`. `scripts/quality/check-sudoku-sim.py --output /tmp/sudoku-check --scale extra-large` runs a longer check covering notes, undo, save failures, restarts and landscape. See [screenshots/README.md](screenshots/README.md) for how the screenshots were made.
