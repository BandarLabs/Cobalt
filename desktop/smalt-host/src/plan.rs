//! What a page says of how it looks: its tiles, and how it is put together from
//! its sheets. It comes from the page, so every number in it is looked at.

use crate::wire::Msg;

/// The highest tile that a page may send, in dots.
pub const HIGH: i32 = 512;
/// The sheet and which of its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub sheet: u32,
    pub row: u32,
}
/// From the left, the top, the right and the bottom edge, in pixels of the page.
pub type Rect = [f64; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Nothing is painted there.
    Nothing,
    /// All of it has the color of its first three bytes.
    Flat,
    Rgb,
    /// With holes, the colors multiplied by how much is there.
    Rgba,
}
/// A piece of the page as it came.
#[derive(Debug, PartialEq)]
pub struct Tile {
    pub plan: u64,
    pub place: Place,
    /// Left, top, width and height, in dots from the corner of its sheet.
    pub rect: [i32; 4],
    pub form: Form,
    /// Only a part of one that is there already.
    pub is_part: bool,
    pub pixels: Vec<u8>,
}
impl Tile {
    /// `lies` are its pixels if they did not come with it. Whatever does not
    /// add up is none.
    pub fn of(mut m: Msg, lies: Option<Vec<u8>>) -> Option<Tile> {
        let n: Vec<i64> = (0..7).map_while(|n| m.text(n).parse().ok()).collect();
        let &[plan, sheet, row, x, y, w, h] = n.as_slice() else {
            return None;
        };
        let high = i64::from(HIGH);
        let is_right = (0..100_000).contains(&sheet)
            && (0..100_000).contains(&row)
            && (0..20_000).contains(&x)
            && (row * high..(row + 1) * high).contains(&y)
            && (1..=20_000).contains(&w)
            && (1..=high).contains(&h);
        let (form, each, is_part) = match m.bytes(7) {
            b"none" => (Form::Nothing, 0, false),
            b"flat" => (Form::Flat, 0, false),
            b"rgb" => (Form::Rgb, 3, false),
            b"rgba" => (Form::Rgba, 4, false),
            b"part" => (Form::Rgb, 3, true),
            b"part with holes" => (Form::Rgba, 4, true),
            _ => return None,
        };
        let pixels = lies.or_else(|| m.fields.get_mut(8).map(std::mem::take))?;
        let size = match form {
            Form::Flat => 3,
            _ => w * h * each,
        };
        if !is_right || i64::try_from(pixels.len()) != Ok(size) {
            return None;
        }
        Some(Tile {
            plan: u64::try_from(plan).ok()?,
            place: Place {
                sheet: u32::try_from(sheet).ok()?,
                row: u32::try_from(row).ok()?,
            },
            rect: [x, y, w, h].map(|v| i32::try_from(v).unwrap_or(0)),
            form,
            is_part,
            pixels,
        })
    }
}

/// How far down from its place something is that stays in view, as in the
/// engine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stick {
    top: Option<f64>,
    bottom: Option<f64>,
    least: f64,
    most: f64,
}
impl Stick {
    fn moved(&self, from: f64, to: f64) -> f64 {
        let down = self.top.map_or(0.0, |t| from - t).min(self.most);
        match down > 0.0 {
            true => down,
            false => self.bottom.map_or(0.0, |b| to - b).max(self.least).min(0.0),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    Page,
    Screen,
    Stick(Vec<Stick>),
    Moved(f64, f64),
}
impl Way {
    /// How far to the right and down it is on a screen from `top` on.
    pub fn moved(&self, top: f64, high: f64) -> (f64, f64) {
        match self {
            Way::Page => (0.0, 0.0),
            Way::Screen => (0.0, top),
            Way::Stick(all) => (0.0, all.iter().map(|s| s.moved(top, top + high)).sum()),
            Way::Moved(right, down) => (*right, *down),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub id: u32,
    pub way: Way,
    /// What is seen of it, in pixels of the page.
    pub clip: Option<Rect>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    To(f64),
    By(f64),
}
/// A place where the wheel may be meant for something else than the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    /// It does not move with the page.
    pub is_still: bool,
    pub ways: String,
    pub rect: Rect,
}
/// Something that is marked, in dots.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub is_still: bool,
    /// Left, top, width and height.
    pub rect: [f64; 4],
}
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub number: u64,
    /// Of the window, in pixels of the page.
    pub size: [f64; 2],
    /// The height of the page.
    pub high: f64,
    pub scale: f64,
    pub ground: [f32; 3],
    pub moves: u64,
    pub go: Option<Go>,
    pub is_locked: bool,
    pub sheets: Vec<Sheet>,
    pub zones: Vec<Zone>,
    pub gone: Vec<Place>,
    pub marks: Vec<Mark>,
}

/// Numbers that somebody can go on with.
fn numbers<'a>(all: impl Iterator<Item = &'a str>) -> Option<Vec<f64>> {
    let of = |t: &str| {
        t.parse()
            .ok()
            .filter(|v: &f64| v.is_finite() && v.abs() <= 1e8)
    };
    all.map(of).collect()
}
fn rect<'a>(all: impl Iterator<Item = &'a str>) -> Option<Rect> {
    let v = <[f64; 4]>::try_from(numbers(all)?).ok()?;
    (v[2] >= v[0] && v[3] >= v[1]).then_some(v)
}
pub fn places(text: &str) -> Vec<Place> {
    let one = |t: &str| {
        let (sheet, row) = t.split_once(':')?;
        Some(Place {
            sheet: sheet.parse().ok()?,
            row: row.parse().ok()?,
        })
    };
    text.split(' ').filter_map(one).collect()
}
fn sheet(line: &str) -> Option<Sheet> {
    let mut parts = line.split(' ');
    let id = parts.next()?.parse().ok()?;
    let way = parts.next()?;
    let way = if way == "screen" {
        Way::Screen
    } else if let Some(by) = way.strip_prefix("moved:") {
        let [x, y] = <[f64; 2]>::try_from(numbers(by.split(','))?).ok()?;
        Way::Moved(x, y)
    } else if let Some(all) = way.strip_prefix("stick:") {
        Way::Stick(all.split(';').take(200).filter_map(stick).collect())
    } else {
        Way::Page
    };
    let clip = parts.next().and_then(|c| rect(c.split(',')));
    Some(Sheet { id, way, clip })
}
fn stick(text: &str) -> Option<Stick> {
    let mut parts = text.split(',');
    let mut end = || match parts.next()? {
        "-" => Some(None),
        v => numbers(std::iter::once(v)).map(|v| Some(v[0])),
    };
    let (top, bottom) = (end()?, end()?);
    let [least, most] = <[f64; 2]>::try_from(numbers(parts)?).ok()?;
    (least <= 0.0 && most >= 0.0).then_some(Stick {
        top,
        bottom,
        least,
        most,
    })
}
impl Plan {
    pub fn of(m: &Msg) -> Option<Plan> {
        if m.fields.len() != 14 {
            return None;
        }
        let n = [1, 2, 3, 4].map(|at| m.text(at));
        let n = numbers(n.iter().map(|t| &**t))?;
        let (size, high, scale) = ([n[0], n[1]], n[2], n[3]);
        let is_right = size.iter().all(|s| (1.0..=20_000.0).contains(s))
            && (0.0..=2e7).contains(&high)
            && (0.1..=16.0).contains(&scale);
        if !is_right {
            return None;
        }
        let ground = numbers(m.text(5).split(',')).unwrap_or_default();
        let ground = <[f64; 3]>::try_from(ground).unwrap_or([255.0; 3]);
        let to = m.text(7);
        let go = to.split_once(' ').and_then(|(how, y)| {
            let y = numbers(std::iter::once(y))?[0];
            Some(match how {
                "to" => Go::To(y.max(0.0)),
                _ => Go::By(y),
            })
        });
        let (sheets, zones, marks) = (m.text(9), m.text(10), m.text(12));
        let zone = |line: &str| {
            let mut parts = line.splitn(3, ' ');
            Some(Zone {
                is_still: parts.next()? == "s",
                ways: parts.next()?.into(),
                rect: rect(parts.next()?.split(' '))?,
            })
        };
        let mark = |line: &str| {
            let (still, at) = line.split_once(' ')?;
            Some(Mark {
                is_still: still == "s",
                rect: <[f64; 4]>::try_from(numbers(at.split(' '))?).ok()?,
            })
        };
        Some(Plan {
            number: m.text(0).parse().ok()?,
            size,
            high,
            scale,
            ground: ground.map(|c| (c.clamp(0.0, 255.0) / 255.0) as f32),
            moves: m.text(6).parse().ok()?,
            go,
            is_locked: m.bytes(8) == b"1",
            sheets: sheets.lines().take(200).filter_map(sheet).collect(),
            zones: zones.lines().take(400).filter_map(zone).collect(),
            gone: places(&m.text(11)),
            marks: marks.lines().take(3000).filter_map(mark).collect(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn tile(n: [i32; 7], form: &str, pixels: &[u8]) -> Msg {
        let m = n.iter().fold(Msg::new(b'i', 1), |m, n| m.num(n));
        m.with(form).with(pixels)
    }
    pub(crate) fn plan(number: u64, sheets: &str) -> Msg {
        let m = Msg::new(b'f', 1).num(number).num(300).num(400).num(1000);
        let m = m.num(2).with("255,0,51").num(3).with("").num(0);
        m.with(sheets).with("").with("").with("").with("")
    }

    #[test]
    fn a_tile_is_taken_only_if_all_of_it_adds_up() {
        let right = tile([4, 3, 1, 5, 512, 2, 1], "rgb", &[9; 6]);
        let t = Tile::of(right.clone(), None).unwrap();
        assert_eq!((t.plan, t.place), (4, Place { sheet: 3, row: 1 }));
        assert_eq!(
            (t.rect, t.form, t.is_part),
            ([5, 512, 2, 1], Form::Rgb, false)
        );
        for bad in [
            tile([4, 3, 1, 5, 512, 2, 1], "rgb", &[9; 5]),
            tile([4, 3, 1, 5, 512, 2, 1], "rgba", &[9; 6]),
            tile([4, 3, 1, 5, 512, 2, 1], "what", &[9; 6]),
            tile([4, 3, 1, 5, 511, 2, 1], "rgb", &[9; 6]),
            tile([4, 3, 1, 5, 512, 2, 513], "rgb", &[9; 3078]),
            tile([4, 3, 1, -5, 512, 2, 1], "rgb", &[9; 6]),
            tile([4, 3, 1, 5, 512, 0, 1], "rgb", &[]),
            tile([-4, 3, 1, 5, 512, 2, 1], "rgb", &[9; 6]),
            Msg::new(b'i', 1),
        ] {
            assert_eq!(Tile::of(bad, None), None);
        }
        // Its pixels may lie somewhere else.
        let m = tile([4, 3, 1, 5, 512, 2, 1], "part with holes", &[]);
        let t = Tile::of(m.clone(), Some(vec![1; 8])).unwrap();
        assert!(t.is_part && t.form == Form::Rgba && t.pixels == [1; 8]);
        assert_eq!(Tile::of(m, Some(vec![1; 7])), None);
        let flat = tile([4, 3, 1, 5, 512, 900, 300], "flat", &[1, 2, 3]);
        assert_eq!(Tile::of(flat, None).unwrap().pixels, [1, 2, 3]);
    }
    #[test]
    fn a_plan_is_read_and_what_is_wrong_in_it_left_out() {
        let sheets = "1 page\n2 screen 0,10,300,50\n3 stick:50,-,0,100;-,9,-20,0\n\
                      4 moved:5,-7\nx page\n5 moved:1\n6 stick:1,2,3,4";
        let p = Plan::of(&plan(9, sheets)).unwrap();
        assert_eq!(
            (p.number, p.size, p.high, p.scale),
            (9, [300.0, 400.0], 1000.0, 2.0)
        );
        assert_eq!(p.ground, [1.0, 0.0, 0.2]);
        let ids: Vec<u32> = p.sheets.iter().map(|s| s.id).collect();
        // The last one holds on to nothing, as its numbers mean nothing.
        assert_eq!(ids, [1, 2, 3, 4, 6]);
        assert_eq!(p.sheets[1].clip, Some([0.0, 10.0, 300.0, 50.0]));
        assert_eq!(p.sheets[3].way, Way::Moved(5.0, -7.0));
        assert_eq!(p.sheets[4].way, Way::Stick(Vec::new()));
        for (at, bad) in [(1, "0"), (2, "nan"), (3, "-1"), (4, "0"), (0, "x")] {
            let mut m = plan(9, "1 page");
            m.fields[at] = bad.into();
            assert_eq!(Plan::of(&m), None, "{at}");
        }
        let mut m = plan(9, "1 page");
        m.fields[7] = "by -40".into();
        m.fields[10] = "s ud 1 2 3 4\np a 4 3 2 1".into();
        m.fields[11] = "1:2 3: 4:5".into();
        m.fields[12] = "s 1 2 3 4\np 1 2 3".into();
        let p = Plan::of(&m).unwrap();
        assert_eq!(p.go, Some(Go::By(-40.0)));
        assert_eq!((p.zones.len(), p.zones[0].is_still), (1, true));
        assert_eq!((p.gone.len(), p.marks.len()), (2, 1));
    }
    #[test]
    fn what_stays_in_view_goes_along_as_far_as_it_may() {
        let of = |text: &str, top| sheet(text).unwrap().way.moved(top, 500.0);
        assert_eq!(of("1 stick:50,-,0,100", 20.0), (0.0, 0.0));
        assert_eq!(of("1 stick:50,-,0,100", 120.0), (0.0, 70.0));
        assert_eq!(of("1 stick:50,-,0,100", 900.0), (0.0, 100.0));
        assert_eq!(of("1 stick:-,700,-150,0", 100.0), (0.0, -100.0));
        assert_eq!(of("1 stick:-,700,-50,0", 100.0), (0.0, -50.0));
        assert_eq!(of("1 screen", 120.0), (0.0, 120.0));
    }
}
