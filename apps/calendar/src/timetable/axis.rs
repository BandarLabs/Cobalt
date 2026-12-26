//! Where the times of a week fall on the height of a page.
//!
//! Drawn to scale, a ten minute registration is too thin for a word and the
//! hours when nothing is on take half the page. So the day is cut at every
//! start and end. Each piece is as tall as it is long, but never too small for
//! the words in it, and an empty piece is only wide enough to be seen.

/// The most minutes a piece counts for. An eight hour shift beside an hour's
/// handover does not need eight times the paper.
const LONGEST: u16 = 180;
/// What an empty stretch of the day counts for at most.
const EMPTY: u16 = 12;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Axis {
    /// The times something starts or ends, in order.
    marks: Vec<u16>,
    /// How far down the page each of them is.
    tops: Vec<i32>,
}

impl Axis {
    /// Lays out spans of time on a page `height` tall, with room in each for
    /// something `least` tall if the page allows it.
    pub fn new(spans: &[(u16, u16)], height: i32, least: i32) -> Self {
        let mut marks: Vec<u16> = spans.iter().flat_map(|(from, to)| [*from, *to]).collect();
        marks.sort_unstable();
        marks.dedup();
        let mut needs = Vec::new();
        for piece in marks.windows(2) {
            let (from, to) = (piece[0], piece[1]);
            let covering = spans.iter().filter(|span| span.0 <= from && span.1 >= to);
            // Something that lasts over several pieces needs its room only
            // once, so each piece has to give a part of it.
            let fewest = covering
                .map(|span| {
                    let inside = marks
                        .iter()
                        .filter(|mark| span.0 <= **mark && **mark < span.1);
                    whole(inside.count()).max(1)
                })
                .min();
            needs.push(match fewest {
                Some(pieces) => (least / pieces, i64::from((to - from).min(LONGEST))),
                None => (least / 4, i64::from((to - from).min(EMPTY))),
            });
        }
        let mut tops = vec![0];
        let mut top = 0;
        for height in heights(&needs, height.max(0)) {
            top += height;
            tops.push(top);
        }
        tops.truncate(marks.len());
        Self { marks, tops }
    }

    /// How far down a time is that something starts or ends at.
    pub fn at(&self, minute: u16) -> i32 {
        let before = self.marks.partition_point(|mark| *mark < minute);
        self.tops
            .get(before)
            .or(self.tops.last())
            .copied()
            .unwrap_or(0)
    }

    pub fn bottom(&self) -> i32 {
        self.tops.last().copied().unwrap_or(0)
    }

    /// Cuts the page into strips no taller than `most`, at a time something
    /// starts or ends where there is one, so that no words are cut through.
    pub fn cuts(&self, most: i32) -> Vec<(i32, i32)> {
        let most = most.max(1);
        let mut strips = Vec::new();
        let mut from = 0;
        while self.bottom() - from > most {
            let to = self
                .tops
                .iter()
                .copied()
                .filter(|top| from + most / 3 < *top && *top <= from + most)
                .max()
                .unwrap_or(from + most);
            strips.push((from, to));
            from = to;
        }
        if self.bottom() > from {
            strips.push((from, self.bottom()));
        }
        strips
    }
}

fn whole(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// Shares a height out by weight, giving each piece at least what it needs.
/// `needs` holds the least height and the weight of each piece.
fn heights(needs: &[(i32, i64)], total: i32) -> Vec<i32> {
    let total = i64::from(total);
    let needed: i64 = needs.iter().map(|(least, _)| i64::from(*least)).sum();
    if needed >= total {
        // There is not enough for all, so all go short alike.
        return spread(
            needs.iter().map(|(least, _)| i64::from(*least)),
            needed,
            total,
        );
    }
    let mut fixed = vec![false; needs.len()];
    loop {
        let (mut left, mut weight) = (total, 0);
        for ((least, own), fixed) in needs.iter().zip(&fixed) {
            if *fixed {
                left -= i64::from(*least);
            } else {
                weight += *own;
            }
        }
        // A piece whose share is less than it needs is given what it needs,
        // which leaves less for the rest and may make another one short.
        let mut settled = true;
        for ((least, own), fixed) in needs.iter().zip(&mut fixed) {
            if !*fixed && own * left < i64::from(*least) * weight {
                *fixed = true;
                settled = false;
            }
        }
        if settled {
            let mut shares = spread(
                needs
                    .iter()
                    .zip(&fixed)
                    .map(|((_, own), fixed)| if *fixed { 0 } else { *own }),
                weight,
                left,
            );
            for ((share, (least, _)), fixed) in shares.iter_mut().zip(needs).zip(&fixed) {
                if *fixed {
                    *share = *least;
                }
            }
            return shares;
        }
    }
}

/// Splits `total` in proportion, to the last pixel.
fn spread(weights: impl Iterator<Item = i64>, all: i64, total: i64) -> Vec<i32> {
    let (mut so_far, mut given) = (0, 0);
    weights
        .map(|weight| {
            so_far += weight;
            let until = if all > 0 { total * so_far / all } else { 0 };
            let share = until - given;
            given = until;
            i32::try_from(share).unwrap_or(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHOOL: [(u16, u16); 6] = [
        (520, 530),
        (530, 590),
        (590, 650),
        (670, 730),
        (730, 790),
        (850, 910),
    ];

    #[test]
    fn equal_lessons_get_equal_room_and_breaks_little() {
        let axis = Axis::new(&SCHOOL, 1000, 60);
        assert_eq!(axis.bottom(), 1000);
        let tall = |from, to| axis.at(to) - axis.at(from);
        assert!((tall(530, 590) - tall(850, 910)).abs() <= 1);
        assert_eq!(tall(520, 530), 60);
        assert!(tall(790, 850) < tall(530, 590) / 3);
        assert!(tall(790, 850) >= 15);
    }

    #[test]
    fn something_across_two_lessons_covers_both() {
        let axis = Axis::new(&[(540, 600), (600, 660), (540, 660)], 400, 50);
        assert_eq!((axis.at(540), axis.at(600), axis.at(660)), (0, 200, 400));
    }

    #[test]
    fn a_page_too_small_for_everything_is_still_filled_and_in_order() {
        let axis = Axis::new(&SCHOOL, 100, 60);
        assert_eq!(axis.bottom(), 100);
        assert!(axis.tops.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(Axis::new(&[], 100, 60).cuts(50).is_empty());
    }

    #[test]
    fn strips_are_cut_between_lessons_and_cover_the_page() {
        let axis = Axis::new(&SCHOOL, 1000, 60);
        let cuts = axis.cuts(400);
        assert_eq!(cuts.first().map(|cut| cut.0), Some(0));
        assert_eq!(cuts.last().map(|cut| cut.1), Some(1000));
        assert!(cuts.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(cuts.iter().all(|cut| cut.1 - cut.0 <= 400));
        assert!(cuts[1..].iter().all(|cut| axis.tops.contains(&cut.0)));
        // One long shift has no time inside it to cut at.
        let shift = Axis::new(&[(540, 1020)], 1000, 60);
        assert_eq!(shift.cuts(400), [(0, 400), (400, 800), (800, 1000)]);
    }
}
