//! The pixels of the canvases of a page, and the pictures that are drawn on
//! them.
//!
//! A canvas has none before something is drawn on it. All of them together
//! have so much room; what does not fit stays clear, as on a device whose
//! memory for drawings is used up.

use crate::image;
use crate::number;
use crate::page::{page, Page, Part};
use crate::scene::pictures;
use kobo_dom::{LocalName, NodeId};
use kobo_js::Vm;
use kobo_paint::canvas::{Canvas, Stamp};
use std::any::Any;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Bytes for all that scripts draw on in a page, and for the pictures that they
/// hold ready to be drawn. What is shown of it in greys
/// has half as much again at most, and in colors as much again. All of it is less
/// than a page may have beside its heap, or it would lose its scripts and not only a drawing.
const ROOM: usize = if cfg!(feature = "large") {
    192 << 20
} else {
    12 << 20
};
/// For pictures that were drawn before and may be drawn again.
const STAMPS: usize = if cfg!(feature = "large") {
    64 << 20
} else {
    3 << 20
};

struct Sheet {
    /// `None` when there was no room for it.
    canvas: Option<Canvas>,
    /// Something of another site is on it, which no script may read.
    foreign: bool,
}
#[derive(Default)]
struct Canvases {
    all: HashMap<NodeId, Sheet>,
    /// The last one drawn is at the end.
    stamps: Vec<(String, [u32; 2], Arc<Stamp>)>,
    /// The bytes of the pictures that scripts hold.
    held: Rc<Cell<usize>>,
    /// Elements whose drawing is on its way to another script. Nobody else may
    /// know of them meanwhile.
    on_the_way: Vec<NodeId>,
}
/// A picture that a script holds. Its room is free again when it goes.
pub struct Held {
    stamp: Arc<Stamp>,
    all: Rc<Cell<usize>>,
}
impl Held {
    pub fn stamp(&self) -> &Arc<Stamp> {
        &self.stamp
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        self.all.set(self.all.get() - self.stamp.bytes());
    }
}
impl Canvases {
    fn bytes(&self) -> usize {
        let of = |s: &Sheet| s.canvas.as_ref().map_or(0, Canvas::bytes);
        self.all.values().map(of).sum()
    }
    /// The same without what is shown, which comes and goes.
    fn drawn(&self) -> usize {
        let of = |s: &Sheet| s.canvas.as_ref().map_or(0, Canvas::drawn);
        self.all.values().map(of).sum::<usize>() + self.held.get()
    }
}
impl Part for Canvases {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        let stamps: usize = self.stamps.iter().map(|s| s.2.bytes()).sum();
        self.bytes() + stamps + self.held.get()
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.on_the_way.clone()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|n, _| !gone(*n));
    }
}

/// The size its attributes say.
pub fn size(p: &Page, n: NodeId) -> [u32; 2] {
    let read = |name: &str, usual: u32| {
        let t = p.dom.attr(n, &LocalName::from(name));
        let x = t.and_then(number::integer);
        let x = x.filter(|x| (0.0..=2_147_483_647.0).contains(x));
        x.map_or(usual, |x| x as u32)
    };
    [read("width", 300), read("height", 150)]
}
fn sheet(vm: &mut Vm, n: NodeId) -> &mut Sheet {
    let p = page(vm);
    let size = size(p, n);
    let all = p.part::<Canvases>();
    if !all.all.contains_key(&n) {
        let used = all.drawn();
        // One for which there is not quite enough is kept a little smaller: a
        // map with a tile that is less sharp is better than one with a hole.
        let canvas = Canvas::within(size, ROOM.saturating_sub(used));
        let bytes = canvas.as_ref().map_or(0, Canvas::bytes);
        let sheet = Sheet {
            canvas,
            foreign: false,
        };
        all.all.insert(n, sheet);
        p.charge(bytes);
    }
    let all = p.part::<Canvases>();
    all.all.get_mut(&n).expect("just put there")
}
/// The pixels of a canvas, made if there are none yet. `None` for one that
/// cannot have any.
pub fn of(vm: &mut Vm, n: NodeId) -> Option<&mut Canvas> {
    sheet(vm, n).canvas.as_mut()
}
/// The same for one that is about to be drawn on.
pub fn change(vm: &mut Vm, n: NodeId, foreign: bool) -> Option<&mut Canvas> {
    pictures::renewed(vm);
    let s = sheet(vm, n);
    s.foreign |= foreign;
    s.canvas.as_mut()
}
/// It is clear again, and has the size its attributes say.
pub fn clear(vm: &mut Vm, n: NodeId) {
    if page(vm).part::<Canvases>().all.remove(&n).is_some() {
        pictures::renewed(vm);
    }
}
/// How many bytes there are for one more.
pub fn left(vm: &mut Vm) -> usize {
    ROOM.saturating_sub(page(vm).part::<Canvases>().drawn())
}
pub fn hold(vm: &mut Vm, stamp: Arc<Stamp>) -> Rc<Held> {
    let all = page(vm).part::<Canvases>().held.clone();
    all.set(all.get() + stamp.bytes());
    Rc::new(Held { stamp, all })
}
/// Takes what is drawn, which leaves the canvas clear. `None` for one that
/// cannot have any pixels.
pub fn take(vm: &mut Vm, n: NodeId) -> Option<Rc<Held>> {
    #[cfg(feature = "gl")]
    if crate::webgl::is_here(vm, n) {
        let image = crate::webgl::shown(vm, n)?;
        let stamp = Stamp::new(&image, image.size.map(|n| n as f32))?;
        return Some(hold(vm, Arc::new(stamp)));
    }
    of(vm, n)?;
    let s = page(vm).part::<Canvases>().all.remove(&n);
    pictures::renewed(vm);
    let stamp = Arc::new(s?.canvas?.into_stamp());
    Some(hold(vm, stamp))
}
/// Keeps an element alive while no script has it, or lets it go again.
pub fn on_its_way(vm: &mut Vm, n: NodeId, is: bool) {
    let all = &mut page(vm).part::<Canvases>().on_the_way;
    match is {
        true => all.push(n),
        false => all.retain(|x| *x != n),
    }
}
pub fn is_foreign(vm: &mut Vm, n: NodeId) -> bool {
    let s = page(vm).part::<Canvases>().all.get(&n);
    s.is_some_and(|s| s.foreign)
}
/// What is seen of it, if something was drawn on it.
pub fn shown(vm: &mut Vm, n: NodeId) -> Option<kobo_paint::scene::Image> {
    #[cfg(feature = "gl")]
    if crate::webgl::is_here(vm, n) {
        return crate::webgl::shown(vm, n);
    }
    let greys = page(vm).options.grey > 0;
    let s = page(vm).part::<Canvases>().all.get_mut(&n)?;
    s.canvas.as_mut().map(|c| c.shown(greys))
}

/// What an element is to draw with, and whether it is of another site. As much
/// is decoded of a file as is seen when it is drawn that much smaller. `None`
/// for one that has nothing to show, or not yet.
pub fn stamp(vm: &mut Vm, n: NodeId, scale: [f32; 2]) -> Option<(Arc<Stamp>, bool)> {
    let p = page(vm);
    if p.dom.is_html(n, &LocalName::from("canvas")) {
        #[cfg(feature = "gl")]
        if crate::webgl::is_here(vm, n) {
            let image = crate::webgl::read(vm, n)?;
            let stamp = Stamp::new(&image, image.size.map(|n| n as f32))?;
            return Some((Arc::new(stamp), false));
        }
        let foreign = is_foreign(vm, n);
        return Some((Arc::new(of(vm, n)?.stamp()), foreign));
    }
    let address = image::address(p, n)?.to_string();
    let ([w, h], _) = image::natural_size(p, n)?;
    let foreign = !image::can_be_read(p, n);
    let half = |all: u32, by: f32| {
        // By whole steps, so that one that grows slowly is not decoded for
        // each of its sizes.
        let mut all = all.max(1);
        let mut by = by.abs();
        while by <= 0.5 && all > 1 {
            (all, by) = (all.div_ceil(2), by * 2.0);
        }
        all
    };
    let need = [half(w, scale[0]), half(h, scale[1])];
    let c = page(vm).part::<Canvases>();
    if let Some(i) = c.stamps.iter().position(|s| s.1 == need && s.0 == address) {
        let s = c.stamps.remove(i);
        let stamp = s.2.clone();
        c.stamps.push(s);
        return Some((stamp, foreign));
    }
    let image = pictures::drawn(vm, &address, need)?;
    let made = Arc::new(Stamp::new(&image, [w as f32, h as f32])?);
    let c = page(vm).part::<Canvases>();
    c.stamps.push((address, need, made.clone()));
    let mut all: usize = c.stamps.iter().map(|s| s.2.bytes()).sum();
    while all > STAMPS {
        all -= c.stamps.remove(0).2.bytes();
    }
    page(vm).charge(made.bytes());
    Some((made, foreign))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};

    #[test]
    fn many_large_canvases_have_so_much_room_and_the_others_stay_clear() {
        // A large screen has more room, so it takes larger ones to fill it.
        let (side, grey) = match cfg!(feature = "large") {
            true => (2500, 0),
            false => (700, 4),
        };
        let options = Options {
            grey,
            beside: ROOM * 2,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read("<!DOCTYPE html><body>");
        p.end();
        let script = "let all = []; for (let i = 0; i < 40; i++) {
                let c = document.createElement('canvas'); c.width = c.height = i ? SIDE : 9000;
                let x = c.getContext('2d'); x.fillRect(10, 10, 400, 400);
                document.body.append(c); all.push(x.getImageData(300, 300, 1, 1).data[3]);
            } all[0] + ' ' + all[2] + ' ' + all[39] + ' ' + all.length";
        let made = p.eval(&script.replace("SIDE", &side.to_string()));
        assert_eq!(made.as_deref(), Ok("255 255 0 40"));
        p.scene().expect("a page");
        let bytes = p.page().part::<Canvases>().bytes();
        let most = if grey > 0 { ROOM / 2 * 3 } else { ROOM * 2 };
        assert!((ROOM / 2..=most).contains(&bytes), "{bytes}");
    }
}
