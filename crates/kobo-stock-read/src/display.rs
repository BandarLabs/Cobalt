//! The stock reader's display options: how often the panel is cleaned with
//! a full refresh, which way up the page is held, dark mode, and the colour
//! panel's rainbow.
//!
//! The reader's for every book, so an application keeps them as the number
//! [`Display::bits`] gives and hands them to each book opened. Shared with
//! the comic reader, which offers the same screen.

use kobo_sdk::{Screen, ScreenBuilder};
use kobo_ui::{Glyph, Orientation};

/// Opens the display screen.
pub const OPEN: &str = "reader-display";
/// One fewer page between full refreshes.
pub const FEWER: &str = "reader-display-fewer";
/// One more page between full refreshes.
pub const MORE: &str = "reader-display-more";
/// A full refresh at the start of each chapter, or not.
pub const CHAPTER: &str = "reader-display-chapter";
/// One per way of holding the reader, suffixed with its place in
/// [`Hold::ALL`].
pub const HOLD: &str = "reader-display-hold-";
/// Auto-rotate on, or off holding the page the way it is drawn now.
pub const AUTO_ROTATE: &str = "reader-display-auto-rotate";
/// Dark mode, or not.
pub const DARK: &str = "reader-display-dark";
/// The colour panel's rainbow taken out of pictures, or not.
pub const SOFTEN: &str = "reader-display-soften";

/// The most pages between full refreshes the stepper offers.
pub const MOST_PAGES: u8 = 20;

/// Which way up the page is drawn.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Hold {
    /// The way the reader is held, as its sensor says.
    #[default]
    Auto,
    Portrait,
    Landscape,
}

impl Hold {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Portrait, Self::Landscape];

    /// The orientation to draw in, given how the reader is held, if known.
    #[must_use]
    pub fn orientation(self, held: Option<Orientation>) -> Orientation {
        match self {
            Self::Auto => held.unwrap_or(Orientation::Portrait),
            Self::Portrait => Orientation::Portrait,
            Self::Landscape => Orientation::Landscape,
        }
    }
}

/// The display options, kept as one number.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Display {
    /// Pages between full refreshes; none at all at zero.
    pub every: u8,
    /// A full refresh at the start of each chapter as well.
    pub chapter: bool,
    pub hold: Hold,
    pub dark: bool,
    /// Pictures run through the filter that takes out the rainbow a colour
    /// panel makes of fine grey detail.
    pub soften: bool,
}

impl Display {
    /// As one number: pages in bits 0 to 4, chapters bit 5, the hold bits 6
    /// and 7, dark bit 8 and the rainbow bit 9.
    #[must_use]
    pub fn bits(self) -> u16 {
        let hold = Hold::ALL
            .iter()
            .position(|one| *one == self.hold)
            .unwrap_or(0);
        u16::from(self.every.min(MOST_PAGES))
            | (u16::from(self.chapter) << 5)
            | (u16::try_from(hold).unwrap_or(0) << 6)
            | (u16::from(self.dark) << 8)
            | (u16::from(self.soften) << 9)
    }

    #[must_use]
    pub fn from_bits(bits: u16) -> Self {
        Self {
            every: u8::try_from(bits & 31).unwrap_or(0).min(MOST_PAGES),
            chapter: bits & (1 << 5) != 0,
            hold: Hold::ALL
                .get(usize::from((bits >> 6) & 3))
                .copied()
                .unwrap_or_default(),
            dark: bits & (1 << 8) != 0,
            soften: bits & (1 << 9) != 0,
        }
    }
}

/// Every action name the screen can send, for an application resolving one.
#[must_use]
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = [OPEN, FEWER, MORE, CHAPTER, AUTO_ROTATE, DARK, SOFTEN]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    names.extend((0..Hold::ALL.len()).map(|index| format!("{HOLD}{index}")));
    names
}

/// The options after the action `name`, or `None` when it is not one of
/// this screen's. [`OPEN`] is the caller's to answer.
#[must_use]
pub fn apply(display: Display, name: &str) -> Option<Display> {
    let mut display = display;
    match name {
        FEWER => display.every = display.every.saturating_sub(1),
        MORE => display.every = (display.every + 1).min(MOST_PAGES),
        CHAPTER => display.chapter = !display.chapter,
        DARK => display.dark = !display.dark,
        SOFTEN => display.soften = !display.soften,
        // Without the panel to say which way the page is drawn, portrait.
        AUTO_ROTATE => display = auto_rotate(display, Orientation::Portrait),
        _ => {
            let index = name.strip_prefix(HOLD)?.parse::<usize>().ok()?;
            display.hold = *Hold::ALL.get(index)?;
        }
    }
    Some(display)
}

/// The options with auto-rotate switched: on, or off holding the page the
/// way it is `showing`, so turning it off never turns the page.
#[must_use]
pub fn auto_rotate(display: Display, showing: Orientation) -> Display {
    let hold = match (display.hold, showing) {
        (Hold::Auto, Orientation::Landscape) => Hold::Landscape,
        (Hold::Auto, Orientation::Portrait) => Hold::Portrait,
        _ => Hold::Auto,
    };
    Display { hold, ..display }
}

/// Auto-rotate and the way up, for a menu over the page: a switch, and the
/// two ways the page can be drawn, the one `showing` chosen. Choosing one
/// holds the page that way and turns auto-rotate off.
#[must_use]
pub fn rotation(panel: ScreenBuilder, display: Display, showing: Orientation) -> ScreenBuilder {
    panel
        .toggle(
            AUTO_ROTATE,
            "Auto-rotate",
            "Turns the page when the reader is turned.",
            display.hold == Hold::Auto,
        )
        .segmented(
            usize::from(showing == Orientation::Landscape),
            [
                (format!("{HOLD}1"), "Portrait"),
                (format!("{HOLD}2"), "Landscape"),
            ],
        )
}

/// The display screen, under a bar titled `title`. Back is the way out. The
/// rainbow is offered only on a `colour` panel, the only one that makes it.
#[must_use]
/// `short` is a panel with little height to spare, on its side or at a large
/// interface size: each setting there is said without the line under it.
pub fn screen(id: &str, display: Display, colour: bool, short: bool) -> Screen {
    let about = |line: &'static str| if short { "" } else { line };
    let hold = Hold::ALL.iter().position(|one| *one == display.hold);
    let every = match display.every {
        0 => "Off".to_owned(),
        1 => "Every page".to_owned(),
        pages => format!("Every {pages} pages"),
    };
    let mut screen = ScreenBuilder::new(id)
        // Named in the bar rather than under it: a heading under the bar
        // cost the last row of the panel on a reader on its side.
        .top_bar("Display")
        .section("Full refresh")
        .stepper(every, FEWER, Glyph::Minus, MORE, Glyph::Plus)
        .stepper_ends(display.every > 0, display.every < MOST_PAGES)
        .toggle(
            CHAPTER,
            "At each new chapter",
            about("Clears what earlier pages left behind as a chapter starts."),
            display.chapter,
        )
        .section("Orientation")
        .segmented(
            hold.unwrap_or(0),
            ["Auto", "Portrait", "Landscape"]
                .iter()
                .enumerate()
                .map(|(index, label)| (format!("{HOLD}{index}"), *label)),
        );
    // The two settings under it say what they are, and on a short panel the
    // heading's line is the room the last of them needs.
    if !short {
        screen = screen.section("Appearance");
    }
    screen = screen.toggle(
        DARK,
        "Dark mode",
        about("Light words on a dark page."),
        display.dark,
    );
    if colour {
        screen = screen.toggle(
            SOFTEN,
            "Reduce rainbow effect",
            about(
                "Softens the fine grey detail in pictures that the colour screen shows as rainbows.",
            ),
            display.soften,
        );
    }
    screen.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_survives_its_number_and_each_action_changes_one() {
        let mut display = Display::default();
        for name in [MORE, MORE, CHAPTER, DARK, SOFTEN, &format!("{HOLD}2")] {
            display = apply(display, name).expect("one of the screen's");
        }
        assert_eq!(
            display,
            Display {
                every: 2,
                chapter: true,
                hold: Hold::Landscape,
                dark: true,
                soften: true,
            }
        );
        assert_eq!(Display::from_bits(display.bits()), display);
        assert_eq!(apply(display, FEWER).map(|d| d.every), Some(1));
        assert_eq!(apply(display, "reader-forward"), None);
        assert_eq!(apply(display, &format!("{HOLD}7")), None);
        for name in names().iter().filter(|name| *name != OPEN) {
            assert!(apply(display, name).is_some(), "{name} is not answered");
        }
        let most = Display {
            every: MOST_PAGES,
            ..Display::default()
        };
        assert_eq!(apply(most, MORE), Some(most));
        // Switched off, auto-rotate holds the page the way it is drawn.
        let auto = Display::default();
        assert_eq!(
            auto_rotate(auto, Orientation::Landscape).hold,
            Hold::Landscape
        );
        assert_eq!(
            auto_rotate(auto, Orientation::Portrait).hold,
            Hold::Portrait
        );
        let held = auto_rotate(auto, Orientation::Landscape);
        assert_eq!(auto_rotate(held, Orientation::Landscape).hold, Hold::Auto);
    }

    #[test]
    fn the_display_screen_fits_the_panel_at_every_text_size() {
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
                        &screen(
                            "reader-display",
                            Display::default(),
                            true,
                            crate::short_panel(&panel),
                        ),
                        &panel
                    ),
                    "the display screen ran off the panel at {}%",
                    scale.percent()
                );
            }
        }
    }
}
