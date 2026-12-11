# Preprints

Browse and search arXiv preprints, and read them on your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/listing.png" alt="A subject's newest preprints"><br>A subject's newest preprints</td>
<td width="50%" valign="top"><img width="300" src="screenshots/abstract.png" alt="A paper's abstract"><br>A paper's abstract</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/formulas.png" alt="Typeset mathematics"><br>Typeset mathematics</td>
<td width="50%" valign="top"><img width="300" src="screenshots/table.png" alt="A table of figures kept in its columns"><br>A table of figures kept in its columns</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/figure.png" alt="A figure of map screenshots with its caption"><br>A figure of map screenshots with its caption</td>
<td width="50%" valign="top"><img width="300" src="screenshots/saved.png" alt="A saved search and a followed subject"><br>A saved search and a followed subject</td>
</tr>
</table>

## Features

- Browse every arXiv category, newest first, under arXiv's own headings
  (Computer Science, Mathematics, Astrophysics and the rest), or search the
  whole archive.
- Papers open on their abstract. **Full text** opens arXiv's HTML version,
  available for papers submitted since December 2023. Older papers say that no
  full text is available.
- Mathematics is typeset at the size of the surrounding text, inline or on its
  own line. Very long papers type the first formulas and show the rest as text
  so the paper still opens quickly.
- Tables keep their columns. When a table is too wide for the screen, each row
  is stacked with its headings. Long tables repeat their headings on each
  page.
- Figures load after the text, fitted to the screen with their captions.
- **Keep for offline** puts a paper and its figures in **Library**, where it
  opens without a connection. A paper says it is offline only once it is
  fully on the reader. **Remove from library** undoes it. Library shows how
  many papers are ready offline and how much room they take.
- A search finds papers with all of its words, in any order. Words in quotes
  stay a phrase. arXiv's own syntax works too: `au:hinton AND ti:capsule`,
  `abs:"diffusion model" ANDNOT cat:cs.CV`, with the fields `ti`, `au`, `abs`,
  `co`, `jr`, `cat`, `rn`, `id` and `all`.
- **Sort** above search results lists them **Newest** first or most
  **Relevant** first. A new search uses the last order chosen, and a saved
  search keeps its own.
- **Save this search** and **Follow this subject** add shortcuts to **Saved**.
  Followed subjects also sit at the top of the first screen.
- The bar over a paper shows its title.
- Results come 100 at a time. **Older papers** appears on the last page when
  there are more, and adds the next hundred to the end of the list.
  The button at the foot of a listing cycles its reach between **Any time**,
  **Latest mailing**, **This week** and **Last 30 days**. **Latest mailing** is
  the new submissions and cross-lists in arXiv's newest announcement, read from
  the subject's "new" page, and it works at the weekend too. For a search it is
  the submission window behind that announcement.

## Permissions

- `network`: fetches listings, papers and figures from arXiv.

## Development

```sh
cargo test -p kobo-arxiv
python3 scripts/check-apps-sim.py arxiv
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Preprints is an unofficial reader built on the public arXiv API. It is not
affiliated with, endorsed by or connected to arXiv, and at arXiv's request it
does not use the arXiv name. Thank you to arXiv for use of its open access
interoperability.
