//! Going to a place in the book that is not next to this one.
//!
//! # Why a stepper and a number, and nothing dragged
//!
//! The control every other reader gives this is a slider, and a slider is a
//! thing dragged under a finger while the page follows it. This panel repaints
//! a few times a second at best, so the page cannot follow, and a thumb moved
//! across it lands a chapter away from where it was meant to. What works on it
//! is a tap that moves a known amount and says where that is: a tenth of the
//! book at a time, with the page it comes to written beside it. A reader who
//! knows the page they want presses it, on ten digits.
//!
//! # Why the digits are on the screen
//!
//! A page number used to be typed on a second screen, on the keyboard every
//! field uses: four rows of keys of which ten were wanted, the digits in a
//! strip along the top and the brackets and the ampersand under them. It was
//! two taps away from the stepper and looked like filling in a form. A page
//! number is at most four digits, so the ten keys it can be made of stand
//! under the stepper, laid out as a telephone lays them, and the stepper's own
//! line says the number as it is pressed. There is one screen, one line that
//! says where the reader would go, and two ways to change it.
//!
//! # Why a page is all that is asked for
//!
//! A page number is not a place and nothing here keeps one. It is asked for
//! because it is what a reader has in their head, turned at once into the
//! block that page opens with, and the block is what is gone to and kept. The
//! same number typed after the type has been made larger is a different
//! block, which is correct: it is the page the reader can see the count of.

use kobo_sdk::{Screen, ScreenBuilder};
use kobo_ui::{DisplayMetrics, Face, Glyph};

use crate::{action, Chrome, Outcome, Reader};

/// How far one tap of the stepper moves through the book, out of a hundred.
///
/// A tenth. Finer than that is more taps than a reader will make on a panel
/// that flashes at each one, and what is left to do after the nearest tenth
/// is a few page turns or a pressed number.
const NOTCH: usize = 10;

/// Where a reader is thinking of going, before they have gone.
#[derive(Clone, Debug, Default)]
pub(crate) struct GoTo {
    /// How far through the book the stepper stands, out of a hundred. `None`
    /// until it has been moved, when it stands wherever the reader is.
    notch: Option<usize>,
    /// The digits pressed so far, first pressed first. Empty when the place
    /// to go is the stepper's.
    typed: String,
}

impl GoTo {
    /// Forgets the digits and where the stepper stood, so the next time the
    /// screen is opened it starts from where the reader is.
    pub(crate) fn put_away(&mut self) {
        self.notch = None;
        self.typed.clear();
    }
}

/// Where the screen would take the reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Aim {
    /// A page of the book, counted from zero.
    Page(usize),
    /// The digits pressed are not a page this book has.
    Nowhere,
}

impl Reader {
    /// The last page, counted from zero, which is where a hundred percent is.
    fn last_page(&self) -> usize {
        self.pages.len().saturating_sub(1)
    }

    /// How far through the book a page is, out of a hundred.
    fn percent_at(&self, page: usize) -> usize {
        match self.last_page() {
            0 => 0,
            last => (page.min(last) * 100 + last / 2) / last,
        }
    }

    /// The page a percentage of the way through the book falls on, counted
    /// from zero.
    fn page_at(&self, percent: usize) -> usize {
        (percent.min(100) * self.last_page() + 50) / 100
    }

    /// Where the pressed digits and the stepper between them point.
    ///
    /// The digits when any have been pressed, because pressing one is the
    /// later and the more exact thing to have said. Otherwise the stepper's
    /// page, which is the page the reader is on until it is moved, rather
    /// than the page its percentage rounds to, so opening this screen and
    /// going nowhere is never offered as somewhere to go.
    fn aim(&self) -> Aim {
        if !self.go_to.typed.is_empty() {
            return match self.go_to.typed.parse::<usize>() {
                Ok(page) if (1..=self.pages.len()).contains(&page) => Aim::Page(page - 1),
                _ => Aim::Nowhere,
            };
        }
        Aim::Page(
            self.go_to
                .notch
                .map_or(self.page, |notch| self.page_at(notch)),
        )
    }

    /// How far through the book the place to go is, which is where the
    /// stepper's track stands and where its next tap moves from.
    fn notch(&self) -> usize {
        match (self.aim(), self.go_to.notch) {
            (Aim::Page(page), _) if !self.go_to.typed.is_empty() => self.percent_at(page),
            (_, Some(notch)) => notch,
            _ => self.percent_at(self.page),
        }
    }

    /// The most digits a page number of this book has.
    fn digits(&self) -> usize {
        self.pages.len().max(1).to_string().len()
    }

    /// Applies one of the go-to screen's own actions.
    pub(crate) fn go_to_action(&mut self, name: &str, panel: &DisplayMetrics) -> Outcome {
        match name {
            action::GO_TO => {
                self.set_chrome(Chrome::GoTo, panel);
                Outcome::Repaint
            }
            action::GO_TO_LESS | action::GO_TO_MORE => {
                // From a place between two notches the first tap goes to the
                // nearer one in that direction, not a whole tenth past it.
                // From a pressed number it moves on from that page, and the
                // digits give way to the stepper.
                let at = self.notch();
                let next = if name == action::GO_TO_MORE {
                    (at / NOTCH + 1) * NOTCH
                } else {
                    at.saturating_sub(1) / NOTCH * NOTCH
                };
                self.go_to.notch = Some(next.min(100));
                self.go_to.typed.clear();
                Outcome::Repaint
            }
            action::GO_TO_DELETE => {
                self.go_to.typed.pop();
                Outcome::Repaint
            }
            action::GO_TO_GO => match self.aim() {
                Aim::Page(page) => self.go_to_page(page, panel),
                // The line above the keys already says what the pages are.
                Aim::Nowhere => Outcome::Repaint,
            },
            _ => match name
                .strip_prefix(action::GO_TO_DIGIT)
                .and_then(|digit| digit.parse::<u8>().ok())
                .filter(|digit| *digit <= 9)
            {
                Some(digit) => {
                    self.press(digit);
                    Outcome::Repaint
                }
                None => Outcome::Elsewhere,
            },
        }
    }

    /// Takes one pressed digit.
    ///
    /// No page begins with a nought, so one pressed first is not kept. A
    /// digit past the length of the book's last page starts the number
    /// again, since a reader who has pressed three digits of a three-digit
    /// book and presses a fourth is pressing a new number, not a longer one.
    fn press(&mut self, digit: u8) {
        if self.go_to.typed.len() >= self.digits() {
            self.go_to.typed.clear();
        }
        if digit == 0 && self.go_to.typed.is_empty() {
            return;
        }
        self.go_to.typed.push(char::from(b'0' + digit));
    }

    /// Turns to a page counted from zero, leaving a way back to this one.
    fn go_to_page(&mut self, page: usize, panel: &DisplayMetrics) -> Outcome {
        let page = page.min(self.last_page());
        if page != self.page {
            self.leave_a_way_back();
            self.found = None;
            self.page = page;
            self.remember_position();
        }
        self.set_chrome(Chrome::Hidden, panel);
        Outcome::Save
    }

    /// The names of the digit keys, for whatever turns a tap back into one.
    pub(crate) fn go_to_keys() -> impl Iterator<Item = String> {
        (0..=9).map(|digit| format!("{}{digit}", action::GO_TO_DIGIT))
    }

    /// The place to go, the two ways to change it, and the way there.
    pub(crate) fn go_to_screen(&self, title: &str) -> Screen {
        let pages = self.pages.len();
        let aim = self.aim();
        // One line under the heading, and it never moves: where the reader
        // is, or, when the digits pressed are no page of this book, what the
        // pages are. A notice that appeared over the keys would push every
        // one of them down under the finger that was pressing them.
        let standing = match aim {
            Aim::Page(_) => format!("You are on page {} of {pages}.", self.page + 1),
            Aim::Nowhere => format!("The pages run from 1 to {pages}."),
        };
        let line = match aim {
            Aim::Page(page) => format!("Page {} of {pages}", page + 1),
            Aim::Nowhere => format!("Page {}", self.go_to.typed),
        };
        let notch = self.notch();
        // Marked when pressing it would turn the page. On the page already
        // open, and on a number the book does not have, it is drawn plain.
        let turns = matches!(aim, Aim::Page(page) if page != self.page);
        let key = |digit: u8| {
            (
                format!("{}{digit}", action::GO_TO_DIGIT),
                digit.to_string(),
                false,
            )
        };
        let mut keys: Vec<(String, String, bool)> = (1..=9).map(key).collect();
        keys.push((action::GO_TO_DELETE.to_owned(), "Delete".to_owned(), false));
        keys.push(key(0));
        keys.push((action::GO_TO_GO.to_owned(), "Go".to_owned(), turns));
        ScreenBuilder::new("reader-go-to")
            .reading(true)
            .top_bar(kobo_ui::drawable_in(title, Face::Text))
            .heading("Go to page")
            .secondary(standing)
            .stepper(
                line,
                action::GO_TO_LESS,
                Glyph::Minus,
                action::GO_TO_MORE,
                Glyph::Plus,
            )
            .stepper_ends(notch > 0, notch < 100)
            .stepper_track(u8::try_from(notch).unwrap_or(100))
            .grid_with_selection(3, false, keys)
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;
    use kobo_doc::{Block, Document};
    use kobo_ui::Node;

    fn panel() -> DisplayMetrics {
        DisplayMetrics::default()
    }

    /// A book long enough that a tenth of it is several pages.
    fn book() -> Reader {
        let document = Document {
            blocks: (0..400)
                .map(|n| {
                    Block::Paragraph(format!(
                        "Line {n} of a letter that runs on for page after page about the river."
                    ))
                })
                .collect(),
            ..Document::default()
        };
        Reader::open(document, Memory::default(), &panel())
    }

    /// What the stepper's line reads, and whether Go is marked as live.
    fn stepper(reader: &Reader) -> (String, bool) {
        let screen = reader.screen("A Letter");
        let label = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Stepper { label, .. } => Some(label.clone()),
                _ => None,
            })
            .expect("the go-to screen has a stepper");
        let live = screen.nodes.iter().any(|node| match node {
            Node::Grid { cells, .. } => {
                cells.iter().any(|cell| cell.label == "Go" && cell.selected)
            }
            _ => false,
        });
        (label, live)
    }

    /// The line under the heading.
    fn standing(reader: &Reader) -> String {
        reader
            .screen("A Letter")
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Secondary { text, .. } => Some(text.clone()),
                _ => None,
            })
            .expect("the go-to screen says where the reader is")
    }

    fn press(reader: &mut Reader, digits: &str) {
        for digit in digits.chars() {
            let name = format!("{}{digit}", action::GO_TO_DIGIT);
            assert_eq!(
                reader.act_on(kobo_sdk::action_id(&name), &panel()),
                Outcome::Repaint,
                "the {digit} key did not answer"
            );
        }
    }

    #[test]
    fn the_controls_say_the_place_on_the_line_that_leads_to_changing_it() {
        let mut reader = book();
        reader.act(action::CONTROLS, &panel());
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(action::GO_TO), &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.chrome(), Chrome::GoTo);
    }

    #[test]
    fn the_screen_opens_on_the_page_being_read_and_offers_nowhere_until_something_is_changed() {
        let mut reader = book();
        let pages = reader.page_count();
        for _ in 0..3 {
            reader.act(action::FORWARD, &panel());
        }
        reader.act(action::GO_TO, &panel());
        let (label, live) = stepper(&reader);
        assert_eq!(label, format!("Page 4 of {pages}"));
        assert!(
            !live,
            "the page already open was offered as somewhere to go"
        );
        assert_eq!(standing(&reader), format!("You are on page 4 of {pages}."));
    }

    #[test]
    fn each_tap_of_the_stepper_moves_to_the_next_tenth_and_names_the_page_it_falls_on() {
        let mut reader = book();
        let pages = reader.page_count();
        reader.act(action::FORWARD, &panel());
        assert!(
            (1..10).contains(&reader.percent_at(1)),
            "the second page is between the start and the first tenth"
        );
        reader.act(action::GO_TO, &panel());
        // From between two tenths, the first tap goes to the nearer one.
        reader.act(action::GO_TO_MORE, &panel());
        let (label, live) = stepper(&reader);
        let tenth = (10 * (pages - 1) + 50) / 100 + 1;
        assert_eq!(label, format!("Page {tenth} of {pages}"));
        assert!(live);
        reader.act(action::GO_TO_LESS, &panel());
        assert_eq!(stepper(&reader).0, format!("Page 1 of {pages}"));
        reader.act(action::GO_TO_LESS, &panel());
        assert_eq!(
            stepper(&reader).0,
            format!("Page 1 of {pages}"),
            "it stops at the start"
        );
        for _ in 0..12 {
            reader.act(action::GO_TO_MORE, &panel());
        }
        assert_eq!(
            stepper(&reader).0,
            format!("Page {pages} of {pages}"),
            "and at the end"
        );
    }

    #[test]
    fn going_turns_to_the_page_named_and_back_returns_to_the_page_left() {
        let mut reader = book();
        reader.act(action::FORWARD, &panel());
        let left = reader.page_number();
        reader.act(action::GO_TO, &panel());
        for _ in 0..5 {
            reader.act(action::GO_TO_MORE, &panel());
        }
        let (label, _) = stepper(&reader);
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(action::GO_TO_GO), &panel()),
            Outcome::Save
        );
        assert_eq!(reader.chrome(), Chrome::Hidden);
        assert!(label.starts_with(&format!("Page {} of", reader.page_number())));
        assert_ne!(reader.page_number(), left);
        assert_eq!(
            reader.act_on(kobo_ui::ActionId::BACK, &panel()),
            Outcome::Save
        );
        assert_eq!(reader.page_number(), left);
    }

    #[test]
    fn the_screen_opens_afresh_each_time_rather_than_where_it_was_left() {
        let mut reader = book();
        let pages = reader.page_count();
        reader.act(action::GO_TO, &panel());
        reader.act(action::GO_TO_MORE, &panel());
        press(&mut reader, "7");
        reader.act(action::BOOK, &panel());
        reader.act(action::GO_TO, &panel());
        assert_eq!(stepper(&reader).0, format!("Page 1 of {pages}"));
    }

    #[test]
    fn a_page_pressed_on_the_digits_is_named_as_it_is_pressed_and_gone_to() {
        let mut reader = book();
        let pages = reader.page_count();
        assert!(pages >= 12, "the book is too short to press two digits");
        reader.act(action::GO_TO, &panel());
        press(&mut reader, "1");
        // One digit is already a page, and the line says which.
        assert_eq!(stepper(&reader), (format!("Page 1 of {pages}"), false));
        press(&mut reader, "2");
        assert_eq!(stepper(&reader), (format!("Page 12 of {pages}"), true));
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(action::GO_TO_GO), &panel()),
            Outcome::Save
        );
        assert_eq!(reader.page_number(), 12);
        assert_eq!(reader.chrome(), Chrome::Hidden);
    }

    #[test]
    fn a_number_the_book_does_not_have_is_said_not_to_be_a_page_and_goes_nowhere() {
        let mut reader = book();
        let pages = reader.page_count();
        assert!((10..99).contains(&pages), "the test wants a two-digit book");
        reader.act(action::GO_TO, &panel());
        press(&mut reader, "99");
        assert_eq!(stepper(&reader), ("Page 99".to_owned(), false));
        assert_eq!(
            standing(&reader),
            format!("The pages run from 1 to {pages}.")
        );
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(action::GO_TO_GO), &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.chrome(), Chrome::GoTo, "it stayed to be put right");
        assert_eq!(reader.page_number(), 1);
        // Delete takes the last digit off, and what is left is a page again.
        reader.act(action::GO_TO_DELETE, &panel());
        assert_eq!(stepper(&reader), (format!("Page 9 of {pages}"), true));
        assert_eq!(standing(&reader), format!("You are on page 1 of {pages}."));
    }

    #[test]
    fn a_nought_pressed_first_is_no_digit_and_a_digit_too_many_starts_the_number_again() {
        let mut reader = book();
        let pages = reader.page_count();
        assert!((10..99).contains(&pages), "the test wants a two-digit book");
        reader.act(action::GO_TO, &panel());
        press(&mut reader, "0");
        assert_eq!(
            stepper(&reader).0,
            format!("Page 1 of {pages}"),
            "still here"
        );
        press(&mut reader, "10");
        assert_eq!(stepper(&reader).0, format!("Page 10 of {pages}"));
        press(&mut reader, "3");
        assert_eq!(stepper(&reader).0, format!("Page 3 of {pages}"));
    }

    #[test]
    fn the_stepper_moves_on_from_a_pressed_page_and_the_digits_give_way_to_it() {
        let mut reader = book();
        let pages = reader.page_count();
        reader.act(action::GO_TO, &panel());
        press(&mut reader, "9");
        let from = reader.percent_at(8);
        reader.act(action::GO_TO_MORE, &panel());
        let next = (from / NOTCH + 1) * NOTCH;
        assert_eq!(
            stepper(&reader).0,
            format!("Page {} of {pages}", reader.page_at(next) + 1)
        );
        // And a digit after that is a new number, not one added to the page
        // the stepper named.
        press(&mut reader, "2");
        assert_eq!(stepper(&reader).0, format!("Page 2 of {pages}"));
    }

    #[test]
    fn the_page_keypad_keeps_full_tap_targets_around_the_unboxed_digits() {
        use kobo_ui::{CellStyle, LayoutKind};
        let panel = DisplayMetrics::for_panel(1072, 1448, 300, kobo_ui::TextScale::default());
        let mut reader = book();
        reader.restore(Memory::default(), &panel);
        reader.act(action::GO_TO, &panel);
        press(&mut reader, "2");
        let layout = reader
            .screen("A Letter")
            .layout_with(&panel, &kobo_ui::Chrome::with_back(true));
        for key in Reader::go_to_keys() {
            let action = kobo_sdk::action_id(&key);
            let digit = layout
                .nodes
                .iter()
                .find(|node| node.kind == LayoutKind::Cell(action, CellStyle::Plain, false))
                .unwrap()
                .rect;
            assert!(digit.height >= panel.touch_target_minimum());
            for x in [digit.x + 1, digit.x + digit.width - 2] {
                assert_eq!(layout.hit_test(x, digit.y + digit.height / 2), Some(action));
            }
        }
        assert!(layout.nodes.iter().any(|node| node.kind
            == LayoutKind::Cell(
                kobo_sdk::action_id(action::GO_TO_GO),
                CellStyle::Plain,
                true
            )));
    }

    #[test]
    fn the_go_to_screen_fits_the_panel_and_every_control_on_it_answers_at_every_text_size() {
        for scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale: scale,
                ..panel()
            };
            let mut reader = book();
            reader.restore(Memory::default(), &metrics);
            reader.act(action::GO_TO, &metrics);
            reader.act(action::GO_TO_MORE, &metrics);
            assert!(
                crate::shows_whole(&reader.screen("A Letter"), &metrics),
                "the go-to screen ran off the panel at {}%",
                scale.percent()
            );
            let keys: Vec<String> = Reader::go_to_keys().collect();
            for name in [
                action::GO_TO_LESS,
                action::GO_TO_MORE,
                action::GO_TO_GO,
                action::GO_TO_DELETE,
            ]
            .into_iter()
            .chain(keys.iter().map(String::as_str))
            {
                assert_ne!(
                    reader.clone().act_on(kobo_sdk::action_id(name), &metrics),
                    Outcome::Elsewhere,
                    "{name} reached the screen and nothing answered it"
                );
            }
        }
    }
}
