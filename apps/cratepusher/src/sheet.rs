//! The page of small boards that every list of puzzles is.
//!
//! Each board stands over its number and a fact or two about it, and the same two
//! marks say the same two things in every puzzle: a tick for solved and a dot
//! for begun. The board puzzles share this file word for word.
#![allow(dead_code)]
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::lettering::{Face, Lettering, Stand};
use kobo_sdk::{action_id, DisplayMetrics, PictureLink};

/// The words under a number: quieter than it, and still dark enough to read.
const QUIET: u8 = 68;

fn px(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(0)
}

/// How a page of small boards is divided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetPlan {
    width: i32,
    columns: i32,
    rows: i32,
    pitch: (i32, i32),
    side: i32,
    /// How tall the figures of a number and the capitals of a fact are.
    caps: (i32, i32),
    /// How many facts there are under a number.
    facts: i32,
}

/// From the foot of a board to the foot of the last fact under it.
const fn words(caps: (i32, i32), facts: i32) -> i32 {
    caps.0 * 7 / 4 + caps.1 * 9 / 5 * facts
}

impl SheetPlan {
    /// As many boards as fit `room`, each at least `least` tenths of a
    /// millimetre wide with its number and `facts` lines under it.
    pub fn within(room: (i32, i32), metrics: &DisplayMetrics, least: i32, facts: i32) -> Self {
        let caps = (
            metrics.scaled_type_tenth_mm(20),
            metrics.scaled_type_tenth_mm(16),
        );
        // The words set a floor of their own: at the larger sizes of text a
        // fact is wider than the board it stands under.
        let least = metrics.tenth_mm(least).max(caps.1 * 8);
        let columns = (room.0 / least.max(1)).clamp(2, 6);
        // An eighth of each step is the gap to the next, and there is none
        // after the last, so the page keeps the same margin on both sides.
        let across = room.0 * 8 / (columns * 8 - 1);
        let side = across * 7 / 8;
        // Under a row there is as much white again as holds its words.
        let least_down = side * 9 / 10 + words(caps, facts) + caps.0;
        let rows = (room.1 / least_down).max(1);
        let down = (room.1 / rows).min(least_down * 5 / 4);
        Self {
            width: room.0,
            columns,
            rows,
            pitch: (across, down),
            side: side.min(down - words(caps, facts) - caps.0).max(1),
            caps,
            facts,
        }
    }

    pub fn page_length(self) -> usize {
        usize::try_from(self.columns * self.rows)
            .unwrap_or(1)
            .max(1)
    }

    pub const fn size(self) -> (i32, i32) {
        (self.width, self.rows * self.pitch.1)
    }

    fn slot(self, place: usize) -> Area {
        let (column, row) = (px(place) % self.columns, px(place) / self.columns);
        Area::new(
            column * self.pitch.0,
            row * self.pitch.1,
            self.pitch.0 * 7 / 8,
            self.pitch.1,
        )
    }

    /// The square a small board is drawn in.
    pub fn board(self, place: usize) -> Area {
        let slot = self.slot(place);
        Area::new(
            slot.x + (slot.width - self.side) / 2,
            slot.y,
            self.side,
            self.side,
        )
    }

    /// A tap area over each of `count` boards and its words, named by `name`.
    pub fn links(self, count: usize, name: impl Fn(usize) -> String) -> Vec<PictureLink> {
        let side = |value: i32| u32::try_from(value).unwrap_or(0);
        (0..count.min(self.page_length()))
            .map(|place| {
                let slot = self.slot(place);
                PictureLink {
                    action: action_id(&name(place)),
                    x: side(slot.x),
                    y: side(slot.y),
                    width: side(slot.width),
                    height: side(slot.height),
                }
            })
            .collect()
    }

    /// The same page with its facts set small enough that the longest of them
    /// keeps clear of its neighbours. All of them go down together, so that
    /// one long name does not leave the page in two sizes.
    pub fn fitted<'a>(
        mut self,
        letters: &mut Lettering,
        entries: &(impl Iterator<Item = &'a Entry> + Clone),
    ) -> Self {
        let room = self.pitch.0 * 95 / 100;
        while self.caps.1 > 8 {
            let widest = entries
                .clone()
                .flat_map(|entry| &entry.facts)
                .map(|fact| letters.width(Face::Plain, self.caps.1, fact))
                .max();
            if widest.unwrap_or(0) <= room {
                break;
            }
            self.caps.1 -= 1;
        }
        self
    }

    /// Sets the words under one board.
    pub fn label(self, canvas: &mut Canvas, letters: &mut Lettering, place: usize, entry: &Entry) {
        let slot = self.slot(place);
        let middle = slot.x + slot.width / 2;
        let (cap, small) = self.caps;
        let baseline = slot.y + self.side + cap * 3 / 4 + cap;
        let number = &entry.title;
        let width = letters.width(Face::Bold, cap, number);
        let mark = match entry.progress {
            Progress::Untouched => 0,
            Progress::Started => cap,
            Progress::Solved => cap * 3 / 2,
        };
        let left = middle - (width + mark) / 2;
        let tone = if entry.current {
            // The one on the board is reversed out of a bar of ink, which is
            // seen from across the page and adds nothing to the rest.
            let edge = cap * 2 / 5;
            canvas.rounded(
                Area::new(
                    left - edge * 3 / 2,
                    baseline - cap - edge,
                    width + mark + edge * 3,
                    cap + edge * 2,
                ),
                cap / 2,
                INK,
            );
            PAPER
        } else {
            INK
        };
        let at = (left, baseline, Stand::Left);
        letters.set(canvas, (Face::Bold, cap), number, at, tone);
        let after = left + width;
        match entry.progress {
            Progress::Untouched => {}
            Progress::Started => canvas.disc(
                ((after + cap * 7 / 10) * FINE, (baseline - cap / 2) * FINE),
                cap * FINE / 5,
                tone,
            ),
            Progress::Solved => canvas.tick(after + cap / 2, baseline - cap, cap, tone),
        }
        let mut foot = baseline;
        for fact in &entry.facts {
            foot += small * 9 / 5;
            let at = (middle, foot, Stand::Middle);
            letters.set(canvas, (Face::Plain, small), fact, at, QUIET);
        }
    }
}

/// How far one puzzle in the list has got.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Untouched,
    Started,
    Solved,
}

/// The words under one board.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub title: String,
    pub facts: Vec<String>,
    pub progress: Progress,
    /// The one being played.
    pub current: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::CLARA_BW_METRICS;

    #[test]
    fn small_boards_stay_on_the_page_and_no_two_tap_areas_meet() {
        for room in [(978, 1000), (692, 640), (978, 300)] {
            let plan = SheetPlan::within(room, &CLARA_BW_METRICS, 150, 2);
            assert!(plan.size().0 <= room.0 && plan.size().1 <= room.1.max(plan.pitch.1));
            let links = plan.links(200, |place| format!("puzzle-{place}"));
            assert_eq!(links.len(), plan.page_length());
            let (width, height) = plan.size();
            let whole = (
                u32::try_from(width).unwrap(),
                u32::try_from(height).unwrap(),
            );
            for (index, link) in links.iter().enumerate() {
                assert!(link.fits(whole), "{room:?}");
                for other in &links[index + 1..] {
                    assert!(
                        link.x + link.width <= other.x
                            || link.y + link.height <= other.y
                            || other.x + other.width <= link.x
                    );
                }
            }
        }
    }

    #[test]
    fn a_long_fact_brings_every_fact_down_until_it_fits() {
        let plan = SheetPlan::within((978, 1000), &CLARA_BW_METRICS, 150, 1);
        let entry = |fact: &str| Entry {
            title: "1".into(),
            facts: vec![fact.into()],
            progress: Progress::Untouched,
            current: false,
        };
        let mut letters = Lettering::default();
        let short = [entry("5 pushes")];
        assert_eq!(plan.fitted(&mut letters, &short.iter()), plan);
        let long = [entry("5 pushes"), entry("A name of some length 64")];
        let fitted = plan.fitted(&mut letters, &long.iter());
        let width = letters.width(Face::Plain, fitted.caps.1, &long[1].facts[0]);
        assert!(width <= plan.pitch.0, "{width}");
        assert_eq!(fitted.board(3), plan.board(3), "the boards stay put");
    }

    #[test]
    fn solved_begun_and_current_puzzles_are_told_apart_by_their_labels() {
        let plan = SheetPlan::within((978, 1000), &CLARA_BW_METRICS, 150, 1);
        let drawn = |progress, current| {
            let (width, height) = plan.size();
            let mut canvas = Canvas::new(width, height);
            let entry = Entry {
                title: "12".into(),
                facts: vec!["7 moves".into()],
                progress,
                current,
            };
            plan.label(&mut canvas, &mut Lettering::default(), 3, &entry);
            canvas.into_picture().2
        };
        let looks = [
            drawn(Progress::Untouched, false),
            drawn(Progress::Started, false),
            drawn(Progress::Solved, false),
            drawn(Progress::Solved, true),
        ];
        for (index, look) in looks.iter().enumerate() {
            assert!(looks[index + 1..].iter().all(|other| other != look));
        }
    }
}
