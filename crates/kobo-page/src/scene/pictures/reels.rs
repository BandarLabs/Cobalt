//! Pictures that move, for as long as they are seen.
//!
//! A helper makes the next one while the one before it is shown. The first
//! begins when it is there, and one that comes too late makes all after it
//! later: whoever looks misses none of them, and a page that has much to do is
//! not given more. On a reader they stand still, as its paper cannot show them
//! as fast as they are meant.

use super::super::helpers::Helpers;
use super::clocks::{file_of, is_own};
use super::{Key, Pictures};

use kobo_paint::scene::{Frames, Image, Loose, Place, FIRST};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One of them. `makes` is with a helper while the next one is being made.
#[derive(Default)]
pub struct Reel {
    job: u64,
    makes: Option<Box<dyn Frames>>,
    next: Option<(Image, Duration, Place)>,
    /// Which of them is shown, once it is one that was made here. Until then
    /// it is another's that had come as far as `begins`.
    place: Option<Place>,
    begins: Place,
    left: Option<Left>,
    /// It stays at the one that is shown.
    pub(super) is_held: bool,
    /// What is kept to make them.
    bytes: usize,
    /// There is none after the one that is shown.
    is_over: bool,
}
/// How long the picture that is shown stays. Time stands still for one that is
/// held, so that it has as much left whenever it goes on.
#[derive(Clone, Copy)]
enum Left {
    Until(Instant),
    For(Duration),
}
impl Left {
    fn until(self, now: Instant) -> Instant {
        match self {
            Left::Until(t) => t,
            Left::For(d) => now + d,
        }
    }
    fn of(until: Instant, now: Instant, is_held: bool) -> Left {
        match is_held {
            true => Left::For(until.saturating_duration_since(now)),
            false => Left::Until(until),
        }
    }
}
/// How far one has come, for another to go on from there.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub place: Place,
    left: Option<Left>,
}
impl Spot {
    pub const START: Spot = Spot {
        place: FIRST,
        left: None,
    };
}
impl Reel {
    pub(super) fn spot(&self) -> Spot {
        Spot {
            place: self.place.unwrap_or(self.begins),
            left: self.left,
        }
    }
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
        if let Some((spot, is_held)) = self.begins_at(&key.0) {
            if is_own(&key.0) {
                // The pixels that it had last were let go of.
                self.reels.remove(key);
            }
            self.opens_at(key, spot, is_held);
        }
    }
    /// The same for one that has come some way already.
    pub(super) fn opens_at(&mut self, key: &Key, spot: Spot, is_held: bool) {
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
            // One of an element's own goes on from where it was.
            let (made, since) = (&self.made, self.since);
            let is_unseen = |k: &Key| made.get(k).is_none_or(|m| m.0 < since);
            let gone = { self.reels.keys() }.filter(|k| is_unseen(k));
            self.puts_away(gone.cloned().collect());
        }
        self.jobs += 1;
        let reel = Reel {
            job: self.jobs,
            begins: spot.place,
            left: spot.left,
            is_held,
            ..Reel::default()
        };
        self.reels.insert(key.clone(), reel);
        self.asks(|h, job| h.opens(job, file, (key.1, key.2), spot.place));
    }
    /// Lets go of some, and of their pixels.
    fn puts_away(&mut self, gone: Vec<Key>) {
        for key in gone {
            self.made.remove(&key);
            if let Some(reel) = self.reels.remove(&key) {
                self.remembers(&key.0, reel.spot());
            }
        }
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
        let (made, since) = (&self.made, self.since);
        let is_seen = |k: &Key| made.get(k).is_some_and(|m| m.0 >= since);
        // An element shows its own at another size than before, and the one it
        // showed until then would not be as far when it is that large again.
        let is_old = |k: &Key| {
            let mut others = self.reels.keys().filter(|o| o.0 == k.0 && *o != k);
            is_own(&k.0) && !is_seen(k) && others.any(is_seen)
        };
        let gone = { self.reels.keys() }.filter(|k| !made.contains_key(k) || is_old(k));
        self.puts_away(gone.cloned().collect());
        let made = &mut self.made;
        let mut out = Played::default();
        let mut asks = Vec::new();
        for (key, reel) in &mut self.reels {
            let Some((seen, image)) = made.get_mut(key) else {
                continue;
            };
            if *seen < since {
                continue;
            }
            let until = reel.left.map(|l| l.until(now));
            reel.left = until.map(|t| Left::of(t, now, reel.is_held));
            let is_first = reel.place.is_none();
            if reel.is_held && !is_first {
                continue;
            }
            if is_first || until.is_none_or(|t| t <= now) {
                if let Some((picture, stays, place)) = reel.next.take() {
                    reel.place = Some(place);
                    *image = Some(picture);
                    out.others.push(key.0.clone());
                    // What another has shown of it already is not shown again.
                    // A little late is made up for, and more is not.
                    let on_time = match is_first {
                        true => until,
                        false => until.map(|t| t + stays).filter(|t| *t > now),
                    };
                    let until = on_time.unwrap_or(now + stays);
                    reel.left = Some(Left::of(until, now, reel.is_held));
                }
            }
            if reel.is_over && reel.left.take().is_some() {
                out.over.push(key.0.clone());
            }
            if reel.next.is_none() {
                self.jobs += u64::from(reel.makes.is_some());
                asks.extend(reel.makes.take().map(|m| {
                    reel.job = self.jobs;
                    (reel.job, m)
                }));
            } else if let Some(Left::Until(at)) = reel.left {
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
