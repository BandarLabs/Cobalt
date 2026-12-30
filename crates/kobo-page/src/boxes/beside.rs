//! What lines go around at the side of a float: `shape-outside` and what goes
//! with it.

use super::along;
use crate::css::value::{tokens, Cur};
use crate::page::{page, Page, Part};
use crate::scene::pictures::{self, Gallery};
use crate::scene::read::{self, Gradient, Picture, Size};
use crate::scene::skin::{self, Cut, Wide};
use kobo_dom::NodeId;
use kobo_flow::style::{Around, AroundShape, Radius, Traced, Traces};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use kobo_paint::scene::{Image, Rect};
use std::any::Any;
use std::rc::Rc;

/// What the styles of a float say of its shape.
pub(super) struct Says<'a> {
    pub outside: &'a str,
    pub margin: f32,
    /// How much of a picture has to be seen for lines to go around it.
    pub least: f32,
    /// For the numbers of a path that is written out.
    pub zoom: f32,
    /// How round the corners of its box are, from the upper left one on.
    pub corners: [Rc<str>; 4],
    /// How those are bent.
    pub bends: [f32; 4],
}
/// The shape, and the address of the picture that it waits for.
pub(super) fn read(vm: &mut Vm, n: NodeId, s: &Says) -> (Option<Around>, Option<Rc<str>>) {
    let t = s.outside;
    if t == "none" {
        return (None, None);
    }
    let made = |shape, within, round| Around {
        shape,
        within,
        margin: s.margin,
        round,
        bends: s.bends,
    };
    if is_picture(t) {
        let toks = tokens(t);
        let of = match read::read_picture(&mut Cur::new(&toks), 1.0) {
            Some(Picture::Gradient(g)) => Of::Gradient(g),
            Some(Picture::Address(a)) => match pixels(vm, n, &a) {
                Come::Here(i) => Of::Image(i),
                Come::Never => return (None, None),
                Come::Later => return (None, Some(a)),
            },
            _ => return (None, None),
        };
        let seen = Seen {
            said: format!("{} {t}", s.least),
            of,
            least: s.least,
        };
        let shape = AroundShape::Rows(Traced(Rc::new(seen)));
        return (Some(made(shape, 3, None)), None);
    }
    let within = match t {
        t if t.contains("content-box") => 3,
        t if t.contains("padding-box") => 2,
        t if t.contains("border-box") => 1,
        _ => 0,
    };
    let one = |s: &Size| match s {
        Size::Sum(a, b) => [*a, *b],
        _ => [0.0; 2],
    };
    let some = |r: [[[f32; 2]; 2]; 4]| (r != [[[0.0; 2]; 2]; 4]).then_some(r);
    // The name of the box may stand on either side of the shape.
    let (Some(open), Some(end)) = (t.find('('), t.rfind(')')) else {
        let round = [0, 1, 2, 3].map(|i| {
            let toks = tokens(&s.corners[i]);
            let mut c = Cur::new(&toks);
            let across = read::read_size(&mut c).unwrap_or(read::NONE);
            let down = read::read_size(&mut c).unwrap_or(across.clone());
            [one(&across), one(&down)]
        });
        return (Some(made(AroundShape::Box, within, some(round))), None);
    };
    let from = t[..open].rfind(' ').map_or(0, |i| i + 1);
    let Some(cut) = t.get(from..=end).and_then(|t| skin::cut(t, s.zoom)) else {
        return (None, None);
    };
    let mut round = None;
    let shape = match cut {
        Cut::Inset(sides, r) => {
            round = some(r.map(|r| [one(&r[0]), one(&r[1])]));
            AroundShape::Inset([0, 1, 2, 3].map(|i| one(&sides[i])))
        }
        Cut::Polygon(p, _) => {
            AroundShape::Polygon(p.iter().map(|[x, y]| [one(x), one(y)]).collect())
        }
        Cut::Line(line, zoom) => AroundShape::Line(Traced(Rc::new(Line {
            said: format!("{zoom} {line}"),
            line,
            zoom,
        }))),
        Cut::Ellipse(r, at, circle) => {
            // A share is that of the box, which is not known yet.
            let r = r.map(|r| match r {
                Wide::Of(s) => Radius::Is(one(&s)),
                Wide::To(r) => r,
            });
            AroundShape::Ellipse(r, [one(&at[0]), one(&at[1])], circle)
        }
    };
    (Some(made(shape, within, round)), None)
}
/// Whether a value is a picture and no shape.
pub fn is_picture(t: &str) -> bool {
    let Some((name, _)) = t.split_once('(') else {
        return false;
    };
    !matches!(
        name.rsplit(' ').next(),
        Some("inset" | "rect" | "xywh" | "circle" | "ellipse" | "polygon" | "path" | "shape")
    )
}
enum Come {
    Here(Image),
    Later,
    Never,
}
/// The pixels of a picture. Where lines begin can be asked, and would tell a
/// page what is in a picture of somebody else's, so that those are left out.
fn pixels(vm: &mut Vm, n: NodeId, address: &str) -> Come {
    if !pictures::is_on(vm) {
        return Come::Never;
    }
    let dom = &page(vm).dom;
    let own = dom.document(dom.node(n).doc);
    let is_own = own.is_some_and(|d| crate::url::same_origin(&d.url, address));
    if !is_own && !address.starts_with("data:") && !address.starts_with("blob:") {
        return Come::Never;
    }
    let Some(art) = pictures::Of(vm).art(address) else {
        return match pictures::is_broken(page(vm), address) {
            true => Come::Never,
            false => Come::Later,
        };
    };
    let size = art.natural().0.map(|x| x.unwrap_or(300.0));
    let need = size.map(|x| x.clamp(1.0, MOST) as u32);
    pictures::drawn(vm, address, need).map_or(Come::Never, Come::Here)
}
/// There are no more rows than this, and those of a larger float are higher.
const MOST: f32 = 1024.0;

#[derive(Debug)]
struct Line {
    said: String,
    line: Box<str>,
    zoom: f32,
}
impl Traces for Line {
    fn said(&self) -> &str {
        &self.said
    }
    fn corners(&self, size: [f32; 2]) -> Vec<[f32; 2]> {
        let all = along::ring(&self.line, size.map(f64::from)).unwrap_or_default();
        all.into_iter().map(|p| p.map(|x| x * self.zoom)).collect()
    }
}
#[derive(Debug)]
enum Of {
    Gradient(Rc<Gradient>),
    Image(Image),
}
#[derive(Debug)]
struct Seen {
    said: String,
    of: Of,
    least: f32,
}
impl Traces for Seen {
    fn said(&self) -> &str {
        &self.said
    }
    fn rows(&self, [w, h]: [f32; 2], columns: bool) -> (Vec<Option<[f32; 2]>>, f32) {
        // So many pixels stand for one here.
        let each = (w.max(h) / MOST).max(1.0);
        let [across, down] = [w, h].map(|x| (x / each).ceil().clamp(0.0, MOST) as usize);
        if across == 0 || down == 0 {
            return (Vec::new(), each);
        }
        let least = self.least * 255.0;
        let mut out: Vec<Option<[f32; 2]>> = vec![None; if columns { across } else { down }];
        let mut see = |x: usize, y: usize, alpha: u8| {
            if f32::from(alpha) <= least {
                return;
            }
            let (row, at) = if columns { (x, y) } else { (y, x) };
            let (from, to) = (at as f32 * each, (at + 1) as f32 * each);
            if let Some(r) = out.get_mut(row) {
                let [a, b] = r.unwrap_or([from, to]);
                *r = Some([a.min(from), b.max(to)]);
            }
        };
        match &self.of {
            Of::Gradient(g) => {
                let brush = g.brush(Rect {
                    at: [0.0; 2],
                    size: [w / each, h / each],
                });
                kobo_paint::raster::alphas(&brush, [across, down], |y, all| {
                    for (x, a) in all.iter().enumerate() {
                        see(x, y, *a);
                    }
                });
            }
            Of::Image(i) => {
                let Some(bytes) = i.each() else {
                    return (Vec::new(), each);
                };
                let [iw, ih] = i.size.map(|x| x as usize);
                // It fills the box, whatever its own proportions are.
                let place = |n: usize, whole: f32, of: usize| {
                    let at = (n as f32 + 0.5) * each / whole * of as f32;
                    (at as usize).min(of.saturating_sub(1))
                };
                for y in 0..down {
                    let row = place(y, h, ih) * iw;
                    for x in 0..across {
                        let at = (row + place(x, w, iw)) * bytes + bytes - 1;
                        let alpha = match bytes {
                            1 => 255,
                            _ => i.rgba.get(at).copied().unwrap_or(0),
                        };
                        see(x, y, alpha);
                    }
                }
            }
        }
        (out, each)
    }
}

/// Which elements wait for a picture to get their shape from, and whether they
/// have been told that it is there.
#[derive(Default)]
struct Waiting(QuickMap<NodeId, (Rc<str>, bool)>);
impl Part for Waiting {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n, _| !gone(*n));
    }
}
pub(super) fn wait(p: &mut Page, n: NodeId, address: &Rc<str>) {
    p.part::<Waiting>().0.insert(n, (address.clone(), false));
}
fn is_settled(p: &Page, address: &str) -> bool {
    pictures::has_come(p, address) || pictures::is_broken(p, address)
}
/// Something else once the picture has come, for whoever remembers looks.
pub(super) fn mark(p: &Page, n: NodeId) -> u64 {
    let waiting = p.part_ref::<Waiting>().and_then(|w| w.0.get(&n));
    u64::from(waiting.is_some_and(|(a, _)| is_settled(p, a))) << 41
}
/// Those whose picture has come since this was asked the last time.
pub(super) fn came(p: &mut Page) -> Vec<NodeId> {
    let Some(w) = p.part_ref::<Waiting>().filter(|w| !w.0.is_empty()) else {
        return Vec::new();
    };
    let all =
        w.0.iter()
            .filter(|(_, (a, told))| !told && is_settled(p, a));
    let all: Vec<NodeId> = all.map(|(n, _)| *n).collect();
    let w = p.part::<Waiting>();
    for n in &all {
        if let Some(x) = w.0.get_mut(n) {
            x.1 = true;
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_and_a_picture_are_told_apart() {
        for t in ["circle(3px)", "margin-box inset(1px)", "content-box"] {
            assert!(!is_picture(t), "{t}");
        }
        for t in ["url(\"a.png\")", "linear-gradient(red, blue)"] {
            assert!(is_picture(t), "{t}");
        }
    }
    #[test]
    fn lines_go_around_what_is_seen_of_a_gradient() {
        let t = "linear-gradient(to right, black 50%, transparent 50%)";
        let toks = tokens(t);
        let Some(Picture::Gradient(g)) = read::read_picture(&mut Cur::new(&toks), 1.0) else {
            panic!("no gradient")
        };
        let s = Seen {
            said: t.into(),
            of: Of::Gradient(g),
            least: 0.0,
        };
        let (rows, each) = s.rows([20.0, 4.0], false);
        assert_eq!((rows.len(), each), (4, 1.0));
        assert_eq!(rows[0], Some([0.0, 10.0]));
        let (columns, _) = s.rows([20.0, 4.0], true);
        assert_eq!((columns[9], columns[10]), (Some([0.0, 4.0]), None));
    }
}
