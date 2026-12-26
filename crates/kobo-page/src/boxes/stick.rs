//! Boxes that stay on the screen while the one they are in is scrolled by.

use kobo_flow::{Flow, Id, PAGE};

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
}

fn wide(a: [f32; 2]) -> [f64; 2] {
    a.map(f64::from)
}

impl Hold {
    /// `None` for a box that names no edge to stay at.
    pub fn of(flow: &Flow, id: Id) -> Option<Hold> {
        let place = flow.place(id);
        let look = flow.look(id);
        if look.inset.iter().all(|l| l.is_auto()) {
            return None;
        }
        // The box it must not leave is the one it is laid out in.
        let mut at = wide(place.at);
        let mut limit: Option<[f64; 4]> = None;
        let mut h = place.holder;
        while h != PAGE {
            let q = flow.place(h);
            let scrolls = flow.look(h).overflow.iter().any(|o| o.scrolls());
            // Right within what scrolls it goes along with all there is.
            if scrolls && limit.is_none() {
                break;
            }
            if limit.is_none() {
                let [w, h] = wide(q.size);
                let e = |i: usize| f64::from(q.border[i] + q.padding[i]);
                limit = Some([e(3), e(0), w - e(1), h - e(2)]);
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
        let size = wide(place.size);
        let margin = place.margin.map(f64::from);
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
        })
    }
    /// How far it is from its place when what is around it is scrolled.
    pub fn moved(&self, scrolled: (f64, f64)) -> [f64; 2] {
        let from = [self.start[0] + scrolled.0, self.start[1] + scrolled.1];
        std::array::from_fn(|i| {
            let down = self.near[i].map_or(0.0, |n| from[i] + n - self.at[i]);
            let down = down.min(self.most[i]);
            if down > 0.0 {
                return down;
            }
            let up = self.far[i].map_or(0.0, |f| {
                from[i] + self.room[i] - f - self.at[i] - self.size[i]
            });
            up.max(self.least[i]).min(0.0)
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
