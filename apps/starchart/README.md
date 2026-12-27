# Star Chart

The whole sky over any town, at any date and hour from 1900 to 2050, on one
page. White on black, so it can be read outdoors by the reader's front light
at its lowest without undoing eyes that have got used to the dark.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/east.png" alt="The sky, turned to face east"><br>The sky, turned to face east</td>
<td width="50%" valign="top"><img width="300" src="screenshots/tonight.png" alt="What is up tonight"><br>What is up tonight</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/close.png" alt="One constellation, larger"><br>One constellation, larger</td>
<td width="50%" valign="top"><img width="300" src="screenshots/paper.png" alt="The sky in black on white"><br>The sky in black on white</td>
</tr>
</table>

## How to use it

- The first time, type your town, or a latitude and longitude such as
  `51.5, -0.12`.
- The rim of the circle is the horizon and its middle is the point overhead.
  Hold the reader up with the side you are facing at the foot. East and west
  are the other way round from a map of the ground, because you are looking up.
- The arrows under the circle move the hour and the date. Tap the hour or the
  date between them to set them exactly.
- Tap a compass letter to bring that side to the foot. North is easiest from
  **Options**, because a tap at the top edge of the page calls the bar back.
- Tap the sky to see the constellation there close up, with fainter stars, more
  names, Greek letters, and the clusters, nebulae and galaxies an eye can find.
- **Tonight** gives sunset, full dark and sunrise, the Moon, and when each
  planet can be seen in a dark sky.
- **Now** follows the reader's clock again.
- **Options** turns the lines, the names and the Milky Way off one by one,
  prints the chart black on white, and leaves out the stars a town hides.

Touch the top edge of the chart for the bar with the way out.

Planets are a disc in a ring, so none can be taken for a star. The Moon is
drawn at its phase with the bright side towards the Sun.

## What it does not do

- It does not follow where you point the reader. It has no compass.
- It keeps one difference from Greenwich all year. Where summer time changes
  the clock, set it on the **Place** page for the date you are looking at.
- Uranus, Neptune, comets, meteor showers, satellites and eclipses are not
  shown.
- Rise and set times are for a level horizon.
- The screens with words, such as **Place** and **Options**, are drawn by the
  reader in its own light or dark appearance.

## How well it is placed

Positions were compared with the United States Naval Observatory for 24 dates
and places between 1999 and 2049 and with the Jet Propulsion Laboratory's
Horizons for eight of them. Stars agree within 0.05 of a degree, the Sun, the
Moon, Venus and Mars within 0.03, Jupiter within 0.08 and Saturn within 0.16. A
degree is about five pixels in the middle of the whole sky. The Sun and Moon rise and set
within a minute of the Observatory's tables for ten dates and places. The
published figures are in `fixtures/` and the tests repeat the comparison.

## Sources and licences

`THIRD-PARTY.md` lists each source, its licence and what was changed.
`make/build.py` turns the downloads into the files in `data/`, and
`make/fixtures.py` asks the two observatories for the figures in `fixtures/`.
