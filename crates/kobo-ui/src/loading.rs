//! The dots under the logo while Cobalt starts.
//!
//! Until the launcher's first screen arrives the panel shows the logo and
//! nothing else, and a still picture held for more than a moment reads as a
//! reader that has stopped. So a row of three light dots goes under it and one
//! of them at a time turns black, moving along the row and starting again, to
//! say that work is going on.
//!
//! Each step changes only the dots, so the runtime can send the panel that one
//! small rectangle with a partial update instead of redrawing the screen. The
//! version goes at the foot a little later, a plain fact that a photograph of
//! a problem then carries with it.

use super::{draw_text_in, measure_text_in, tone, Face, FontSize, Rect, Surface};

/// How many dots there are.
pub const LOADING_DOTS: usize = 3;

/// A dot that is not the current one. Light enough to read as the row rather
/// than as a mark, dark enough to be seen on the paper.
const RESTING: u8 = 204;

/// The version line's grey: a caption, quieter than anything the launcher
/// will put on the panel.
const VERSION_TONE: u8 = tone::MUTED;

/// Draws the row of dots centred in `space`, the one at `current` in ink and
/// the others light. Returns the rectangle it drew in, which is the whole of
/// what changes from one step to the next.
pub fn draw_loading(surface: &mut Surface, space: Rect, current: usize) -> Rect {
    let (diameter, gap) = dot_size(surface.width, space.height);
    let row = diameter * 3 + gap * 2;
    let left = space.x + (space.width - row) / 2;
    let top = space.y + (space.height - diameter) / 2;
    for index in 0..LOADING_DOTS {
        let tone = if index == current { tone::INK } else { RESTING };
        let x = left + i32::try_from(index).unwrap_or(0) * (diameter + gap);
        draw_dot(surface, x, top, diameter, tone);
    }
    Rect {
        x: left,
        y: top,
        width: row,
        height: diameter,
    }
}

/// Writes `version` centred just above the foot of the panel. Returns the
/// rectangle it drew in.
pub fn draw_loading_version(surface: &mut Surface, version: &str) -> Rect {
    let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let (across, line) = measure_text_in(version, FontSize::Caption, Face::Text);
    let area = Rect {
        x: 0,
        y: height - line - height * 3 / 100,
        width,
        height: line,
    };
    surface.fill_rect(area, tone::PAPER);
    draw_text_in(
        surface,
        version,
        (width - across) / 2,
        area.y,
        FontSize::Caption,
        Face::Text,
        VERSION_TONE,
        area,
    );
    area
}

/// A compact strip can limit the diameter, for example to match the physical
/// size of the launch wordmark on different panels.
fn dot_size(width: usize, height: i32) -> (i32, i32) {
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let diameter = (width / 44).max(6).min(height.max(1));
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

    fn blank() -> Surface {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        surface.pixels.fill(tone::PAPER);
        surface
    }

    fn grey(surface: &Surface, x: i32, y: i32) -> u8 {
        surface.pixels[y as usize * surface.width + x as usize]
    }

    fn centre(area: Rect, index: i32) -> (i32, i32) {
        let (diameter, gap) = dot_size(CLARA.0, area.height);
        (
            area.x + index * (diameter + gap) + diameter / 2,
            area.y + diameter / 2,
        )
    }

    #[test]
    fn one_dot_at_a_time_is_black_and_the_others_rest() {
        for current in 0..LOADING_DOTS {
            let mut surface = blank();
            let area = draw_loading(&mut surface, space(), current);
            for index in 0..LOADING_DOTS {
                let (x, y) = centre(area, i32::try_from(index).unwrap());
                let expected = if index == current { tone::INK } else { RESTING };
                assert_eq!(
                    grey(&surface, x, y),
                    expected,
                    "dot {index} at step {current}"
                );
            }
        }
    }

    #[test]
    fn every_step_changes_nothing_outside_the_rectangle_it_returns() {
        let mut first = blank();
        let area = draw_loading(&mut first, space(), 0);
        let mut second = blank();
        draw_loading(&mut second, space(), 2);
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
    fn the_dots_sit_in_the_middle_of_the_space_they_were_given() {
        let mut surface = blank();
        let area = draw_loading(&mut surface, space(), 1);
        let space = space();
        let above = area.y - space.y;
        let below = space.y + space.height - (area.y + area.height);
        assert!((above - below).abs() <= 1);
        assert_eq!(area.x * 2 + area.width, space.width);
    }

    #[test]
    fn every_dot_pixel_is_one_of_the_panels_sixteen_greys() {
        let mut surface = blank();
        let area = draw_loading(&mut surface, space(), 1);
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                assert_eq!(grey(&surface, x, y) % 17, 0);
            }
        }
    }

    #[test]
    fn the_version_sits_just_above_the_foot_of_the_panel() {
        let mut surface = blank();
        let area = draw_loading_version(&mut surface, "Version 0.3.60");
        let gap = CLARA.1 as i32 - (area.y + area.height);
        assert!(
            gap > 0 && gap < CLARA.1 as i32 / 20,
            "{gap} pixels from the foot"
        );
        let inked = surface.pixels
            [area.y as usize * CLARA.0..(area.y + area.height) as usize * CLARA.0]
            .iter()
            .filter(|grey| **grey < tone::PAPER)
            .count();
        assert!(inked > 20, "nothing written");
    }
}
