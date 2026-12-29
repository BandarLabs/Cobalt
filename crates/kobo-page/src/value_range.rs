//! `OpaqueRange`: a stretch of what is typed in a text field, for editors that
//! underline a word in it or put a list of suggestions beside one.
//!
//! What a field holds is no part of the tree, so the range tells no nodes, only
//! how far from the start of the value it begins and ends. It moves along with
//! every edit the way a `Range` in a text node does, and once the field is taken
//! off the page it is an empty one for good.

use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, op, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::rect::Rect;
use kobo_dom::{NodeId, Text};
use kobo_js::data::HostData;
use kobo_js::shape::QuickMap;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::cell::Cell;
use std::rc::{Rc, Weak};

struct Place {
    /// The field, until the range has nothing more to do with it.
    field: Cell<Option<NodeId>>,
    ends: Cell<(u32, u32)>,
}
struct Opaque(Rc<Place>);
impl HostData for Opaque {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The ranges in each field. Most pages have none, and then nobody who changes
/// a field looks any further.
#[derive(Default)]
struct Ranges(QuickMap<NodeId, Vec<Weak<Place>>>);
impl Part for Ranges {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n, all| {
            all.retain(|r| r.strong_count() > 0);
            !gone(n) && !all.is_empty()
        });
    }
}
impl Ranges {
    fn each(&mut self, n: NodeId, f: impl Fn(&Place)) {
        if let Some(all) = self.0.get_mut(&n) {
            all.retain(|r| r.upgrade().inspect(|r| f(r)).is_some());
        }
    }
    fn let_go(&mut self, n: NodeId) {
        for r in self.0.remove(&n).unwrap_or_default() {
            if let Some(r) = r.upgrade() {
                r.field.set(None);
                r.ends.set((0, 0));
            }
        }
    }
}

pub static OPAQUE_RANGE: Interface = Interface {
    name: "OpaqueRange",
    parent: Some(&crate::range::ABSTRACT_RANGE),
    methods: &[
        op("getClientRects", 0, |vm, c| {
            let mut all = rects(vm, c.this)?;
            // A place between two letters has no box of its own.
            let (from, to) = this(vm, c)?.ends.get();
            if from == to {
                all.clear();
            }
            Ok(crate::geometry::rect_list(vm, &all))
        }),
        op("getBoundingClientRect", 0, |vm, c| {
            let all = rects(vm, c.this)?;
            let r = match all[..] {
                [one] => one,
                _ => crate::boxes::query::joined(&all),
            };
            Ok(crate::rect::object(vm, r))
        }),
        op("disconnect", 0, |vm, c| {
            let r = this(vm, c)?;
            r.field.set(None);
            r.ends.set((0, 0));
            crate::highlights::range_moved(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &OPAQUE_RANGE);
}
fn this(vm: &mut Vm, c: &Call) -> Res<Rc<Place>> {
    match vm.host_data::<Opaque>(c.this) {
        Some(r) => Ok(r.0.clone()),
        None => illegal_this(vm),
    }
}
/// `field.createValueRange(start, end)`, for a field whose text can be marked.
pub fn create(vm: &mut Vm, c: &Call, n: NodeId) -> Res<Value> {
    let (from, to) = (c.arg(vm, 0), c.arg(vm, 1));
    let from = conv::unsigned_long(vm, from)?;
    let to = conv::unsigned_long(vm, to)?;
    let len = crate::forms::value_of(page(vm), n).len() as u32;
    if from > len || to > len {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "The offset is past the end of the value.",
        ));
    }
    let place = Rc::new(Place {
        field: Cell::new(Some(n)),
        ends: Cell::new((from, to.max(from))),
    });
    let all = page(vm).part::<Ranges>().0.entry(n).or_default();
    if all.len() == all.capacity() {
        // Those that no script holds any more make room before more is taken.
        all.retain(|r| r.strong_count() > 0);
    }
    all.push(Rc::downgrade(&place));
    let o = crate::idl::new_object(vm, &OPAQUE_RANGE, Opaque(place.clone()));
    page(vm).hold(o, move |nodes| nodes.extend(place.field.get()));
    Ok(o.into())
}

/// Where such a range begins and ends.
pub fn offsets(vm: &Vm, v: Value) -> Option<(u32, u32)> {
    vm.host_data::<Opaque>(v).map(|r| r.0.ends.get())
}
/// The same with the field it is in, while it is in one.
pub fn stretch(vm: &Vm, v: Value) -> Option<(NodeId, u32, u32)> {
    let r = &vm.host_data::<Opaque>(v)?.0;
    let (from, to) = r.ends.get();
    Some((r.field.get()?, from, to))
}
fn rects(vm: &mut Vm, v: Value) -> Res<Vec<Rect>> {
    if vm.host_data::<Opaque>(v).is_none() {
        return illegal_this(vm);
    }
    crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
    Ok(rects_of(vm, v))
}
/// Where a range is seen now, a box for each line. An empty one has a box that
/// is as wide as nothing.
pub fn rects_of(vm: &mut Vm, v: Value) -> Vec<Rect> {
    let Some((n, from, to)) = stretch(vm, v) else {
        return Vec::new();
    };
    if !page(vm).dom.node(n).connected {
        return Vec::new();
    }
    let value = crate::forms::value_of(page(vm), n);
    crate::geometry::ask(vm, |b, p| b.typed_rects(p, n, &value, (from, to))).unwrap_or_default()
}

// ---- What happens to the field ----

/// So much of the text of a field was taken out at a place, and so much was put
/// there.
pub fn edited(p: &mut Page, n: NodeId, at: u32, removed: u32, added: u32) {
    if p.part_ref::<Ranges>().is_none() {
        return;
    }
    let end = at.saturating_add(removed);
    let moved = |x: u32| match x {
        _ if x <= at => x,
        _ if x <= end => at,
        _ => (x - removed).saturating_add(added),
    };
    p.part::<Ranges>().each(n, |r| {
        let (from, to) = r.ends.get();
        r.ends.set((moved(from), moved(to)));
    });
}
/// A script, a form that is reset or an attribute has given the field a text
/// that has nothing to do with the one before.
pub fn replaced(p: &mut Page, n: NodeId) {
    if p.part_ref::<Ranges>().is_some() {
        p.part::<Ranges>().each(n, |r| r.ends.set((0, 0)));
    }
}
/// Tells the ranges of what became of the text, when all that is known are the
/// two texts: what they begin and end with alike has stayed.
pub fn compared(p: &mut Page, n: NodeId, old: &Text, new: &Text) {
    if p.part_ref::<Ranges>().is_none() || old == new {
        return;
    }
    let least = old.len().min(new.len());
    let first = (0..least).take_while(|&i| old.at(i) == new.at(i)).count();
    let last = (1..=least - first)
        .take_while(|&i| old.at(old.len() - i) == new.at(new.len() - i))
        .count();
    let gone = old.len() - first - last;
    let came = new.len() - first - last;
    edited(p, n, first as u32, gone as u32, came as u32);
}
/// The field is of another kind now.
pub fn let_go(p: &mut Page, n: NodeId) {
    if p.part_ref::<Ranges>().is_some() {
        p.part::<Ranges>().let_go(n);
    }
}
/// A part of the page was taken off it, and the fields in it with it.
pub fn taken_off(p: &mut Page, top: NodeId) {
    let Some(all) = p.part_ref::<Ranges>().filter(|r| !r.0.is_empty()) else {
        return;
    };
    let dom = &p.dom;
    let is_in = |n: NodeId| {
        std::iter::successors(Some(n), |&n| dom.composed_parent(n)).any(|above| above == top)
    };
    let gone: Vec<NodeId> = all.0.keys().copied().filter(|&n| is_in(n)).collect();
    for n in gone {
        p.part::<Ranges>().let_go(n);
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 536,
            height: 600,
            book: Some(std::rc::Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        p.end();
        p
    }
    fn says(p: &mut LivePage, script: &str) -> String {
        p.eval(script).expect("runs")
    }

    #[test]
    fn a_range_in_a_field_moves_along_with_what_is_put_in_and_taken_out() {
        let mut p = page_of(
            "<input id=i value=ABCDE><script>
            const say = r => r.startOffset + ',' + r.endOffset + ',' + r.collapsed;
            const edits = f => { i.value = 'x'; i.value = 'ABCDE';
                const r = i.createValueRange(1, 4); f(); return say(r); }</script>",
        );
        for (edit, wanted) in [
            ("i.setRangeText('XYZ', 2, 3)", "1,6,false"),
            ("i.setRangeText('ZZ', 0, 0)", "3,6,false"),
            ("i.setRangeText('', 0, 2)", "0,2,false"),
            ("i.setRangeText('Q', 0, 5)", "0,0,true"),
            ("i.value = 'ABCDE'", "1,4,false"),
            ("i.value = 'other'", "0,0,true"),
            ("i.type = 'search'", "0,0,true"),
            ("i.remove()", "0,0,true"),
        ] {
            assert_eq!(says(&mut p, &format!("edits(() => {{ {edit} }})")), wanted);
        }
    }
    #[test]
    fn a_range_in_a_field_knows_where_its_letters_stand() {
        let mut p = page_of(
            "<!DOCTYPE html><textarea id=t style='padding:0;border:0'>Hello\nWorld</textarea>
            <script>const box = (a, b) => t.createValueRange(a, b).getBoundingClientRect();
            const all = (a, b) => t.createValueRange(a, b).getClientRects().length;</script>",
        );
        let second = "box(6, 11).y > box(0, 5).y && box(6, 11).width > 0";
        assert_eq!(says(&mut p, second), "true");
        assert_eq!(says(&mut p, "all(3, 8) + ' ' + all(2, 2)"), "2 0");
        let caret = "box(2, 2).width === 0 && box(2, 2).height > 0";
        assert_eq!(says(&mut p, caret), "true");
        let hidden = "t.style.display = 'none'; box(0, 5).width + all(0, 5)";
        assert_eq!(says(&mut p, hidden), "0");
    }
}
