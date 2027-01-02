//! `<meta name=viewport>`: how wide the window is that a page is laid out for
//! on a small screen. A page made for a wide one is laid out wide and shown
//! smaller.
//!
//! Its text is small then, and on paper nobody pinches a page to read a line.
//! So each page is tried at the width of the screen first, also one that asks
//! for more, and only one that does not fit there gets its wide window.
//!
//! A long article may have one map in it that is too wide, or a table. Then
//! that is shown smaller, and not all of its text.

use crate::boxes::{self, Boxes, Doc};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, NodeId};
use kobo_flow::style::{Overflow, Position};
use kobo_flow::{Id, Kind};
use kobo_js::Vm;
use std::any::Any;
use std::collections::{HashMap, HashSet};

/// What pages are laid out for that say nothing and do not fit.
const DESK: f64 = 980.0;
/// A page that is this much wider than the screen is made for a desk. One that
/// is a little too wide is shown a little smaller.
const FAR: f64 = 1.3;
/// What is up to this much wider than the screen fits: numbers are rounded.
const NEARLY: f64 = 1.02;
/// Nothing is shown smaller than this, as nobody could read it.
const LEAST: f64 = 0.25;
/// So often parts of a page are made smaller in one go before the page is wide
/// after all. What is in them may not get smaller by as much.
const TRIES: u32 = 3;

#[derive(Default)]
struct Viewport {
    /// The size of the screen in CSS pixels.
    screen: [u32; 2],
    /// The width a page needs that has shown that it does not fit.
    wide: Option<f64>,
    /// What the page asks for, and the version of the tree it was read from.
    /// Scripts ask for sizes far more often than the tree changes.
    asks: Option<(u64, Option<String>)>,
    /// The parts that are shown smaller to fit, and by how much.
    fitted: HashMap<NodeId, f64>,
}
impl Part for Viewport {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The screen has this size.
pub fn set(p: &mut Page, width: u32, height: u32) {
    let v = p.part::<Viewport>();
    if v.screen[0] != width {
        let was = std::mem::take(&mut v.fitted);
        look_again(p, was.into_keys().collect());
    }
    p.part::<Viewport>().screen = [width, height];
    (p.options.width, p.options.height) = (width, height);
}
/// By how much the page is shown smaller, 1 for not at all.
pub fn zoom(p: &Page) -> f64 {
    let screen = p.part_ref::<Viewport>().map_or(0, |v| v.screen[0]);
    match screen {
        0 => 1.0,
        w => f64::from(w) / f64::from(p.options.width.max(1)),
    }
}

/// By how much an element is shown smaller than the page around it, so that it
/// fits.
pub fn fitted(p: &Page, n: NodeId) -> Option<f64> {
    let all = &p.part_ref::<Viewport>()?.fitted;
    all.get(&n).copied()
}
/// These are shown in another size than before.
fn look_again(p: &mut Page, all: Vec<NodeId>) {
    for n in all {
        if p.dom.element(n).is_some() {
            p.dom.sized_otherwise(n);
            boxes::resized(p, n);
        }
    }
}

/// What the page asks for: the last one that says anything counts.
fn written(p: &mut Page) -> Option<String> {
    let version = p.dom.version;
    if let Some((of, text)) = &p.part::<Viewport>().asks {
        if *of == version {
            return text.clone();
        }
    }
    let text = read(p);
    p.part::<Viewport>().asks = Some((version, text.clone()));
    text
}
fn read(p: &Page) -> Option<String> {
    let dom = &p.dom;
    let html = dom.document_element(p.main_doc())?;
    let head = local_name!("head");
    let head: NodeId = dom.child_elements(html).find(|&n| dom.is_html(n, &head))?;
    let name = |n: NodeId| {
        dom.attr(n, &local_name!("name"))
            .is_some_and(|t| t.eq_ignore_case("viewport"))
    };
    let all = dom
        .child_elements(head)
        .filter(|&n| dom.is_html(n, &local_name!("meta")) && name(n));
    let last = all.last()?;
    let t = dom.attr(last, &local_name!("content"))?;
    Some(t.to_str().to_string())
}
/// The width a page asks for on a screen so wide.
fn asked(text: &str, screen: f64) -> Option<f64> {
    let (mut width, mut scale) = (None, None);
    for part in text.split([',', ';']) {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().to_ascii_lowercase();
        let end = value
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(value.len());
        let number = value[..end].parse::<f64>().ok();
        match name.trim().to_ascii_lowercase().as_str() {
            "width" if value == "device-width" => width = Some(screen),
            "width" => width = number.map(|n| n.clamp(1.0, 10_000.0)).or(width),
            "initial-scale" => scale = number.filter(|s| (0.1..=10.0).contains(s)).or(scale),
            _ => {}
        }
    }
    match (width, scale) {
        // At its first scale the page still fills the screen.
        (Some(w), Some(s)) => Some(w.max(screen / s)),
        (Some(w), None) => Some(w),
        (None, Some(s)) => Some(screen / s),
        (None, None) => None,
    }
}
/// Gives the window the width the page asks for, before it is laid out.
pub fn settle(vm: &mut Vm) {
    let p = page(vm);
    if !p.options.small_screen {
        return;
    }
    let (w, h) = (p.options.width, p.options.height);
    let v = p.part::<Viewport>();
    if v.screen == [0, 0] {
        v.screen = [w, h];
    }
    let (screen, wide) = (v.screen, v.wide);
    let across = f64::from(screen[0]);
    let asked = written(p).and_then(|t| asked(&t, across));
    let width = match asked {
        Some(w) if w <= across => w,
        _ => wide.unwrap_or(across).max(across),
    };
    let height = f64::from(screen[1]) * width / across.max(1.0);
    let new = (width.round() as u32, height.round() as u32);
    if new != (p.options.width, p.options.height) {
        (p.options.width, p.options.height) = new;
        p.tasks.draw();
    }
}
/// Once a page is laid out: whether it has to be done again, because it is
/// wider than the screen and does not say that it is made for small ones. If
/// most of it fits, the parts that do not are made smaller. Otherwise it gets a
/// wider window. `done` is how often that was asked for this change.
pub fn needs_more(p: &mut Page, done: u32) -> bool {
    if !p.options.small_screen {
        return false;
    }
    let doc = p.main_doc();
    let v = p.part::<Viewport>();
    let across = f64::from(v.screen[0]);
    if v.wide.is_some() {
        return false;
    }
    let Some([w, _]) = p.part::<Boxes>().whole(doc) else {
        return false;
    };
    let w = f64::from(w);
    let asked = written(p).and_then(|t| asked(&t, across));
    // One made for small screens knows what it does at its side.
    if w <= across * NEARLY || asked.is_some_and(|a| a <= across) {
        return false;
    }
    match too_wide(p, doc, across).filter(|all| done < TRIES || all.is_empty()) {
        Some(all) if all.is_empty() => return false,
        Some(all) => {
            let changed = all.keys().copied().collect();
            p.part::<Viewport>().fitted.extend(all);
            look_again(p, changed);
        }
        None => {
            let far = w > across * FAR;
            let desk = asked.unwrap_or(DESK).max(across);
            let v = p.part::<Viewport>();
            v.wide = Some(if far { desk } else { w });
            let was = std::mem::take(&mut v.fitted);
            look_again(p, was.into_keys().collect());
        }
    }
    boxes::is_on(p)
}

/// A box that goes beyond the right edge of the screen, though none around it
/// does.
struct Out {
    id: Id,
    /// The boxes around it, the outermost first.
    around: Vec<Id>,
    /// From where to where it goes down the page.
    down: [f32; 2],
    is_picture: bool,
}

/// The parts of a page that do not fit on the screen, and how large they are to
/// be shown. `None` if most of the page is like that, or if it cannot be told
/// what would have to be smaller. Empty if they are as small as can be.
fn too_wide(p: &mut Page, doc: NodeId, across: f64) -> Option<HashMap<NodeId, f64>> {
    let b = p.part_ref::<Boxes>()?;
    let d = b.shown(doc)?;
    // Neither the window, which a short page does not fill, nor the outermost
    // box, which often is as high as the window while the page goes on below.
    let high = b.filled(doc)?[1];
    let all = beyond(d, (across * NEARLY) as f32);
    // A picture says the same when it is smaller. Text does not say it as well,
    // so there must be little of it.
    let mut text: Vec<[f32; 2]> = all
        .iter()
        .filter(|o| !o.is_picture)
        .map(|o| o.down)
        .collect();
    text.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (mut sum, mut end) = (0.0, f32::MIN);
    for [from, to] in text {
        sum += (to - from.max(end)).max(0.0);
        end = end.max(to);
    }
    if all.is_empty() || sum * 2.0 > high {
        return None;
    }
    let was = &p.part_ref::<Viewport>()?.fitted;
    let mut out = HashMap::new();
    for o in all {
        let (n, by) = smaller(d, &o, across)?;
        let now = was.get(&n).copied().unwrap_or(1.0);
        if now <= LEAST {
            continue;
        }
        let new = (now * by).max(LEAST);
        let least: &mut f64 = out.entry(n).or_insert(new);
        *least = least.min(new);
    }
    // What is in one of them gets smaller with it.
    let dom = &p.dom;
    let is_in = |n: NodeId| std::iter::successors(dom.parent(n), |&n| dom.parent(n));
    let all: HashSet<NodeId> = out.keys().copied().collect();
    out.retain(|&n, _| !is_in(n).any(|up| all.contains(&up)));
    Some(out)
}

/// Where a box ends at the right, and from where to where it goes down.
fn extent(d: &Doc, id: Id) -> (f32, [f32; 2]) {
    let place = d.flow.place(id);
    let [x, y] = d.flow.origin(id);
    if !d.flow.is_in_lines(id) {
        return (x + place.size[0], [y, y + place.size[1]]);
    }
    // Its pieces are told from the corner of what holds it.
    let [x, y] = match place.holder {
        kobo_flow::PAGE => [0.0; 2],
        h => d.flow.origin(h),
    };
    let mut out = (f32::MIN, [f32::MAX, f32::MIN]);
    for f in &place.fragments {
        out.0 = out.0.max(x + f.at[0] + f.size[0]);
        out.1[0] = out.1[0].min(y + f.at[1]);
        out.1[1] = out.1[1].max(y + f.at[1] + f.size[1]);
    }
    out
}

/// The outermost boxes that go beyond this place, but for those that are cut
/// off or can be scrolled in a box around them.
fn beyond(d: &Doc, edge: f32) -> Vec<Out> {
    let mut out = Vec::new();
    let mut around: Vec<Id> = Vec::new();
    // How deep each is.
    let mut work: Vec<(Id, usize)> = d.flow.root().map(|r| (r, 0)).into_iter().collect();
    while let Some((id, deep)) = work.pop() {
        around.truncate(deep);
        let look = d.flow.look(id);
        if look.position == Position::Fixed {
            continue;
        }
        let (right, down) = extent(d, id);
        if right > edge && down[1] > down[0] {
            out.push(Out {
                id,
                around: around.clone(),
                down,
                is_picture: matches!(d.flow.kind(id), Kind::Replaced(n) if !n.is_field),
            });
            continue;
        }
        if look.overflow[0] != Overflow::Visible {
            continue;
        }
        around.push(id);
        let shown = d
            .flow
            .shown_kids(id)
            .iter()
            .filter(|k| !d.flow.is_hidden(**k));
        work.extend(shown.map(|&k| (k, deep + 1)));
    }
    out
}

/// Which element is to be shown smaller so that a box fits, and by how much.
fn smaller(d: &Doc, out: &Out, across: f64) -> Option<(NodeId, f64)> {
    // From the box itself outwards, as far as `body`: to make that smaller is to
    // make all of the page smaller.
    let inwards = out.around.get(2..)?;
    let (right, _) = extent(d, out.id);
    let mut all = inwards.iter().rev().copied();
    let mut next = Some(out.id);
    while let Some(id) = next {
        next = all.next();
        let place = d.flow.place(id);
        let Some(n) = d.owner(id).filter(|_| !d.flow.is_in_lines(id)) else {
            continue;
        };
        if d.flow.look(id).position.is_out() {
            return None;
        }
        let x = d.flow.origin(id)[0];
        // It may be as wide as there is room in the box around it.
        let room = match next.map(|up| (d.flow.origin(up)[0], d.flow.place(up))) {
            Some((left, up)) if !d.flow.is_in_lines(next?) => {
                left + up.size[0] - up.padding[1] - up.border[1]
            }
            _ => across as f32,
        };
        let room = f64::from(room.min(across as f32) - x);
        // A box that stands beside others is too far to the right, and only
        // all of them together can be smaller.
        let own = f64::from(if id == out.id {
            place.size[0]
        } else {
            right - x
        });
        if own > room && room > 0.0 {
            return Some((n, room / own));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::asked;
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    /// A page on a small screen: how wide its window is, and all of it.
    fn shown(html: &str) -> (LivePage, [f32; 2]) {
        let options = Options {
            width: 536,
            height: 700,
            small_screen: true,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(&format!(
            "<!DOCTYPE html><style>body {{ margin: 0 }}</style>{html}"
        ));
        p.end();
        let size = p.scene().expect("it can be drawn").size;
        (p, size)
    }
    /// How wide an element is on the screen.
    fn width(p: &mut LivePage, id: &str) -> f64 {
        number(
            p,
            &format!("document.getElementById('{id}').getBoundingClientRect().width"),
        )
    }
    const WORDS: &str = "<p style='margin:0;height:300px'>Words</p>";
    fn number(p: &mut LivePage, code: &str) -> f64 {
        p.eval(code).unwrap().parse().unwrap()
    }

    #[test]
    fn a_page_gets_the_width_it_asks_for() {
        let on = |t| asked(t, 536.0);
        assert_eq!(on("width=device-width, initial-scale=1"), Some(536.0));
        assert_eq!(on("width=1024"), Some(1024.0));
        assert_eq!(on("width=320, initial-scale=1.0"), Some(536.0));
        assert_eq!(on("initial-scale=0.5"), Some(1072.0));
        assert_eq!(on("user-scalable=no"), None);
    }

    #[test]
    fn one_thing_that_is_too_wide_is_shown_smaller_and_the_page_is_not() {
        let words = WORDS.repeat(20);
        let table = format!("<table id=x><tr>{}</table>", "<td>Wordwordword".repeat(9));
        for wide in [
            "<div id=x style='width:900px;height:400px'>Map</div>",
            "<img id=x width=900 height=400>",
            "<p><img id=x width=900 height=400>",
            "<div style='padding:20px'><img id=x width=900 height=400></div>",
            &table,
            "<pre id=x>A line of a program that goes on and on without any end to it, as they do</pre>",
            "<div id=x style='display:flex'><b style='flex:none;width:400px'>a</b>
             <b style='flex:none;width:400px'>b</b></div>",
        ] {
            let (mut p, [w, _]) = shown(&format!("{words}{wide}{words}"));
            assert!(w <= 547.0, "{w} for {wide}");
            assert_eq!(p.zoom(), 1.0, "{wide}");
            assert_eq!(number(&mut p, "innerWidth"), 536.0, "{wide}");
            let x = width(&mut p, "x");
            assert!((400.0..=547.0).contains(&x), "{x} for {wide}");
            assert_eq!(number(&mut p, "document.querySelector('p').offsetHeight"), 300.0);
        }
    }
    #[test]
    fn a_page_is_as_long_as_what_is_in_it_and_not_as_its_outermost_box() {
        let words = WORDS.repeat(20);
        let one = "<style>html, body { height: 100% }</style>";
        let map = "<div id=x style='width:900px;height:400px'>Map</div>";
        let (mut p, _) = shown(&format!("{one}{words}{map}{words}"));
        assert_eq!(p.zoom(), 1.0);
        assert!(width(&mut p, "x") <= 547.0);
    }
    #[test]
    fn a_page_that_is_wide_in_most_of_its_length_gets_a_wide_window() {
        let words = WORDS.repeat(20);
        let (mut p, _) = shown(&format!("<div style='width:960px'>{words}</div>"));
        assert_eq!(number(&mut p, "innerWidth"), 980.0);
        // Also if there is little of it.
        let (mut p, _) = shown("<div style='width:960px'>Words</div>");
        assert_eq!(number(&mut p, "innerWidth"), 980.0);
        // As does one of many parts.
        let part = format!("<div style='width:960px'>{WORDS}</div>").repeat(9);
        let (mut p, _) = shown(&part);
        assert_eq!(number(&mut p, "innerWidth"), 980.0);
    }
    #[test]
    fn a_picture_is_shown_smaller_even_where_it_is_most_of_the_page() {
        let (mut p, _) = shown("<p>Words</p><img id=x width=1000 height=900>");
        assert_eq!(p.zoom(), 1.0);
        let x = width(&mut p, "x");
        assert!((530.0..=537.0).contains(&x), "{x}");
    }
    #[test]
    fn nothing_gets_too_small_to_be_read() {
        let words = WORDS.repeat(20);
        let (mut p, _) = shown(&format!(
            "{words}<div id=x style='width:9000px'>Words</div>"
        ));
        assert_eq!(p.zoom(), 1.0);
        assert_eq!(width(&mut p, "x"), 2250.0);
    }
    #[test]
    fn what_is_beside_the_screen_makes_the_page_wide_as_it_cannot_be_made_to_fit() {
        let words = WORDS.repeat(20);
        let beside = "<div style='position:absolute;left:700px;top:0;width:200px;height:300px'>x";
        let (mut p, _) = shown(&format!("{words}{beside}"));
        assert_eq!(number(&mut p, "innerWidth"), 980.0);
    }
    #[test]
    fn what_is_in_a_part_that_gets_smaller_does_not_get_smaller_twice() {
        let words = WORDS.repeat(20);
        let word = "Wordwordword".repeat(9);
        let list = format!("<ul id=x style='margin:0;padding:0'>{word}<li id=y>{word}</ul>");
        let (mut p, _) = shown(&format!("{words}{list}{words}"));
        let [x, y] = ["x", "y"].map(|id| {
            let doc = p.page().main_doc();
            let n = p.page().dom.by_id(doc, &id.into()).expect("it is there");
            crate::css::cascade::zoom(&mut p.vm, (n, 0))
        });
        assert!((0.3..0.9).contains(&x), "{x}");
        assert_eq!(x, y);
    }
    #[test]
    fn a_table_that_grows_wider_again_and_again_is_still_made_to_fit() {
        let words = WORDS.repeat(20);
        let (mut p, _) = shown(&format!("{words}<table><tr id=x></table>"));
        for _ in 0..12 {
            p.eval("x.insertCell().textContent = 'Wordwordword'")
                .unwrap();
            assert!(p.scene().expect("it can be drawn").size[0] <= 547.0);
        }
        assert_eq!(p.zoom(), 1.0);
        assert!(width(&mut p, "x") > 500.0);
    }
    #[test]
    fn a_part_that_a_script_makes_too_wide_is_made_to_fit_and_shown_as_it_is_when_the_screen_turns()
    {
        let words = WORDS.repeat(20);
        let (mut p, _) = shown(&format!("{words}<div id=x style='width:300px'>x</div>"));
        assert_eq!(width(&mut p, "x"), 300.0);
        p.eval("x.style.width = '700px'").unwrap();
        _ = p.scene();
        let x = width(&mut p, "x");
        assert!((520.0..=537.0).contains(&x), "{x}");
        p.resize(800, 500, 1.0);
        _ = p.scene();
        assert_eq!(width(&mut p, "x"), 700.0);
    }
}
