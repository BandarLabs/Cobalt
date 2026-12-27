# Sliding Blocks

A board of six squares by six, packed with blocks that slide along their own
length. Clear the way until the black block can leave through the gap on the
right. 300 puzzles, all bundled.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/board.png" alt="A puzzle"><br>A puzzle</td>
<td width="50%" valign="top"><img width="300" src="screenshots/expert.png" alt="A harder one"><br>A harder one</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/puzzles.png" alt="The puzzles"><br>The puzzles</td>
<td width="50%" valign="top"><img width="300" src="screenshots/out.png" alt="The black block out of the box"><br>The black block out of the box</td>
</tr>
</table>

## Playing

- Tap anywhere on a block. Dots mark the squares its leading end can reach. Tap a dot and
  the block goes there. Tap the block again to let go.
- A block with only one place to go moves at once.
- An empty square that only one block can reach brings that block to it. When
  more than one can, they light up, and the one tapped goes there.
- A finger drawn along a block's line and lifted on an empty square is a tap on
  that square.

A slide is one update of the panel, whatever its length. Nothing is shown on
the way.

One block sliding any distance is one move, and the same block sliding twice in
a row is still one move. **Fewest** beside your own count is the smallest
number of moves there is. **Undo** goes back one slide at a time to the start,
even after the app has been closed, and takes back a restart until the puzzle
is left.

**Puzzles** opens the list, drawn as small boards, with a tick on each solved
one and a dot on each begun one, which is drawn as it was left. **Show a move**
searches from the board as it stands and marks the next slide of a shortest way
out, says how many are left, and whether the slide clears the black block's row
or makes room for a later one. A puzzle solved with a
move shown is ticked without a best, unless it is restarted first. Leaving a
puzzle keeps your place in it, for the last 40 left.

## Puzzles

The puzzles were made for this app by `tools/generate.py`, which is in this
folder. No other collection was used, so they carry no licence but the app's.

The tool fills boards at random, changes them block by block towards longer
ways out, and works out every position each board can reach. That proves the
fewest moves, and the pack stores the number with one way out of that length.
A board is thrown out when:

- a block could be taken off without making the way out shorter, as a block
  like that is only clutter;
- fewer than four different blocks have to move;
- it is the same as another puzzle but for one block;
- it has more than 8,000 positions, so that the app can search any of them
  between two taps.

There are 75 puzzles in each grade, by the fewest moves: Easy 5 to 9, Medium 10
to 16, Hard 17 to 24, Expert 25 to 45.

To make the pack again or check it:

```
python3 -B tools/generate.py
python3 -B tools/generate.py --check
```

The second solves every puzzle afresh and replays every stored way out.

## Limits

- One board size, and no puzzles made or added in the app.
- Grades go by length alone.
