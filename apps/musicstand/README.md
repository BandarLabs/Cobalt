# Music Stand

Scores and chord sheets on a Kobo on a music stand, in one library, with
setlists that hold both.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/stand.png" alt="A whole page of a score"><br>A whole page of a score</td>
<td width="50%" valign="top"><img width="300" src="screenshots/half-turn.png" alt="The next page above, and the foot of this one still below"><br>The first tap turns the top half</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/song.png" alt="A song with its chords"><br>A song with its chords</td>
<td width="50%" valign="top"><img width="300" src="screenshots/song-panel.png" alt="Changing a song's key, capo and text size"><br>Changing a song's key, capo and text size</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/library.png" alt="Scores and songs in one library"><br>Scores and songs in one library</td>
<td width="50%" valign="top"><img width="300" src="screenshots/setlist.png" alt="A setlist in playing order"><br>A setlist in playing order</td>
</tr>
</table>

## Playing

- Scores and songs are listed together by title. A score says how many pages it
  has, a song who it is by.
- Turn with the page buttons, by tapping the right or the left of the page, or
  with a Bluetooth pedal that is paired with the reader and sends the arrow,
  Page Up, Page Down, Enter or Space keys.
- The music has the whole panel. Touch the top edge for the title, or the
  middle of the page for the menu.
- The screen stays on for up to an hour after the last turn of a page.
- **Corner mark** in the menu flags a piece in the library.
- Music Stand opens again on the page it was closed on. Each piece keeps its
  own settings.

A score is shown a whole page at a time and turns in two steps. The first tap
turns only the top half of the page, so you can play on from the bottom half. The
second turns the rest. **Staff width** crops the margins so the staves are larger,
for dense passages, and shows half a page at a time. So does a reader held
sideways.

A song has its key, its capo and the size of its words in the menu, and "Fit on
one page". Raising the key changes how the song sounds. Moving the capo changes
the shapes and keeps the sound.

A setlist keeps scores and songs in playing order, and the end of one piece
turns to the start of the next. Add pieces from the library, and move them or
take them off from the menu beside each one. Deleting a setlist keeps its
music.

## Sending music

On a Mac, open Cobalt, click Music Stand under Reader Tools, choose your music
and send it. On any computer, use the command:

```sh
kobo send song.cho --to musicstand
kobo send Prelude.pdf song.cho gig.setlist --to musicstand
```

Set up the reader once over USB, if you have not already: `kobo setup`.

Music you send appears the next time you come back to Music Stand, or with
**Check for music** under **Add music**. Only send music you have the right to
use.

### Songs and setlists

They go to the reader as they are, and need Music Stand 0.1.19 or later there.
The kind is told from what is in the file and not from its name.

- **ChordPro** (`.cho`, `.crd`, `.chopro`, `.chordpro`, `.pro`): titles, artist,
  key, capo, time, tempo, sections with labels, comments, annotations, chord
  grids, tab, page breaks, several songs in one file. `{chorus}` prints the last
  chorus again in full, so that nobody has to turn back for it.
- **Plain text** (`.txt`): a line of chords above a line of words. The column a
  chord starts in says which letter it belongs to. `Title:`, `Artist:`, `Key:`
  and `Capo` lines at the top are read. A file without a title takes its name.
- **Setlists** (`.setlist`): one title on each line, or `Title - Artist`. A
  title can be a score or a song. One that is not here yet waits on the list
  until it is sent.

A song sent again with the same title and artist takes the place of the old copy
and keeps its key, its capo and its setlists. A song is removed from the menu
beside it in the library.

`.txt` and `.pro` files are other things as often as they are songs, so they go
to Music Stand only with `--to musicstand`, and a folder leaves them out.

### Scores

A PDF goes to the reader as it is, and the reader draws its pages. This needs
Music Stand 0.1.20 or later there, and Cobalt 0.3.76 or later. A PDF may be
32 MB. Page images are scaled on your computer first.

```sh
kobo musicstand push Prelude.pdf Sarabande.pdf
kobo musicstand push ~/Scores            # every PDF and ChordPro file in it
kobo musicstand plan ~/Scores            # what a push would send
kobo musicstand ls                       # the scores on the reader
kobo musicstand rm ID
```

Commands use the reader `kobo setup` saved. Add `--device IP` for another
reader, or `--sim` to try a command on the simulator.

- A push adds to your library. Sending a score again under the same name
  replaces the old copy. `--replace` makes the scores exactly what you sent and
  removes every other score. It leaves songs as they are.
- Each PDF in a folder becomes its own score. Page images directly in a folder
  become one score named after the folder. If a page cannot be read, the
  whole score is skipped. Other scores still import on a normal push.
  With `--replace`, any import failure leaves the library unchanged.
- A push ends by listing every score now on the reader.

## How a song is set

Chords are placed by measuring the words in the typeface they are drawn in, at
the size they are drawn in. No characters are counted. When two chords would
touch, the second syllable is moved right and joined with a hyphen. A line too
long for the page goes on below and takes its chords along.

A section stays whole where that leaves less than a quarter of the page before it
empty. Otherwise the page turns between two of its lines, with at least two lines
on each side, so that a song takes as few page turns as it can.

A chord name that cannot be read is printed as it is, left where it is by a
change of key, and named in the menu.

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

- `keep-awake`: keeps the screen on while a piece is open.

## Development

```sh
cargo test -p kobo-musicstand
python3 scripts/check-apps-sim.py musicstand
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. The other routes are `drive-states.kobo` for scores,
`drive-songs.kobo` for songs, `drive-setlists.kobo`, `drive-pdf.kobo` for a PDF,
and `drive-sent.kobo` for songs and a score sent together. `fixtures/` holds
three traditional songs and a setlist for that route, and a PDF of empty staves.
They are not part of the application.
`scripts/quality/check-musicstand-shelf-sim.py` covers sending a score.

## Limits

- A reader holds 2,000 songs and 200 setlists. A song file may be 2 MB.
- Pictures, ABC, LilyPond and MusicXML inside a ChordPro file are left out, and
  the end of the song says so. Chord diagrams (`{define}`) are not drawn.
- German chord names, where H is B natural, are printed and not moved.
- Tab and chord grids are set in a typeface of one width at the reader's own text
  size. The text size of the song does not change them.
- A page cannot scroll by itself.

## Credits

Two scores are bundled, 240 kB, from the Mutopia Project, whose typesetters
placed them in the public domain:

- Prelude from Bach's Cello Suite No. 1 (BWV 1007), typeset by Andreas Scherer,
  Mutopia-2018/01/19-517. It is also in the screenshots.
- Minuet in G (BWV Anh. 114), attributed to Christian Petzold, typeset by Allen
  Garvin, Mutopia-2017/01/19-75.

Their pages are in `scores/`, drawn from the PDFs in 16 greys.

One song is bundled, 1.4 kB: four of the seven verses and the chorus of "A Home
on the Range", from John A. Lomax, *Cowboy Songs and Other Frontier Ballads*
(1910), in the text of Project Gutenberg eBook 21300. The words are in the public
domain in the United States. `tools/check_sample.py` compares every line with the
book. The chords are not from the book. They are a plain setting in three chords,
made for this application and given under the licence of this repository.
