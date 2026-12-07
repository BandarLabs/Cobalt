//! The dots under the logo while Cobalt starts.
//!
//! On a cold start the launcher's first screen can take ten seconds or more to
//! arrive, and until it does the panel shows the logo and nothing else. A still
//! picture held that long reads as a reader that has stopped, so three dots
//! fill in one at a time under it, the way a progress light blinks, to say
//! that work is going on.
//!
//! Each step changes only the dots, so the runtime can send the panel that one
//! small rectangle with a partial update instead of redrawing the screen. The
//! version goes under them, a plain fact that a photograph of a problem then
//! carries with it.

use super::{draw_text_in, measure_text_in, tone, Face, FontSize, Rect, Surface};

/// How many dots there are.
pub const LOADING_DOTS: usize = 3;

/// A dot not yet filled in. Light enough to read as a place for a dot rather
/// than as a dot, dark enough to be seen on the paper.
const EMPTY: u8 = 204;

/// The version line's grey: a caption, quieter than anything the launcher
/// will put on the panel.
const VERSION_TONE: u8 = tone::MUTED;

/// Draws the dots, `filled` of them inked from the left, and `version` under
/// them, centred in `space`. Returns the rectangle it drew in, which is the
/// whole of what changes from one step to the next.
pub fn draw_loading(surface: &mut Surface, space: Rect, filled: usize, version: &str) -> Rect {
    let (diameter, gap) = dot_size(surface.width);
    let row = diameter * 3 + gap * 2;
    let left = space.x + (space.width - row) / 2;
    let (_, line) = measure_text_in(version, FontSize::Caption, Face::Text);
    let below = diameter * 2;
    let total = diameter + below + line;
    let top = space.y + (space.height - total) / 2;
    for index in 0..LOADING_DOTS {
        let tone = if index < filled { tone::INK } else { EMPTY };
        let x = left + i32::try_from(index).unwrap_or(0) * (diameter + gap);
        draw_dot(surface, x, top, diameter, tone);
    }
    let (across, _) = measure_text_in(version, FontSize::Caption, Face::Text);
    let text_top = top + diameter + below;
    let area = Rect {
        x: space.x,
        y: top,
        width: space.width,
        height: total,
    };
    // Cleared first so a step never draws over the last one's antialiasing.
    surface.fill_rect(
        Rect {
            y: text_top,
            height: line,
            ..area
        },
        tone::PAPER,
    );
    draw_text_in(
        surface,
        version,
        space.x + (space.width - across) / 2,
        text_top,
        FontSize::Caption,
        Face::Text,
        VERSION_TONE,
        area,
    );
    area
}

/// A dot's diameter and the gap between dots, from the panel's width, so the
/// row is the same size to the eye on every reader.
fn dot_size(width: usize) -> (i32, i32) {
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let diameter = (width / 44).max(6);
    (diameter, diameter * 3 / 4)
}

/// One round dot with a smooth edge. Each pixel is sampled at sixteen points,
/// and the coverage is rounded to the panel's sixteen greys so the partial
/// update has nothing to approximate.
fn draw_dot(surface: &mut Surface, left: i32, top: i32, diameter: i32, ink: u8) {
    let radius = f32::from(u16::try_from(diameter).unwrap_or(u16::MAX)) / 2.0;
    for y in 0..diameter {
        for x in 0..diameter {
            let mut inside = 0_u16;
            for sample_y in 0..4_u16 {
                for sample_x in 0..4_u16 {
                    let across = f32::from(u16::try_from(x).unwrap_or(0))
                        + (f32::from(sample_x) + 0.5) / 4.0
                        - radius;
                    let down = f32::from(u16::try_from(y).unwrap_or(0))
                        + (f32::from(sample_y) + 0.5) / 4.0
                        - radius;
                    if across * across + down * down <= radius * radius {
                        inside += 1;
                    }
                }
            }
            let paper = u16::from(tone::PAPER);
            let mixed = (paper * (16 - inside) + u16::from(ink) * inside) / 16;
            let level = (mixed + 8) / 17 * 17;
            surface.fill_rect(
                Rect {
                    x: left + x,
                    y: top + y,
                    width: 1,
                    height: 1,
                },
                u8::try_from(level).unwrap_or(u8::MAX),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);

    fn space() -> Rect {
        Rect {
            x: 0,
            y: 1000,
            width: 1072,
            height: 448,
        }
    }

    fn painted(filled: usize) -> (Surface, Rect) {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        surface.pixels.fill(tone::PAPER);
        let area = draw_loading(&mut surface, space(), filled, "Version 0.3.60");
        (surface, area)
    }

    fn dot_centre(area: Rect, index: i32) -> (i32, i32) {
        let (diameter, gap) = dot_size(CLARA.0);
        let row = diameter * 3 + gap * 2;
        let left = (CLARA.0 as i32 - row) / 2;
        (
            left + index * (diameter + gap) + diameter / 2,
            area.y + diameter / 2,
        )
    }

    fn grey(surface: &Surface, (x, y): (i32, i32)) -> u8 {
        surface.pixels[y as usize * surface.width + x as usize]
    }

    #[test]
    fn the_dots_fill_in_from_the_left_one_at_a_time() {
        for filled in 0..=LOADING_DOTS {
            let (surface, area) = painted(filled);
            for index in 0..LOADING_DOTS {
                let expected = if index < filled { tone::INK } else { EMPTY };
                let centre = dot_centre(area, i32::try_from(index).unwrap());
                assert_eq!(grey(&surface, centre), expected, "dot {index} of {filled}");
            }
        }
    }

    #[test]
    fn every_step_changes_nothing_outside_the_rectangle_it_returns() {
        let (first, area) = painted(0);
        let (second, _) = painted(2);
        for y in 0..CLARA.1 {
            for x in 0..CLARA.0 {
                let index = y * CLARA.0 + x;
                if first.pixels[index] != second.pixels[index] {
                    assert!(
                        area.contains(x as i32, y as i32),
                        "({x}, {y}) changed outside"
                    );
                }
            }
        }
    }

    #[test]
    fn the_dots_and_the_version_sit_inside_the_space_they_were_given() {
        let (_, area) = painted(1);
        let space = space();
        assert!(area.y >= space.y && area.y + area.height <= space.y + space.height);
    }

    #[test]
    fn every_dot_pixel_is_one_of_the_panels_sixteen_greys() {
        let (surface, area) = painted(1);
        let (diameter, _) = dot_size(CLARA.0);
        let rows = area.y as usize..(area.y + diameter) as usize;
        for y in rows {
            assert!(surface.pixels[y * CLARA.0..(y + 1) * CLARA.0]
                .iter()
                .all(|grey| grey % 17 == 0));
        }
    }
}
