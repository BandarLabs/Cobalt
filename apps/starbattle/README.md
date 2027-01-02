# Star Battle

160 Star Battle puzzles from 6×6 to 10×10, with one or two stars to a row.
Each has one solution that can be reasoned out without a guess.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/resumed.png" alt="A puzzle under way"><br>A puzzle under way</td>
<td width="50%" valign="top"><img width="300" src="screenshots/dots.png" alt="Squares ruled out with dots"><br>Squares ruled out with dots</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/hard.png" alt="A harder puzzle"><br>A harder puzzle</td>
<td width="50%" valign="top"><img width="300" src="screenshots/puzzles.png" alt="The puzzles"><br>The puzzles</td>
</tr>
</table>

## Rules

- Heavy lines divide the board into regions.
- Put 1 star in every row, every column and every region. On the 9×9 and 10×10
  boards it is 2 stars.
- Stars never touch, not even at a corner.

## Using it

- Choose **Star** or **Dot** under the board, then tap a square to put that
  mark there. Tap it again to take it off. A dot is a note that the square is
  empty.
- The regions are coloured like a map in four light greys, so that no two that
  touch look alike. **Leave regions white** in **More** takes the greys away.
- Stars that break a rule turn white on black, and the line under the board
  says which rule: two touch, or a row, column or region has too many. The
  rest of the time it counts the stars.
- **Auto dots** puts a dot in every square that touches a star, and in the
  rest of each row, column and region that has all its stars, and goes on
  doing so until it is tapped again. Dots put in by hand are kept apart from
  these and stay when it is turned off.
- **Show a step** points out the next thing that can be worked out from the
  marks on the board. The squares it rests on are shaded, the ones it settles
  are framed, and the reason is written under the board. One tap puts the
  result in. The number of steps shown is given when the puzzle is solved.
- **Undo** takes back the last 64 changes, even after reopening.
- **More** also holds **New game**, **Show mistakes** and **Restart puzzle**,
  which can be undone. **New game** opens the list, where every puzzle is a
  small map of its regions, easiest first, with a tick by each one solved and
  the stars so far on each one started. Every puzzle keeps its own place.

## Difficulty

A puzzle's grade is the hardest step it cannot be solved without. Inside a
grade the puzzles run from the least work to the most, counting every step and
counting a Medium step as five Easy ones and a Hard step as fifteen.

| Size | Stars | Easy | Medium | Hard |
|---|---|---|---|---|
| 6×6 | 1 | 20 | 12 | 0 |
| 7×7 | 1 | 16 | 16 | 0 |
| 8×8 | 1 | 10 | 14 | 8 |
| 9×9 | 2 | 10 | 12 | 10 |
| 10×10 | 2 | 8 | 12 | 12 |

- **Easy**: a row, column or region with only so many places left, a star that
  would touch every place left in one, and regions held to one row or column.
- **Medium**: also a star that would fill a row, column or region another one
  needs, and two rows or columns taken together.
- **Hard**: also three or four neighbouring rows or columns taken together.

The two smallest sizes have no Hard puzzles, because none that small needs the
hard steps.

## The puzzles

[assets/puzzles.txt](assets/puzzles.txt) (about 24 KB) holds one puzzle to a
line as `size|stars|grade|regions|solution`. Saved games name a puzzle by its
line, so lines are never moved.

They were made for this app by [tools/generate.py](tools/generate.py) from
fixed seeds, with nothing but the Python standard library, and are under the
same licence as the app. The script works each puzzle with the named steps and
nothing else, then counts its solutions with a separate search that knows no
steps. It also compares every pair of the same size in all eight turns and
reflections: the two most alike share 57% of their heavy lines.

```sh
python3 apps/starbattle/tools/generate.py --check
```

checks the shipped file and changes nothing. The app's tests grade every puzzle
again with the steps in [src/steps.rs](src/steps.rs), the same ones behind
**Show a step**.

## Saving

Every change is saved. If a save fails, the line under the board says so, and
**Retry saving** joins **More**. A save that cannot be read is kept: **Try
again** reads it once more, and **Start over** first keeps a copy of it.

## Limits

- Steps are explained one at a time, and only from marks that are right. With a
  wrong star or dot on the board, **Show a step** says so instead.
- The board is upright only.

## Permissions

None. Star Battle runs offline.

## Development

```sh
cargo test -p kobo-starbattle
python3 scripts/check-apps-sim.py starbattle
```
