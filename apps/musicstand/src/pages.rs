//! A page of a score: reading its picture from the shelf, or having it drawn
//! from the score's PDF, and making of it what goes on the stand: a whole
//! page, the half way of a turn between two, or half of a page.

use crate::library::ScoreLeft;
use crate::shelf::{page_name, pdf_name, Score};
use kobo_image::Picture;
use kobo_sdk::{
    Context, DisplayMetrics, PictureHandle, ShelfDownload, ShelfProgress, StoreResult, Task,
    TaskError, TaskId, TaskOutcome, TilePicture,
};
use std::ops::Range;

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

/// What is said when the half turn has no next page to show.
const NEXT_UNREADABLE: &str =
    "The next page is missing or damaged. Send the score from your computer again.";

/// Whether a score is shown half a page at a time.
///
/// Held upright the reader has the shape of a sheet of music, and half a page
/// on it leaves the rest of the panel white without printing the notes any
/// larger. So the whole page is shown there. Held sideways, or with the
/// margins cropped off, half a page is as much as is large enough to read.
pub fn by_halves(zoomed: bool, metrics: &DisplayMetrics) -> bool {
    zoomed || metrics.width > metrics.height
}

/// The score page on the stand, and the page after it.
///
/// The next page is read, or drawn, before it is asked for. It is half of what
/// the first tap of a turn shows, and that tap comes in the middle of a line
/// of music from a player with both hands busy.
#[derive(Default)]
pub struct ScorePage {
    /// What is drawn. While a page is on its way this is still the one
    /// before it.
    pub picture: Option<TilePicture>,
    /// No more than the two pages that are of use now.
    held: Vec<Page>,
    fetching: Option<Fetching>,
    /// The pages that could not be had since the last turn, and why.
    failed: Vec<(String, &'static str)>,
    /// The owner has turned to a page that is still on its way.
    waiting: bool,
}

/// A page on its way here.
enum Fetching {
    Shelf(ShelfDownload),
    /// Being drawn from a PDF, with the name the page goes by here.
    Drawn(TaskId, String),
}

impl Fetching {
    fn name(&self) -> &str {
        match self {
            Self::Shelf(load) => load.name(),
            Self::Drawn(_, name) => name,
        }
    }
}

/// What came of a PDF page that was being drawn.
pub struct Drawn {
    /// How many pages the PDF has.
    pub pages: Option<u32>,
    /// Whether the stand has changed, and whether that went well. `None` for
    /// a page drawn ahead of time, which changes nothing in sight.
    pub shown: Option<Result<(), &'static str>>,
}

/// What a page goes by: its shelf file, and for a PDF the page in it too.
fn name_of(score: &Score, page: u32) -> String {
    if score.pdf {
        format!("{}#{page}", pdf_name(&score.id))
    } else {
        page_name(&score.id, page)
    }
}

struct Page {
    name: String,
    picture: Picture,
    /// The page as large as the panel holds it, once it has been shown so.
    fitted: Option<Fitted>,
    /// Where the music sits across the page. Both halves share one width, so
    /// a half turn does not change the size of the notes.
    music: Option<(u32, u32)>,
    /// Whether the page has been looked over for its music, which happens
    /// once and only when Staff width asks.
    scanned: bool,
}

impl Page {
    const fn new(name: String, picture: Picture) -> Self {
        Self {
            name,
            picture,
            fitted: None,
            music: None,
            scanned: false,
        }
    }

    /// The whole page on a panel of this size. Scaling a page is slow on a
    /// reader, so it is done once, and for the next page ahead of the turn.
    fn fit(&mut self, panel: (u32, u32)) -> Option<&Fitted> {
        if self.fitted.as_ref().is_none_or(|fit| fit.panel != panel) {
            self.fitted = Fitted::new(&self.picture, panel);
        }
        self.fitted.as_ref()
    }

    /// The half of the page that `left` is at, as wide as the panel.
    fn half(&mut self, left: ScoreLeft, panel: u32) -> Option<Picture> {
        if left.zoomed && !self.scanned {
            self.music = music_span(&self.picture);
            self.scanned = true;
        }
        let size = (self.picture.width(), self.picture.height());
        let (x, y, width, height) = crop_region(size, left, self.music);
        let crop = self.picture.crop(x, y, width, height).ok()?;
        match zoomed_size(left.zoomed, crop.width(), crop.height(), panel) {
            Some((wide, tall)) => crop.fit_enlarging(wide, tall).ok(),
            None => Some(crop),
        }
    }
}

fn panel_of(metrics: &DisplayMetrics) -> (u32, u32) {
    let pixels = |length: i32| u32::try_from(length).unwrap_or(0);
    (pixels(metrics.width), pixels(metrics.height))
}

impl ScorePage {
    pub fn is_for(&self, name: &str) -> bool {
        matches!(&self.fetching, Some(Fetching::Shelf(load)) if load.name() == name)
    }

    pub const fn is_loading(&self) -> bool {
        self.waiting
    }

    /// Lets the pages and the picture go, when something else is on the
    /// stand.
    pub fn clear(&mut self, context: &mut Context) {
        self.give_up(context);
        *self = Self::default();
    }

    /// Stops fetching. A shelf read has nothing to stop: its answers are no
    /// longer asked after.
    fn give_up(&mut self, context: &mut Context) {
        if let Some(Fetching::Drawn(task, _)) = self.fetching.take() {
            context.cancel(task);
        }
    }

    /// Asks for a page, in place of any other that was asked for. Says
    /// whether it is on its way.
    fn fetch(&mut self, context: &mut Context, score: &Score, page: u32) -> bool {
        let name = name_of(score, page);
        if self.fetching.as_ref().is_some_and(|on| on.name() == name) {
            return true;
        }
        self.give_up(context);
        self.fetching = if score.pdf {
            context
                .spawn(Task::PdfPage {
                    id: pdf_name(&score.id),
                    shelf: true,
                    page,
                    pane: 0,
                    width: PDF_BOX.0,
                    height: PDF_BOX.1,
                    colour: false,
                })
                .map(|task| Fetching::Drawn(task, name))
        } else {
            let mut load = ShelfDownload::new(name).at_most(MAX_PAGE_BYTES);
            load.start(context);
            Some(Fetching::Shelf(load))
        };
        self.fetching.is_some()
    }

    /// Puts the place a score is open at on the stand, now if its pages are
    /// in hand and otherwise once they are. The error is a sentence for the
    /// owner.
    pub fn turn_to(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
    ) -> Result<(), &'static str> {
        // A page that failed is asked for again when it is turned to again.
        self.failed.clear();
        self.go_on(context, score, left)
    }

    /// Shows the place if it can be shown, and fetches the next page that is
    /// missing either way.
    fn go_on(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
    ) -> Result<(), &'static str> {
        let first = if score.pdf {
            left.page
        } else {
            left.page.min(score.pages.saturating_sub(1))
        };
        let mut wanted = vec![first];
        if first + 1 < score.pages {
            wanted.push(first + 1);
        }
        let halves = by_halves(left.zoomed, &context.metrics());
        // Half way through a turn both pages are in sight.
        let in_sight = if left.bottom_half && !halves {
            wanted.len()
        } else {
            1
        };
        let names: Vec<String> = wanted.iter().map(|page| name_of(score, *page)).collect();
        self.held.retain(|page| names.contains(&page.name));
        let unwanted = |on: &Fetching| !names.iter().any(|name| name == on.name());
        if self.fetching.as_ref().is_some_and(unwanted) {
            self.give_up(context);
        }
        self.waiting = false;
        for (at, (page, name)) in wanted.iter().zip(&names).enumerate().take(in_sight) {
            if self.held.iter().any(|held| held.name == *name) {
                continue;
            }
            if let Some(bytes) = crate::included::page(name) {
                if let Ok(picture) = kobo_image::decode(bytes) {
                    self.held.push(Page::new(name.clone(), picture));
                    continue;
                }
            }
            let failed = self.failed.iter().find(|(failed, _)| failed == name);
            let why = match failed.map(|(_, why)| *why) {
                Some(why) => why,
                None if self.fetch(context, score, *page) => {
                    self.waiting = true;
                    return Ok(());
                }
                None => UNREADABLE,
            };
            if at == 0 {
                self.picture = None;
                return Err(why);
            }
            // The page being played stays, rather than going for a message
            // about one that nobody is reading yet.
            self.draw(context, &names[..1], halves, left)?;
            return Err(NEXT_UNREADABLE);
        }
        let shown = self.draw(context, &names[..in_sight], halves, left);
        self.look_ahead(context, score, &wanted, &names);
        shown
    }

    /// Fetches the page after the one on the stand, when it is not here. An
    /// included page is at hand whenever it is turned to.
    fn look_ahead(
        &mut self,
        context: &mut Context,
        score: &Score,
        pages: &[u32],
        names: &[String],
    ) {
        let (Some(page), Some(name)) = (pages.get(1), names.get(1)) else {
            return;
        };
        let known = self.held.iter().any(|held| held.name == *name)
            || self.failed.iter().any(|(failed, _)| failed == name)
            || crate::included::page(name).is_some();
        if !known {
            let _ = self.fetch(context, score, *page);
        }
    }

    /// Takes a page that was fetched. The answer is `None` when it was
    /// fetched ahead of time, which changes nothing in sight.
    fn arrived(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
        name: String,
        read: Result<Picture, &'static str>,
    ) -> Option<Result<(), &'static str>> {
        match read {
            Ok(picture) => {
                let mut page = Page::new(name, picture);
                let metrics = context.metrics();
                if !by_halves(left.zoomed, &metrics) {
                    page.fit(panel_of(&metrics));
                }
                self.held.push(page);
            }
            Err(why) => self.failed.push((name, why)),
        }
        self.waiting.then(|| self.go_on(context, score, left))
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
        let ours =
            |on: &mut Fetching| matches!(on, Fetching::Drawn(drawing, _) if *drawing == task);
        let Some(Fetching::Drawn(_, name)) = self.fetching.take_if(ours) else {
            return None;
        };
        let (pages, read) = match outcome {
            TaskOutcome::Completed(bytes) => match read_drawn(bytes) {
                Some((pages, picture)) => (Some(pages), Ok(picture)),
                None => (None, Err(UNREADABLE)),
            },
            TaskOutcome::Failed(TaskError::Unauthorized) => (None, Err(LOCKED)),
            _ => (None, Err(UNREADABLE)),
        };
        let score = Score {
            pages: pages.unwrap_or(score.pages),
            ..score.clone()
        };
        let shown = self.arrived(context, &score, left, name, read);
        Some(Drawn { pages, shown })
    }

    /// Takes an answer about the page being read. `None` while there is more
    /// of it to come, and for a page read ahead of time.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        score: &Score,
        left: ScoreLeft,
        result: &StoreResult,
    ) -> Option<Result<(), &'static str>> {
        let Some(Fetching::Shelf(load)) = &mut self.fetching else {
            return None;
        };
        let read = match load.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return None,
            ShelfProgress::Done => kobo_image::decode(load.bytes()).map_err(|_| UNREADABLE),
            ShelfProgress::Failed(_) => Err(UNREADABLE),
        };
        let name = load.name().to_owned();
        self.fetching = None;
        self.arrived(context, score, left, name, read)
    }

    /// Draws the pages of these names, which are held: one, or two for the
    /// half way of a turn.
    fn draw(
        &mut self,
        context: &mut Context,
        names: &[String],
        halves: bool,
        left: ScoreLeft,
    ) -> Result<(), &'static str> {
        let panel = panel_of(&context.metrics());
        let mut pages: Vec<&mut Page> = Vec::new();
        for page in &mut self.held {
            if names.contains(&page.name) {
                pages.push(page);
            }
        }
        // The page being played first, whichever of them was fetched first.
        pages.sort_by_key(|page| names.iter().position(|name| *name == page.name));
        let drawn = match pages.as_mut_slice() {
            [page] if halves => page
                .half(left, panel.0)
                .map(|half| (half.width(), half.height(), half.into_grey())),
            [page] => page
                .fit(panel)
                .map(|fit| (panel.0, panel.1, fit.grey.clone())),
            [page, next] => match (page.fit(panel), next.fit(panel)) {
                (Some(page), Some(next)) => Some((panel.0, panel.1, half_turned(page, next))),
                _ => None,
            },
            _ => None,
        };
        let Some((width, height, grey)) = drawn else {
            self.picture = None;
            return Err("This page could not be shown. Send the score from your computer again.");
        };
        self.picture = context.put_picture(PAGE_HANDLE, width, height, grey);
        if self.picture.is_none() {
            return Err("This page is larger than Music Stand can show.");
        }
        Ok(())
    }
}

/// A page in the middle of a white panel, as large as fits.
struct Fitted {
    panel: (u32, u32),
    grey: Vec<u8>,
    /// The rows of the panel the page is on.
    rows: Range<usize>,
}

impl Fitted {
    fn new(page: &Picture, panel: (u32, u32)) -> Option<Self> {
        let page = page.fit_enlarging(panel.0, panel.1).ok()?;
        let size = |length: u32| usize::try_from(length).ok();
        let (width, height) = (size(panel.0)?, size(panel.1)?);
        let (across, down) = (size(page.width())?, size(page.height())?);
        let (x, y) = (
            width.checked_sub(across)? / 2,
            height.checked_sub(down)? / 2,
        );
        let mut grey = vec![u8::MAX; width * height];
        for (to, from) in grey
            .chunks_exact_mut(width)
            .skip(y)
            .zip(page.grey().chunks_exact(across))
        {
            to[x..x + across].copy_from_slice(from);
        }
        Some(Self {
            panel,
            grey,
            rows: y..y + down,
        })
    }

    fn width(&self) -> usize {
        self.grey.len() / usize::try_from(self.panel.1).unwrap_or(1).max(1)
    }

    /// The row in `rows` with the least printed around it, which on a page of
    /// music is the space between two lines of it. Of several as empty as
    /// each other, the one nearest `near`.
    fn quietest(&self, rows: Range<usize>, near: usize) -> usize {
        let ink: Vec<usize> = self
            .grey
            .chunks_exact(self.width().max(1))
            .skip(rows.start)
            .take(rows.len())
            .map(|row| row.iter().filter(|shade| **shade <= INK).count())
            .collect();
        let around = |at: usize| -> usize {
            let to = (at + GAP + 1).min(ink.len());
            ink[at.saturating_sub(GAP)..to].iter().sum()
        };
        let least = (0..ink.len()).map(around).min().unwrap_or(0);
        (0..ink.len())
            .filter(|at| around(*at) <= least + INK_MIN_SAMPLES)
            .map(|at| rows.start + at)
            .min_by_key(|row| row.abs_diff(near))
            .unwrap_or(near)
    }
}

/// How many clear rows either side make a space between lines of music. Less
/// than there is between any two, and more than between a note and its slur.
const GAP: usize = 5;
/// The shade of the line between the two pages of a half turn.
const DIVIDER: u8 = 0x88;

/// The first tap of a turn: the next page above, and below it the foot of the
/// page that is still being played, exactly where it was.
///
/// The change is made between two lines of music of the page being played, and
/// the next page stops at its own last space above that. So no line of music
/// is cut through on either.
fn half_turned(page: &Fitted, next: &Fitted) -> Vec<u8> {
    let span = page.rows.len();
    let middle = page.rows.start + span / 2;
    let cut = page.quietest(middle - span / 8..middle + span / 8, middle);
    let end = next.quietest(cut.saturating_sub(span / 5)..cut, cut);
    let width = page.width();
    let mut grey = page.grey.clone();
    let (above, below) = grey.split_at_mut(cut * width);
    above.fill(u8::MAX);
    above[..end * width].copy_from_slice(&next.grey[..end * width]);
    let margin = width / 24;
    let thick = (page.grey.len() / width.max(1) / 500).max(1);
    let from = above.len() - (thick * width).min(above.len());
    for row in above[from..]
        .chunks_exact_mut(width)
        .chain(below.chunks_exact_mut(width).take(thick))
    {
        row[margin..width - margin].fill(DIVIDER);
    }
    grey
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
fn zoomed_size(zoomed: bool, width: u32, height: u32, panel: u32) -> Option<(u32, u32)> {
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

    /// Staves of five lines on white, one every `pitch` rows from `first`.
    fn staves(first: u32, pitch: u32) -> Picture {
        let (width, height) = (PANEL.0, PANEL.1);
        let mut grey = vec![255_u8; (width * height) as usize];
        for top in (first..height - 60).step_by(pitch as usize) {
            for line in 0..5 {
                let row = ((top + line * 10) * width) as usize;
                grey[row + 60..row + width as usize - 60].fill(0);
            }
            // The bar line ties the five into one line of music.
            for y in top..top + 41 {
                grey[(y * width + 500) as usize] = 0;
            }
        }
        Picture::from_grey(width, height, grey).expect("a page")
    }

    const PANEL: (u32, u32) = (1072, 1448);

    #[test]
    fn a_half_turn_shows_the_next_page_above_and_cuts_through_no_line_of_music() {
        for (first, pitch) in [(40, 90), (71, 90), (25, 130), (60, 213)] {
            let page = Fitted::new(&staves(40, 97), PANEL).expect("fits");
            let next = Fitted::new(&staves(first, pitch), PANEL).expect("fits");
            let turned = half_turned(&page, &next);
            let width = PANEL.0 as usize;
            let row = |grey: &[u8], y: usize| grey[y * width..(y + 1) * width].to_vec();
            let divider = (0..1448)
                .find(|y| turned[y * width + 536] == DIVIDER)
                .expect("a line between the two");
            assert!((543..=905).contains(&divider), "{divider}");
            for y in divider + 8..1448 {
                assert_eq!(row(&turned, y), row(&page.grey, y), "the foot moved at {y}");
            }
            // Above, whole staves of the next page and then nothing.
            let printed = |grey: &[u8], to: usize| {
                (0..to)
                    .filter(|y| grey[y * width + 100] == 0)
                    .collect::<Vec<_>>()
            };
            let above = printed(&turned, divider);
            assert_eq!(above.len() % 5, 0, "a staff of the next page was cut");
            assert_eq!(above, printed(&next.grey, divider)[..above.len()]);
            assert!(above.len() >= 10, "{}", above.len());
            // And whole staves of the page below.
            let below = printed(&turned, 1448).len() - above.len();
            assert_eq!(below % 5, 0, "a staff of the page was cut");
        }
    }

    #[test]
    fn pages_of_any_shape_are_shown_whole_and_a_blank_or_solid_one_turns_too() {
        let shapes = [(300, 420), (2100, 900), (500, 2400), (1072, 1448)];
        for (width, height) in shapes {
            for shade in [0, 255] {
                let grey = vec![shade; (width * height) as usize];
                let page = Picture::from_grey(width, height, grey).expect("a page");
                let fit = Fitted::new(&page, PANEL).expect("fits");
                assert_eq!(fit.grey.len(), 1072 * 1448);
                assert_eq!(half_turned(&fit, &fit).len(), 1072 * 1448);
            }
        }
    }
}
