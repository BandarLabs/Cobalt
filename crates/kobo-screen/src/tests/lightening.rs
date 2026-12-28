use super::at;
use crate::lighten::{smaller, windows, Greys};
use crate::piece::Rect;
use std::ops::Range;

const FRAME: Rect = Rect::new(20.0, 20.0, 360.0, 260.0);

/// A window of one grey on a white desktop, with lines of words on it.
fn window(paper: u8, ink: u8) -> Greys {
    let mut picture = Greys {
        bytes: vec![255; 400 * 300],
        width: 400,
        height: 300,
    };
    for y in 20..280 {
        for x in 20..380 {
            let is_ink = y % 15 < 5 && x % 4 < 2 && x > 40 && x < 180;
            picture.bytes[y * 400 + x] = if is_ink { ink } else { paper };
        }
    }
    picture
}

fn paint(
    picture: &mut Greys,
    x: Range<usize>,
    y: Range<usize>,
    grey: impl Fn(usize, usize) -> usize,
) {
    for y in y {
        for x in x.clone() {
            picture.bytes[y * 400 + x] = u8::try_from(grey(x, y)).unwrap_or(255);
        }
    }
}

/// Something with every grey in it, as a photograph has.
fn photograph(x: usize, y: usize) -> usize {
    (x * 37 + y * 91 + x * y) % 251
}

fn changed(before: &Greys, after: &Greys, x: &Range<usize>, y: &Range<usize>) -> usize {
    y.clone()
        .flat_map(|y| x.clone().map(move |x| y * 400 + x))
        .filter(|at| before.bytes[*at] != after.bytes[*at])
        .count()
}

#[test]
fn a_dark_window_becomes_dark_words_on_paper() {
    let mut picture = window(20, 230);
    windows(&mut picture, &[FRAME]);
    assert_eq!(picture.bytes[100 * 400 + 300], 255);
    assert!(picture.bytes[105 * 400 + 100] < 40);
}

#[test]
fn a_light_window_is_left_as_it_is() {
    let mut picture = window(245, 20);
    let before = picture.bytes.clone();
    windows(&mut picture, &[FRAME]);
    assert_eq!(picture.bytes, before);
}

#[test]
fn a_photograph_in_a_dark_window_is_not_turned_over() {
    let mut picture = window(20, 230);
    let (x, y) = (203..330, 61..171);
    paint(&mut picture, x.clone(), y.clone(), photograph);
    let before = picture.clone();
    windows(&mut picture, &[FRAME]);
    assert_eq!(changed(&before, &picture, &x, &y), 0);
    // The dark round it is.
    assert_eq!(picture.bytes[58 * 400 + 260], 255);
    assert_eq!(picture.bytes[100 * 400 + 332], 255);
}

#[test]
fn a_pale_sky_is_part_of_the_photograph_under_it() {
    let mut picture = window(20, 230);
    let (x, y) = (210..330, 60..180);
    paint(&mut picture, x.clone(), y.clone(), photograph);
    paint(&mut picture, x.clone(), 60..85, |x, y| {
        190 + (y * 3 + x * 5) % 40
    });
    let before = picture.clone();
    windows(&mut picture, &[FRAME]);
    assert_eq!(changed(&before, &picture, &x, &y), 0);
}

#[test]
fn a_large_heading_is_turned_over_with_the_rest() {
    let mut picture = window(20, 230);
    for y in 40..90 {
        for x in 60..340 {
            if x % 28 < 9 || (61..68).contains(&y) {
                picture.bytes[y * 400 + x] = 240;
            }
        }
    }
    windows(&mut picture, &[FRAME]);
    assert!(picture.bytes[50 * 400 + 86] < 40);
    assert_eq!(picture.bytes[50 * 400 + 104], 255);
}

#[test]
fn something_light_in_a_dark_window_stays_light() {
    let mut picture = window(20, 230);
    paint(&mut picture, 210..330, 60..160, |_, _| 250);
    windows(&mut picture, &[FRAME]);
    assert_eq!(picture.bytes[100 * 400 + 270], 250);
}

#[test]
fn a_light_window_over_a_dark_one_is_not_turned_over_with_it() {
    let mut picture = window(20, 230);
    paint(&mut picture, 60..300, 100..200, |_, _| 250);
    windows(&mut picture, &[at(60.0, 100.0, 240.0, 100.0), FRAME]);
    assert_eq!(picture.bytes[150 * 400 + 180], 250);
    assert_eq!(picture.bytes[230 * 400 + 300], 255);
}

#[test]
fn the_desktop_seen_past_a_rounded_corner_stays_white() {
    let mut picture = window(20, 230);
    for away in 0..8 {
        for along in 0..8 - away {
            picture.bytes[(20 + away) * 400 + 20 + along] = 255;
            picture.bytes[(279 - away) * 400 + 379 - along] = 255;
        }
    }
    windows(&mut picture, &[FRAME]);
    assert_eq!(picture.bytes[20 * 400 + 20], 255);
    assert_eq!(picture.bytes[279 * 400 + 379], 255);
    assert_eq!(picture.bytes[40 * 400 + 200], 255);
}

#[test]
fn a_frame_a_point_too_wide_leaves_no_line_down_the_side() {
    let mut picture = window(20, 230);
    windows(&mut picture, &[at(19.0, 19.0, 362.0, 262.0)]);
    for place in [
        150 * 400 + 19,
        150 * 400 + 380,
        19 * 400 + 200,
        280 * 400 + 200,
    ] {
        assert_eq!(picture.bytes[place], 255);
    }
    // And it is still turned over.
    assert_eq!(picture.bytes[150 * 400 + 300], 255);
}

#[test]
fn a_window_partly_off_the_picture_is_still_drawn() {
    let mut picture = window(20, 230);
    windows(&mut picture, &[at(-30.0, -10.0, 410.0, 500.0)]);
    assert_eq!(picture.bytes[100 * 400 + 300], 255);
}

#[test]
fn a_picture_made_smaller_keeps_its_light() {
    let picture = Greys {
        bytes: (0..90 * 60)
            .map(|at: usize| {
                if (at % 90 / 3 + at / 90 / 3) % 2 == 0 {
                    0
                } else {
                    240
                }
            })
            .collect(),
        width: 90,
        height: 60,
    };
    let same = smaller(&picture, 30);
    assert_eq!((same.width, same.height), (30, 20));
    assert!(same.bytes.iter().all(|grey| matches!(grey, 0 | 240)));
    let less = smaller(&picture, 40);
    let mean = |picture: &Greys| {
        picture
            .bytes
            .iter()
            .map(|grey| usize::from(*grey))
            .sum::<usize>()
            / picture.bytes.len()
    };
    assert_eq!((less.width, less.height), (40, 26));
    assert!(mean(&less).abs_diff(mean(&picture)) < 3);
    assert_eq!(smaller(&picture, 200).width, 90);
}
