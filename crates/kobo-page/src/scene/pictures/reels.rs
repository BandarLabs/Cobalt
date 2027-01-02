//! Pictures that move, for as long as they are seen.
//!
//! A helper makes the next one while the one before it is shown. The first
//! begins when it is there, and one that comes too late makes all after it
//! later: whoever looks misses none of them, and a page that has much to do is
//! not given more. On a reader they stand still, as its paper cannot show them
//! as fast as they are meant.

use super::super::helpers::Helpers;
use super::clocks::file_of;
use super::{Key, Pictures};

use kobo_paint::scene::{Frames, Image, Loose, Place};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One of them. `makes` is with a helper while the next one is being made.
#[derive(Default)]
pub struct Reel {
    job: u64,
    makes: Option<Box<dyn Frames>>,
    next: Option<(Image, Duration, Place)>,
    /// Which of them is shown, once it is one that was made here.
    pub(super) place: Option<Place>,
    /// So long the one that is shown now stays.
    until: Option<Instant>,
    /// It stays at the one that is shown, and after that so long.
    pub(super) is_held: bool,
    rest: Option<Duration>,
    /// What is kept to make them.
    bytes: usize,
    /// There is none after the one that is shown.
    is_over: bool,
}
/// What is shown otherwise from now on.
#[derive(Default)]
pub struct Played {
    /// The addresses of those that show another picture.
    pub others: Vec<Rc<str>>,
    /// Those that have come to their last one and stay so.
    pub over: Vec<Rc<str>>,
    /// When the next is due that is there already.
    pub next: Option<Instant>,
}

/// Whether the file of a picture may have more than one. Most kinds say so
/// near their beginning.
pub(super) fn may_move(file: &[u8]) -> bool {
    if file.starts_with(b"RIFF") {
        return file.get(12..16) == Some(b"VP8X") && file.get(20).is_some_and(|b| b & 2 > 0);
    }
    if !file.starts_with(b"\x89PNG") {
        return file.starts_with(b"GIF8");
    }
    let mut at = 8;
    while let Some([a, b, c, d, name @ ..]) = file.get(at..at + 8) {
        match name {
            b"acTL" => return true,
            b"IDAT" => return false,
            _ => at += 12 + u32::from_be_bytes([*a, *b, *c, *d]) as usize,
        }
    }
    false
}

impl Pictures {
    /// A picture has been made of a file, which may have others after it.
    pub(super) fn opens(&mut self, key: &Key) {
        if let Some((place, is_held)) = self.begins_at(&key.0) {
            self.opens_at(key, place, is_held);
        }
    }
    /// The same for one that was seen up to some place already.
    pub(super) fn opens_at(&mut self, key: &Key, place: Place, is_held: bool) {
        let file = match self.files.get(file_of(&key.0)) {
            Some(e) if self.helpers.is_some() && e.moves => match &e.file {
                super::File::Here(b) => b.clone(),
                _ => return,
            },
            _ => return,
        };
        if self.reels.contains_key(key) {
            return;
        }
        let bytes: usize = self.reels.values().map(|r| r.bytes).sum();
        if bytes > self.room_most / 2 {
            // Those that nobody sees begin anew when they are seen again.
            let (made, since) = (&mut self.made, self.since);
            self.reels.retain(|k, _| {
                let is_seen = made.get(k).is_some_and(|m| m.0 >= since);
                if !is_seen {
                    made.remove(k);
                }
                is_seen
            });
        }
        self.jobs += 1;
        let reel = Reel {
            job: self.jobs,
            is_held,
            ..Reel::default()
        };
        self.reels.insert(key.clone(), reel);
        self.asks(|h, job| h.opens(job, file, (key.1, key.2), place));
    }
    fn asks(&mut self, what: impl FnOnce(&mut Helpers, u64)) {
        if let Some(h) = &mut self.helpers {
            what(h, self.jobs);
        }
    }
    /// A helper has made the next picture of one, or there is none.
    pub(super) fn has_next(&mut self, job: u64, next: Option<(Loose, Duration, Box<dyn Frames>)>) {
        let each = |greys: bool| if greys { 1 } else { 4 };
        let one = self.room_most / 2;
        let Some((key, reel)) = self.reels.iter_mut().find(|r| r.1.job == job) else {
            return;
        };
        reel.is_over = next.is_none();
        let Some((picture, stays, makes)) = next else {
            return;
        };
        let picture = Image::from(picture).lean(one / each(key.2), key.2);
        reel.next = picture.map(|p| (p, stays, makes.place()));
        reel.bytes = makes.bytes();
        reel.makes = Some(makes);
    }
    #[cfg(any(test, feature = "helpers"))]
    fn plays(&mut self, now: Instant) -> Played {
        let (made, since) = (&mut self.made, self.since);
        self.reels.retain(|k, _| made.contains_key(k));
        let mut out = Played::default();
        let mut asks = Vec::new();
        for (key, reel) in &mut self.reels {
            let Some((seen, image)) = made.get_mut(key) else {
                continue;
            };
            if *seen < since {
                continue;
            }
            if !reel.is_held {
                reel.until = reel.rest.take().map(|r| now + r).or(reel.until);
            } else if reel.place.is_some() {
                let until = reel.until.take();
                reel.rest = until.map(|t| t - now).or(reel.rest);
                continue;
            }
            let is_due = reel.until.is_none_or(|t| t <= now);
            if is_due {
                if let Some((picture, stays, place)) = reel.next.take() {
                    reel.place = Some(place);
                    *image = Some(picture);
                    out.others.push(key.0.clone());
                    // A little late is made up for, and more is not.
                    let on_time = reel.until.map(|t| t + stays).filter(|t| *t > now);
                    reel.until = Some(on_time.unwrap_or(now + stays));
                }
            }
            if reel.is_over && reel.until.take().is_some() {
                out.over.push(key.0.clone());
            }
            if reel.next.is_none() {
                self.jobs += u64::from(reel.makes.is_some());
                asks.extend(reel.makes.take().map(|m| {
                    reel.job = self.jobs;
                    (reel.job, m)
                }));
            } else if let Some(at) = reel.until {
                out.next = Some(out.next.map_or(at, |n| n.min(at)));
            }
        }
        if let Some(h) = &mut self.helpers {
            asks.into_iter().for_each(|(job, m)| h.goes_on(job, m));
        }
        out
    }
}
#[cfg(any(test, feature = "helpers"))]
pub fn has_any(vm: &mut kobo_js::Vm) -> bool {
    !super::pictures(vm).reels.is_empty()
}
/// Shows the next picture of those that move and are on the screen, where it is
/// time for it. A scene has to be developed again after that.
#[cfg(any(test, feature = "helpers"))]
pub fn play(vm: &mut kobo_js::Vm, now: Instant) -> Played {
    let p = super::pictures(vm);
    p.take_done(false);
    p.plays(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_that_say_so_are_looked_at_for_more_pictures() {
        assert!(may_move(b"GIF89a"));
        assert!(!may_move(b"\xff\xd8\xff"));
        let webp = |flags: u8| [&b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0"[..], &[flags, 0]].concat();
        assert_eq!([webp(2), webp(16)].map(|f| may_move(&f)), [true, false]);
        let png = |name: &[u8]| {
            let size = [0, 0, 0, 2];
            let first = [&size[..], b"IHDR", &[0; 6]].concat();
            [&b"\x89PNG\r\n\x1a\n"[..], &first, &size, name, &[0; 6]].concat()
        };
        assert_eq!(
            [png(b"acTL"), png(b"IDAT")].map(|f| may_move(&f)),
            [true, false]
        );
    }
}
