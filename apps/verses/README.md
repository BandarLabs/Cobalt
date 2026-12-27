# Verses

A public-domain poem each day, set as a reading page.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/today.png" alt="Today's poem"><br>Today's poem</td>
<td width="50%" valign="top"><img width="300" src="screenshots/reading.png" alt="The reading page"><br>The reading page</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/browse-offline.png" alt="The offline shelf"><br>The offline shelf</td>
<td width="50%" valign="top"><img width="300" src="screenshots/attribution.png" alt="A poem with its author, year and source"><br>A poem with its author, year and source</td>
</tr>
</table>

## Features

- A new public-domain poem every day. With no network, the day's poem comes
  from 556 bundled poems by 113 poets, from Wyatt and Shakespeare to Hardy,
  Dickinson, Yeats and Millay.
- Poems open with a two-line drop cap when the first stanza has room.
  The longest line sets the left margin for the whole poem.
- Sonnets and short poems sit whole on one page. Longer poems turn the page
  between stanzas. Tap the sides of the page to turn it, and touch the top to
  bring the bar back.
- Tap the middle of a poem for **Make a quote card**. The card is kept on the
  reader and offered to your paired computer.
- An offline shelf that keeps each poem's author, first publication year and
  source. Browse it by poem, with favourites first, or by poet, with how many
  of each poet's poems are here.
- Search [PoetryDB](https://poetrydb.org/) by title, poet or line, and keep
  poems you find as offline favourites.
- **Poem of the day** is a sleep screen, off until it is picked in Settings.
  It shows one whole short poem a day from 226 of the bundled ones that fit a
  page, in an order of its own that keeps a poet from coming back within a
  week. Opening Verses leaves a month of them on the reader, and the reader
  shows them with Verses closed and Wi-Fi off.
- Translations appear only when the translation itself is in the public
  domain.

## Permissions

- `network`: fetches the daily poem and PoetryDB search results.

## Development

```sh
cargo test -p kobo-verses
python3 scripts/check-apps-sim.py verses
```

`make/sleep_order.py` chooses and orders the poems for the sleep screen and
writes `src/sleep_order.rs`. Run it again after changing the shelf.

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.
