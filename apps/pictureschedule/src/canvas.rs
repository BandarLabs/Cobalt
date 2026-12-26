//! A page of paper the child's page is drawn on, in greys, 0 for black.

use kobo_image::Picture;

/// An area of the page, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The same area brought in by `by` on every side.
    pub fn inside(&self, by: f32) -> Self {
        Self::new(
            self.left + by,
            self.top + by,
            self.right - by,
            self.bottom - by,
        )
    }

    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }
}

pub struct Page {
    pub width: usize,
    pub height: usize,
    pub grey: Vec<u8>,
}

impl Page {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            grey: vec![255; width * height],
        }
    }

    pub fn whole(&self) -> Area {
        Area::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    /// The whole pixels from `low` to `high`, cut to the page.
    fn cut(low: f32, high: f32, most: usize) -> std::ops::Range<usize> {
        let low = low.round().clamp(0.0, most as f32) as usize;
        let high = high.round().clamp(0.0, most as f32) as usize;
        low..high.max(low)
    }

    /// Fills an area, corner to corner.
    pub fn block(&mut self, area: Area, grey: u8) {
        let across = Self::cut(area.left, area.right, self.width);
        for y in Self::cut(area.top, area.bottom, self.height) {
            self.grey[y * self.width + across.start..y * self.width + across.end].fill(grey);
        }
    }

    /// Fills an area whose corners are rounded.
    pub fn rounded(&mut self, area: Area, corner: f32, grey: u8) {
        let corner = corner.clamp(0.0, area.width().min(area.height()) / 2.0);
        let heart = area.inside(corner);
        let across = Self::cut(area.left, area.right, self.width);
        for y in Self::cut(area.top, area.bottom, self.height) {
            let middle = y as f32 + 0.5;
            let down = (heart.top - middle).max(middle - heart.bottom).max(0.0);
            for x in across.clone() {
                let middle = x as f32 + 0.5;
                let side = (heart.left - middle).max(middle - heart.right).max(0.0);
                let cover = (corner + 0.5 - side.hypot(down)).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let pixel = &mut self.grey[y * self.width + x];
                    *pixel = mix(*pixel, grey, (cover * 255.0) as u8);
                }
            }
        }
    }

    /// Puts a picture in the middle of `room`, as large as it fits.
    pub fn place(&mut self, picture: &Picture, room: Area) {
        let (wide, high) = (picture.width() as f32, picture.height() as f32);
        let share = (room.width() / wide).min(room.height() / high);
        let size = ((wide * share) as usize, (high * share) as usize);
        let scaled = scaled(picture.grey(), (picture.width(), picture.height()), size);
        let left = (room.left + (room.width() - size.0 as f32) / 2.0).max(0.0) as usize;
        let top = (room.top + (room.height() - size.1 as f32) / 2.0).max(0.0) as usize;
        let kept = size.0.min(self.width.saturating_sub(left));
        for (row, line) in scaled.chunks_exact(size.0.max(1)).enumerate() {
            let line = &line[..kept];
            let start = (top + row) * self.width + left;
            if let Some(there) = self.grey.get_mut(start..start + line.len()) {
                there.copy_from_slice(line);
            }
        }
    }
}

pub fn mix(old: u8, new: u8, cover: u8) -> u8 {
    let (old, new, cover) = (u32::from(old), u32::from(new), u32::from(cover));
    u8::try_from((old * (255 - cover) + new * cover + 127) / 255).unwrap_or(u8::MAX)
}

/// Where each new pixel falls in the old row: the pixels it lies between, or
/// covers, with the share it takes of each, in 256ths.
fn shares(from: usize, to: usize) -> Vec<Vec<(usize, u32)>> {
    let step = from as f32 / to as f32;
    (0..to)
        .map(|place| {
            // A new pixel wider than an old one is the average of what it
            // covers. A narrower one is given an old pixel's width, which
            // blends the two it lies between.
            let middle = (place as f32 + 0.5) * step;
            let half = step.max(1.0) / 2.0;
            let (low, high) = ((middle - half).max(0.0), (middle + half).min(from as f32));
            let mut left = 256;
            let last = (high.ceil() as usize).clamp(1, from) - 1;
            let mut row = Vec::new();
            for old in (low as usize).min(last)..=last {
                let cover = (high.min(old as f32 + 1.0) - low.max(old as f32)).max(0.0);
                let share = if old == last {
                    left
                } else {
                    ((cover / (high - low) * 256.0).round() as u32).min(left)
                };
                left -= share;
                row.push((old, share));
            }
            row
        })
        .collect()
}

/// A picture at another size. Averaging, because these are drawings in line:
/// a sharper method leaves a pale ghost beside every black edge, which sixteen
/// greys show as a second line.
pub fn scaled(grey: &[u8], from: (u32, u32), to: (usize, usize)) -> Vec<u8> {
    let (wide, high) = (from.0 as usize, from.1 as usize);
    if wide == 0 || high == 0 || to.0 == 0 || to.1 == 0 || grey.len() != wide * high {
        return Vec::new();
    }
    if (wide, high) == to {
        return grey.to_vec();
    }
    let across = shares(wide, to.0);
    let mut narrow = Vec::with_capacity(to.0 * high);
    for row in grey.chunks_exact(wide) {
        narrow.extend(across.iter().map(|shares| {
            let sum: u32 = shares
                .iter()
                .map(|(old, share)| u32::from(row[*old]) * share)
                .sum();
            (sum >> 8) as u8
        }));
    }
    let mut out = Vec::with_capacity(to.0 * to.1);
    let mut sums = vec![0_u32; to.0];
    for shares in shares(high, to.1) {
        sums.fill(128);
        for (old, share) in shares {
            let row = &narrow[old * to.0..(old + 1) * to.0];
            for (sum, level) in sums.iter_mut().zip(row) {
                *sum += u32::from(*level) * share;
            }
        }
        out.extend(sums.iter().map(|sum| (sum >> 8) as u8));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_white_and_its_black_at_any_size() {
        for to in [(7, 5), (33, 21), (100, 60), (240, 111)] {
            assert_eq!(scaled(&[255; 6000], (100, 60), to), vec![255; to.0 * to.1]);
            assert_eq!(scaled(&[0; 6000], (100, 60), to), vec![0; to.0 * to.1]);
        }
    }

    #[test]
    fn a_smaller_picture_is_the_average_of_the_larger() {
        let checks: Vec<u8> = (0..64)
            .map(|place| {
                if (place % 8 + place / 8) % 2 == 0 {
                    0
                } else {
                    254
                }
            })
            .collect();
        for level in scaled(&checks, (8, 8), (4, 4)) {
            assert!((126..=128).contains(&level), "{level}");
        }
    }

    #[test]
    fn a_picture_that_is_not_its_own_size_is_nothing() {
        assert!(scaled(&[0; 5], (2, 3), (4, 6)).is_empty());
        assert!(scaled(&[], (0, 0), (4, 6)).is_empty());
        assert!(scaled(&[0; 6], (2, 3), (0, 6)).is_empty());
    }

    #[test]
    fn a_picture_is_put_in_the_middle_of_its_room_and_keeps_its_shape() {
        let square = Picture::from_grey(10, 10, vec![0; 100]).expect("a picture");
        let mut page = Page::new(100, 60);
        page.place(&square, Area::new(10.0, 10.0, 90.0, 50.0));
        let inked = |x: usize, y: usize| page.grey[y * 100 + x] == 0;
        assert!(inked(30, 10) && inked(69, 49));
        assert!(!inked(29, 30) && !inked(70, 30) && !inked(50, 9) && !inked(50, 50));
    }

    #[test]
    fn drawing_past_the_page_is_cut_off_and_not_a_fault() {
        let mut page = Page::new(20, 20);
        page.block(Area::new(-10.0, 15.0, 40.0, 90.0), 0);
        page.rounded(Area::new(10.0, -5.0, 50.0, 5.0), 4.0, 0);
        let square = Picture::from_grey(4, 4, vec![0; 16]).expect("a picture");
        page.place(&square, Area::new(5.0, 10.0, 35.0, 40.0));
        assert_eq!(page.grey.len(), 400);
        // The picture ends at the edge and does not begin again on the left.
        assert_eq!((page.grey[12 * 20], page.grey[12 * 20 + 19]), (255, 0));
    }
}
