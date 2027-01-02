//! The page a reader restarts on: the White Rabbit, looking at his watch. No
//! status row or progress survives a restart, so nothing on it is something
//! that would have to change.
//!
//! It is ink on one flat ground, which every panel draws sharp, and it is the
//! same page whether the owner reads on paper or on ink. The drawing is cut by
//! `tools/restart-art/make.py`.
use super::{
    draw_text_in, measure_text_in, tone, typesetter, Appearance, Art, DisplayMetrics, Drawing,
    Face, FontSize, Letters, Part, Rect, Room, Surface,
};

const TITLE: [&str; 2] = ["Restarting", "your Kobo"];
const WAIT: [&str; 2] = ["You don\u{2019}t need to", "press anything."];
/// The ground, as the drawing was cut to stand on it.
const GREY: [u8; 3] = [170; 3];
const TINT: [u8; 3] = [102, 153, 221];
const BLACK: [u8; 3] = [0; 3];
/// The page the words were set for, which grow with a larger one.
const PAGE: i32 = 1072;
/// How large the drawing is, in its own pixels.
const DRAWN: (i32, i32) = (1440, 1588);

/// Where the rabbit stands on a page `across` by `down` units: the width of
/// it, with his feet off the bottom. On one held sideways he is as tall as the
/// page and to the right, where the words are not.
fn stand(across: i32, down: i32) -> Part {
    let wide = across.min(down * DRAWN.0 / DRAWN.1);
    let tall = wide * DRAWN.1 / DRAWN.0;
    Part::new(across - wide, down - tall, wide, tall + 1)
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
    let ground = if colour { TINT } else { GREY };
    on.fill(Part::new(0, 0, on.across(), on.height() + 1), ground);
    let packed: &[u8] = if colour {
        include_bytes!("../art/rabbit-colour.png")
    } else {
        include_bytes!("../art/rabbit-grey.png")
    };
    // A picture that would not open leaves the words, which are the message.
    if let Ok(rabbit) = kobo_image::decode_for_panel(packed, colour) {
        let art = Art {
            width: rabbit.width(),
            height: rabbit.height(),
            grey: rabbit.grey(),
            colour: rabbit.colour(),
        };
        on.art(stand(on.across(), on.height()), art);
    }
    let lettered = typesetter().is_some();
    if lettered {
        words(&mut on);
    }
    *surface = on.into_surface();
    if !lettered {
        plain(surface);
    }
}

fn words(on: &mut Drawing) {
    let across = on.across().min(on.height());
    let at = |units: i32| units * across / PAGE;
    let mut y = at(36);
    for line in TITLE {
        on.words((at(52), y), line, Letters::Title, at(104), BLACK);
        y += at(110);
    }
    y += at(46);
    for line in WAIT {
        on.words((at(56), y), line, Letters::Plain, at(40), BLACK);
        y += at(52);
    }
}

/// The same message where no typeface could be installed.
fn plain(surface: &mut Surface) {
    let title = TITLE.join(" ");
    let (across, down) = (surface.width as i32, surface.height as i32);
    let (width, _) = measure_text_in(&title, FontSize::Body, Face::Text);
    let clip = Rect {
        x: 0,
        y: 0,
        width: across,
        height: down,
    };
    draw_text_in(
        surface,
        &title,
        (across - width) / 2,
        down / 10,
        FontSize::Body,
        Face::Text,
        tone::INK,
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
    fn the_rabbit_reaches_the_bottom_and_the_right_of_every_panel() {
        for (across, down) in PAGES {
            let part = stand(across, down);
            assert_eq!(part.x + part.width, across);
            assert!(part.y >= 0 && part.y + part.height > down, "{across}");
            assert_eq!(part.x == 0, down > across, "{across}");
        }
    }

    #[test]
    fn the_drawing_stands_on_the_ground_the_page_is_filled_with() {
        let metrics = crate::CLARA_BW_METRICS;
        let mut surface = Surface::new(1072, 1448);
        draw_restart(&mut surface, &metrics, Appearance::Grey);
        assert!(surface.chroma.is_none());
        // Beside the ears, above the drawing and in it.
        for y in [2, 700] {
            assert_eq!(surface.pixels[1072 * y + 1060], GREY[0], "{y}");
        }
        assert!(surface.pixels.contains(&0) && surface.pixels.contains(&255));
        draw_restart(&mut surface, &metrics, Appearance::Colour);
        for y in [2, 700] {
            assert_eq!(surface.rgb_at(1072 * y + 1060), Some(TINT), "{y}");
        }
    }
}
