# Open Papers

Search open-access papers in medicine and biology, and read them as pages.

Papers are usually published as PDFs made for a sheet of paper, which do not
fit a small screen. Many are also in a public archive in the markup journals
use, which says what every part is. This app sets that markup as pages at the
size you read at.

The app shows research papers. It does not give medical advice, and being in
the archive does not mean that a paper is right.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reading-first-page.png" alt="The first page of a paper"><br>The first page of a paper</td>
<td width="50%" valign="top"><img width="300" src="screenshots/results.png" alt="What a search found"><br>What a search found</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reading-figure.png" alt="A figure from a paper"><br>A figure from a paper</td>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Subjects to start from"><br>Subjects to start from</td>
</tr>
</table>

## Using it

- **Search** takes words from a title or an abstract, an author's name, a DOI,
  or an archive number such as PMC539064. Results come 25 at a time, up to
  200, and can be put with the closest match or the newest first.
- The first screen has ten subjects, which list the newest papers whose titles
  have words such as "genome" or "genetics", and your last four searches. The
  bin at the top of a search's results takes it off the first screen.
- A paper's own page gives its authors, journal, date, licence and as much of
  its abstract as fits. If the archive says that it has been corrected or
  retracted since, or that concern has been expressed, that comes first.
- **Read** opens the text. A citation goes to its reference. A reference to a
  paper that is in the archive opens that paper's page, and Back returns to
  the page you left.
- Search in the text, type size, bookmarks and highlights are those of the
  reader used across Cobalt. It has no list of a paper's sections.
- The last 12 papers you read stay on the reader as text. The download mark
  keeps a paper with its figures until you remove it. Both open without a
  network, at the page you left.

## Which papers

Setting a paper as pages changes its form, so only papers whose licence allows
changes and any use are opened: CC BY, CC BY-SA, CC0 and the public domain.
When this was written that was 5.5 million of the 8.5 million papers the
archive calls open. Papers under NC or ND licences are not offered by the
search, and one that is reached from a reference shows its licence and is not
opened. The licence is read again from the paper itself when it comes, and is
printed under its title with its authors.

A figure that says it belongs to somebody else, or that it was printed by
permission, is not shown. Its caption is, with a note.

Preprints are not included.

## Limits

- Papers published since about 2026 often have their figures in the WebP
  format, which this reader cannot draw. The caption says so.
- A formula is set as mathematics when the paper gives it in LaTeX. One given
  only in MathML is shown as a line of text.
- The first 64 pictures of a paper are shown.
- Supplementary files, video and peer review reports are left out.
- The archive has only a scan of many papers from before about 2000. The app
  shows what there is as text and says when it is only the abstract.
- A paper of more than 4 MB of markup is cut, and says so where it stops.
- Europe PMC can take twenty seconds to answer a search.
- What you search for is sent to Europe PMC. Nothing else is.

## How it was checked

The rules were worked out in `tools/jats.py` on 17 papers from 2001 to 2026,
from as many journals. For each, every paragraph, heading, label and table cell of
the paper was looked for in the page. What is missing is left out on purpose:
links to supplementary files, and brackets round reference numbers. The tests
make the same check on two whole papers.

## Sources

- [Europe PMC](https://europepmc.org/RestfulWebService), for the search and
  the abstracts, and for the text of a paper that the next one does not have.
- The [PMC Open Access dataset](https://pmc.ncbi.nlm.nih.gov/tools/openftlist/),
  for the text and the figures.

Neither needs a key. This app is unofficial and is not affiliated with either.

Nothing is bundled with the app. The fixtures, used only for tests, have two
whole papers and ten search results:

- *The Evolution of Self-Fertile Hermaphroditism: The Fog Is Clearing*, PLoS
  Biology 3(1): e30, 2004, with its figure.
  [doi:10.1371/journal.pbio.0030030](https://doi.org/10.1371/journal.pbio.0030030).
  CC BY 4.0. Set as HTML by `tools/shelf.py`, otherwise unchanged.
- Dang VS, Truong BV, Nguyen TPT, Hoang NS. *Tacca khanhhoaensis (Taccaceae),
  a new species from southern Vietnam*, PhytoKeys 114: 115, 2018.
  [doi:10.3897/phytokeys.114.29367](https://doi.org/10.3897/phytokeys.114.29367).
  CC0.
- `fixtures/replies/search.json`: titles, authors and abstracts of ten papers
  under CC BY or CC0, each with its DOI or archive number.
