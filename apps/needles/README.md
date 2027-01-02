# Needles

Row counters and your Ravelry library, with patterns you own readable offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/project.png" alt="Row 18 of the heel of a 1917 sock pattern"><br>Row 18 of the heel of a 1917 sock pattern</td>
<td width="50%" valign="top"><img width="300" src="screenshots/pattern.png" alt="A pattern from the Khaki Knitting Book, 1917, with its photograph"><br>A pattern from the Khaki Knitting Book, 1917, with its photograph</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/patterns.png" alt="Your patterns and the included ones"><br>Your patterns and the included ones</td>
<td width="50%" valign="top"><img width="300" src="screenshots/ravelry.png" alt="Patterns synced from a Ravelry library"><br>Patterns synced from a Ravelry library</td>
</tr>
</table>

## Features

- The row count fills the middle of the screen, to be read at arm's length.
  **+1 row** saves on every tap. **Undo** reverses the last count.
- Three patterns are included: a garter stitch scarf, a ribbed hat and plain
  socks. **Choose a pattern** lists them, and **Add your own** says how to
  send one.
- Opening a pattern starts a project named after it, with a separate count
  for each of its sections. The row over the count goes back to the pattern,
  on the page you left it at. **Projects** in the top bar switches between
  projects.
- A PDF is shown as its own pages, so its charts and photos stay in place.

Under More, the three dots in the top bar:

- **Patterns** lists every pattern, and **Sections** each section with its
  row.
- **Repeat length** follows a repeat of 4, 8, 12 or 16 rows, or none.
- **Start section again** sets the section back to row 0 for the second
  sleeve or the second sock. Undo brings the old count back.
- **Ravelry library** browses your Library, Queue and Favorites.
- **Use landscape** turns the counter on its side with the count beside its
  controls.

Following a project keeps the screen on. Counters, Ravelry details and
patterns stay available offline.

## Setup

Set up the reader once over USB with `kobo setup`, if you have not already.
For Ravelry, sign in at [ravelry.com/pro/developer](https://www.ravelry.com/pro/developer),
make an app there and give it a **Basic Auth: personal account access** key.
Ravelry does not show your library, queue or favorites to a read-only key.
Then install the key on the reader. It is typed as the username Ravelry gives,
a colon and the personal key:

```sh
kobo secret set ravelry
```

Ravelry lets such a key do anything your account can. Cobalt sends it only to
read whose key it is and your library, queue and favorite patterns, and Needles
never sees it. Each list brings up to 60 patterns.

## Adding a pattern you own

Open Cobalt on your computer, click Needles under Reader Tools, choose the
pattern and send it. Or use the command:

```sh
kobo needles preview PATTERN.pdf      # what would be sent
kobo needles push PATTERN.pdf         # send it to the reader
kobo needles push PATTERN.md --sim    # or to the simulator
```

A PDF is sent as it is and the reader draws its pages. This needs Needles
0.1.23 or later on the reader, which needs Cobalt 0.3.76 or later. A PDF that
asks for a password is refused.

Each push adds the pattern to the ones on the reader and prints the list. A
pattern with the same title replaces the old copy. `--replace` leaves only
the pattern you send. In Needles, **Check for patterns** shows a new pattern
at once; it also appears the next time Needles opens or the reader wakes.

### Text patterns

A Markdown or text pattern sets its own text size and brings its sections:
each `##` heading becomes a section to count. Charts travel as PNG files next
to the pattern. One that refers to `chart-lace.png` picks up that file and
shows it inline.

A PDF can be turned into Markdown first, to edit it or to have its sections
counted:

```sh
kobo needles prepare PATTERN.pdf --out PATTERN.md
kobo needles push PATTERN.md
```

This uses Poppler's `pdftotext`, which `kobo needles setup` installs. Scanned,
encrypted or damaged PDFs are refused with a reason, and pages that hold only
a chart or photo are listed in the report.

## Limits

- A PDF brings no sections of its own. Its project starts with Body, Sleeve
  and Finishing.
- Give the PNG charts of different text patterns different names: they share
  one folder on the reader.
- Project notes cannot be written back to Ravelry. Edit them on ravelry.com.

## Permissions

- `network`: reads your Ravelry library.
- `keep-awake`: keeps the screen on while you follow a project.

## Development

```sh
cargo test -p kobo-needles
python3 scripts/check-apps-sim.py needles
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Needles is not affiliated with Ravelry. It reads metadata from your own
account only and does not redistribute patterns.

The three included patterns were written for Needles and carry the project's
own licence.

Turning a PDF into Markdown uses Poppler's `pdftotext`, a separately installed
tool licensed under the GPL. It runs on your computer and is not bundled.
