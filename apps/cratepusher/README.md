# Crate Pusher

Push every crate onto a mark. 314 levels, all bundled, from five pushes to
seventy-six.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/floor.png" alt="A level"><br>A level</td>
<td width="50%" valign="top"><img width="300" src="screenshots/levels.png" alt="The levels"><br>The levels</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/expert.png" alt="A harder level"><br>A harder level</td>
<td width="50%" valign="top"><img width="300" src="screenshots/solved.png" alt="A level finished"><br>A level finished</td>
</tr>
</table>

## Playing

The marks are rings. A crate that stands on one turns black and shows a white
ring on its lid. The keeper faces the way he last walked.

- **Walk**: tap a square and the keeper goes there by the shortest way.
- **Push**: tap a crate. Dots mark every square it can be pushed to while the
  other crates stay where they are. Tap a dot, and the keeper walks round and
  pushes it there in the fewest pushes. Tap the crate again to let go.
- **Undo** has no limit and is saved with the game. It takes back one tapped
  push at a time. Walking about between two pushes counts as one step.
  It also takes back a restart, until the level is left.

Whatever the distance, a tap is one update of the panel. Nothing is shown on
the way.

Only pushes are counted. **Fewest** beside your own count is the smallest
number of pushes that solves the level. A crate that can never reach a mark
again is crossed out, and the line under the floor says so. That is a crate
standing where it could not reach one even on an empty floor, or one wedged in
a square of four with walls and other crates.

**Levels** opens the list, drawn as small plans, with a tick on each solved
level, a dot on each begun one, which is drawn as it was left, and the set and
number its author gave it. **Show solution**, in the menu at the top, goes through a shortest
solution one push at a time and leaves your own game as it was. It opens at the
matching place while your crates stand as they do in that solution. A level solved
after that is ticked without a best, unless it is restarted first. Leaving a
level keeps your place in it, for the last 24 left.

## Levels

The levels are by **David W. Skinner**, from his sets Microban, Microban II,
Microban III and Microban IV. His page says of them: "These sets may be freely
distributed provided they remain properly credited." The app credits him in its
rules and names the set and number of each level before its first move. The
levels are unchanged apart from being cut to their own walls.

- Author's page: <http://users.bentonrea.com/~sasquatch/sokoban/>
- Copy of the page and the level files used:
  <http://www.abelmartin.com/rj/sokobanJS/Skinner/David%20W.%20Skinner%20-%20Sokoban.htm>

`tools/levels.py` solved every level it kept with a search that finds a
solution in the fewest pushes. The app stores that number and one such
solution. Of the 493 levels in the four sets it left out:

- 158 more than 11 squares wide or high, whose squares would be smaller
  than a fingertip on a six inch panel;
- 2 solved in fewer than five pushes, or with fewer than three changes of crate
  or direction;
- 19 that the search did not finish within its limit of 500,000 positions, so
  that no number could be proved.

It would also leave out a level that is another one turned or mirrored, and
found none.

Grades go by the fewest pushes: Easy up to 12, Medium up to 20, Hard up to 35,
Expert above that. Pushes are a fair guide to length and only a rough one to
difficulty: a short level can still be the harder one.

To make the pack again, put the four text files in a folder and run:

```
python3 -B tools/levels.py <folder>
python3 -B tools/levels.py --check
```

The second replays every stored solution and looks for repeats.

## Limits

- Only the two kinds of dead end described above are pointed out.
- Levels cannot be added or made in the app.
