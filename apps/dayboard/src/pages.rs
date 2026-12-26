//! Settings screens that turn a page when they do not fit.
//!
//! The largest text sizes leave a six inch panel room for about four rows. A
//! screen is given here as a list of pieces that must stay whole, and comes
//! back cut where the panel is full.

use kobo_sdk::{Chrome, Context, Glyph, LayoutIssueKind, Orientation, Screen, ScreenBuilder};

pub const PREVIOUS: &str = "page-previous";
pub const NEXT: &str = "page-next";

/// One piece of a screen that is never cut across two pages.
pub enum Piece {
    /// A row that opens something. Rows that follow each other on a page are
    /// drawn as one list.
    Row {
        action: &'static str,
        title: &'static str,
        now: String,
        glyph: Glyph,
    },
    /// A title for the pieces after it, which never ends a page.
    Section(&'static str),
    /// Anything else, such as a heading with the control under it.
    Whole(Box<dyn Fn(ScreenBuilder) -> ScreenBuilder>),
}

pub fn piece(build: impl Fn(ScreenBuilder) -> ScreenBuilder + 'static) -> Piece {
    Piece::Whole(Box::new(build))
}

/// The pieces added to a screen, in order.
fn add(mut screen: ScreenBuilder, pieces: &[Piece]) -> ScreenBuilder {
    let mut rows = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Row {
                action,
                title,
                now,
                glyph,
            } => rows.push((*action, *title, now.clone(), *glyph)),
            Piece::Section(title) => {
                if !rows.is_empty() {
                    screen = screen.rows(std::mem::take(&mut rows));
                }
                screen = screen.section(*title);
            }
            Piece::Whole(build) => {
                if !rows.is_empty() {
                    screen = screen.rows(std::mem::take(&mut rows));
                }
                screen = build(screen);
            }
        }
    }
    if rows.is_empty() {
        screen
    } else {
        screen.rows(rows)
    }
}

/// The page asked for, that page's number, and how many there are.
pub fn paged(
    context: &Context,
    orientation: Orientation,
    base: &ScreenBuilder,
    pieces: &[Piece],
    page: usize,
) -> (Screen, usize, usize) {
    let metrics = context.metrics().oriented(orientation);
    let build = |from: usize, to: usize, place: Option<(usize, usize)>| {
        let mut screen = add(base.clone(), &pieces[from..to]);
        if let Some((page, of)) = place {
            screen = screen
                .page_turns(PREVIOUS, NEXT)
                .page_position(count(page + 1), count(of));
        }
        screen.build()
    };
    let fits = |screen: &Screen| {
        !screen
            .diagnostics(&metrics, &Chrome::measuring(true))
            .issues
            .iter()
            .any(|issue| {
                matches!(
                    issue.kind,
                    LayoutIssueKind::ContentOverflow { .. }
                        | LayoutIssueKind::Clipped
                        | LayoutIssueKind::InteractiveOffscreen
                        | LayoutIssueKind::TextOverflow
                        | LayoutIssueKind::TouchTargetTooSmall { .. }
                )
            })
    };
    let whole = build(0, pieces.len(), None);
    if pieces.len() < 2 || fits(&whole) {
        return (whole, 0, 1);
    }
    let mut starts = vec![0];
    let mut from = 0;
    for to in 1..pieces.len() {
        if !fits(&build(from, to + 1, Some((0, 2)))) {
            let titled = to - from > 1 && matches!(pieces[to - 1], Piece::Section(_));
            from = if titled { to - 1 } else { to };
            starts.push(from);
        }
    }
    let page = page.min(starts.len() - 1);
    let end = starts.get(page + 1).copied().unwrap_or(pieces.len());
    (
        build(starts[page], end, Some((page, starts.len()))),
        page,
        starts.len(),
    )
}

fn count(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}
