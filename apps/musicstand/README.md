# Music Stand

A score reader for a Kobo on a music stand, with setlists and half-page
turns.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/stand.png" alt="The top half of a page at reading size"><br>The top half of a page at reading size</td>
<td width="50%" valign="top"><img width="300" src="screenshots/half-turn.png" alt="A half-page turn keeps the current line in view"><br>A half-page turn keeps the current line in view</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/zoom-staff.png" alt="Staff-width zoom for dense passages"><br>Staff-width zoom for dense passages</td>
<td width="50%" valign="top"><img width="300" src="screenshots/setlist.png" alt="A setlist resuming at its saved page"><br>A setlist resuming at its saved page</td>
</tr>
</table>

## Features

- Keeps the screen on while you play.
- The score has the whole panel. Touch the top edge for the title, or the
  middle of the page for the menu.
- Turn pages with the page buttons or by tapping the screen.
- Half-page turns: each page is split into two overlapping halves, so the line
  you are reading stays in view after a turn.
- **Staff width** in the menu crops the margins so the staves are larger,
  for dense passages.
- **Corner mark** flags a score in your library.
- Each score remembers its page, zoom and corner mark.
- Setlists keep rehearsal order and continue from one piece's last page to the
  next piece. Add scores from your library, move them up or down, or take them
  off from the menu beside each one. Deleting a setlist keeps its scores.
- Scores you send appear the next time you come back to Music Stand.

## Setup

1. To send PDF scores, install Poppler on your computer: `brew install
   poppler` on a Mac, or `sudo apt install poppler-utils` on Debian or Ubuntu.
   Music Stand uses its `pdftoppm` to turn each page into a picture. Folders
   of page images do not need it.
2. Set up the reader once over USB, if you have not already: `kobo setup`.
3. Send scores:

```sh
kobo musicstand push Prelude.pdf Sarabande.pdf
kobo musicstand push ~/Scores            # every PDF in the folder
kobo musicstand plan ~/Scores            # what a push would send
kobo musicstand ls
kobo musicstand rm ID
```

Commands use the reader `kobo setup` saved. Add `--device IP` for another
reader, or `--sim` to try a command on the simulator.

- A push adds to your library. Sending a score again under the same name
  replaces the old copy. `--replace` makes the library exactly what you sent
  and removes every other score.
- Each PDF in a folder becomes its own score. Page images directly in a folder
  become one score named after the folder. If a page cannot be read, the
  whole score is skipped. Other scores still import on a normal push.
  With `--replace`, any import failure leaves the library unchanged.
- A push ends by listing every score now on the reader.

Only send scores you have the right to use.

## Scores from a recording

`kobo musicstand score` writes a score from a recording or a MIDI file, into a
folder you can send as it is:

```sh
kobo musicstand models install           # once, about 360 MB
kobo musicstand score take.wav --title "Evening Song"
kobo musicstand push "Evening Song"
```

- A recording is heard by basic-pitch, which hears one instrument or voice.
  `--band` hears a whole band instead, one part per instrument, with dettato;
  install it with `kobo musicstand models install --band` (about 740 MB more,
  and about 120 MB of weights the first time it runs).
- `kobo` finds the beat, the bars and the key itself, and Verovio draws the
  pages. A melody goes on one staff, anything wider on two.
- With a band, `--part all` (the default) puts every part on two staves like a
  piano, `--part melody` keeps the top line, and `--part NAME` one instrument.
  The command lists the parts it heard.
- `--tempo BPM` sets the beat when it was read wrong.
- Beside the pages are the MusicXML, for any notation program, and the MIDI
  that was heard. A push sends only the pages.
- Scores of a whole band are a starting point, not an engraving; expect to
  correct them.

The models are not part of Cobalt. They are installed only when you ask, in a
Python environment of their own under `~/.local/share/kobo/musicstand-models`
(`KOBO_MUSICSTAND_MODELS` moves it), and `kobo musicstand models remove`
deletes it. The Mac app's Music Stand panel does the same from its Listen
section, and records from the microphone or from what the Mac is playing
(macOS 14.2 or later) for it.

dettato's code and weights are Apache-2.0, but some of the music its band and
drum parts learned from is licensed for non-commercial use only. Use `--band`
for your own practice, not for scores you sell.

## Permissions

- `keep-awake`: keeps the screen on while a score is open.

## Development

```sh
cargo test -p kobo-musicstand
python3 scripts/check-apps-sim.py musicstand
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. `scripts/quality/check-musicstand-shelf-sim.py` covers sending a score.

## Credits

The screenshots show Bach's Cello Suite No. 1 (BWV 1007), a public-domain
engraving from the Mutopia Project.
