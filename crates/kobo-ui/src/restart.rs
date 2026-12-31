//! The page a reader restarts on: Cobalt's element, as large as the panel is
//! wide. No status row or progress survives a restart, so nothing on it is
//! something that would have to change.
//!
//! It is made of flat squares, which every panel draws sharp, and it is the
//! same page whether the owner reads on paper or on ink.
use super::{
    draw_text_in, logo, measure_text_in, tone, typesetter, Accent, Appearance, DisplayMetrics,
    Drawing, Face, FontSize, Letters, Part, Rect, Room, Surface,
};

const TITLE: &str = "Restarting your Kobo";
const WAIT: &str = "Ready in about a minute. You don\u{2019}t need to press anything.";
const GREY: [u8; 3] = [34; 3];
const LIGHT: [u8; 3] = [255; 3];
/// The space under the words.
const FOOT: i32 = 118;

/// The logo's squares that make the element, without the square they stand in.
fn element() -> impl Iterator<Item = (i32, i32, i32, i32)> {
    logo::SQUARES
        .iter()
        .filter(|square| !square.4)
        .map(|&(x, y, width, height, _)| (x, y, width, height))
}

/// Where the element goes on a page `across` by `down` units, and how many
/// units ten of the logo's own come to. As wide as the page with a margin
/// round it, and never so deep it meets the words.
fn stand(across: i32, down: i32) -> (Part, i32) {
    let left = element().map(|part| part.0).min().unwrap_or(0);
    let top = element().map(|part| part.1).min().unwrap_or(0);
    let wide = element().map(|part| part.0 + part.2).max().unwrap_or(1) - left;
    let deep = element().map(|part| part.1 + part.3).max().unwrap_or(1) - top;
    let margin = across.min(down) * 8 / 100;
    let words = FOOT + 210;
    let tenths = ((across - 2 * margin) * 10 / wide).min((down - words - 2 * margin) * 10 / deep);
    let tenths = tenths.max(1);
    let part = Part::new(margin, margin, wide * tenths / 10, deep * tenths / 10);
    (part, tenths)
}

/// Draws the page over the whole of `surface`.
pub fn draw_restart(surface: &mut Surface, metrics: &DisplayMetrics, appearance: Appearance) {
    let whole = |pixels: usize| u32::try_from(pixels).unwrap_or(0);
    let room = Room {
        width: whole(surface.width),
        ..Room::on(metrics, whole(surface.height))
    };
    let colour = appearance == Appearance::Colour;
    let mut on = Drawing::on(room, colour);
    let ground = if colour {
        Accent::Cobalt.shades().strong
    } else {
        GREY
    };
    on.fill(Part::new(0, 0, on.across(), on.height() + 1), ground);
    let (part, tenths) = stand(on.across(), on.height());
    let left = element().map(|part| part.0).min().unwrap_or(0);
    let top = element().map(|part| part.1).min().unwrap_or(0);
    for (x, y, width, height) in element() {
        let at = |from: i32, units: i32| from + units * tenths / 10;
        let (x, y) = (x - left, y - top);
        let (from, above) = (at(part.x, x), at(part.y, y));
        let square = Part::new(
            from,
            above,
            at(part.x, x + width) - from,
            at(part.y, y + height) - above,
        );
        on.fill(square, LIGHT);
    }
    let lettered = typesetter().is_some();
    if lettered {
        words(&mut on, part.x);
    }
    *surface = on.into_surface();
    if !lettered {
        plain(surface);
    }
}

/// Each line whole and on one line, as large as it can be up to `most`.
fn fitting(on: &Drawing, words: &str, letters: Letters, most: i32, room: i32) -> i32 {
    (24..=most)
        .rev()
        .find(|&size| on.width(words, letters, size) <= room)
        .unwrap_or(24)
}

fn words(on: &mut Drawing, x: i32) {
    let room = on.across() - 2 * x;
    let large = 112.min(on.across() * 88 / 1072);
    let title = fitting(on, TITLE, Letters::Title, large, room);
    let small = fitting(on, WAIT, Letters::Plain, 40, room);
    let wait = on.height() - FOOT - small * 12 / 10;
    let above = wait - title * 13 / 10 - 20;
    on.words((x, above), TITLE, Letters::Title, title, LIGHT);
    on.words((x, wait), WAIT, Letters::Plain, small, LIGHT);
}

/// The same message where no typeface could be installed.
fn plain(surface: &mut Surface) {
    let (across, down) = (surface.width as i32, surface.height as i32);
    let (width, height) = measure_text_in(TITLE, FontSize::Body, Face::Text);
    let clip = Rect {
        x: 0,
        y: 0,
        width: across,
        height: down,
    };
    draw_text_in(
        surface,
        TITLE,
        (across - width) / 2,
        down * 9 / 10 - height,
        FontSize::Body,
        Face::Text,
        tone::PAPER,
        clip,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every panel a reader has, in units: a six inch one, a seven, an eight
    /// and a ten, then one held sideways.
    const PAGES: [(i32, i32); 5] = [
        (1072, 1448),
        (1264, 1680),
        (1440, 1920),
        (1855, 2473),
        (1448, 1072),
    ];

    #[test]
    fn the_element_is_whole_and_clear_of_the_words_on_every_panel() {
        for (across, down) in PAGES {
            let (part, _) = stand(across, down);
            assert!(part.x + part.width <= across - part.x, "{across}");
            assert!(part.y + part.height < down - FOOT - 180, "{across}");
            if down > across {
                assert!(part.width > across * 4 / 5, "{across}: {}", part.width);
            }
        }
    }

    #[test]
    fn the_page_is_cobalt_blue_where_there_is_colour_and_dark_grey_where_not() {
        let metrics = crate::CLARA_BW_METRICS;
        let mut surface = Surface::new(1072, 1448);
        draw_restart(&mut surface, &metrics, Appearance::Grey);
        assert!(surface.chroma.is_none());
        assert_eq!(surface.pixels[0], GREY[0]);
        assert!(surface.pixels.contains(&255));
        draw_restart(&mut surface, &metrics, Appearance::Colour);
        for corner in [0, 1071, 1072 * 1447, 1072 * 1448 - 1] {
            let strong = Accent::Cobalt.shades().strong;
            assert_eq!(surface.rgb_at(corner), Some(strong));
        }
    }
}
