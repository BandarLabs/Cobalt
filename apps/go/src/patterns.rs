//! Shapes of nine points worth playing in the middle of.
//!
//! These are the well-known shapes a random game is made to look for around
//! the last stone: closing in, cutting, and stopping a cut or a crawl along
//! the edge. They say nothing about the rest of the board, but games that
//! follow them end much more as real ones do.

use std::sync::OnceLock;

/// The eight points round the middle, row by row, with a dot in the middle.
///
/// `X` and `O` are the two colours, either way round. `.` is empty, `#` the
/// edge, `x` anything but X, `o` anything but O, and `?` anything at all.
/// `x` and `o` stand for points on the board.
const SHAPES: [&str; 13] = [
    // Closing in on a stone from both sides.
    "XOX ... ???",
    // Closing in without cutting.
    "XO. ... ?.?",
    // The same at a turn.
    "XO? X.. x.?",
    // Reaching round an unsupported stone.
    ".O. X.. ...",
    // Cutting between two stones that nothing holds together.
    "XO? O.o ?o?",
    "XO? O.X ???",
    // Cutting straight through.
    "?X? O.O ooo",
    // Cutting a stone off from one further along.
    "OX? o.O ???",
    // At the edge: following a stone along it,
    "X.? O.? ###",
    // stopping a cut there,
    "OX? X.O ###",
    // stopping a join,
    "?X? x.O ###",
    // going down to it,
    "?XO x.x ###",
    // and cutting on it.
    "?OX X.O ###",
];

/// What each point can hold: nothing, the two colours, and off the board.
fn options(mark: char, swapped: bool) -> &'static [u8] {
    match (mark, swapped) {
        ('.', _) => &[0],
        ('X', false) | ('O', true) => &[1],
        ('O', false) | ('X', true) => &[2],
        ('x', false) | ('o', true) => &[0, 2],
        ('o', false) | ('x', true) => &[0, 1],
        ('#', _) => &[3],
        _ => &[0, 1, 2, 3],
    }
}

/// Where the eight points go when the square is turned over its corner, and
/// when it is seen in a mirror. The points are numbered row by row without
/// the middle one.
const TURNED: [usize; 8] = [0, 3, 5, 1, 6, 2, 4, 7];
const MIRRORED: [usize; 8] = [2, 1, 0, 4, 3, 7, 6, 5];

/// One bit for each way the eight points can look, two bits to a point.
fn table() -> Vec<u64> {
    let mut table = vec![0_u64; 1 << 10];
    for shape in SHAPES {
        let mut marks: Vec<char> = shape.chars().filter(|mark| *mark != ' ').collect();
        marks.remove(4);
        for way in 0..8 {
            let map = if way % 2 == 0 { TURNED } else { MIRRORED };
            marks = map.iter().map(|&from| marks[from]).collect();
            for swapped in [false, true] {
                let mut codes = vec![0_usize];
                for (index, &mark) in marks.iter().enumerate() {
                    codes = codes
                        .into_iter()
                        .flat_map(|code| {
                            options(mark, swapped)
                                .iter()
                                .map(move |&there| code | (usize::from(there) << (2 * index)))
                        })
                        .collect();
                }
                for code in codes {
                    table[code >> 6] |= 1 << (code & 63);
                }
            }
        }
    }
    table
}

/// Whether the eight points round a place, two bits each, make one of the
/// shapes.
pub fn matches(code: usize) -> bool {
    static TABLE: OnceLock<Vec<u64>> = OnceLock::new();
    let table = TABLE.get_or_init(table);
    (table[(code >> 6) & 1023] >> (code & 63)) & 1 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the eight points as they are written, colours for `X` and `O`.
    fn code(shape: &str) -> usize {
        shape
            .chars()
            .filter(|mark| *mark != ' ')
            .enumerate()
            .filter(|(index, _)| *index != 4)
            .map(|(index, mark)| {
                let slot = if index > 4 { index - 1 } else { index };
                usize::from(options(mark, false)[0]) << (2 * slot)
            })
            .sum()
    }

    #[test]
    fn a_shape_is_known_whichever_way_it_is_turned_and_in_both_colours() {
        for same in [
            "XO. X.. ...",
            ".OX ..X ...",
            "... X.. XO.",
            "... ..X .OX",
            "XX. O.. ...",
            "OX. O.. ...",
        ] {
            assert!(matches(code(same)), "{same}");
        }
    }

    #[test]
    fn an_empty_place_and_a_lone_stone_are_no_shape() {
        assert!(!matches(code("... ... ...")));
        assert!(!matches(code("X.. ... ...")));
        assert!(!matches(code("... ... ###")));
    }
}
