# Picture Schedule

A now and next board. A child sees the picture of what is happening now, the
picture of what comes next, and one button, **Done**. A parent, carer or
teacher builds the day behind that page.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/now-next.png" alt="What is now and what is next"><br>What is now and what is next</td>
<td width="50%" valign="top"><img width="300" src="screenshots/day.png" alt="The steps of the day"><br>The steps of the day</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/symbols.png" alt="Pictures to choose from"><br>Pictures to choose from</td>
<td width="50%" valign="top"><img width="300" src="screenshots/saved-days.png" alt="Days kept for another time"><br>Days kept for another time</td>
</tr>
</table>

## The child's page

- **Now** has the large picture and **Next** the small one, each with its words.
- **Done** takes away what is finished and moves the next picture up. After the
  last activity the page says **Finished**.
- There are no sounds, no stars and no rewards, and nothing moves.
- A second tap within a second and a half is ignored, so tapping twice does not
  skip an activity.
- The picture stays on the page until the reader goes to sleep, and is there
  again when it is opened.

## Changing the day

Hold the picture. This opens the day for an adult.

- **Add** offers 184 symbols in eleven groups, and your own photos. Each tap
  puts one at the end of the day. **Add one after this** on an activity puts one in the
  middle.
- Tap an activity to change its words, move it, remove it, make it the one that
  is now, or mark it as a change. A change is shown with the word **Change** in
  a frame.
- **Saved days** has Morning, After school and Bedtime to begin with. Save your
  own beside them.
- **Options** has First and Then in place of Now and Next, one picture at a
  time, the line that says how to change the day, and whether each morning
  starts at the first activity again.

Putting the reader down, or going Back, returns to the child's page.

## Your own photos

    kobo send FILE --to pictureschedule

JPEG and PNG. A photo too large for the reader is made smaller on the way. The
name of the file becomes the words. The app keeps a grey copy on the reader, checks it, and only
then removes the file that was sent. There is room for 40.

## What it does not do

- The hold keeps a child from changing the day by accident. It is not a
  password.
- It does not call out when an activity should end, and has no times.
- It cannot show the picture while the reader is asleep.
- The people in the symbols are drawn much alike. A photo is better for
  somebody in particular.

## Guidance it follows

The page follows what these say about visual timetables: two pictures and no
more, words under each, what is finished taken away and said to be finished,
the next one moved up, one style of picture, and something unusual marked
before it happens.

- Leicestershire Partnership NHS Trust, *Using a First and Then / Now and Next
  visual timetable*
- Oxford Health NHS Foundation Trust, *Pictures and Symbols*
- East Sussex Healthcare NHS Trust, *Visual Supports*, adapted from the
  National Autistic Society
- BeyondAutism, *Visual supports*

None of them has seen or approved this app.

## Sources and licences

The symbols are Mulberry Symbols, CC BY-SA 4.0. See `THIRD-PARTY.md`.
`make/symbols.txt` is the list of those chosen, `make/build.py` turns them into
`data/`, and `make/fixture.py` draws the picture the tests send.
