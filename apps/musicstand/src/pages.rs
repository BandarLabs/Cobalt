//! A page of a score: reading its picture from the shelf, or having it drawn
//! from the score's PDF, and cutting out the half that goes on the stand.

use crate::library::ScoreLeft;
use crate::shelf::{page_name, pdf_name, Score};
use kobo_image::Picture;
use kobo_sdk::{
    Context, PictureHandle, ShelfDownload, ShelfProgress, StoreResult, Task, TaskError, TaskId,
    TaskOutcome, TilePicture,
};

pub const PAGE_HANDLE: PictureHandle = PictureHandle(1);
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// How far the bottom half reaches back into the top half, so the line being
/// read is still in sight after a half-page turn.
const HALF_OVERLAP: u32 = 14;

/// The box a PDF page is drawn into, which it fills without being stretched.
///
/// Larger than any panel, so that Staff width still has detail to enlarge, and
/// as large as one answer from the runtime may be. Its shape is that of A4
/// paper; a letter page is as wide in it and a little shorter.
const PDF_BOX: (u16, u16) = (1722, 2435);

const UNREADABLE: &str =
    "This page is missing or damaged. Send the score from your computer again.";
const LOCKED: &str = "This PDF needs a password. Send a copy without one from your computer.";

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
    /// The PDF page being drawn, and the name it goes by here.
    drawing: Option<(TaskId, String)>,
    /// The page after the one on the stand, drawn before it is asked for. A
    /// page takes the reader a moment, and the turn to it comes in the middle
    /// of a line of music.
    ahead: Option<(String, Picture)>,
    /// The page the owner turned to and is waiting for, when it is still to
    /// be drawn.
    wanted: Option<String>,
}

/// What came of a PDF page that was being drawn.
pub struct Drawn {
    /// How many pages the PDF has.
    pub pages: Option<u32>,
    /// Whether it is the page on the stand, and whether that went well.
    /// `None` for one drawn ahead of time, which changes nothing in sight.
    pub shown: Option<Result<(), &'static str>>,
}

/// What a page of a PDF goes by, where a picture goes by its shelf file.
fn pdf_page_name(id: &str, page: u32) -> String {
    format!("{}#{page}", pdf_name(id))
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

impl Whole {
    const fn new(name: String, page: Picture) -> Self {
        Self {
            name,
            page,
            music: None,
            scanned: false,
        }
    }
}

impl ScorePage {
    pub fn is_for(&self, name: &str) -> bool {
        self.load.as_ref().is_some_and(|load| load.name() == name)
    }

    pub const fn is_loading(&self) -> bool {
        self.load.is_some() || self.wanted.is_some()
    }

    /// Lets the page and its picture go, when something else is on the stand.
    pub fn clear(&mut self, context: &mut Context) {
        if let Some((task, _)) = self.drawing.take() {
            context.cancel(task);
        }
        *self = Self::default();
    }

    /// Has a page of a PDF drawn, in place of any other that was being drawn.
    fn have_drawn(&mut self, context: &mut Context, score: &Score, page: u32) -> bool {
        let name = pdf_page_name(&score.id, page);
        if let Some((task, drawing)) = self.drawing.take() {
            if drawing == name {
                self.drawing = Some((task, drawing));
                return true;
            }
            context.cancel(task);
        }
        self.drawing = context
            .spawn(Task::PdfPage {
                id: pdf_name(&score.id),
                shelf: true,
                page,
                pane: 0,
                width: PDF_BOX.0,
                height: PDF_BOX.1,
                colour: false,
            })
            .map(|task| (task, name));
        self.drawing.is_some()
    }

    fn turn_to_pdf(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
        name: String,
    ) -> Result<(), &'static str> {
        if let Some((_, page)) = self.ahead.take_if(|(ahead, _)| *ahead == name) {
            self.whole = Some(Whole::new(name, page));
            self.wanted = None;
            let shown = self.draw(context, left);
            self.look_ahead(context, score, left.page);
            return shown;
        }
        self.ahead = None;
        if !self.have_drawn(context, score, left.page) {
            self.wanted = None;
            self.picture = None;
            return Err(UNREADABLE);
        }
        self.wanted = Some(name);
        Ok(())
    }

    fn look_ahead(&mut self, context: &mut Context, score: &Score, page: u32) {
        if page + 1 < score.pages {
            let _ = self.have_drawn(context, score, page + 1);
        }
    }

    /// Takes the answer to a page that was being drawn, or `None` when the
    /// answer is to something else.
    pub fn on_task(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
        task: TaskId,
        outcome: TaskOutcome,
    ) -> Option<Drawn> {
        let (_, name) = self.drawing.take_if(|(drawing, _)| *drawing == task)?;
        let asked = self.wanted.as_ref() == Some(&name);
        let read = match outcome {
            TaskOutcome::Completed(bytes) => read_drawn(bytes).ok_or(UNREADABLE),
            TaskOutcome::Failed(TaskError::Unauthorized) => Err(LOCKED),
            _ => Err(UNREADABLE),
        };
        let pages = read.as_ref().ok().map(|(pages, _)| *pages);
        if !asked {
            // One that failed ahead of time is asked for again if it is ever
            // turned to, and says why then.
            self.ahead = read.ok().map(|(_, page)| (name, page));
            return Some(Drawn { pages, shown: None });
        }
        self.wanted = None;
        self.whole = None;
        let shown = match read {
            Ok((count, page)) => {
                self.whole = Some(Whole::new(name, page));
                let shown = self.draw(context, left);
                let score = Score {
                    pages: count,
                    ..score.clone()
                };
                self.look_ahead(context, &score, left.page);
                shown
            }
            Err(why) => {
                self.picture = None;
                Err(why)
            }
        };
        Some(Drawn {
            pages,
            shown: Some(shown),
        })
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
        let name = if score.pdf {
            pdf_page_name(&score.id, left.page)
        } else {
            page_name(&score.id, left.page.min(score.pages.saturating_sub(1)))
        };
        if self.whole.as_ref().is_some_and(|whole| whole.name == name) {
            self.load = None;
            self.wanted = None;
            return self.draw(context, left);
        }
        if score.pdf {
            return self.turn_to_pdf(context, score, left, name);
        }
        if let Some(bytes) = crate::included::page(&name) {
            self.load = None;
            return self.take_page(context, left, name, bytes);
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
        left: ScoreLeft,
        result: &StoreResult,
    ) -> Option<Result<(), &'static str>> {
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
        Some(self.take_page(context, left, name, &bytes))
    }

    fn take_page(
        &mut self,
        context: &mut Context,
        left: ScoreLeft,
        name: String,
        bytes: &[u8],
    ) -> Result<(), &'static str> {
        // The page before is let go first: two pages in memory at once are
        // more than a reader has to spare.
        self.whole = None;
        let Ok(page) = kobo_image::decode(bytes) else {
            self.picture = None;
            return Err(UNREADABLE);
        };
        self.whole = Some(Whole::new(name, page));
        self.draw(context, left)
    }

    fn draw(&mut self, context: &mut Context, left: ScoreLeft) -> Result<(), &'static str> {
        let Some(whole) = &mut self.whole else {
            return Ok(());
        };
        if left.zoomed && !whole.scanned {
            whole.music = music_span(&whole.page);
            whole.scanned = true;
        }
        let size = (whole.page.width(), whole.page.height());
        let (x, y, width, height) = crop_region(size, left, whole.music);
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

/// The page the runtime drew, and how many the PDF has: four numbers, for the
/// count, the width, the height and the channels, and then the grey pixels.
fn read_drawn(mut bytes: Vec<u8>) -> Option<(u32, Picture)> {
    let mut numbers = bytes
        .get(..16)?
        .chunks_exact(4)
        .map(|number| u32::from_be_bytes([number[0], number[1], number[2], number[3]]));
    let (pages, width, height, channels) = (
        numbers.next()?,
        numbers.next()?,
        numbers.next()?,
        numbers.next()?,
    );
    if pages == 0 || channels != 1 {
        return None;
    }
    // Moved down in place: a second copy of a page this size is four
    // megabytes the reader need not find.
    bytes.drain(..16);
    Some((pages, Picture::from_grey(width, height, bytes).ok()?))
}

/// The part of the page to show: a half, and with Staff width on, only the
/// columns `music` says hold the printed music.
///
/// Staff width used to keep the middle two thirds of every page, which cut
/// off clefs, key signatures, bar numbers and the ends of lines on any score
/// printed wider than that. Without a span (a blank page, or music from edge
/// to edge) the whole width is kept.
fn crop_region(
    size: (u32, u32),
    left: ScoreLeft,
    music: Option<(u32, u32)>,
) -> (u32, u32, u32, u32) {
    let (mut x, mut y, (mut width, mut height)) = (0, 0, size);
    if let Some((from, across)) = music.filter(|_| left.zoomed) {
        if from.checked_add(across).is_some_and(|end| end <= size.0) && across > 0 {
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

    const PAGE: (u32, u32) = (1654, 2339);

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
        let top = crop_region(PAGE, ScoreLeft::default(), None);
        let bottom = crop_region(
            PAGE,
            ScoreLeft {
                bottom_half: true,
                ..ScoreLeft::default()
            },
            None,
        );
        let top_end = top.1 + top.3;
        assert!(bottom.1 < top_end, "halves must overlap");
        assert_eq!(bottom.1 + bottom.3, PAGE.1, "bottom reaches the foot");
    }

    #[test]
    fn staff_width_keeps_every_column_of_music_and_drops_the_margins() {
        // Music from the clef at 200 to the final bar line at 1500.
        let page = page_inked(PAGE.0, PAGE.1, 200, 1500);
        let music = music_span(&page);
        let plain = crop_region(PAGE, ScoreLeft::default(), music);
        let zoomed = crop_region(PAGE, ZOOMED, music);
        assert_eq!(plain.2, PAGE.0, "Staff width off keeps the page");
        assert!(zoomed.2 < plain.2, "{zoomed:?}");
        assert!(zoomed.0 < 200, "the clef was cut: {zoomed:?}");
        assert!(
            zoomed.0 + zoomed.2 >= 1500,
            "the line end was cut: {zoomed:?}"
        );
        assert!(zoomed.0 + zoomed.2 <= PAGE.0);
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
        let edge_to_edge = page_inked(PAGE.0, PAGE.1, 0, PAGE.0);
        assert_eq!(music_span(&edge_to_edge), None);
        let blank = page_inked(PAGE.0, PAGE.1, 0, 0);
        assert_eq!(music_span(&blank), None);
        let zoomed = crop_region(PAGE, ZOOMED, None);
        assert_eq!((zoomed.0, zoomed.2), (0, PAGE.0));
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
