# Chess Clock

A clock for two people at one board. The reader lies between them or beside
the board, and each presses their own half.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/running-black.png" alt="The clock while it runs"><br>The clock while it runs</td>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="The clocks to choose from"><br>The clocks to choose from</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/result.png" alt="The time each move took"><br>The time each move took</td>
<td width="50%" valign="top"><img width="300" src="screenshots/above-dials.png" alt="Two dials instead of figures"><br>Two dials instead of figures</td>
</tr>
</table>

## Setting a clock

**Chess** has nine clocks from 1+0 to 90 minutes in two stages, **Go** has four
with byo-yomi and two with Canadian overtime, and **Yours** holds up to nine of
the owner's own. It starts with a delay, a Bronstein delay, an hourglass and a
game at odds. **Change** makes a new clock out of any of them.

The numbers are the usual shorthand. `3+2` is three minutes and two seconds a
move, `60 d5` an hour with a delay of five seconds, `5:2` five minutes against
two, `10+3×30` ten minutes and three periods of thirty seconds, `20+5/15`
twenty minutes and then fifteen stones in every five minutes, and `40/90+30`
ninety minutes for forty moves with thirty seconds a move and more time after.

## Playing

The half whose clock runs has a black band behind the player's name. The first
tap, on either half, starts the
player who moves first. After that a tap counts only on the half that is
running.

While the clock runs there is nothing on the panel but the two halves. A tap
between them stops it, at the round button shown before the start, and the
button and the bar come back. The button then starts the clock again for the
same player. The halves reach every edge of the reader, and a tap at the edge
is a press. Drawing a finger in from the edge where the bar was calls it back
without stopping.
**Back** stops a running clock and leaves only when it is standing still. The
three dots lead to:

- **Undo the last press.** The time since is charged to the player who pressed.
- **Take a move back.** Both clocks return to where that move began.
- **Correct the times**, by a second up to five minutes.
- **End the game**, with the result, the time each move took and who used what.

The last 30 games are kept under **Games**.

Under **Settings** the clock can lie between the players, side by side or
stacked, and show figures or dials. The whole half can turn black in place of
the band, which is clearer from afar and slower to change on the paper. A dial has a flag that the long hand lifts
in the last three minutes and lets fall at the end. A half can be marked with a
second border when its time runs low, White can sit on either side, and page
buttons can press the clock. The reader does not tell an app which edge a page
button is on, so either one is a press by whoever is to move.

## The time

Time is the difference between two readings of the reader's steady clock, one
when a turn begins and one when its press is handled. It is never counted up
second by second. The figure on the paper is worked out by the same sum, so it
can be late and it cannot be wrong.

- A press counts when the finger lifts, for both players alike. It reaches the
  app some milliseconds later, or up to about half a second later if the panel
  is still settling from two drawings in the same place. A press carries no time
  of its own, so the app cannot take the delay off again. To keep it short, a
  press changes only the band and the figures that differ, nothing else is drawn
  for 0.7 seconds after it, and the game is saved after the drawing.
- When two hands come down together the reader may take neither. The clock then
  goes on for the player to move, who presses again. A hand resting on the panel
  keeps presses from being seen.
- A turn cannot be ended in its first 0.15 seconds, so that one slap is one
  press.
- Seconds are rounded up. `0:00` means that the time is gone.
- Below 20 minutes the figures change every second, and above that every ten
  seconds unless another pace is chosen. A figure can be up to a second late, or two just after a press.
  Tenths are shown only when the clock stands still with less than 20 seconds.
- A flag is seen at the next look at the clock, at most about a second after it
  falls. A press in between does not save the game.

The clock stops when the app is left, when the reader sleeps and when the app
closes, and says when it stopped and why. It never goes on by itself. The game
is saved at every press and every ten seconds while a player thinks. If the
reader stops without warning, the game comes back standing still at the last
time that was saved.

The app asks to keep the reader awake as soon as a clock is set, before anybody's
time runs. If the answer is no, the bar says what follows.

## The rules

- **Increment**: added before every move, the first included, and kept. With
  none it is sudden death.
- **Delay**: the main time waits at the start of every move. What is not used is
  lost.
- **Bronstein**: what a move took is given back after it, up to the delay. The
  delay is on the clock from the start, so the flag falls at the same moment as
  with a simple delay.
- **Hourglass**: the time one player uses goes to the other.
- **Byo-yomi**: periods after the main time. One that is not used up is whole
  again for the next move, and one that runs out is lost.
- **Canadian**: a number of stones in a stretch of time, then a new stretch.
- **More time after a number of moves** is added when the last of them is made.

A fallen flag stops both clocks. With that switched off the players can go on;
the one whose flag fell is given nothing more.

## Checking it

`time_tests.rs` plays at least 4,000 presses for each way of timing on a clock
the test controls, with pauses and looks at random moments, and compares every
sum to the millisecond with a second set of books kept in the test.

The figures, the dial and the hands are drawn for this app.
