# Go

A board for two people, a computer opponent on 9 and 13 lines, a short course in
the rules, problems, and old and new game records to go through.

The first page shows the game that is going on, on a small board, or a position
from an old game when there is none.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/opened.png" alt="An old game, near its end"><br>An old game, near its end</td>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="The first page"><br>The first page</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/problem.png" alt="A problem"><br>A problem</td>
<td width="50%" valign="top"><img width="300" src="screenshots/graph.png" alt="Who led, move by move"><br>Who led, move by move</td>
</tr>
</table>

## Playing

**New game** offers 9, 13 or 19 lines, two players or the computer, its
strength, your colour, a handicap of up to nine stones (five on 9 lines), the
way of counting and the points White adds. The line at the top says what is
happening; the two players stand under it with the stones each has captured.

On 9 lines a tap plays at once. On 13 and 19 lines the points are close
together: about 4.2 mm apart for 19 lines on a six inch panel, less than half the
width of a fingertip. So a tap there only offers a stone, which is drawn as if the board
showed through it. Four arrows move it one point at a time. **Play here** or a
second tap on the same point plays it. **Confirm each stone** in the menu asks
for the same on 9 lines.

**Undo** has no limit. Against the computer it takes back your move and the
answer together. The menu also has **Show a move**, **Who is ahead**, which is a
guess, and **Hide coordinates**. Every move is saved as it is played, and the app
opens again on the page you left.

After a game **Go through it** steps through the moves, **Who led** draws a graph
of the game, and a tap on any earlier position tries other moves there.
**Rematch** starts again with the same choices.

### Rules

- A stone or chain with no liberty left is captured. Suicide is not allowed.
- A move may not bring the whole board back to an earlier position. That covers
  the ordinary ko and the longer repeats.
- Two passes in a row stop the game. The app marks the groups it takes to be
  dead, and a tap on a group changes its mark. **Play on** goes back to the
  game when the two sides do not agree.
- **Count area**: stones on the board and the empty points only one side
  surrounds. White adds 7.5 points. With a handicap White adds one point for
  each handicap stone and half a point instead.
- **Count territory**, as in Japan: surrounded empty points and prisoners. White
  adds 6.5 points, or half a point with a handicap. The points White adds can
  be changed for either.

### The computer

It plays random games from the position and prefers the moves that win them. All
three strengths play on 9 and 13 lines. It does not play on 19, where it would
be too weak to be worth playing.

| Strength | Random games | At most | What it does |
| --- | --- | --- | --- |
| Easy | 300 | 4 s | Takes and saves stones. Does not read ladders. |
| Medium | 1,200 | 8 s | Reads ladders, answers atari, knows the common shapes. |
| Hard | 8,000 | 14 s | The same with more time. |

Easy uses the plain search this app began with. Medium and Hard use a better one,
which looks at captures, ladders and common shapes in every random game. Played
against each other on a computer, each side with the number of random games
given:

| Board | Better | Plain | Better won | Time, better to plain |
| --- | --- | --- | --- | --- |
| 9 lines | 700 | 1,200 | 93 of 100 | 138 s to 151 s |
| 13 lines | 700 | 1,200 | 40 of 40 | 140 s to 155 s |
| 9 lines, Medium to Easy | 1,200 | 300 | 40 of 40 | 58 s to 9 s |

These measure one against the other and nothing else. Neither has been ranked
against people. On a reader the time limits decide how many games it gets
through, and that has not been measured there yet.

The computer resigns when it has all but no chance left. Its search runs in
slices of about an eighth of a second between taps, so Back and Undo still answer
while it thinks. Its guess at dead stones comes from random games as well and is
sometimes wrong, which is why the tap has the last word. **Who is ahead** and
**Who led** are the same kind of guess, rough early in a game and on 19 lines.

To play the match again:

```
GO_MATCH="9 100 700 1200 77" cargo test --release -p kobo-go -- --ignored --nocapture how_often
```

## Learn

Fourteen lessons of one page each: liberties, capture, chains, ko, eyes, living
and dead groups, ladders, the end of a game, counting. Each asks for something to
be done on the board and says what happened. The words were written for this app.

## Problems

1,222 problems, in six lists.

| List | Problems | From | Answers |
| --- | --- | --- | --- |
| Capture | 115 | positions in the old games | proved by a search |
| Escape | 141 | positions in the old games | proved by a search |
| Black to live | 49 | made for this app | proved by a search |
| Black to kill | 50 | made for this app | proved by a search |
| Xuanxuan Qijing | 347 | the book of 1347 | none |
| Gokyo Shumyo | 520 | the book of 1812 | none |

**Capture** and **Escape** were found by `tools/tactics.mjs`, which looks through
the old games for stones that one move and no other catches or saves. What it
finds is cut out of the board and proved again on its own. A position in which
White was to play has its colours changed over. They are in order of how many
moves have to be found. A capture may be left at the point where every defence
fails.

**Black to live** and **Black to kill** were made by `tools/shapes.mjs`, which
sets out walls and stones at random and keeps a position only when a search has
settled every move in it. `tools/solve.mjs` is the search:

- a right move is shipped with White's most stubborn answer to it;
- a wrong move is shipped with the moves that show why it fails;
- a move that works only through a ko is called a ko. The search never counts
  a win that needs one.

The stones around the group are taken to be safe. A surrounding chain that
could be captured in one or two moves from outside is not: it is searched with
the rest. `node tools/problems.mjs check` plays through the finished file and
proves every verdict in it again from the drawings alone. It also plays each move
on a whole board under the app's own rules and compares the two boards.

The two old books come **without answers**, because the files they are from have
none and the search settles very few of them. The app says so. Both sides are
played by hand, and **I solved it** marks one as done.

The books themselves are long out of copyright. Vít Brunner copied the
positions out of them and has given them away at
<https://tsumego.tasuki.org/> since 2004. They were taken from the copies in
<https://github.com/akitaonrails/frank_go>, whose `SOURCES.md` says where they
are from. No licence for the copying was found, there or at its own source, so
these 867 have none to name. Nothing but the positions was taken.

## Game records

### Old games

26 games from 1682 to 1907, one of them without a date. Every move of every one is played through by the
app's rules in a test.

- 6 are from Arthur Smith, *The Game of Go* (1908), out of copyright, taken from
  [Project Gutenberg 66632](https://www.gutenberg.org/ebooks/66632), with the
  notes printed there.
- 19 are from <https://github.com/Slymaster/masame>, under the MIT licence. Only
  moves, players, dates and results were taken. Its `SOURCES.md` says where each
  is from; some came by way of a wiki whose own source is not given.
- One is the game of 1846 between Shusaku and Gennan Inseki, known for the move
  that turned Gennan's ears red. `tools/record.mjs` wrote it from six public
  copies that agree on all 325 moves, among them
  <https://github.com/akitaonrails/frank_go>,
  <https://github.com/ernop/go-replay-analysis> and
  <https://github.com/yenjie/tetris>. Its one comment was written for the app.

The moves of a game are a matter of record.

### Your records

Finished games can be kept with **Keep record**, as SGF. Records from elsewhere
are sent from a computer:

```
kobo send FILE --to go
```

The reader takes SGF files of up to 1 MB with one game or many, on square boards
of 2 to 19 lines. It shows comments, marks, letters and added stones. Where a
record has more than one way on, each is lettered on the board and a tap follows
it. The page buttons step through the moves, and **Go to move** jumps to every
tenth move, or to every twentieth in a game of 300 or more. A tap anywhere else
tries a move of your own, and **Back to the game** puts yours away.

A sent file is copied, the copy is read back and compared, and only then is the
sent file removed.

## Making the data again

```
node tools/shapes.mjs 0 1 shapes.jsonl 3600
node tools/problems.mjs write shapes.jsonl
node tools/problems.mjs check
node tools/record.mjs ONE.sgf TWO.sgf THREE.sgf
node tools/games.mjs CLASSICS_FOLDER SMITH.txt
node tools/tactics.mjs found.jsonl assets/games/*.sgf assets/ear-reddening-1846.sgf
node tools/gather.mjs found.jsonl > assets/tactics.txt
node tools/oldbooks.mjs XUANXUAN.sgf GOKYO.sgf > assets/oldbooks.txt
node --test tools/solve.test.mjs
```

The first runs for the number of seconds at its end. The shapes that shipped are
from several runs, some with different limits, so running it again will not pick
exactly the same ones.

## Limits

- The computer does not play on 19 lines.
- There is no clock, and no play over a network.
- One game is played at a time. Starting another replaces it.
- A record cannot be edited, and moves tried in one are not kept.
- Records in the two-byte character sets of old Chinese, Japanese and Korean
  programs open, with those letters left out of names and comments.
