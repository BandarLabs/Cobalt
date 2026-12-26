//! The two pages that are set as print: where a layout is chosen, and the
//! whole set laid out in order once a table has been cleared.
use crate::shapes;
use crate::table::{small, Chart};
use kobo_pieces::print::{self, double_rule, Cut, Scale, Setting};
use kobo_pieces::{Canvas, Tiles, INK, PAPER};
use kobo_sdk::{action_id, PictureLink};

const ACROSS: i32 = 3;
const LAYOUTS: usize = 6;

/// The page a layout is chosen from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    pub chosen: usize,
    pub wins: [u32; LAYOUTS],
    /// What is said under the layouts, if there is anything to say.
    pub line: String,
    pub size: (i32, i32),
}

impl Choice {
    fn scale(&self) -> Scale {
        Scale::new(self.size, 1_060)
    }

    /// The part of the page a layout has: its corner and its size.
    fn cell(&self, layout: usize) -> (i32, i32, i32, i32) {
        let foot = self.scale().px(64);
        let (wide, tall) = (self.size.0 / ACROSS, (self.size.1 - foot) / 2);
        let at = i32::try_from(layout).unwrap_or(0);
        (at % ACROSS * wide, at / ACROSS * tall, wide, tall)
    }

    pub fn links(&self) -> Vec<PictureLink> {
        let size = |value: i32| u32::try_from(value).unwrap_or(0);
        (0..LAYOUTS)
            .map(|layout| {
                let (x, y, width, height) = self.cell(layout);
                PictureLink {
                    action: action_id(&format!("layout-{layout}")),
                    x: size(x),
                    y: size(y),
                    width: size(width),
                    height: size(height),
                }
            })
            .collect()
    }

    /// The layouts themselves, which do not change as one or another is
    /// chosen and take the longest to draw.
    pub fn small(&self) -> Vec<Canvas> {
        let (_, _, wide, _) = self.cell(0);
        small(wide - self.scale().px(28))
    }

    pub fn draw(&self, small: &[Canvas]) -> Vec<u8> {
        let scale = self.scale();
        let px = |length| scale.px(length);
        let mut canvas = Canvas::new(self.size.0, self.size.1);
        for (layout, shape) in shapes::all().iter().enumerate().take(LAYOUTS) {
            let (x, y, wide, tall) = self.cell(layout);
            let middle = x + wide / 2;
            let side = small.get(layout).map_or(0, Canvas::height);
            let top = y + ((tall - side - px(130)) / 2).max(0);
            if let Some(picture) = small.get(layout) {
                canvas.lay(picture, middle - picture.width() / 2, top);
            }
            let foot = top + side + px(62);
            let on = layout == self.chosen;
            if on {
                let bar = (px(300), px(70));
                let (left, up) = (middle - bar.0 / 2, foot - px(50));
                canvas.block(left, up, bar.0, bar.1, 0.0, INK);
            }
            let name = print::fitted(shape.name, px(280), Setting::new(px(50), Cut::Heading));
            let name = name.tone(if on { PAPER } else { INK });
            print::centred(&mut canvas, shape.name, middle, foot, name);
            let count = shape.spots.len();
            let line = match self.wins[layout] {
                0 => format!("{count} tiles"),
                wins => format!("{count} tiles, {wins} won"),
            };
            let set = print::fitted(&line, wide - px(16), Setting::new(px(34), Cut::Text));
            print::centred(&mut canvas, &line, middle, foot + px(62), set);
        }
        let room = self.size.0 - px(64);
        let set = print::fitted(&self.line, room, Setting::new(px(36), Cut::Italic));
        let foot = self.size.1 - px(22);
        print::centred(&mut canvas, &self.line, self.size.0 / 2, foot, set);
        canvas.into_grey()
    }
}

/// The words over the set when a table has been cleared.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Won {
    pub title: String,
    pub line: String,
    pub tally: String,
}

impl Won {
    pub fn draw(&self, size: (i32, i32)) -> Vec<u8> {
        let scale = Scale::new(size, 1_020);
        let px = |length| scale.px(length);
        let mut canvas = Canvas::new(size.0, size.1);
        let middle = size.0 / 2;
        let room = size.0 - px(88);
        double_rule(&mut canvas, scale, px(12));
        let set = |text: &str, size, cut| print::fitted(text, room, Setting::new(px(size), cut));
        let title = set(&self.title, 124, Cut::Heading);
        print::centred(&mut canvas, &self.title, middle, px(150), title);
        let line = set(&self.line, 44, Cut::Italic);
        print::centred(&mut canvas, &self.line, middle, px(218), line);
        let (top, foot) = (px(262), size.1 - px(90));
        let chart = Chart::new(size.0 - px(56), foot - top);
        let tiles = Tiles::new(chart.tile.0, chart.tile.1, chart.thick);
        let picture = chart.draw(&tiles);
        let down = top + (foot - top - picture.height()) / 2;
        canvas.lay(&picture, middle - picture.width() / 2, down);
        let tally = set(&self.tally, 37, Cut::Text);
        print::centred(&mut canvas, &self.tally, middle, size.1 - px(28), tally);
        canvas.into_grey()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_is_chosen_by_a_tap_anywhere_in_its_part_of_the_page() {
        for size in [(1072, 1100), (758, 760), (1072, 900)] {
            let mut page = Choice {
                chosen: 0,
                wins: [0, 3, 0, 0, 0, 12],
                line: "Courtyard 9,999 has 132 tiles left. Starting another replaces it."
                    .to_owned(),
                size,
            };
            let bounds = (size.0.unsigned_abs(), size.1.unsigned_abs());
            assert_eq!(page.links().len(), LAYOUTS);
            assert!(page.links().iter().all(|link| link.fits(bounds)));
            let small = page.small();
            let first = page.draw(&small);
            assert_eq!(i32::try_from(first.len()).unwrap(), size.0 * size.1);
            page.chosen = 5;
            assert_ne!(first, page.draw(&small));
        }
    }

    #[test]
    fn a_cleared_table_leaves_the_whole_set_on_the_page() {
        let won = Won {
            title: "Courtyard 9999".to_owned(),
            line: "All 132 tiles taken".to_owned(),
            tally: "1,234 wins on this layout".to_owned(),
        };
        for size in [(1072, 1100), (758, 760)] {
            let page = won.draw(size);
            let ink = page.iter().filter(|&&grey| grey < 128).count();
            assert!(ink * 12 > page.len(), "{ink}");
        }
    }
}
