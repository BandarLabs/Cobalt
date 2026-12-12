//! The picture a reader shows while it sleeps without leaving Cobalt.
//!
//! An E Ink panel keeps its last image with no power at all, so whatever is on
//! it when the kernel suspends stays there for as long as the reader sleeps.
//! Left as it was, a sleeping reader looked exactly like an awake one that had
//! stopped answering, and its owner had no way to tell the difference without
//! pressing something. This is what goes up instead.
//!
//! It is the logo, the element tile with cobalt's symbol and atomic number and
//! the rest of the name beside it in the same pixel lettering, laid over the
//! metal itself: atoms packed the way
//! cobalt packs them at room temperature, in hexagonal close packing, seen
//! down the stacking axis so two layers show, the lower one sitting in the
//! hollows of the upper. The whole name is spelt out rather than the tile
//! alone, because a sleeping reader is also what people photograph, and a
//! picture of one should say what it is running. One small word under it says
//! what the reader is doing.
//!
//! Everything is computed rather than shipped as an image, because readers
//! range from about a thousand to nearly two thousand pixels across and one
//! picture would be resampled on all but one of them. The atoms are a fixed
//! fraction of the width and the lettering an integer multiple of the logo's
//! own grid, so it is the same picture on every panel and the letters stay
//! square-edged.

use super::{draw_text_in, measure_text_in, Face, FontSize, Rect, Surface};

mod almanac;
mod moon;
mod scene;

pub use scene::{SleepMoment, SleepScene};

/// The word under the logo.
pub const SLEEPING: &str = "Sleeping";

/// The logo's blue, which is the platform's own accent. Each channel is
/// already one of the sixteen levels a colour panel shows (6, 9 and 13
/// seventeenths), so it is drawn exactly rather than approximated.
const COBALT_BLUE: [u8; 3] = super::Accent::Cobalt.shades().tint;

/// The dark around the logo and between the atoms. Not pure black, which on a
/// panel full of sixteen-level grey reads as a hole rather than a shadow.
const SHADOW: u8 = 17;

/// The word's grey: light enough to read on the dark at the foot, short of
/// white so it stays a caption rather than a second headline.
const CAPTION: u8 = 238;

/// The band of a grey panel, which carries the rest of the name. The logo's
/// blue shows as a middle grey that sits flat among the lit atoms; a dark
/// band keeps the white letters on it as crisp as the ink ones on the tile,
/// and is still light enough to stand clear of the shadow around it.
const GREY_BAND: u8 = 68;

/// The whole logo in its own units, 264 across and 111 down.
const LOGO: (usize, usize) = (264, 111);

/// How far the white tile reaches across the logo.
const TILE_WIDTH: usize = 112;

/// The frame the logo draws around itself in the band's colour, so the tile
/// sits inside the band rather than beside it.
const FRAME: usize = 4;

/// The lettering of the tile, in the logo's units: left, top, width, height.
///
/// The atomic number sits small at the top left as it does on a printed
/// periodic table, and the symbol fills the rest.
const LETTERING: [(usize, usize, usize, usize); 27] = [
    // 2
    (16, 16, 9, 3),
    (22, 19, 3, 3),
    (16, 22, 9, 3),
    (16, 25, 3, 3),
    (16, 28, 9, 3),
    // 7
    (28, 16, 9, 3),
    (34, 19, 3, 3),
    (34, 22, 3, 3),
    (34, 25, 3, 3),
    (34, 28, 3, 3),
    // C
    (24, 39, 24, 8),
    (16, 47, 8, 8),
    (48, 47, 8, 8),
    (16, 55, 8, 8),
    (16, 63, 8, 8),
    (16, 71, 8, 8),
    (16, 79, 8, 8),
    (48, 79, 8, 8),
    (24, 87, 24, 8),
    // o
    (72, 55, 16, 8),
    (64, 63, 8, 8),
    (88, 63, 8, 8),
    (64, 71, 8, 8),
    (88, 71, 8, 8),
    (64, 79, 8, 8),
    (88, 79, 8, 8),
    (72, 87, 16, 8),
];

/// The rest of the name, white on the band, in the logo's units.
const BALT: [(usize, usize, usize, usize); 30] = [
    // b
    (128, 39, 8, 8),
    (128, 47, 8, 8),
    (128, 55, 24, 8),
    (128, 63, 8, 8),
    (152, 63, 8, 8),
    (128, 71, 8, 8),
    (152, 71, 8, 8),
    (128, 79, 8, 8),
    (152, 79, 8, 8),
    (128, 87, 24, 8),
    // a
    (168, 55, 24, 8),
    (192, 63, 8, 8),
    (168, 71, 32, 8),
    (168, 79, 8, 8),
    (192, 79, 8, 8),
    (168, 87, 32, 8),
    // l
    (208, 39, 8, 8),
    (208, 47, 8, 8),
    (208, 55, 8, 8),
    (208, 63, 8, 8),
    (208, 71, 8, 8),
    (208, 79, 8, 8),
    (208, 87, 8, 8),
    // t
    (232, 39, 8, 8),
    (232, 47, 8, 8),
    (224, 55, 24, 8),
    (232, 63, 8, 8),
    (232, 71, 8, 8),
    (232, 79, 8, 8),
    (232, 87, 16, 8),
];

/// An ordered dither, so the shading of each atom comes out as a smooth
/// gradient across the sixteen levels instead of as rings where one level
/// gives way to the next.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Draws the sleeping picture over the whole of `surface`.
///
/// `colour` is whether the panel shows colour. On one that does the atoms are
/// the logo's blue and so are the band and the symbol; on a grey panel they
/// are grey, the band dark and the symbol ink.
pub fn draw_sleeping(surface: &mut Surface, colour: bool) {
    draw_sleeping_noted(surface, colour, None);
}

/// The same, with `note` on a line of its own under the word, in the word's
/// own lettering. The two are raised together so the note sits where the
/// word would have, on the dark at the foot, rather than pushed to the edge.
///
/// For something the owner should know while the reader sleeps, which today
/// is only a battery running low: a picture left up while the battery runs
/// out is what the reader shows once it has, and with nothing on it a dead
/// reader looked like a sleeping one.
pub fn draw_sleeping_noted(surface: &mut Surface, colour: bool, note: Option<&str>) {
    let (width, height) = (surface.width, surface.height);
    if width == 0 || height == 0 {
        return;
    }
    surface.clear(SHADOW);
    let mut chroma = colour.then(|| vec![0_u8; width * height * 3]);
    let field = Field::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let light = field.light(x, y);
            let threshold = f32::from(BAYER[y % 4][x % 4]) / 16.0;
            let index = y * width + x;
            match &mut chroma {
                Some(plane) => {
                    let rgb = tint(light).map(|channel| level(channel, threshold));
                    surface.pixels[index] = luminance(rgb);
                    plane[index * 3..index * 3 + 3].copy_from_slice(&rgb);
                }
                None => surface.pixels[index] = level(light, threshold),
            }
        }
    }
    surface.chroma = chroma;
    draw_logo(surface, colour);
    draw_caption(surface, note);
}

/// Draws `note` as a band along the foot of `surface`, and returns the part of
/// the panel it covers.
///
/// For a screen the runtime did not draw, which it cannot put its own picture
/// over without taking the application's away: the application's screen stays,
/// and the one thing the runtime has to say on it, a battery running low while
/// the reader sleeps, is set on a band of its own. The band is dark and the
/// word light, so it reads over a page of text as well as over a picture.
///
/// The whole band is filled rather than only the word, because what is under it
/// is the application's own drawing and cannot be relied on to be blank.
pub fn draw_note_band(surface: &mut Surface, note: &str) -> Rect {
    let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let (across, tall) = measure_text_in(note, FontSize::Body, Face::Text);
    let pad = tall / 2;
    let band = tall + pad * 2;
    let top = height - band;
    if top < 0 || width <= 0 {
        return Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let first = usize::try_from(top).unwrap_or(0) * surface.width;
    let end = surface.pixels.len();
    if let Some(chroma) = surface.chroma.as_mut() {
        // The band is a grey on a colour panel too, so both planes are written:
        // leaving the colour plane alone would show the application's colours
        // through it.
        for index in first..end {
            chroma[index * 3..index * 3 + 3].copy_from_slice(&[SHADOW; 3]);
        }
    }
    for pixel in &mut surface.pixels[first..end] {
        *pixel = SHADOW;
    }
    draw_word(surface, note, ((width - across) / 2, top + pad), CAPTION);
    Rect {
        x: 0,
        y: top,
        width,
        height: band,
    }
}

/// The first bytes of a chosen sleeping picture, and its version.
const CHOSEN_MAGIC: [u8; 4] = *b"CSP1";

/// A picture the owner chose to show while the reader sleeps, already the
/// panel's size and already on the panel's levels: sixteen greys, and on a
/// colour panel colours whose channels are multiples of seventeen.
///
/// It is prepared when it is chosen, by Settings or by the computer, not when
/// the reader goes to sleep. Sleep has to be quick and certain, and copying
/// prepared pixels is the one thing that cannot fail half way or take
/// seconds on a single core. The picture a reader shows before anything is
/// chosen is no exception to when: the runtime prepares it from the copy the
/// release ships, once, in the background before the first sleep, and keeps
/// it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChosenPicture {
    pub width: usize,
    pub height: usize,
    /// One byte a pixel, row by row.
    pub grey: Vec<u8>,
    /// Three bytes a pixel, for a colour panel. A picture without it shows
    /// in grey on any panel.
    pub colour: Option<Vec<u8>>,
}

impl ChosenPicture {
    /// The bytes kept on the reader: the magic, the width and the height as
    /// little-endian `u16`, a byte saying whether colour follows, the grey
    /// plane, then the colour plane if there is one.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let colour = self.colour.as_deref().unwrap_or_default();
        let mut bytes = Vec::with_capacity(9 + self.grey.len() + colour.len());
        bytes.extend_from_slice(&CHOSEN_MAGIC);
        bytes.extend_from_slice(&u16::try_from(self.width).unwrap_or(0).to_le_bytes());
        bytes.extend_from_slice(&u16::try_from(self.height).unwrap_or(0).to_le_bytes());
        bytes.push(u8::from(self.colour.is_some()));
        bytes.extend_from_slice(&self.grey);
        bytes.extend_from_slice(colour);
        bytes
    }

    /// Reads [`Self::encode`]'s bytes back. Anything that is not exactly
    /// that, a truncated file included, is no picture, so a bad file costs
    /// the owner their own picture for one sleep and never a broken screen.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..9)?;
        if header[..4] != CHOSEN_MAGIC {
            return None;
        }
        let width = usize::from(u16::from_le_bytes([header[4], header[5]]));
        let height = usize::from(u16::from_le_bytes([header[6], header[7]]));
        let has_colour = match header[8] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let area = width.checked_mul(height).filter(|area| *area > 0)?;
        let body = &bytes[9..];
        let expected = if has_colour { area * 4 } else { area };
        if body.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            grey: body[..area].to_vec(),
            colour: has_colour.then(|| body[area..].to_vec()),
        })
    }
}

/// Where the logo sits on the owner's own picture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LogoPlace {
    /// Near the top edge.
    Top,
    /// Near the bottom edge, where the drawn picture writes its word.
    #[default]
    Bottom,
}

impl LogoPlace {
    /// The kept choice, `top` or `bottom`. Anything else, or nothing, is
    /// the bottom, so a damaged file moves the logo at worst.
    #[must_use]
    pub fn from_kept(kept: Option<&[u8]>) -> Self {
        match kept.map(<[u8]>::trim_ascii) {
            Some(b"top") => Self::Top,
            _ => Self::Bottom,
        }
    }

    #[must_use]
    pub const fn kept(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// How much of the panel's width the logo takes on the owner's picture: a
/// little smaller than on the drawn picture, which is all logo, and still
/// the first thing seen.
const CHOSEN_LOGO_SHARE: f32 = 0.6;

/// How far the logo and word stand from the edge they are near, as a share
/// of the panel's height, so they sit in the same place on every reader. The
/// two places mirror each other.
const CHOSEN_EDGE_SHARE: f32 = 0.06;

/// How thick the dark line around the logo and the word is, as a share of the
/// panel's width: about three pixels on a Clara, and never less than two.
const CHOSEN_OUTLINE_SHARE: f32 = 1.0 / 400.0;

/// Puts the owner's own picture over the whole of `surface`, with the logo
/// and the drawn picture's word near the edge `place` says, so a sleeping
/// reader still says what it is and that it is asleep.
///
/// Both sit straight on the picture, each inside a thin dark line, rather
/// than on a plate: a plate reads as a box pasted over the photograph, while
/// the line is all a light sky or snowfield needs to keep the light lettering
/// from being swallowed. Everything is a share of the panel, so it looks the
/// same on every reader. Returns false, drawing nothing, when the picture was
/// prepared for another panel size: the caller then draws the usual picture.
pub fn draw_chosen(
    surface: &mut Surface,
    picture: &ChosenPicture,
    colour: bool,
    place: LogoPlace,
) -> bool {
    draw_chosen_noted(surface, picture, colour, place, None)
}

/// The same, with `note` on a line of its own under the word, drawn the way
/// the word is, inside the same thin dark line. At the bottom the logo rises
/// by the note's line, so the note stands as far from the edge as the word
/// did.
pub fn draw_chosen_noted(
    surface: &mut Surface,
    picture: &ChosenPicture,
    colour: bool,
    place: LogoPlace,
    note: Option<&str>,
) -> bool {
    if picture.width != surface.width
        || picture.height != surface.height
        || picture.grey.len() != surface.pixels.len()
    {
        return false;
    }
    surface.pixels.copy_from_slice(&picture.grey);
    surface.chroma = if colour { picture.colour.clone() } else { None };
    let (width, height) = (pixels(surface.width), pixels(surface.height));
    let scale = width * CHOSEN_LOGO_SHARE / pixels(LOGO.0);
    let (logo_width, logo_height) = (whole(pixels(LOGO.0) * scale), whole(pixels(LOGO.1) * scale));
    let (across, tall) = measure_text_in(SLEEPING, FontSize::Body, Face::Text);
    let tall = usize::try_from(tall).unwrap_or(0);
    let gap = tall * 2 / 3;
    let line = whole(width * CHOSEN_OUTLINE_SHARE).max(2);
    let edge = whole(height * CHOSEN_EDGE_SHARE);
    // One line's height, the lettering's own spacing, so the two read as one
    // caption rather than as a word and a separate message.
    let noted = if note.is_some() { tall } else { 0 };
    let top = match place {
        LogoPlace::Top => edge,
        LogoPlace::Bottom => surface
            .height
            .saturating_sub(edge + logo_height + gap + tall + noted),
    };
    let left = surface.width.saturating_sub(logo_width) / 2;
    fill(
        surface,
        (left.saturating_sub(line), top.saturating_sub(line)),
        (logo_width + line * 2, logo_height + line * 2),
        [SHADOW; 3],
    );
    draw_logo_at(surface, (left, top), scale, colour, 0);
    let word_top = top + logo_height + gap;
    let reach = i32::try_from(line).unwrap_or(2);
    outlined(surface, SLEEPING, across, word_top, reach);
    if let Some(note) = note {
        let (across, _) = measure_text_in(note, FontSize::Body, Face::Text);
        outlined(surface, note, across, word_top + tall, reach);
    }
    true
}

/// Writes `text`, `across` wide, centred with its top at `top`, inside a dark
/// line `reach` thick. The line is the text drawn dark at every offset within
/// its reach, under the text itself.
fn outlined(surface: &mut Surface, text: &str, across: i32, top: usize, reach: i32) {
    let at = (
        (i32::try_from(surface.width).unwrap_or(i32::MAX) - across) / 2,
        i32::try_from(top).unwrap_or(i32::MAX),
    );
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            if (dx, dy) != (0, 0) && dx * dx + dy * dy <= reach * reach {
                draw_word(surface, text, (at.0 + dx, at.1 + dy), SHADOW);
            }
        }
    }
    draw_word(surface, text, at, CAPTION);
}

/// A length in whole pixels.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "lengths here are positive and a few thousand pixels at most"
)]
fn whole(length: f32) -> usize {
    length.round().max(0.0) as usize
}

/// The lit atoms, and where the light falls on them.
struct Field {
    /// An atom's radius in pixels.
    radius: f32,
    /// The centre of the light, which sits a little above the middle so the
    /// logo is lit and the word at the foot is on the dark.
    centre: (f32, f32),
    /// How far the light reaches before it has fallen to nothing.
    reach: (f32, f32),
}

impl Field {
    fn new(width: usize, height: usize) -> Self {
        let (width, height) = (pixels(width), pixels(height));
        Self {
            // Twelve atoms across. Fewer and each one is a ball rather than
            // part of a metal; more and at 212 pixels to the inch the
            // highlights merge into a texture with no depth.
            radius: width / 24.0,
            centre: (width / 2.0, height * 0.42),
            reach: (width * 0.62, height * 0.62),
        }
    }

    /// How much light leaves one pixel, from 0 to 1.
    fn light(&self, x: usize, y: usize) -> f32 {
        let (x, y) = (pixels(x), pixels(y));
        let radius = self.radius;
        // The upper layer, then the lower layer in its hollows: offset by one
        // radius across and by a third of a row's height down, smaller because
        // it is further away and dimmer because the upper layer shades it.
        let lower = sphere(
            x - radius,
            y - radius / 3.0_f32.sqrt(),
            radius,
            radius * 0.92,
        )
        .map(|lit| lit * 0.55);
        let upper = sphere(x, y, radius, radius);
        let shade = upper.or(lower).unwrap_or(0.06);
        let distance = (((x - self.centre.0) / self.reach.0).powi(2)
            + ((y - self.centre.1) / self.reach.1).powi(2))
        .sqrt();
        let spot = (1.15 - 0.95 * distance).clamp(0.0, 1.0).powf(1.3);
        (shade * spot).clamp(0.0, 1.0)
    }
}

/// The light leaving one pixel of the nearest atom in a close-packed layer, or
/// `None` when the pixel falls between atoms.
///
/// `x` and `y` are measured from the layer's first centre. Rows are a radius
/// times the square root of three apart and every other row is shifted by one
/// radius, which is what packs each atom against six neighbours.
fn sphere(x: f32, y: f32, spacing: f32, radius: f32) -> Option<f32> {
    let row_height = spacing * 3.0_f32.sqrt();
    let row = (y / row_height).round();
    let shift = if row.rem_euclid(2.0) == 0.0 {
        0.0
    } else {
        spacing
    };
    let column = ((x - shift) / (spacing * 2.0)).round();
    let across = (x - shift - column * spacing * 2.0) / radius;
    let down = (y - row * row_height) / radius;
    let reach = across * across + down * down;
    if reach >= 1.0 {
        return None;
    }
    let toward = (1.0 - reach).sqrt();
    // Light from the upper left and in front, as a page is lit from a window.
    let (lx, ly, lz) = (-0.45_f32, -0.55_f32, 0.70_f32);
    let length = (lx * lx + ly * ly + lz * lz).sqrt();
    let facing = ((across * lx + down * ly + toward * lz) / length).clamp(0.0, 1.0);
    let shine = facing.powi(24) * 0.55;
    // The edge of each atom darkens so neighbours separate without a drawn
    // outline.
    let rim = ((reach - 0.86) / 0.14).clamp(0.0, 1.0);
    Some((0.10 + 0.62 * facing + shine) * (1.0 - 0.6 * rim))
}

/// One shade of the field in the logo's blue: dark shades run from black up
/// to the blue, light ones from the blue up to white, so the highlights stay
/// highlights on a colour panel.
fn tint(light: f32) -> [f32; 3] {
    COBALT_BLUE.map(|channel| {
        let blue = f32::from(channel) / 255.0;
        if light < 0.5 {
            light * 2.0 * blue
        } else {
            blue + (light - 0.5) * 2.0 * (1.0 - blue)
        }
    })
}

/// One of the panel's sixteen levels for a light between 0 and 1, dithered by
/// `threshold`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is floored and clamped to 0..=15 first"
)]
fn level(light: f32, threshold: f32) -> u8 {
    let step = (light * 15.0 + threshold).floor().clamp(0.0, 15.0) as u8;
    step * 17
}

/// The grey a colour shows as, for the grey plane every frame carries.
fn luminance([red, green, blue]: [u8; 3]) -> u8 {
    let weighted = 299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
    u8::try_from(weighted / 1000).unwrap_or(u8::MAX)
}

/// A pixel count as a coordinate. Panels are a few thousand pixels at most,
/// far inside what a float holds exactly.
fn pixels(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

/// Where the logo goes: its left and top, and the size of one logo unit.
fn logo_place(width: usize, height: usize) -> (usize, usize, usize) {
    // At most four fifths of the width, in whole logo units so every letter's
    // edge falls on a pixel boundary. That is three quarters or more of every
    // panel Cobalt runs on.
    let unit = (width * 4 / 5 / LOGO.0).max(1);
    let left = width.saturating_sub(LOGO.0 * unit) / 2;
    let top = (height * 42 / 100).saturating_sub(LOGO.1 * unit / 2);
    (left, top, unit)
}

fn draw_logo(surface: &mut Surface, colour: bool) {
    let (left, top, unit) = logo_place(surface.width, surface.height);
    let border = unit * 2;
    fill(
        surface,
        (left.saturating_sub(border), top.saturating_sub(border)),
        (LOGO.0 * unit + border * 2, LOGO.1 * unit + border * 2),
        [SHADOW; 3],
    );
    draw_logo_at(surface, (left, top), pixels(unit), colour, FRAME);
}

/// Draws the logo with its top left at `(left, top)`, `scale` pixels to a
/// logo unit. Each edge is rounded to a pixel on its own, so at a scale
/// that is not whole the strokes differ by a pixel at most and every edge
/// is still sharp.
/// `frame` is how far the band reaches round the tile, in the logo's units:
/// [`FRAME`] on the drawn picture, where the band is what separates the logo
/// from the dark around it, and none on the owner's picture, where the thin
/// dark line already does and a band as well reads as a thick border.
fn draw_logo_at(
    surface: &mut Surface,
    (left, top): (usize, usize),
    scale: f32,
    colour: bool,
    frame: usize,
) {
    let band = if colour { COBALT_BLUE } else { [GREY_BAND; 3] };
    let ink = if colour { COBALT_BLUE } else { [0; 3] };
    let paper = [u8::MAX; 3];
    let at = |units: usize| whole(pixels(units) * scale);
    let mut put = |(x, y, across, down): (usize, usize, usize, usize), rgb| {
        fill(
            surface,
            (left + at(x), top + at(y)),
            (at(x + across) - at(x), at(y + down) - at(y)),
            rgb,
        );
    };
    put((0, 0, LOGO.0, LOGO.1), band);
    put(
        (frame, frame, TILE_WIDTH - frame, LOGO.1 - frame * 2),
        paper,
    );
    for letter in LETTERING {
        put(letter, ink);
    }
    for letter in BALT {
        put(letter, paper);
    }
}

fn fill(
    surface: &mut Surface,
    (left, top): (usize, usize),
    (across, down): (usize, usize),
    rgb: [u8; 3],
) {
    let right = (left + across).min(surface.width);
    let bottom = (top + down).min(surface.height);
    let grey = luminance(rgb);
    for y in top..bottom {
        for x in left..right {
            let index = y * surface.width + x;
            surface.pixels[index] = grey;
            if let Some(plane) = &mut surface.chroma {
                plane[index * 3..index * 3 + 3].copy_from_slice(&rgb);
            }
        }
    }
}

fn draw_caption(surface: &mut Surface, note: Option<&str>) {
    let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let (across, tall) = measure_text_in(SLEEPING, FontSize::Body, Face::Text);
    let foot = height - height * 9 / 100;
    let Some(note) = note else {
        draw_word(surface, SLEEPING, ((width - across) / 2, foot), CAPTION);
        return;
    };
    let step = tall;
    draw_word(
        surface,
        SLEEPING,
        ((width - across) / 2, foot - step),
        CAPTION,
    );
    let (across, _) = measure_text_in(note, FontSize::Body, Face::Text);
    draw_word(surface, note, ((width - across) / 2, foot), CAPTION);
}

/// Writes `text` with its top left at `(x, y)`.
fn draw_word(surface: &mut Surface, text: &str, (x, y): (i32, i32), grey: u8) {
    let panel = Rect {
        x: 0,
        y: 0,
        width: i32::try_from(surface.width).unwrap_or(i32::MAX),
        height: i32::try_from(surface.height).unwrap_or(i32::MAX),
    };
    draw_text_in(surface, text, x, y, FontSize::Body, Face::Text, grey, panel);
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);

    fn drawn(colour: bool) -> Surface {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        draw_sleeping(&mut surface, colour);
        surface
    }

    fn grey_at(surface: &Surface, x: usize, y: usize) -> u8 {
        surface.pixels[y * surface.width + x]
    }

    #[test]
    fn the_light_falls_on_the_logo_and_leaves_the_corners_dark() {
        let surface = drawn(false);
        let mean = |left: usize, top: usize| {
            let mut sum = 0_u32;
            for y in top..top + 60 {
                for x in left..left + 60 {
                    sum += u32::from(grey_at(&surface, x, y));
                }
            }
            sum / 3600
        };
        let (left, top, _) = logo_place(CLARA.0, CLARA.1);
        let beside_the_logo = mean(left.saturating_sub(80), top + 60);
        assert!(
            mean(0, 0) < beside_the_logo / 2,
            "the corners are not darker"
        );
        assert!(mean(CLARA.0 - 60, CLARA.1 - 60) < beside_the_logo / 2);
    }

    fn chosen(colour: bool) -> ChosenPicture {
        let area = CLARA.0 * CLARA.1;
        ChosenPicture {
            width: CLARA.0,
            height: CLARA.1,
            grey: vec![255; area],
            colour: colour.then(|| vec![255; area * 3]),
        }
    }

    #[test]
    fn a_chosen_picture_survives_being_kept_and_a_damaged_one_is_no_picture() {
        for colour in [false, true] {
            let picture = chosen(colour);
            let bytes = picture.encode();
            assert_eq!(ChosenPicture::decode(&bytes), Some(picture));
            assert_eq!(ChosenPicture::decode(&bytes[..bytes.len() - 1]), None);
            let mut extra = bytes.clone();
            extra.push(0);
            assert_eq!(ChosenPicture::decode(&extra), None);
            let mut wrong = bytes;
            wrong[0] = b'X';
            assert_eq!(ChosenPicture::decode(&wrong), None);
        }
        assert_eq!(ChosenPicture::decode(b"CSP1"), None);
    }

    /// The first and last rows anything is drawn on over a white picture.
    fn marked_rows(surface: &Surface) -> (usize, usize) {
        let rows: Vec<usize> = (0..surface.height)
            .filter(|y| {
                surface.pixels[y * surface.width..(y + 1) * surface.width]
                    .iter()
                    .any(|grey| *grey != u8::MAX)
            })
            .collect();
        (rows[0], rows[rows.len() - 1])
    }

    #[test]
    fn a_chosen_picture_fills_the_panel_and_keeps_the_logo_and_word_inside_a_thin_dark_line() {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        assert!(draw_chosen(
            &mut surface,
            &chosen(false),
            false,
            LogoPlace::Bottom
        ));
        let (top, bottom) = marked_rows(&surface);
        assert!(top > CLARA.1 / 2, "the logo is not near the bottom");
        // The picture shows everywhere beside the logo, with no plate around
        // it: a row through the logo is white again a few pixels past its
        // outline on each side.
        let middle = (top + bottom) / 2;
        let row = &surface.pixels[middle * CLARA.0..(middle + 1) * CLARA.0];
        let logo_left = row.iter().position(|grey| *grey != u8::MAX).unwrap();
        assert!(
            logo_left > CLARA.0 / 8,
            "something is drawn across the picture"
        );
        assert_eq!(grey_at(&surface, logo_left + 1, top + 1), SHADOW);
        let line = (logo_left..).take_while(|x| grey_at(&surface, *x, middle) == SHADOW);
        assert!((2..=4).contains(&line.count()), "the outline is not thin");
        let band = (top..bottom).any(|y| grey_at(&surface, CLARA.0 / 2, y) == GREY_BAND);
        assert!(band, "no logo");
        // The word, light, with dark around it.
        let foot = &surface.pixels[(bottom - 40) * CLARA.0..bottom * CLARA.0];
        assert!(
            foot.iter().any(|grey| *grey == CAPTION),
            "no word under the logo"
        );
        assert!(foot.contains(&SHADOW), "the word has no dark line");
    }

    #[test]
    fn a_note_on_the_owners_picture_rises_with_the_logo_and_ends_where_the_word_did() {
        let mut plain = Surface::new(CLARA.0, CLARA.1);
        assert!(draw_chosen(
            &mut plain,
            &chosen(false),
            false,
            LogoPlace::Bottom
        ));
        let mut noted = Surface::new(CLARA.0, CLARA.1);
        assert!(draw_chosen_noted(
            &mut noted,
            &chosen(false),
            false,
            LogoPlace::Bottom,
            Some("Battery 9%. Charge your Kobo soon.")
        ));
        let (plain_top, plain_bottom) = marked_rows(&plain);
        let (noted_top, noted_bottom) = marked_rows(&noted);
        assert!(noted_top < plain_top, "the logo did not make room");
        assert!(
            noted_bottom.abs_diff(plain_bottom) < 16,
            "the note does not stand where the word stood"
        );
    }

    #[test]
    fn a_note_on_the_drawn_picture_goes_under_the_word_in_the_same_lettering() {
        let plain = drawn(false);
        let mut noted = Surface::new(CLARA.0, CLARA.1);
        draw_sleeping_noted(
            &mut noted,
            false,
            Some("Battery 9%. Charge your Kobo soon."),
        );
        let lit = |surface: &Surface, y: usize| {
            surface.pixels[y * CLARA.0..(y + 1) * CLARA.0]
                .iter()
                .map(|grey| usize::from(*grey == CAPTION))
                .sum::<usize>()
        };
        let foot = CLARA.1 - CLARA.1 * 9 / 100;
        let below: usize = (foot..CLARA.1).map(|y| lit(&noted, y)).sum();
        let plain_below: usize = (foot..CLARA.1).map(|y| lit(&plain, y)).sum();
        assert!(below > plain_below * 2, "the note is not at the foot");
        let above: usize = (foot - 120..foot).map(|y| lit(&noted, y)).sum();
        assert!(above > 0, "the word did not rise above the note");
    }

    #[test]
    fn the_logo_at_the_top_stands_as_far_from_the_top_as_it_does_from_the_bottom() {
        let mut low = Surface::new(CLARA.0, CLARA.1);
        let mut high = Surface::new(CLARA.0, CLARA.1);
        assert!(draw_chosen(
            &mut low,
            &chosen(false),
            false,
            LogoPlace::Bottom
        ));
        assert!(draw_chosen(
            &mut high,
            &chosen(false),
            false,
            LogoPlace::Top
        ));
        let (low_top, low_bottom) = marked_rows(&low);
        let (high_top, high_bottom) = marked_rows(&high);
        assert_eq!(high_bottom - high_top, low_bottom - low_top);
        // The word's outline reaches a little further down than the logo's
        // reaches up, so the two mirror each other to within a few pixels.
        assert!((CLARA.1 - 1 - low_bottom).abs_diff(high_top) <= 8);
    }

    #[test]
    fn the_logo_takes_the_same_share_of_every_panel() {
        for (width, height) in [
            (1072, 1448),
            (1264, 1680),
            (1404, 1872),
            (758, 1024),
            (1680, 1264),
        ] {
            let mut surface = Surface::new(width, height);
            let picture = ChosenPicture {
                width,
                height,
                grey: vec![255; width * height],
                colour: None,
            };
            assert!(draw_chosen(
                &mut surface,
                &picture,
                false,
                LogoPlace::Bottom
            ));
            let (top, bottom) = marked_rows(&surface);
            // From the outline's left edge to its right one: the white tile
            // inside is part of the logo too.
            let row = &surface.pixels[(top + 6) * width..(top + 7) * width];
            let first = row.iter().position(|grey| *grey != 255).unwrap();
            let last = row.iter().rposition(|grey| *grey != 255).unwrap();
            let logo = last + 1 - first;
            // Between three fifths and seven tenths of the width.
            assert!(
                logo * 10 >= width * 6 && logo * 10 < width * 7,
                "{logo} of {width}"
            );
            let edge = height - 1 - bottom;
            assert!(edge.abs_diff(height * 6 / 100) <= 8, "{edge} on {height}");
        }
    }

    #[test]
    fn a_kept_logo_place_is_read_back_and_anything_else_is_the_bottom() {
        assert_eq!(LogoPlace::from_kept(Some(b"top\n")), LogoPlace::Top);
        assert_eq!(
            LogoPlace::from_kept(Some(LogoPlace::Bottom.kept().as_bytes())),
            LogoPlace::Bottom
        );
        assert_eq!(LogoPlace::from_kept(Some(b"sideways")), LogoPlace::Bottom);
        assert_eq!(LogoPlace::from_kept(None), LogoPlace::Bottom);
    }

    #[test]
    fn a_picture_prepared_for_another_panel_is_not_drawn() {
        let mut surface = Surface::new(1264, 1680);
        assert!(!draw_chosen(
            &mut surface,
            &chosen(false),
            false,
            LogoPlace::Bottom
        ));
        assert!(surface.pixels.iter().all(|grey| *grey == surface.pixels[0]));
    }

    #[test]
    fn colour_is_shown_only_on_a_panel_that_shows_it() {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        assert!(draw_chosen(
            &mut surface,
            &chosen(true),
            false,
            LogoPlace::Top
        ));
        assert!(surface.chroma.is_none());
        assert!(draw_chosen(
            &mut surface,
            &chosen(true),
            true,
            LogoPlace::Top
        ));
        assert!(surface.chroma.is_some());
    }

    #[test]
    fn every_pixel_of_the_field_is_one_of_the_panels_sixteen_greys() {
        let surface = drawn(false);
        // Above the caption, which is antialiased type like any other text.
        let field_end = CLARA.1 * 88 / 100;
        assert!(surface.pixels[..field_end * CLARA.0]
            .iter()
            .all(|grey| grey % 17 == 0));
    }

    #[test]
    fn the_lettering_is_ink_on_white_with_square_edges() {
        let surface = drawn(false);
        let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
        // Inside the top stroke of the C, and just above it on the tile.
        let stroke = (left + 30 * unit, top + 40 * unit);
        assert_eq!(grey_at(&surface, stroke.0, stroke.1), 0);
        assert_eq!(grey_at(&surface, stroke.0, top + 39 * unit - 1), u8::MAX);
        assert_eq!(grey_at(&surface, stroke.0, top + 39 * unit), 0);
    }

    #[test]
    fn a_colour_panel_gets_the_logos_blue_exactly_and_a_matching_grey_plane() {
        let surface = drawn(true);
        let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
        let index = (top + 40 * unit) * CLARA.0 + left + 30 * unit;
        let chroma = surface.chroma.as_ref().expect("a colour plane");
        assert_eq!(&chroma[index * 3..index * 3 + 3], &COBALT_BLUE);
        assert_eq!(surface.pixels[index], luminance(COBALT_BLUE));
        assert!(surface.has_colour());
    }

    #[test]
    fn a_grey_panel_is_given_no_colour_plane() {
        assert!(drawn(false).chroma.is_none());
    }

    #[test]
    fn the_word_is_written_on_the_dark_under_the_logo() {
        let surface = drawn(false);
        let from = CLARA.1 - CLARA.1 * 9 / 100;
        let lit = surface.pixels[from * CLARA.0..(from + 40) * CLARA.0]
            .iter()
            .filter(|grey| **grey > 200)
            .count();
        assert!(lit > 50, "no caption found at the foot");
    }

    #[test]
    fn the_logo_keeps_whole_units_and_fills_most_of_every_panel() {
        for (width, height) in [(1072, 1448), (1264, 1680), (1404, 1872), (758, 1024)] {
            let (left, top, unit) = logo_place(width, height);
            assert!(unit >= 1);
            assert!(left + LOGO.0 * unit <= width);
            assert!(top + LOGO.1 * unit <= height);
            assert!(LOGO.0 * unit * 10 >= width * 6, "too small on {width}");
        }
    }

    #[test]
    fn the_rest_of_the_name_is_white_on_the_band() {
        for colour in [false, true] {
            let surface = drawn(colour);
            let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
            // Inside the stem of the l, and in the band just left of it.
            let stem = grey_at(&surface, left + 210 * unit, top + 60 * unit);
            let band = grey_at(&surface, left + 204 * unit, top + 60 * unit);
            assert_eq!(stem, u8::MAX);
            let expected = if colour {
                luminance(COBALT_BLUE)
            } else {
                GREY_BAND
            };
            assert_eq!(band, expected);
        }
    }

    #[test]
    fn an_empty_surface_is_left_alone() {
        let mut surface = Surface::new(0, 0);
        draw_sleeping(&mut surface, true);
        assert!(surface.pixels.is_empty());
    }
}
