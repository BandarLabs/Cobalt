//! A drawn page, given to the runtime in strips.
//!
//! On a dark screen the reader turns a small drawing white on black with the
//! words round it, and leaves a large one as it is, since that is more often
//! a photograph. So a page is cut across wherever the paper is bare for as
//! long as the runtime's own space between two pictures. The space stands in
//! for the paper that was cut out, and the page looks as it was drawn. The
//! letter games share this file, each in its own folder.

// No one game cuts up all of its pages.
#![allow(dead_code)]

use super::ink::{Canvas, Place, PAPER};
use kobo_sdk::{
    action_id, ActionId, Chrome, Context, DisplayMetrics, Node, PictureHandle, PictureLink, Screen,
    ScreenBuilder, Space, TilePicture,
};

/// A picture no taller than this part of the panel can turn with the screen.
const PART_OF_PANEL: i32 = 3;
/// It must be bare paper for this many hundredths as well, counted from this
/// grey.
const BARE_HUNDREDTHS: usize = 85;
const BARE: u8 = 224;
/// The darkest grey that is taken for the soft edge of a letter and not for a
/// line, where a strip is short of paper.
const EDGE: u8 = 186;
/// The handle of the picture that stands in for a page while it is measured.
const MEASURE: PictureHandle = PictureHandle(u32::MAX);

/// The strips are letters and rules, so they turn with the text on a dark screen.
fn strip_handle(number: u32) -> Option<PictureHandle> {
    u16::try_from(number).ok().map(PictureHandle::typeset)
}

/// Something to tap on the page.
pub type Link = (ActionId, Place);

pub fn link(name: &str, place: Place) -> Link {
    (action_id(name), place)
}

#[derive(Clone, Default)]
pub struct Sheet {
    strips: Vec<(TilePicture, Vec<PictureLink>)>,
}

impl Sheet {
    /// A stand-in of one height, to measure the page round it.
    pub fn blank(height: i32) -> Self {
        let height = u32::try_from(height).unwrap_or(1);
        Self {
            strips: vec![(TilePicture::new(MEASURE, 64, height), Vec::new())],
        }
    }

    /// Cuts a page up and hands the strips over, under handles counted from
    /// `first`. Returns nothing where the runtime takes no more pictures.
    pub fn new(context: &mut Context, first: u32, canvas: &Canvas, links: &[Link]) -> Option<Self> {
        let metrics = context.metrics();
        let mut strips = Vec::new();
        for (index, cut) in cuts(canvas, space(&metrics), metrics.height / PART_OF_PANEL)
            .into_iter()
            .enumerate()
        {
            let strip = piece(canvas, cut);
            let handle = strip_handle(first + u32::try_from(index).ok()?)?;
            let picture = context.put_picture(
                handle,
                u32::try_from(strip.width).ok()?,
                u32::try_from(strip.height).ok()?,
                strip.pixels,
            )?;
            let links = links
                .iter()
                .filter_map(|(action, place)| clipped(*action, *place, cut))
                .collect();
            strips.push((picture, links));
        }
        Some(Self { strips })
    }

    /// Hands a drawing over in one piece, whatever its size. A large one keeps
    /// its paper on a dark screen, as a board does.
    pub fn whole(
        context: &mut Context,
        handle: u32,
        canvas: Canvas,
        links: &[Link],
    ) -> Option<Self> {
        let width = u32::try_from(canvas.width).ok()?;
        let height = u32::try_from(canvas.height).ok()?;
        let whole = Place::new(
            0,
            0,
            i32::try_from(width).ok()?,
            i32::try_from(height).ok()?,
        );
        let picture = context.put_picture(strip_handle(handle)?, width, height, canvas.pixels)?;
        let links = links
            .iter()
            .filter_map(|(action, place)| clipped(*action, *place, whole))
            .collect();
        Some(Self {
            strips: vec![(picture, links)],
        })
    }

    pub fn on(self, mut builder: ScreenBuilder) -> ScreenBuilder {
        for (picture, links) in self.strips {
            builder = builder.unframed_picture(picture, 2000);
            if !links.is_empty() {
                builder = builder.picture_links(links);
            }
        }
        builder
    }
}

/// How tall a sheet can be on a page, with everything that `page` sets round
/// it left at its own size. Any other stand-in on the page is shorter.
pub fn room_on(metrics: &DisplayMetrics, page: impl Fn(Sheet) -> Screen) -> i32 {
    heights(&page(Sheet::blank(8192)), metrics)
        .iter()
        .map(|(_, height)| *height)
        .max()
        .unwrap_or(0)
}

/// The space the runtime leaves between two pictures. A test holds it to what
/// a page of two measures.
pub const fn space(metrics: &DisplayMetrics) -> i32 {
    metrics.space(Space::Tight)
}

/// The top and height of each stand-in on a screen.
fn heights(screen: &Screen, metrics: &DisplayMetrics) -> Vec<(i32, i32)> {
    let layout = screen.layout_with(metrics, &Chrome::measuring(true));
    screen
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Picture { id, handle, .. } if *handle == MEASURE => Some(*id),
            _ => None,
        })
        .filter_map(|id| layout.nodes.iter().find(|node| node.id == id))
        .map(|node| (node.rect.y, node.rect.height))
        .collect()
}

/// Where to cut a page: a list of strips, each with `space` bare rows between
/// it and the next, and as tall as `tall` allows. A stretch with no bare rows
/// to cut at is left whole, taller than that, and trimmed at both sides to
/// what is drawn on it, to stand on a dark screen like a card on a table.
fn cuts(canvas: &Canvas, space: i32, tall: i32) -> Vec<Place> {
    let count = |length: usize| i32::try_from(length).unwrap_or(i32::MAX);
    let (width, height) = (count(canvas.width), count(canvas.height));
    let bare: Vec<bool> = canvas
        .pixels
        .chunks(canvas.width.max(1))
        .map(|row| row.iter().all(|grey| *grey == PAPER))
        .collect();
    // The rows a cut can start at: that one and enough after it are bare.
    let mut run = 0;
    let mut open = vec![false; bare.len()];
    for (row, bare) in bare.iter().enumerate().rev() {
        run = if *bare { run + 1 } else { 0 };
        open[row] = space > 0 && run >= space;
    }
    // The last strip has to be something, so the foot of the page is no place
    // to cut.
    let at = |row: i32| {
        row + space < height && usize::try_from(row).is_ok_and(|row| open.get(row) == Some(&true))
    };
    let mut strips = Vec::new();
    let mut top = 0;
    while height - top > tall {
        let near = (top + 1..=top + tall).rev().find(|&row| at(row));
        let cut = near.or_else(|| (top + tall..height).find(|&row| at(row)));
        let Some(foot) = cut else {
            break;
        };
        strips.push(Place::new(0, top, width, foot - top));
        top = foot + space;
    }
    strips.push(Place::new(0, top, width, height - top));
    for strip in &mut strips {
        if strip.height > tall {
            let margin = side(canvas, *strip) - space;
            strip.left = margin.max(0);
            strip.width -= strip.left * 2;
        }
    }
    strips
}

/// The bare paper at the narrower side of a strip.
fn side(canvas: &Canvas, strip: Place) -> i32 {
    let range = usize::try_from(strip.top).unwrap_or(0)..usize::try_from(strip.foot()).unwrap_or(0);
    let bare = range
        .filter_map(|row| {
            canvas
                .pixels
                .get(row * canvas.width..(row + 1) * canvas.width)
        })
        .filter_map(|row| {
            let left = row.iter().position(|grey| *grey != PAPER)?;
            let right = row.iter().rev().position(|grey| *grey != PAPER)?;
            Some(left.min(right))
        })
        .min();
    bare.and_then(|bare| i32::try_from(bare).ok()).unwrap_or(0)
}

fn piece(canvas: &Canvas, place: Place) -> Canvas {
    let mut strip = Canvas::new(place.width, place.height);
    let (left, top) = (
        usize::try_from(place.left).unwrap_or(0),
        usize::try_from(place.top).unwrap_or(0),
    );
    if strip.width > 0 {
        for (row, line) in strip.pixels.chunks_mut(strip.width).enumerate() {
            let from = (top + row) * canvas.width + left;
            line.copy_from_slice(&canvas.pixels[from..from + line.len()]);
        }
    }
    lighten(&mut strip);
    strip
}

/// Lets the faintest edges of the letters go to paper where a strip is a
/// little too full to turn with the screen. Nothing as dark as a line is
/// touched, so the letters keep their shape.
fn lighten(strip: &mut Canvas) {
    let mut counts = [0_usize; 256];
    for grey in &strip.pixels {
        counts[usize::from(*grey)] += 1;
    }
    let mut paper: usize = counts[usize::from(BARE)..].iter().sum();
    let mut from = BARE;
    while paper * 100 < strip.pixels.len() * BARE_HUNDREDTHS && from > EDGE {
        from -= 1;
        paper += counts[usize::from(from)];
    }
    for grey in &mut strip.pixels {
        if (from..BARE).contains(grey) {
            *grey = BARE;
        }
    }
}

/// The part of a tap target that lies on one strip.
fn clipped(action: ActionId, place: Place, strip: Place) -> Option<PictureLink> {
    let top = place.top.max(strip.top);
    let foot = place.foot().min(strip.foot());
    let left = place.left.max(strip.left);
    let right = place.right().min(strip.right());
    if foot <= top || right <= left {
        return None;
    }
    let pixels = |length: i32| u32::try_from(length).ok();
    Some(PictureLink {
        action,
        x: pixels(left - strip.left)?,
        y: pixels(top - strip.top)?,
        width: pixels(right - left)?,
        height: pixels(foot - top)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::INK;
    use kobo_sdk::{TextScale, CLARA_BW_METRICS};

    const NIA_METRICS: DisplayMetrics = DisplayMetrics {
        width: 758,
        height: 1024,
        pixels_per_inch: 212,
        ..CLARA_BW_METRICS
    };

    #[test]
    fn a_page_is_cut_only_where_the_paper_is_bare_and_loses_nothing() {
        let mut canvas = Canvas::new(40, 300);
        for top in [10, 70, 130, 190, 250] {
            canvas.bar(Place::new(5, top, 30, 30), INK);
        }
        let strips = cuts(&canvas, 12, 100);
        assert!(strips.iter().all(|strip| strip.height <= 100));
        assert_eq!(strips[0].top, 0);
        assert_eq!(strips[strips.len() - 1].foot(), 300);
        for pair in strips.windows(2) {
            assert_eq!(pair[1].top - pair[0].foot(), 12);
            let gone = pair[0].foot()..pair[1].top;
            assert!(gone.clone().all(|row| {
                let row = usize::try_from(row).unwrap();
                canvas.pixels[row * 40..row * 40 + 40]
                    .iter()
                    .all(|grey| *grey == PAPER)
            }));
        }
    }

    #[test]
    fn the_space_between_two_pictures_is_the_one_the_runtime_leaves() {
        for metrics in [CLARA_BW_METRICS, NIA_METRICS] {
            for text_scale in TextScale::STEPS {
                let metrics = DisplayMetrics {
                    text_scale,
                    ..metrics
                };
                let two = Sheet::blank(8).on(Sheet::blank(8).on(ScreenBuilder::new("two")));
                let placed = heights(&two.build(), &metrics);
                assert_eq!(placed[1].0 - placed[0].0 - placed[0].1, space(&metrics));
            }
        }
    }

    #[test]
    fn a_drawing_with_nowhere_to_cut_stays_whole_and_in_the_middle() {
        let mut canvas = Canvas::new(400, 300);
        canvas.bar(Place::new(150, 0, 90, 300), INK);
        let strips = cuts(&canvas, 10, 100);
        assert_eq!(strips, [Place::new(140, 0, 120, 300)]);
        let link = clipped(action_id("a"), Place::new(150, 20, 50, 50), strips[0]);
        assert_eq!(link.map(|link| (link.x, link.y)), Some((10, 20)));
    }
}
