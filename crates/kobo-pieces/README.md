# kobo-pieces

Playing cards and mahjong tiles for games that paint their table as one
picture, and type for the pages a game composes itself. `Deck::new(width)` and
`Tiles::new(width, height, thick)` draw onto a `Canvas`, `print::write` sets
words on it, and `Canvas::into_grey` gives the bytes for
`Context::put_picture`.

To see the pack or the tiles at a size:

```sh
cargo run -p kobo-pieces --example sheet sheet.png cards 142
cargo run -p kobo-pieces --example sheet sheet.png tiles 104
```

## Where the artwork comes from

| Artwork | Source | Licence |
| --- | --- | --- |
| Twelve court cards | "English pattern" jack, queen and king of each suit, drawn by Dmitry Fomin, Wikimedia Commons | CC0 1.0 |
| Thirty-three tile faces | riichi-mahjong-tiles by FluffyStuff, folder `Regular`, commit `26e127ba2117f45cdce5ea0225748cc0cfad3169` | CC0 1.0 |
| Suits, aces, card back, white dragon, tile bodies | drawn here, in `assets/shapes.txt` and in code | the licence of this repository |

`tools/art.py` turns the drawings into sixteen greys: it replaces the colours,
makes the lines heavier for a card eleven millimetres wide, and clears the
corners of the court cards, which the crate prints itself. Its opening comment
says which files it expects. The words and the figures in the corners are set
in the reader's own book face by `kobo-text`.
