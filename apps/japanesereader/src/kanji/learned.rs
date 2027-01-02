//! What is kept of the learning: every kanji begun or asked for, the day's
//! work, and the two choices of the Learn tab.
//!
//! One line for each thing, with tabs between its fields. A line that is not
//! understood is passed over, so a file from an earlier version reads as far
//! as it goes.

use super::schedule::{Memory, Task, RESTS};
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub const KEY: &str = "kanji";

/// How many new kanji a day may be asked for.
pub const NEW: [usize; 4] = [0, 3, 5, 10];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Learned {
    /// The kanji begun, by the character and not by a number, so that a later
    /// list in another order finds them again.
    pub known: BTreeMap<char, Memory>,
    /// The day the rest of this is about.
    pub day: i64,
    /// Reviews and new kanji answered on it.
    pub asked: usize,
    pub met: usize,
    pub queue: Vec<(Task, char)>,
    /// The kanji asked for by name, in the order they were, which come before
    /// those the app would choose. One leaves this when it is begun.
    pub chosen: Vec<char>,
    /// Whether the work was open when the app was closed.
    pub studying: bool,
    pub new_a_day: usize,
    /// Whether a question gives the meaning and asks for the kanji.
    pub meaning_first: bool,
}

impl Default for Learned {
    fn default() -> Self {
        Self {
            known: BTreeMap::new(),
            day: 0,
            asked: 0,
            met: 0,
            queue: Vec::new(),
            chosen: Vec::new(),
            studying: false,
            new_a_day: 5,
            meaning_first: false,
        }
    }
}

const fn mark(task: Task) -> char {
    match task {
        Task::Meet => 'm',
        Task::Try => 't',
        Task::Review => 'r',
        Task::Again => 'a',
    }
}

fn task(text: &str) -> Option<(Task, char)> {
    let mut letters = text.chars();
    let task = match letters.next()? {
        'm' => Task::Meet,
        't' => Task::Try,
        'r' => Task::Review,
        'a' => Task::Again,
        _ => return None,
    };
    let kanji = letters.next()?;
    letters.next().is_none().then_some((task, kanji))
}

impl Learned {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::from("kanji\t1\n");
        let word = |on: bool| if on { "yes" } else { "no" };
        let _ = writeln!(out, "new\t{}", self.new_a_day);
        let _ = writeln!(out, "meaning first\t{}", word(self.meaning_first));
        let _ = writeln!(out, "studying\t{}", word(self.studying));
        let _ = writeln!(out, "day\t{}\t{}\t{}", self.day, self.asked, self.met);
        if !self.queue.is_empty() {
            out.push_str("queue");
            for (task, kanji) in &self.queue {
                let _ = write!(out, "\t{}{kanji}", mark(*task));
            }
            out.push('\n');
        }
        if !self.chosen.is_empty() {
            out.push_str("chosen");
            for kanji in &self.chosen {
                let _ = write!(out, "\t{kanji}");
            }
            out.push('\n');
        }
        for (kanji, memory) in &self.known {
            let _ = writeln!(out, "known\t{kanji}\t{}\t{}", memory.step, memory.due);
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut saved = Self::default();
        for line in String::from_utf8_lossy(bytes).lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let count = |at: usize| {
                fields
                    .get(at)
                    .and_then(|field| field.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            let day = |at: usize| fields.get(at).and_then(|field| field.parse::<i64>().ok());
            match fields.first().copied().unwrap_or_default() {
                "new" if NEW.contains(&count(1)) => saved.new_a_day = count(1),
                "meaning first" => saved.meaning_first = fields.get(1) == Some(&"yes"),
                "studying" => saved.studying = fields.get(1) == Some(&"yes"),
                "day" => {
                    if let Some(on) = day(1) {
                        (saved.day, saved.asked, saved.met) = (on, count(2), count(3));
                    }
                }
                "queue" => {
                    saved.queue = fields[1..].iter().filter_map(|text| task(text)).collect();
                }
                "chosen" => {
                    for kanji in fields[1..].iter().filter_map(|field| field.chars().next()) {
                        if !saved.chosen.contains(&kanji) {
                            saved.chosen.push(kanji);
                        }
                    }
                }
                "known" => {
                    let kanji = fields.get(1).and_then(|field| field.chars().next());
                    if let (Some(kanji), Some(due)) = (kanji, day(3)) {
                        let step = count(2).min(RESTS.len() - 1);
                        saved.known.insert(kanji, Memory { step, due });
                    }
                }
                _ => {}
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_comes_back() {
        let mut saved = Learned {
            day: 20_812,
            asked: 4,
            met: 2,
            queue: vec![
                (Task::Review, '国'),
                (Task::Meet, '語'),
                (Task::Again, '人'),
            ],
            chosen: vec!['狐', '雪'],
            studying: true,
            new_a_day: 10,
            meaning_first: true,
            known: BTreeMap::new(),
        };
        saved.known.insert(
            '国',
            Memory {
                step: 3,
                due: 20_830,
            },
        );
        assert_eq!(Learned::decode(&saved.encode()), saved);
    }

    #[test]
    fn a_damaged_file_keeps_every_kanji_that_can_be_read() {
        let saved = Learned::decode(
            "known\t国\t2\t100\nknown\t\t2\t100\nknown\t人\tx\ty\nknown\t日\t99\t7\nqueue\tr\tz国\tr国人\tm語\nchosen\t\t雪\t雪\nnew\t4000\nday\tMonday\n"
                .as_bytes(),
        );
        assert_eq!(saved.known.len(), 2);
        assert_eq!(saved.known[&'日'].step, RESTS.len() - 1);
        assert_eq!(saved.queue, [(Task::Meet, '語')]);
        assert_eq!(saved.chosen, ['雪']);
        assert_eq!(saved.new_a_day, 5);
        assert_eq!(saved.day, 0);
    }

    #[test]
    fn a_thousand_kanji_fit_in_what_the_store_takes() {
        let mut saved = Learned::default();
        for at in 0..1_000_u32 {
            let kanji = char::from_u32(0x4e00 + at).expect("a character");
            saved.known.insert(
                kanji,
                Memory {
                    step: 8,
                    due: 99_999,
                },
            );
        }
        assert!(saved.encode().len() < kobo_sdk::MAX_STORE_VALUE / 4);
    }
}
