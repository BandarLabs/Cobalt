//! Sizes that boxes had while what is in them was laid out. A page can ask for
//! them with `auto` in `contain-intrinsic-size`, so that nothing jumps when the
//! contents are left out for a while.

use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_js::shape::QuickMap;
use kobo_flow::style::Display;
use kobo_js::Vm;
use std::any::Any;
use std::hash::{Hash, Hasher};

/// What is known of an element that asked.
#[derive(Default)]
struct Known {
    /// Along its lines and across them. Nothing of one that has not been drawn
    /// since.
    size: [Option<f32>; 2],
    /// Whether it goes by that for as long as nobody can see it.
    is_lazy: bool,
    /// That is so now, or was when the last frame was made.
    is_away: bool,
}
#[derive(Default)]
struct Remembered(QuickMap<NodeId, Known>);
impl Part for Remembered {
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
fn known(p: &Page, n: NodeId) -> Option<&Known> {
    p.part_ref::<Remembered>()?.0.get(&n)
}
/// The width and the height from those along lines and across them, or the
/// other way round.
fn turned<T>([a, b]: [T; 2], is_vertical: bool) -> [T; 2] {
    match is_vertical {
        true => [b, a],
        false => [a, b],
    }
}
/// How wide and how high an element was, as far as that is known, now that its
/// lines are vertical or not.
pub(super) fn size(p: &Page, n: NodeId, is_vertical: bool) -> [Option<f32>; 2] {
    turned(known(p, n).map_or([None; 2], |k| k.size), is_vertical)
}
/// Whether nobody sees an element that goes by what is remembered then. One
/// that has just begun to is taken for that until the next frame.
pub(super) fn is_away(p: &Page, n: NodeId) -> bool {
    known(p, n).is_some_and(|k| k.is_away || !k.is_lazy)
}
/// Something else for each size, and zero where there is none.
pub(super) fn mark(p: &Page, n: NodeId) -> u64 {
    let Some(k) = known(p, n).filter(|k| k.size != [None; 2]) else {
        return 0;
    };
    let mut h = std::hash::DefaultHasher::new();
    k.size.map(|s| s.map(f32::to_bits)).hash(&mut h);
    (k.is_away || !k.is_lazy).hash(&mut h);
    h.finish() | 1
}
/// An element has got its looks. From now on its size is remembered where they
/// ask for that, and forgotten where they do not.
pub(super) fn note(p: &mut Page, n: NodeId, d: &super::look::Dress) {
    if d.remembers == [false; 2] {
        if is_any(p) {
            p.part::<Remembered>().0.remove(&n);
        }
        return;
    }
    let asks = turned(d.remembers, d.look.mode.vertical);
    let k = p.part::<Remembered>().0.entry(n).or_default();
    for (size, asks) in k.size.iter_mut().zip(asks) {
        *size = size.filter(|_| asks);
    }
    if k.is_lazy != d.is_lazy {
        (k.is_lazy, k.is_away) = (d.is_lazy, d.is_lazy);
    }
}
pub fn is_any(p: &Page) -> bool {
    p.part_ref::<Remembered>().is_some_and(|r| !r.0.is_empty())
}
/// Looks how large the elements are once a frame is laid out.
pub fn look(vm: &mut Vm) {
    let p = page(vm);
    if !is_any(p) {
        return;
    }
    let mut all = std::mem::take(&mut p.part::<Remembered>().0);
    let mut other = Vec::new();
    let Some(b) = p.part_ref::<super::Boxes>() else {
        return;
    };
    all.retain(|&n, known| {
        let doc = p.dom.node(n).doc;
        if p.dom.root(n) != doc {
            // It starts anew when it comes back.
            return false;
        }
        let Some(dress) = b.rec(n).and_then(|r| r.dress.as_ref()) else {
            return true;
        };
        if dress.skips {
            return true;
        }
        let Some(now) = b.element(p, n) else {
            return true;
        };
        // Among lines it has no size of its own.
        if dress.look.display == Display::Inline {
            return true;
        }
        if known.is_lazy {
            let is_away = !crate::image::is_near(p, n, 0.5);
            if std::mem::replace(&mut known.is_away, is_away) != is_away && dress.is_sized {
                other.push(n);
                return true;
            }
            if is_away && dress.is_sized {
                return true;
            }
        }
        let now = [now.content.width, now.content.height];
        let now = [0, 1].map(|i| dress.remembers[i].then_some(now[i] as f32));
        known.size = turned(now, dress.look.mode.vertical);
        dress.remembers != [false; 2]
    });
    p.part::<Remembered>().0 = all;
    if !other.is_empty() {
        super::restyled(p, &other);
    }
}
