# Flashcards

Review flashcard decks on your Kobo, offline. Import Anki packages on your
computer and send them to the reader over Wi-Fi.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/first-use.png" alt="First launch offers a sample deck"><br>First launch offers a sample deck</td>
<td width="50%" valign="top"><img width="300" src="screenshots/complete.png" alt="A finished review and the cards due tomorrow"><br>A finished review and the cards due tomorrow</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/states/question-japanese-svg.png" alt="Read the prompt"><br>Read the prompt</td>
<td width="50%" valign="top"><img width="300" src="screenshots/states/answer-reveal.png" alt="Reveal the answer and rate the card"><br>Reveal the answer and rate the card</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/japanese.png" alt="A Japanese card"><br>A Japanese card</td>
<td width="50%" valign="top"><img width="300" src="screenshots/long-answer.png" alt="A long answer under its question"><br>A long answer under its question</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/media.png" alt="A card with an image: a star chart and its answer"><br>A card with an image: a star chart and its answer</td>
<td width="50%" valign="top"><img width="300" src="screenshots/preview.png" alt="Previewing a card and its image on the computer"><br>Previewing a card and its image on the computer</td>
</tr>
</table>

## Features

- Tap one or more decks, including individual subdecks, then **Start review**.
  Selections stay checked as you turn pages. The heading counts selected
  decks and the button counts cards. **All due cards** selects scheduled
  cards. A deck with no cards due can offer up to 20 unseen cards when
  you select it directly.
- Reveal the answer and grade it Again, Hard, Good or Easy.
- A card you grade Again comes back at the end of the same session.
- Each grade sets the day the card comes back, with the FSRS scheduler Anki
  uses, so cards come due on their own between pushes. When everything due is
  done, the app says so and says when the next cards are due.
- Long cards turn page by page without covering the controls.
- Images (PNG, JPEG and SVG converted on the computer), cloze cards and
  Japanese text.
- Audio and video attachments are listed but do not play.
- A built-in sample deck to try it without importing anything.
- Grades are kept in a review log on the reader and survive a restart and a
  new push of the same collection.

## Importing a collection

Set up the reader once over USB with `kobo setup`, if you have not already.
Import runs on your computer with a separate helper, `flashcards-import`.
Export a deck from Anki (File, Export, Anki Deck Package), then send it:

```sh
kobo send deck.apkg
```

This reads the collection on the reader over Wi-Fi, adds the deck to it on
your computer, and sends the result back. **Import Deck** in the Cobalt
window does the same, and so does `kobo flashcards add deck.apkg`. The
reader's review log is kept. A deck whose cards are already on the reader is
not added twice. A `.colpkg` or legacy `collection.apkg` replaces every
deck on the reader, so it asks first, or takes `--replace`.

After the transfer, tap the notification or open Flashcards. Use **More → Reload decks**
to check for a new collection while the app is open. An active review keeps its
current cards until you return to the deck list or open the import notification.

Large packages are prepared on your computer. For collections over 32 MiB,
Flashcards 0.2.23 and later read the index first and load each illustration
when its card appears. Large illustrations can be downscaled and multiple images
can share one illustration. Scripts do not run. Check
[format support](../../docs/FLASHCARDS_COMPATIBILITY.md) before using a
deck that depends on interactivity, media playback or specialist fonts.

To build and check a collection on your computer step by step instead:

```sh
kobo flashcards status                                   # check the helper
kobo flashcards formats                                  # supported package types and limits
kobo flashcards import deck.apkg --merge collection.cobfc
kobo flashcards verify collection.cobfc
kobo flashcards preview collection.cobfc --out preview.html
kobo flashcards push collection.cobfc                    # send it over Wi-Fi
```

Anki's current export format is read as it is. Flashcards picks up a pushed
collection the next time it opens or the reader wakes.

- `--replace` replaces the collection from a `.colpkg`.
- `--merge NEW.cobfc --merge-into EXISTING.cobfc` adds an `.apkg` to an
  existing collection.
- `preview` writes an HTML page showing each card's front and back, counts
  and media. It does not reproduce the reader's page layout.
- `push` sends the collection over Wi-Fi and prints what is on the reader. The
  reader holds one collection, so add a deck with `--merge-into` and push the
  result. The reader's review log is kept.
- `stage COLLECTION.cobfc --kobo-root MOUNT` copies it to a reader plugged in
  over USB instead, and resumes if interrupted.

To copy the review log back to your computer:

```sh
kobo flashcards export-review-log --kobo-root MOUNT reviews.ndjson
```

Grades on the reader are not applied to Anki's scheduling. New cards beyond
the ones due on the day you imported arrive with the next push.

### Installing the import helper

The helper is a separate program so the reader app contains no Anki code. Put
it next to `kobo` or on your `PATH`, or set `KOBO_FLASHCARDS_IMPORT` to its
path. To build it from source you need Rust 1.88 or newer and `protoc`:

```sh
cargo +1.88.0 build --locked --manifest-path crates/kobo-flashcards-import/Cargo.toml
```

## Limits

- Only the package formats in
  [FLASHCARDS_COMPATIBILITY.md](../../docs/FLASHCARDS_COMPATIBILITY.md) are
  supported. A package from an Anki newer than the helper is refused with the
  fix: tick Support older Anki versions in Anki's export window.
- Collections from earlier versions of this app must be imported again.
- The importer converts still GIF and WebP images and combines up to 16 images
  per side into one illustration. Animated GIF and WebP files are unsupported.
- Template styles and scripts are not applied.

## Permissions

None. Flashcards runs offline.

## Development

```sh
cargo test -p kobo-flashcards
python3 scripts/check-apps-sim.py flashcards
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. The Japanese and long-answer examples come from `drive-full.kobo`.
The first launch and completed review come from the states captured by
`scripts/quality/check-flashcards-sim.py` in `screenshots/states/`.

## Credits

The interface uses Atkinson Hyperlegible. Japanese text uses a subset of Noto CJK
under the SIL Open Font License. **Licences & about**, in the app's
menu, lists every notice. The import helper uses Anki's `rslib` under AGPL-3.0
and carries its own notices, shown by `kobo flashcards --licenses`. See
[THIRD-PARTY.md](THIRD-PARTY.md).
