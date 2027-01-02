//! From the Library's picture of a page to what the panel shows.
//!
//! The scans were made from microfilm. Most have a strip of black film round
//! the page, and many are grey all over, with print that is only a little
//! darker than the paper. Both would waste a panel of sixteen greys, so the
//! film is cut away and the page is drawn with its own darkest ink as black
//! and its own paper as white.

use crate::region::{Region, ALL};
use kobo_image::{ImageError, Picture, PANEL_GREYS};

/// The film is looked for in squares this many pixels across, so that a speck
/// of dust on it is averaged away.
const SQUARE: u32 = 8;

/// The least difference between ink and paper that is taken for print.
const FAINTEST: u8 = 40;

/// A page's picture, and what was learned from looking at it once.
#[derive(Clone, Debug)]
pub struct Scan {
    picture: Picture,
    /// The page without the film around it.
    pub page: Region,
    tones: Tones,
}

/// A picture ready for the panel, and where the page lies in it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Drawn {
    pub grey: Vec<u8>,
    /// Left, top, width and height of the page on the panel.
    pub page: (u32, u32, u32, u32),
}

impl Scan {
    pub fn read(bytes: &[u8]) -> Result<Self, ImageError> {
        let picture = kobo_image::decode(bytes)?;
        let page = page_within(&picture);
        let tones = Tones::of(&picture, page);
        Ok(Self {
            picture,
            page,
            tones,
        })
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.picture.width(), self.picture.height())
    }

    /// The whole page, as large as the panel allows.
    pub fn whole(&self, panel: (u32, u32)) -> Result<Drawn, ImageError> {
        let (left, top, width, height) = self.page.pixels(self.size());
        let page = self
            .picture
            .crop(left, top, width, height)?
            .fit_enlarging(panel.0, panel.1)?;
        self.drawn(&page, panel, true)
    }

    /// Part of the page enlarged from this small picture. It is soft, and it
    /// is there at once: the sharp one takes its place when it arrives.
    pub fn enlarged(&self, part: Region, panel: (u32, u32)) -> Result<Drawn, ImageError> {
        let (left, top, width, height) = part.pixels(self.size());
        let cut = self.picture.crop(left, top, width, height)?;
        let shown = u64::from(panel.0) * u64::from(height) / u64::from(width.max(1));
        let shown = u32::try_from(shown).unwrap_or(panel.1).clamp(1, panel.1);
        self.drawn(&cut.cover(panel.0, shown)?, panel, false)
    }

    /// Part of the page as the Library cut it, drawn in the tones of the whole
    /// page so that a move does not change the colour of the paper.
    pub fn sharp(&self, bytes: &[u8], panel: (u32, u32)) -> Result<Drawn, ImageError> {
        let cut = kobo_image::decode(bytes)?.fit_enlarging(panel.0, panel.1.saturating_add(4))?;
        let height = cut.height().min(panel.1);
        self.drawn(&cut.crop(0, 0, cut.width(), height)?, panel, false)
    }

    fn drawn(&self, page: &Picture, panel: (u32, u32), middle: bool) -> Result<Drawn, ImageError> {
        let (width, height) = (page.width().min(panel.0), page.height().min(panel.1));
        let left = (panel.0 - width) / 2;
        let top = if middle { (panel.1 - height) / 2 } else { 0 };
        let row = panel.0 as usize;
        let mut canvas = vec![255_u8; row * panel.1 as usize];
        let table = self.tones.table();
        for (y, line) in page
            .grey()
            .chunks_exact(page.width() as usize)
            .take(height as usize)
            .enumerate()
        {
            let at = (top as usize + y) * row + left as usize;
            for (to, from) in canvas[at..at + width as usize].iter_mut().zip(line) {
                *to = table[usize::from(*from)];
            }
        }
        let mut canvas = Picture::from_grey(panel.0, panel.1, canvas)?;
        canvas.dither(PANEL_GREYS);
        Ok(Drawn {
            grey: canvas.into_grey(),
            page: (left, top, width, height),
        })
    }
}

/// How dark the ink of a page is, and how light its paper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Tones {
    ink: u8,
    paper: u8,
}

impl Tones {
    fn of(picture: &Picture, page: Region) -> Self {
        let (left, top, width, height) = page.pixels((picture.width(), picture.height()));
        let mut counts = [0_u32; 256];
        let mut seen = 0_u32;
        // One pixel in nine is plenty to tell ink from paper.
        for y in (top..top + height).step_by(3) {
            let start = (y * picture.width() + left) as usize;
            for grey in picture.grey()[start..start + width as usize]
                .iter()
                .step_by(3)
            {
                counts[usize::from(*grey)] += 1;
                seen += 1;
            }
        }
        let below = |percent: u32| {
            let mut passed = 0_u32;
            for (grey, count) in (0_u8..=255).zip(counts) {
                passed += count;
                if passed * 100 >= seen * percent {
                    return grey;
                }
            }
            255
        };
        let (ink, paper) = (below(2), below(70));
        // The grain of the paper is let go to white with it.
        let grain = paper.saturating_sub(ink) / 8;
        let paper = paper.saturating_sub(grain);
        Self {
            // A page with hardly any contrast is blank. Stretching it would
            // turn its dirt into print, so its ink is taken to be darker than
            // anything on it.
            ink: ink.min(paper.saturating_sub(FAINTEST)),
            paper,
        }
    }

    fn table(self) -> [u8; 256] {
        let range = u32::from(self.paper.saturating_sub(self.ink).max(FAINTEST));
        let mut table = [0_u8; 256];
        for (from, to) in (0_u8..=255).zip(table.iter_mut()) {
            let light = u32::from(from.saturating_sub(self.ink)) * 255 / range;
            *to = u8::try_from(light).unwrap_or(255);
        }
        table
    }
}

/// Finds the page inside the black film.
///
/// Each side is walked inwards for as long as the lines are mostly dark, and
/// for no more than a sixteenth of the way, so that a black advertisement or a
/// heavy headline is never taken for film.
fn page_within(picture: &Picture) -> Region {
    let (across, down) = (picture.width() / SQUARE, picture.height() / SQUARE);
    if across < 16 || down < 16 {
        return Region::WHOLE;
    }
    let (across, down) = (across as usize, down as usize);
    let square = SQUARE as usize;
    let row = picture.width() as usize;
    let mut means = vec![0_u32; across * down];
    for (y, line) in picture.grey().chunks_exact(row).enumerate() {
        if y / square >= down {
            break;
        }
        for (x, part) in line.chunks_exact(square).take(across).enumerate() {
            means[y / square * across + x] += part.iter().map(|grey| u32::from(*grey)).sum::<u32>();
        }
    }
    let mut sorted = means.clone();
    sorted.sort_unstable();
    let dark = sorted[sorted.len() * 3 / 4] / 2;
    let is_dark = |x: usize, y: usize| means[y * across + x] < dark;
    // The corners belong to two sides at once, so each side is judged by the
    // three quarters of it in the middle.
    let rows = down / 8..down - down / 8;
    let columns = across / 8..across - across / 8;
    let column_is_film = |x: usize| {
        let black = rows.clone().filter(|y| is_dark(x, *y)).count();
        black * 100 > rows.len() * 45
    };
    let row_is_film = |y: usize| {
        let black = columns.clone().filter(|x| is_dark(*x, y)).count();
        black * 100 > columns.len() * 45
    };
    let left = film(across, column_is_film);
    let right = film(across, |x| column_is_film(across - 1 - x));
    let top = film(down, row_is_film);
    let bottom = film(down, |y| row_is_film(down - 1 - y));
    let share = |squares: usize, side: u32| {
        u32::try_from(squares).unwrap_or(0) * SQUARE * ALL / side.max(1)
    };
    let (left, right) = (share(left, picture.width()), share(right, picture.width()));
    let (top, bottom) = (
        share(top, picture.height()),
        share(bottom, picture.height()),
    );
    Region {
        left,
        top,
        width: ALL - left - right,
        height: ALL - top - bottom,
    }
}

/// How many lines from one side are film. One lighter line is stepped over,
/// because the film often has a scratch or a bright edge beside the page.
fn film(side: usize, is_film: impl Fn(usize) -> bool) -> usize {
    let mut last = 0;
    for line in 0..(side / 16).max(1) {
        if is_film(line) {
            last = line + 1;
        } else if line > last + 1 {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey page with ruled lines of print, on black film.
    fn sample() -> Vec<u8> {
        let (width, height) = (400_u32, 560_u32);
        let mut grey = vec![10_u8; (width * height) as usize];
        for y in 16..height - 24 {
            for x in 24..width - 16 {
                let print = y % 12 < 4 && x % 7 != 0;
                grey[(y * width + x) as usize] = if print { 90 } else { 170 };
            }
        }
        kobo_image::encode_png_grey(width, height, &grey).unwrap()
    }

    #[test]
    fn the_film_round_a_page_is_cut_away() {
        let scan = Scan::read(&sample()).unwrap();
        assert_eq!(scan.size(), (400, 560));
        assert_eq!(scan.page.left, 24 * ALL / 400);
        assert_eq!(scan.page.top, 16 * ALL / 560);
        assert_eq!(scan.page.right(), ALL - 16 * ALL / 400);
        assert_eq!(scan.page.bottom(), ALL - 24 * ALL / 560);
    }

    #[test]
    fn a_grey_page_is_drawn_black_on_white_in_the_middle_of_the_panel() {
        let scan = Scan::read(&sample()).unwrap();
        let drawn = scan.whole((758, 900)).unwrap();
        assert_eq!(drawn.grey.len(), 758 * 900);
        let (left, top, width, height) = drawn.page;
        assert_eq!(left, (758 - width) / 2);
        assert_eq!(top, (900 - height) / 2);
        assert_eq!(drawn.grey[0], 255);
        assert!(drawn.grey.contains(&0));
        // More than half is white, so the middle one of them all is.
        let mut greys = drawn.grey;
        greys.sort_unstable();
        assert_eq!(greys[greys.len() / 2], 255);
    }

    #[test]
    fn a_part_fills_the_panel_whichever_picture_it_comes_from() {
        let scan = Scan::read(&sample()).unwrap();
        let part = Region {
            left: 1000,
            top: 1000,
            width: 3000,
            height: 2600,
        };
        for drawn in [
            scan.enlarged(part, (758, 900)).unwrap(),
            scan.sharp(&sample(), (758, 900)).unwrap(),
        ] {
            assert_eq!(drawn.grey.len(), 758 * 900);
            assert_eq!(
                (drawn.page.1, drawn.page.0 + drawn.page.2 <= 758),
                (0, true)
            );
        }
    }

    #[test]
    fn a_blank_page_stays_blank_and_a_broken_picture_is_refused() {
        let blank = kobo_image::encode_png_grey(400, 560, &vec![200_u8; 400 * 560]).unwrap();
        let scan = Scan::read(&blank).unwrap();
        assert_eq!(scan.page, Region::WHOLE);
        assert!(scan
            .whole((400, 560))
            .unwrap()
            .grey
            .iter()
            .all(|grey| *grey > 200));
        assert!(Scan::read(b"<html>").is_err());
    }
}
