//! Where a reading may stop, and readings of a chosen length planned over a
//! book.
//!
//! [`MapBuilder`] notes, while a book is being cleaned, every place a reading
//! could end: a chapter, a scene, a paragraph with nobody speaking on either
//! side of it. [`Map::plan`] then chooses among them so that every reading
//! comes out near the length asked for and as many as possible end where the
//! author ended something.

use crate::page::{plain, Kind};
use crate::typeset::words;

/// How good a place a joint is to stop at, best first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JointKind {
    /// Before the heading of a chapter or a part.
    Chapter,
    /// At a gap or a row of stars the author left.
    Scene,
    /// Between two paragraphs with no speech on either side.
    Pause,
    /// Between two paragraphs of a conversation.
    Paragraph,
}

impl JointKind {
    const fn mark(self) -> char {
        match self {
            Self::Chapter => 'c',
            Self::Scene => 's',
            Self::Pause => 'u',
            Self::Paragraph => 'p',
        }
    }

    fn from_mark(mark: &str) -> Option<Self> {
        Some(match mark {
            "c" => Self::Chapter,
            "s" => Self::Scene,
            "u" => Self::Pause,
            "p" => Self::Paragraph,
            _ => return None,
        })
    }

    /// What ending here costs, on the scale of a reading that is wholly the
    /// wrong length costing one. The figures were settled by cutting the
    /// twelve novels of Instalments at each length and looking at the ends.
    const fn cost(self) -> f32 {
        match self {
            Self::Chapter => 0.0,
            Self::Scene => 0.04,
            Self::Pause => 0.25,
            Self::Paragraph => 0.6,
        }
    }
}

/// One place in a kept text where a reading may start or end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Joint {
    /// How many bytes of the kept text come before it.
    pub at: u32,
    /// How many words come before it.
    pub words: u32,
    pub kind: JointKind,
    /// The heading that starts here, for a chapter.
    pub name: String,
}

/// The fewest words between two joints that are only paragraphs.
///
/// Under a minute of reading. Closer ones would make the plan slower to work
/// out without making any reading noticeably nearer its length.
const SPACING: u32 = 200;

/// The longest heading kept, in characters. Some run to three lines.
const LONGEST_NAME: usize = 90;

/// The places in a kept text where a reading may start or end.
///
/// The first joint is the start of the text and the last is its end.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Map {
    joints: Vec<Joint>,
}

/// Notes the joints of a text as its blocks go by.
#[derive(Clone, Debug, Default)]
pub struct MapBuilder {
    joints: Vec<Joint>,
    at: u32,
    words: u32,
    /// The block before this one, unless it was a rule.
    last: Option<Last>,
    after_rule: bool,
}

#[derive(Clone, Copy, Debug)]
struct Last {
    kind: Kind,
    spoken: bool,
    /// It ends by introducing what follows, so nothing may come between.
    leads_on: bool,
}

/// Whether a paragraph is somebody speaking.
fn is_spoken(text: &str) -> bool {
    text.chars()
        .take(3)
        .any(|character| character == '\u{201c}')
        || text.starts_with('\u{2018}')
        || text.trim_end_matches('_').ends_with('\u{201d}')
}

impl MapBuilder {
    /// Takes the next block of the text, `length` bytes long as it is kept.
    pub fn push(&mut self, kind: Kind, text: &str, length: usize) {
        if kind == Kind::Rule {
            self.after_rule = true;
        } else {
            if let Some(joint) = self.joint_before(kind, text) {
                self.add(joint, kind, text);
            } else if kind.is_heading() {
                self.name_chapter(kind, text);
            }
            self.after_rule = false;
            self.last = Some(Last {
                kind,
                spoken: is_spoken(text),
                leads_on: text.ends_with([':', '\u{2014}']),
            });
        }
        self.words = self.words.saturating_add(words(text));
        self.at = self
            .at
            .saturating_add(u32::try_from(length).unwrap_or(u32::MAX));
    }

    /// What kind of joint stands before this block, if any does.
    fn joint_before(&self, kind: Kind, text: &str) -> Option<JointKind> {
        let Some(last) = self.last else {
            return Some(JointKind::Chapter);
        };
        if last.kind.is_heading() {
            return None;
        }
        if kind.is_heading() {
            return Some(JointKind::Chapter);
        }
        if self.after_rule || kind == Kind::Scene {
            return Some(JointKind::Scene);
        }
        if kind != Kind::Paragraph || !last.kind.is_prose() {
            return None;
        }
        if last.leads_on || text.starts_with('\u{2014}') {
            return None;
        }
        Some(if last.spoken || is_spoken(text) {
            JointKind::Paragraph
        } else {
            JointKind::Pause
        })
    }

    fn add(&mut self, joint: JointKind, kind: Kind, text: &str) {
        let near = |before: &Joint| self.words.saturating_sub(before.words) < SPACING;
        if matches!(joint, JointKind::Pause | JointKind::Paragraph) {
            if self.joints.last().is_some_and(near) {
                return;
            }
        } else {
            // A chapter or a scene is a better place to stop than the
            // paragraph just before it, and leaves no use for that one.
            while self.joints.len() > 1
                && self.joints.last().is_some_and(|before| {
                    matches!(before.kind, JointKind::Pause | JointKind::Paragraph)
                        && self.words.saturating_sub(before.words) < SPACING
                })
            {
                self.joints.pop();
            }
        }
        self.joints.push(Joint {
            at: self.at,
            words: self.words,
            kind: joint,
            name: String::new(),
        });
        if kind.is_heading() {
            self.name_chapter(kind, text);
        }
    }

    /// Names the last joint after a heading that belongs to it.
    ///
    /// "Book One" and "Chapter I" come together at the start of a book, and
    /// the chapter is the one a reader looks for, so a later division takes
    /// the name over. What the chapter is called is added to its number.
    fn name_chapter(&mut self, kind: Kind, text: &str) {
        let Some(joint) = self.joints.last_mut() else {
            return;
        };
        let text = plain(text);
        if kind == Kind::Division || joint.name.is_empty() {
            joint.name = text;
        } else {
            let stop = if joint.name.ends_with(['.', ':']) {
                ""
            } else {
                "."
            };
            joint.name = format!("{}{stop} {text}", joint.name);
        }
        if let Some((at, _)) = joint.name.char_indices().nth(LONGEST_NAME) {
            joint.name.truncate(at);
            let end = joint.name.rfind(' ').unwrap_or(at);
            joint.name.truncate(end);
            joint.name.push('\u{2026}');
        }
    }

    /// The finished map, with the end of the text as its last joint.
    #[must_use]
    pub fn finish(mut self) -> Map {
        self.joints.push(Joint {
            at: self.at,
            words: self.words,
            kind: JointKind::Chapter,
            name: String::new(),
        });
        Map {
            joints: self.joints,
        }
    }
}

/// The first line of a map as it is written down.
const HEADER: &str = "cobalt-readings 1";

impl Map {
    #[must_use]
    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }

    /// How many bytes the text is.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.joints.last().map_or(0, |joint| joint.at)
    }

    /// How many words the text is.
    #[must_use]
    pub fn words(&self) -> u32 {
        self.joints.last().map_or(0, |joint| joint.words)
    }

    /// The joint at a place in the text, or the nearest one before it.
    ///
    /// A saved place is always a joint. It stops being one only if the book
    /// was fetched again after Project Gutenberg corrected it, and then the
    /// joint before loses the reader nothing they had not read.
    #[must_use]
    pub fn joint_at(&self, at: u32) -> usize {
        self.joints
            .partition_point(|joint| joint.at <= at)
            .saturating_sub(1)
    }

    /// The name of the chapter a joint is in, and whether it starts there.
    #[must_use]
    pub fn chapter_at(&self, joint: usize) -> Option<(&str, bool)> {
        let upto = self.joints.get(..=joint)?;
        let (at, named) = upto
            .iter()
            .enumerate()
            .rev()
            .find(|(_, joint)| !joint.name.is_empty())?;
        Some((named.name.as_str(), at == joint))
    }

    /// The map as it is kept beside its text.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(self.joints.len() * 20);
        out.push_str(HEADER);
        out.push('\n');
        for joint in &self.joints {
            let _ = writeln!(
                out,
                "{} {} {} {}",
                joint.at,
                joint.words,
                joint.kind.mark(),
                joint.name
            );
        }
        out.into_bytes()
    }

    /// Reads a map back, or nothing if it is not whole.
    ///
    /// A map with a joint missing would plan readings that skip pages, so
    /// anything unexpected refuses the lot and the book is fetched again.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != HEADER {
            return None;
        }
        let mut joints: Vec<Joint> = Vec::new();
        for line in lines {
            let mut fields = line.splitn(4, ' ');
            let joint = Joint {
                at: fields.next()?.parse().ok()?,
                words: fields.next()?.parse().ok()?,
                kind: JointKind::from_mark(fields.next()?)?,
                name: fields.next()?.to_owned(),
            };
            if let Some(before) = joints.last() {
                if joint.at <= before.at || joint.words < before.words {
                    return None;
                }
            } else if joint.at != 0 {
                return None;
            }
            joints.push(joint);
        }
        (joints.len() >= 2).then_some(Self { joints })
    }

    /// Readings of about `target` words over the whole text.
    ///
    /// Worked out from the end backwards, so the reading that starts at a
    /// joint is the same whatever was read before it. Somebody who changes
    /// the length half way through a book, or who skips ahead, gets readings
    /// from where they are and never a scrap left over from the old ones.
    #[must_use]
    pub fn plan(&self, target: u32) -> Plan {
        let target = target.max(1);
        let count = self.joints.len();
        let mut next = vec![count.saturating_sub(1); count];
        let mut best = vec![0.0_f32; count];
        for from in (0..count.saturating_sub(1)).rev() {
            let mut lowest = f32::INFINITY;
            for (to, joint) in self.joints.iter().enumerate().skip(from + 1) {
                let length = joint.words - self.joints[from].words;
                if length > target.saturating_mul(2) && lowest.is_finite() {
                    break;
                }
                let cost = miss(length, target) + joint.kind.cost() + best[to];
                if cost < lowest {
                    lowest = cost;
                    next[from] = to;
                }
            }
            best[from] = lowest;
        }
        Plan { next }
    }
}

/// How far a reading is from its length. Too long costs twice what too short
/// does: twenty minutes were set aside, and thirty were not.
#[allow(clippy::cast_precision_loss)]
fn miss(length: u32, target: u32) -> f32 {
    let off = (length as f32 - target as f32) / target as f32;
    if off > 0.0 {
        2.0 * off * off
    } else {
        off * off
    }
}

/// Where each reading ends, for every joint one could start at.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Plan {
    next: Vec<usize>,
}

impl Plan {
    /// The joint the reading that starts at `joint` ends at, or `None` when
    /// there is nothing left to read.
    #[must_use]
    pub fn end_of(&self, joint: usize) -> Option<usize> {
        let end = *self.next.get(joint)?;
        (end > joint).then_some(end)
    }

    /// Every reading from a joint to the end, as the joints it runs between.
    pub fn readings(&self, joint: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut from = joint;
        std::iter::from_fn(move || {
            let to = self.end_of(from)?;
            let reading = (from, to);
            from = to;
            Some(reading)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{JointKind, Map, MapBuilder};
    use crate::page::Kind;

    /// A paragraph of so many words with nobody speaking.
    fn prose(count: usize) -> String {
        vec!["word"; count].join(" ") + "."
    }

    /// Chapters of the given lengths, each in paragraphs of a hundred words.
    fn book(chapters: &[usize]) -> Map {
        let mut map = MapBuilder::default();
        for (number, hundreds) in chapters.iter().enumerate() {
            let heading = format!("Chapter {}", number + 1);
            map.push(Kind::Division, &heading, heading.len() + 2);
            for paragraph in 0..*hundreds {
                let kind = if paragraph == 0 {
                    Kind::First
                } else {
                    Kind::Paragraph
                };
                let text = prose(100);
                map.push(kind, &text, text.len() + 2);
            }
        }
        map.finish()
    }

    #[test]
    fn readings_cover_the_whole_book_with_nothing_left_out_or_read_twice() {
        let map = book(&[23, 41, 8, 30, 55]);
        for target in [2_400, 4_800, 7_200] {
            let plan = map.plan(target);
            let readings: Vec<_> = plan.readings(0).collect();
            assert_eq!(readings.first().map(|reading| reading.0), Some(0));
            assert_eq!(
                readings.last().map(|reading| reading.1),
                Some(map.joints().len() - 1)
            );
            for pair in readings.windows(2) {
                assert_eq!(pair[0].1, pair[1].0);
            }
        }
    }

    #[test]
    fn a_book_of_chapters_near_the_length_is_cut_at_its_chapters() {
        let map = book(&[24, 22, 26, 24]);
        let plan = map.plan(2_400);
        let ends: Vec<_> = plan
            .readings(0)
            .map(|(_, to)| map.joints()[to].kind)
            .collect();
        assert_eq!(ends, [JointKind::Chapter; 4]);
    }

    #[test]
    fn a_long_chapter_is_cut_inside_and_its_readings_stay_near_the_length() {
        let map = book(&[97]);
        let plan = map.plan(2_400);
        let lengths: Vec<_> = plan
            .readings(0)
            .map(|(from, to)| map.joints()[to].words - map.joints()[from].words)
            .collect();
        assert_eq!(lengths.len(), 4);
        assert!(lengths.iter().all(|words| (1_800..=3_000).contains(words)));
    }

    #[test]
    fn a_reading_is_the_same_whatever_was_read_before_it() {
        let map = book(&[23, 41, 8, 30, 55]);
        let plan = map.plan(4_800);
        let whole: Vec<_> = plan.readings(0).collect();
        let later: Vec<_> = plan.readings(whole[1].0).collect();
        assert_eq!(whole[1..], later);
    }

    #[test]
    fn a_reading_never_stops_after_words_that_lead_on() {
        let mut map = MapBuilder::default();
        let long = prose(300);
        map.push(Kind::First, &long, long.len() + 2);
        let leads = format!("{} She wrote:", prose(300));
        map.push(Kind::Paragraph, &leads, leads.len() + 2);
        map.push(Kind::Paragraph, &long, long.len() + 2);
        let map = map.finish();
        let places: Vec<_> = map.joints().iter().map(|joint| joint.words).collect();
        assert_eq!(places, [0, 300, 902]);
    }

    #[test]
    fn speech_is_a_worse_place_to_stop_than_description() {
        let mut map = MapBuilder::default();
        let long = prose(300);
        let spoken = format!("“{long}”");
        map.push(Kind::First, &long, long.len() + 2);
        map.push(Kind::Paragraph, &long, long.len() + 2);
        map.push(Kind::Paragraph, &spoken, spoken.len() + 2);
        let kinds: Vec<_> = map
            .finish()
            .joints()
            .iter()
            .map(|joint| joint.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                JointKind::Chapter,
                JointKind::Pause,
                JointKind::Paragraph,
                JointKind::Chapter
            ]
        );
    }

    #[test]
    fn a_chapter_is_named_by_its_number_and_its_title() {
        let mut map = MapBuilder::default();
        for (kind, text) in [
            (Kind::Division, "BOOK ONE"),
            (Kind::Title, "THE COMING"),
            (Kind::Division, "I."),
            (Kind::Title, "The Eve of the _War_"),
            (Kind::First, "No one."),
        ] {
            map.push(kind, text, text.len() + 2);
        }
        let map = map.finish();
        assert_eq!(map.joints()[0].name, "I. The Eve of the War");
        assert_eq!(map.chapter_at(1), Some(("I. The Eve of the War", false)));
    }

    #[test]
    fn a_map_survives_being_written_down() {
        let map = book(&[23, 41, 8]);
        assert_eq!(Map::decode(&map.encode()), Some(map));
    }

    #[test]
    fn a_damaged_map_is_refused_rather_than_half_read() {
        let whole = book(&[23, 41]).encode();
        assert_eq!(Map::decode(b""), None);
        assert_eq!(Map::decode(&whole[..whole.len() - 9]), None);
        let text = String::from_utf8(whole).unwrap();
        assert_eq!(Map::decode(text.replace(" c ", " x ").as_bytes()), None);
        assert_eq!(
            Map::decode(text.replace("readings 1", "readings 9").as_bytes()),
            None
        );
        let mut lines: Vec<_> = text.lines().collect();
        lines.swap(1, 2);
        assert_eq!(Map::decode((lines.join("\n") + "\n").as_bytes()), None);
    }

    #[test]
    fn a_place_between_joints_belongs_to_the_joint_before() {
        let map = book(&[23, 41]);
        let second = map.joints()[1].at;
        assert_eq!(map.joint_at(0), 0);
        assert_eq!(map.joint_at(second), 1);
        assert_eq!(map.joint_at(second + 1), 1);
        assert_eq!(map.joint_at(u32::MAX), map.joints().len() - 1);
    }

    #[test]
    fn an_empty_map_plans_nothing() {
        let plan = Map::default().plan(2_400);
        assert_eq!(plan.end_of(0), None);
        assert_eq!(plan.readings(0).count(), 0);
    }
}
