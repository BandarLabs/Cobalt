//! The child's page: what is now, what is next, and one control.
//!
//! The page is drawn whole, not laid out as a list of blocks, because its two
//! pictures and three words have to be far larger than an interface sets
//! anything, and have to stand in the same places on every page. A child who
//! cannot read finds the picture where it was last time.
//!
//! It is always dark on light. The symbols are recognised by how they look,
//! and white on black they are different pictures.

use crate::canvas::{Area, Page};
use crate::lettering::{Lettering, Size};
use kobo_image::Picture;

/// One activity as it is drawn. The picture is missing while a photo is still
/// being read from the shelf.
pub struct Card<'a> {
    pub words: &'a str,
    pub picture: Option<&'a Picture>,
    pub change: bool,
}

/// What the page says.
pub struct Board<'a> {
    /// The two words over the pictures.
    pub over: (&'a str, &'a str),
    pub now: Card<'a>,
    /// Absent for a child shown one picture at a time, and at the end.
    pub next: Option<Card<'a>>,
    /// Absent once everything is done, because nothing is left to be done.
    pub done: Option<&'a str>,
    pub reminder: Option<&'a str>,
}

/// The measures below are for a page 1072 by 1448, and are scaled by whichever
/// side of the panel is the tighter.
fn unit(size: (usize, usize)) -> f32 {
    (size.0 as f32 / 1072.0).min(size.1 as f32 / 1448.0)
}

const EDGE: f32 = 56.0;
/// The room under the control, where the reminder stands.
const FOOT: f32 = 84.0;
const CONTROL: f32 = 156.0;

/// Where the control is. It keeps its place whether or not there is a next
/// picture above it.
pub fn control(size: (usize, usize)) -> Area {
    let unit = unit(size);
    let (width, height) = (size.0 as f32, size.1 as f32);
    let bottom = height - FOOT * unit;
    Area::new(
        EDGE * unit,
        bottom - CONTROL * unit,
        width - EDGE * unit,
        bottom,
    )
}

/// Draws the page. `letters` belongs to a page of this size.
pub fn draw(size: (usize, usize), board: &Board<'_>, letters: &Lettering) -> Vec<u8> {
    let unit = unit(size);
    let mut page = Page::new(size.0, size.1);
    let control = control(size);
    let edge = EDGE * unit;
    let right = size.0 as f32 - edge;
    // Next takes a little under a third of the page. A single picture has
    // that room as well, but the mark for the end stays the usual size.
    let divide = if board.next.is_some() || board.done.is_none() {
        control.top - 408.0 * unit
    } else {
        control.top - 24.0 * unit
    };

    label(
        &mut page,
        letters,
        board.over.0,
        (edge, 108.0 * unit),
        right,
    );
    if board.now.change {
        change(&mut page, letters, (right, 108.0 * unit), unit);
    }
    // The words sit under the picture in at most two lines, and the picture
    // takes what they leave.
    let lines = letters.wrapped(board.now.words, Size::Words, right - edge, 2);
    let line = 92.0 * unit;
    let mut foot = divide - 40.0 * unit - line * (lines.len().saturating_sub(1)) as f32;
    let room = Area::new(edge, 148.0 * unit, right, foot - 100.0 * unit);
    if let Some(picture) = board.now.picture {
        page.place(picture, room);
    }
    let middle = f32::midpoint(edge, right);
    for text in &lines {
        letters.middle(&mut page, text, (middle, foot), Size::Words, 0);
        foot += line;
    }

    if let Some(next) = &board.next {
        page.block(
            Area::new(edge, divide, right, divide + (3.0 * unit).max(2.0)),
            0,
        );
        let base = divide + 80.0 * unit;
        label(&mut page, letters, board.over.1, (edge, base), right);
        if next.change {
            change(&mut page, letters, (right, base), unit);
        }
        let room = Area::new(
            edge,
            divide + 108.0 * unit,
            edge + 340.0 * unit,
            control.top - 28.0 * unit,
        );
        if let Some(picture) = next.picture {
            page.place(picture, room);
        }
        let left = room.right + 48.0 * unit;
        let lines = letters.wrapped(next.words, Size::Label, right - left, 3);
        let line = 72.0 * unit;
        let mut foot = f32::midpoint(room.top, room.bottom) + 20.0 * unit
            - line * (lines.len().saturating_sub(1)) as f32 / 2.0;
        for text in &lines {
            letters.left(&mut page, text, (left, foot), Size::Label, 0);
            foot += line;
        }
    }

    if let Some(word) = board.done {
        page.rounded(control, 20.0 * unit, 0);
        let foot = f32::midpoint(control.top, control.bottom) + 23.0 * unit;
        letters.middle(&mut page, word, (middle, foot), Size::Label, 255);
    }
    if let Some(words) = board.reminder {
        let foot = size.1 as f32 - 32.0 * unit;
        letters.middle(&mut page, words, (middle, foot), Size::Small, 68);
    }
    page.grey
}

fn label(page: &mut Page, letters: &Lettering, text: &str, at: (f32, f32), right: f32) {
    let text = letters.fitted(text, Size::Label, right - at.0);
    letters.left(page, &text, at, Size::Label, 0);
}

/// The word "Change", in a frame, against the right edge. A change is told in
/// a word and a shape, never by the look of the picture itself.
fn change(page: &mut Page, letters: &Lettering, at: (f32, f32), unit: f32) {
    let word = "Change";
    let wide = letters.width(word, Size::Label);
    let pad = 24.0 * unit;
    let frame = Area::new(
        at.0 - wide - 2.0 * pad,
        at.1 - 62.0 * unit,
        at.0,
        at.1 + 20.0 * unit,
    );
    let thick = (5.0 * unit).max(3.0);
    page.rounded(frame, 14.0 * unit, 0);
    page.rounded(frame.inside(thick), 14.0 * unit - thick, 255);
    letters.left(page, word, (frame.left + pad, at.1), Size::Label, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols;

    const SIZES: [(usize, usize); 4] = [(1072, 1448), (758, 1024), (1264, 1680), (1404, 1872)];

    fn card<'a>(words: &'a str, picture: &'a Picture) -> Card<'a> {
        Card {
            words,
            picture: Some(picture),
            change: false,
        }
    }

    fn inked(page: &[u8], wide: usize, area: Area) -> usize {
        let (left, right) = (area.left as usize, area.right as usize);
        (area.top as usize..area.bottom as usize)
            .map(|y| {
                page[y * wide + left..y * wide + right]
                    .iter()
                    .filter(|level| **level < 128)
                    .count()
            })
            .sum()
    }

    #[test]
    fn both_pictures_and_the_control_are_on_every_panel_and_reach_no_edge() {
        let toilet = symbols::picture(symbols::find("toilet").expect("toilet")).expect("a picture");
        let bus = symbols::picture(symbols::find("car").expect("car")).expect("a picture");
        for size in SIZES {
            let letters = Lettering::new(size);
            let board = Board {
                over: ("Now", "Next"),
                now: card("Toilet", &toilet),
                next: Some(card("Car", &bus)),
                done: Some("Done"),
                reminder: Some("Hold the picture to change the day."),
            };
            let page = draw(size, &board, &letters);
            assert_eq!(page.len(), size.0 * size.1);
            let (wide, high) = (size.0 as f32, size.1 as f32);
            let now = Area::new(60.0, high * 0.1, wide - 60.0, high * 0.45);
            let next = Area::new(60.0, high * 0.62, wide * 0.3, high * 0.8);
            assert!(inked(&page, size.0, now) > 5_000, "{size:?}");
            assert!(inked(&page, size.0, next) > 1_000, "{size:?}");
            let control = control(size);
            assert!(inked(&page, size.0, control) > (control.width() * 60.0) as usize);
            // Paper all the way round.
            let margin = |y: usize| page[y * size.0..(y + 1) * size.0].iter().all(|p| *p == 255);
            assert!(margin(0) && margin(size.1 - 1), "{size:?}");
            for y in 0..size.1 {
                assert_eq!((page[y * size.0], page[(y + 1) * size.0 - 1]), (255, 255));
            }
        }
    }

    #[test]
    fn the_control_keeps_its_place_and_goes_when_there_is_nothing_to_do() {
        let end = symbols::picture(symbols::finished()).expect("a picture");
        let size = SIZES[0];
        let letters = Lettering::new(size);
        let board = Board {
            over: ("Now", "Next"),
            now: card("Finished", &end),
            next: None,
            done: None,
            reminder: None,
        };
        let page = draw(size, &board, &letters);
        assert_eq!(inked(&page, size.0, control(size)), 0);
    }

    #[test]
    fn a_change_is_marked_in_a_word_beside_the_label() {
        let picture = symbols::picture(0).expect("a picture");
        let size = SIZES[0];
        let letters = Lettering::new(size);
        let mut board = Board {
            over: ("Now", "Next"),
            now: card("Wake up", &picture),
            next: None,
            done: Some("Done"),
            reminder: None,
        };
        let corner = Area::new(720.0, 30.0, 1040.0, 140.0);
        assert_eq!(inked(&draw(size, &board, &letters), size.0, corner), 0);
        board.now.change = true;
        assert!(inked(&draw(size, &board, &letters), size.0, corner) > 500);
    }

    #[test]
    fn the_control_is_an_easy_target_for_a_small_hand() {
        for (size, density) in [(SIZES[0], 300.0), (SIZES[1], 212.0), (SIZES[2], 300.0)] {
            let control = control(size);
            assert!(control.height() / density * 25.4 > 11.0, "{size:?}");
            assert!(control.width() / density * 25.4 > 75.0, "{size:?}");
        }
    }
}
