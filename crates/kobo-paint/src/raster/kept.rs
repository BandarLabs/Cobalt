//! Pictures as they were painted last.
//!
//! A page is painted again whenever something on it is touched, and to bring
//! its photos to their size is most of the work. So those of the last screen
//! are kept in the size and the greys they had there.

use super::area::Area;
use super::picture::Patch;
use crate::scene::Image;

/// So many bytes may be kept, which is a screen full of photos, twice.
const ROOM: usize = 3 << 20;

/// What a kept picture was made from, and how.
#[derive(Clone, Copy, PartialEq)]
pub struct Key {
    content: u64,
    size: [u32; 2],
    to: [usize; 2],
    part: [i32; 4],
    planes: usize,
    pixelated: bool,
}
impl Key {
    /// `None` where it is not worth the while: to know a picture again all of
    /// it has to be looked at.
    pub fn new<const N: usize>(
        image: &Image,
        to: Area,
        seen: Area,
        pixelated: bool,
    ) -> Option<Key> {
        let [w, h] = image.size.map(|v| v as usize);
        if seen.pixels() < 1024 || image.size == [to.width() as u32, to.height() as u32] {
            return None;
        }
        let ratio = h as f64 / to.height() as f64;
        // A little more to each side, as it takes from those around it.
        let row =
            |y: i32, more: f64| ((f64::from(y - to.top) * ratio + more).max(0.0) as usize).min(h);
        let (first, last) = (row(seen.top, -4.0), row(seen.bottom, 5.0));
        let line = w.checked_mul(image.each()?)?;
        let rows = image
            .rgba
            .get(first.checked_mul(line)?..last.checked_mul(line)?)?;
        Some(Key {
            content: digest(rows),
            size: image.size,
            to: [to.width(), to.height()],
            part: [
                seen.left - to.left,
                seen.top - to.top,
                seen.right - to.left,
                seen.bottom - to.top,
            ],
            planes: N,
            pixelated,
        })
    }
    /// The same for a drawing.
    pub fn of_drawing<const N: usize>(svg: &str, to: Area, seen: Area) -> Option<Key> {
        let part = seen.moved(-to.left, -to.top);
        (seen.pixels() >= 1024).then(|| Key {
            content: digest(svg.as_bytes()),
            // No picture has this size.
            size: [0; 2],
            to: [to.width(), to.height()],
            part: [part.left, part.top, part.right, part.bottom],
            planes: N,
            pixelated: false,
        })
    }
}
/// A number that is another one for almost any other bytes.
fn digest(b: &[u8]) -> u64 {
    let mut h = b.len() as u64;
    let mut add = |v: u64| {
        h = (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 29;
    };
    let eights = b.chunks_exact(8);
    let rest = eights.remainder();
    for e in eights {
        add(u64::from_le_bytes(std::array::from_fn(|i| e[i])));
    }
    rest.iter().for_each(|v| add(u64::from(*v)));
    h
}

struct One {
    key: Key,
    color: Vec<u8>,
    alpha: Option<Vec<u8>>,
    is_used: bool,
}
pub struct Kept {
    all: Vec<One>,
    room: usize,
}
impl Default for Kept {
    fn default() -> Self {
        Kept {
            all: Vec::new(),
            room: ROOM,
        }
    }
}
impl Kept {
    pub fn set_room(&mut self, bytes: usize) {
        self.room = bytes;
    }
    pub fn find<const N: usize>(&mut self, key: &Key, area: Area) -> Option<Patch<N>> {
        let one = self.all.iter_mut().find(|o| o.key == *key)?;
        one.is_used = true;
        let pixels = one.color.chunks_exact(N);
        Some(Patch {
            area,
            color: pixels.map(|p| std::array::from_fn(|i| p[i])).collect(),
            alpha: one.alpha.clone(),
        })
    }
    pub fn add<const N: usize>(&mut self, key: Key, p: &Patch<N>) {
        let bytes = |o: &One| o.color.len() + o.alpha.as_ref().map_or(0, Vec::len);
        let more = p.color.len() * (N + usize::from(p.alpha.is_some()));
        let have: usize = self.all.iter().map(bytes).sum();
        if have + more <= self.room {
            self.all.push(One {
                key,
                color: p.color.as_flattened().to_vec(),
                alpha: p.alpha.clone(),
                is_used: true,
            });
        }
    }
    /// Lets go of what the screen that is done had no use for.
    pub fn next(&mut self) {
        self.all.retain(|o| o.is_used);
        self.all.iter_mut().for_each(|o| o.is_used = false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_again_by_its_pixels_and_let_go_when_it_is_not_seen() {
        let area = Area::new(0, 0, 40, 40);
        let image = |v: u8| Image {
            size: [80, 80],
            rgba: vec![v; 80 * 80 * 4].into(),
        };
        let key = |v: u8| Key::new::<1>(&image(v), area, area, false).expect("it is large enough");
        let made = |v: u8| Patch::<1>::scaled(&image(v), area, area, false).expect("a picture");
        let mut kept = Kept::default();
        kept.add(key(7), &made(7));
        assert!(kept.find::<1>(&key(8), area).is_none());
        let again = kept.find::<1>(&key(7), area).expect("it is kept");
        assert_eq!(again.color, made(7).color);
        kept.next();
        assert!(kept.find::<1>(&key(7), area).is_some());
        kept.next();
        kept.next();
        assert!(kept.find::<1>(&key(7), area).is_none());
    }
}
