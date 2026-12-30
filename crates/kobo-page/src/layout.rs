//! Where the boxes of elements are, as a layout engine tells it, and the two
//! observers that tell scripts of it.
//!
//! The page has one of its own, [`crate::boxes`], which is put to work by
//! [`Options::fonts`](crate::Options::fonts), and a program may bring another.
//!
//! The page works without a layout engine too. No element has a box then, and the
//! observers say so once: their first word on an element is that it measures
//! nothing and is not in sight.

use crate::page::{page, Page, Part};
use crate::rect::Rect;
use kobo_dom::{Dom, NodeId};
use kobo_js::{Res, Vm};
use std::any::Any;

/// The box of one element. Lengths are CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElementBox {
    /// The border box, measured from the top left corner of what is in view.
    /// For an element of a document in a frame, that is what the frame shows.
    pub border: Rect,
    /// The content box, measured from the top left corner of the padding box.
    pub content: Rect,
    /// Lines of text run from top to bottom, so that the inline size is the
    /// height.
    pub vertical: bool,
    /// The element whose box this one is laid out in: its containing block.
    /// `None` when that is the page itself.
    pub container: Option<NodeId>,
    /// What of its contents an element shows, for one that cuts them off. For
    /// a frame it is where the document in it is.
    pub clip: Option<Clip>,
}
/// The part of an element beyond which its contents are not seen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clip {
    /// Measured from the same corner as the border box.
    pub rect: Rect,
    /// The rest can be brought into view by scrolling.
    pub scrolls: bool,
}

/// What a layout engine has to answer.
pub trait Layout: Any {
    /// The page is about to ask for boxes, perhaps after a script has changed
    /// it. An engine that can lay it out anew on the spot does it here. One
    /// that works on its own time leaves this out and calls
    /// [`LivePage::laid_out`](crate::LivePage::laid_out) when it is done.
    fn refresh(&mut self, _dom: &Dom) {}
    /// The box of an element, `None` for one that has none.
    fn element(&self, n: NodeId) -> Option<ElementBox>;
    /// The width and height of what is in view.
    fn viewport(&self) -> (f64, f64);
    /// Whether it is certain that nothing is drawn over an element and that no
    /// effect changes how it looks. False is always a fair answer.
    fn is_uncovered(&self, _n: NodeId) -> bool {
        false
    }
}

/// The layout engine, and what was last asked of it.
#[derive(Default)]
struct Boxes {
    engine: Option<Box<dyn Layout>>,
    /// The state of the tree at the last frame that looked at boxes.
    seen: u64,
}
impl Part for Boxes {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub fn install(vm: &mut Vm) {
    crate::rect::install(vm);
    crate::resize::install(vm);
    crate::intersection::install(vm);
}

/// Puts in a layout engine, or takes it out.
pub fn set(p: &mut Page, engine: Option<Box<dyn Layout>>) {
    p.part::<Boxes>().engine = engine;
    changed(p);
}
/// Boxes are not where they were, be it by layout or by scrolling.
pub fn changed(p: &mut Page) {
    if is_watched(p) {
        p.tasks.draw();
    }
}
pub(crate) fn is_watched(p: &Page) -> bool {
    crate::resize::is_watching(p)
        || crate::intersection::is_watching(p)
        || crate::image::is_waiting(p)
        || crate::frame::is_waiting(p)
        || crate::boxes::is_watching_views(p)
        || crate::css::decl::has_looked_at()
        || crate::boxes::remembered::is_any(p)
        || crate::boxes::unseen::is_any(p)
        || crate::boxes::anchors::is_any(p)
        || crate::boxes::snap::is_any(p)
        || crate::driven::is_any(p)
        || crate::performance::is_awaited(p)
}
/// Whether somebody waits to hear of boxes that a change to the tree may have
/// moved.
pub fn is_stale(p: &Page) -> bool {
    p.part_ref::<Boxes>()
        .is_none_or(|b| b.seen != p.dom.version)
        && is_watched(p)
}
pub fn is_uncovered(p: &Page, n: NodeId) -> bool {
    let engine = p.part_ref::<Boxes>().and_then(|b| b.engine.as_ref());
    engine.is_some_and(|e| e.is_uncovered(n))
}
pub fn element(p: &Page, n: NodeId) -> Option<ElementBox> {
    match p.part_ref::<Boxes>().and_then(|b| b.engine.as_ref()) {
        Some(e) => e.element(n),
        None => p.part_ref::<crate::boxes::Boxes>()?.element(p, n),
    }
}
/// What an element cuts off and the element it is laid out in: for those who
/// go outwards from box to box and need nothing else of each.
pub fn around(p: &Page, n: NodeId) -> Option<(Option<Clip>, Option<NodeId>)> {
    match p.part_ref::<Boxes>().and_then(|b| b.engine.as_ref()) {
        Some(e) => e.element(n).map(|b| (b.clip, b.container)),
        None => p.part_ref::<crate::boxes::Boxes>()?.around(p, n),
    }
}
/// The page's own boxes, unless a program has brought its own.
pub fn own(p: &mut Page) -> Option<&mut crate::boxes::Boxes> {
    let other = p.part_ref::<Boxes>().is_some_and(|b| b.engine.is_some());
    (!other && crate::boxes::is_on(p)).then(|| p.part::<crate::boxes::Boxes>())
}
/// What is in view.
pub fn viewport(p: &Page) -> Rect {
    let engine = p.part_ref::<Boxes>().and_then(|b| b.engine.as_ref());
    let (w, h) = match engine {
        Some(e) => e.viewport(),
        None => (f64::from(p.options.width), f64::from(p.options.height)),
    };
    Rect::new(0.0, 0.0, w, h)
}
pub fn is_there(p: &Page) -> bool {
    let boxes = p.part_ref::<Boxes>();
    boxes.is_some_and(|b| b.engine.is_some()) || crate::boxes::is_on(p)
}
/// Has the boxes brought up to date for a script that asks for one. The
/// observers are still to hear of what has moved.
pub fn refresh_for_script(vm: &mut Vm) {
    if page(vm).over.is_some() && !crate::css::matching::is_fresh(vm) {
        // This is one of several steps, and the next goes on with the styles.
        return;
    }
    let from = crate::performance::is_timed(page(vm)).then(kobo_js::clock::now);
    crate::css::motion::look(vm);
    crate::driven::catch_up(vm);
    let p = page(vm);
    let mut engine = p.part::<Boxes>().engine.take();
    match &mut engine {
        Some(e) => e.refresh(&p.dom),
        None => crate::boxes::refresh(vm),
    }
    page(vm).part::<Boxes>().engine = engine;
    crate::css::motion::remember(vm);
    if let Some(from) = from {
        crate::performance::laid(page(vm), kobo_js::clock::now() - from);
    }
}
pub use crate::boxes::steps::{is_begun, step, wait_for, wait_no_more, What};
/// Has the boxes brought up to date.
pub fn refresh(vm: &mut Vm) {
    refresh_for_script(vm);
    let seen = page(vm).dom.version;
    page(vm).part::<Boxes>().seen = seen;
}

/// The steps of a frame that look at boxes: after the callbacks of
/// `requestAnimationFrame`, and before anything is drawn.
pub fn in_frame(vm: &mut Vm, now: f64) -> Res<()> {
    // Which boxes leave their contents out while nobody is near is only known
    // once the page was laid out.
    let p = page(vm);
    let is_first = p.options.glides && crate::boxes::is_new(p);
    if !is_watched(p) && !is_first {
        return Ok(());
    }
    let look = |vm: &mut Vm| {
        refresh(vm);
        crate::boxes::unseen::look_near(vm);
    };
    if crate::boxes::giving_way(vm, look).is_none() {
        // The next frame goes on with it.
        page(vm).tasks.draw();
        return Ok(());
    }
    crate::boxes::unseen::tell(vm);
    crate::boxes::remembered::look(vm);
    crate::resize::look(vm)?;
    crate::boxes::anchors::drawn(page(vm));
    crate::intersection::look(vm, now);
    crate::frame::look_near(vm);
    crate::image::look_near(vm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LivePage, Options};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Boxes for the elements with the ids `list` and `item`: a list of 100
    /// by 100 that scrolls, and in it an item of 50 by 50 that can be put at
    /// any height.
    struct Fake {
        list: NodeId,
        item: NodeId,
        top: Rc<Cell<f64>>,
        height: Rc<Cell<f64>>,
    }
    impl Layout for Fake {
        fn element(&self, n: NodeId) -> Option<ElementBox> {
            let list = Rect::new(0.0, 0.0, 100.0, 100.0);
            if n == self.list {
                return Some(ElementBox {
                    border: list,
                    content: list,
                    clip: Some(Clip {
                        rect: list,
                        scrolls: true,
                    }),
                    ..ElementBox::default()
                });
            }
            (n == self.item).then(|| ElementBox {
                border: Rect::new(0.0, self.top.get(), 50.0, self.height.get()),
                content: Rect::new(5.0, 5.0, 40.0, self.height.get() - 10.0),
                container: Some(self.list),
                ..ElementBox::default()
            })
        }
        fn viewport(&self) -> (f64, f64) {
            (600.0, 800.0)
        }
    }
    struct Bench {
        page: LivePage,
        top: Rc<Cell<f64>>,
        height: Rc<Cell<f64>>,
    }
    impl Bench {
        fn new(script: &str) -> Bench {
            let mut page = LivePage::new(
                "https://example.com/",
                Options {
                    frame: Duration::from_millis(5),
                    ..Options::default()
                },
                Box::new(crate::net::Offline::default()),
            );
            page.read(&format!(
                "<div id=list><div id=item></div></div><p id=out></p><script>
                 const say = s => out.textContent += s + ';';
                 {script}</script>"
            ));
            page.end();
            let id = |page: &mut LivePage, id: &str| {
                let p = page.page();
                p.dom.by_id(p.doc(), &id.into()).expect("it is there")
            };
            let (list, item) = (id(&mut page, "list"), id(&mut page, "item"));
            let (top, height) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(50.0)));
            page.set_layout(Some(Box::new(Fake {
                list,
                item,
                top: top.clone(),
                height: height.clone(),
            })));
            let mut b = Bench { page, top, height };
            b.run();
            b
        }
        fn run(&mut self) {
            self.page.run(Duration::from_millis(100));
        }
        /// What the script has said since the last time.
        fn said(&mut self) -> String {
            self.page.laid_out();
            self.run();
            let said = self.page.eval("[out.textContent, out.textContent = ''][0]");
            said.expect("the page answers")
        }
    }
    #[test]
    fn a_layout_engine_makes_the_resize_observer_speak() {
        let mut b = Bench::new(
            "new ResizeObserver(all => all.forEach(e => say(
               [e.contentRect.top, e.contentRect.height, e.borderBoxSize[0].blockSize])))
             .observe(item, {box: 'border-box'})",
        );
        assert_eq!(b.said(), "5,40,50;");
        assert_eq!(b.said(), "", "nothing has changed");
        b.height.set(80.0);
        assert_eq!(b.said(), "5,70,80;");
    }
    #[test]
    fn a_box_that_scrolls_hides_what_is_beyond_it() {
        let mut b = Bench::new(
            "new IntersectionObserver(all => all.forEach(e => say(
               [e.isIntersecting, e.intersectionRatio])), {threshold: [0, 0.5]})
             .observe(item)",
        );
        assert_eq!(b.said(), "true,1;");
        b.top.set(80.0);
        assert_eq!(b.said(), "true,0.4;");
        b.top.set(100.0);
        assert_eq!(b.said(), "", "an edge that touches is still in sight");
        b.top.set(101.0);
        assert_eq!(b.said(), "false,0;");
    }
    struct Table(Vec<(NodeId, ElementBox)>);
    impl Layout for Table {
        fn element(&self, n: NodeId) -> Option<ElementBox> {
            self.0.iter().find(|x| x.0 == n).map(|x| x.1)
        }
        fn viewport(&self) -> (f64, f64) {
            (600.0, 800.0)
        }
    }
    #[test]
    fn a_frame_shows_what_is_in_it_only_where_it_is_itself_in_sight() {
        let mut page = LivePage::new(
            "https://example.com/",
            Options {
                frame: Duration::from_millis(5),
                ..Options::default()
            },
            Box::new(crate::net::Offline::default()),
        );
        page.read(
            "<iframe id=f srcdoc='<p id=item>'></iframe><p id=out></p><script>
             f.onload = () => new IntersectionObserver(([e]) => out.textContent +=
               [e.intersectionRatio, e.boundingClientRect.top, e.intersectionRect.top,
                e.intersectionRect.height, e.rootBounds.height])
               .observe(f.contentDocument.getElementById('item'))</script>",
        );
        page.end();
        page.run(Duration::from_millis(100));
        let p = page.page();
        let frame = p.dom.by_id(p.doc(), &"f".into()).expect("it is there");
        let inside = crate::frame::document_of(p, frame).expect("it has loaded");
        let item = p.dom.by_id(inside, &"item".into()).expect("it is there");
        let at = |border: Rect| ElementBox {
            border,
            ..ElementBox::default()
        };
        // The frame begins 20 above the end of what is in view, and what is in
        // the document of the frame has been scrolled up by 10.
        page.set_layout(Some(Box::new(Table(vec![
            (frame, at(Rect::new(0.0, 780.0, 300.0, 100.0))),
            (item, at(Rect::new(0.0, -10.0, 300.0, 60.0))),
        ]))));
        let _ = page.eval("out.textContent = ''");
        page.laid_out();
        page.run(Duration::from_millis(100));
        let said = page.eval("out.textContent").expect("the page answers");
        assert_eq!(said, format!("{},-10,0,20,800", 20.0 / 60.0));
    }
}
