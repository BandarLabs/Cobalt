//! Where each page of a draft begins.
//!
//! With the panel keys hidden, the final page follows the caret. Earlier
//! pages end at the first visible line. With the panel keys shown, the
//! writing area is shorter and fills one page at a time.
//!
//! Only where pages start is kept, as a paragraph and a place within it. What
//! is on a page is set again from its start whenever it is wanted, by the
//! same measuring the runtime will draw with, so a page here can never
//! disagree with the page on the panel. And because a draft only changes at
//! its end, a key can only move the last boundary: everything before the
//! page before last stays where it was, and a key costs the setting of two
//! pages however long the draft is.

/// A position in a draft: a paragraph, and how many of its bytes come before.
///
/// Bytes rather than words, because a page does not always end between two
/// words. A line may break after a hyphen, and a word too long for a line is
/// broken wherever it has to be, so a page can end part way through what a
/// writer would call one word, and the next page starts with the rest of it.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    pub paragraph: usize,
    pub byte: usize,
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

/// A typewriter follows the last line once it reaches 45% of the panel.
/// Measure whole lines, including the paragraph gaps, so ordinary keystrokes
/// leave the lines above the caret in exactly the same pixels.
pub fn typewriter(
    paragraphs: &[(u32, &str)],
    metrics: kobo_ui::DisplayMetrics,
    scale: Option<kobo_ui::TextScale>,
) -> Vec<Vec<(u32, String)>> {
    use kobo_ui::{with_reading_scale, with_text_scale, wrap_ranges, Face, FontSize};

    with_text_scale(metrics.text_scale, || {
        with_reading_scale(scale.unwrap_or(metrics.text_scale), || {
            let area = metrics.prose_area_in(false, false, Face::Reading);
            let line = FontSize::Body.line_height_in(area.face);
            let mut lines = Vec::new();
            for &(tag, text) in paragraphs {
                let text = text.trim();
                for (start, end) in wrap_ranges(text, area.width, FontSize::Body, area.face) {
                    lines.push((tag, text, start, end));
                }
            }
            // Choose the closest line centre, rather than always rounding down.
            let target = metrics.height * 45 / 100 - metrics.screen_margin() + line / 2;
            let mut first = lines.len();
            let mut used = 0;
            while first > 0 {
                let gap = if first < lines.len() && lines[first].0 != lines[first - 1].0 {
                    area.gap
                } else {
                    0
                };
                if used > 0 && used + (line + gap) / 2 > target {
                    break;
                }
                used += line + gap;
                first -= 1;
            }

            // Page the earlier lines normally. The last reading page ends
            // exactly where the writing window starts, even mid-paragraph.
            let room = area.height - FontSize::Note.line_height() - 2 * area.gap;
            let mut result = Vec::new();
            let mut page = Vec::new();
            let mut from = 0;
            used = 0;
            for (i, &(tag, text, start, end)) in lines.iter().enumerate() {
                let begins = i == 0 || lines[i - 1].0 != tag;
                let gap = if begins { area.gap } else { 0 };
                let turn = i == first || used + gap + line > room;
                if i > 0 && (turn || begins) {
                    let (previous, source, _, to) = lines[i - 1];
                    page.push((previous, source[from..to].to_owned()));
                    if turn {
                        result.push(std::mem::take(&mut page));
                        used = 0;
                    } else {
                        used += gap;
                    }
                }
                if begins || turn {
                    from = start;
                }
                used += line;
                if i + 1 == lines.len() {
                    page.push((tag, text[from..end].to_owned()));
                }
            }
            if !page.is_empty() {
                result.push(page);
            }
            result
        })
    })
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
                paragraph.get(start.byte..).unwrap_or("")
            } else {
                paragraph
            };
            let tag = u32::try_from(index).ok()?;
            (!text.trim().is_empty()).then_some((tag, text))
        })
        .collect()
}

/// How many characters of `text` are something other than space.
fn marks_in(text: &str) -> usize {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .count()
}

/// Where the page after `page` begins, given that `page` began at `start`.
///
/// Found by counting what is on the page against the paragraph it came
/// from, character by character and leaving the spaces out. The spaces are
/// the one thing setting a page changes: it drops them where a line breaks
/// and puts one back where two lines are joined, so the words on a page are
/// the words of the draft and the spaces between them are not.
fn after(start: Place, page: &[(u32, String)], paragraphs: &[&str]) -> Place {
    let Some(paragraph) = page.last().map(|(tag, _)| *tag as usize) else {
        return start;
    };
    let on_page = page
        .iter()
        .filter(|(tag, _)| *tag as usize == paragraph)
        .map(|(_, text)| marks_in(text))
        .sum::<usize>();
    let from = if paragraph == start.paragraph {
        start.byte
    } else {
        0
    };
    let source = paragraphs.get(paragraph).copied().unwrap_or("");
    let rest = source.get(from..).unwrap_or("");
    let end = rest
        .char_indices()
        .filter(|(_, character)| !character.is_whitespace())
        .nth(on_page.saturating_sub(1))
        .map_or(source.len(), |(index, character)| {
            from + index + character.len_utf8()
        });
    if on_page == 0 {
        return start;
    }
    if source.get(end..).is_none_or(|left| left.trim().is_empty()) {
        Place {
            paragraph: paragraph + 1,
            byte: 0,
        }
    } else {
        Place {
            paragraph,
            byte: end,
        }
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
                        .map(|(_, text)| text.split_whitespace().count())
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
    fn a_page_that_starts_inside_a_paragraph_starts_where_the_last_one_stopped() {
        let paragraphs = ["one  two three four five", "six"];
        let page = vec![(0, "one two three four".to_owned())];
        let next = after(Place::default(), &page, &paragraphs);
        assert_eq!(remaining(next, &paragraphs), [(0, " five"), (1, "six")]);
        // A page that takes the whole paragraph is followed by the next one.
        let page = vec![(0, "one two three four five".to_owned())];
        let next = after(Place::default(), &page, &paragraphs);
        assert_eq!(
            next,
            Place {
                paragraph: 1,
                byte: 0
            }
        );
        // A place past the end of what is there leaves nothing, not a panic.
        let gone = Place {
            paragraph: 0,
            byte: 400,
        };
        assert_eq!(remaining(gone, &paragraphs), [(1, "six")]);
    }

    /// A page that holds a fixed number of pieces, where a piece ends at a
    /// space or just after a hyphen, as a line may. Pieces on a page are
    /// joined with spaces, as the lines of a paragraph are.
    fn by_pieces(limit: usize) -> impl Setter {
        move |paragraphs: &[(u32, &str)]| {
            let mut pages: Vec<Vec<(u32, String)>> = Vec::new();
            let mut page: Vec<(u32, String)> = Vec::new();
            let mut room = limit;
            for (tag, text) in paragraphs {
                let pieces = text
                    .split_whitespace()
                    .flat_map(|word| word.split_inclusive('-'))
                    .collect::<Vec<_>>();
                let mut from = 0;
                while from < pieces.len() {
                    if room == 0 {
                        pages.push(std::mem::take(&mut page));
                        room = limit;
                    }
                    let take = room.min(pieces.len() - from);
                    page.push((*tag, pieces[from..from + take].join(" ")));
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

    #[test]
    fn a_page_that_ends_after_a_hyphen_is_followed_by_the_rest_of_the_word() {
        let paragraphs = ["grey alpha-beta gamma", "sea-green"];
        let setter = by_pieces(2);
        let mut pages = Pages::default();
        let last = pages.lay_out(&paragraphs, &setter);
        // "grey alpha-" | "beta gamma" | "sea- green"
        assert_eq!(pages.count(), 3);
        assert_eq!(text(&pages.page(0, &paragraphs, &setter)), ["grey alpha-"]);
        assert_eq!(text(&pages.page(1, &paragraphs, &setter)), ["beta gamma"]);
        assert_eq!(text(&last), ["sea- green"]);
        // Typing on sets the same boundaries again from the page before.
        let longer = ["grey alpha-beta gamma", "sea-green and"];
        let last = pages.follow(&longer, &setter);
        assert_eq!(pages.count(), 4);
        assert_eq!(text(&pages.page(1, &longer, &setter)), ["beta gamma"]);
        assert_eq!(text(&pages.page(2, &longer, &setter)), ["sea- green"]);
        assert_eq!(text(&last), ["and"]);
    }
}
