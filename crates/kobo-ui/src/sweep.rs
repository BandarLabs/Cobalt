//! A held word drawn out across more words.
//!
//! The runtime tracks the finger against the page as laid out on contact.
//! The device inverts the changing lines for fast E Ink feedback. The
//! simulator and saved annotations use [`washed_spans`]. Both send logical
//! word boundaries so the application can keep the range through reflow.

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

/// A menu anchored to selected prose can opt into adjustment by using its
/// anchor as the sweep action. Other popovers still suppress all gestures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectionHandles {
    pub action: crate::ActionId,
    pub first: usize,
    pub last: usize,
    // Each knob has a larger, invisible finger target.
    knobs: [(i32, i32); 2],
    radius: i32,
    reach: i32,
}

impl SelectionHandles {
    pub(crate) fn for_menu(
        layout: &Layout,
        overlay: &crate::Overlay,
        metrics: &crate::DisplayMetrics,
    ) -> Option<Self> {
        let crate::OverlayKind::Popover { anchor } = overlay.kind else {
            return None;
        };
        if !layout.sweep || layout.hold != Some(anchor) {
            return None;
        }
        let mut lines = layout.nodes.iter().filter_map(|node| match node.kind {
            crate::LayoutKind::InlineLink(id) | crate::LayoutKind::QuietLink(id)
                if id == anchor =>
            {
                Some(node.rect)
            }
            _ => None,
        });
        let start = lines.next()?;
        let end = lines.next_back().unwrap_or(start);
        let inside = |r: Rect, line: Rect| line.contains(r.x + r.width / 2, r.y + r.height / 2);
        let first = layout
            .text_hits
            .iter()
            .position(|(r, _)| inside(*r, start))?;
        let last = layout
            .text_hits
            .iter()
            .rposition(|(r, _)| inside(*r, end))?;
        if first > last {
            return None;
        }
        let radius = metrics.tenth_mm(10).max(3);
        let reach = metrics.touch_target_default() / 2;
        Some(Self {
            action: anchor,
            first,
            last,
            radius,
            reach,
            knobs: [
                (start.x, start.y - radius / 2),
                (end.x + end.width, end.y + end.height + radius / 2),
            ],
        })
    }

    pub(crate) fn clearance(self) -> i32 {
        self.reach + self.radius
    }

    pub(crate) fn draw(
        self,
        surface: &mut crate::Surface,
        metrics: &crate::DisplayMetrics,
        clip: Rect,
        words: &[(Rect, TextHit)],
    ) {
        let r = self.radius;
        let stroke = metrics.rule_thickness().max(2);
        for ((x, y), at) in self.knobs.into_iter().zip([self.first, self.last]) {
            let line = words[at].0;
            crate::fill_clipped(
                surface,
                Rect {
                    x: x - stroke / 2,
                    y: line.y,
                    width: stroke,
                    height: line.height,
                },
                crate::tone::INK,
                clip,
            );
            crate::fill_rounded_clipped(
                surface,
                Rect {
                    x: x - r,
                    y: y - r,
                    width: 2 * r,
                    height: 2 * r,
                },
                r,
                crate::tone::INK,
                clip,
            );
        }
    }
}

impl Layout {
    /// Fixed word, moving word and vertical distance from the finger to its
    /// line. The menu wins wherever it covers a handle's touch target.
    #[must_use]
    pub fn selection_handle(&self, x: i32, y: i32) -> Option<(usize, usize, i32)> {
        let handles = self.selection_handles?;
        if self
            .nodes
            .iter()
            .any(|n| n.kind == crate::LayoutKind::Overlay && n.rect.contains(x, y))
        {
            return None;
        }
        let (index, _) = handles
            .knobs
            .iter()
            .enumerate()
            .map(|(i, &(cx, cy))| (i, x.abs_diff(cx).max(y.abs_diff(cy))))
            .min_by_key(|&(_, d)| d)
            .filter(|&(_, d)| d <= handles.reach.unsigned_abs())?;
        let (fixed, moving) = if index == 0 {
            (handles.last, handles.first)
        } else {
            (handles.first, handles.last)
        };
        let line = self.text_hits.get(moving)?.0;
        Some((fixed, moving, line.y + line.height / 2 - y))
    }
}

impl Screen {
    /// Clean backing page while one of the two handles is in the reader's
    /// hand. Leave unrelated marks, publisher styles and links in place.
    pub fn lift_selection_menu(&mut self, action: crate::ActionId) {
        self.overlay = None;
        for node in &mut self.nodes {
            let Node::RichText { links, spans, .. } = node else {
                continue;
            };
            links.retain(|link| {
                if link.action != action {
                    return true;
                }
                for span in spans
                    .iter_mut()
                    .filter(|s| s.start >= link.start && s.end <= link.end)
                {
                    span.presentation.highlighted = false;
                    span.presentation.tint = None;
                }
                false
            });
        }
    }
}

/// Leave a sliver of leading between consecutive highlighted lines.
pub(crate) fn highlight_band(rect: Rect, prose: crate::Face) -> Rect {
    if prose != crate::Face::Reading {
        return rect;
    }
    let inset = rect.height / 12;
    Rect {
        y: rect.y + inset,
        height: rect.height - 2 * inset,
        ..rect
    }
}

impl Layout {
    /// A short tap can reopen a saved mark on a sweep-enabled page. A grey
    /// search match has no tint and continues to behave like ordinary prose.
    #[must_use]
    pub fn text_gesture(&self, x: i32, y: i32, held: bool) -> Option<(crate::ActionId, TextHit)> {
        let action = self.hold?;
        let marked = |node: &crate::LayoutNode| match node.kind {
            crate::LayoutKind::RichText(style) | crate::LayoutKind::JustifiedText(style, _) => {
                style.highlighted && style.tint.is_some() && node.rect.contains(x, y)
            }
            _ => false,
        };
        if !held && (!self.sweep || !self.nodes.iter().any(marked)) {
            return None;
        }
        Some((action, self.hit_text(x, y)?))
    }
}
