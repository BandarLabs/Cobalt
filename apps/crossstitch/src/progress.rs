//! Which stitches are sewn, and where to sew next.

use crate::chart::Chart;

/// How many marks can be taken back.
const MOST_UNDO: usize = 40;
const FORMAT: u8 = 1;
const HEADER: usize = 14;

/// Where the owner is in a chart, kept with what they have sewn.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Place {
    /// Which of the chart's screens was open.
    pub view: u8,
    /// The block of ten, across and down.
    pub block: (u16, u16),
    /// The thread being sewn, counted from 1, or 0 for all of them.
    pub chosen: u8,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    /// One bit a square.
    bits: Vec<u8>,
    count: usize,
    undo: Vec<Vec<u32>>,
}

impl Progress {
    pub fn new(chart: &Chart) -> Self {
        Self {
            bits: vec![0; chart.squares.len().div_ceil(8)],
            count: 0,
            undo: Vec::new(),
        }
    }

    pub fn is_done(&self, place: usize) -> bool {
        self.bits
            .get(place / 8)
            .is_some_and(|bits| bits & (1 << (place % 8)) != 0)
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn set(&mut self, place: usize, done: bool) -> bool {
        let Some(bits) = self.bits.get_mut(place / 8) else {
            return false;
        };
        let bit = 1 << (place % 8);
        if (*bits & bit != 0) == done {
            return false;
        }
        *bits ^= bit;
        if done {
            self.count += 1;
        } else {
            self.count -= 1;
        }
        true
    }

    /// Marks these squares, or unmarks them when every one is marked
    /// already, as one thing that Undo takes back. Returns whether anything
    /// changed.
    pub fn toggle(&mut self, places: &[usize]) -> bool {
        if places.is_empty() {
            return false;
        }
        let done = !places.iter().all(|place| self.is_done(*place));
        let mut changed = Vec::new();
        for place in places {
            if self.set(*place, done) {
                changed.extend(u32::try_from(*place));
            }
        }
        if changed.is_empty() {
            return false;
        }
        if self.undo.len() == MOST_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(changed);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Takes back the last change and says where it was.
    pub fn undo(&mut self) -> Option<usize> {
        let changed = self.undo.pop()?;
        let mut first = None;
        for place in changed {
            let place = usize::try_from(place).ok()?;
            self.set(place, !self.is_done(place));
            first = first.or(Some(place));
        }
        first
    }

    pub fn encode(&self, chart: &Chart, place: Place) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.bits.len());
        out.extend_from_slice(b"done");
        out.extend_from_slice(&[FORMAT, place.view]);
        for number in [chart.width, chart.height, place.block.0, place.block.1] {
            out.extend_from_slice(&number.to_le_bytes());
        }
        out.push(place.chosen);
        out.extend_from_slice(&self.bits);
        out
    }

    /// Reads back what was sewn. `None` for damage, or for another chart's.
    pub fn decode(bytes: &[u8], chart: &Chart) -> Option<(Self, Place)> {
        // One more than the numbers above, for the thread at the end.
        let head = bytes.get(..=HEADER)?;
        let number = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
        if !head.starts_with(b"done")
            || head[4] != FORMAT
            || (number(6), number(8)) != (chart.width, chart.height)
        {
            return None;
        }
        let mut progress = Self::new(chart);
        let bits = &bytes[HEADER + 1..];
        if bits.len() != progress.bits.len() {
            return None;
        }
        progress.bits.copy_from_slice(bits);
        // A square of bare cloth cannot be sewn, and would be counted.
        for (place, square) in chart.squares.iter().enumerate() {
            if *square == 0 && progress.is_done(place) {
                progress.bits[place / 8] &= !(1 << (place % 8));
            }
        }
        progress.count = (0..chart.squares.len())
            .filter(|place| progress.is_done(*place))
            .count();
        let blocks = chart.blocks();
        Some((
            progress,
            Place {
                view: head[5],
                block: (
                    number(10).min(blocks.0.saturating_sub(1)),
                    number(12).min(blocks.1.saturating_sub(1)),
                ),
                chosen: if usize::from(head[14]) <= chart.threads.len() {
                    head[14]
                } else {
                    0
                },
            },
        ))
    }
}

/// The squares of a block that hold a stitch, of one thread or of any.
pub fn in_block(chart: &Chart, block: (u16, u16), thread: Option<u8>) -> Vec<usize> {
    let mut places = Vec::new();
    for row in block.1 * 10..(block.1 * 10 + 10).min(chart.height) {
        for column in block.0 * 10..(block.0 * 10 + 10).min(chart.width) {
            let place = chart.place(column, row);
            let square = chart.squares[place];
            if square != 0 && thread.is_none_or(|thread| thread == square) {
                places.push(place);
            }
        }
    }
    places
}

/// The next block with something left to sew, reading the chart like a page
/// from the block after `from` and round to `from` itself.
///
/// Reading order and not the nearest: asked for the nearest twice, it would
/// go back to the block just left, and a thread's last few stitches in the
/// far corner would never be offered.
pub fn next_block(
    chart: &Chart,
    progress: &Progress,
    from: (u16, u16),
    thread: Option<u8>,
) -> Option<(u16, u16)> {
    let (across, down) = chart.blocks();
    let total = u32::from(across) * u32::from(down);
    let start = u32::from(from.1) * u32::from(across) + u32::from(from.0);
    (1..=total)
        .map(|step| (start + step) % total)
        .filter_map(|at| {
            Some((
                u16::try_from(at % u32::from(across)).ok()?,
                u16::try_from(at / u32::from(across)).ok()?,
            ))
        })
        .find(|block| {
            in_block(chart, *block, thread)
                .into_iter()
                .any(|place| !progress.is_done(place))
        })
}

/// For each thread, the squares it has and how many of those are sewn.
pub fn by_thread(chart: &Chart, progress: &Progress) -> Vec<(usize, usize)> {
    let mut counts = vec![(0, 0); chart.threads.len()];
    for (place, square) in chart.squares.iter().enumerate() {
        if *square != 0 {
            let count = &mut counts[usize::from(*square) - 1];
            count.0 += 1;
            count.1 += usize::from(progress.is_done(place));
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::tests::sample;

    const PLACE: Place = Place {
        view: 2,
        block: (2, 1),
        chosen: 1,
    };

    #[test]
    fn what_was_sewn_and_where_the_owner_was_come_back() {
        let chart = sample();
        let mut progress = Progress::new(&chart);
        assert!(progress.toggle(&[0, 24]));
        let (read, place) = Progress::decode(&progress.encode(&chart, PLACE), &chart)
            .expect("the progress just written");
        assert_eq!(place, PLACE);
        assert_eq!(read.count(), 2);
        assert!(read.is_done(0) && read.is_done(24) && !read.is_done(1));
    }

    #[test]
    fn progress_that_is_damaged_or_for_another_chart_is_refused() {
        let chart = sample();
        let bytes = Progress::new(&chart).encode(&chart, PLACE);
        for end in 0..bytes.len() {
            assert_eq!(Progress::decode(&bytes[..end], &chart), None);
        }
        let mut other = sample();
        other.width = 12;
        other.height = 23;
        assert_eq!(Progress::decode(&bytes, &other), None);
        // A place outside the chart is brought back inside it.
        let far = Place {
            view: 1,
            block: (90, 90),
            chosen: 90,
        };
        let bytes = Progress::new(&chart).encode(&chart, far);
        let (_, place) = Progress::decode(&bytes, &chart).expect("progress");
        assert_eq!((place.block, place.chosen), ((2, 1), 0));
    }

    #[test]
    fn marking_a_group_marks_what_is_left_and_marking_it_again_clears_it() {
        let chart = sample();
        let mut progress = Progress::new(&chart);
        progress.toggle(&[0]);
        assert!(progress.toggle(&[0, 24]));
        assert_eq!(progress.count(), 2);
        assert!(progress.toggle(&[0, 24]));
        assert_eq!(progress.count(), 0);
        // Each is taken back in turn, and only what it changed.
        assert_eq!(progress.undo(), Some(0));
        assert_eq!(progress.count(), 2);
        assert_eq!(progress.undo(), Some(24));
        assert!(progress.is_done(0) && !progress.is_done(24));
        assert_eq!(progress.undo(), Some(0));
        assert_eq!(progress.undo(), None);
    }

    #[test]
    fn the_next_block_goes_round_the_chart_and_stops_when_all_is_sewn() {
        let chart = sample();
        let mut progress = Progress::new(&chart);
        // Thread 1 is in the first block and the last.
        assert_eq!(next_block(&chart, &progress, (0, 0), Some(1)), Some((2, 1)));
        assert_eq!(next_block(&chart, &progress, (2, 1), Some(1)), Some((0, 0)));
        progress.set(0, true);
        assert_eq!(next_block(&chart, &progress, (2, 1), Some(1)), Some((2, 1)));
        progress.set(23 * 12 - 1, true);
        assert_eq!(next_block(&chart, &progress, (0, 0), Some(1)), None);
        assert_eq!(next_block(&chart, &progress, (2, 1), None), Some((0, 0)));
        assert_eq!(by_thread(&chart, &progress), [(2, 2), (1, 0)]);
    }
}
