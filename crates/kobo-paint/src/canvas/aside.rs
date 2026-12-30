//! Paints canvases on a thread of its own.
//!
//! A script that draws a chart says a thousand times what is to be drawn and
//! hardly ever looks at what came of it. So the shapes are only noted down
//! here, and once there are some, they go to the painter together with the
//! pixels. Whoever wants to see the pixels gets them back when all of them are
//! painted. As the pixels are always with one of the two, nobody waits for a
//! lock, and shapes are painted in the order they came.

use super::{Shape, What};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, SendError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use tiny_skia::Pixmap;

/// So many shapes are worth waking the painter for.
const SOME: usize = 64;
/// What shapes that are not painted yet may take, in bytes. A script that
/// draws faster than anybody can paint waits then.
const MOST: usize = 64 << 20;

enum Job {
    /// The pixels of a canvas, and whether anybody still wants them.
    Take(u64, Pixmap, Arc<AtomicBool>),
    Paint(u64, Vec<Shape>, Debt),
    GiveBack(u64, Sender<Pixmap>),
    Forget(u64),
}

/// How much is not painted yet.
struct Owed {
    bytes: Mutex<usize>,
    less: Condvar,
}
static OWED: Owed = Owed {
    bytes: Mutex::new(0),
    less: Condvar::new(),
};
impl Owed {
    fn now(&self) -> MutexGuard<'_, usize> {
        self.bytes.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Waits until there is room for so much more, or nothing else is left.
    fn add(&self, bytes: usize) -> Debt {
        let full = |owed: &mut usize| *owed > 0 && *owed + bytes > MOST;
        let owed = self.less.wait_while(self.now(), full);
        *owed.unwrap_or_else(PoisonError::into_inner) += bytes;
        Debt(bytes)
    }
}
/// The part of it that some shapes are. It is paid when they are painted, or
/// when nobody will.
struct Debt(usize);
impl Drop for Debt {
    fn drop(&mut self) {
        *OWED.now() -= self.0;
        OWED.less.notify_all();
    }
}

/// `None` where no thread can be had: then whoever draws paints.
fn painter() -> Option<&'static Sender<Job>> {
    static PAINTER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    let made = PAINTER.get_or_init(|| {
        let (to, from) = channel();
        let thread = std::thread::Builder::new().name("canvas".into());
        thread.spawn(move || work(&from)).ok().map(|_| to)
    });
    made.as_ref()
}
fn work(jobs: &Receiver<Job>) {
    let mut all: HashMap<u64, (Pixmap, Arc<AtomicBool>)> = HashMap::new();
    for job in jobs {
        match job {
            Job::Take(n, map, wanted) => {
                all.insert(n, (map, wanted));
            }
            Job::Paint(n, shapes, debt) => {
                if let Some((map, wanted)) = all.get_mut(&n) {
                    for s in &shapes {
                        if !wanted.load(Ordering::Relaxed) {
                            break;
                        }
                        s.paint(map);
                    }
                }
                drop((shapes, debt));
            }
            Job::GiveBack(n, to) => {
                if let Some((map, _)) = all.remove(&n) {
                    // Whoever asked waits for it.
                    _ = to.send(map);
                }
            }
            Job::Forget(n) => {
                all.remove(&n);
            }
        }
    }
}

/// What a shape takes while it waits.
fn weigh(s: &Shape) -> usize {
    let own = match &s.what {
        What::Fill(p, _) | What::Stroke(p, _) => p.points().len() * 12,
        // One that only this shape is drawn with waits as a whole.
        What::Stamp(p, ..) if Arc::strong_count(p) == 1 => p.bytes(),
        What::Stamp(..) => 0,
    };
    own + size_of::<Shape>()
}

/// The pixels of a canvas, here or with the painter.
pub struct Board {
    size: [u32; 2],
    /// `None` while the painter has them.
    here: Option<Pixmap>,
    /// Under what the painter knows them.
    number: u64,
    wanted: Arc<AtomicBool>,
    waiting: Vec<Shape>,
    bytes: usize,
}
impl Board {
    pub fn new(map: Pixmap) -> Board {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Board {
            size: [map.width(), map.height()],
            here: Some(map),
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            wanted: Arc::new(AtomicBool::new(true)),
            waiting: Vec::new(),
            bytes: 0,
        }
    }
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub fn draw(&mut self, shape: Shape) {
        self.bytes += weigh(&shape);
        self.waiting.push(shape);
        if self.waiting.len() >= SOME || self.bytes >= MOST / 8 {
            self.hand_over();
        }
    }
    fn hand_over(&mut self) {
        let Some(painter) = painter() else {
            self.map();
            return;
        };
        if let Some(map) = self.here.take() {
            let job = Job::Take(self.number, map, self.wanted.clone());
            if let Err(SendError(Job::Take(_, map, _))) = painter.send(job) {
                // It ended over something it could not paint.
                self.here = Some(map);
                self.map();
                return;
            }
        }
        let debt = OWED.add(std::mem::take(&mut self.bytes));
        let shapes = std::mem::take(&mut self.waiting);
        _ = painter.send(Job::Paint(self.number, shapes, debt));
    }
    /// The pixels with all on them that was drawn.
    pub fn map(&mut self) -> &mut Pixmap {
        if self.here.is_none() {
            // A few that are left are painted where the others are, or both
            // threads would have the same pixels in their caches in turn.
            if !self.waiting.is_empty() {
                self.hand_over();
            }
            let (to, from) = channel();
            let asked = painter().map(|p| p.send(Job::GiveBack(self.number, to)));
            self.here = asked.and_then(|_| from.recv().ok());
        }
        let [w, h] = self.size;
        let map = self
            .here
            .get_or_insert_with(|| Pixmap::new(w, h).expect("there was one of this size"));
        for s in self.waiting.drain(..) {
            s.paint(map);
        }
        self.bytes = 0;
        map
    }
    pub fn take(mut self) -> Pixmap {
        self.map();
        self.here.take().expect("it was just brought here")
    }
    /// Nothing is on it any more, so what was not painted yet need not be.
    pub fn clear(&mut self) {
        self.waiting.clear();
        self.bytes = 0;
        match &mut self.here {
            Some(map) => map.data_mut().fill(0),
            None => {
                let [w, h] = self.size;
                if let Some(map) = Pixmap::new(w, h) {
                    *self = Board::new(map);
                }
            }
        }
    }
}
impl Drop for Board {
    fn drop(&mut self) {
        if self.here.is_none() {
            self.wanted.store(false, Ordering::Relaxed);
            _ = painter().map(|p| p.send(Job::Forget(self.number)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    /// Draws the same shape for the same number, some of them seen through and
    /// some with a picture, a cut or a shadow.
    fn draw(c: &mut Canvas, i: u32, cut: &Arc<Cut>, stamp: &Arc<Stamp>) {
        let n = |by: u32, most: u32| (i.wrapping_mul(by) >> 3) as f32 % most as f32;
        let at = [
            n(7919, 90),
            n(104_729, 70),
            5.0 + n(1299, 30),
            5.0 + n(977, 30),
        ];
        let path = rect(&Transform::from_rotate(n(31, 40)), at).expect("a rectangle");
        let color = Color([(i * 37) as u8, (i * 91) as u8, (i * 13) as u8, 160]);
        let what = match i % 3 {
            0 => What::Fill(path, FillRule::Winding),
            1 => What::Stroke(path, Line::default()),
            _ => What::Stamp(stamp.clone(), [0.0, 0.0, 8.0, 8.0], at),
        };
        let shadow = (i % 17 == 0).then_some(DropShadow {
            offset: [3.0, 2.0],
            sigma: 1.5,
            color,
        });
        let look = Look {
            ink: Ink::Color(color),
            alpha: 0.8,
            place: Transform::identity(),
            blend: BlendMode::SourceOver,
            cut: (i % 5 == 0).then(|| cut.clone()),
            shadow,
            smooth: true,
            filter: None,
        };
        c.draw(what, look);
    }
    fn tools() -> (Canvas, Arc<Cut>, Arc<Stamp>) {
        let mut c = Canvas::new([120, 100]).expect("it has a size");
        let half = rect(&Transform::identity(), [0.0, 0.0, 60.0, 100.0]);
        let cut = Arc::new(c.cut(None, half.as_ref(), FillRule::Winding));
        let mut small = Canvas::new([8, 8]).expect("it has a size");
        small.wipe(&Transform::identity(), [0.0; 4], None);
        small.write([0, 0], 1, &[200, 10, 10, 255], [0, 0, 1, 1]);
        let stamp = Arc::new(small.stamp());
        _ = c.png();
        (c, cut, stamp)
    }

    #[test]
    fn what_the_painter_paints_is_what_would_have_been_painted_here() {
        let (mut aside, cut, stamp) = tools();
        let (mut here, own_cut, _) = tools();
        for i in 0..700 {
            draw(&mut aside, i, &cut, &stamp);
            draw(&mut here, i, &own_cut, &stamp);
            here.map.map();
            // Somebody looks now and then, also when a few shapes wait.
            if i % 233 == 100 {
                assert!(aside.png() == here.png(), "after {i} shapes");
            }
        }
        assert!(aside.png() == here.png());
        assert_eq!(aside.shown(false).rgba, here.shown(false).rgba);
        assert!(aside.stamp().map == here.stamp().map);
    }
    #[test]
    fn a_canvas_that_is_cleared_while_it_is_painted_shows_only_what_came_after() {
        let (mut aside, cut, stamp) = tools();
        let (mut here, own_cut, _) = tools();
        (0..300).for_each(|i| draw(&mut aside, i, &cut, &stamp));
        aside.clear();
        for i in 300..310 {
            draw(&mut aside, i, &cut, &stamp);
            draw(&mut here, i, &own_cut, &stamp);
        }
        assert!(aside.png() == here.png());
    }
    #[test]
    fn a_canvas_may_go_while_it_is_painted_and_gives_back_its_cuts() {
        let (mut c, cut, stamp) = tools();
        let left = c.cuts.clone();
        (0..500).for_each(|i| draw(&mut c, i, &cut, &stamp));
        drop((c, cut));
        // The next canvas is painted after it by the same thread.
        let (mut next, cut, stamp) = tools();
        (0..100).for_each(|i| draw(&mut next, i, &cut, &stamp));
        _ = next.png();
        assert_eq!(left.load(Ordering::Relaxed), CUTS);
    }
}
