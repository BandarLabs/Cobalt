# Audiobooks

Play the audiobooks on your Kobo, with chapters, speed, a sleep timer and your
place kept. Search LibriVox for free ones to download.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/library.png" alt="The library, with a book on the go first"><br>The library, with a book on the go first</td>
<td width="50%" valign="top"><img width="300" src="screenshots/player.png" alt="The player, with cover, chapter and transport"><br>The player</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/chapters.png" alt="The chapters of a book, with the one playing marked"><br>The chapters, with the one playing marked</td>
<td width="50%" valign="top"><img width="300" src="screenshots/speed.png" alt="Playing speed, from half to three times"><br>Speed, with the common ones a tap each</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/sleep.png" alt="The sleep timer"><br>The sleep timer</td>
<td width="50%" valign="top"><img width="300" src="screenshots/headphones.png" alt="Choosing headphones"><br>Play asks for headphones when none are connected</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/classics.png" alt="A short story ready to play and free classics to download"><br>A reader with no audiobooks yet</td>
<td width="50%" valign="top"><img width="300" src="screenshots/add.png" alt="Search LibriVox, download a classic or create a book"><br>Add audiobooks</td>
</tr>
</table>

The book shown is *A Christmas Carol* by Charles Dickens, read by Jeff Robinson
for LibriVox, with John Leech's 1843 picture as its cover. Both are in the
public domain.

## Features

- Plays what you send or copy onto the reader: MP3, M4B and M4A (AAC), Ogg
  Vorbis, Ogg Opus, FLAC and WAV, and the `.mp3z` archives the reader's own
  store uses. A folder of numbered files is one book with a part per file,
  which is how a ripped set of discs arrives.
- Shows the book's own cover, title, author and narrator, and its chapters,
  whether they are in the file, in an ID3 tag, in Ogg comments, or one per
  file.
- Chapter keys either side of the transport, and a chapter list that opens
  on the chapter playing. Back within a chapter goes to its start; back
  again goes to the one before.
- Speed from half to three times, in steps of five percent, with the voice's
  pitch unchanged. The common speeds are a tap each.
- A sleep timer: in 15, 30, 45 or 60 minutes, or at the end of this chapter.
- Your place in every book is kept. Opening a book again carries on where
  you left it, a few seconds earlier the longer you have been away, and the
  library lists the books on the go first with how much is left in each.
- Losing the headphones keeps your place. Play carries on from where the
  sound stopped once they are back.
- Backing out of the player keeps the book playing; the book at the top of the
  library leads back to it. The page keys skip half a minute either way, and a
  tap on the line goes to that part of the book.
- Plays through Bluetooth headphones or speakers on the MediaTek readers:
  Clara BW, Clara Colour, Libra Colour and Elipsa 2E. If none is connected,
  tapping a book opens a device picker, and the book starts once one
  connects.
- *The Gift of the Magi* by O. Henry comes with the app, ready to play with no
  account, computer or Wi-Fi.
- Eight well-known books to download, 13 to 96 MB each, with **Get** beside
  each one.
- **+** searches everything LibriVox has recorded, by title or author. Each
  book has a page with its cover, who reads it, how long it is and how large
  the file is. A long book comes in parts, each downloaded by itself.
- A download carries on where it stopped after losing Wi-Fi or closing the
  app. There is one at a time.
- The book you are listening to leads the library with its cover, and plays,
  pauses, skips half a minute and moves along its line from there.
- Playback works offline. Searching LibriVox and using Studio require Wi-Fi.

The recordings and their covers are from [LibriVox](https://librivox.org),
whose volunteers give them to the public domain. The files come from the
[Internet Archive](https://archive.org).

### Making a book

Open **Library → Audiobooks → + → Create from a topic** to make a book with your own
paid accounts. If a book is unfinished, **Resume creation** opens the unfinished project. Review the saved topic and progress before continuing.

- Type a topic. Exa researches it, OpenAI writes an original script and
  ElevenLabs narrates it. Before anything is spent, it shows what a book
  takes: about 3 to 8 minutes and roughly $1 to $5 across the three accounts,
  most of it narration.
- Finished books are saved as `.mp3z` files in the Audiobooks folder, so they
  also appear in the Kobo's My Books, and they list and play here like any
  other book.
- Each narrated part is kept as it arrives. If a book stops part way, even
  across a restart, **Resume** carries on from the next part and does not pay
  for the finished ones again.

## Setup

1. Open Audiobooks. *The Gift of the Magi* is ready to play, and there are
   free classics under it to download. Tap **+** to search for others.
2. To add your own, send a file over Wi-Fi with `kobo send story.m4b` or from
   the Mac app, and tap its notification when it arrives. Files already on the
   reader are found by themselves, wherever its own books go, including an SD
   card. One file is one book; a folder of numbered files is one book with a
   part per file.
3. Open Audiobooks and tap a book. Connect headphones or a speaker when
   asked.

To work on making a book from a topic, create an API key with Exa (research), OpenAI
(writing) and ElevenLabs (narration), save them in `~/.exa`, `~/.openai` and
`~/.elevenlabs`, and install the three keys:

```sh
kobo secret set exa
kobo secret set openai
kobo secret set elevenlabs
```

The app checks all three keys before making any paid request. If one is
missing, it names the exact command to run and keeps your topic, so **Check
again** picks up where you were. The runtime attaches each key only to its
provider's endpoints, and the app never sees them.

## What plays and what does not

Everything is decoded on the reader by the runtime, in pure Rust: MP3, AAC-LC
in MPEG-4, Ogg Vorbis, Ogg Opus, FLAC and WAV. HE-AAC (AAC with SBR) is not
decoded; a file that says it needs it is refused as a kind this reader cannot
play. Books with DRM do not play. A listing stops at two thousand books and
says so.

Sound goes out through the Bluetooth audio service of the MediaTek readers
(Clara BW, Clara Colour, Libra Colour, Elipsa 2E). On the readers with a
standard Linux Bluetooth stack (Libra 2, Sage, Clara 2E) the app can switch
Bluetooth on and pair headphones, but the runtime has no way to send them
sound yet, and the player says so. The reader's own software has to have
started the Bluetooth radio once since the reader was switched on; if it has
not, the player asks you to turn Bluetooth on from the Kobo home screen and
come back.

## Permissions

- `network`: searches and downloads from the Internet Archive, which is where
  LibriVox keeps its recordings. Making a book also calls Exa, OpenAI and
  ElevenLabs.
- `audio`: lists and plays the audiobooks on the reader.
- `bluetooth-audio`, `bluetooth-control`: finds and connects headphones or
  speakers.

## Development

```sh
cargo test -p kobo-audiobook
(cd examples/audiobook && kobo dev)   # in the browser simulator
python3 scripts/check-apps-sim.py audiobook --all-routes
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

The simulator check seeds two books from `crates/kobo-audio/fixtures` and
simulates a pair of headphones once Bluetooth is switched on. The studio's
end-to-end check, `scripts/quality/check-audiobook-sim.py`, runs the creation
flow against local test servers.

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).
