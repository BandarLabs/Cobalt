//! What a tab shows of its page. Until all of a new plan is there it goes on
//! with the old one, so nothing is ever seen half done.

use crate::plan::{Form, Go, Place, Plan, Tile, Way, HIGH};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Pixels as the window can draw them.
pub trait Picture: Sized {
    fn new(wide: i32, high: i32, is_opaque: bool, pixels: Vec<u8>) -> Self;
    /// What it was made of, for a part of it to be written over.
    fn pixels(&self) -> &[u8];
}
/// Where a window draws. Everything is given from the left and the top edge of
/// the page's place in it, with width and height, in dots of the screen.
pub trait Canvas<P> {
    /// What comes from now on is seen only there, or everywhere again.
    fn within(&mut self, rect: Option<[f64; 4]>);
    fn picture(&mut self, rect: [f64; 4], picture: &P);
    fn color(&mut self, rect: [f64; 4], color: [f32; 4]);
}

/// More than this no page gets, in bytes, whatever it says.
const ROOM: usize = 400 << 20;
/// Tiles that wait for their plan, and how many bytes they may have together.
const WAITING: usize = 2000;
const AHEAD: usize = 200 << 20;
/// Newer parts that lie on a tile before they are made one with it.
const PATCHES: usize = 12;
/// For so long a page that somebody went back to may take to be as long again
/// as it was.
const GROWS: Duration = Duration::from_secs(6);
/// The color of what is marked.
const MARKED: [f32; 4] = [0.17, 0.5, 1.0, 0.32];

enum Look<P> {
    Color([f32; 4]),
    Picture {
        picture: P,
        is_opaque: bool,
        patches: Vec<([i32; 4], P)>,
    },
}
struct Held<P> {
    rect: [i32; 4],
    look: Option<Look<P>>,
    bytes: usize,
}
impl<P: Picture> Held<P> {
    fn of(t: Tile) -> Held<P> {
        let [_, _, w, h] = t.rect;
        let bytes = match t.form {
            Form::Rgb | Form::Rgba => t.pixels.len(),
            _ => 0,
        };
        let look = match t.form {
            Form::Nothing => None,
            Form::Flat => {
                let c = |n: usize| f32::from(t.pixels[n]) / 255.0;
                Some(Look::Color([c(0), c(1), c(2), 1.0]))
            }
            form => Some(Look::Picture {
                picture: P::new(w, h, form == Form::Rgb, t.pixels),
                is_opaque: form == Form::Rgb,
                patches: Vec::new(),
            }),
        };
        Held {
            rect: t.rect,
            look,
            bytes,
        }
    }
    /// A newer part goes over it. Most are small, and to write each of them
    /// into the tile would have all of it brought to the graphics processor
    /// again.
    fn takes(&mut self, t: Tile) {
        let (own, [x, y, w, h]) = (self.rect, t.rect);
        let fits =
            x >= own[0] && y >= own[1] && x + w <= own[0] + own[2] && y + h <= own[1] + own[3];
        let Some(Look::Picture {
            picture,
            is_opaque,
            patches,
        }) = &mut self.look
        else {
            return;
        };
        if !fits || *is_opaque != (t.form == Form::Rgb) {
            return;
        }
        let covers =
            |o: &[i32; 4]| x <= o[0] && y <= o[1] && x + w >= o[0] + o[2] && y + h >= o[1] + o[3];
        patches.retain(|p| !covers(&p.0));
        if *is_opaque && patches.len() < PATCHES {
            patches.push((t.rect, P::new(w, h, true, t.pixels)));
        } else {
            let each = if *is_opaque { 3 } else { 4 };
            let mut all = picture.pixels().to_vec();
            for (at, p) in patches.iter() {
                write(&mut all, own, *at, p.pixels(), each);
            }
            write(&mut all, own, t.rect, &t.pixels, each);
            patches.clear();
            *picture = P::new(own[2], own[3], *is_opaque, all);
        }
        let more: usize = patches.iter().map(|p| p.1.pixels().len()).sum();
        self.bytes = picture.pixels().len() + more;
    }
}
fn write(to: &mut [u8], own: [i32; 4], at: [i32; 4], pixels: &[u8], each: usize) {
    let (row, wide) = (own[2] as usize * each, at[2] as usize * each);
    let left = (at[0] - own[0]) as usize * each;
    let top = (at[1] - own[1]) as usize;
    for (n, line) in pixels.chunks_exact(wide).enumerate() {
        let from = (top + n) * row + left;
        to[from..from + wide].copy_from_slice(line);
    }
}

pub struct Frame<P> {
    pub plan: Option<Plan>,
    /// How far down the page the window is, in its pixels.
    pub top: f64,
    /// In those in a second.
    pub speed: f64,
    moved: Option<Instant>,
    tiles: HashMap<Place, Held<P>>,
    /// Those that came before their plan.
    next: Vec<Tile>,
    bytes: usize,
    /// What is there is of a page that was left.
    is_past: bool,
    /// Where somebody was who has come back.
    back: Option<(f64, Instant)>,
}
impl<P> Default for Frame<P> {
    fn default() -> Self {
        Frame {
            plan: None,
            top: 0.0,
            speed: 0.0,
            moved: None,
            tiles: HashMap::new(),
            next: Vec::new(),
            bytes: 0,
            is_past: false,
            back: None,
        }
    }
}
impl<P: Picture> Frame<P> {
    /// Another page comes. What is seen stays until there is something of it.
    pub fn is_other(&mut self, from: Option<f64>) {
        self.is_past = true;
        self.back = from
            .filter(|y| *y > 0.0)
            .map(|y| (y, Instant::now() + GROWS));
        self.next.clear();
    }
    pub fn takes(&mut self, t: Tile) {
        let is_now = self.plan.as_ref().is_some_and(|p| p.number == t.plan);
        if is_now && !self.is_past {
            self.put(t);
        } else if self.next.len() < WAITING && self.ahead() + t.pixels.len() <= AHEAD {
            self.next.push(t);
        }
    }
    /// How much waits for its plan, in bytes.
    fn ahead(&self) -> usize {
        self.next.iter().map(|t| t.pixels.len()).sum()
    }
    pub fn takes_plan(&mut self, p: Plan) {
        if self.is_past {
            (self.tiles, self.bytes, self.top) = (HashMap::new(), 0, 0.0);
            self.is_past = false;
        }
        let (number, go) = (p.number, p.go);
        self.forgets(&p.gone);
        self.plan = Some(p);
        let strange: Vec<Place> = {
            let is_known = |t: &&Place| self.has_sheet(t.sheet);
            self.tiles
                .keys()
                .filter(|t| !is_known(t))
                .copied()
                .collect()
        };
        self.forgets(&strange);
        for t in std::mem::take(&mut self.next) {
            if t.plan == number {
                self.put(t);
            }
        }
        let mut to = match go {
            Some(Go::To(y)) => y,
            Some(Go::By(y)) => self.top + y,
            None => self.top,
        };
        if let Some((y, until)) = self.back {
            if go.is_some() || Instant::now() > until {
                self.back = None;
            } else {
                to = y;
                if self.end() >= y {
                    self.back = None;
                }
            }
        }
        self.top = to.clamp(0.0, self.end());
    }
    pub fn forgets(&mut self, gone: &[Place]) {
        for place in gone {
            if let Some(t) = self.tiles.remove(place) {
                self.bytes -= t.bytes;
            }
        }
    }
    /// Nobody looks at it for now, and its page is gone. Only what is there when
    /// somebody comes back is worth its memory.
    pub fn keeps_what_is_seen(&mut self) {
        let Some(p) = &self.plan else { return };
        let row = |y: f64| y * p.scale / f64::from(HIGH);
        let (top, size) = (self.top, p.size[1]);
        let is_seen = |t: &Place| {
            let sheet = p.sheets.iter().find(|s| s.id == t.sheet);
            let down = sheet.map_or(0.0, |s| s.way.moved(top, size).1);
            let (from, to) = (row(top - down), row(top - down + size));
            f64::from(t.row) + 1.0 > from && f64::from(t.row) < to
        };
        let over: Vec<Place> = self.tiles.keys().filter(|t| !is_seen(t)).copied().collect();
        self.forgets(&over);
        self.next.clear();
    }
    fn has_sheet(&self, id: u32) -> bool {
        let sheets = self.plan.as_ref().map_or(&[][..], |p| &p.sheets);
        sheets.iter().any(|s| s.id == id)
    }
    fn put(&mut self, t: Tile) {
        if !self.has_sheet(t.place.sheet) {
            return;
        }
        let place = t.place;
        if t.is_part {
            if let Some(held) = self.tiles.get_mut(&place) {
                self.bytes -= held.bytes;
                held.takes(t);
                self.bytes += held.bytes;
            }
            return;
        }
        let was = self.tiles.get(&place).map_or(0, |h| h.bytes);
        let held = Held::of(t);
        // A page says less than this. One that does not is not to be trusted.
        if self.bytes - was + held.bytes <= ROOM {
            self.bytes = self.bytes - was + held.bytes;
            self.tiles.insert(place, held);
        }
    }
    /// How many tiles there are, and how much they take.
    pub fn holds(&self) -> (usize, usize) {
        (self.tiles.len(), self.bytes)
    }

    // ---- Where it is ----

    pub fn end(&self) -> f64 {
        let p = self.plan.as_ref();
        p.map_or(0.0, |p| (p.high - p.size[1]).max(0.0))
    }
    pub fn is_locked(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.is_locked)
    }
    /// Somebody scrolls. False if it is there already.
    pub fn goes_to(&mut self, y: f64, now: Instant) -> bool {
        let to = y.clamp(0.0, self.end());
        if !y.is_finite() || to == self.top {
            return false;
        }
        let took = self.moved.map(|m| now.duration_since(m).as_secs_f64());
        let by = to - self.top;
        self.speed = match took {
            Some(t) if t <= 0.2 => self.speed * 0.6 + by / t.max(0.004) * 0.4,
            _ => by.signum(),
        };
        (self.top, self.moved) = (to, Some(now));
        // Whoever scrolls is where they want to be.
        self.back = None;
        true
    }
    pub fn rests(&mut self) {
        (self.speed, self.moved) = (0.0, None);
    }
    /// Whether the wheel is for something in the page there, and not for the
    /// page as a whole.
    pub fn is_for_page(&self, at: (f64, f64), by: (f64, f64)) -> bool {
        let Some(p) = &self.plan else { return false };
        let way = match by.0.abs() > by.1.abs() {
            true if by.0 < 0.0 => 'l',
            true => 'r',
            false if by.1 < 0.0 => 'u',
            false => 'd',
        };
        p.zones.iter().any(|z| {
            let ([l, t, r, b], x) = (z.rect, at.0);
            let y = if z.is_still { at.1 } else { at.1 + self.top };
            let is_in = (l..r).contains(&x) && (t..b).contains(&y);
            is_in && (z.ways.contains('a') || z.ways.contains(way))
        })
    }

    // ---- How it looks ----

    /// Draws what a window of this size sees, with so many dots to a pixel of
    /// the page.
    pub fn draw(&self, size: [f64; 2], dots: f64, to: &mut impl Canvas<P>) {
        let Some(p) = &self.plan else { return };
        let [r, g, b] = p.ground;
        to.color([0.0, 0.0, size[0], size[1]], [r, g, b, 1.0]);
        // One dot to one wherever that is what was painted.
        let each = dots / p.scale;
        let each = if (each - 1.0).abs() < 1e-3 { 1.0 } else { each };
        for s in &p.sheets {
            let (right, down) = s.way.moved(self.top, p.size[1]);
            // On whole dots, or letters would swim.
            let left = (right * dots).round();
            let top = ((down - self.top) * dots).round();
            if let Some([l, t, r, b]) = s.clip {
                let [l, r] = [l, r].map(|x| (x * dots).round());
                let [t, b] = [t, b].map(|y| ((y - self.top) * dots).round());
                to.within(Some([l, t, r - l, b - t]));
            }
            let row = f64::from(HIGH) * each;
            let first = (-top / row).floor().max(0.0) as u32;
            let last = ((size[1] - top) / row).ceil().clamp(0.0, 1e5) as u32;
            for row in first..last {
                let Some(held) = self.tiles.get(&Place { sheet: s.id, row }) else {
                    continue;
                };
                let put = |rect: [i32; 4]| {
                    let [x, y, w, h] = rect.map(|v| f64::from(v) * each);
                    [left + x, top + y, w, h]
                };
                match &held.look {
                    None => {}
                    Some(Look::Color(c)) => to.color(put(held.rect), *c),
                    Some(Look::Picture {
                        picture, patches, ..
                    }) => {
                        to.picture(put(held.rect), picture);
                        for (rect, patch) in patches {
                            to.picture(put(*rect), patch);
                        }
                    }
                }
            }
            if s.clip.is_some() {
                to.within(None);
            }
        }
        for m in &p.marks {
            let [x, y, w, h] = m.rect;
            let y = if m.is_still { y } else { y - self.top };
            to.color([x * dots, y * dots, w * dots, h * dots], MARKED);
        }
    }
    /// How many of the tiles that should be seen are not there.
    pub fn holes(&self) -> usize {
        let Some(p) = &self.plan else { return 0 };
        let row = |y: f64| y * p.scale / f64::from(HIGH);
        let first = row(self.top).floor().max(0.0) as u32;
        let last = row((self.top + p.size[1]).min(p.high)).ceil().max(0.0) as u32;
        let Some(page) = p.sheets.iter().find(|s| s.way == Way::Page) else {
            return 0;
        };
        let is_there = |row| {
            self.tiles.contains_key(&Place {
                sheet: page.id,
                row,
            })
        };
        (first..last).filter(|r| !is_there(*r)).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::{plan, tile};

    struct Bytes(Vec<u8>);
    impl Picture for Bytes {
        fn new(_: i32, _: i32, _: bool, pixels: Vec<u8>) -> Self {
            Bytes(pixels)
        }
        fn pixels(&self) -> &[u8] {
            &self.0
        }
    }
    /// Writes down what it is to draw.
    #[derive(Default)]
    struct Said(Vec<String>);
    impl Canvas<Bytes> for Said {
        fn within(&mut self, rect: Option<[f64; 4]>) {
            self.0.push(format!("within {rect:?}"));
        }
        fn picture(&mut self, rect: [f64; 4], p: &Bytes) {
            self.0.push(format!("picture {rect:?} {:?}", p.0));
        }
        fn color(&mut self, rect: [f64; 4], color: [f32; 4]) {
            self.0.push(format!("color {rect:?} {color:?}"));
        }
    }
    fn takes(f: &mut Frame<Bytes>, n: [i32; 7], form: &str, pixels: &[u8]) {
        f.takes(Tile::of(tile(n, form, pixels), None).unwrap());
    }
    fn takes_plan(f: &mut Frame<Bytes>, number: u64, change: impl Fn(&mut crate::wire::Msg)) {
        let mut m = plan(number, "3 page");
        change(&mut m);
        f.takes_plan(Plan::of(&m).unwrap());
    }
    fn said(f: &Frame<Bytes>) -> Vec<String> {
        let mut s = Said::default();
        f.draw([600.0, 800.0], 2.0, &mut s);
        s.0
    }

    #[test]
    fn a_tile_is_seen_with_its_plan_and_not_before() {
        let mut f = Frame::default();
        takes(&mut f, [4, 3, 0, 0, 0, 2, 1], "rgb", &[9; 6]);
        assert_eq!((f.holds(), said(&f).len()), ((0, 0), 0));
        takes_plan(&mut f, 4, |_| {});
        assert_eq!(f.holds(), (1, 6));
        let all = said(&f);
        assert_eq!(
            all[0],
            "color [0.0, 0.0, 600.0, 800.0] [1.0, 0.0, 0.2, 1.0]"
        );
        assert_eq!(all[1], "picture [0.0, 0.0, 2.0, 1.0] [9, 9, 9, 9, 9, 9]");
        // Of a sheet that there is not, and of a plan that is over.
        takes(&mut f, [4, 8, 0, 0, 0, 2, 1], "rgb", &[9; 6]);
        takes(&mut f, [3, 3, 1, 0, 512, 2, 1], "rgb", &[9; 6]);
        assert_eq!(f.holds(), (1, 6));
        takes_plan(&mut f, 5, |m| m.fields[11] = "3:0".into());
        assert_eq!(f.holds(), (0, 0));
    }
    #[test]
    fn a_newer_part_goes_over_its_tile_and_at_last_into_it() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |_| {});
        takes(&mut f, [1, 3, 0, 0, 0, 3, 2], "rgb", &[0; 18]);
        takes(&mut f, [1, 3, 0, 1, 1, 1, 1], "part", &[7; 3]);
        assert_eq!(said(&f)[2], "picture [1.0, 1.0, 1.0, 1.0] [7, 7, 7]");
        // One that covers another takes its place.
        takes(&mut f, [1, 3, 0, 1, 1, 2, 1], "part", &[8; 6]);
        assert_eq!((said(&f).len(), f.holds()), (3, (1, 24)));
        for n in 0..PATCHES as i32 {
            let at = n % 3;
            takes(&mut f, [1, 3, 0, at, 0, 1, 1], "part", &[n as u8 + 10; 3]);
        }
        let one = Tile::of(tile([1, 3, 0, 0, 0, 3, 2], "rgb", &[0; 18]), None).unwrap();
        let mut held: Held<Bytes> = Held::of(one);
        for n in 0..=PATCHES as i32 {
            // Each leaves the others uncovered.
            let m = tile([1, 3, 0, n % 3, n % 2, 1, 1], "part", &[n as u8; 3]);
            let t = Tile::of(m, None).unwrap();
            held.takes(t);
        }
        assert!(held.bytes <= 18 + PATCHES * 3);
        // One with holes is written into its tile at once.
        takes(&mut f, [1, 3, 1, 0, 512, 2, 1], "rgba", &[1; 8]);
        takes(&mut f, [1, 3, 1, 1, 512, 1, 1], "part with holes", &[5; 4]);
        let all = said(&f);
        assert!(
            all.last().unwrap().ends_with("[1, 1, 1, 1, 5, 5, 5, 5]"),
            "{all:?}"
        );
        // What does not fit into its tile is not taken.
        let before = said(&f);
        takes(&mut f, [1, 3, 0, 2, 0, 2, 1], "part", &[7; 6]);
        takes(&mut f, [1, 3, 0, 0, 0, 1, 1], "part with holes", &[7; 4]);
        assert_eq!(said(&f), before);
    }
    #[test]
    fn many_parts_are_made_one_with_their_tile() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |_| {});
        let wide = PATCHES as i32 + 2;
        takes(
            &mut f,
            [1, 3, 0, 0, 0, wide, 1],
            "rgb",
            &vec![0; wide as usize * 3],
        );
        for n in 0..=PATCHES as i32 {
            takes(&mut f, [1, 3, 0, n, 0, 1, 1], "part", &[n as u8 + 1; 3]);
        }
        let all = said(&f);
        assert_eq!(all.len(), 2);
        let is: Vec<u8> = (0..wide as u8 * 3)
            .map(|b| if b / 3 <= PATCHES as u8 { b / 3 + 1 } else { 0 })
            .collect();
        assert!(all[1].ends_with(&format!("{is:?}")), "{all:?}");
    }
    #[test]
    fn whoever_comes_back_is_where_they_were_once_the_page_is_long_enough() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |_| {});
        assert!(f.goes_to(300.0, Instant::now()) && f.end() == 600.0);
        f.is_other(Some(500.0));
        // What is seen stays for now.
        assert_eq!(f.top, 300.0);
        takes_plan(&mut f, 2, |m| m.fields[3] = "700".into());
        assert_eq!(f.top, 300.0);
        takes_plan(&mut f, 3, |_| {});
        assert_eq!(f.top, 500.0);
        takes_plan(&mut f, 4, |m| m.fields[7] = "by -20".into());
        assert_eq!(f.top, 480.0);
        takes_plan(&mut f, 5, |m| m.fields[7] = "to 9000".into());
        assert_eq!(f.top, 600.0);
        f.is_other(None);
        takes_plan(&mut f, 6, |_| {});
        assert_eq!(f.top, 0.0);
    }
    #[test]
    fn what_stays_in_view_and_what_is_cut_is_where_it_belongs() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |m| {
            m.fields[9] = "3 page\n4 screen 10,20,30,40".into();
            m.fields[12] = "p 1 100 5 5\ns 1 2 5 5".into();
        });
        takes(&mut f, [1, 4, 0, 0, 0, 1, 1], "rgba", &[1; 4]);
        takes(&mut f, [1, 3, 0, 0, 0, 600, 512], "flat", &[255, 0, 0]);
        f.goes_to(50.0, Instant::now());
        let all = said(&f);
        assert_eq!(
            all[1],
            "color [0.0, -100.0, 600.0, 512.0] [1.0, 0.0, 0.0, 1.0]"
        );
        assert_eq!(all[2], "within Some([20.0, -60.0, 40.0, 40.0])");
        assert_eq!(all[3], "picture [0.0, 0.0, 1.0, 1.0] [1, 1, 1, 1]");
        assert_eq!(all[4], "within None");
        assert!(all[5].starts_with("color [2.0, 100.0, 10.0, 10.0]"));
        assert!(all[6].starts_with("color [2.0, 4.0, 10.0, 10.0]"));
    }
    #[test]
    fn the_wheel_is_for_what_it_is_over() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |m| {
            m.fields[10] = "p ud 0 500 100 600\ns a 200 0 300 50".into();
        });
        let down = (0.0, 9.0);
        assert!(!f.is_for_page((50.0, 50.0), down));
        f.goes_to(500.0, Instant::now());
        assert!(f.is_for_page((50.0, 50.0), down));
        assert!(!f.is_for_page((50.0, 50.0), (9.0, 1.0)));
        assert!(f.is_for_page((250.0, 10.0), (9.0, 1.0)));
    }
    #[test]
    fn what_nobody_sees_is_given_up_while_its_page_sleeps() {
        let mut f = Frame::default();
        takes_plan(&mut f, 1, |m| {
            m.fields[3] = "4000".into();
            m.fields[9] = "3 page\n4 screen".into();
        });
        for row in 0..15 {
            takes(&mut f, [1, 3, row, 0, row * 512, 2, 1], "rgb", &[9; 6]);
        }
        takes(&mut f, [1, 4, 0, 0, 0, 2, 1], "rgb", &[9; 6]);
        f.goes_to(1000.0, Instant::now());
        f.keeps_what_is_seen();
        // From 2000 to 2800 dots down, and what stays in view.
        let mut rows: Vec<u32> = f
            .tiles
            .keys()
            .filter(|t| t.sheet == 3)
            .map(|t| t.row)
            .collect();
        rows.sort_unstable();
        assert_eq!((rows, f.tiles.len(), f.holes()), (vec![3, 4, 5], 4, 0));
    }
    #[test]
    fn a_page_gets_no_more_room_than_there_is() {
        let mut f: Frame<Bytes> = Frame::default();
        takes_plan(&mut f, 1, |_| {});
        f.bytes = ROOM - 5;
        takes(&mut f, [1, 3, 0, 0, 0, 2, 1], "rgb", &[9; 6]);
        assert_eq!(f.tiles.len(), 0);
        for _ in 0..WAITING + 5 {
            takes(&mut f, [2, 3, 0, 0, 0, 1, 1], "rgb", &[9; 3]);
        }
        assert_eq!(f.next.len(), WAITING);
        // Nor for what waits, however few tiles it is.
        f.next.truncate(1);
        f.next[0].pixels = vec![0; AHEAD - 3];
        takes(&mut f, [2, 3, 0, 0, 0, 1, 1], "rgb", &[9; 3]);
        takes(&mut f, [2, 3, 0, 0, 0, 1, 1], "rgb", &[9; 3]);
        assert_eq!(f.next.len(), 2);
    }
    #[test]
    fn a_hand_that_scrolls_has_a_speed_until_it_rests() {
        let mut f: Frame<Bytes> = Frame::default();
        takes_plan(&mut f, 1, |_| {});
        let from = Instant::now();
        assert!(f.goes_to(10.0, from));
        assert_eq!(f.speed, 1.0);
        for n in 1..20 {
            f.goes_to(
                10.0 + f64::from(n) * 10.0,
                from + Duration::from_millis(10) * n,
            );
        }
        assert!((900.0..1001.0).contains(&f.speed), "{}", f.speed);
        f.rests();
        assert_eq!(f.speed, 0.0);
        assert!(!f.goes_to(f.top, from) && !f.goes_to(f64::NAN, from));
    }
}
