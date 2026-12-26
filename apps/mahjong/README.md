# Mahjong Solitaire

Clear a layout of mahjong tiles by taking matching free pairs. Six layouts of
82 to 132 tiles, numbered deals, undo back to the first move. Works offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/hint.png" alt="A layout under way"><br>A layout under way</td>
<td width="50%" valign="top"><img width="300" src="screenshots/new.png" alt="The six layouts"><br>The six layouts</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/tiles.png" alt="The tiles, and which of them match"><br>The tiles, and which of them match</td>
</tr>
</table>

## How to play

- A tile is free when nothing lies on it and its left or right side is open.
- Tiles that are not free are printed on grey. **Do not shade blocked tiles**,
  under the three dots, prints them all alike.
- Tap a free tile to pick it up. It is lifted, with a heavy line round it. Tap a
  free tile that matches to take both, or tap it again to put it back.
- The pair taken last is named over the table, and shown small in a corner
  where the layout leaves one empty.
- **Hint** lifts a pair, and a tap on either takes both. The line over
  the table says whether a win is still open.
- **Shuffle** lays the tiles that are left out again in the same places.
- **Undo** has no limit, takes back a shuffle too, and still works after the
  app has been closed.
- The three dots also open **New game** and **Restart deal**. **New game** shows the
  six layouts and goes on to the next deal of the one you choose. **Choose
  a deal** takes any number from 1 to 9,999.
- **Rules** starts with the whole set of tiles in order.

## The deals

A deal is built backwards: two free places at a time get the same face and are
taken away, until the layout is empty. Taking the pairs in that order wins, so
every deal has at least one way to win it, and so has every shuffle. The number
is the only source of chance, so a number always lays out the same tiles.

A hint follows the way the deal was built for as long as that still works. After
that it looks through at most 1,200 positions for another. It says a win is
still open only when it has found a whole way to it, and it keeps to that way,
so taking each pair it points at clears the table. When every way has been tried
it says that none is left. Otherwise it shows the pair that frees the most tiles
and makes no claim.

## Sources and licences

The tiles come from [kobo-pieces](../../crates/kobo-pieces). Their faces are
from riichi-mahjong-tiles by FluffyStuff, released under CC0 1.0, turned to greys
here with heavier lines. The white dragon, the tile bodies and the shading
are our own, with the project's own licence. The figures in the corners are set
in Literata, which Cobalt already includes.

The six layouts were made for this app by [tools/layouts.py](tools/layouts.py),
which checks that every tile rests on whole tiles and writes
[assets/layouts.txt](assets/layouts.txt) (8 KB).

## Limits

- One game is kept at a time. Starting another replaces it, and the page says
  so first.
- A game holds at most 2,000 steps.
- Matching is by identical tiles. There are no flowers or seasons.

## Saving

The game is saved after every move. If a save fails, a line over the table says
so and **Retry saving** tries again. A save that cannot be read is kept: **Start
over** copies it before a new one is begun.

## Development

```sh
cargo test -p kobo-mahjong
python3 apps/mahjong/tools/layouts.py
```

`drive.kobo` plays through every page in the simulator, and
`drive-save-failure.kobo` a save that fails. `drive-win.kobo` clears a deal tap by
tap. The ignored test in `src/tests.rs` writes it again when the deals or the
hints have changed:

```sh
cargo test -p kobo-mahjong -- --include-ignored
```
