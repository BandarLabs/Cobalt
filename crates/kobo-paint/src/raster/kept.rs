//! Pictures as they were painted last.
//!
//! A page is painted again whenever something on it is touched, and to bring
//! its photos to their size is most of the work. So those of the last screen
//! are kept in the size and the greys they had there.

use super::area::Area;
use super::picture::Patch;
use crate::scene::Image;
use std::any::Any;
use std::ops::Range;
use std::rc::{Rc, Weak};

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
impl Kept {
    /// `None` where it is not worth the while: to know a picture again all of
    /// it has to be looked at.
    pub fn key<const N: usize>(
        &mut self,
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
        let rows = first.checked_mul(line)?..last.checked_mul(line)?;
        Some(Key {
            content: self.content(&image.rgba, rows)?,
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
    /// The number of some bytes of a picture. Of a large one it is known from
    /// the last time, as reading all of them takes longer than painting a part.
    fn content(&mut self, all: &Rc<[u8]>, rows: Range<usize>) -> Option<u64> {
        let bytes = all.get(rows.clone())?;
        if bytes.len() < 1 << 16 {
            return Some(digest(bytes));
        }
        // Nothing else gets to be at its place as long as it is known here.
        let is_it = |r: &&Read| std::ptr::addr_eq(r.of.as_ptr(), Rc::as_ptr(all)) && r.rows == rows;
        if let Some(r) = self.read.iter().find(is_it) {
            return Some(r.number);
        }
        let number = digest(bytes);
        let of = Rc::downgrade(all);
        self.read.push(Read { of, rows, number });
        Some(number)
    }
}
impl Key {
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
    /// A [`Patch`] of as many planes as the key says.
    patch: Box<dyn Any>,
    bytes: usize,
    /// For how many screens there was no use for it.
    unused: u32,
}
/// Bytes of a picture that were read.
struct Read {
    of: Weak<[u8]>,
    rows: Range<usize>,
    number: u64,
}
pub struct Kept {
    all: Vec<One>,
    room: usize,
    stay: u32,
    read: Vec<Read>,
}
impl Default for Kept {
    fn default() -> Self {
        Kept {
            all: Vec::new(),
            room: ROOM,
            stay: 1,
            read: Vec::new(),
        }
    }
}
impl Kept {
    pub fn set_room(&mut self, bytes: usize) {
        self.room = bytes;
    }
    pub fn set_stay(&mut self, screens: u32) {
        self.stay = screens;
    }
    pub fn find<const N: usize>(&mut self, key: &Key, area: Area) -> Option<Patch<N>> {
        let one = self.all.iter_mut().find(|o| o.key == *key)?;
        one.unused = 0;
        let patch = one.patch.downcast_ref::<Patch<N>>()?.clone();
        Some(Patch { area, ..patch })
    }
    pub fn add<const N: usize>(&mut self, key: Key, p: &Patch<N>) {
        let bytes = p.color.len() * (N + usize::from(p.alpha.is_some()));
        if bytes > self.room {
            return;
        }
        let mut have: usize = self.all.iter().map(|o| o.bytes).sum();
        // Those of the last screen may be wanted again for this one.
        while have + bytes > self.room {
            let old = self.all.iter().enumerate().filter(|(_, o)| o.unused > 1);
            let Some((n, _)) = old.max_by_key(|(_, o)| o.unused) else {
                break;
            };
            have -= self.all.swap_remove(n).bytes;
        }
        if have + bytes <= self.room {
            self.all.push(One {
                key,
                patch: Box::new(p.clone()),
                bytes,
                unused: 0,
            });
        }
    }
    /// Lets go of what the screen that is done had no use for.
    pub fn next(&mut self) {
        self.all.retain(|o| o.unused < self.stay);
        self.all.iter_mut().for_each(|o| o.unused += 1);
        self.read.retain(|r| r.of.strong_count() > 0);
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
        let key = |v: u8| {
            let key = Kept::default().key::<1>(&image(v), area, area, false);
            key.expect("it is large enough")
        };
        let made = |v: u8| Patch::<1>::scaled(&image(v), area, area, false).expect("a picture");
        let mut kept = Kept::default();
        kept.add(key(7), &made(7));
        assert!(kept.find::<1>(&key(8), area).is_none());
        let again = kept.find::<1>(&key(7), area).expect("it is kept");
        assert_eq!(again.color, made(7).color);
        let twice = kept.find::<1>(&key(7), area).expect("it is kept");
        assert!(std::rc::Rc::ptr_eq(&again.color, &twice.color));
        kept.next();
        assert!(kept.find::<1>(&key(7), area).is_some());
        kept.next();
        kept.next();
        assert!(kept.find::<1>(&key(7), area).is_none());
    }
}
