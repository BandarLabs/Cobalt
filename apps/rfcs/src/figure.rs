//! Draws the figures of a memo.
//!
//! A diagram seventy-two characters wide has to keep all of its columns, and
//! the text face of the reader has room for about forty. So a figure is drawn
//! by this application, as a picture of its own characters, at the largest
//! size at which the whole of it fits across the page. Nothing is wrapped and
//! nothing is cut off.
//!
//! Every figure is measured before the memo is laid out, which costs only
//! arithmetic. It is drawn when its page is reached. A long memo has four
//! hundred of them and the reader has room for the ones being looked at.
//!
//! Across an upright page the widest figures come out at the size of the small
//! print. A tap on one shows it by itself with the page on its side, which is
//! half as large again.

use crate::book::figure_name;
use crate::line::{indent, width};
use kobo_sdk::{
    action_id, ActionId, Context, DisplayMetrics, Node, Orientation, PictureHandle, PictureLink,
    Screen, TextScale, TilePicture,
};
use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use std::collections::{BTreeMap, VecDeque};

/// Handles below this belong to the shared reader.
/// Figures are drawn from characters, so they turn with the text on a dark screen.
const FIRST_HANDLE: u32 = PictureHandle::typeset(1_000).0;
/// The figure shown by itself.
const LARGE_HANDLE: PictureHandle = PictureHandle(FIRST_HANDLE - 1);

/// The most pixels kept with the runtime at once.
const HELD_BYTES: usize = 3 * 1024 * 1024;

/// What one character of the typewriter face takes across, in thousandths of
/// its size, and what one line takes down.
const ACROSS: u32 = 602;
const DOWN: u32 = 1_170;
/// How far below the top of its line a letter stands.
const ASCENT: u32 = 935;

/// The size a figure is drawn at when there is room for any size, in tenths
/// of a millimetre. Program text is read at this size, a little under the
/// text around it.
const FULL_SIZE_TENTHS: i32 = 25;
/// The same for a figure shown by itself.
const LARGE_SIZE_TENTHS: i32 = 40;

/// The tallest a figure may be. It is the ceiling the shared reader sets on
/// anything drawn into its text.
const TALLEST_TENTHS: i32 = 900;

/// Room left at the foot of a page for the line that says where you are.
const FOOT_TENTHS: i32 = 80;

/// How large one figure is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    /// The size of the type, in pixels.
    pub em: u32,
    pub width: u32,
    pub height: u32,
}

/// The columns a figure takes once the margin all its lines share is off.
fn extent(rows: &[String]) -> (usize, usize, usize) {
    let margin = rows
        .iter()
        .filter(|row| !row.is_empty())
        .map(|row| indent(row))
        .min()
        .unwrap_or(0);
    let columns = rows
        .iter()
        .map(|row| width(row).saturating_sub(margin))
        .max()
        .unwrap_or(0);
    (margin, columns.max(1), rows.len().max(1))
}

/// The room a figure has, in pixels.
#[derive(Clone, Copy, Debug)]
struct Room {
    across: i32,
    down: i32,
    /// The size of type wanted when everything fits.
    full: i32,
}

impl Room {
    fn on_a_page(metrics: &DisplayMetrics, scale: TextScale) -> Self {
        let area = metrics.book_page_area(true);
        let mut sized = *metrics;
        sized.text_scale = scale;
        Self {
            across: area.width,
            down: (area.height - metrics.tenth_mm(FOOT_TENTHS))
                .min(metrics.tenth_mm(TALLEST_TENTHS)),
            full: sized.scaled_type_tenth_mm(FULL_SIZE_TENTHS),
        }
    }

    /// The whole panel under the bar, with the page on its side.
    fn sideways(metrics: &DisplayMetrics) -> Self {
        let metrics = metrics.oriented(Orientation::Landscape);
        let area = metrics.book_page_area(true);
        Self {
            across: area.width,
            down: area.height,
            full: metrics.tenth_mm(LARGE_SIZE_TENTHS),
        }
    }

    /// The largest size at which the whole of a figure fits.
    fn fit(self, rows: &[String]) -> Size {
        let whole = |pixels: i32| u32::try_from(pixels.max(1)).unwrap_or(1);
        let (room_across, room_down) = (whole(self.across), whole(self.down));
        let (_, columns, lines) = extent(rows);
        let columns = u32::try_from(columns).unwrap_or(u32::MAX);
        let lines = u32::try_from(lines).unwrap_or(u32::MAX);
        let across = room_across.saturating_mul(1_000) / columns.saturating_mul(ACROSS).max(1);
        let down = room_down.saturating_mul(1_000) / lines.saturating_mul(DOWN).max(1);
        let em = whole(self.full).min(across).min(down).max(6);
        Size {
            em,
            // One pixel over, for the edge of the last letter.
            width: (columns.saturating_mul(em * ACROSS) / 1_000 + 1).min(room_across),
            height: (lines.saturating_mul(em * DOWN) / 1_000 + 1).min(room_down),
        }
    }
}

/// Draws a figure in greys, black on white.
fn draw(rows: &[String], size: Size, face: &mut Face) -> Vec<u8> {
    let (margin, _, _) = extent(rows);
    let (across, down) = (size.width as usize, size.height as usize);
    let mut page = vec![255_u8; across * down];
    for (line, row) in rows.iter().enumerate() {
        let baseline = place(line, size.em * DOWN) + place(1, size.em * ASCENT);
        for (column, character) in row.chars().skip(margin).enumerate() {
            if character == ' ' {
                continue;
            }
            let Some(glyph) = face.glyph(character, size.em) else {
                continue;
            };
            let left = place(column, size.em * ACROSS) + i64::from(glyph.left);
            let top = baseline + i64::from(glyph.top);
            for y in 0..glyph.height as usize {
                let Some(to_row) = inside(top, y, down) else {
                    continue;
                };
                for x in 0..glyph.width as usize {
                    let Some(to_column) = inside(left, x, across) else {
                        continue;
                    };
                    let ink = glyph.coverage[y * glyph.width as usize + x];
                    let pixel = &mut page[to_row * across + to_column];
                    // Letters of this face touch in a ruled line, so the
                    // darker of the two is kept.
                    *pixel = (*pixel).min(255 - ink);
                }
            }
        }
    }
    page
}

/// Where the `count`th step of a thousandth-pixel stride lands.
fn place(count: usize, stride: u32) -> i64 {
    i64::try_from(count).unwrap_or(0) * i64::from(stride) / 1_000
}

fn inside(from: i64, by: usize, limit: usize) -> Option<usize> {
    let at = usize::try_from(from + i64::try_from(by).ok()?).ok()?;
    (at < limit).then_some(at)
}

/// The typewriter face, with the letters drawn at the last few sizes.
#[derive(Default)]
struct Face {
    session: Option<PageFontSession>,
    glyphs: BTreeMap<(u32, char), PageGlyph>,
}

impl Face {
    /// Enough for every letter a memo uses at three sizes.
    const KEPT: usize = 400;

    fn glyph(&mut self, character: char, em: u32) -> Option<&PageGlyph> {
        if self.session.is_none() {
            self.session =
                PageFontSession::from_bytes(kobo_text::MONO_FONT, kobo_text::MONO_FONT).ok();
        }
        if !self.glyphs.contains_key(&(em, character)) {
            if self.glyphs.len() >= Self::KEPT {
                self.glyphs.clear();
            }
            let drawn = self.session.as_ref()?.raster(character, em, false, false)?;
            self.glyphs.insert((em, character), drawn);
        }
        self.glyphs.get(&(em, character))
    }
}

/// The figures the runtime is holding for this application.
#[derive(Default)]
pub struct Plates {
    face: Face,
    held: VecDeque<Plate>,
}

struct Plate {
    index: usize,
    size: Size,
    bytes: usize,
}

/// The action of a tap on a figure.
pub fn tapped(index: usize) -> ActionId {
    action_id(&figure_name(index))
}

impl Plates {
    /// What the reader is told about every figure before it lays the memo out.
    pub fn sizes(
        figures: &[Vec<String>],
        metrics: &DisplayMetrics,
        scale: TextScale,
    ) -> BTreeMap<String, TilePicture> {
        let room = Room::on_a_page(metrics, scale);
        figures
            .iter()
            .enumerate()
            .map(|(index, rows)| {
                let size = room.fit(rows);
                (
                    figure_name(index),
                    TilePicture::new(handle(index), size.width, size.height),
                )
            })
            .collect()
    }

    /// Which figure a picture on a screen is.
    pub fn index_of(handle: PictureHandle) -> Option<usize> {
        let index = handle.0.checked_sub(FIRST_HANDLE)?;
        usize::try_from(index).ok()
    }

    /// Draws the figures of a screen about to be shown.
    ///
    /// The reader may have given a figure less height than it asked for, so
    /// that it could stay on the page of the words before it. It is drawn
    /// again at that size, because letters this small do not survive being
    /// shrunk as a picture.
    pub fn dress(
        &mut self,
        context: &mut Context,
        figures: &[Vec<String>],
        screen: &mut Screen,
        scale: TextScale,
    ) {
        let metrics = context.metrics();
        let page = Room::on_a_page(&metrics, scale);
        let sideways = Room::sideways(&metrics);
        for node in &mut screen.nodes {
            let Node::Picture {
                handle,
                source,
                max_height_tenths_mm,
                links,
                ..
            } = node
            else {
                continue;
            };
            let found =
                Self::index_of(*handle).and_then(|index| Some((index, figures.get(index)?)));
            let Some((index, rows)) = found else {
                continue;
            };
            let ceiling = metrics.tenth_mm(i32::from(*max_height_tenths_mm));
            let size = Room {
                down: page.down.min(ceiling),
                ..page
            }
            .fit(rows);
            self.hold(context, index, rows, size);
            *source = (size.width, size.height);
            if sideways.fit(rows).em > size.em {
                // Only the middle of it answers. The sides turn the page, on
                // a figure as anywhere else.
                *links = vec![PictureLink {
                    action: tapped(index),
                    x: size.width / 4,
                    y: 0,
                    width: size.width / 2,
                    height: size.height,
                }];
            }
        }
    }

    /// Makes sure the runtime has a figure at this size, giving back the ones
    /// looked at longest ago when there is no more room.
    fn hold(&mut self, context: &mut Context, index: usize, rows: &[String], size: Size) {
        if let Some(at) = self.held.iter().position(|plate| plate.index == index) {
            let plate = self.held.remove(at);
            if let Some(plate) = plate.filter(|plate| plate.size == size) {
                // Looked at again, so it is the last to go.
                self.held.push_back(plate);
                return;
            }
        }
        let pixels = draw(rows, size, &mut self.face);
        let bytes = pixels.len();
        while self.held.iter().map(|plate| plate.bytes).sum::<usize>() + bytes > HELD_BYTES {
            let Some(old) = self.held.pop_front() else {
                break;
            };
            context.drop_picture(handle(old.index));
        }
        if context
            .put_picture(handle(index), size.width, size.height, pixels)
            .is_some()
        {
            self.held.push_back(Plate { index, size, bytes });
        }
    }

    /// One figure by itself, for a page on its side.
    pub fn large(&mut self, context: &mut Context, rows: &[String]) -> Option<TilePicture> {
        let size = Room::sideways(&context.metrics()).fit(rows);
        let pixels = draw(rows, size, &mut self.face);
        context.put_picture(LARGE_HANDLE, size.width, size.height, pixels)
    }

    pub fn put_large_away(context: &mut Context) {
        context.drop_picture(LARGE_HANDLE);
    }

    /// Gives every figure back, when the memo is closed or its size changes.
    pub fn clear(&mut self, context: &mut Context) {
        for plate in self.held.drain(..) {
            context.drop_picture(handle(plate.index));
        }
    }
}

fn handle(index: usize) -> PictureHandle {
    PictureHandle(FIRST_HANDLE.saturating_add(u32::try_from(index).unwrap_or(u32::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::CLARA_BW_METRICS;

    fn header() -> Vec<String> {
        [
            "    0                   1                   2                   3",
            "    0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1",
            "   +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+",
            "   |          Source Port          |       Destination Port        |",
            "   +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn seventy_two_columns_fit_across_the_page_at_every_text_size() {
        let rows = vec!["=".repeat(72); 10];
        let area = CLARA_BW_METRICS.book_page_area(true);
        for scale in [TextScale::Smaller, TextScale::Default, TextScale::Largest] {
            let size = Room::on_a_page(&CLARA_BW_METRICS, scale).fit(&rows);
            assert!(i32::try_from(size.width).unwrap() <= area.width);
            // Under a millimetre and a half the letters stop being letters.
            assert!(size.em >= 18, "{size:?}");
        }
    }

    #[test]
    fn the_longest_figure_fits_down_the_page() {
        let rows = vec!["| x |".to_owned(); crate::layout::FIGURE_LINES];
        let size = Room::on_a_page(&CLARA_BW_METRICS, TextScale::Largest).fit(&rows);
        let area = CLARA_BW_METRICS.book_page_area(true);
        assert!(i32::try_from(size.height).unwrap() <= area.height);
    }

    #[test]
    fn a_figure_is_drawn_with_ink_in_its_first_and_last_columns() {
        let rows = header();
        let size = Room::on_a_page(&CLARA_BW_METRICS, TextScale::Default).fit(&rows);
        let pixels = draw(&rows, size, &mut Face::default());
        let across = size.width as usize;
        assert_eq!(pixels.len(), across * size.height as usize);
        let column_has_ink = |from: usize, to: usize| {
            pixels
                .chunks(across)
                .any(|line| line[from..to].iter().any(|pixel| *pixel < 128))
        };
        let letter = size.em as usize;
        assert!(column_has_ink(0, letter));
        assert!(column_has_ink(across - letter, across));
    }

    #[test]
    fn a_wide_figure_is_half_as_large_again_on_its_side() {
        let rows = vec!["=".repeat(72); 10];
        let upright = Room::on_a_page(&CLARA_BW_METRICS, TextScale::Default).fit(&rows);
        let sideways = Room::sideways(&CLARA_BW_METRICS).fit(&rows);
        assert!(
            sideways.em * 2 >= upright.em * 5 / 2,
            "{upright:?} {sideways:?}"
        );
    }

    #[test]
    fn the_margin_every_line_shares_is_not_drawn() {
        let (margin, columns, lines) = extent(&header());
        assert_eq!((margin, columns, lines), (3, 65, 5));
    }
}
