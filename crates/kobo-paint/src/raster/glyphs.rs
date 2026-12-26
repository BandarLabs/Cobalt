//! Letters, painted once and kept.
//!
//! A letter stands on a whole pixel from top to bottom and on a quarter of one
//! from left to right. That keeps the lines of a page alike and the letters
//! as far apart as the font wants them, with four pictures of each at most.

use super::area::{whole, Area};
use super::cover::Cover;
use crate::fonts::{FaceId, FontBook};
use std::collections::HashMap;
use tiny_skia::PathSegment;

/// So many bytes of pictures are kept.
const ROOM: usize = 4 << 20;
/// And so many places of them, as those of a letter without any ink take room
/// too.
const PLACES: usize = 1 << 14;
/// Letters that are larger than this many pixels are not kept.
pub const LARGE: f32 = 220.0;

/// What a picture of a letter depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub face: FaceId,
    pub id: u16,
    /// The bits of the size in pixels.
    pub size: u32,
    /// Quarters of a pixel to the right.
    pub quarter: u8,
    pub bold: bool,
    pub slanted: bool,
    pub ground: Ground,
}
/// Strokes are little more than two pixels wide, so how dark a letter looks
/// is up to the pixels at its edges. Painted by their area alone, text is
/// thin and pale beside the same text elsewhere. So these pixels get more, by
/// a curve that was measured on enlarged pictures of both: the lighter the
/// letters, the more they need.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ground {
    Dark,
    Middle,
    Light,
}
impl Ground {
    /// By how bright the letter itself is.
    pub fn of(light: u8) -> Self {
        match light {
            0..=60 => Ground::Dark,
            61..=140 => Ground::Middle,
            _ => Ground::Light,
        }
    }
    /// What a pixel gets for each part of it that is covered.
    fn curve(self) -> [u8; 256] {
        let power = match self {
            Ground::Dark => 1.9,
            Ground::Middle => 2.4,
            Ground::Light => 2.9,
        };
        std::array::from_fn(|i| {
            let open = 1.0 - i as f32 / 255.0;
            ((1.0 - open.powf(power)) * 255.0 + 0.5) as u8
        })
    }
}

/// Where a picture is among the others, and where it belongs beside the point
/// that the letter stands on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Slot {
    from: u32,
    pub left: i16,
    pub top: i16,
    pub width: u16,
    pub height: u16,
}

#[derive(Default)]
pub struct Glyphs {
    /// `None` for a letter that has to be drawn each time.
    slots: HashMap<Key, Option<Slot>>,
    curves: [Option<[u8; 256]>; 3],
    pixels: Vec<u8>,
}
impl Glyphs {
    /// The picture of a letter, unless it is too large to be kept.
    pub fn get(&mut self, fonts: &FontBook, key: Key) -> Option<Slot> {
        if let Some(s) = self.slots.get(&key) {
            return *s;
        }
        if self.slots.len() >= PLACES {
            self.pixels.clear();
            self.slots.clear();
        }
        let slot = self.draw(fonts, key);
        self.slots.insert(key, slot);
        slot
    }
    pub fn row(&self, slot: &Slot, y: usize) -> &[u8] {
        let width = usize::from(slot.width);
        let from = slot.from as usize + y * width;
        &self.pixels[from..from + width]
    }
    fn draw(&mut self, fonts: &FontBook, key: Key) -> Option<Slot> {
        let size = f32::from_bits(key.size);
        let shape = Letter {
            face: key.face,
            id: key.id,
            size: [size; 2],
            at: [f32::from(key.quarter) / 4.0, 0.0],
            bold: key.bold,
            slanted: key.slanted,
            stroke: 0.0,
        };
        let Some((cover, area)) = shape.cover(fonts, None) else {
            return Some(Slot::default());
        };
        let (width, height) = (area.width(), area.height());
        // Letters of a font may be any number of times as large as its size.
        let far = Area::new(-4096, -4096, 4096, 4096);
        if area.and(&far) != area || area.pixels() > ROOM / 16 {
            return None;
        }
        if self.pixels.len() + width * height > ROOM {
            self.pixels.clear();
            self.slots.clear();
        }
        let from = self.pixels.len();
        self.pixels.resize(from + width * height, 0);
        let pixels = &mut self.pixels[from..];
        let curve = self.curves[key.ground as usize].get_or_insert_with(|| key.ground.curve());
        cover.each(|y, x, count, amount| {
            let at = (y - area.top) as usize * width + (x - area.left) as usize;
            pixels[at..at + count as usize].fill(curve[usize::from(amount)]);
        });
        Some(Slot {
            from: from as u32,
            left: area.left as i16,
            top: area.top as i16,
            width: width as u16,
            height: height as u16,
        })
    }
}

/// One letter somewhere among the pixels.
pub struct Letter {
    pub face: FaceId,
    pub id: u16,
    pub size: [f32; 2],
    pub at: [f32; 2],
    pub bold: bool,
    pub slanted: bool,
    /// How wide the line along its edges is, if only that is wanted.
    pub stroke: f32,
}
impl Letter {
    /// Its outline and the pixels it touches, of those in `within`.
    pub fn cover(&self, fonts: &FontBook, within: Option<Area>) -> Option<(Cover, Area)> {
        let path = fonts.outline(self.face, self.id)?;
        let edges;
        let path = match self.stroke > 0.0 && self.size[1] > 0.0 {
            true => {
                let line = tiny_skia::Stroke {
                    width: self.stroke / self.size[1],
                    ..tiny_skia::Stroke::default()
                };
                edges = path.stroke(&line, self.size[1].clamp(1.0, 1e4))?;
                &edges
            }
            false => &path,
        };
        let slant = if self.slanted { -0.25 } else { 0.0 };
        // Strokes grow by about a sixteenth of the letter's size when it is
        // small and by less when it is large, as families with both have it.
        let much = 1.0 / (18.0 + self.size[1].min(72.0) / 6.0);
        let grown = if self.bold { much * self.size[0] } else { 0.0 };
        let b = path.bounds();
        let lean = [b.top(), b.bottom()].map(|y| y * slant * self.size[0]);
        let left = b.left() * self.size[0] + lean[0].min(lean[1]) + self.at[0] - grown / 2.0;
        let right = b.right() * self.size[0] + lean[0].max(lean[1]) + self.at[0] + grown / 2.0;
        let area = Area::new(
            whole(left.floor()),
            whole((b.top() * self.size[1] + self.at[1]).floor()),
            whole(right.ceil()) + 1,
            whole((b.bottom() * self.size[1] + self.at[1]).ceil()) + 1,
        );
        let area = within.map_or(area, |w| area.and(&w));
        if area.is_empty() {
            return None;
        }
        let mut cover = Cover::new(area);
        // Heavier letters are the same one twice, a little apart.
        let twice = [-grown / 2.0, grown / 2.0];
        for off in &twice[..if self.bold { 2 } else { 1 }] {
            let put = |p: tiny_skia::Point| {
                [
                    (p.x + p.y * slant) * self.size[0] + self.at[0] + off,
                    p.y * self.size[1] + self.at[1],
                ]
            };
            for s in path.segments() {
                match s {
                    PathSegment::MoveTo(p) => cover.move_to(put(p)),
                    PathSegment::LineTo(p) => cover.line_to(put(p)),
                    PathSegment::QuadTo(c, p) => cover.quad_to(put(c), put(p)),
                    PathSegment::CubicTo(c, d, p) => cover.cubic_to(put(c), put(d), put(p)),
                    PathSegment::Close => cover.close(),
                }
            }
            cover.close();
        }
        Some((cover, area))
    }
}
