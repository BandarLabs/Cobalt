//! A held word drawn out across more words.
//!
//! A hold names one word, whole, and for a long time that was as fine as
//! marking went: a phrase has two ends, and the argument was that a finger
//! cannot place them on a panel that repaints a third of a second behind it.
//! Readers place them anyway, on every other reader they own, and the way
//! they do it needs no caret and no handles. The finger rests on a word until
//! the word takes a wash, then moves, and the wash follows it a word at a
//! time. Both ends are words, so neither has to be placed more finely than a
//! finger can point, and a wash that arrives late is still plainly under the
//! finger when it arrives.
//!
//! The runtime draws it, because an application hears about a finger once,
//! when it has gone. What it draws is the application's own screen with the
//! swept words marked the way the application marks a highlight, through
//! [`washed_spans`], which the reading library uses for the highlights it
//! keeps. A sweep the application then keeps is therefore the frame already
//! on the panel, and the lift costs no second refresh on a greyscale reader.

use std::collections::BTreeSet;

use crate::{
    Accent, Layout, Node, Rect, RichTextSpan, Screen, TextHit, TextPresentation, TextSelection,
    MAX_RICH_TEXT_SPANS,
};

/// The run of words a held finger was drawn across, in the reading
/// application's own coordinates rather than in pixels.
///
/// Two positions and not two words, because that is all a range is: where its
/// first word begins and where its last one ends. They may lie in different
/// paragraphs, and the application that named the contexts is the one that
/// knows what lies between them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSweep {
    /// Where the first word begins.
    pub start: TextSelection,
    /// Where the last word ends.
    pub end: TextSelection,
}

impl TextSweep {
    /// The sweep that is one word and nothing more.
    #[must_use]
    pub const fn of(word: TextHit) -> Self {
        Self {
            start: TextSelection {
                context: word.context,
                offset: word.start,
            },
            end: TextSelection {
                context: word.context,
                offset: word.end,
            },
        }
    }

    /// Whether the two ends could be a range at all. Ends in different
    /// contexts are taken on trust, since only the application can order them.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.start.context != self.end.context || self.start.offset < self.end.offset
    }
}

/// One marked stretch of a paragraph, in bytes of its text, and the colour of
/// its wash.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Wash {
    pub start: usize,
    pub end: usize,
    /// See [`TextPresentation::tint`].
    pub tint: Option<Accent>,
}

fn snapped(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The runs a paragraph is drawn in once `washes` are laid over the runs its
/// publisher gave it.
///
/// Every boundary is moved back to a character boundary first. A stored
/// highlight names an offset in a book as it was parsed, and if the bytes
/// behind it have changed since, that offset can land inside a character; a
/// run cut there is refused by the wire encoding, which would take the reading
/// application down rather than draw the page. Where two washes overlap, the
/// later one in `washes` gives the colour, as the later of two strokes of a
/// highlighter would.
#[must_use]
pub fn washed_spans(publisher: &[RichTextSpan], text: &str, washes: &[Wash]) -> Vec<RichTextSpan> {
    let length = text.len();
    let mut boundaries = BTreeSet::from([0, length]);
    for span in publisher {
        boundaries.insert(snapped(text, span.start));
        boundaries.insert(snapped(text, span.end));
    }
    for wash in washes {
        boundaries.insert(snapped(text, wash.start));
        boundaries.insert(snapped(text, wash.end));
    }
    let boundaries = boundaries.into_iter().collect::<Vec<_>>();
    let over = |from: usize, to: usize| {
        washes
            .iter()
            .rev()
            .find(|wash| wash.start < to && from < wash.end)
    };
    let mut spans: Vec<RichTextSpan> = Vec::new();
    for window in boundaries.windows(2) {
        let (start, end) = (window[0], window[1]);
        if start >= end {
            continue;
        }
        let mut presentation = publisher
            .iter()
            .find(|span| span.start <= start && start < span.end)
            .map_or_else(TextPresentation::default, |span| span.presentation);
        if let Some(wash) = over(start, end) {
            presentation.highlighted = true;
            presentation.tint = wash.tint;
        }
        if presentation == TextPresentation::default() {
            continue;
        }
        if let Some(last) = spans
            .last_mut()
            .filter(|last| last.end == start && last.presentation == presentation)
        {
            last.end = end;
        } else {
            spans.push(RichTextSpan {
                start,
                end,
                presentation,
            });
        }
    }
    if spans.len() > MAX_RICH_TEXT_SPANS {
        spans.truncate(MAX_RICH_TEXT_SPANS);
        if let Some(last) = spans.last_mut() {
            last.end = length;
            let wash = over(last.start, length);
            last.presentation.highlighted = wash.is_some();
            last.presentation.tint = wash.and_then(|wash| wash.tint);
        }
    }
    spans
}

impl Screen {
    /// This screen with the words of `sweep` washed as a highlight is.
    ///
    /// Reads the screen's own paragraphs in the order they are given, which
    /// is the order they are read in: the one holding the sweep's start is
    /// washed from there, the one holding its end up to there, and every
    /// selectable paragraph between them whole. A sweep whose start is not on
    /// this screen washes nothing, so a stale one is harmless.
    #[must_use]
    pub fn swept(mut self, sweep: TextSweep) -> Self {
        let tint = self.sweep_tint;
        let mut inside = false;
        for node in &mut self.nodes {
            let Node::RichText {
                text,
                spans,
                selection: Some(selection),
                ..
            } = node
            else {
                continue;
            };
            let length = u64::try_from(text.len()).unwrap_or(u64::MAX);
            let base = u64::from(selection.offset);
            // Where a position falls in this paragraph's own text, if it does.
            let within = |position: TextSelection, closed: bool| {
                let at = u64::from(position.offset).checked_sub(base)?;
                let fits = if closed { at <= length } else { at < length };
                (position.context == selection.context && fits)
                    .then(|| usize::try_from(at).ok())
                    .flatten()
            };
            let from = match within(sweep.start, false) {
                Some(from) if !inside => from,
                _ if inside => 0,
                _ => continue,
            };
            let ending = within(sweep.end, true);
            // An end at or before the start is no range, and an end at the
            // very head of a following paragraph leaves that one unwashed.
            if ending.is_some_and(|to| to <= from) {
                break;
            }
            let to = ending.unwrap_or(text.len());
            *spans = washed_spans(
                spans,
                text,
                &[Wash {
                    start: from,
                    end: to,
                    tint,
                }],
            );
            if ending.is_some() {
                break;
            }
            inside = true;
        }
        self
    }
}

/// Which of `words` is nearest a finger that is being drawn across the page.
///
/// A finger in motion is rarely on a word: it is between two of them, in the
/// leading between two lines, past the end of a short last line or out in the
/// margin. The line is chosen first, by height alone, and then the word along
/// it, so a finger level with a line and beyond its end means that line's
/// last word rather than a nearer word on the line above. Controls are not
/// consulted: once a sweep has begun the finger is on the text until it
/// lifts, whatever it passes over.
#[must_use]
pub fn nearest_word(words: &[(Rect, TextHit)], x: i32, y: i32) -> Option<usize> {
    let away = |from: i32, length: i32, at: i32| {
        if at < from {
            from.saturating_sub(at)
        } else {
            at.saturating_sub(from.saturating_add(length).saturating_sub(1))
                .max(0)
        }
    };
    words
        .iter()
        .enumerate()
        .min_by_key(|(_, (rect, _))| (away(rect.y, rect.height, y), away(rect.x, rect.width, x)))
        .map(|(index, _)| index)
}

impl Layout {
    /// Which of [`Self::text_hits`] is under a finger, on the terms
    /// [`Self::hit_text`] reads a held word by: the content area only, and
    /// never through a control.
    #[must_use]
    pub fn word_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.content.contains(x, y)
            || self.hit_control(x, y).is_some()
            || self.hit_inert_control(x, y)
        {
            return None;
        }
        self.text_hits
            .iter()
            .rposition(|(rect, _)| rect.contains(x, y))
    }

    /// The word a hold that may begin a sweep was meant for.
    ///
    /// The word under the finger when there is one. Otherwise the nearest
    /// word of the line the finger is on, if it is within a line's height of
    /// it: a finger held at the start of a line rests on the margin as often
    /// as on the first letter, and a hold there that took nothing let the
    /// finger go on to turn the page. Never through a control.
    #[must_use]
    pub fn word_to_hold(&self, x: i32, y: i32) -> Option<usize> {
        if let Some(word) = self.word_at(x, y) {
            return Some(word);
        }
        if self.hit_control(x, y).is_some() || self.hit_inert_control(x, y) {
            return None;
        }
        self.text_hits
            .iter()
            .enumerate()
            .filter(|(_, (rect, _))| y >= rect.y && y < rect.y + rect.height)
            .map(|(index, (rect, _))| {
                let away = if x < rect.x {
                    rect.x - x
                } else {
                    (x - (rect.x + rect.width - 1)).max(0)
                };
                (index, away, rect.height)
            })
            .filter(|&(_, away, reach)| away <= reach)
            .min_by_key(|&(_, away, _)| away)
            .map(|(index, ..)| index)
    }

    /// The word nearest a finger that is being drawn across the page. See
    /// [`nearest_word`].
    #[must_use]
    pub fn word_near(&self, x: i32, y: i32) -> Option<usize> {
        nearest_word(&self.text_hits, x, y)
    }

    /// The run of words from one of [`Self::text_hits`] to another, whichever
    /// way round they are given: a finger drawn backwards sweeps the same
    /// words as one drawn forwards.
    #[must_use]
    pub fn sweep_between(&self, one: usize, other: usize) -> Option<TextSweep> {
        let (_, first) = self.text_hits.get(one.min(other))?;
        let (_, last) = self.text_hits.get(one.max(other))?;
        Some(TextSweep {
            start: TextSelection {
                context: first.context,
                offset: first.start,
            },
            end: TextSelection {
                context: last.context,
                offset: last.end,
            },
        })
    }
}
