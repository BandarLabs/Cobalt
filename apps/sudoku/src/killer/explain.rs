//! Sharing the page between the board and the words that explain a step.
//!
//! At the larger text sizes a small panel has no room for the longest
//! explanations, even beside the smallest board worth looking at. The words go
//! on over the page then, with the board still above them, rather than being
//! cut short.
use kobo_sdk::DisplayMetrics;
use std::cell::RefCell;

/// How a run of explanations is laid out on one panel at one text size.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    /// The size of a square, the same on every page so the board stays put.
    pub cell: i32,
    /// Which step each page belongs to, and the words on it.
    pub pages: Vec<(usize, String)>,
}

/// A plan, kept until the panel or its text size changes.
#[derive(Debug, Default)]
pub struct Planned(RefCell<Option<(DisplayMetrics, Plan)>>);

impl Planned {
    pub fn get(&self, metrics: DisplayMetrics, work: impl FnOnce() -> Plan) -> Plan {
        if let Some((measured, plan)) = &*self.0.borrow() {
            if *measured == metrics {
                return plan.clone();
            }
        }
        let plan = work();
        *self.0.borrow_mut() = Some((metrics, plan.clone()));
        plan
    }
    /// The last page of the plan the player is looking at.
    pub fn last(&self) -> usize {
        self.0
            .borrow()
            .as_ref()
            .map_or(0, |(_, plan)| plan.pages.len().saturating_sub(1))
    }
}

/// Lays out `texts` beside a board of at most `most` and at least `least`
/// pixels a square.
pub fn plan(
    texts: &[&str],
    (least, most): (i32, i32),
    fits: impl Fn(usize, &str, i32) -> bool,
) -> Plan {
    let cell = texts.iter().enumerate().fold(most, |cell, (step, text)| {
        if fits(step, text, cell) {
            cell
        } else {
            super::view::largest(least, cell, |cell| fits(step, text, cell))
        }
    });
    let pages = texts
        .iter()
        .enumerate()
        .flat_map(|(step, text)| {
            split(text, |part| fits(step, part, cell))
                .into_iter()
                .map(move |part| (step, part))
        })
        .collect();
    Plan { cell, pages }
}

/// Breaks `text` into pieces that each fit, after a sentence where there is
/// one to break after and between words where there is not.
fn split(text: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let words: Vec<&str> = text.split(' ').collect();
    let mut parts = Vec::new();
    let mut from = 0;
    while from < words.len() {
        let rest = &words[from..];
        let room = (1..=rest.len())
            .rev()
            .find(|&count| fits(&rest[..count].join(" ")))
            .unwrap_or(1);
        let take = if room == rest.len() {
            room
        } else {
            (1..=room)
                .rev()
                .find(|&count| rest[count - 1].ends_with('.'))
                .unwrap_or(room)
        };
        parts.push(rest[..take].join(" "));
        from += take;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Row 3 adds up to 45. The rest of it makes 38. That leaves 7.";

    #[test]
    fn words_that_fit_stay_on_one_page() {
        assert_eq!(split(TEXT, |_| true), [TEXT]);
    }

    #[test]
    fn a_long_explanation_goes_on_after_a_sentence_and_loses_no_words() {
        let parts = split(TEXT, |part| part.len() <= 48);
        assert_eq!(
            parts,
            [
                "Row 3 adds up to 45. The rest of it makes 38.",
                "That leaves 7."
            ]
        );
        assert_eq!(parts.join(" "), TEXT);
    }

    #[test]
    fn a_sentence_too_long_for_a_page_is_broken_between_words() {
        let parts = split(TEXT, |part| part.len() <= 12);
        assert!(parts.len() > 3);
        assert_eq!(parts.join(" "), TEXT);
    }

    #[test]
    fn the_board_gives_up_room_before_the_words_are_split() {
        let texts = ["short", "one two three."];
        let room =
            |_: usize, text: &str, cell: i32| cell <= 100 - 2 * i32::try_from(text.len()).unwrap();
        assert_eq!(plan(&texts, (60, 100), room).cell, 72);
        assert_eq!(plan(&texts, (60, 100), room).pages.len(), 2);
        let tight = plan(&texts, (80, 100), room);
        assert_eq!(tight.cell, 80);
        assert_eq!(tight.pages.len(), 3);
    }
}
