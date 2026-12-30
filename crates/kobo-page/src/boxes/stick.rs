//! Boxes that stay on the screen while the one they are in is scrolled by.

use kobo_flow::style::Position;
use kobo_flow::{Flow, Id, Turns, PAGE};

use super::{Boxes, Doc};

/// What a sticky box holds on to. It says where the box is for any place that
/// is scrolled to, without another layout.
pub struct Hold {
    /// What scrolls around it, or the page.
    pub around: Id,
    /// Its corner within that, and its size.
    pub at: [f64; 2],
    size: [f64; 2],
    /// The size of what is seen of it at once, and how far off the edges of
    /// that it stays: from the left and the top, from the right and the bottom.
    room: [f64; 2],
    start: [f64; 2],
    near: [Option<f64>; 2],
    far: [Option<f64>; 2],
    /// How far it may go up and down until it is at the end of its box.
    least: [f64; 2],
    most: [f64; 2],
    /// Lines begin at the right: that is the side it stays at where there is no
    /// room to stay at both.
    from_right: bool,
}
/// Sticky boxes within each other that are looked at together.
const NESTED: usize = 16;

/// The sticky boxes along lines that a box stands in, the nearest first. Those
/// are in none of the boxes that hold it, but it goes along with them.
pub fn in_lines_around(flow: &Flow, id: Id) -> impl Iterator<Item = Id> + '_ {
    let up = move |&at: &Id| {
        let up = flow.parent(at);
        (up != PAGE && flow.is_in_lines(up)).then_some(up)
    };
    let is_held = flow.place(id).holder != PAGE;
    std::iter::successors(up(&id).filter(|_| is_held), up)
        .take(DEEP)
        .filter(move |&i| flow.look(i).position == Position::Sticky)
}
/// More boxes along lines within each other than any page that is read has.
const DEEP: usize = 1000;

/// How far a sticky box is from its place when what is around it is scrolled as
/// far as `scrolled` says. One that is in another one goes along with that, and
/// has less of its own way to go.
fn stuck(flow: &Flow, id: Id, turns: Turns, scrolled: impl Fn(Id) -> (f64, f64)) -> [f64; 2] {
    let Some(hold) = Hold::of(flow, id, turns) else {
        return [0.0; 2];
    };
    let around = hold.around;
    let mut all = vec![(id, hold)];
    let mut at = id;
    while all.len() < NESTED {
        for i in in_lines_around(flow, at).take(NESTED) {
            all.extend(Hold::of(flow, i, turns).map(|h| (i, h)));
        }
        at = flow.place(at).holder;
        if at == PAGE || at == around {
            break;
        }
        if flow.look(at).position == Position::Sticky {
            all.extend(Hold::of(flow, at, turns).map(|h| (at, h)));
        }
    }
    let by = scrolled(around);
    let mut sum = [0.0; 2];
    let mut own = [0.0; 2];
    // How far boxes along lines have come in one that did not go with them, so
    // that what is in them has less of its way left there.
    let mut gone = (PAGE, [0.0; 2]);
    for (i, mut hold) in all.into_iter().rev() {
        let holder = flow.place(i).holder;
        if gone.0 != holder {
            gone = (holder, [0.0; 2]);
        }
        hold.at = [hold.at[0] + sum[0], hold.at[1] + sum[1]];
        for axis in 0..2 {
            hold.least[axis] = (hold.least[axis] - gone.1[axis]).min(0.0);
            hold.most[axis] = (hold.most[axis] - gone.1[axis]).max(0.0);
        }
        own = hold.moved(by);
        sum = [sum[0] + own[0], sum[1] + own[1]];
        if flow.is_in_lines(i) {
            gone.1 = [gone.1[0] + own[0], gone.1[1] + own[1]];
        }
    }
    own
}

impl Boxes {
    /// What a sticky box holds on to.
    pub fn held(&self, d: &Doc, id: Id) -> Option<Hold> {
        Hold::of(&d.flow, id, &|i| self.turned(d, i))
    }
    /// How far it is moved to stay there, where things are scrolled so far.
    pub fn stuck(&self, d: &Doc, id: Id, scrolled: impl Fn(Id) -> (f64, f64)) -> [f64; 2] {
        stuck(&d.flow, id, &|i| self.turned(d, i), scrolled)
    }
}

fn wide(a: [f32; 2]) -> [f64; 2] {
    a.map(f64::from)
}

impl Hold {
    /// The size of what its edges are a share of.
    pub fn room(&self) -> [f64; 2] {
        self.room
    }
    /// `None` for a box that names no edge to stay at.
    fn of(flow: &Flow, id: Id, turns: Turns) -> Option<Hold> {
        let place = flow.place(id);
        let look = flow.look(id);
        if look.inset.iter().all(|l| l.is_auto()) {
            return None;
        }
        // The box it must not leave is the one it is laid out in.
        let mut at = wide(place.at);
        let mut size = wide(place.size);
        if flow.is_in_lines(id) {
            // The box around all its pieces.
            let all = flow.line_boxes(id);
            let [l, t, r, b] = all
                .iter()
                .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, x| {
                    [
                        a[0].min(x[0]),
                        a[1].min(x[1]),
                        a[2].max(x[0] + x[2]),
                        a[3].max(x[1] + x[3]),
                    ]
                });
            if all.is_empty() {
                return None;
            }
            (at, size) = (wide([l, t]), wide([r - l, b - t]));
        }
        let mut limit: Option<[f64; 4]> = None;
        let mut h = place.holder;
        while h != PAGE {
            let q = flow.place(h);
            let scrolls = flow.look(h).overflow.iter().any(|o| o.scrolls());
            if limit.is_none() {
                let [w, high] = wide(q.size);
                let e = |i: usize| f64::from(q.border[i] + q.padding[i]);
                let mut l = [e(3), e(0), w - e(1), high - e(2)];
                if scrolls {
                    // Right within what scrolls it goes along with all there is.
                    let r = flow.reach(h, turns).map(f64::from);
                    let e = |i: usize| f64::from(q.padding[i]);
                    let r = [r[0] + e(3), r[1] + e(0), r[2] - e(1), r[3] - e(2)];
                    l = [
                        l[0].min(r[0]),
                        l[1].min(r[1]),
                        l[2].max(r[2]),
                        l[3].max(r[3]),
                    ];
                }
                limit = Some(l);
            }
            if scrolls {
                break;
            }
            let [x, y] = wide(q.at);
            at = [at[0] + x, at[1] + y];
            limit = limit.map(|[l, t, r, b]| [l + x, t + y, r + x, b + y]);
            h = q.holder;
        }
        let (start, room) = if h == PAGE {
            ([0.0; 2], wide(flow.view()))
        } else {
            let q = flow.place(h);
            let [w, h] = wide(q.size);
            // The padding of what scrolls holds things off too.
            let e = |i: usize| f64::from(q.border[i] + q.padding[i]);
            ([e(3), e(0)], [w - e(1) - e(3), h - e(0) - e(2)])
        };
        // Margins that take what room is left give way.
        let margin: [f64; 4] = std::array::from_fn(|i| match look.margin[i].is_auto() {
            true => 0.0,
            false => f64::from(place.margin[i]),
        });
        let [top, right, bottom, left] = look.inset;
        let length = |l, i: usize| flow.length(l, Some(room[i] as f32)).map(f64::from);
        let (mut least, mut most) = ([f64::MIN; 2], [f64::MAX; 2]);
        if let Some(l) = limit {
            let (before, after) = ([margin[3], margin[0]], [margin[1], margin[2]]);
            for i in 0..2 {
                least[i] = (l[i] + before[i] - at[i]).min(0.0);
                most[i] = (l[i + 2] - after[i] - at[i] - size[i]).max(0.0);
            }
        }
        Some(Hold {
            around: h,
            at,
            size,
            room,
            start,
            near: [length(left, 0), length(top, 1)],
            far: [length(right, 0), length(bottom, 1)],
            least,
            most,
            from_right: place.holder != PAGE && flow.goes_back(place.holder)[0],
        })
    }
    /// How far it is from its place when what is around it is scrolled.
    fn moved(&self, scrolled: (f64, f64)) -> [f64; 2] {
        let from = [self.start[0] + scrolled.0, self.start[1] + scrolled.1];
        std::array::from_fn(|i| {
            let down = self.near[i].map_or(f64::MIN, |n| from[i] + n - self.at[i]);
            let down = down.min(self.most[i]);
            let up = self.far[i].map_or(f64::MAX, |f| {
                from[i] + self.room[i] - f - self.at[i] - self.size[i]
            });
            let up = up.max(self.least[i]);
            // The side where things begin is the one that counts.
            match self.from_right && i == 0 {
                true => down.max(0.0).min(up),
                false => up.min(0.0).max(down),
            }
        })
    }
    /// The same for a page that is only scrolled down and up.
    pub fn on_page(&self) -> kobo_paint::scene::Stick {
        kobo_paint::scene::Stick {
            top: self.near[1].map(|n| (self.at[1] - n) as f32),
            bottom: self.far[1].map(|f| (self.at[1] + self.size[1] + f) as f32),
            least: self.least[1] as f32,
            most: self.most[1] as f32,
        }
    }
}
