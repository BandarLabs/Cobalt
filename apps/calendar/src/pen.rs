//! Drawing words and lines on a strip of paper.
//!
//! A diary page is not a list of buttons, so the pages are drawn here in the
//! reader's own type and sent as pictures. A page is cut into strips, one for
//! a day or a week, and not sent whole, because the reader turns a small
//! picture white on black with the rest of a dark screen and leaves a large
//! one alone as if it were a photograph.

use kobo_sdk::{ActionId, DisplayMetrics, PictureLink, Surface};
use kobo_ui::{draw_text, measure_text, one_line, tone, wrap_text, FontSize, Rect};

/// The paper a page is drawn on.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub width: i32,
    /// The height for strips and the gaps between them.
    pub height: i32,
    /// What the screen leaves between one strip and the next.
    pub gap: i32,
}

/// The tint behind an event that lasts all day. It is light enough for the
/// strip still to count as ink on paper.
pub const TINT: u8 = tone::SURFACE;

/// A drawn piece of a page and the places on it that can be tapped.
pub struct Strip {
    pub surface: Surface,
    pub links: Vec<PictureLink>,
}

impl Strip {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            surface: Surface::new(size(width), size(height)),
            links: Vec::new(),
        }
    }

    pub fn width(&self) -> i32 {
        i32::try_from(self.surface.width).unwrap_or(0)
    }

    pub fn height(&self) -> i32 {
        i32::try_from(self.surface.height).unwrap_or(0)
    }

    fn whole(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: self.width(),
            height: self.height(),
        }
    }

    /// Lets the faintest edges of the letters go to paper where a strip is a
    /// little too full of words.
    ///
    /// The reader turns a picture white on black with a dark screen only when
    /// 85 hundredths of it are bare paper, which it counts from a grey of 224.
    /// A busy strip in large type can miss that by a few pixels in a hundred
    /// and would stay a white box on a dark page. The rules are left alone, and
    /// so is anything darker than a faint edge, so the words keep their shape.
    pub fn lighten(&mut self) {
        const PAPER_FROM: u8 = 224;
        /// The darkest edge of a letter that may go.
        const DARKEST_EDGE: u8 = 128;
        let pixels = &mut self.surface.pixels;
        let mut counts = [0_usize; 256];
        for grey in pixels.iter() {
            counts[usize::from(*grey)] += 1;
        }
        let mut paper: usize = counts[usize::from(PAPER_FROM)..].iter().sum();
        let mut from = PAPER_FROM;
        while paper * 100 < pixels.len() * 85 && from > DARKEST_EDGE {
            from -= 1;
            if from != tone::RULE {
                paper += counts[usize::from(from)];
            }
        }
        for grey in pixels.iter_mut() {
            if (from..PAPER_FROM).contains(grey) && *grey != tone::RULE {
                *grey = PAPER_FROM;
            }
        }
    }

    pub fn fill(&mut self, (x, y): (i32, i32), (width, height): (i32, i32), grey: u8) {
        self.surface.fill_rect(
            Rect {
                x,
                y,
                width,
                height,
            },
            grey,
        );
    }

    /// The line over a day or a week.
    pub fn rule(&mut self, metrics: &DisplayMetrics) {
        let width = self.width();
        self.rule_at((0, 0), width, metrics);
    }

    pub fn rule_at(&mut self, at: (i32, i32), width: i32, metrics: &DisplayMetrics) {
        self.fill(at, (width, metrics.rule_thickness()), tone::RULE);
    }

    /// Writes a line that ends in an ellipsis if it is wider than `room`.
    pub fn words(&mut self, text: &str, (x, y): (i32, i32), room: i32, ink: Ink) {
        let whole = self.whole();
        let line = one_line(text, room.max(1), ink.size);
        draw_text(&mut self.surface, &line, x, y, ink.size, ink.tone, whole);
    }

    /// Writes a line that ends at `right`.
    pub fn ending(&mut self, text: &str, (right, y): (i32, i32), ink: Ink) {
        let whole = self.whole();
        let x = right - wide(text, ink.size);
        draw_text(&mut self.surface, text, x, y, ink.size, ink.tone, whole);
    }

    /// The mark for today and for an event going on now: black down the left
    /// side. A black block behind the words would be seen no better, and in
    /// large type it would leave too little paper.
    pub fn bar(&mut self, width: i32) {
        let height = self.height();
        self.mark((0, 0), (width, height));
    }

    /// The same mark beside only a part of the strip.
    pub fn mark(&mut self, at: (i32, i32), size: (i32, i32)) {
        self.fill(at, size, tone::INK);
    }

    /// The mark beside what comes next: the same bar in dashes, which stays
    /// apart from a whole one however thin the bar is.
    pub fn dashes(&mut self, (x, y): (i32, i32), (width, height): (i32, i32)) {
        let (dash, space) = (3 * width.max(1), 2 * width.max(1));
        let mut done = 0;
        while done < height {
            self.mark((x, y + done), (width, dash.min(height - done)));
            done += dash + space;
        }
    }

    /// Writes white words on a black block. `(x, y)` is the corner the words
    /// start from.
    pub fn reversed(&mut self, text: &str, (x, y): (i32, i32), size: FontSize, edge: i32) {
        let whole = self.whole();
        let block = (wide(text, size) + 2 * edge, size.line_height());
        self.fill((x - edge, y), block, tone::INK);
        draw_text(&mut self.surface, text, x, y, size, tone::PAPER, whole);
    }

    /// Makes an area answer to a tap. An area off the paper is left out.
    pub fn link(&mut self, action: ActionId, (x, y): (i32, i32), (width, height): (i32, i32)) {
        let side = |at: i32| u32::try_from(at).ok();
        if let (Some(x), Some(y), Some(width), Some(height)) =
            (side(x), side(y), side(width), side(height))
        {
            self.links.push(PictureLink {
                action,
                x,
                y,
                width,
                height,
            });
        }
    }

    pub fn link_whole(&mut self, action: ActionId) {
        let size = (self.width(), self.height());
        self.link(action, (0, 0), size);
    }
}

/// How words are set.
#[derive(Clone, Copy)]
pub struct Ink {
    pub size: FontSize,
    pub tone: u8,
}

pub const fn black(size: FontSize) -> Ink {
    Ink {
        size,
        tone: tone::INK,
    }
}

pub const fn soft(size: FontSize) -> Ink {
    Ink {
        size,
        tone: tone::MUTED,
    }
}

pub fn wide(text: &str, size: FontSize) -> i32 {
    measure_text(text, size).0
}

/// Breaks a title into at most `most` lines, the last cut short if need be.
pub fn lines(text: &str, room: i32, size: FontSize, most: usize) -> Vec<String> {
    let mut lines = wrap_text(text, room.max(1), size);
    if lines.len() > most.max(1) {
        let rest = lines.split_off(most.max(1) - 1).join(" ");
        lines.push(one_line(&rest, room.max(1), size));
    }
    lines
}

fn size(side: i32) -> usize {
    usize::try_from(side.max(1)).unwrap_or(1)
}

/// Shares a height out between rows that want different amounts of it.
///
/// Every row gets `least`. What is left goes a line at a time to rows that need
/// more, and what nobody needs is spread evenly.
pub fn share(needs: &[i32], least: i32, line: i32, total: i32) -> Vec<i32> {
    let Ok(rows) = i32::try_from(needs.len()) else {
        return Vec::new();
    };
    if rows == 0 {
        return Vec::new();
    }
    let least = least.min(total / rows).max(1);
    let line = line.max(1);
    let mut given = vec![least; needs.len()];
    let mut left = (total - least * rows).max(0);
    while left >= line {
        // The row that has had the least goes first, so a day with three
        // events is served before a day with twelve gets its fourth.
        let next = (0..needs.len())
            .filter(|row| given[*row] < needs[*row])
            .min_by_key(|row| given[*row]);
        let Some(row) = next else {
            break;
        };
        given[row] += line;
        left -= line;
    }
    let (each, over) = (left / rows, left % rows);
    for (row, given) in given.iter_mut().enumerate() {
        *given += each + i32::from(i32::try_from(row).is_ok_and(|row| row < over));
    }
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_week_is_shared_out_evenly_to_the_last_pixel() {
        let given = share(&[50; 7], 60, 20, 703);
        assert_eq!(given.iter().sum::<i32>(), 703);
        assert!(given.iter().all(|height| (100..=101).contains(height)));
    }

    #[test]
    fn a_busy_day_takes_room_from_quiet_ones_but_never_all_of_it() {
        let given = share(&[60, 60, 500, 60, 140, 60, 60], 60, 20, 700);
        assert_eq!(given.iter().sum::<i32>(), 700);
        assert!(given[2] > given[4] && given[4] > given[0]);
        assert!(given.iter().all(|height| *height >= 60));
        assert!(given[4] >= 120);
    }

    #[test]
    fn rows_that_cannot_all_have_the_least_still_fit() {
        let given = share(&[90; 7], 90, 20, 350);
        assert_eq!(given, [50; 7]);
        assert_eq!(share(&[], 10, 10, 100), Vec::<i32>::new());
    }

    #[test]
    fn a_tap_area_stays_on_its_paper() {
        let mut strip = Strip::new(100, 40);
        strip.link_whole(ActionId(7));
        strip.link(ActionId(8), (-4, 0), (10, 10));
        assert_eq!(strip.links.len(), 1);
        assert!(strip.links[0].fits((100, 40)));
    }

    #[test]
    fn a_strip_full_of_words_loses_only_the_faintest_edges_of_them() {
        let mut strip = Strip::new(100, 1);
        strip.fill((0, 0), (10, 1), 0);
        strip.fill((10, 0), (8, 1), 210);
        strip.fill((18, 0), (2, 1), 160);
        strip.lighten();
        let paper = strip.surface.pixels.iter().filter(|grey| **grey >= 224);
        assert_eq!(paper.count(), 88);
        assert_eq!(strip.surface.pixels[0], 0);
        assert_eq!(strip.surface.pixels[18], 160);
        // One with paper enough is left exactly as it was drawn.
        let mut strip = Strip::new(100, 1);
        strip.fill((0, 0), (10, 1), 210);
        strip.lighten();
        assert_eq!(strip.surface.pixels[0], 210);
    }
}
