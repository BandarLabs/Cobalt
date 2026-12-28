//! A picture of the desktop, put together from pictures of its windows.

use crate::lighten::{smaller, Greys};
use crate::piece::Rect;
use crate::policy::Standing;
use crate::scene::Scene;

/// The widest border that is taken for one nobody sees.
const MOST_UNSEEN: usize = 32;

/// How wide a border Windows has around a window for its owner to take hold
/// of. It is a part of the window, and nothing is drawn there: a picture has
/// it black on every side but the top.
pub(crate) fn unseen(window: &Greys) -> u32 {
    let (width, height) = (window.width, window.height);
    if width.min(height) <= 2 * MOST_UNSEEN || window.bytes.len() < width * height {
        return 0;
    }
    let is_black = |x: usize, y: usize| window.bytes[y * width + x] == 0;
    let is_side = |x: usize| (0..height).all(|y| is_black(x, y));
    let is_foot = |y: usize| (0..width).all(|x| is_black(x, y));
    let left = (0..MOST_UNSEEN).take_while(|n| is_side(*n)).count();
    let right = (0..MOST_UNSEEN)
        .take_while(|n| is_side(width - 1 - n))
        .count();
    let below = (0..MOST_UNSEEN)
        .take_while(|n| is_foot(height - 1 - n))
        .count();
    let (least, most) = (left.min(right).min(below), left.max(right).max(below));
    // One that is black for longer than that is a window with black in it.
    if most < MOST_UNSEEN && most - least <= 1 {
        u32::try_from(least).unwrap_or(0)
    } else {
        0
    }
}

/// A picture of a part of the screen, `width` across, with only the windows of
/// `scene` on it. `window` draws one, whatever is over it.
pub(crate) fn drawn(
    scene: &Scene,
    area: Rect,
    width: usize,
    window: impl Fn(&Standing) -> Option<Greys>,
) -> Option<Greys> {
    let (across, down) = (whole(area.width)?, whole(area.height)?);
    let mut picture = Greys {
        bytes: vec![255; across * down],
        width: across,
        height: down,
    };
    let mut is_drawn = false;
    for mark in scene.order.iter().rev() {
        let own = mark.id.and_then(|id| scene.window(id)).and_then(&window);
        if mark.frame.shared(&area).is_none() {
            continue;
        }
        is_drawn |= own.is_some();
        // What is behind a border that nobody sees is what is seen there.
        let edge = match &own {
            Some(own) if cfg!(windows) => f64::from(unseen(own)),
            _ => 0.0,
        };
        let seen = Rect::new(
            mark.frame.x + edge,
            mark.frame.y,
            mark.frame.width - 2.0 * edge,
            mark.frame.height - edge,
        );
        let Some(shows) = seen.shared(&area) else {
            continue;
        };
        put(&mut picture, own.as_ref(), &mark.frame, &shows, &area);
    }
    is_drawn.then(|| smaller(&picture, width))
}

pub(crate) fn grey(red: u8, green: u8, blue: u8) -> u8 {
    let sum = u32::from(red) * 299 + u32::from(green) * 587 + u32::from(blue) * 114;
    u8::try_from(sum / 1000).unwrap_or(255)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn whole(length: f64) -> Option<usize> {
    (1.0..20_000.0)
        .contains(&length)
        .then(|| length.round() as usize)
}

/// Draws the part of a window that is in `shows` onto a picture of `area`, and
/// white for one that is not to be seen.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn put(
    onto: &mut Greys,
    window: Option<&Greys>,
    frame: &Rect,
    shows: &Rect,
    area: &Rect,
) {
    let from = |place: f64, start: f64| (place - start).round().max(0.0) as usize;
    let (left, top) = (from(shows.x, area.x), from(shows.y, area.y));
    let (right, bottom) = (
        from(shows.right(), area.x).min(onto.width),
        from(shows.bottom(), area.y).min(onto.height),
    );
    let (across, down) = (from(shows.x, frame.x), from(shows.y, frame.y));
    for y in top..bottom {
        for x in left..right {
            let own = window.and_then(|window| {
                let (x, y) = (x - left + across, y - top + down);
                let is_in = x < window.width && y < window.height;
                is_in.then(|| window.bytes[y * window.width + x])
            });
            onto.bytes[y * onto.width + x] = own.unwrap_or(255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_border_that_nobody_sees_is_told_from_a_window_that_is_black() {
        let (width, height) = (100, 90);
        let window = |edge: usize, inside: u8| Greys {
            bytes: (0..width * height)
                .map(|at| (at % width, at / width))
                .map(|(x, y)| {
                    let is_edge = x < edge || x >= width - edge || y >= height - edge;
                    if is_edge {
                        0
                    } else {
                        inside
                    }
                })
                .collect(),
            width,
            height,
        };
        assert_eq!(unseen(&window(7, 240)), 7);
        assert_eq!(unseen(&window(0, 240)), 0);
        assert_eq!(unseen(&window(7, 0)), 0);
    }

    #[test]
    fn a_window_partly_off_the_picture_is_drawn_where_it_shows() {
        let mut picture = Greys {
            bytes: vec![255; 100],
            width: 10,
            height: 10,
        };
        let window = Greys {
            bytes: (0..36).collect(),
            width: 6,
            height: 6,
        };
        let frame = Rect::new(97.0, 98.0, 6.0, 6.0);
        let area = Rect::new(100.0, 100.0, 10.0, 10.0);
        let shows = frame.shared(&area).unwrap();
        put(&mut picture, Some(&window), &frame, &shows, &area);
        assert_eq!(picture.bytes[0], 2 * 6 + 3);
        assert_eq!(picture.bytes[2], 2 * 6 + 5);
        assert_eq!(picture.bytes[3], 255);
        put(&mut picture, None, &frame, &shows, &area);
        assert!(picture.bytes.iter().all(|grey| *grey == 255));
    }
}
