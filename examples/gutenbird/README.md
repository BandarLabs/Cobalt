# Gutenbird

Browse free book libraries and read their books on your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/shelf.png" alt="Popular Project Gutenberg books with their covers"><br>Popular Project Gutenberg books with their covers</td>
<td width="50%" valign="top"><img width="300" src="screenshots/book.png" alt="A book with its cover, edition and description"><br>A book with its cover, edition and description</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reading.png" alt="The Adventures of Sherlock Holmes open in the reader"><br>Offline reading</td>
<td width="50%" valign="top"><img width="300" src="screenshots/bookmarks.png" alt="Two bookmarks with the words on each page"><br>Bookmarks</td>
</tr>
</table>

## Features

- Works with Project Gutenberg, Standard Ebooks, Open Library and any other
  OPDS catalog you add by its address.
- Search and browse catalogs, with covers.
- **On this device** lists every book you have downloaded, with its author and
  size, and opens it without a connection. The first screen says how many
  books are ready offline. Remove a book from its menu.
- Come back to Gutenbird and it opens the book you were reading, at your
  place.
- One tap on **Read** downloads a book. EPUB is used when available, with
  progress on screen, and plain text otherwise. When Project Gutenberg offers
  a book with and without its pictures, the illustrated edition is used if it
  fits on the reader; **Choose download** still offers the other.
- Books open in the shared reader, with text size, front light, bookmarks and
  highlights. Hold a word and drag across a passage to highlight it. Drag
  either handle to adjust the selection.
- OPDS 1.2 and 2.0 catalogs look and behave the same.

See [docs/OPDS.md](../../docs/OPDS.md) for how the OPDS client handles real
catalogs.

## Permissions

- `network`: reads catalogs and downloads books.
- `frontlight-control`: adjusts the front light while reading.

## Development

```sh
cargo test -p kobo-gutenbird
(cd examples/gutenbird && kobo dev)   # in the browser simulator
python3 scripts/check-apps-sim.py gutenbird
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).
