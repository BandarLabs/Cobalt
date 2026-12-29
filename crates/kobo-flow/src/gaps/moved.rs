//! Gaps in a box whose rows went on to other columns. It was laid out as if
//! there were none, so its gaps have to go along with the rows beside them.

use super::Gap;

/// This much is not told from nothing.
const NEAR: f32 = 0.01;

/// From where to where a row was, down the box, and where it is now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub was: [f32; 2],
    pub is: [f32; 2],
}

/// Moves gaps with the rows, which come one after the other down the box.
/// `block` is the side of the page these are counted along. Where they begin at
/// the far side of the box, `back` says how large that was and is.
pub(crate) fn follow(gaps: &mut [Gap], rows: &[Row], block: usize, back: Option<[f32; 2]>) {
    let is_still = back.is_none_or(|[was, is]| was == is);
    if rows.is_empty() || (is_still && rows.iter().all(|r| r.was == r.is)) {
        return;
    }
    let begins = |y: f32| {
        let i = rows.partition_point(|r| r.was[0] <= y + NEAR);
        let r = rows[i.saturating_sub(1)];
        r.is[0] + y - r.was[0]
    };
    let ends = |y: f32| {
        let i = rows.partition_point(|r| r.was[1] < y - NEAR);
        let r = rows[i.min(rows.len() - 1)];
        r.is[1] + y - r.was[1]
    };
    let down = |y: f32| back.map_or(y, |[was, _]| was - y);
    let place = |y: f32| back.map_or(y, |[_, is]| is - y);
    for g in gaps {
        if g.axis == block {
            // It stays right before the row after it. So it is at the end of a
            // column if that row begins the next one, and is not seen then.
            let half = g.wide / 2.0;
            g.middle = place(begins(down(g.middle) + half) - half);
            continue;
        }
        for p in &mut g.parts {
            let [from, to] = [down(p.from), down(p.to)];
            (p.from, p.to) = match from <= to {
                true => (place(begins(from)), place(ends(to))),
                false => (place(ends(from)), place(begins(to))),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Part;
    use super::*;

    fn gaps(axis: usize, middle: f32, parts: &[[f32; 2]]) -> Gap {
        let part = |&[from, to]: &[f32; 2]| Part {
            from,
            to,
            ..Part::default()
        };
        Gap {
            axis,
            middle,
            wide: 10.0,
            parts: parts.iter().map(part).collect(),
            ..Gap::default()
        }
    }
    /// Two rows of 40, the second of which went 20 further down and got longer.
    const ROWS: [Row; 2] = [
        Row {
            was: [0.0, 40.0],
            is: [0.0, 40.0],
        },
        Row {
            was: [50.0, 90.0],
            is: [70.0, 120.0],
        },
    ];
    fn places(g: &Gap) -> Vec<[f32; 2]> {
        g.parts.iter().map(|p| [p.from, p.to]).collect()
    }

    #[test]
    fn gaps_go_along_with_the_rows_beside_them() {
        let mut all = [
            gaps(1, 45.0, &[[0.0, 30.0]]),
            gaps(0, 45.0, &[[0.0, 40.0], [50.0, 90.0]]),
        ];
        follow(&mut all, &ROWS, 1, None);
        assert_eq!(all[0].middle, 65.0);
        assert_eq!(places(&all[0]), [[0.0, 30.0]]);
        assert_eq!(all[1].middle, 45.0);
        assert_eq!(places(&all[1]), [[0.0, 40.0], [70.0, 120.0]]);
    }
    #[test]
    fn gaps_are_counted_from_the_far_side_where_rows_begin_there() {
        let mut all = [
            gaps(0, 45.0, &[[0.0, 30.0]]),
            gaps(1, 45.0, &[[90.0, 50.0], [40.0, 0.0]]),
        ];
        follow(&mut all, &ROWS, 0, Some([90.0, 120.0]));
        assert_eq!(all[0].middle, 55.0);
        assert_eq!(places(&all[1]), [[120.0, 80.0], [50.0, 0.0]]);
    }
}
