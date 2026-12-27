//! Screens of words that go on to another page when they do not fit.
//!
//! The largest type leaves a six inch panel room for a dozen lines, and an
//! instruction cut off at the foot of the screen is no instruction. A screen
//! is given as pieces that each stay whole, and is cut between them.

use crate::screens::{PAGE_NEXT, PAGE_PREVIOUS};
use kobo_sdk::{Chrome, Context, LayoutIssueKind, Screen, ScreenBuilder};
use kobo_ui::LayoutKind;

/// Something on a screen that is not cut in two.
pub type Piece<'a> = Box<dyn Fn(ScreenBuilder) -> ScreenBuilder + 'a>;

/// One page of a screen.
pub struct Paged {
    pub screen: ScreenBuilder,
    pub page: usize,
    pub of: usize,
}

pub fn paged(context: &Context, base: &ScreenBuilder, pieces: &[Piece], page: usize) -> Paged {
    let metrics = context.metrics();
    let with = |from: usize, to: usize, place: Option<(usize, usize)>| {
        let mut screen = base.clone();
        for piece in &pieces[from..to] {
            screen = piece(screen);
        }
        match place {
            Some((page, of)) => screen
                .page_turns(PAGE_PREVIOUS, PAGE_NEXT)
                .page_position(count(page + 1), count(of)),
            None => screen,
        }
    };
    let whole = with(0, pieces.len(), None);
    if fits(&whole.clone().build(), &metrics) {
        return Paged {
            screen: whole,
            page: 0,
            of: 1,
        };
    }
    let mut starts = vec![0];
    for end in 1..pieces.len() {
        let from = starts[starts.len() - 1];
        if !fits(&with(from, end + 1, Some((0, 2))).build(), &metrics) {
            starts.push(end);
        }
    }
    let page = page.min(starts.len() - 1);
    let end = starts.get(page + 1).copied().unwrap_or(pieces.len());
    Paged {
        screen: with(starts[page], end, Some((page, starts.len()))),
        page,
        of: starts.len(),
    }
}

fn count(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

/// Whether everything on a screen is on the panel.
pub fn fits(screen: &Screen, metrics: &kobo_sdk::DisplayMetrics) -> bool {
    !screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .issues
        .iter()
        .any(|issue| {
            matches!(
                issue.kind,
                LayoutIssueKind::ContentOverflow { .. }
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::InteractiveOffscreen
                    | LayoutIssueKind::TextOverflow
            )
        })
}

/// The first of some titles, longest first, that the top bar has room for.
///
/// The bar has one line and ends a longer title in dots, which on a page of
/// dates takes off the very part that says which one this is.
pub fn titled(
    metrics: &kobo_sdk::DisplayMetrics,
    titles: &[String],
    screen: impl Fn(&str) -> ScreenBuilder,
) -> ScreenBuilder {
    let last = titles.len().saturating_sub(1);
    let whole = titles[..last].iter().find_map(|title| {
        let drawn = screen(title);
        let layout = drawn
            .clone()
            .build()
            .layout_with(metrics, &Chrome::measuring(true));
        let is_whole = layout.nodes.iter().any(|node| {
            node.kind == LayoutKind::TopBarTitle && node.text_lines == [title.as_str()]
        });
        is_whole.then_some(drawn)
    });
    whole.unwrap_or_else(|| screen(titles.last().map_or("", String::as_str)))
}
