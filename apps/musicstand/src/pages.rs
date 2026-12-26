//! A page of a score: reading its picture from the shelf, and cutting out
//! the half that goes on the stand.

use crate::library::ScoreLeft;
use crate::shelf::{page_name, Score};
use kobo_image::Picture;
use kobo_sdk::{Context, PictureHandle, ShelfDownload, ShelfProgress, StoreResult, TilePicture};

pub const PAGE_HANDLE: PictureHandle = PictureHandle(1);
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// How far the bottom half reaches back into the top half, so the line being
/// read is still in sight after a half-page turn.
const HALF_OVERLAP: u32 = 14;

/// The score page on the stand.
///
/// The whole page is kept once it has been read, because the turn from its
/// top half to its bottom half is the turn a player makes with both hands
/// busy, and it should not wait for the shelf a second time.
#[derive(Default)]
pub struct ScorePage {
    /// What is drawn. While the next page is on its way this is still the
    /// page before it.
    pub picture: Option<TilePicture>,
    whole: Option<Whole>,
    load: Option<ShelfDownload>,
}

struct Whole {
    name: String,
    page: Picture,
    /// Where the music sits across the page. Both halves share one width, so
    /// a half turn does not change the size of the notes.
    music: Option<(u32, u32)>,
    /// Whether the page has been looked over for its music, which happens
    /// once and only when Staff width asks.
    scanned: bool,
}

impl ScorePage {
    pub fn is_for(&self, name: &str) -> bool {
        self.load.as_ref().is_some_and(|load| load.name() == name)
    }

    pub const fn is_loading(&self) -> bool {
        self.load.is_some()
    }

    /// Lets the page and its picture go, when something else is on the stand.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Puts the half a score is open at on the stand, now if the page is in
    /// hand and otherwise once it has been read. The error is a sentence for
    /// the owner.
    pub fn turn_to(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
    ) -> Result<(), &'static str> {
        let name = page_name(&score.id, left.page.min(score.pages.saturating_sub(1)));
        if self.whole.as_ref().is_some_and(|whole| whole.name == name) {
            self.load = None;
            return self.draw(context, score, left);
        }
        // A read of a page already turned past is given up: its answers are
        // no longer asked after.
        if !self.is_for(&name) {
            let mut load = ShelfDownload::new(name).at_most(MAX_PAGE_BYTES);
            load.start(context);
            self.load = Some(load);
        }
        Ok(())
    }

    /// Takes an answer about the page being read. `None` while there is more
    /// of it to come.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
        result: &StoreResult,
    ) -> Option<Result<(), &'static str>> {
        const UNREADABLE: &str =
            "This page is missing or damaged. Send the score from your computer again.";
        let mut load = self.load.take()?;
        match load.advance(context, result) {
            ShelfProgress::Done => {}
            ShelfProgress::Failed(_) => {
                self.picture = None;
                return Some(Err(UNREADABLE));
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.load = Some(load);
                return None;
            }
        }
        let name = load.name().to_owned();
        let bytes = load.take();
        // The page before is let go first: two pages in memory at once are
        // more than a reader has to spare.
        self.whole = None;
        let Ok(page) = kobo_image::decode(&bytes) else {
            self.picture = None;
            return Some(Err(UNREADABLE));
        };
        drop(bytes);
        self.whole = Some(Whole {
            name,
            page,
            music: None,
            scanned: false,
        });
        Some(self.draw(context, score, left))
    }

    fn draw(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
    ) -> Result<(), &'static str> {
        let Some(whole) = &mut self.whole else {
            return Ok(());
        };
        if left.zoomed && !whole.scanned {
            whole.music = music_span(&whole.page);
            whole.scanned = true;
        }
        let (x, y, width, height) = crop_region(score, left, whole.music);
        let panel = context.metrics().width;
        let crop = whole.page.crop(x, y, width, height).and_then(|crop| {
            match zoomed_size(left.zoomed, crop.width(), crop.height(), panel) {
                Some((wide, tall)) => crop.fit_enlarging(wide, tall),
                None => Ok(crop),
            }
        });
        let Ok(crop) = crop else {
            self.picture = None;
            return Err("This page could not be shown. Send the score from your computer again.");
        };
        self.picture =
            context.put_picture(PAGE_HANDLE, crop.width(), crop.height(), crop.into_grey());
        if self.picture.is_none() {
            return Err("This page is larger than Music Stand can show.");
        }
        Ok(())
    }
}

/// The part of the page to show: a half, and with Staff width on, only the
/// columns `music` says hold the printed music.
///
/// Staff width used to keep the middle two thirds of every page, which cut
/// off clefs, key signatures, bar numbers and the ends of lines on any score
/// printed wider than that. Without a span (a blank page, or music from edge
/// to edge) the whole width is kept.
fn crop_region(score: &Score, left: ScoreLeft, music: Option<(u32, u32)>) -> (u32, u32, u32, u32) {
    let (mut x, mut y, mut width, mut height) = (0, 0, score.width, score.height);
    if let Some((from, across)) = music.filter(|_| left.zoomed) {
        if from
            .checked_add(across)
            .is_some_and(|end| end <= score.width)
            && across > 0
        {
            (x, width) = (from, across);
        }
    }
    let half = height / 2;
    let overlap = height / HALF_OVERLAP;
    if left.bottom_half {
        y = half - overlap;
        height -= y;
    } else {
        height = half + overlap;
    }
    (x, y, width, height)
}

/// Grey at or below this is ink. Paper in a scan is rarely pure white, and
/// faint show-through from the other side of the sheet stays above it.
const INK: u8 = 160;
/// The page is read every fourth column and every second row: a full scan
/// of a two-panel-wide page is six million reads on a single core, and the
/// edge of the music only has to be found to within the margin kept round it.
const INK_COLUMN_STEP: usize = 4;
const INK_ROW_STEP: usize = 2;
/// Dark samples a column needs before it counts as music, so a speck of
/// dust beside the staves does not hold the crop open.
const INK_MIN_SAMPLES: usize = 3;

/// The columns that hold the printed music, as a left edge and a width,
/// with a little paper kept either side.
///
/// Found on the reader from the page it has already decoded, so every score
/// on a shelf gets it, including ones pushed before it existed. A column
/// dark from top to bottom is a scanner's shadow at the edge of the sheet
/// rather than music, and is passed over. The crop is never narrower than
/// half the page: past that the half page is too tall for the panel to
/// grow any wider, and a short title alone on a page would be drawn huge.
/// `None` when the music already reaches both edges or nothing is printed.
fn music_span(picture: &Picture) -> Option<(u32, u32)> {
    let width = usize::try_from(picture.width()).ok()?;
    let height = usize::try_from(picture.height()).ok()?;
    let grey = picture.grey();
    if width == 0 || height == 0 || grey.len() < width * height {
        return None;
    }
    let mut dark = vec![0_usize; width.div_ceil(INK_COLUMN_STEP)];
    let mut rows = 0;
    for row in grey.chunks_exact(width).step_by(INK_ROW_STEP) {
        rows += 1;
        for (count, &shade) in dark.iter_mut().zip(row.iter().step_by(INK_COLUMN_STEP)) {
            *count += usize::from(shade <= INK);
        }
    }
    let shadow = rows * 9 / 10;
    let music = |count: &usize| *count >= INK_MIN_SAMPLES && *count < shadow;
    let first = dark.iter().position(music)? * INK_COLUMN_STEP;
    let last = dark.iter().rposition(music)? * INK_COLUMN_STEP + INK_COLUMN_STEP;
    let margin = width / 50;
    let mut left = first.saturating_sub(margin);
    let mut right = (last + margin).min(width);
    let narrowest = width / 2;
    if right - left < narrowest {
        let centre = (left + right) / 2;
        left = centre.saturating_sub(narrowest / 2).min(width - narrowest);
        right = left + narrowest;
    }
    if left == 0 && right == width {
        return None;
    }
    Some((u32::try_from(left).ok()?, u32::try_from(right - left).ok()?))
}

/// The size to draw a Staff width crop at, when it has to grow.
///
/// The renderer shrinks a page wider than the panel but never enlarges one,
/// so on a page scanned no wider than the panel, cropping the margins drew
/// the staves smaller than the whole page did. The crop is grown until it is
/// as wide as the panel, by no more than the image crate allows. `None` when
/// it is already wide enough or Staff width is off.
fn zoomed_size(zoomed: bool, width: u32, height: u32, panel: i32) -> Option<(u32, u32)> {
    let panel = u32::try_from(panel).ok()?;
    if !zoomed || width == 0 || width >= panel {
        return None;
    }
    let tall = u64::from(height) * u64::from(panel) / u64::from(width);
    Some((panel, u32::try_from(tall).ok()?.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score() -> Score {
        Score {
            id: "score-a".to_owned(),
            title: "Prelude".to_owned(),
            pages: 3,
            width: 1654,
            height: 2339,
        }
    }

    const ZOOMED: ScoreLeft = ScoreLeft {
        page: 0,
        bottom_half: false,
        zoomed: true,
        marked: false,
    };

    /// A white page with dark marks in the columns `from..to`, on every
    /// row from a tenth of the way down to nine tenths.
    fn page_inked(width: u32, height: u32, from: u32, to: u32) -> Picture {
        let mut grey = vec![250_u8; (width * height) as usize];
        for y in height / 10..height * 9 / 10 {
            for x in from..to {
                grey[(y * width + x) as usize] = 20;
            }
        }
        Picture::from_grey(width, height, grey).expect("page")
    }

    #[test]
    fn half_page_crops_overlap_so_the_line_stays_in_sight() {
        let score = score();
        let top = crop_region(&score, ScoreLeft::default(), None);
        let bottom = crop_region(
            &score,
            ScoreLeft {
                bottom_half: true,
                ..ScoreLeft::default()
            },
            None,
        );
        let top_end = top.1 + top.3;
        assert!(bottom.1 < top_end, "halves must overlap");
        assert_eq!(bottom.1 + bottom.3, score.height, "bottom reaches the foot");
    }

    #[test]
    fn staff_width_keeps_every_column_of_music_and_drops_the_margins() {
        let score = score();
        // Music from the clef at 200 to the final bar line at 1500.
        let page = page_inked(score.width, score.height, 200, 1500);
        let music = music_span(&page);
        let plain = crop_region(&score, ScoreLeft::default(), music);
        let zoomed = crop_region(&score, ZOOMED, music);
        assert_eq!(plain.2, score.width, "Staff width off keeps the page");
        assert!(zoomed.2 < plain.2, "{zoomed:?}");
        assert!(zoomed.0 < 200, "the clef was cut: {zoomed:?}");
        assert!(
            zoomed.0 + zoomed.2 >= 1500,
            "the line end was cut: {zoomed:?}"
        );
        assert!(zoomed.0 + zoomed.2 <= score.width);
    }

    #[test]
    fn music_printed_off_centre_is_cropped_where_it_is_not_round_the_middle() {
        // A score set close to the left edge, as a two-thirds centre crop
        // used to cut its clefs and key signatures off.
        let page = page_inked(1654, 2339, 40, 1300);
        let (left, across) = music_span(&page).expect("margins to drop");
        assert!(left <= 40 && left + across >= 1300, "{left} {across}");
        assert!(left + across < 1654);
    }

    #[test]
    fn a_page_without_room_to_crop_is_shown_at_its_whole_width() {
        let score = score();
        let edge_to_edge = page_inked(score.width, score.height, 0, score.width);
        assert_eq!(music_span(&edge_to_edge), None);
        let blank = page_inked(score.width, score.height, 0, 0);
        assert_eq!(music_span(&blank), None);
        let zoomed = crop_region(&score, ZOOMED, None);
        assert_eq!((zoomed.0, zoomed.2), (0, score.width));
    }

    #[test]
    fn a_scanner_shadow_at_the_edge_and_a_speck_of_dust_do_not_count_as_music() {
        let (width, height) = (1654, 2339);
        let mut page = page_inked(width, height, 300, 1300).into_grey();
        for y in 0..height {
            // The shadow runs the full height of the sheet.
            for x in 0..24 {
                page[(y * width + x) as usize] = 30;
            }
        }
        // One dark dot in the right margin.
        page[(1000 * width + 1600) as usize] = 0;
        let page = Picture::from_grey(width, height, page).expect("page");
        let (left, across) = music_span(&page).expect("margins to drop");
        assert!(left > 200 && left <= 300, "{left}");
        assert!(left + across < 1500, "{}", left + across);
    }

    #[test]
    fn a_short_line_alone_on_a_page_is_not_blown_up_past_half_the_page() {
        let page = page_inked(1654, 2339, 800, 900);
        let (left, across) = music_span(&page).expect("margins to drop");
        assert_eq!(across, 1654 / 2);
        assert!(left <= 800 && left + across >= 900);
    }

    /// The renderer never enlarges a picture, so a Staff width crop of a page
    /// no wider than the panel used to draw the staves smaller than the whole
    /// page.
    #[test]
    fn staff_width_grows_a_narrow_crop_to_the_panel_and_leaves_a_wide_one_alone() {
        assert_eq!(zoomed_size(true, 714, 868, 1072), Some((1072, 1303)));
        assert_eq!(zoomed_size(true, 1102, 1403, 1072), None);
        assert_eq!(zoomed_size(false, 1072, 868, 1072), None);
    }
}
