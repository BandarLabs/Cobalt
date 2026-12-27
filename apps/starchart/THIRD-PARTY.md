# Star Chart third-party notices

| Material | In | Terms | Source |
| --- | --- | --- | --- |
| HYG Database 4.1, David Nash (astronexus) | `data/stars.bin`, `data/star-names.tsv` | CC BY-SA 4.0 | https://codeberg.org/astronexus/hyg |
| OpenNGC, Mattia Verga and contributors | `data/objects.tsv` | CC BY-SA 4.0 | https://github.com/mattiaverga/OpenNGC |
| d3-celestial constellation figures, names and label positions, Olaf Frohn | `data/constellations.tsv` | BSD 3-Clause, `licenses/D3-CELESTIAL-BSD-3-CLAUSE.txt` | https://github.com/ofrohn/d3-celestial |
| Deep Star Maps 2020, NASA/Goddard Space Flight Center Scientific Visualization Studio. Gaia DR2: ESA/Gaia/DPAC | `data/milky-way.bin` | NASA media, credit asked for | https://svs.gsfc.nasa.gov/4851 |
| Natural Earth populated places | `data/places.tsv` | Public domain | https://www.naturalearthdata.com |

Changes made:

- HYG: only stars of magnitude 6.5 and brighter, with positions rounded to
  0.006 of a degree and brightness to 0.04 of a magnitude. Names kept as given.
- OpenNGC: 36 objects chosen by hand, positions as given.
- d3-celestial: figures joined to HYG's stars instead of to coordinates, the
  Serpent's two pieces kept apart, and some English meanings replaced by the
  ones the International Astronomical Union prints. Its Milky Way outline is
  not used.
- Deep Star Maps: reduced to one grey value for each degree and smoothed.
- Natural Earth: towns only, with positions rounded to a hundredth of a degree.

`data/stars.bin`, `data/star-names.tsv` and `data/objects.tsv` are adapted
from works under CC BY-SA 4.0 and are offered under the same licence:
https://creativecommons.org/licenses/by-sa/4.0/

The orbital elements are those the Jet Propulsion Laboratory publishes for
1800 to 2050 (E. M. Standish), and the Moon's terms are from Jean Meeus,
*Astronomical Algorithms*. The figures in `fixtures/` come from the United
States Naval Observatory's Astronomical Applications API and from the Jet
Propulsion Laboratory's Horizons system.
