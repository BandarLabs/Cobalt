# Preprints

Browse and search arXiv preprints, and read them on your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/subjects.png" alt="Browse papers by field"><br>Browse papers by field</td>
<td width="50%" valign="top"><img width="300" src="screenshots/group.png" alt="Choose a subject in Computer Science"><br>Choose a subject in Computer Science</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/listing.png" alt="A subject's newest preprints"><br>A subject's newest preprints</td>
<td width="50%" valign="top"><img width="300" src="screenshots/abstract.png" alt="A paper's abstract"><br>A paper's abstract</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/formulas.png" alt="Typeset mathematics"><br>Typeset mathematics</td>
<td width="50%" valign="top"><img width="300" src="screenshots/table.png" alt="A table of figures kept in its columns"><br>A table of figures kept in its columns</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/figure.png" alt="A plot with its caption"><br>A plot with its caption</td>
<td width="50%" valign="top"><img width="300" src="screenshots/saved.png" alt="A saved search"><br>A saved search</td>
</tr>
</table>

The reader examples show equations and a plot from [Sun et al.](https://arxiv.org/abs/2503.04882v2)
and a table from [Eze et al.](https://arxiv.org/abs/2503.06466v1).
Both papers are [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
Cobalt reflowed the text and scaled the plot for the screen.

## Features

- Browse every arXiv category, newest first, under arXiv's own headings
  (Computer Science, Mathematics, Astrophysics and the rest), or search the
  whole archive.
- Papers open on their abstract, with paragraph breaks preserved. **Full text**
  opens the offline copy if you have one. Otherwise it opens arXiv's HTML version,
  available for papers submitted since December 2023. Older papers say that no
  full text is available.
- Mathematics is typeset inline or on its own line. Repeated expressions
  share a drawing. If a TeX macro is unknown, the reader tries the paper’s
  MathML. Unsupported expressions and those beyond 2,048 distinct formulas
  appear as text, with a notice above the paper.
- Tables keep their columns. When a table is too wide for the screen, each row
  is stacked with its headings. Long tables repeat their headings on each
  page.
- Figures load after the text, fitted to the screen with their captions.
  Some HTML editions omit images that appear in the PDF. The reader marks
  missing image links and keeps their captions.
- **Keep for offline** puts a paper and its figures in **Library**, where it
  opens without a connection. You can browse other papers while it downloads.
  A saved paper has an 8 MiB limit. Figures
  that do not fit are left out and their captions stay in the text.
  **Remove from library** undoes it. Library shows how many papers are
  ready offline and how much room they take.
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
- `frontlight-control`: the light button on a reading page.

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
