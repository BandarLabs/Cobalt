# Where the pictures come from

Wood engravings drawn by John Tenniel and cut by the Dalziel brothers, for
*Alice's Adventures in Wonderland* (1865) and *Through the Looking-Glass*
(1871). Tenniel died in 1914 and the engravings are in the public domain. Each
scan is on Wikimedia Commons, marked as public domain, under the name below.

| Picture | Scan |
| --- | --- |
| `tea.png` | De Alice's Abenteuer im Wunderland Carroll pic 25.jpg |
| `country.png` | Curious country.jpg |
| `armchair.png` | Alice and kitten.jpg |
| `turtle.png` | De Alice's Abenteuer im Wunderland Carroll pic 34.jpg |
| `humpty.png` | Humpty Dumpty Tenniel.png |
| `chessmen.png` | Chessmen.jpg |
| `train.png` | Through the Looking Glass Gentleman dressed in paper.png |
| `rabbit.png` | De Alice's Abenteuer im Wunderland Carroll pic 02.jpg |
| `footmen.png` | De Alice's Abenteuer im Wunderland Carroll pic 20.jpg |

## Making them again

`masters.py` straightens a scan and reduces it to ink and paper. `tint.py`
holds the outlines of the flat colours that go under the ink on a colour
reader, drawn by hand for Cobalt. `pack.py OUTDIR NAME` writes one finished
picture. They need numpy, scipy and pillow, and expect the scans in `full/`.

## Figures

`figures/` holds one small mask for each figure that stands on a flat ground
in the welcome. `figures.py` makes them from the pictures above and the loose
outlines in it, drawn by hand for Cobalt.
