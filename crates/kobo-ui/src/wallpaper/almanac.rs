//! The month and its moons: a calendar a sleeping reader can be read from.
//!
//! The ring marks the local date of this refresh. A missed day is skipped,
//! including when a reader has slept into a new month.

use super::moon::{lit_at, phases_between, Lit};
use super::scene::{
    day_number, day_of, foot, ground, page_width, put, text, text_centred, text_width, weekday,
    Palette, SleepMoment, MONTHS, WEEKDAYS,
};
use super::{pixels, BAYER};
use crate::{Face, Surface};

/// What the page is drawn on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Ground {
    /// Light moons on the dark of the sky.
    #[default]
    Night,
    /// Ink moons on paper, as a printed almanac sets them.
    Paper,
}

/// The hour of the evening each day's moon is drawn at, on the reader's own
/// clock: when the moon of that date is the one looked up at.
const EVENING: i64 = 21;

/// The colours of the moons themselves, beside the page's own.
struct Moons {
    /// The lit part of the disc.
    lit: [u8; 3],
    /// The part in shadow.
    shadow: [u8; 3],
    /// A line round the disc, where the lit part would otherwise be lost
    /// against the ground.
    rim: Option<[u8; 3]>,
}

fn palette(at: Ground, colour: bool) -> (Palette, Moons) {
    match (at, colour) {
        (Ground::Night, false) => (
            Palette {
                ground: [17; 3],
                ink: [255; 3],
                quiet: [170; 3],

                mark: [255; 3],
            },
            Moons {
                lit: [255; 3],
                shadow: [34; 3],
                rim: None,
            },
        ),
        (Ground::Night, true) => (
            Palette {
                ground: [0x11, 0x11, 0x22],
                ink: [0xFF, 0xFF, 0xFF],
                quiet: [0xAA, 0xAA, 0xBB],

                mark: [0xFF, 0xCC, 0x33],
            },
            Moons {
                lit: [0xFF, 0xEE, 0xCC],
                shadow: [0x33, 0x33, 0x55],
                rim: None,
            },
        ),
        (Ground::Paper, false) => (
            Palette {
                ground: [255; 3],
                ink: [0; 3],
                quiet: [85; 3],

                mark: [0; 3],
            },
            Moons {
                lit: [255; 3],
                shadow: [34; 3],
                rim: Some([34; 3]),
            },
        ),
        (Ground::Paper, true) => (
            Palette {
                ground: [255; 3],
                ink: [0; 3],
                quiet: [85; 3],

                mark: [0x11, 0x44, 0xAA],
            },
            Moons {
                lit: [0xFF, 0xFF, 0xEE],
                shadow: [0x11, 0x22, 0x44],
                rim: Some([0x11, 0x22, 0x44]),
            },
        ),
    }
}

/// Where everything on the page goes, in pixels.
struct Layout {
    margin: i32,
    /// The baseline of the month's name.
    title: i32,
    title_cap: i32,
    /// The baseline of the names of the days.
    weekdays: i32,
    label_cap: i32,
    /// The middle of the first column and the distance between columns.
    column: (f32, f32),
    /// The top of the first row and the distance between rows.
    row: (f32, f32),
    radius: f32,
    number_cap: i32,
    time_cap: i32,
}

impl Layout {
    fn new(width: usize, height: usize, rows: usize) -> Self {
        let (wide, tall) = (pixels(width), pixels(height));
        let page = page_width(width, height);
        let px = |share: f32| super::whole(page * share);
        let int = |value: usize| i32::try_from(value).unwrap_or(i32::MAX);
        let margin = px(0.075);
        let title_cap = px(0.058);
        let title = margin + title_cap + super::whole(tall * 0.018);
        let weekdays = title + px(0.072);
        let grid_top = weekdays + px(0.034);
        let grid_bottom = height.saturating_sub(margin * 7 / 10 + px(0.105));
        let room = pixels(grid_bottom.saturating_sub(grid_top));
        let across = (wide - 2.0 * pixels(margin)) / 7.0;
        let number_cap = px(0.019);
        let time_cap = px(0.0135);
        let rows = f32::from(u8::try_from(rows).unwrap_or(6));
        let down = (room / rows).min(across * 1.42);
        // On a panel wider than it is tall the rows are what is short, and
        // the columns close up to them so the month stays a block and is
        // not stretched into seven distant stripes.
        let across = across.min(down * 0.98);
        let first = (wide - across * 6.0) / 2.0;
        // Under each moon: a gap, the day, a smaller gap, the time, and the
        // space before the next row.
        let under = across * 0.11 + pixels(number_cap) + across * 0.07 + pixels(time_cap);
        let radius = (across * 0.35).min((down - under - across * 0.14) / 2.0);
        Self {
            margin: int(margin),
            title: int(title),
            title_cap: int(title_cap),
            weekdays: int(weekdays),
            label_cap: px(0.0145).try_into().unwrap_or(i32::MAX),
            column: (first, across),
            // A short month's rows are centred in the room six would fill.
            row: (pixels(grid_top) + (room - down * rows) / 2.0, down),
            radius,
            number_cap: int(number_cap),
            time_cap: int(time_cap),
        }
    }
}

/// Draws the month `moment` falls in over the whole of `surface`, each day
/// under its moon, with `note` at the foot when there is something the owner
/// should know while the reader sleeps.
pub(super) fn draw_almanac(
    surface: &mut Surface,
    colour: bool,
    moment: SleepMoment,
    note: Option<&str>,
    at: Ground,
) {
    if surface.width == 0 || surface.height == 0 {
        return;
    }
    let (palette, moons) = palette(at, colour);
    ground(surface, colour, palette.ground);

    let asleep = moment.day_number();
    let today = day_of(asleep);
    let first = day_number(today.year, today.month, 1);
    let next = if today.month == 12 {
        day_number(today.year + 1, 1, 1)
    } else {
        day_number(today.year, today.month + 1, 1)
    };
    // Whole weeks, from the Monday on or before the first.
    let start = first - i64::try_from(weekday(first)).unwrap_or(0);
    let rows = usize::try_from((next - start + 6) / 7).unwrap_or(6);
    let layout = Layout::new(surface.width, surface.height, rows);
    let right = i32::try_from(surface.width).unwrap_or(i32::MAX) - layout.margin;

    text(
        surface,
        MONTHS[usize::from(today.month) - 1],
        (layout.margin, layout.title),
        Face::Reading,
        layout.title_cap,
        palette.ink,
    );
    let year = today.year.to_string();
    let year_width = text_width(&year, Face::Reading, layout.title_cap);
    text(
        surface,
        &year,
        (right - year_width, layout.title),
        Face::Reading,
        layout.title_cap,
        palette.quiet,
    );
    for (index, name) in WEEKDAYS.iter().enumerate() {
        text_centred(
            surface,
            &name[..3],
            (column(&layout, index), layout.weekdays),
            Face::Text,
            layout.label_cap,
            palette.quiet,
        );
    }

    let end = start + i64::try_from(rows).unwrap_or(6) * 7;
    let face = Seas::new(layout.radius);
    let phases: Vec<(i64, (u8, u8))> =
        phases_between(moment.instant(start, 0), moment.instant(end, 0))
            .into_iter()
            .map(|(_, at)| moment.read(at))
            .collect();
    for day in start..end {
        let cell = usize::try_from(day - start).unwrap_or(0);
        let across = column(&layout, cell % 7);
        let top = layout.row.0 + layout.row.1 * pixels(cell / 7);
        if !(first..next).contains(&day) {
            continue;
        }
        let centre = (
            f32::from(i16::try_from(across).unwrap_or(0)),
            top + layout.radius,
        );
        draw_moon(
            surface,
            centre,
            layout.radius,
            lit_at(moment.instant(day, EVENING)),
            &moons,
            &face,
        );
        if day == asleep {
            draw_ring(
                surface,
                centre,
                layout.radius + layout.column.1 * 0.075,
                (layout.column.1 * 0.018).max(1.5),
                palette.mark,
            );
        }
        let number = layout.row.0
            + layout.row.1 * pixels(cell / 7)
            + layout.radius * 2.0
            + layout.column.1 * 0.11
            + f32::from(i16::try_from(layout.number_cap).unwrap_or(0));
        let number = i32::try_from(super::whole(number)).unwrap_or(i32::MAX);
        let tone = if day == asleep {
            palette.mark
        } else {
            palette.ink
        };
        text_centred(
            surface,
            &day_of(day).date.to_string(),
            (across, number),
            Face::Text,
            layout.number_cap,
            tone,
        );
        if let Some((_, (hour, minute))) = phases.iter().find(|(on, _)| *on == day) {
            let time = number
                + i32::try_from(super::whole(layout.column.1 * 0.07)).unwrap_or(0)
                + layout.time_cap;
            text_centred(
                surface,
                &moment.time_format.time(*hour, *minute),
                (across, time),
                Face::Text,
                layout.time_cap,
                palette.quiet,
            );
        }
    }
    foot(surface, colour, moment, note, &palette, layout.margin);
}

/// The middle of column `index`, in pixels.
fn column(layout: &Layout, index: usize) -> i32 {
    i32::try_from(super::whole(
        layout.column.0 + layout.column.1 * pixels(index),
    ))
    .unwrap_or(i32::MAX)
}

/// Draws the moon as `lit` says, `radius` pixels across its half, centred
/// on `centre`, with the seas of `face` on its lit part.
///
/// The disc is shaded as a ball seen from the Earth with the sun to one
/// side, so the edge of the shadow is the curve it really is, an ellipse
/// that flattens to a line at the quarters, and not a second circle slid
/// across the first.
fn draw_moon(
    surface: &mut Surface,
    centre: (f32, f32),
    radius: f32,
    lit: Lit,
    moons: &Moons,
    face: &Seas,
) {
    if radius < 1.0 {
        return;
    }
    // The sun's direction: straight behind the viewer at full, straight
    // ahead at new, and to the right while the moon waxes, as it is seen
    // from the northern half of the world.
    let toward = 2.0 * lit.fraction.clamp(0.0, 1.0) - 1.0;
    let aside = (1.0 - toward * toward).max(0.0).sqrt() * if lit.waxing { 1.0 } else { -1.0 };
    let reach = super::whole(radius + 2.0);
    let (left, top) = (
        super::whole(centre.0).saturating_sub(reach),
        super::whole(centre.1).saturating_sub(reach),
    );
    for y in top..(top + reach * 2 + 1).min(surface.height) {
        for x in left..(left + reach * 2 + 1).min(surface.width) {
            let across = (pixels(x) + 0.5 - centre.0) / radius;
            let down = (pixels(y) + 0.5 - centre.1) / radius;
            let from_centre = (across * across + down * down).sqrt();
            let cover = ((1.0 - from_centre) * radius + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let depth = (1.0 - from_centre * from_centre).max(0.0).sqrt();
            let facing = across * aside + depth * toward;
            // A soft edge to the shadow, a few hundredths of the disc wide.
            let day = ((facing + 0.02) / 0.10).clamp(0.0, 1.0);
            let day = day * day * (3.0 - 2.0 * day);
            // The lit face darkens a little toward its edge and no more: the
            // moon is dust, and dust is nearly as bright at the limb as in
            // the middle.
            let limb = (0.84 + 0.16 * depth) * face.at(across, down);
            let threshold = f32::from(BAYER[y % 4][x % 4]) / 16.0;
            let mut rgb = [0_u8; 3];
            for (channel, value) in rgb.iter_mut().enumerate() {
                let shadow = f32::from(moons.shadow[channel]);
                let bright = f32::from(moons.lit[channel]) * limb;
                let mut light = shadow + (bright - shadow) * day;
                if let Some(rim) = moons.rim {
                    let edge = ((from_centre - 1.0) * radius + 2.0).clamp(0.0, 1.0);
                    light += (f32::from(rim[channel]) - light) * edge;
                }
                *value = step(light, threshold);
            }
            put(
                surface,
                i32::try_from(x).unwrap_or(i32::MAX),
                i32::try_from(y).unwrap_or(i32::MAX),
                rgb,
                coverage(cover),
            );
        }
    }
}

/// One moon as a picture of its own: the disc as `lit` says, on the dark of
/// the sky, filling the frame `size` large with its corner at `corner`.
pub(super) fn moon_picture(
    surface: &mut Surface,
    (left, top): (i32, i32),
    (width, height): (i32, i32),
    lit: Lit,
) {
    let moons = Moons {
        lit: [255; 3],
        shadow: [34; 3],
        rim: None,
    };
    for y in top..top + height {
        for x in left..left + width {
            put(surface, x, y, [17; 3], 255);
        }
    }
    let half = |length: i32| f32::from(i16::try_from(length).unwrap_or(0)) / 2.0;
    let radius = half(width.min(height)) * 0.86;
    let centre = (half(2 * left) + half(width), half(2 * top) + half(height));
    draw_moon(surface, centre, radius, lit, &moons, &Seas::new(radius));
}

/// The moon's face: how much of the light each part of it gives back.
///
/// The same face is turned to the Earth all month, so it is one small
/// picture, the near side as a survey from lunar orbit mapped it, scaled
/// once to the size the page draws its moons and read by every one of
/// them. The seas are what make a lit disc the moon and not a button, and
/// at the size of a fingernail a real map of them is recognised where
/// drawn patches are not.
struct Seas {
    side: usize,
    light: Vec<f32>,
}

/// The near side, [`FACE_SIDE`] pixels square with north up, one byte a
/// pixel: 255 for the brightest highland down to a little under half that
/// in the darkest sea. See `THIRD-PARTY.md` for where it comes from.
const FACE: &[u8; FACE_SIDE * FACE_SIDE] = include_bytes!("near-side.grey");

const FACE_SIDE: usize = 128;

impl Seas {
    fn new(radius: f32) -> Self {
        let side = super::whole(radius * 2.0).max(1);
        let mut light = Vec::with_capacity(side * side);
        for y in 0..side {
            for x in 0..side {
                let across = (pixels(x) + 0.5) / pixels(side) * pixels(FACE_SIDE) - 0.5;
                let down = (pixels(y) + 0.5) / pixels(side) * pixels(FACE_SIDE) - 0.5;
                light.push(Self::light(across, down));
            }
        }
        Self { side, light }
    }

    /// The face at a point of the kept picture, between its pixels.
    fn light(across: f32, down: f32) -> f32 {
        let last = pixels(FACE_SIDE - 1);
        let (across, down) = (across.clamp(0.0, last), down.clamp(0.0, last));
        let (left, top) = (super::whole(across.floor()), super::whole(down.floor()));
        let (right, bottom) = ((left + 1).min(FACE_SIDE - 1), (top + 1).min(FACE_SIDE - 1));
        let (along, below) = (across - across.floor(), down - down.floor());
        let at = |x: usize, y: usize| f32::from(FACE[y * FACE_SIDE + x]) / 255.0;
        let upper = at(left, top) + (at(right, top) - at(left, top)) * along;
        let lower = at(left, bottom) + (at(right, bottom) - at(left, bottom)) * along;
        upper + (lower - upper) * below
    }

    /// The same, read from the disc worked out at the start.
    fn at(&self, across: f32, down: f32) -> f32 {
        let index = |offset: f32| {
            super::whole((offset + 1.0) / 2.0 * pixels(self.side) - 0.5).min(self.side - 1)
        };
        self.light[index(down) * self.side + index(across)]
    }
}

/// A circle `thick` pixels wide, `radius` from `centre` to its middle.
fn draw_ring(surface: &mut Surface, centre: (f32, f32), radius: f32, thick: f32, rgb: [u8; 3]) {
    let reach = super::whole(radius + thick + 1.0);
    let (left, top) = (
        super::whole(centre.0).saturating_sub(reach),
        super::whole(centre.1).saturating_sub(reach),
    );
    for y in top..(top + reach * 2 + 1).min(surface.height) {
        for x in left..(left + reach * 2 + 1).min(surface.width) {
            let across = pixels(x) + 0.5 - centre.0;
            let down = pixels(y) + 0.5 - centre.1;
            let off = ((across * across + down * down).sqrt() - radius).abs();
            let cover = (thick / 2.0 + 0.5 - off).clamp(0.0, 1.0);
            if cover > 0.0 {
                put(
                    surface,
                    i32::try_from(x).unwrap_or(i32::MAX),
                    i32::try_from(y).unwrap_or(i32::MAX),
                    rgb,
                    coverage(cover),
                );
            }
        }
    }
}

/// One of a channel's sixteen levels for a value from 0 to 255, dithered by
/// `threshold`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is floored and clamped to 0..=15 first"
)]
fn step(value: f32, threshold: f32) -> u8 {
    (value / 17.0 + threshold).floor().clamp(0.0, 15.0) as u8 * 17
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share between 0 and 1, scaled to a byte"
)]
fn coverage(share: f32) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);

    /// Twenty to eleven at night on 13 December 2026, in Greenwich.
    const ASLEEP: SleepMoment = SleepMoment {
        unix: 20_800 * 86_400 + 22 * 3600 + 40 * 60,
        offset_minutes: 0,
        time_format: crate::TimeFormat::Hours24,
    };

    fn drawn(colour: bool, at: Ground) -> Surface {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        draw_almanac(&mut surface, colour, ASLEEP, None, at);
        surface
    }

    #[test]
    fn the_longest_month_keeps_whole_moons_inside_the_margins_on_every_panel() {
        // Six weeks is the most a month takes. Each supported panel is tried
        // upright, as readers sleep, and on its side, where the rows are
        // what is short and the moons once shrank to nothing.
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let (width, height) = (profile.width as usize, profile.height as usize);
            for (width, height) in [(width, height), (height, width)] {
                let layout = Layout::new(width, height, 6);
                let said = format!("{} at {width} by {height}", profile.model);
                assert!(layout.radius >= layout.column.1 * 0.2, "{said}");
                let left = layout.column.0 - layout.radius;
                let right = layout.column.0 + layout.column.1 * 6.0 + layout.radius;
                assert!(left >= pixels(width) * 0.05, "{said}");
                assert!(right <= pixels(width) * 0.95, "{said}");
                let under_last = layout.row.0 + layout.row.1 * 6.0;
                assert!(under_last <= pixels(height) * 0.9, "{said}");
                assert!(layout.row.0 > f32::from(i16::try_from(layout.weekdays).unwrap()));
            }
        }
    }

    #[test]
    fn every_pixel_is_one_of_the_panels_sixteen_greys_before_type_is_set() {
        // No typesetter is installed in this crate's tests, so the page is
        // its ground, its moons and the logo.
        for at in [Ground::Night, Ground::Paper] {
            let surface = drawn(false, at);
            let off = surface
                .pixels
                .iter()
                .filter(|grey| **grey % 17 != 0)
                .count();
            // Only the antialiased edge of each disc and of the ring.
            assert!(off < surface.pixels.len() / 100, "{at:?}: {off}");
        }
    }

    #[test]
    fn a_colour_panel_gets_a_colour_plane_that_agrees_with_the_grey() {
        let surface = drawn(true, Ground::Night);
        let plane = surface.chroma.as_ref().unwrap();
        assert_eq!(plane.len(), surface.pixels.len() * 3);
        assert_eq!(&plane[..3], &[0x11, 0x11, 0x22]);
    }

    #[test]
    fn the_full_moon_of_the_month_is_brighter_than_its_new_moon() {
        let surface = drawn(false, Ground::Night);
        let layout = Layout::new(CLARA.0, CLARA.1, 5);
        let mean = |cell: usize| {
            let across = usize::try_from(column(&layout, cell % 7)).unwrap();
            let down = crate::wallpaper::whole(
                layout.row.0 + layout.row.1 * pixels(cell / 7) + layout.radius,
            );
            let mut sum = 0_u32;
            for y in down - 10..down + 10 {
                for x in across - 10..across + 10 {
                    sum += u32::from(surface.pixels[y * surface.width + x]);
                }
            }
            sum / 400
        };
        // The grid starts on Monday 30 November: the new moon of the 9th is
        // cell 9 and the full moon of the 24th is cell 24.
        // The full moon carries its seas, so it is well short of white.
        assert!(mean(24) > 130, "{}", mean(24));
        assert!(mean(9) < 60, "{}", mean(9));
    }
}
