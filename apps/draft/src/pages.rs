//! Where each page of a draft begins.
//!
//! Nothing on this panel scrolls, so a draft is a run of pages and the one
//! being written is the last. When it fills, the next word opens a new page,
//! which is one clean refresh for a page of writing instead of a repaint of
//! everything on the panel for every line.
//!
//! Only where pages start is kept, as a paragraph and a word within it. What
//! is on a page is set again from its start whenever it is wanted, by the
//! same measuring the runtime will draw with, so a page here can never
//! disagree with the page on the panel. And because a draft only changes at
//! its end, a key can only move the last boundary: everything before the
//! page before last stays where it was, and a key costs the setting of two
//! pages however long the draft is.

use crate::manuscript::words_in;

/// A position in a draft: a paragraph, and how many of its words come before.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    pub paragraph: usize,
    pub word: usize,
}

/// One page as it is drawn: each paragraph on it, or the part of one, with
/// the paragraph it came from.
pub type Page = Vec<(usize, String)>;

/// Something that breaks tagged paragraphs into pages that fit the panel.
///
/// The application passes the runtime's own measuring; a test passes
/// something it can count.
pub trait Setter {
    fn set(&self, paragraphs: &[(u32, &str)]) -> Vec<Vec<(u32, String)>>;
}

impl<F> Setter for F
where
    F: Fn(&[(u32, &str)]) -> Vec<Vec<(u32, String)>>,
{
    fn set(&self, paragraphs: &[(u32, &str)]) -> Vec<Vec<(u32, String)>> {
        self(paragraphs)
    }
}

/// The pages of one draft.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pages {
    /// Never empty: the first page starts at the first word.
    starts: Vec<Place>,
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            starts: vec![Place::default()],
        }
    }
}

impl Pages {
    /// How many pages the draft runs to.
    #[must_use]
    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// Sets the whole draft again, from its first word, and returns its
    /// last page.
    ///
    /// For a draft just opened and for a page that changed shape: the reader
    /// was turned, or the keys were shown or put away. Every boundary moves
    /// then, so there is nothing to keep.
    pub fn lay_out(&mut self, paragraphs: &[&str], setter: &impl Setter) -> Page {
        self.starts.truncate(1);
        self.set_from_last(paragraphs, setter)
    }

    /// Follows a change at the end of the draft, and returns its last page.
    ///
    /// Set again from the page before last, because the last boundary is the
    /// only one a change at the end can move: forwards when the page fills,
    /// and back when enough is erased that the words fit on the page before.
    pub fn follow(&mut self, paragraphs: &[&str], setter: &impl Setter) -> Page {
        let mut keep = self.starts.len().saturating_sub(2);
        // A boundary past the end of the draft is one whose words are gone.
        while keep > 0 && remaining(self.starts[keep], paragraphs).is_empty() {
            keep -= 1;
        }
        self.starts.truncate(keep + 1);
        self.set_from_last(paragraphs, setter)
    }

    /// The page at `index`, counting from zero. Empty past the last.
    #[must_use]
    pub fn page(&self, index: usize, paragraphs: &[&str], setter: &impl Setter) -> Page {
        let Some(start) = self.starts.get(index) else {
            return Page::new();
        };
        setter
            .set(&remaining(*start, paragraphs))
            .into_iter()
            .next()
            .map(untagged)
            .unwrap_or_default()
    }

    /// Sets everything from the last boundary on, records the boundaries of
    /// the pages that follow, and returns the last of them.
    fn set_from_last(&mut self, paragraphs: &[&str], setter: &impl Setter) -> Page {
        let mut start = self.starts.last().copied().unwrap_or_default();
        let mut pages = setter.set(&remaining(start, paragraphs));
        let last = pages.pop().unwrap_or_default();
        for page in pages {
            let next = after(start, &page, paragraphs);
            // A page that takes no words would be turned to for ever.
            if next <= start {
                break;
            }
            self.starts.push(next);
            start = next;
        }
        untagged(last)
    }
}

fn untagged(page: Vec<(u32, String)>) -> Page {
    page.into_iter()
        .map(|(tag, text)| (tag as usize, text))
        .collect()
}

/// Everything from `start` to the end of the draft, each paragraph with its
/// own number, the first cut to begin at `start`.
fn remaining<'a>(start: Place, paragraphs: &[&'a str]) -> Vec<(u32, &'a str)> {
    paragraphs
        .iter()
        .enumerate()
        .skip(start.paragraph)
        .filter_map(|(index, paragraph)| {
            let text = if index == start.paragraph {
                from_word(paragraph, start.word)
            } else {
                paragraph
            };
            let tag = u32::try_from(index).ok()?;
            (!text.trim().is_empty()).then_some((tag, text))
        })
        .collect()
}

/// `text` from its `word`th word on.
fn from_word(text: &str, word: usize) -> &str {
    let mut rest = text.trim_start();
    for _ in 0..word {
        let Some(end) = rest.find(char::is_whitespace) else {
            return "";
        };
        rest = rest[end..].trim_start();
    }
    rest
}

/// Where the page after `page` begins, given that `page` began at `start`.
fn after(start: Place, page: &[(u32, String)], paragraphs: &[&str]) -> Place {
    let Some(paragraph) = page.last().map(|(tag, _)| *tag as usize) else {
        return start;
    };
    let on_page = page
        .iter()
        .filter(|(tag, _)| *tag as usize == paragraph)
        .map(|(_, text)| words_in(text))
        .sum::<usize>();
    let before = if paragraph == start.paragraph {
        start.word
    } else {
        0
    };
    let word = before + on_page;
    let whole = paragraphs.get(paragraph).map_or(0, |text| words_in(text));
    if word >= whole {
        Place {
            paragraph: paragraph + 1,
            word: 0,
        }
    } else {
        Place { paragraph, word }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that holds a fixed number of words, splitting a paragraph
    /// wherever it has to.
    fn by_words(limit: usize) -> impl Setter {
        move |paragraphs: &[(u32, &str)]| {
            let mut pages: Vec<Vec<(u32, String)>> = Vec::new();
            let mut page: Vec<(u32, String)> = Vec::new();
            let mut room = limit;
            for (tag, text) in paragraphs {
                let words = text.split_whitespace().collect::<Vec<_>>();
                let mut from = 0;
                while from < words.len() {
                    if room == 0 {
                        pages.push(std::mem::take(&mut page));
                        room = limit;
                    }
                    let take = room.min(words.len() - from);
                    page.push((*tag, words[from..from + take].join(" ")));
                    from += take;
                    room -= take;
                }
            }
            if !page.is_empty() {
                pages.push(page);
            }
            pages
        }
    }

    fn text(page: &Page) -> Vec<&str> {
        page.iter().map(|(_, text)| text.as_str()).collect()
    }

    #[test]
    fn an_empty_draft_is_one_empty_page() {
        let mut pages = Pages::default();
        assert!(pages.lay_out(&[""], &by_words(4)).is_empty());
        assert_eq!(pages.count(), 1);
        assert!(pages.page(0, &[""], &by_words(4)).is_empty());
        assert!(pages.page(1, &[""], &by_words(4)).is_empty());
    }

    #[test]
    fn a_draft_is_broken_where_the_page_fills_and_every_page_can_be_set_again() {
        let paragraphs = ["one two three", "four five six seven", "eight"];
        let mut pages = Pages::default();
        let last = pages.lay_out(&paragraphs, &by_words(4));
        assert_eq!(pages.count(), 2);
        assert_eq!(text(&last), ["five six seven", "eight"]);
        let first = pages.page(0, &paragraphs, &by_words(4));
        assert_eq!(
            first,
            vec![(0, "one two three".to_owned()), (1, "four".to_owned())]
        );
        assert_eq!(pages.page(1, &paragraphs, &by_words(4)), last);
    }

    #[test]
    fn typing_past_the_foot_of_the_page_opens_the_next_one() {
        let mut pages = Pages::default();
        let setter = by_words(4);
        let mut written = String::new();
        let mut counts = Vec::new();
        for word in ["one", "two", "three", "four", "five", "six"] {
            if !written.is_empty() {
                written.push(' ');
            }
            written.push_str(word);
            let last = pages.follow(&[written.as_str()], &setter);
            counts.push((pages.count(), last.len()));
        }
        assert_eq!(counts, [(1, 1), (1, 1), (1, 1), (1, 1), (2, 1), (2, 1)]);
        assert_eq!(
            text(&pages.follow(&[written.as_str()], &setter)),
            ["five six"]
        );
    }

    #[test]
    fn erasing_back_onto_the_page_before_closes_the_page_that_emptied() {
        let setter = by_words(4);
        let mut pages = Pages::default();
        pages.lay_out(&["one two three four five six seven eight nine"], &setter);
        assert_eq!(pages.count(), 3);
        // The ninth word goes, and the third page with it.
        let last = pages.follow(&["one two three four five six seven eight"], &setter);
        assert_eq!(pages.count(), 2);
        assert_eq!(text(&last), ["five six seven eight"]);
        // A whole paragraph's worth goes at once.
        let last = pages.follow(&["one two"], &setter);
        assert_eq!(pages.count(), 1);
        assert_eq!(text(&last), ["one two"]);
    }

    #[test]
    fn following_a_long_draft_sets_only_its_last_two_pages() {
        let words = (0..400).map(|n| n.to_string()).collect::<Vec<_>>();
        let draft = words.join(" ");
        let setter = by_words(10);
        let mut pages = Pages::default();
        pages.lay_out(&[draft.as_str()], &setter);
        assert_eq!(pages.count(), 40);
        let seen = std::cell::Cell::new(0);
        let counting = |paragraphs: &[(u32, &str)]| {
            seen.set(
                seen.get()
                    + paragraphs
                        .iter()
                        .map(|(_, text)| words_in(text))
                        .sum::<usize>(),
            );
            by_words(10).set(paragraphs)
        };
        let longer = format!("{draft} more");
        let last = pages.follow(&[longer.as_str()], &counting);
        assert_eq!(seen.get(), 21);
        assert_eq!(pages.count(), 41);
        assert_eq!(text(&last), ["more"]);
    }

    #[test]
    fn a_page_that_starts_inside_a_paragraph_starts_at_the_right_word() {
        assert_eq!(from_word("  one  two three", 0), "one  two three");
        assert_eq!(from_word("one  two three", 1), "two three");
        assert_eq!(from_word("one two three", 3), "");
        assert_eq!(from_word("one two three", 9), "");
        let paragraphs = ["one two three four five", "six"];
        let rest = remaining(
            Place {
                paragraph: 0,
                word: 4,
            },
            &paragraphs,
        );
        assert_eq!(rest, [(0, "five"), (1, "six")]);
    }
}
