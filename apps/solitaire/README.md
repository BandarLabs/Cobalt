# Solitaire

Klondike, FreeCell and Spider on one table. Deals are numbered, undo goes back
to the first move, and each of the three keeps a game of its own. Works offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/klondike.png" alt="Klondike"><br>Klondike</td>
<td width="50%" valign="top"><img width="300" src="screenshots/freecell.png" alt="FreeCell"><br>FreeCell</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/spider.png" alt="Spider"><br>Spider</td>
<td width="50%" valign="top"><img width="300" src="screenshots/won-klondike.png" alt="A game won"><br>A game won</td>
</tr>
</table>

## How to play

- Tap a card. It moves, with everything below it, when only one place will take
  it. When there are more, the cards are lifted out with a heavy outline and
  every place they can go gets a heavy line. Tap one of those, or tap the cards
  again to put them back.
- A second tap on a card that has just moved asks for another place for it, if
  there is one.
- A single card in hand tapped again goes home if it can.
- In a long column the cards close up. Tap the cards in hand again to spread
  that column over the page and choose from it.
- **Hint** picks up the cards of one useful move and marks where they go.
- **Send home** sends every card home that can go. Once all the cards are face
  up in Klondike it also goes through the stock, if that finishes the game.
- **Undo** has no limit and still works after the app has been closed.
- The three dots open **New game**, **Restart deal**, **Always move at once** and
  **Stop sending cards home**. Always moving at once picks the best place when
  there are several. Cards that nothing on the table can need any more go home
  by themselves unless that is turned off.
- **New game** offers Klondike turning one card or three, FreeCell, and Spider
  in one, two or four suits, says which deals are open, and goes on to the next
  one. **Choose a deal** takes a number.

Clubs and spades are solid black. Hearts and diamonds are grey with a dark edge,
in the pips, the figures and the court cards, so the two colours can be told
apart on a panel that has neither.

## The deals

No deal is random, and every one in the app has been won by the solver in
[tools/solve.mjs](tools/solve.mjs), which plays each win back against a separate
copy of the rules before writing it down.

| Game | Deals |
| --- | --- |
| Klondike | 2,113 |
| FreeCell | 15,401: numbers 1 to 15,402 without 11,982 |
| Spider, one suit | 993 |
| Spider, two suits | 687 |
| Spider, four suits | 142 |

FreeCell deals keep the numbers they have been known by for decades, so a number
from a book or a friend deals the same cards here. Number 11,982 is the one the
solver did not win. It is left out, and the page says so when it is typed.
Klondike and Spider have no such numbering, so theirs are this app's own. Every
Klondike deal was won turning three cards, and one that can be won that way can
be won turning one.

To make the list again, which takes some hours:

```sh
mkdir won
node tools/solve.mjs freecell 1 15402 300000 > won/freecell.txt 2> won/freecell.err
node tools/solve.mjs klondike 1 3013 40000 > won/klondike.txt
node tools/solve.mjs spider1 1 1000 25 > won/spider1.txt
node tools/solve.mjs spider2 1 829 25 > won/spider2.txt
node tools/solve.mjs spider4 1 296 60 > won/spider4-a.txt
node tools/solve.mjs spider4 1501 1594 45 > won/spider4-b.txt
node tools/solve.mjs spider4 3001 3104 45 > won/spider4-c.txt
python3 tools/pack.py won
```

[assets/deals.txt](assets/deals.txt) holds the list (8 KB).
[assets/solved.txt](assets/solved.txt) holds a few won games that the tests play
through the app's own rules. It is not part of the installed app.

## Sources and licences

The cards come from [kobo-pieces](../../crates/kobo-pieces). Its README lists
where each part is from:

- The twelve court cards are the "English pattern" court cards by Dmitry Fomin on
  Wikimedia Commons, released under CC0 1.0. They are turned to greys here, with
  heavier lines and without their corner marks.
- The pips, the aces and the back are our own drawings, with the project's own
  licence.
- The figures and titles are set in Literata, which Cobalt already includes.

The rules are the common ones and the deals are this app's own.

## Limits

- A hint looks one move ahead. It does not promise that the game can still be
  won.
- The app says that no moves are left only when that is certain. It does not say
  when a game with moves left has already been lost.
- In Spider a row can be dealt only when no column is empty.
- A game holds at most 20,000 steps.

## Saving

The game is saved after every move. If a save fails, a line over the table says
so and **Retry saving** tries again. A save that cannot be read is kept: **Start
over** copies it before new games are begun.

## Development

```sh
cargo test -p kobo-solitaire
```

`drive.kobo` plays through every page in the simulator, and
`drive-save-failure.kobo` a save that fails. `drive-win-klondike.kobo`,
`drive-win-freecell.kobo` and `drive-win-spider.kobo` each win a deal tap by tap.
The ignored test in `src/tests.rs` writes those three, and has to be run again
when the rules, the deals or the names of the controls change:

```sh
cargo test -p kobo-solitaire -- --include-ignored
```
