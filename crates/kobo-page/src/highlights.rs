//! `CSS.highlights`: ranges of the page that a script gives a name, and that
//! style sheets give a look with `::highlight(name)`.
//!
//! A search in a page or an editor marks words this way without putting
//! elements around them, so nothing is laid out anew: the marked letters are
//! only painted in other colours. The sets are the ones scripts have, in
//! objects of their own, and what is painted is read from them each time the
//! page is put together. [`crate::scene`] does the painting.

use crate::conv;
use crate::idl::{construct, illegal_this, op, ro, rw, single, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::range::any_ends;
use crate::value_range;
use kobo_dom::range::Point;
use kobo_dom::{token, Dom, NodeId};
use kobo_js::atom::sym;
use kobo_js::builtins::collections as sets;
use kobo_js::data::{HostData, IterKind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

const TYPES: [&str; 3] = ["highlight", "spelling-error", "grammar-error"];

struct Highlight {
    /// A `Set` that no script sees.
    ranges: Obj,
    priority: i32,
    /// Its place in [`TYPES`].
    kind: usize,
}
impl HostData for Highlight {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.ranges);
    }
}
/// `CSS.highlights` of a window, once somebody has asked for it.
#[derive(Default)]
struct Registry {
    object: Option<Obj>,
    /// A `Map` that no script sees, from names to highlights.
    all: Option<Obj>,
}
impl Part for Registry {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for o in self.object.iter().chain(&self.all) {
            m.object(*o);
        }
    }
}
/// Whether any window has ever put a highlight on a page. Most never do, and
/// then nobody looks any further.
#[derive(Default)]
struct Used(bool);
impl Part for Used {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub static HIGHLIGHT: Interface = Interface {
    name: "Highlight",
    make: Some((0, make)),
    attrs: &[
        ro("size", |vm, c| {
            let o = this(vm, c)?.ranges;
            Ok(Value::from_usize(sets::map_size(vm, o)))
        }),
        rw(
            "priority",
            |vm, c| Ok(Value::int(this(vm, c)?.priority)),
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                let n = conv::long(vm, v)?;
                this(vm, c)?.priority = n;
                changed(vm)
            },
        ),
        rw(
            "type",
            |vm, c| {
                let kind = this(vm, c)?.kind;
                Ok(vm.new_str(TYPES[kind]))
            },
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                let t = conv::text(vm, v)?.to_str();
                if let Some(kind) = TYPES.iter().position(|x| *x == t) {
                    this(vm, c)?.kind = kind;
                }
                Ok(Value::UNDEFINED)
            },
        ),
    ],
    methods: &[
        op("add", 1, |vm, c| {
            let o = this(vm, c)?.ranges;
            let v = range_arg(vm, c, 0)?;
            sets::map_set(vm, o, v, Value::UNDEFINED)?;
            changed(vm)?;
            Ok(c.this)
        }),
        op("delete", 1, |vm, c| {
            let o = this(vm, c)?.ranges;
            let v = range_arg(vm, c, 0)?;
            let was = sets::map_delete(vm, o, v);
            changed(vm)?;
            Ok(Value::bool(was))
        }),
        op("clear", 0, |vm, c| {
            let o = this(vm, c)?.ranges;
            sets::map_clear(vm, o);
            changed(vm)
        }),
        op("has", 1, |vm, c| {
            let o = this(vm, c)?.ranges;
            let v = range_arg(vm, c, 0)?;
            Ok(Value::bool(sets::map_has(vm, o, v)))
        }),
        op("forEach", 1, |vm, c| {
            let o = this(vm, c)?.ranges;
            for_each(vm, c, o, true)
        }),
        op("entries", 0, |vm, c| {
            let o = this(vm, c)?.ranges;
            Ok(sets::new_iterator(vm, o, IterKind::SetEntries))
        }),
        op("keys", 0, values),
        op("values", 0, values),
    ],
    later: Some(|vm, _, proto| walked_by(vm, proto, "values")),
    ..INTERFACE
};
static REGISTRY: Interface = Interface {
    name: "HighlightRegistry",
    attrs: &[ro("size", |vm, c| {
        let o = registered(vm, c)?;
        Ok(Value::from_usize(sets::map_size(vm, o)))
    })],
    methods: &[
        op("get", 1, |vm, c| {
            let o = registered(vm, c)?;
            let k = name_arg(vm, c)?;
            Ok(sets::map_get(vm, o, k).unwrap_or_default())
        }),
        op("set", 2, |vm, c| {
            let o = registered(vm, c)?;
            let k = name_arg(vm, c)?;
            let v = c.arg(vm, 1);
            if vm.host_data::<Highlight>(v).is_none() {
                return Err(vm.type_error("The value is not of type 'Highlight'."));
            }
            sets::map_set(vm, o, k, v)?;
            page(vm).part::<Used>().0 = true;
            changed(vm)?;
            Ok(c.this)
        }),
        op("delete", 1, |vm, c| {
            let o = registered(vm, c)?;
            let k = name_arg(vm, c)?;
            let was = sets::map_delete(vm, o, k);
            changed(vm)?;
            Ok(Value::bool(was))
        }),
        op("clear", 0, |vm, c| {
            let o = registered(vm, c)?;
            sets::map_clear(vm, o);
            changed(vm)
        }),
        op("has", 1, |vm, c| {
            let o = registered(vm, c)?;
            let k = name_arg(vm, c)?;
            Ok(Value::bool(sets::map_has(vm, o, k)))
        }),
        op("forEach", 1, |vm, c| {
            let o = registered(vm, c)?;
            for_each(vm, c, o, false)
        }),
        op("entries", 0, |vm, c| {
            let o = registered(vm, c)?;
            Ok(sets::new_iterator(vm, o, IterKind::MapEntries))
        }),
        op("keys", 0, |vm, c| {
            let o = registered(vm, c)?;
            Ok(sets::new_iterator(vm, o, IterKind::MapKeys))
        }),
        op("values", 0, |vm, c| {
            let o = registered(vm, c)?;
            Ok(sets::new_iterator(vm, o, IterKind::MapValues))
        }),
        op("highlightsFromPoint", 2, from_point),
    ],
    later: Some(|vm, _, proto| walked_by(vm, proto, "entries")),
    ..INTERFACE
};
/// A loop over the object calls the very function with this name.
pub fn walked_by(vm: &mut Vm, proto: Obj, name: &str) {
    let key = vm.intern(name);
    if let Ok(f) = vm.get(proto, key) {
        vm.put_new(proto, sym::ITERATOR, f, attr::HIDDEN);
    }
}
fn values(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this(vm, c)?.ranges;
    Ok(sets::new_iterator(vm, o, IterKind::SetValues))
}

pub fn install(vm: &mut Vm, css: Obj) {
    crate::idl::install(vm, &HIGHLIGHT);
    crate::idl::install(vm, &REGISTRY);
    let get = ro("highlights", |vm, _| {
        if let Some(o) = page(vm).part::<Registry>().object {
            return Ok(o.into());
        }
        let object = single(vm, &REGISTRY);
        let all = sets::new_map(vm);
        *page(vm).part::<Registry>() = Registry {
            object: Some(object),
            all: Some(all),
        };
        Ok(object.into())
    });
    crate::idl::members(vm, css, &[get], &[]);
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ranges = sets::new_set(vm);
    vm.root(ranges.into());
    for i in 0..c.argc {
        let v = range_arg(vm, c, i)?;
        sets::map_set(vm, ranges, v, Value::UNDEFINED)?;
    }
    let data = Highlight {
        ranges,
        priority: 0,
        kind: 0,
    };
    construct(vm, c, &HIGHLIGHT, data)
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Highlight> {
    if vm.host_data::<Highlight>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(c.this).expect("just looked"))
}
/// The map behind `this`, which may be the registry of another window.
fn registered(vm: &mut Vm, c: &Call) -> Res<Obj> {
    crate::idl::this_single(vm, c, &REGISTRY)?;
    let home = c.this.as_object().map(|o| vm.realm_of(o));
    let all = match home {
        Some(r) => vm.in_realm(r, |vm| page(vm).part::<Registry>().all),
        None => None,
    };
    all.map_or_else(|| illegal_this(vm), Ok)
}
fn range_arg(vm: &mut Vm, c: &Call, i: usize) -> Res<Value> {
    let v = c.arg(vm, i);
    match any_ends(vm, v).is_some() || value_range::offsets(vm, v).is_some() {
        true => Ok(v),
        false => Err(vm.type_error("The value is not of type 'AbstractRange'.")),
    }
}
fn name_arg(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let v = conv::value(vm, &t);
    Ok(vm.root(v))
}
pub fn for_each(vm: &mut Vm, c: &Call, of: Obj, is_set: bool) -> Res<Value> {
    let (f, this) = (c.arg(vm, 0), c.arg(vm, 1));
    let f = conv::callback(vm, f)?;
    let mut at = sets::Cursor::default();
    let mark = vm.mark();
    while let Some((k, v)) = sets::map_step(vm, of, &mut at) {
        vm.call(f, this, &[if is_set { k } else { v }, k, c.this])?;
        vm.release(mark);
    }
    Ok(Value::UNDEFINED)
}
/// The page is to be painted anew. What is laid out stays as it is.
fn changed(vm: &mut Vm) -> Res<Value> {
    range_moved(vm);
    Ok(Value::UNDEFINED)
}
/// A range begins or ends elsewhere, and it may be in a highlight.
pub fn range_moved(vm: &mut Vm) {
    let p = page(vm);
    if is_used(p) {
        p.dom.is_to_be_shown_anew();
    }
}
fn is_used(p: &Page) -> bool {
    p.part_ref::<Used>().is_some_and(|u| u.0)
}

// ---- What there is on the page ----

/// The highlights of the window that runs, the topmost last, with their names.
fn in_order(vm: &mut Vm) -> Vec<(Value, Value)> {
    let Some(all) = page(vm).part_ref::<Registry>().and_then(|r| r.all) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = sets::Cursor::default();
    while let Some(pair) = sets::map_step(vm, all, &mut at) {
        out.push(pair);
    }
    let priority = |v: &Value| vm.host_data::<Highlight>(*v).map_or(0, |h| h.priority);
    out.sort_by_cached_key(|(_, v)| priority(v));
    out
}
/// What a range goes over.
#[derive(Clone, Copy)]
enum Over {
    Nodes(Point, Point),
    /// So much of what is typed in a field.
    Typed(NodeId, u32, u32),
}
/// The ranges of a highlight, as they are now, that begin in a document: a
/// static one may have been left behind by a change.
fn ranges(vm: &mut Vm, highlight: Value, doc: NodeId) -> Vec<(Value, Over)> {
    let Some(set) = vm.host_data::<Highlight>(highlight).map(|h| h.ranges) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = sets::Cursor::default();
    while let Some((v, _)) = sets::map_step(vm, set, &mut at) {
        let Some((start, end)) = any_ends(vm, v) else {
            if let Some((n, from, to)) = value_range::stretch(vm, v) {
                let node = page(vm).dom.node(n);
                if from < to && node.connected && node.doc == doc {
                    out.push((v, Over::Typed(n, from, to)));
                }
            }
            continue;
        };
        let dom = &page(vm).dom;
        let node = dom.node(start.0);
        if start == end || !node.connected || node.doc != doc {
            continue;
        }
        if crate::range::ends_of(vm, v).is_none() && !is_valid(&page(vm).dom, start, end) {
            continue;
        }
        out.push((v, Over::Nodes(start, end)));
    }
    out
}
fn is_valid(dom: &Dom, start: Point, end: Point) -> bool {
    start.1 <= dom.length(start.0)
        && end.1 <= dom.length(end.0)
        && dom.root(start.0) == dom.root(end.0)
        && dom.order_points(start, end).is_lt()
}

/// `CSS.highlights.highlightsFromPoint(x, y)`
fn from_point(vm: &mut Vm, c: &Call) -> Res<Value> {
    registered(vm, c)?;
    let (x, y) = (c.arg(vm, 0), c.arg(vm, 1));
    let x = conv::double(vm, x)?;
    let y = conv::double(vm, y)?;
    let options = c.arg(vm, 2);
    let mut open = vec![page(vm).doc()];
    if let Some(all) = conv::member(vm, options, "shadowRoots")? {
        for v in conv::sequence(vm, all)? {
            let n = conv::node(vm, v)?;
            if page(vm).dom.shadow(n).is_none() {
                return Err(vm.type_error("The value is not of type 'ShadowRoot'."));
            }
            open.push(n);
        }
    }
    crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
    crate::layout::refresh_for_script(vm);
    let doc = page(vm).doc();
    let mut found = Vec::new();
    if crate::geometry::is_in_view(page(vm), doc, (x, y)) {
        for (_, h) in in_order(vm).into_iter().rev() {
            let mut hit = Vec::new();
            for (v, over) in ranges(vm, h, doc) {
                let dom = &page(vm).dom;
                let (Over::Nodes((n, _), _) | Over::Typed(n, ..)) = over;
                if !open.contains(&dom.root(n)) {
                    continue;
                }
                let holds = |r: &crate::rect::Rect| {
                    (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
                };
                let all = match over {
                    Over::Nodes(start, end) => crate::geometry::range_rects(vm, (start, end), true),
                    // Of a long text only what the field shows can be touched.
                    Over::Typed(n, ..) => match crate::geometry::box_of(vm, n) {
                        Some(b) if holds(&b) => value_range::rects_of(vm, v),
                        _ => Vec::new(),
                    },
                };
                if all.iter().any(holds) {
                    hit.push(v);
                }
            }
            if !hit.is_empty() {
                found.push((h, hit));
            }
        }
    }
    let mut out = Vec::new();
    for (h, hit) in found {
        let proto = vm.intr.object_proto;
        let one = vm.new_with(proto, kobo_js::data::Kind::PLAIN);
        vm.root(one.into());
        let hit = vm.new_array(hit);
        vm.root(hit.into());
        vm.def_value(one, "highlight", h, attr::ALL);
        vm.def_value(one, "ranges", hit.into(), attr::ALL);
        out.push(one.into());
    }
    Ok(vm.new_array(out).into())
}

// ---- For whoever paints ----

/// A stretch of a text that the same highlights are on.
pub struct Stretch {
    /// In bytes of the text.
    pub from: u32,
    pub to: u32,
    /// The places of the highlights in [`Marked::names`], the topmost last.
    pub on: Rc<[u16]>,
}
/// The marked texts of a document.
pub struct Marked {
    /// The names as a selector has them, the topmost last.
    pub names: Vec<Rc<str>>,
    /// By the text, or by the field for what is typed in one.
    pub texts: HashMap<NodeId, Vec<Stretch>>,
}
/// So many highlights are painted at most, and so many pieces of text looked
/// at for them. A page may put the whole of itself into each of thousands.
const MOST: (usize, usize) = (256, 400_000);

/// What is marked in a document. `None` for nearly all pages, at once.
pub fn marked(vm: &mut Vm, doc: NodeId) -> Option<Marked> {
    if !is_used(page(vm)) {
        return None;
    }
    let home = page(vm).realm_of_node(doc);
    vm.in_realm(home, |vm| marked_here(vm, doc))
}
fn marked_here(vm: &mut Vm, doc: NodeId) -> Option<Marked> {
    let mark = vm.mark();
    let mut all = in_order(vm);
    all.drain(..all.len().saturating_sub(MOST.0));
    let mut left = MOST.1;
    let mut names = Vec::new();
    // Where each begins and ends in units of 16 bits, as scripts count.
    let mut parts: HashMap<NodeId, Vec<(u32, u32, u16)>> = HashMap::new();
    for (i, (name, h)) in all.into_iter().enumerate() {
        let name = conv::text(vm, name).map(|t| t.to_str().to_string());
        names.push(token::ident(&name.unwrap_or_default()).into());
        for (_, over) in ranges(vm, h, doc) {
            let (start, end) = match over {
                Over::Nodes(start, end) => (start, end),
                Over::Typed(n, from, to) => {
                    left = left.saturating_sub(1);
                    if left > 0 {
                        parts.entry(n).or_default().push((from, to, i as u16));
                    }
                    continue;
                }
            };
            let dom = &page(vm).dom;
            let (mut at, behind) = crate::geometry::ends_of_walk(dom, start, end);
            let root = dom.root(start.0);
            while let Some(n) = at.filter(|&n| Some(n) != behind && left > 0) {
                left -= 1;
                if dom.is_text(n) {
                    let from = if n == start.0 { start.1 } else { 0 };
                    let to = if n == end.0 { end.1 } else { dom.length(n) };
                    if from < to {
                        parts.entry(n).or_default().push((from, to, i as u16));
                    }
                }
                at = dom.following(n, root);
            }
        }
    }
    vm.release(mark);
    let p = page(vm);
    let texts = parts.into_iter().filter_map(|(n, parts)| {
        let text = match p.dom.is_element(n) {
            true => crate::forms::value_of(p, n).to_str(),
            false => p.dom.char_data(n)?.to_str(),
        };
        Some((n, stretches(&text, parts, &mut left)))
    });
    let texts: HashMap<_, _> = texts.collect();
    (!texts.is_empty()).then_some(Marked { names, texts })
}
/// Cuts what may lie over each other into what lies side by side.
fn stretches(text: &str, parts: Vec<(u32, u32, u16)>, left: &mut usize) -> Vec<Stretch> {
    // Each end takes away what its start has put there, and comes before others
    // start in the same place.
    let mut edges: Vec<(u32, bool, u16)> = parts
        .iter()
        .flat_map(|&(from, to, i)| [(from, true, i), (to, false, i)])
        .collect();
    edges.sort_unstable();
    let mut on: Vec<(u16, u32)> = Vec::new();
    let mut out: Vec<Stretch> = Vec::new();
    let mut place = Units::new(text);
    let mut before = 0;
    for (at, starts, i) in edges {
        let at = place.byte(at);
        if at > before && !on.is_empty() {
            *left = left.saturating_sub(on.len());
            if *left == 0 {
                return out;
            }
            let now = || on.iter().map(|x| x.0);
            match out.last_mut().filter(|s| s.to == before) {
                Some(s) if s.on.iter().copied().eq(now()) => s.to = at,
                _ => out.push(Stretch {
                    from: before,
                    to: at,
                    on: now().collect(),
                }),
            }
        }
        before = at;
        match (on.binary_search_by_key(&i, |x| x.0), starts) {
            (Ok(k), true) => on[k].1 += 1,
            (Err(k), true) => on.insert(k, (i, 1)),
            (Ok(k), false) if on[k].1 > 1 => on[k].1 -= 1,
            (Ok(k), false) => _ = on.remove(k),
            (Err(_), false) => {}
        }
    }
    out
}
/// Finds the bytes of a text by units of 16 bits, ever further on.
struct Units<'a> {
    text: &'a str,
    is_plain: bool,
    byte: usize,
    unit: u32,
}
impl Units<'_> {
    fn new(text: &str) -> Units<'_> {
        Units {
            text,
            is_plain: text.is_ascii(),
            byte: 0,
            unit: 0,
        }
    }
    fn byte(&mut self, unit: u32) -> u32 {
        if self.is_plain {
            return unit.min(self.text.len() as u32);
        }
        for c in self.text[self.byte..].chars() {
            if self.unit >= unit {
                break;
            }
            self.unit += c.len_utf16() as u32;
            self.byte += c.len_utf8();
        }
        self.byte as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};
    use kobo_paint::scene::{Brush, Color, Item, Scene};

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 536,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        p.end();
        p
    }
    const MARK: &str = "<script>
        function mark(name, id, from, to, priority) {
            const r = new Range(), t = document.getElementById(id).firstChild;
            r.setStart(t, from); r.setEnd(t, to);
            const h = new Highlight(r);
            h.priority = priority || 0;
            CSS.highlights.set(name, h);
            return r;
        }</script>";
    /// Every letter that is painted: how far along the line, and its color.
    fn painted(s: &Scene) -> Vec<(f32, Color)> {
        let mut out = Vec::new();
        let mut add = |l: &kobo_paint::scene::Letters| {
            out.extend(l.glyphs.iter().map(|g| (l.at[0] + g.at[0], l.color)));
        };
        for i in &s.items {
            match i {
                Item::Text(r) => add(&r.letters()),
                Item::Lines(all) => all.each(|_| true, &mut add),
                _ => {}
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }
    fn count(s: &Scene, with: Color) -> usize {
        painted(s).iter().filter(|x| x.1 == with).count()
    }
    fn fills(s: &Scene, with: Color) -> Vec<[f32; 2]> {
        let own = s.items.iter().filter_map(|i| match i {
            Item::Fill {
                shape,
                brush: Brush::Solid(c),
            } if *c == with => Some([shape.rect.at[0], shape.rect.size[0]]),
            _ => None,
        });
        own.collect()
    }
    const BLACK: Color = Color([0, 0, 0, 255]);
    const RED: Color = Color([255, 0, 0, 255]);
    const LIME: Color = Color([0, 255, 0, 255]);
    const BLUE: Color = Color([0, 0, 255, 255]);

    #[test]
    fn marked_letters_are_painted_once_and_nothing_moves() {
        let page = |script: &str| {
            let mut p = page_of(&format!(
                "<!DOCTYPE html>{MARK}<style>::highlight(found){{color:red;background:lime}}</style>
                <p id=t>One two three</p><script>{script}</script>"
            ));
            p.scene().expect("a page")
        };
        let (plain, lit) = (page(""), page("mark('found', 't', 4, 7)"));
        let places = |s: &Scene| -> Vec<f32> { painted(s).iter().map(|x| x.0).collect() };
        assert_eq!(places(&lit), places(&plain));
        assert_eq!(count(&lit, RED), 3);
        assert_eq!(count(&lit, BLACK), count(&plain, BLACK) - 3);
        assert_eq!(fills(&lit, LIME).len(), 1);
    }
    #[test]
    fn the_topmost_highlight_gives_the_color_and_all_give_their_grounds() {
        let mut p = page_of(&format!(
            "<!DOCTYPE html>{MARK}<style>
            ::highlight(low){{color:red;background:lime}}
            ::highlight(high){{color:blue}}</style>
            <p id=t>abcdefgh</p>
            <script>mark('high', 't', 2, 6, 1); mark('low', 't', 0, 4)</script>"
        ));
        let s = p.scene().expect("a page");
        assert_eq!([RED, BLUE, BLACK].map(|c| count(&s, c)), [2, 4, 2]);
        assert_eq!(fills(&s, LIME).len(), 2);
    }
    #[test]
    fn letters_nobody_sees_and_those_down_the_page_are_marked_as_well() {
        for style in [
            "color:transparent",
            "writing-mode:vertical-rl",
            "writing-mode:sideways-lr",
            "writing-mode:vertical-rl;text-orientation:upright",
            "direction:rtl;unicode-bidi:bidi-override",
        ] {
            let mut p = page_of(&format!(
                "<!DOCTYPE html>{MARK}<style>::highlight(x){{color:red;background:lime}}</style>
                <p id=t style='{style}'>abcdefgh</p><script>mark('x', 't', 2, 5)</script>"
            ));
            let s = p.scene().expect("a page");
            assert_eq!(count(&s, RED), 3, "{style}");
            assert_eq!(fills(&s, LIME).len(), 1, "{style}");
        }
    }
    #[test]
    fn an_element_takes_over_the_look_of_a_highlight_from_the_one_around_it() {
        let mut p = page_of(&format!(
            "<!DOCTYPE html>{MARK}<style>div::highlight(x){{color:red;background:lime}}
            p::highlight(x){{color:blue}}</style><div><p id=t>abcdefgh</p></div>
            <script>mark('x', 't', 2, 5)</script>"
        ));
        let s = p.scene().expect("a page");
        assert_eq!([RED, BLUE].map(|c| count(&s, c)), [0, 3]);
        assert_eq!(fills(&s, LIME).len(), 1);
    }
    #[test]
    fn a_change_of_a_highlight_shows_without_a_new_layout() {
        let mut p = page_of(&format!(
            "<!DOCTYPE html>{MARK}<style>::highlight(x){{background:lime}}</style>
            <p id=t>abcdefgh</p><script>var r = mark('x', 't', 0, 2)</script>"
        ));
        let before = fills(&p.scene().expect("a page"), LIME);
        let version = p.page().dom.version;
        p.eval("r.setEnd(r.endContainer, 6)").expect("runs");
        assert_ne!(p.page().dom.version, version);
        let after = fills(&p.scene().expect("a page"), LIME);
        assert!(after[0][1] > before[0][1] * 2.0, "{before:?} {after:?}");
        p.eval("CSS.highlights.clear()").expect("runs");
        assert_eq!(fills(&p.scene().expect("a page"), LIME), [[0.0; 2]; 0]);
    }
    #[test]
    fn a_page_that_marks_itself_over_and_over_is_soon_painted() {
        let mut p = page_of(&format!(
            "<!DOCTYPE html>{MARK}<style>::highlight(a){{color:red}}</style><div id=d>{}</div>
            <script>
            const h = new Highlight();
            for (let i = 0; i < 2000; i++) {{
                const r = new Range(); r.selectNodeContents(d); h.add(r);
            }}
            for (let i = 0; i < 1000; i++) CSS.highlights.set('a' + i, h);
            CSS.highlights.set('a', h);</script>",
            "<p>word".repeat(1000)
        ));
        let start = std::time::Instant::now();
        assert!(p.scene().is_some());
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
    #[test]
    fn stretches_that_lie_over_each_other_are_cut_side_by_side() {
        let parts = vec![(0, 4, 0), (2, 6, 1), (1, 3, 0)];
        let all = stretches("a\u{1f600}bcdef", parts, &mut 100);
        let all: Vec<_> = all.iter().map(|s| (s.from, s.to, s.on.to_vec())).collect();
        // The second letter is two units and four bytes.
        assert_eq!(all[0].0, 0);
        assert_eq!(all.last().expect("some").1, 8);
        assert!(all.windows(2).all(|w| w[0].1 == w[1].0), "{all:?}");
        assert!(all.iter().any(|s| s.2 == [0, 1]), "{all:?}");
    }
}
