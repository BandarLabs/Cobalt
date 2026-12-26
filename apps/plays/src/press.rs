//! Puts a drawn page on the screen.
//!
//! The page is drawn whole and then cut into strips where the paper is bare.
//! The dark appearance turns a drawing over only when it is low and mostly
//! paper, which a strip is and a whole page is not, and the panel redraws a
//! strip faster than a page.

use crate::ink::{Face, Measures, Sheet};
use kobo_sdk::prelude::*;
use kobo_sdk::{Chrome, DisplayMetrics, PictureHandle, PictureLink, TilePicture};
use kobo_ui::LayoutKind;

/// Taller than any panel, so that a strip is never made smaller to fit.
const TALLEST_MM: u16 = 600;
/// The most strips a page is cut into.
const MOST_STRIPS: u32 = 12;
/// The most places that answer a tap on one strip.
const MOST_LINKS: usize = 120;
/// The first picture of this app, out of the way of any other.
/// A page of type, so it turns with the text on a dark screen.
const FIRST_HANDLE: u32 = PictureHandle::typeset(100).0;

/// The type, and which of the two sets of pictures is on the screen. They take
/// turns, so that the one being shown is never the one being drawn.
#[derive(Default)]
pub struct Press {
    face: Option<Face>,
    turn: u32,
    /// What the page on the screen says, for the tests to read.
    #[cfg(test)]
    pub words: String,
    #[cfg(test)]
    pub faults: Vec<String>,
}

/// The paper there is for a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Room {
    pub width: i32,
    pub height: i32,
    /// Nothing under this answers a tap: the layout keeps the lowest edge of
    /// the panel, where the hand holds it, for no control at all.
    pub reach: i32,
    /// What the layout leaves between one picture and the next.
    gap: i32,
}

/// A screen whose top bar comes when the top edge is tapped, so that the page
/// has all of the panel.
pub fn bare(screen: Screen) -> Screen {
    screen.with_reading(true).with_auto_hidden_top_bar(true)
}

/// Asks the layout itself where two pictures under `top` would go.
pub fn room(metrics: &DisplayMetrics, top: &ScreenBuilder, whole: bool) -> Option<Room> {
    let low = |number| TilePicture::new(PictureHandle(number), 100, 10);
    let screen = top
        .clone()
        .full_bleed_picture(low(1), TALLEST_MM)
        .full_bleed_picture(low(2), TALLEST_MM)
        .build();
    let screen = if whole { bare(screen) } else { screen };
    let layout = screen.layout_with(metrics, &Chrome::measuring(true));
    let mut places = layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::Picture(_)))
        .map(|node| node.rect);
    let (first, second) = (places.next()?, places.next()?);
    let gap = (second.y - first.y - first.height).max(0);
    // A picture alone on a page with nothing over it starts at the very top.
    let from = if whole { 0 } else { first.y };
    let foot = if whole {
        metrics.height
    } else {
        layout.content.y + layout.content.height
    };
    Some(Room {
        width: metrics.width,
        height: foot - from,
        reach: (layout.content.y + layout.content.height).min(foot) - from,
        gap,
    })
}

impl Press {
    /// Draws a page under `top`. Nothing comes back when it cannot be drawn,
    /// and the caller says the same things in rows.
    pub fn print(
        &mut self,
        context: &mut Context,
        metrics: DisplayMetrics,
        top: ScreenBuilder,
        whole: bool,
        set: impl FnOnce(&mut Face, &Measures, Room) -> Sheet,
    ) -> Option<ScreenBuilder> {
        let room = room(&metrics, &top, whole).filter(|room| room.height > 200)?;
        let mut face = match self.face.take() {
            Some(face) => face,
            None => Face::new().ok()?,
        };
        let sheet = set(&mut face, &Measures::of(metrics), room);
        #[cfg(test)]
        {
            self.words.clone_from(&sheet.words);
            self.faults.clone_from(&sheet.faults);
        }
        self.face = Some(face);
        self.turn = 1 - self.turn.min(1);
        let bank = FIRST_HANDLE + self.turn * MOST_STRIPS;
        let mut screen = top;
        let cuts = cuts(&sheet, room.gap, metrics.height * 3 / 10);
        for (number, (from, to)) in (0..MOST_STRIPS).zip(cuts) {
            let (grey, links) = strip(&sheet, from, to, room.reach);
            let picture = context.put_picture(
                PictureHandle(bank + number),
                u32::try_from(sheet.width).ok()?,
                u32::try_from(to - from).ok()?,
                grey,
            )?;
            screen = screen
                .full_bleed_picture(picture, TALLEST_MM)
                .picture_links(links);
        }
        Some(screen)
    }
}

/// Where the page is cut: from and to of each strip, with `gap` rows of bare
/// paper lost between two of them, because the layout puts as much there.
fn cuts(sheet: &Sheet, gap: i32, tallest: i32) -> Vec<(i32, i32)> {
    let row = usize::try_from(sheet.width).unwrap_or(1).max(1);
    let bare: Vec<bool> = sheet
        .grey
        .chunks(row)
        .map(|row| row.iter().all(|grey| *grey >= 250))
        .collect();
    let is_bare = |y: i32| {
        usize::try_from(y)
            .ok()
            .and_then(|y| bare.get(y))
            .copied()
            .unwrap_or(true)
    };
    let mut strips = Vec::new();
    let mut from = 0;
    while sheet.height - from > tallest {
        let last = from + tallest - gap;
        // The lowest place a strip may end. Letters as tall as a strip have
        // none, and then the cut goes through them.
        let cut = (from + tallest / 3..=last)
            .rev()
            .find(|y| (*y..*y + gap).all(is_bare))
            .unwrap_or(last);
        strips.push((from, cut));
        from = cut + gap;
    }
    if sheet.height > from {
        strips.push((from, sheet.height));
    }
    strips
}

fn strip(sheet: &Sheet, from: i32, to: i32, reach: i32) -> (Vec<u8>, Vec<PictureLink>) {
    let at = |y: i32| usize::try_from(y * sheet.width).unwrap_or(0);
    let grey = sheet.grey[at(from)..at(to)].to_vec();
    let edge = |y: i32| u32::try_from((y - from).clamp(0, to - from)).unwrap_or(0);
    let links = sheet
        .links
        .iter()
        .filter_map(|link| {
            let top = i32::try_from(link.y).ok()?;
            let foot = top + i32::try_from(link.height).ok()?;
            let (y, end) = (edge(top), edge(foot.min(reach)));
            (end > y).then_some(PictureLink {
                y,
                height: end - y,
                ..*link
            })
        })
        .take(MOST_LINKS)
        .collect();
    (grey, links)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_cut_only_where_the_paper_is_bare() {
        let mut sheet = Sheet::new(40, 1000);
        for line in 0..20 {
            sheet.rule(0, line * 50 + 10, 40, 30);
        }
        let strips = cuts(&sheet, 8, 300);
        assert_eq!(strips.first().map(|strip| strip.0), Some(0));
        assert_eq!(strips.last().map(|strip| strip.1), Some(1000));
        for pair in strips.windows(2) {
            assert_eq!(pair[1].0 - pair[0].1, 8);
            let row = |y: i32| sheet.grey[usize::try_from(y * 40).unwrap()];
            assert!((pair[0].1..pair[1].0).all(|y| row(y) == 255));
        }
        assert!(strips.iter().all(|(from, to)| to - from <= 300));
    }

    #[test]
    fn a_place_to_tap_that_is_cut_answers_on_both_strips() {
        let mut sheet = Sheet::new(40, 100);
        sheet.link("one", 0, 40, 40, 20);
        let (_, above) = strip(&sheet, 0, 50, 100);
        let (_, under) = strip(&sheet, 50, 100, 100);
        assert_eq!((above[0].y, above[0].height), (40, 10));
        assert_eq!((under[0].y, under[0].height), (0, 10));
    }
}
