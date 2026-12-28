//! Sizes that boxes had while what is in them was laid out. A page can ask for
//! them with `auto` in `contain-intrinsic-size`, so that nothing jumps when the
//! contents are left out for a while.

use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Across and down, for each element that asked. Nothing is known of one that
/// has not been drawn since.
#[derive(Default)]
struct Remembered(HashMap<NodeId, [Option<f32>; 2]>);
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
/// How large an element was, as far as that is known.
pub fn size(p: &Page, n: NodeId) -> [Option<f32>; 2] {
    let all = p.part_ref::<Remembered>();
    all.and_then(|r| r.0.get(&n)).copied().unwrap_or_default()
}
/// Something else for each size, and zero where there is none.
pub(super) fn mark(p: &Page, n: NodeId) -> u64 {
    let size = size(p, n);
    if size == [None; 2] {
        return 0;
    }
    let mut h = std::hash::DefaultHasher::new();
    size.map(|s| s.map(f32::to_bits)).hash(&mut h);
    h.finish() | 1
}
/// From now on the size of this element is remembered.
pub(super) fn watch(p: &mut Page, n: NodeId) {
    p.part::<Remembered>().0.entry(n).or_default();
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
    let Some(b) = p.part_ref::<super::Boxes>() else {
        return;
    };
    all.retain(|&n, size| {
        let doc = p.dom.node(n).doc;
        if p.dom.root(n) != doc {
            // It starts anew when it comes back.
            return false;
        }
        let Some(dress) = b.rec(n).and_then(|r| r.dress.as_ref()) else {
            return true;
        };
        if dress.look.skips_contents {
            return true;
        }
        let Some(now) = b.element(p, n) else {
            return true;
        };
        let now = [now.content.width, now.content.height];
        for i in 0..2 {
            size[i] = dress.remembers[i].then_some(now[i] as f32);
        }
        dress.remembers != [false; 2]
    });
    p.part::<Remembered>().0 = all;
}
