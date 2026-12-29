# The words of the languages

One file for each language, and one for each way a region writes it. The build
packs them; a file is unpacked when a page first asks for its language. The code
that reads them is in `src/builtins/intl`, mostly `data.rs` and `words.rs`.

The first line is `language|script|regions|parent`. The parent is another file,
which says all that this one leaves out. After it come parts, each begun by a
line with its name. In a part with a fixed count of lines an empty one is as in
the parent.

- `%locale`: a key and its text on each line. The keys, and what holds when one
  is not told, stand in `data.rs`.
- `%lists`: nine lines, for `and`, `or` and units, each long, short and narrow.
  A line tells what stands between two items, before the last of more, and
  between the others, parted by `;`. `=` is as the line before.
- `%relative`: for each of the eight units of time a long, a short and a narrow
  line. First the times with a name, as in `1=tomorrow|-1=yesterday`, then the
  forms for the future and those for the past.
- `%units`: a line for each unit in `units.rs`, with a long, a short and a
  narrow form. A form left out is as the one before.
- `%per`: what one unit of another looks like, first in general.
- `%speeds`: the five pairs of units in `units.rs` with forms of their own.
- `%dates`: eras and the months of other calendars.
- `%names`: a line of regions, one of languages and one of currencies, in the
  order of the lists in `words.rs`, parted by `;`. An empty place is as in the
  parent, or English. A currency may have forms for a count; where its name in a
  list is another, that stands before them with a `=`.

Where the form depends on the count, the forms are parted by `|` and each begins
with a digit: 0 zero, 1 one, 2 two, 3 few, 4 many, 5 other. The last holds for
what is not told. `#` is the number. In lists and between dates and times `_` is
a space; in the words for large numbers it is too, and `~` a space that holds.

`root.txt` belongs to no language. Browsers have no words for some languages and
write their dates in a bare form, with units in English; those have it as their
parent, so that a page looks as its server expects.
