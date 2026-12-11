//! The stock reader's page-turn settings: where a tap turns the page,
//! whether taps and swipes do, and which way the page keys go.
//!
//! The choice is the reader's for every book and comic, so an application
//! keeps it, one byte of [`TurnStyle::bits`], and gives it to each one opened.
//! Shared with the comic reader, which offers the same screen.

use kobo_sdk::{Screen, ScreenBuilder};
use kobo_ui::{TapZones, TurnBy, TurnStyle};

/// Opens the page-turn screen.
pub const OPEN: &str = "reader-turns";
/// One per tap-zone layout, suffixed with its place in [`TurnStyle::ZONES`].
pub const ZONES: &str = "reader-turn-zones-";
/// One per way of turning, suffixed with its place in [`TurnStyle::BY`].
pub const BY: &str = "reader-turn-by-";
/// Swaps the page keys.
pub const KEYS: &str = "reader-turn-keys";

const ZONE_LABELS: [&str; 4] = ["Standard", "Left hand", "Top/bottom", "Forward"];
const BY_LABELS: [&str; 3] = ["Tap & swipe", "Tap", "Swipe"];

/// Every action name the screen can send, for an application resolving one.
#[must_use]
pub fn names() -> Vec<String> {
    let mut names = vec![OPEN.to_owned(), KEYS.to_owned()];
    names.extend((0..TurnStyle::ZONES.len()).map(|index| format!("{ZONES}{index}")));
    names.extend((0..TurnStyle::BY.len()).map(|index| format!("{BY}{index}")));
    names
}

/// The settings after the action `name`, or `None` when it is not one of
/// this screen's. [`OPEN`] is the caller's to answer.
#[must_use]
pub fn apply(style: TurnStyle, name: &str) -> Option<TurnStyle> {
    let mut style = style;
    if name == KEYS {
        style.keys_swapped = !style.keys_swapped;
    } else if let Some(index) = name.strip_prefix(ZONES) {
        style.zones = *TurnStyle::ZONES.get(index.parse::<usize>().ok()?)?;
    } else if let Some(index) = name.strip_prefix(BY) {
        style.by = *TurnStyle::BY.get(index.parse::<usize>().ok()?)?;
    } else {
        return None;
    }
    Some(style)
}

/// What a tap does where, said under the layouts in words.
const fn described(zones: TapZones) -> &'static str {
    match zones {
        TapZones::Standard => "Tap the left of the page to go back and the right to go forward.",
        TapZones::LeftHanded => "Tap the right of the page to go back and the left to go forward.",
        TapZones::TopAndBottom => {
            "Tap the top of the page to go back and the bottom to go forward."
        }
        TapZones::ForwardAnywhere => {
            "Tap either side to go forward. Swipe right or press a page button to go back."
        }
    }
}

/// The page-turn screen, under a bar titled `title`. Back is the way out.
#[must_use]
/// `short` is a panel with little height to spare, on its side or at a large
/// interface size: the explanations are left off there.
pub fn screen(id: &str, style: TurnStyle, short: bool) -> Screen {
    let zone = TurnStyle::ZONES.iter().position(|one| *one == style.zones);
    let by = TurnStyle::BY.iter().position(|one| *one == style.by);
    let mut screen = ScreenBuilder::new(id)
        // Named in the bar rather than under it, for the room.
        .top_bar("Page turns")
        .section("Tap zones")
        .segmented(
            zone.unwrap_or(0),
            ZONE_LABELS
                .iter()
                .enumerate()
                .map(|(index, label)| (format!("{ZONES}{index}"), *label)),
        );
    if !short {
        screen = screen.secondary(format!(
            "{} The middle opens the menu.",
            described(style.zones)
        ));
    }
    screen = screen.section("Turn pages by").segmented(
        by.unwrap_or(0),
        BY_LABELS
            .iter()
            .enumerate()
            .map(|(index, label)| (format!("{BY}{index}"), *label)),
    );
    if style.by == TurnBy::Swipes && !short {
        screen = screen.secondary("Taps on the sides do nothing. Swipe left or right to turn.");
    }
    screen = screen.section("Page buttons").toggle(
        KEYS,
        "Swap page buttons",
        if short {
            ""
        } else {
            "The button that went forward goes back."
        },
        style.keys_swapped,
    );
    screen.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_on_the_screen_changes_what_it_says() {
        let mut style = TurnStyle::default();
        style = apply(style, &format!("{ZONES}2")).expect("a layout");
        assert_eq!(style.zones, TapZones::TopAndBottom);
        style = apply(style, &format!("{BY}1")).expect("a way");
        assert_eq!(style.by, TurnBy::Taps);
        style = apply(style, KEYS).expect("the keys");
        assert!(style.keys_swapped);
        assert_eq!(apply(style, &format!("{ZONES}9")), None);
        assert_eq!(apply(style, "reader-forward"), None);
        for name in names().iter().filter(|name| *name != OPEN) {
            assert!(apply(style, name).is_some(), "{name} is not answered");
        }
    }

    #[test]
    fn the_page_turn_screen_fits_the_panel_at_every_text_size() {
        let style = TurnStyle {
            by: TurnBy::Swipes,
            ..TurnStyle::default()
        };
        for scale in kobo_ui::TextScale::STEPS {
            for panel in [
                kobo_ui::DisplayMetrics::default(),
                kobo_ui::CLARA_BW_METRICS,
            ] {
                let panel = kobo_ui::DisplayMetrics {
                    text_scale: scale,
                    ..panel
                };
                assert!(
                    crate::shows_whole(
                        &screen("reader-turns", style, crate::short_panel(&panel)),
                        &panel
                    ),
                    "the page-turn screen ran off the panel at {}%",
                    scale.percent()
                );
            }
        }
    }
}
