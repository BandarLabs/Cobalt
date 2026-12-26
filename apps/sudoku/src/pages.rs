//! The page furniture both kinds of puzzle share, so that somebody who knows
//! one of them already knows where everything is in the other.
use kobo_sdk::game as chrome;
use kobo_sdk::{BandAlign, DisplayMetrics, Screen, ScreenBuilder, SlotWidth};

pub type BuildSlot<'a> = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder + 'a>;

/// The way from the killer board to the classic one, and what it is called.
pub const CLASSIC: (&str, &str) = ("open-classic", "Classic Sudoku");
/// The way from the classic board to the killer one.
pub const KILLER: (&str, &str) = ("open-killer", "Killer Sudoku");

pub const HELP_PREVIOUS: &str = "help-previous";
pub const HELP_NEXT: &str = "help-next";

/// A page that is a step away from the board, so Back returns to it.
pub fn away(title: &str) -> ScreenBuilder {
    ScreenBuilder::new("sudoku").top_bar(title).owns_back(true)
}

/// The words over a board, with the other kind of puzzle against the right
/// margin.
///
/// It stands on the board itself rather than on a page of its own in front,
/// because a page in front would be one more tap before every game for the
/// people who only ever play one kind.
pub fn beside_other(
    screen: ScreenBuilder,
    metrics: &DisplayMetrics,
    other: (&str, &str),
    words: impl FnOnce(ScreenBuilder) -> ScreenBuilder,
) -> ScreenBuilder {
    // As wide as the word itself. The runtime measures one as if it had a
    // button's room round it, which would leave it short of the margin.
    let word = kobo_ui::with_text_scale(metrics.text_scale, || {
        kobo_ui::measure_text(other.1, kobo_ui::FontSize::Body).0
    });
    let tenths = word * 254 / metrics.pixels_per_inch.max(1) + 1;
    let slots: [(SlotWidth, BuildSlot<'_>); 2] = [
        (SlotWidth::Fill, Box::new(words)),
        (
            u16::try_from(tenths).map_or(SlotWidth::Natural, SlotWidth::Fixed),
            Box::new(|slot| slot.inline_action(other.0, other.1)),
        ),
    ];
    screen.band(BandAlign::Middle, slots)
}

pub fn restart(title: &str, explain: &str) -> Screen {
    away(title)
        .heading("Restart puzzle?")
        .text(explain)
        .divider()
        .action_pair(
            ("confirm-restart", "Restart puzzle"),
            ("play", "Keep playing"),
        )
        .build()
}

pub fn rules(pages: &[Vec<String>], page: usize) -> Screen {
    let current = page.min(pages.len().saturating_sub(1));
    let screen = away(chrome::RULES_LABEL)
        .page_position(
            u16::try_from(current + 1).expect("bounded help"),
            u16::try_from(pages.len()).expect("bounded help"),
        )
        .action_bar([(HELP_PREVIOUS, "Previous"), (HELP_NEXT, "Next")]);
    let words = pages.get(current).into_iter().flatten();
    words.fold(screen, ScreenBuilder::text).build()
}
