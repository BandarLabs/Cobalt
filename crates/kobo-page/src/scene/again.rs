//! The last scene once more, with only the places of what moves made anew.
//!
//! Something that turns, slides or fades is the same box with another matrix or
//! another shade in each frame. To put the whole page together again for that
//! takes as long as the page is long, however small the thing is, so the frames
//! between change nothing of the list but the layers of what has moved.

use super::{Painter, Scene};
use crate::css::cascade::Key;
use crate::css::motion;
use crate::flow;
use crate::page::{page, Part};
use kobo_dom::NodeId;
use kobo_flow::{Id, PAGE};
use kobo_js::Vm;
use kobo_paint::scene::Item;
use kobo_paint::FontBook;
use std::any::Any;
use std::collections::HashMap;

/// Where the layer of a box is in the last scene: among what goes with the
/// page or among what stays in its place, and how many come before it there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct At {
    pub id: Id,
    pub sink: usize,
    pub item: usize,
}
/// The layers of what is on its way in the last scene.
#[derive(Default)]
struct Last(HashMap<Key, At>);
impl Part for Last {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|k, _| !gone(k.0));
    }
}

/// A whole scene has been made, with these layers in it.
pub(super) fn made(vm: &mut Vm, layers: HashMap<Key, At>) {
    page(vm).part::<Last>().0 = layers;
    motion::painted(vm);
}
/// The scene after `last`, if nothing but the layers of a few boxes is another
/// one by now. `last` has to be the one that was made last.
pub fn again(vm: &mut Vm, fonts: &FontBook, last: &Scene) -> Option<Scene> {
    let keys = motion::only_layers(vm)?;
    let size = flow::lay_out(vm)?;
    // The layout may have found out something else about the page.
    if motion::only_layers(vm)?.len() != keys.len() {
        return None;
    }
    let known = std::mem::take(&mut page(vm).part::<Last>().0);
    let scene = flow::read(vm, |vm, tree| {
        let d = tree.page()?;
        let [w, h] = d.view();
        let size = [size[0].max(w), size[1].max(h)];
        // It reaches further than it did, and so does the page.
        if size != last.size {
            return None;
        }
        let mut p = Painter::new(vm, tree, d, fonts, size, 0);
        let mut layers = Vec::new();
        for k in keys {
            let at = known.get(&k)?;
            layers.push((*at, p.layer_again(k, at.id)?));
        }
        // Nothing was changed before all of them were found.
        let mut scene = last.clone();
        for (at, mut l) in layers {
            let list = [&mut scene.items, &mut scene.fixed];
            let Item::Push(old) = list.into_iter().nth(at.sink)?.get_mut(at.item)? else {
                return None;
            };
            (l.stick, l.apart) = (old.stick, old.apart);
            // What stays in its place is on the sheet of all that does.
            l.mover = if at.sink == 0 { l.mover } else { 0 };
            **old = l;
        }
        Some(scene)
    })??;
    page(vm).part::<Last>().0 = known;
    motion::painted(vm);
    Some(scene)
}

impl Painter<'_, '_> {
    /// Remembers where the layer of a box is that is about to be written.
    pub(super) fn keep_layer(&mut self, id: Id) {
        if self.depth > 0 {
            return;
        }
        let Some(k) = self.d.key(self.vm, id) else {
            return;
        };
        if motion::is_moved(page(self.vm), k) {
            let at = At {
                id,
                sink: self.on,
                item: self.sinks[self.on].items.len(),
            };
            // One with several boxes is not found again by its element.
            if self.layers.insert(k, at).is_some() {
                self.layers.remove(&k);
            }
        }
    }
    /// The layer of a box as it is now. `None` where more than the layer may be
    /// another one.
    fn layer_again(&mut self, k: Key, id: Id) -> Option<kobo_paint::scene::Layer> {
        let is_there = self.d.boxes_of(k.0).contains(&Some(id));
        if !is_there || self.d.key(self.vm, id) != Some(k) {
            return None;
        }
        let skin = self.skin(id);
        let e = skin.effects.as_ref()?;
        // What stands in a space with others is moved together with them, and
        // through glass something else is seen each time.
        let up = self.d.parent(id);
        let shares = up != PAGE && {
            let up = self.skin(up);
            up.effects.as_ref().is_some_and(|e| e.turned.is_some())
        };
        if e.turned.is_some() || e.glass.is_some() || shares {
            return None;
        }
        let moved = self.moved(id, &skin);
        if moved.is_away {
            return None;
        }
        self.layer(id, &skin, moved)
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use kobo_paint::fonts::FontBook;
    use std::rc::Rc;
    use std::time::Duration;

    /// A page that shows movement, a little after it was opened.
    fn page(html: &str) -> LivePage {
        let book = Rc::new(FontBook::new());
        let options = Options {
            fonts: Some(book.clone()),
            book: Some(book),
            frame: Duration::from_millis(5),
            moves: true,
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
        p.read(html);
        p.end();
        p.run(Duration::from_millis(30));
        p
    }
    /// How many of the next frames needed no whole scene. Each of them has to be
    /// just what a whole one is.
    fn frames(p: &mut LivePage, count: usize) -> usize {
        let mut last = p.scene().expect("a scene");
        let mut short = 0;
        for _ in 0..count {
            p.run(Duration::from_millis(17));
            let next = p.scene_after(&last);
            short += usize::from(next.is_some());
            let whole = p.scene().expect("a scene");
            if let Some(next) = next {
                assert!(next == whole, "{next:#?}\n{whole:#?}");
                assert!(next != last, "nothing has moved");
            }
            last = whole;
        }
        short
    }
    const STYLE: &str = "<style>
        @keyframes pulse { from { transform: scale(0.1); opacity: 0.1 }
                           to { transform: scale(0.9); opacity: 0.9 } }
        @keyframes slide { from { translate: 10px 0 } to { translate: 90px 5px; rotate: 40deg } }
        @keyframes grow { from { width: 10px } to { width: 300px } }
        @keyframes blush { from { transform: scale(0.5); color: red }
                           to { transform: scale(0.8); color: blue } }
        div { width: 40px; height: 40px; background: teal }
        #a, #b::after { animation: pulse 2s linear infinite alternate }
        #b::after { content: ''; position: absolute; width: 9px; height: 9px; background: red }
        </style>";

    #[test]
    fn what_only_turns_slides_or_fades_is_put_in_the_scene_that_is_there() {
        let mut p = page(&format!(
            "{STYLE}<p>Before<div id=a>One <b style='position: relative; z-index: 2'>two</b></div>
             <div id=b></div><div style='position: fixed; bottom: 0; animation: slide 2s infinite'>
             three</div><p>After"
        ));
        assert_eq!(frames(&mut p, 8), 8);
    }
    #[test]
    fn a_page_of_which_more_is_different_is_put_together_again() {
        let one = |css: &str| {
            let html = format!("{STYLE}<div style='animation: {css} 2s infinite'>x</div>");
            frames(&mut page(&html), 4)
        };
        assert_eq!(one("slide"), 4);
        assert_eq!(one("grow"), 0);
        assert_eq!(one("blush"), 0);
        assert_eq!(one("slide 2s infinite, grow"), 0);
    }
    #[test]
    fn a_change_by_a_script_between_two_frames_is_not_missed() {
        let mut p = page(&format!("{STYLE}<div id=a>x</div><p id=t>old"));
        let last = p.scene().expect("a scene");
        p.run(Duration::from_millis(17));
        p.eval("t.textContent = 'new and longer'; 0")
            .expect("it runs");
        p.run(Duration::from_millis(17));
        assert!(p.scene_after(&last).is_none());
        // From then on it goes the short way again.
        assert_eq!(frames(&mut p, 3), 3);
        let last = p.scene().expect("a scene");
        p.run(Duration::from_millis(17));
        p.eval("a.remove(); 0").expect("it runs");
        assert!(p.scene_after(&last).is_none());
    }
    #[test]
    fn what_stands_in_a_space_with_others_or_leaves_it_is_put_together_again() {
        let mut p = page(&format!(
            "{STYLE}<section style='perspective: 200px'><div id=a>x</div></section>"
        ));
        assert_eq!(frames(&mut p, 3), 0);
        // One that is over has no layer any more.
        let mut p = page(&format!(
            "{STYLE}<div style='animation: slide 60ms'>x</div><p>y"
        ));
        frames(&mut p, 6);
    }
    #[test]
    fn what_is_counted_is_still_right_after_something_has_moved() {
        let mut p = page(&format!(
            "{STYLE}<style>p {{ counter-increment: n }} p::before {{ content: counter(n) '. ' }}
             #c {{ animation: slide 2s infinite }}</style>
             <div id=a>x</div><p>one<p id=c>two<p>three"
        ));
        // Each frame is just what one is that was made from the start.
        frames(&mut p, 4);
        let numbered = p.scene().expect("a scene");
        p.eval("a.insertAdjacentHTML('afterend', '<p>new'); 0")
            .expect("it runs");
        p.run(Duration::from_millis(17));
        assert!(p.scene_after(&numbered).is_none());
        frames(&mut p, 4);
    }
}
