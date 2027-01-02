//! The page laid out for its scripts: a tree of boxes beside the tree of
//! nodes, brought up to date when somebody asks where something is.
//!
//! Nothing here draws. Changes to the tree are only written down as they
//! happen; what they mean is found out when a box is asked for, so a page
//! that never asks pays next to nothing.

pub mod along;
pub mod anchors;
pub mod beside;
pub mod counters;
pub mod emphasis;
pub(crate) mod foreign;
pub mod formulas;
pub use formulas::{is_in as is_in_formula, leaning};
pub mod clips;
pub mod fitting;
pub mod glide;
pub mod grid;
mod initials;
pub mod lists;
pub mod look;
pub mod looked_at;
pub mod markers;
pub mod numerals;
pub mod quads;
pub mod query;
mod quotes;
mod ready;
pub mod remembered;
pub mod resized;
pub mod scroll;
pub mod shapes;
pub mod shown;
mod signs;
pub mod sizes;
pub mod snap;
pub mod steps;
pub mod stick;
mod tongues;
pub mod typed;
pub mod unseen;

use crate::css::cascade;
use crate::css::containers;
use crate::css::matching;
use crate::css::matrix::M;
use crate::page::{page, Page, Part};
use crate::scene::read::Picture;
use kobo_dom::{local_name, ns, Change, Data, Dom, LocalName, NodeId, SlotAssignment};
use kobo_flow::style::Display;
use kobo_flow::text::Fonts;
use kobo_flow::{Flow, Id, Kind, PAGE};
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::watch::Watcher;
use kobo_js::{Res, Vm};
use look::{Dress, Shows, Trade, Wardrobe};
pub use numerals::usual_name;
use sizes::Inside;
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
pub use steps::giving_way;

/// One document with the boxes of its elements.
pub struct Doc {
    pub flow: Flow,
    wardrobe: Wardrobe,
    /// Which node each box is for: the element itself, or one of the boxes
    /// made for it.
    owners: Vec<Option<(NodeId, u8)>>,
    /// The elements whose first letter has a look of its own.
    initials: QuickMap<NodeId, initials::Initial>,
    /// The items of lists whose marks have styles of their own.
    pub signs: QuickMap<NodeId, lists::Sign>,
    /// The numbers of the items, once a page counts them in another way than
    /// one after the other.
    pub numbers: Option<QuickMap<NodeId, i32>>,
    /// The same for the boxes in `made` that are items.
    pub made_numbers: QuickMap<Id, i32>,
    /// The styles of the boxes made before and after what is in an element.
    pub(crate) made: QuickMap<Id, Rc<Dress>>,
    /// Boxes that stand in a drawing, and the way from the corner of each to
    /// the room of the drawing.
    foreign: QuickMap<Id, M>,
}
/// What there is of a node.
#[derive(Default)]
struct Rec {
    dress: Option<Rc<Dress>>,
    id: Option<Id>,
    /// What is in it may have boxes.
    open: bool,
    more: Option<Box<More>>,
}
/// The boxes that styles ask for around what is in an element: before and after
/// it, the mark of an item of a list, the tick of an option and the arrow of a
/// control to choose by, and the contents of details with their own generated text.
pub(crate) const EXTRAS: [&str; 8] = [
    "before",
    "after",
    "marker",
    "checkmark",
    "picker-icon",
    "details-content",
    "details-content::before",
    "details-content::after",
];
const DETAILS: usize = 5;
const SLOT_BEFORE: usize = 6;
const SLOT_AFTER: usize = 7;
pub(crate) const OWN_TEXT: u8 = 10;
type Made = [Option<Id>; EXTRAS.len()];
/// How the owner of such a box is told which of them it is. The numbers in
/// between are for a first letter. Generated text uses OWN_TEXT.
fn code_of(i: usize) -> u8 {
    match i {
        0..=2 => i as u8 + 1,
        _ => i as u8 + 2,
    }
}
/// What only few elements have, as there is a record for every node.
#[derive(Default)]
struct More {
    /// By their places in [`EXTRAS`].
    made: Made,
    /// Unlike generated text, the details slot can style real children,
    /// including when it generates no box of its own.
    details: Option<Rc<Dress>>,
}
impl Rec {
    /// The way its lines go.
    fn mode(&self) -> kobo_flow::style::Mode {
        let dress = self.dress.as_ref();
        dress.map_or(kobo_flow::style::Mode::default(), |d| d.look.mode)
    }
    fn made(&self) -> Made {
        self.more.as_ref().map_or([None; EXTRAS.len()], |m| m.made)
    }
    fn make(&mut self, i: usize, id: Option<Id>) {
        if id.is_some() || self.more.is_some() {
            self.more.get_or_insert_default().made[i] = id;
        }
    }
}

/// What may be different about a node, a bit for each.
mod mark {
    /// Its own style, and with that perhaps those of what is in it.
    pub const OWN: u8 = 1;
    /// The styles of all in it.
    pub const DEEP: u8 = 2;
    /// Which children it has.
    pub const KIDS: u8 = 4;
    /// Its text.
    pub const TEXT: u8 = 8;
    /// The natural size of what it shows.
    pub const SIZE: u8 = 16;
}

#[derive(Default)]
pub struct Boxes {
    fonts: Option<Rc<dyn Fonts>>,
    docs: QuickMap<NodeId, Doc>,
    /// How much text there is in all of them.
    held: Rc<kobo_flow::held::Held>,
    recs: Vec<Rec>,
    marks: QuickMap<NodeId, u8>,
    /// The nodes in `marks`, in the order in which they changed.
    order: Vec<NodeId>,
    /// Everything has to be looked at again.
    all: bool,
    /// The tree, the states and the sheets that the boxes are for.
    seen: Option<(u64, u64, (u64, u32, u32))>,
    /// What that is by now, if things have only moved since.
    still: Option<Now>,
    /// How often they were brought up to date, for those who want to know
    /// whether anything can be otherwise than when they looked last.
    times: u32,
    /// How far elements are scrolled that are not the window.
    scrolls: QuickMap<NodeId, (f64, f64)>,
    /// How far others were scrolled when their styles last had them do so.
    unscrolled: QuickMap<NodeId, (f64, f64)>,
    /// Those that come to rest only at certain things, and at what each does.
    snaps: QuickSet<NodeId>,
    /// Those that a pane begins at as long as nobody has scrolled it.
    pub(crate) begins: QuickSet<NodeId>,
    rests: QuickMap<NodeId, snap::Rests>,
    /// One of them that a wheel moves just now.
    turn: Option<snap::Turn>,
    /// The elements that lie over the page.
    top: Vec<NodeId>,
    /// Texts put before and after elements that hold counters, with their
    /// styles.
    counted: QuickMap<(NodeId, u8), Rc<Dress>>,
    /// Elements with a picture before or after them, and films that show one
    /// before they run.
    pictured: QuickSet<NodeId>,
    /// Those that a `scroll` event is still to be sent to.
    scrolled: Vec<NodeId>,
    /// Those that were told so and move on. They hear of their end later.
    ending: Vec<NodeId>,
    /// The sides to which elements were last scrolled from where they were, for
    /// styles that ask. The root element stands for the window.
    went: QuickMap<NodeId, [bool; 4]>,
    /// Elements that are placed by others, those others, and how far things
    /// were scrolled when that was done.
    /// With 1 for the box before what is in the element, and 2 for the one after.
    anchored: QuickSet<(NodeId, u8)>,
    named: QuickSet<(NodeId, u8)>,
    /// Those that keep the names of others to what is in them.
    scoped: QuickSet<NodeId>,
    /// The tree whose sheets had them do so, where that may be another one.
    scope_trees: QuickMap<NodeId, NodeId>,
    /// Those that say in what order the things in them are gone through. Some
    /// may have said so only once.
    pub(crate) reading: QuickSet<NodeId>,
    placed: QuickMap<(NodeId, u8), anchors::Placed>,
    /// Those of them that are not shown where they stand now.
    veiled: QuickSet<(NodeId, u8)>,
    stood: Scrolls,
    /// All is looked at anew, and that is not done yet. These are the
    /// documents that had their turn.
    anew: Option<QuickSet<NodeId>>,
    /// The last time was broken off, so that places are partly those of before.
    half_done: bool,
    /// What was left of looking at the elements when that was broken off.
    walk: Option<Box<Walk>>,
    /// Elements that stand in line with others now or no longer do, since the
    /// last time that all were in their places.
    pub(crate) shifted: Vec<NodeId>,
    /// How far the texts with counters in them are written.
    counts: QuickMap<NodeId, counters::Count>,
    /// Elements with buttons or marks that scroll something.
    parts: QuickMap<NodeId, markers::Own>,
    /// Elements whose links tell which of the places they lead to is seen.
    leads: QuickSet<NodeId>,
    /// How often containers were asked for their size since all was last done.
    rounds: u32,
    /// For tests: breaks the work off after so many questions.
    #[cfg(test)]
    trial: Option<Rc<std::cell::Cell<u32>>>,
}
/// A look at all that is in an element, broken off in the middle. Whoever goes
/// on with it finds the tree as it was.
struct Walk {
    left: Vec<Step>,
    /// What the boxes were to be brought up to.
    of: Now,
    /// What is to be done for the outermost element afterwards.
    then: Option<Then>,
}
/// An element that was looked at, what for, and the boxes it had before.
type Then = (NodeId, u8, Vec<Id>);
type Scrolls = ((f64, f64), QuickMap<NodeId, (f64, f64)>);
impl Part for Boxes {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        [&self.scrolled[..], &self.ending].concat()
    }
    fn weigh(&self) -> usize {
        crate::budget::of_text(self.held.takes())
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.marks.retain(|n, _| !gone(*n));
        self.order.retain(|n| !gone(*n));
        self.counted.retain(|k, _| !gone(k.0));
        self.counts.clear();
        if let Some(w) = &mut self.walk {
            let is_gone = |s: &Step| match s {
                Step::Enter(n, _) | Step::Leave(n) => gone(*n),
            };
            w.left.retain(|s| !is_gone(s));
            w.then = w.then.take().filter(|t| !gone(t.0));
        }
        self.shifted.retain(|n| !gone(*n));
        self.pictured.retain(|n| !gone(*n));
        self.anchored.retain(|n| !gone(n.0));
        self.veiled.retain(|n| !gone(n.0));
        self.named.retain(|n| !gone(n.0));
        self.scoped.retain(|n| !gone(*n));
        self.scope_trees.retain(|n, _| !gone(*n));
        self.reading.retain(|n| !gone(*n));
        self.placed.retain(|n, _| !gone(n.0));
        self.scrolls.retain(|n, _| !gone(*n));
        self.unscrolled.retain(|n, _| !gone(*n));
        self.went.retain(|n, _| !gone(*n));
        self.snaps.retain(|n| !gone(*n));
        self.begins.retain(|n| !gone(*n));
        self.leads.retain(|n| !gone(*n));
        self.rests.retain(|n, _| !gone(*n));
        self.rests.values_mut().for_each(|r| r.forget(&gone));
        self.turn.take_if(|t| gone(t.holder));
        let docs: Vec<NodeId> = self.docs.keys().copied().filter(|d| gone(*d)).collect();
        for d in docs {
            self.drop_doc(d);
        }
        for raw in 1..self.recs.len() {
            let Some(n) = NodeId::from_raw(raw as u32) else {
                continue;
            };
            if self.recs[raw].dress.is_some() && gone(n) {
                self.forget(n);
            }
        }
    }
}
/// How large what a frame shows is, for the queries of its styles. It stands
/// apart since styles are asked for while boxes are being made.
#[derive(Default)]
struct Views {
    of: QuickMap<NodeId, [f64; 2]>,
    /// Those that have another one since their windows were told.
    new: Vec<NodeId>,
    /// Those in frames that had no box yet when they were looked at.
    unseen: QuickSet<NodeId>,
    /// Those that were laid out in a window that is not theirs, to measure them.
    borrowed: QuickSet<NodeId>,
    /// A script in one of them waits for another size.
    is_watched: bool,
    /// What those without boxes were taken to be when a style or a picture
    /// asked. Not a number once they were taken to be this and that.
    guessed: QuickMap<NodeId, [f64; 2]>,
    /// One of those guesses was wrong.
    has_guessed_wrong: bool,
}
impl Part for Views {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|n, _| !gone(*n));
        self.new.retain(|n| !gone(*n));
        self.unseen.retain(|n| !gone(*n));
        self.borrowed.retain(|n| !gone(*n));
        self.guessed.retain(|n, _| !gone(*n));
    }
}
/// Somebody goes by this size before the frame has a box.
pub fn guess_view(p: &mut Page, doc: NodeId, size: [f64; 2]) {
    let guessed = &mut p.part::<Views>().guessed;
    let known = guessed.entry(doc).or_insert(size);
    if *known != size {
        *known = [f64::NAN; 2];
    }
}
/// Whether whoever went by the size of a frame has to look again.
pub fn has_guessed_wrong(p: &mut Page) -> bool {
    std::mem::take(&mut p.part::<Views>().has_guessed_wrong)
}
pub fn view_of(p: &Page, doc: NodeId) -> Option<[f64; 2]> {
    p.part_ref::<Views>()?.of.get(&doc).copied()
}
/// From now on every frame of the page finds out how large frames are.
pub fn watch_views(p: &mut Page) {
    p.part::<Views>().is_watched = true;
}
pub fn is_watching_views(p: &Page) -> bool {
    p.part_ref::<Views>().is_some_and(|v| v.is_watched)
}
/// The documents in frames of another size than when this was last asked.
pub fn resized_views(p: &mut Page) -> Vec<NodeId> {
    match p.part_ref::<Views>().is_some_and(|v| !v.new.is_empty()) {
        true => std::mem::take(&mut p.part::<Views>().new),
        false => Vec::new(),
    }
}

/// Turns the layout of this crate on, with the fonts it measures text by.
pub fn set(p: &mut Page, fonts: Option<Rc<dyn Fonts>>) {
    p.dom.follows_text = fonts.is_some();
    cascade::measure_by(p, fonts.clone());
    *p.part::<Boxes>() = Boxes {
        fonts,
        all: true,
        ..Boxes::default()
    };
}
/// Whether the page has more text than can be laid out.
pub fn leaves_text_out(p: &Page) -> bool {
    p.part_ref::<Boxes>().is_some_and(|b| b.held.is_cut())
}
/// Whether nothing was laid out so far.
pub fn is_new(p: &Page) -> bool {
    p.part_ref::<Boxes>()
        .is_some_and(|b| b.fonts.is_some() && b.docs.is_empty())
}
pub fn is_on(p: &Page) -> bool {
    p.part_ref::<Boxes>().is_some_and(|b| b.fonts.is_some())
}
/// Whether the last layout was broken off. What there is says nothing then.
pub fn is_half_done(p: &Page) -> bool {
    p.part_ref::<Boxes>().is_some_and(|b| b.half_done)
}

impl Boxes {
    /// How many boxes there are in all documents.
    #[cfg(test)]
    pub(crate) fn boxes(&self) -> usize {
        self.held.boxes()
    }
    pub fn shown(&self, doc: NodeId) -> Option<&Doc> {
        self.docs.get(&doc)
    }
    pub fn id(&self, n: NodeId) -> Option<Id> {
        self.rec(n)?.id
    }
    #[cfg(feature = "movement")]
    pub fn with_parts(&self, n: NodeId) -> [Option<Id>; 3] {
        let r = self.rec(n);
        let [before, after, ..] = r.map_or([None; EXTRAS.len()], Rec::made);
        [r.and_then(|r| r.id), before, after]
    }
    pub fn scrolled_by(&self, n: NodeId) -> [f32; 2] {
        let (x, y) = self.scrolls.get(&n).copied().unwrap_or_default();
        [x as f32, y as f32]
    }
    /// How large a document is, its window included.
    pub fn whole(&self, doc: NodeId) -> Option<[f32; 2]> {
        let ([w, h], [vw, vh]) = (self.filled(doc)?, self.docs.get(&doc)?.flow.view());
        Some([w.max(vw), h.max(vh)])
    }
    /// How far what is in a document goes, which may be less than its window.
    pub fn filled(&self, doc: NodeId) -> Option<[f32; 2]> {
        let d = self.docs.get(&doc)?;
        let [_, _, w, h] = d.flow.page_reach(&|i| self.turned(d, i));
        Some([w, h])
    }
    fn rec(&self, n: NodeId) -> Option<&Rec> {
        let r = self.recs.get(n.raw() as usize)?;
        r.dress.is_some().then_some(r)
    }
    fn rec_mut(&mut self, n: NodeId) -> &mut Rec {
        let i = n.raw() as usize;
        if i >= self.recs.len() {
            self.recs.resize_with(i + 1, Rec::default);
        }
        &mut self.recs[i]
    }
    /// Drops what there is of one node.
    fn forget(&mut self, n: NodeId) {
        let Some(r) = self.recs.get_mut(n.raw() as usize) else {
            return;
        };
        let r = std::mem::take(r);
        // Its document may not be the one it is in now.
        let ids = r.id.into_iter().chain(r.made().into_iter().flatten());
        let own = match self.parts.is_empty() {
            true => None,
            false => self.parts.remove(&n),
        };
        let ids = ids.chain(own.into_iter().flat_map(|o| o.boxes()));
        for id in ids {
            let owns = |d: &&mut Doc| {
                let o = d.owners.get(id as usize);
                o.is_some_and(|o| o.is_some_and(|o| o.0 == n))
            };
            if let Some(d) = self.docs.values_mut().find(owns) {
                d.remove(id);
            }
        }
    }
    /// Lets go of the layout of a document that is not shown, and of what its
    /// nodes know of their boxes in it: another one counts from the start.
    fn drop_doc(&mut self, doc: NodeId) {
        self.counts.remove(&doc);
        let Some(d) = self.docs.remove(&doc) else {
            return;
        };
        for (n, _) in d.owners.into_iter().flatten() {
            self.parts.remove(&n);
            if let Some(r) = self.recs.get_mut(n.raw() as usize) {
                *r = Rec::default();
            }
        }
    }
    fn mark(&mut self, n: NodeId, bits: u8) {
        if self.all {
            return;
        }
        let m = self.marks.entry(n).or_insert(0);
        if *m == 0 {
            self.order.push(n);
        }
        *m |= bits;
    }
}
impl Doc {
    fn new(fonts: Rc<dyn Fonts>) -> Doc {
        Doc {
            flow: Flow::new(fonts),
            wardrobe: Wardrobe::default(),
            owners: Vec::new(),
            initials: QuickMap::default(),
            signs: QuickMap::default(),
            numbers: None,
            made_numbers: QuickMap::default(),
            made: HashMap::default(),
            foreign: HashMap::default(),
        }
    }
    fn add(&mut self, kind: Kind, look: Rc<kobo_flow::style::Look>, of: (NodeId, u8)) -> Id {
        let id = self.flow.add(kind, look);
        let i = id as usize;
        if i >= self.owners.len() {
            self.owners.resize(i + 1, None);
        }
        self.owners[i] = Some(of);
        id
    }
    fn remove(&mut self, id: Id) {
        // A box made for an element may hold the text made for it.
        let kids: Vec<Id> = self.flow.kids(id).to_vec();
        for k in kids {
            if self
                .owners
                .get(k as usize)
                .is_some_and(|o| o.is_some_and(|o| o.1 == OWN_TEXT))
            {
                self.owners[k as usize] = None;
                self.flow.remove(k);
            }
        }
        if let Some(o) = self.owners.get_mut(id as usize) {
            *o = None;
        }
        self.made.remove(&id);
        self.foreign.remove(&id);
        self.flow.remove(id);
    }
    /// Whether a box stands in a drawing, see [`foreign`].
    pub fn is_foreign(&self, id: Id) -> bool {
        !self.foreign.is_empty() && self.foreign.contains_key(&id)
    }
    /// The node a box is for, and which of its boxes it is.
    pub fn of(&self, id: Id) -> Option<(NodeId, u8)> {
        *self.owners.get(id as usize)?
    }
    /// The element that is touched where a box is: its own, or the one that a
    /// box before or after its contents was made for.
    pub fn touched(&self, id: Id) -> Option<NodeId> {
        match self.owners.get(id as usize)? {
            Some((n, 0..=2 | 5..=9 | markers::GROUP..)) => Some(*n),
            _ => None,
        }
    }
    /// The element a box is for, if it is its own.
    pub fn owner(&self, id: Id) -> Option<NodeId> {
        match self.owners.get(id as usize)? {
            Some((n, 0)) => Some(*n),
            _ => None,
        }
    }
}

// ---- What has changed ----

/// Controls and what else is as large as its attributes or its contents say.
fn has_own_size(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        matches!(
            &*e.name.local,
            "img"
                | "input"
                | "textarea"
                | "select"
                | "canvas"
                | "video"
                | "object"
                | "svg"
                | "td"
                | "th"
                | "col"
                | "colgroup"
        )
    })
}
/// Those that [`crate::css::hints`] makes styles of.
const HINTS: &[&str] = &[
    "align",
    "background",
    "border",
    "bordercolor",
    "bottommargin",
    "cellpadding",
    "cellspacing",
    "clear",
    "color",
    "cols",
    "dir",
    "face",
    "frame",
    "frameborder",
    "height",
    "hspace",
    "leftmargin",
    "marginheight",
    "marginwidth",
    "noshade",
    "nowrap",
    "rightmargin",
    "rows",
    "rules",
    "size",
    "start",
    "topmargin",
    "type",
    "valign",
    "vspace",
    "width",
    "wrap",
];

/// Writes down what a change may mean for boxes.
pub fn changed(vm: &mut Vm, c: &Change) -> Res<()> {
    let p = page(vm);
    let Some(b) = p.part_ref::<Boxes>().filter(|b| b.fonts.is_some()) else {
        return Ok(());
    };
    // Whoever has not asked yet will see it all when they do.
    if b.all || b.seen.is_none() {
        return Ok(());
    }
    let parent = |n: NodeId| p.dom.parent(n);
    let mut marks: Vec<(NodeId, u8)> = Vec::new();
    // What a sign is to those around it depends on all of them, and a formula
    // is small.
    let at = match c {
        Change::Connected(n) | Change::Moved(n, _) => parent(*n),
        Change::Disconnected(_, old) => Some(*old),
        Change::Text(n) => parent(*n),
        Change::Attribute { target, .. } => Some(*target),
        _ => None,
    };
    marks.extend(
        at.and_then(|n| formulas::whole(&p.dom, n))
            .map(|n| (n, mark::DEEP)),
    );
    match c {
        Change::Connected(n) => {
            marks.push((*n, mark::DEEP));
            marks.extend(parent(*n).map(|u| (u, mark::KIDS)));
        }
        Change::Moved(n, old) => {
            marks.push((*n, mark::DEEP));
            marks.push((*old, mark::KIDS));
            marks.extend(parent(*n).map(|u| (u, mark::KIDS)));
        }
        Change::Disconnected(n, old) => {
            let all: Vec<NodeId> = p.dom.composed_subtree(*n).collect();
            let b = p.part::<Boxes>();
            for n in all {
                b.forget(n);
            }
            marks.push((*old, mark::KIDS));
        }
        Change::Text(n) => marks.push((*n, mark::TEXT)),
        Change::Attribute {
            target, name, ns, ..
        } if ns.is_empty() => {
            let n = *target;
            let is_drawn = p.dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
            let mut bits = 0;
            match &**name {
                "style" => bits = mark::OWN,
                // Each language has fonts of its own.
                "contenteditable" => bits = mark::OWN,
                "dir" | "lang" | "popover" | "multiple" => bits = mark::DEEP,
                "open" if p.dom.is_html(n, &local_name!("details")) => bits = mark::DEEP,
                "slot" => marks.extend(parent(n).map(|u| (u, mark::DEEP))),
                "name" if p.dom.is_html(n, &local_name!("slot")) => {
                    let host = p.dom.shadow(p.dom.root(n)).map(|s| s.host);
                    marks.extend(host.map(|h| (h, mark::DEEP)));
                }
                "cellpadding" | "border" | "rules" if p.dom.is_html(n, &local_name!("table")) => {
                    bits = mark::DEEP;
                }
                x if is_drawn || HINTS.binary_search(&x).is_ok() => bits = mark::OWN,
                // Text before or after it may say what the attribute does.
                _ if b.rec(n).is_some_and(|r| r.made() != [None; EXTRAS.len()]) => bits = mark::OWN,
                _ => {}
            }
            if has_own_size(&p.dom, n) {
                bits |= mark::SIZE;
            }
            // What shows a drawing of its own is as large as that wants to be.
            let doc = p.dom.node(n).doc;
            if is_drawn && parent(n) == Some(doc) {
                let around = crate::frame::frame_of(p, doc);
                marks.extend(around.map(|f| (f, mark::SIZE)));
            }
            if bits != 0 {
                marks.push((n, bits));
            }
        }
        Change::Attribute {
            target, name, ns, ..
        } if *ns == ns!(xml) && *name == local_name!("lang") => marks.push((*target, mark::DEEP)),
        _ => {}
    }
    let b = p.part::<Boxes>();
    for (n, bits) in marks {
        b.mark(n, bits);
    }
    if b.all {
        b.marks.clear();
        b.order.clear();
    }
    Ok(())
}
/// A picture has come, so its element may have another size.
pub fn resized(p: &mut Page, n: NodeId) {
    if is_on(p) {
        p.part::<Boxes>().mark(n, mark::SIZE);
        // Those who watch have to hear of it, though the tree is as it was.
        crate::layout::changed(p);
        p.part::<Boxes>().seen_none();
    }
}
/// Other words are in a field, or something else is chosen. That matters to the
/// few that are as large as what is in them.
pub fn refilled(p: &mut Page, n: NodeId) {
    let rec = p.part_ref::<Boxes>().and_then(|b| b.rec(n));
    if rec.is_some_and(|r| r.dress.as_ref().is_some_and(|d| d.fits)) {
        resized(p, n);
    }
}
/// A text says something else, and nobody was told by the tree.
pub fn rewritten(p: &mut Page, n: NodeId) {
    if is_on(p) {
        p.part::<Boxes>().mark(n, mark::TEXT);
    }
}
/// Something else stands in the slots of a shadow tree, or it is new.
pub fn slotted(p: &mut Page, root: NodeId) {
    let host = p.dom.shadow(root).map(|s| s.host);
    if let Some(h) = host.filter(|_| is_on(p)) {
        p.part::<Boxes>().mark(h, mark::DEEP);
    }
}
/// Elements have other styles, though nothing in the tree has changed.
pub fn restyled(p: &mut Page, all: &[NodeId]) {
    if is_on(p) {
        let b = p.part::<Boxes>();
        all.iter().for_each(|n| b.mark(*n, mark::OWN));
    }
    all.iter().for_each(|n| p.dom.looks_otherwise(*n));
}
/// The same, but only how all of each of them is moved and faded is different
/// from what it was at `was`.
pub fn moved(p: &mut Page, all: &[NodeId], was: Now) {
    let b = p.part::<Boxes>();
    // What one says may have to be written again with its box.
    let says = |n: &NodeId| (0..3).any(|i| b.counted.contains_key(&(*n, i)));
    let is_all = (b.seen == Some(was) || b.still == Some(was)) && !all.iter().any(says);
    restyled(p, all);
    let now = (p.dom.version, was.1, was.2);
    p.part::<Boxes>().still = is_all.then_some(now);
}
/// A picture has come that styles may have put before or after elements.
pub fn picture_came(p: &mut Page) {
    if is_on(p) {
        let shaped = beside::came(p);
        let b = p.part::<Boxes>();
        for n in b.pictured.clone() {
            b.mark(n, mark::OWN | mark::SIZE);
        }
        for n in &shaped {
            b.mark(*n, mark::OWN);
        }
        if !b.pictured.is_empty() || !shaped.is_empty() {
            b.seen_none();
            crate::layout::changed(p);
        }
    }
}
/// Text is as wide as other fonts say now.
pub fn fonts_changed(p: &mut Page) {
    if is_on(p) {
        if crate::css::value::has_shares_of_letters() {
            cascade::forget_values(p);
        }
        crate::keeping::before_fonts(p);
        let b = p.part::<Boxes>();
        // The looks keep what they have been told of their fonts.
        b.docs.clear();
        b.recs.clear();
        b.parts.clear();
        b.all = true;
        // Who shows the page goes by this number, and a page that rests would
        // stay as it was painted before the font came.
        p.dom.version += 1;
        crate::layout::changed(p);
    }
}
impl Boxes {
    pub(crate) fn times(&self) -> u32 {
        self.times
    }
    /// What there is has to be looked over again, though the counters may say
    /// that nothing has changed.
    fn seen_none(&mut self) {
        if let Some(s) = &mut self.seen {
            s.0 = u64::MAX;
        }
    }
}

// ---- Bringing the boxes up to date ----

/// Works on the boxes while they are out of the page.
struct Work<'a> {
    vm: &'a mut Vm,
    b: Boxes,
    fonts: Rc<dyn Fonts>,
    /// What the boxes are brought up to.
    now: Now,
    /// All is looked at anew this time.
    all: bool,
    /// Tells whether the script that waits for this is to be ended.
    over: Option<Over>,
    asked: u32,
    /// It is. What is left to do is only noted from then on, for the next
    /// time.
    cut: bool,
    /// Boxes that are to be asked once more what is in them, after all that has
    /// changed: a page may change a thousand things in one of them.
    gathers: QuickSet<NodeId>,
    /// Those without a box of their own from which one of these was found.
    climbed: QuickSet<NodeId>,
    /// Controls that may have another size because of what is in them. Each is
    /// looked at once, after all that has changed in it: a field may have as
    /// many options as there is room for.
    refits: QuickSet<NodeId>,
    /// What does not show what is in it, as far as somebody went up through it.
    closed: QuickSet<NodeId>,
    /// What has changed in drawings, for each of those. See [`foreign`].
    drawn: QuickMap<NodeId, QuickMap<NodeId, u8>>,
    /// How far what is in a box reaches that others are placed in.
    filled: HashMap<(NodeId, Id), [f32; 4]>,
}
pub type Over = Rc<dyn Fn() -> bool>;
/// So many elements that leave the line of the others are remembered.
const SHIFTED: usize = 64;
/// So many elements are looked at between two such questions, and so many
/// boxes laid out.
const EVERY: [u32; 2] = if cfg!(test) { [1, 1] } else { [8, 128] };
/// What to do next in the walk through the tree.
enum Step {
    /// The node, and whether all in it is to be looked at whatever comes out.
    Enter(NodeId, bool),
    Leave(NodeId),
}

/// Lays the page out anew as far as it has changed. A script that waits for
/// that may be ended before all is done. The page itself is always finished,
/// when no script runs.
pub fn refresh(vm: &mut Vm) {
    let Some(b) = page(vm).part_ref::<Boxes>() else {
        return;
    };
    let Some(fonts) = b.fonts.clone() else {
        return;
    };
    crate::viewport::settle(vm);
    crate::picker::catch_up(vm);
    unseen::settle(vm);
    let (watcher, over) = watch(vm);
    if !matching::is_fresh(vm) {
        // The rules of some elements are not known yet.
        let b = page(vm).part::<Boxes>();
        b.half_done = true;
        b.seen_none();
        crate::layout::changed(page(vm));
        if let Some(w) = watcher {
            vm.heed(&w);
        }
        return;
    }
    crate::fonts::renew_all(vm);
    let sheets = cascade::sheets_now(vm);
    let p = page(vm);
    let now = (p.dom.version, p.states, sheets);
    let b = p.part::<Boxes>();
    if b.seen == Some(now) && !b.all {
        if !b.anchored.is_empty() && stand_again(vm, fonts) {
            // What is in some of them asks for the place they have got.
            tell_scrolling(vm);
            if page(vm).part::<Boxes>().seen != Some(now) {
                refresh(vm);
            }
        }
        return;
    }
    crate::keeping::before(vm);
    let b = std::mem::take(page(vm).part::<Boxes>());
    let beside = vm.heap.beside.saturating_sub(b.weigh());
    b.held.set_budget(crate::budget::for_text(beside));
    vm.heap.worked_long();
    #[cfg(test)]
    let trial = b.trial.clone();
    #[cfg(test)]
    let over = trial.map(steps).or(over);
    let mut w = Work {
        vm,
        b,
        fonts,
        now,
        all: false,
        over,
        asked: 0,
        cut: false,
        gathers: HashSet::default(),
        climbed: HashSet::default(),
        refits: HashSet::default(),
        closed: HashSet::default(),
        drawn: HashMap::default(),
        filled: HashMap::new(),
    };
    w.catch_up(now);
    w.lay_out();
    w.place_containers();
    w.ask_again(now);
    w.fit_frames(now);
    if w.cut {
        let mut b = w.b;
        b.half_done = true;
        b.seen_none();
        *page(vm).part::<Boxes>() = b;
        crate::layout::changed(page(vm));
        if let Some(w) = watcher {
            vm.heed(&w);
        }
        return;
    }
    w.place_by_others();
    let mut b = w.b;
    b.half_done = false;
    b.times = b.times.wrapping_add(1);
    b.anew = None;
    b.rounds = 0;
    b.hold(page(vm));
    *page(vm).part::<Boxes>() = b;
    crate::fonts::laid_out(vm);
    crate::keeping::after(vm);
    snap::follow(vm);
    if crate::picker::build(vm) {
        // How a control is drawn is known only now, and some get a tree by it.
        refresh(vm);
    } else {
        markers::settle(vm);
    }
}

/// Whom to ask whether the script that waits for some work is over, if one
/// does, and who has to be told afterwards.
pub fn watch(vm: &mut Vm) -> (Option<Rc<Watcher>>, Option<Over>) {
    // Whoever does this in steps knows better than the script.
    let own = page(vm).over.clone();
    let watcher = own.is_none().then(|| vm.watcher().map(Rc::new)).flatten();
    let over = own.or(watcher
        .clone()
        .map(|w| Rc::new(move || w.is_over()) as Over));
    #[cfg(test)]
    let over = {
        let b = page(vm).part_ref::<Boxes>();
        b.and_then(|b| b.trial.clone()).map(steps).or(over)
    };
    (watcher, over)
}
#[cfg(test)]
fn steps(left: Rc<std::cell::Cell<u32>>) -> Over {
    Rc::new(move || {
        left.set(left.get().saturating_sub(1));
        left.get() == 0
    })
}
/// Brings the boxes up to date until this has counted down to nothing.
#[cfg(test)]
pub fn try_to_break_off(vm: &mut Vm, after: Rc<std::cell::Cell<u32>>) {
    page(vm).part::<Boxes>().trial = Some(after);
    refresh(vm);
    page(vm).part::<Boxes>().trial = None;
}

/// Tells the styles how containers stand to what is scrolled by now. Where
/// they ask for that, the boxes in them are looked at again.
pub fn look_at_scrolling(vm: &mut Vm) {
    if asks_scrolling(page(vm)) {
        crate::layout::refresh_for_script(vm);
        tell_scrolling(vm);
    }
}
/// Whether there are containers that can be asked how they are scrolled.
fn asks_scrolling(p: &Page) -> bool {
    containers::sized(p).iter().any(|c| c.1)
}
fn tell_scrolling(vm: &mut Vm) {
    if !is_on(page(vm)) || is_half_done(page(vm)) {
        return;
    }
    let mut b = std::mem::take(page(vm).part::<Boxes>());
    let now = b.measures(page(vm));
    *page(vm).part::<Boxes>() = b;
    let all = containers::measured(vm, now);
    if all.is_empty() {
        return;
    }
    for &n in &all {
        matching::resized(vm, n);
        let b = page(vm).part::<Boxes>();
        b.mark(n, mark::DEEP);
        b.seen_none();
    }
    crate::layout::changed(page(vm));
}

/// What is placed by another box follows it when that is scrolled. Whether
/// there is a container that may tell of it.
fn stand_again(vm: &mut Vm, fonts: Rc<dyn Fonts>) -> bool {
    let p = page(vm);
    let window = p
        .part_ref::<crate::ui::Ui>()
        .map_or((0.0, 0.0), |u| u.scroll);
    let b = p.part::<Boxes>();
    if b.stood.0 == window && b.stood.1 == b.scrolls {
        return false;
    }
    let b = std::mem::take(b);
    vm.heap.worked_long();
    let mut w = Work {
        vm,
        b,
        fonts,
        now: Now::default(),
        all: false,
        over: None,
        asked: 0,
        cut: false,
        gathers: HashSet::default(),
        climbed: HashSet::default(),
        refits: HashSet::default(),
        closed: HashSet::default(),
        drawn: HashMap::default(),
        filled: HashMap::new(),
    };
    w.place_by_others();
    let b = w.b;
    *page(vm).part::<Boxes>() = b;
    containers::is_any(page(vm))
}

/// The tree, the states and the sheets that boxes are for.
pub type Now = (u64, u64, (u64, u32, u32));
/// The number that styles know `::before` by, or `::after`.
fn beside(vm: &mut Vm, i: usize) -> u16 {
    let which = kobo_dom::select::PseudoElement {
        name: EXTRAS[i].into(),
        arg: None,
    };
    cascade::pseudo(vm, &Rc::new(which))
}
impl Work<'_> {
    /// Containers may be of another size than the styles in them were told.
    /// Each round settles at least the outermost of those that are left. Where
    /// many are in each other it goes on only as long as that is so.
    fn ask_again(&mut self, now: Now) {
        let mut settled = 0;
        while self.b.rounds < 64 {
            if self.cut {
                // Nobody knows how large they are.
                return;
            }
            self.b.rounds += 1;
            let sizes = self.b.measures(page(self.vm));
            if sizes.is_empty() {
                return;
            }
            let all = containers::measured(self.vm, sizes);
            if all.is_empty() {
                return;
            }
            if self.b.rounds >= 8 {
                let dom = &page(self.vm).dom;
                let outermost = all.iter().map(|&n| dom.ancestors(n).count()).min();
                let outermost = outermost.unwrap_or(0);
                if self.b.rounds > 8 && outermost <= settled {
                    // This one still goes by what they were told.
                    self.b.rounds = 64;
                }
                settled = outermost;
            }
            for &n in &all {
                matching::resized(self.vm, n);
            }
            for &n in &all {
                let mut up = self.around(n);
                while let Some(u) = up.filter(|u| !all.contains(u)) {
                    up = self.around(u);
                }
                if up.is_none() {
                    self.b.mark(n, mark::DEEP);
                }
            }
            self.all = false;
            self.catch_up(now);
            self.lay_out();
            self.place_containers();
        }
    }
    /// What is placed by another box may be larger or smaller there, and a
    /// container that is, or is in one, tells of that.
    fn place_containers(&mut self) {
        if !self.cut && !self.b.anchored.is_empty() && containers::is_any(page(self.vm)) {
            self.place_by_others();
        }
    }
    fn catch_up(&mut self, now: (u64, u64, (u64, u32, u32))) {
        let before = self.b.seen.replace(now);
        match before {
            None => {
                self.b.all = true;
                self.b.top = crate::popover::top_layer(page(self.vm));
            }
            Some(old) => {
                // Rules that are others now have told of the elements they are
                // for, but the looks are by the rules there were.
                if old.2 != now.2 {
                    self.b.all |= (old.2 .1, old.2 .2) != (now.2 .1, now.2 .2);
                    for d in self.b.docs.values_mut() {
                        d.wardrobe.forget();
                    }
                }
                if old.1 != now.1 && !self.b.all {
                    let top = crate::popover::top_layer(page(self.vm));
                    let old = std::mem::replace(&mut self.b.top, top.clone());
                    for &n in old.iter().filter(|n| !top.contains(n)) {
                        self.b.mark(n, mark::DEEP);
                    }
                    for &n in top.iter().filter(|n| !old.contains(n)) {
                        self.b.mark(n, mark::DEEP);
                    }
                }
            }
        }
        match cascade::turned(self.vm) {
            None => self.b.all = true,
            Some(all) => all.into_iter().for_each(|n| self.b.mark(n, mark::OWN)),
        }
        let main = page(self.vm).main_doc();
        let walk = self.b.walk.take().filter(|_| !self.b.all);
        // Nothing is counted otherwise for what only moves.
        let is_still = self.b.still.take() == Some(now);
        let is_still = is_still && self.b.marks.values().all(|m| *m == mark::OWN);
        if self.b.all || !(is_still || self.b.marks.is_empty()) || walk.is_some() {
            self.b.counts.clear();
        }
        match walk {
            Some(w) if w.of == now => self.go_on(*w),
            Some(w) => self.leave_marks(*w),
            None => {}
        }
        if self.b.all {
            // The way from the outermost element does not lead to what was
            // moved out of sight, so its boxes would stay.
            let marks = std::mem::take(&mut self.b.marks);
            for (n, _) in marks.into_iter().filter(|m| m.1 & mark::DEEP != 0) {
                self.drop_hidden(n);
            }
            self.b.order.clear();
            self.b.walk = None;
            self.refits.clear();
            self.drawn.clear();
            self.b.all = false;
            self.all = true;
            self.document(main, true);
            return;
        }
        let mut order = std::mem::take(&mut self.b.order).into_iter();
        while !self.cut {
            let Some(n) = order.next() else { break };
            if let Some(bits) = self.b.marks.remove(&n) {
                self.look_at(n, bits);
                if self.b.all {
                    // It turned out to matter everywhere.
                    return self.catch_up(now);
                }
            }
        }
        if self.b.held.has_room_again() {
            self.b.all = true;
            return self.catch_up(now);
        }
        self.b.order.extend(order);
        let mut refits: Vec<NodeId> = std::mem::take(&mut self.refits).into_iter().collect();
        refits.sort_unstable_by_key(|n| n.raw());
        for n in refits {
            match self.is_over() {
                true => self.b.mark(n, mark::SIZE),
                false => self.refit(n),
            }
        }
        if !self.drawn.is_empty() {
            self.look_at_drawings();
        }
        if !self.cut {
            self.document(main, false);
        }
    }
    /// Says it when a layout could not be finished, see [`Flow::gave_up`].
    fn look_for_faults(&mut self, doc: NodeId) {
        let Some(d) = self.b.docs.get_mut(&doc) else {
            return;
        };
        if d.flow.take_depth_warning() {
            crate::console::line(self.vm, "Layout depth limit reached. Deep content may use simpler formatting or be incomplete.");
        }
        if !d.flow.gave_up {
            return;
        };
        let what = format!("the layout was given up: {}", d.flow.circle());
        assert!(!cfg!(any(test, debug_assertions)), "{what}");
        crate::console::line(self.vm, &what);
    }
    /// Makes the boxes of a document that is shown.
    fn document(&mut self, doc: NodeId, deep: bool) {
        let root = page(self.vm).dom.document_element(doc);
        if !self.b.docs.contains_key(&doc) {
            let mut made = Doc::new(self.fonts.clone());
            made.flow.share(self.b.held.clone());
            made.flow.set_hyphens(page(self.vm).options.hyphens.clone());
            self.b.docs.insert(doc, made);
        }
        if let Some(r) = root {
            if deep || self.b.rec(r).is_none() {
                self.b.counts.remove(&doc);
                self.build_most(vec![Step::Enter(r, deep)], None);
            }
        }
        let id = root.and_then(|r| self.b.rec(r)).and_then(|r| r.id);
        if let Some(r) = root {
            self.take_lines_of_body(doc, r);
        }
        let dot = 1.0 / page(self.vm).options.scale.max(0.1) as f32;
        let fits = page(self.vm).options.fits_formulas;
        let quirks = page(self.vm).dom.document(doc).map(|d| d.quirks);
        let old = quirks.is_some_and(|q| q != kobo_dom::Quirks::No);
        if let Some(d) = self.b.docs.get_mut(&doc) {
            // Lines are as high as what is on them, also where a page is read
            // as in old times only in part.
            d.flow.set_old(old);
            d.flow
                .set_reaching(quirks == Some(kobo_dom::Quirks::Quirks));
            d.flow.set_dot(dot);
            d.flow.set_fits_formulas(fits);
            d.flow.set_root(id);
        }
    }
    /// The lines of a page go as those of its body do, although the styles of
    /// the outermost element go on to tell its own.
    fn take_lines_of_body(&mut self, doc: NodeId, root: NodeId) {
        let Some((Some(id), Some(own))) = self
            .b
            .rec(root)
            .map(|r| (r.id, r.dress.as_ref().map(|d| d.look.clone())))
        else {
            return;
        };
        let dom = &page(self.vm).dom;
        let body = dom.child_elements(root).find(|&n| {
            dom.is_html(n, &local_name!("body")) && self.b.rec(n).is_some_and(|r| r.id.is_some())
        });
        let mode = body
            .and_then(|n| Some((n, self.b.rec(n)?.dress.as_ref()?.look.mode)))
            .filter(|b| b.1 != own.mode);
        // What is contained says nothing of anything around it.
        let mode = mode.filter(|b| {
            [root, b.0]
                .iter()
                .all(|&n| matches!(&*cascade::named(self.vm, (n, 0), "contain"), "" | "none"))
        });
        let wanted = mode.map_or(own.mode, |b| b.1);
        let Some(d) = self.b.docs.get_mut(&doc) else {
            return;
        };
        if d.flow.look(id).mode == wanted {
            return;
        }
        let look = match mode {
            None => own,
            Some(_) => {
                let mut style = own.style.clone();
                style.mode = wanted;
                kobo_flow::Look::new(style)
            }
        };
        d.flow.set_look(id, look);
    }
    /// The element a node is laid out in: `None` for the outermost.
    fn around(&mut self, n: NodeId) -> Option<NodeId> {
        let dom = &page(self.vm).dom;
        if dom.foreign {
            if let Some(svg) = foreign::drawing_of(dom, n) {
                return Some(svg);
            }
        }
        cascade::above(self.vm, (n, 0)).map(|k| k.0)
    }
    fn look_at(&mut self, n: NodeId, mut bits: u8) {
        let p = page(self.vm);
        if !p.dom.node(n).connected {
            return;
        }
        // What is in a shadow tree is laid out in its host, and what is beside
        // one goes where the slots are.
        if let Some(host) = p.dom.shadow(n).map(|s| s.host) {
            bits |= mark::KIDS;
            return self.look_at(host, bits & !(mark::OWN | mark::TEXT));
        }
        if p.dom.element(n).is_some_and(|e| e.shadow.is_some()) && bits & mark::KIDS != 0 {
            bits |= mark::DEEP;
        }
        if !p.dom.is_element(n) && !p.dom.is_text(n) {
            return;
        }
        if bits & mark::DEEP != 0 {
            self.drop_unslotted(n);
        }
        let doc = page(self.vm).dom.node(n).doc;
        if !self.b.docs.contains_key(&doc) {
            // It may have come from one that is shown.
            return self.drop_all(n);
        }
        if !has_place(&page(self.vm).dom, n) {
            return self.drop_all(n);
        }
        if self.is_in_drawing(n, bits) {
            return;
        }
        if let Some(up) = self.around(n) {
            if !self.b.rec(up).is_some_and(|r| r.open) {
                // It may have been moved there from where it was shown.
                self.drop_all(n);
                // A control may be as wide as its widest option.
                let mut at = Some(up);
                while let Some(a) = at.filter(|&a| self.closed.insert(a)) {
                    if self.b.rec(a).is_some() {
                        self.refits.insert(a);
                        return;
                    }
                    at = self.around(a);
                }
                return;
            }
        }
        if bits & mark::KIDS != 0 && page(self.vm).dom.is_html(n, &local_name!("details")) {
            // Another summary may be the first one now.
            bits |= mark::DEEP;
        }
        if bits & (mark::OWN | mark::DEEP | mark::TEXT) != 0 || self.b.rec(n).is_none() {
            let then = Some((n, bits, self.boxes_of(n)));
            let first = Step::Enter(n, bits & mark::DEEP != 0);
            return self.build_most(vec![first], then);
        }
        self.finish(n, bits);
    }
    /// Once all that is in an element was looked at.
    fn look_after(&mut self, (n, bits, before): Then) {
        // Those that were taken away and put back are not where they were.
        if self.boxes_of(n) != before || !self.is_in_place(n) {
            if let Some(up) = self.around(n) {
                self.gather_later(up);
            }
        }
        self.finish(n, bits);
    }
    fn finish(&mut self, n: NodeId, bits: u8) {
        // Its own look may be as it was though it was looked at, and then
        // nobody has seen that other children are in it.
        let is_deep = bits & mark::DEEP != 0;
        if is_deep && self.b.rec(n).is_some_and(|r| r.id.is_none()) {
            // The boxes in it may be the same ones in another order.
            if let Some(up) = self.around(n) {
                self.gather_later(up);
            }
        } else if bits & mark::KIDS != 0 && !is_deep {
            self.relist(n);
        }
        // A control may be as wide as what was in it.
        let is_closed = self.b.rec(n).is_some_and(|r| !r.open);
        if bits & mark::SIZE != 0 || (bits & mark::KIDS != 0 && is_closed) {
            self.refit(n);
        }
    }
    fn boxes_of(&mut self, n: NodeId) -> Vec<Id> {
        match self.b.rec(n) {
            Some(Rec { id: Some(i), .. }) => vec![*i],
            Some(_) => self.boxes_in(n),
            None => Vec::new(),
        }
    }
    fn doc_of(&mut self, n: NodeId) -> Option<&mut Doc> {
        let doc = page(self.vm).dom.node(n).doc;
        self.b.docs.get_mut(&doc)
    }
    /// Whether the box around a node has it among its own.
    fn is_in_place(&mut self, n: NodeId) -> bool {
        let Some(&id) = self.boxes_of(n).first() else {
            return true;
        };
        self.doc_of(n).is_some_and(|d| {
            let up = d.flow.parent(id);
            up != PAGE && d.flow.kids(up).contains(&id)
        })
    }

    /// The natural size of a control or a picture may be another.
    fn refit(&mut self, n: NodeId) {
        let Some((dress, Some(id))) = self.b.rec(n).and_then(|r| Some((r.dress.clone()?, r.id)))
        else {
            return;
        };
        let (kind, inside) = sizes::of(self.vm, &*self.fonts, n, &dress, &mut self.b.pictured);
        let shows_kids = dress.look.display != Display::Column && !dress.look.skips_contents;
        let open = shows_kids && matches!(inside, Inside::Kids);
        if self.b.rec(n).is_some_and(|r| r.open != open) {
            // An `object` shows its own page now instead of what stands in it,
            // or the other way round.
            return self.build(n, true);
        }
        let spans = sizes::spans(page(self.vm), n);
        if let Some(d) = self.doc_of(n) {
            d.flow.set_kind(id, kind);
            d.flow.set_spans(id, spans);
        }
        match inside {
            Inside::Text(t) => self.own_text(n, id, &t, &dress),
            // The words for a picture go when it comes after all.
            Inside::Nothing => self.own_text(n, id, "", &dress),
            Inside::Kids => {}
        }
    }
    /// Gives a box a text that is no part of the tree.
    fn own_text(&mut self, n: NodeId, id: Id, t: &str, dress: &Dress) {
        let Some(d) = self.doc_of(n) else { return };
        let t = &*dress.cased(t, false);
        // Its first letter may stand before it.
        let mut kids = d.flow.kids(id).iter().copied();
        let had = kids.find(|&k| d.of(k).is_some_and(|o| o.1 == OWN_TEXT));
        match (had, t.is_empty()) {
            (Some(k), false) => {
                d.flow.set_kind(k, Kind::Text(t.into()));
                d.flow.set_look(k, dress.text.clone());
            }
            (Some(k), true) => {
                d.take_letter_from(k);
                d.flow.set_kids(id, Vec::new());
                d.remove(k);
            }
            (None, false) => {
                let k = d.add(Kind::Text(t.into()), dress.text.clone(), (n, OWN_TEXT));
                d.flow.set_kids(id, vec![k]);
            }
            (None, true) => {}
        }
    }

    /// Looks at the styles of a node and, where they or it are new, at what is
    /// in it.
    fn build(&mut self, top: NodeId, deep: bool) {
        let mut work = vec![Step::Enter(top, deep)];
        while let Some(s) = work.pop() {
            match s {
                Step::Enter(n, deep) if self.is_over() => {
                    // The box around it goes without it until then.
                    self.b.mark(n, if deep { mark::DEEP } else { mark::OWN });
                }
                Step::Enter(n, deep) => self.enter(n, deep, &mut work),
                Step::Leave(n) => self.gather(n),
            }
        }
    }
    /// The same for what may be a large part of the page. When it is broken
    /// off, what is left is kept as it is: marks would have each box around
    /// the elements left look for its own again, once for every one of them.
    fn build_most(&mut self, left: Vec<Step>, then: Option<Then>) {
        let mut left = left;
        while let Some(s) = left.pop() {
            match s {
                Step::Enter(..) if self.is_over() => {
                    left.push(s);
                    let walk = Walk {
                        left,
                        of: self.now,
                        then,
                    };
                    self.b.walk = Some(Box::new(walk));
                    return;
                }
                Step::Enter(n, deep) => self.enter(n, deep, &mut left),
                Step::Leave(n) => self.gather(n),
            }
        }
        if let Some(t) = then {
            self.look_after(t);
        }
    }
    fn go_on(&mut self, w: Walk) {
        self.build_most(w.left, w.then);
    }
    /// Something has changed since: what is left is looked at like that.
    fn leave_marks(&mut self, w: Walk) {
        let mut around = Vec::new();
        for s in w.left {
            match s {
                Step::Enter(n, true) => self.b.mark(n, mark::DEEP),
                Step::Enter(n, false) => self.b.mark(n, mark::OWN),
                Step::Leave(n) => around.push(n),
            }
        }
        // Those within come first.
        for n in around.into_iter().rev() {
            self.b.mark(n, mark::KIDS);
        }
        if let Some((n, bits, _)) = w.then {
            self.b.mark(n, bits | mark::KIDS);
            if let Some(up) = self.around(n) {
                self.b.mark(up, mark::KIDS);
            }
        }
    }
    /// Whether to break off. It is asked once in a while only, and not before
    /// something was done.
    fn is_over(&mut self) -> bool {
        self.asked += 1;
        if self.asked > EVERY[0] && !self.cut {
            self.asked = 0;
            self.cut = self.over.as_ref().is_some_and(|o| o());
        }
        self.cut
    }
    fn enter(&mut self, n: NodeId, deep: bool, work: &mut Vec<Step>) {
        // A branch that started out hidden may now need real boxes.
        if !page(self.vm).dom.reserve_layout(n) {
            return;
        }
        let up = self.around(n);
        let parent = up.and_then(|u| self.b.rec(u));
        let p = page(self.vm);
        let slot = parent
            .and_then(|r| r.more.as_ref()?.details.as_ref())
            .filter(|_| !cascade::first_summary(&p.dom, n));
        if slot.is_some_and(|s| s.shows == Shows::None || s.look.skips_contents) {
            return self.drop_all(n);
        }
        let outer = slot
            .cloned()
            .or_else(|| parent.and_then(|r| r.dress.clone()));
        match &p.dom.node(n).data {
            Data::Text(t) | Data::CData(t) => {
                let Some(outer) = outer else { return };
                let up = p.dom.parent(n);
                let t = t.to_str().to_string();
                self.b.marks.remove(&n);
                let unseen = up.is_some_and(|u| !formulas::shows_text(&p.dom, u));
                let shaped = up.and_then(|u| formulas::shaped(&p.dom, u, &t));
                let is_name = outer.case == look::Case::Name;
                let shaped = shaped.or_else(|| is_name.then(|| leaning(&t))?);
                let t = shaped.unwrap_or(t);
                if unseen || is_in_columns(&outer, None) {
                    return self.b.forget(n);
                }
                self.text(n, &t, &outer);
                return;
            }
            Data::Element(_) => {}
            _ => return,
        }
        if deep {
            self.drop_unslotted(n);
        }
        let p = page(self.vm);
        let trade = trade_of(p, n, up);
        let outer = match (trade, up, outer) {
            (Trade::Foreign, Some(svg), Some(o)) => Some(self.passed_on(n, svg, o)),
            (_, _, outer) => outer,
        };
        let rules = cascade::moving(self.vm, (n, 0));
        let old = self.b.rec(n).and_then(|r| r.dress.clone());
        let doc = page(self.vm).dom.node(n).doc;
        let Some(mut d) = self.b.docs.remove(&doc) else {
            return;
        };
        let vm = &mut *self.vm;
        let (flow, wardrobe) = (&mut d.flow, &mut d.wardrobe);
        let dress = look::dress(
            vm,
            wardrobe,
            flow,
            (n, 0),
            trade,
            &rules,
            outer.as_ref(),
            old.as_ref(),
        );
        let same = old.as_ref().is_some_and(|o| Rc::ptr_eq(o, &dress));
        if d.numbers.is_none() && lists::is_odd(vm, n, &dress) {
            d.numbers = Some(QuickMap::default());
        }
        // Those within ask it, so it is told before them.
        let kind = dress
            .container
            .as_ref()
            .filter(|_| dress.shows == Shows::Box);
        let deep = containers::meet(vm, n, kind) || deep;
        let display = Some(dress.look.display);
        let nowhere = outer.is_some_and(|o| is_in_columns(&o, display))
            // What a page opens over itself is not seen where it is left out.
            || trade == Trade::Top && unseen::is_left_out(page(vm), n)
            // Something around it in the drawing may not be drawn.
            || trade == Trade::Foreign && !crate::svg::shape::is_drawn(vm, n);
        if dress.shows == Shows::None || nowhere {
            self.b.docs.insert(doc, d);
            self.drop_all(n);
            // Its own look is kept, so that it can be told that it has none.
            return;
        }
        if crate::css::steers::is_any() {
            markers::meet(vm, &mut self.b, n, rules.made);
        }
        if same && !deep {
            let has_initial = d.initials.contains_key(&n);
            self.b.docs.insert(doc, d);
            // Boxes made for it have rules of their own. Where nothing in it is
            // shown, as in a field, there are none.
            let r = self.b.rec(n).filter(|r| r.open);
            if trade != Trade::Drawing
                && r.is_some_and(|r| {
                    rules.made != 0 || has_initial || r.made() != [None; EXTRAS.len()]
                })
            {
                // A slot may change while its host stays the same. Only then
                // do we need to revisit the children. In particular, moving
                // ::before or ::after need not restyle a whole disclosure.
                let slot = |r: &Rec| r.more.as_ref()?.details.clone();
                let before = r.and_then(slot);
                self.made(n, rules.made, &dress);
                work.push(Step::Leave(n));
                if before.is_some() && before != self.b.rec(n).and_then(slot) {
                    for k in boxed_kids(&page(self.vm).dom, n) {
                        work.push(Step::Enter(k, true));
                    }
                }
            }
            return;
        }
        // From here on all in it is looked at, whatever was still to be done
        // for it. What was read into a deep page has a mark for each element,
        // and would else be made again for every one around it.
        if deep || old.is_none() {
            self.b.marks.remove(&n);
        }
        let (kind, inside) = sizes::of(vm, &*self.fonts, n, &dress, &mut self.b.pictured);
        let had = self.b.rec(n).and_then(|r| r.id);
        let id = match (dress.shows, had) {
            (Shows::Contents, Some(id)) => {
                d.remove(id);
                None
            }
            (Shows::Contents, None) => None,
            (_, Some(id)) => {
                d.flow.set_look(id, dress.look.clone());
                d.flow.set_kind(id, kind);
                Some(id)
            }
            (_, None) => Some(d.add(kind, dress.look.clone(), (n, 0))),
        };
        if let Some(id) = id {
            d.flow.set_spans(id, sizes::spans(page(vm), n));
            if trade == Trade::Foreign {
                d.foreign.entry(id).or_insert(crate::css::matrix::ONE);
            } else if !d.foreign.is_empty() {
                d.foreign.remove(&id);
            }
            if formulas::is_in(&page(vm).dom, n) {
                let base = cascade::base(vm, (n, 0));
                let shift = cascade::named(vm, (n, 0), "math-shift");
                let x_height = d.flow.metrics(id).x_height;
                let said = formulas::Said {
                    em: base.env.em as f32,
                    ex: x_height,
                    open: !base.compact,
                    cramped: &*shift == "compact",
                };
                d.flow
                    .set_sum(id, formulas::part_of(&page(vm).dom, n, &said));
            }
        }
        self.b.docs.insert(doc, d);
        let customs = old.as_ref().is_none_or(|o| !o.same_customs(&dress));
        let open = matches!(inside, Inside::Kids)
            && !formulas::is_empty(&page(vm).dom, n)
            && !dress.look.skips_contents
            && dress.look.display != Display::Column;
        let was_open = self.b.rec(n).is_some_and(|r| r.open);
        let was_out = old.as_ref().map(|o| o.look.is_out());
        if was_out.is_some_and(|o| o != dress.look.is_out()) && self.b.shifted.len() < SHIFTED {
            self.b.shifted.push(n);
        }
        let r = self.b.rec_mut(n);
        r.dress = Some(dress.clone());
        r.id = id;
        r.open = open;
        if dress.snap.as_ref().is_some_and(|s| !s.kind.is_empty()) {
            self.b.snaps.insert(n);
        }
        if dress.begins {
            self.b.begins.insert(n);
        }
        if dress.anchored {
            self.b.anchored.insert((n, 0));
        }
        if !matches!(&*dress.anchor_name, "" | "none") {
            self.b.named.insert((n, 0));
        }
        if !matches!(&*dress.anchor_scope, "" | "none") {
            self.b.scoped.insert(n);
        }
        if dress.reads {
            self.b.reading.insert(n);
        }
        if !open {
            if was_open {
                self.drop_kids(n);
            }
            match (inside, id) {
                (Inside::Text(t), Some(id)) => self.own_text(n, id, &t, &dress),
                (Inside::Nothing, Some(id)) => self.own_text(n, id, "", &dress),
                _ => {}
            }
            return;
        }
        // A drawing is no box that something could be put before or after.
        if trade != Trade::Drawing {
            self.made(n, rules.made, &dress);
        }
        work.push(Step::Leave(n));
        let deep = deep || customs;
        for k in boxed_kids(&page(self.vm).dom, n) {
            if deep || !same || self.b.rec(k).is_none() {
                work.push(Step::Enter(k, deep));
            }
        }
    }
    fn text(&mut self, n: NodeId, t: &str, outer: &Rc<Dress>) {
        let had = self.b.rec(n).and_then(|r| r.id);
        let inside = outer.case == look::Case::Words && crate::cased::goes_on(self.vm, n);
        let Some(d) = self.doc_of(n) else { return };
        let t = &*outer.cased(kobo_flow::held::at_most(t), inside);
        let kind = match d.flow.root().is_some() || had.is_some() {
            _ if had.is_some_and(|id| d.flow.has_text(id, t)) => None,
            _ => Some(Kind::Text(t.into())),
        };
        let id = match (had, kind) {
            (Some(id), kind) => {
                if let Some(k) = kind {
                    d.flow.set_kind(id, k);
                }
                d.flow.set_look(id, outer.text.clone());
                id
            }
            (None, Some(k)) => d.add(k, outer.text.clone(), (n, 0)),
            (None, None) => return,
        };
        let r = self.b.rec_mut(n);
        r.dress = Some(outer.clone());
        r.id = Some(id);
    }
    /// Makes the boxes that styles ask for before and after what is in an
    /// element, and the mark of an item that stands in the line.
    fn made(&mut self, n: NodeId, mut which: u8, outer: &Rc<Dress>) {
        if is_in_columns(outer, None) {
            which = 0;
        }
        if which & 48 != 0 {
            let dom = &page(self.vm).dom;
            if !dom.is_html(n, &local_name!("option")) {
                which &= !16;
            }
            if !dom.is_html(n, &local_name!("select")) {
                which &= !32;
            }
        }
        if let Some(d) = self.doc_of(n) {
            // It is made, or taken away, once all is there.
            if which & 4 != 0 {
                d.initials.entry(n).or_default().wanted = true;
            } else if let Some(i) = d.initials.get_mut(&n) {
                i.wanted = false;
            }
        }
        // Unlike before and after, the slot is made even without generated
        // content. A universal rule cannot make it on any other element.
        let details = crate::css::lays::DETAILS;
        let slot = which & details != 0 && page(self.vm).dom.is_html(n, &local_name!("details"));
        let extras = [(0usize, 1u8), (1, 2), (3, 16), (4, 32)];
        let inside = [(DETAILS, details), (SLOT_BEFORE, 0), (SLOT_AFTER, 0)];
        let nested = if slot { inside.as_slice() } else { &[] };
        for (i, bit) in extras.into_iter().chain(nested.iter().copied()) {
            let had = self.b.rec(n).and_then(|r| r.made()[i]);
            let dress = if had.is_none() && !self.b.held.has_room_for_looks() {
                None
            } else if i > DETAILS {
                // Inherit from the slot, including when it has display:contents.
                let parent = self.b.rec(n).and_then(|r| r.more.as_ref()?.details.clone());
                parent
                    .filter(|d| d.shows != Shows::None && !d.look.skips_contents)
                    .filter(|_| cascade::styled_part(self.vm, n, EXTRAS[i]).is_some())
                    .and_then(|d| self.dress_made(n, i, &d))
            } else if which & bit != 0 {
                self.dress_made(n, i, outer)
            } else {
                None
            };
            let Some(d) = self.doc_of(n) else { return };
            let id = match (dress, had) {
                (None, None) => None,
                (None, Some(id)) => {
                    d.remove(id);
                    None
                }
                (Some((dress, text, kind)), had) => {
                    if dress.item && lists::has_numbers(&dress.list.kind) {
                        // It takes a number from those that come after it.
                        d.numbers.get_or_insert_with(QuickMap::default);
                    }
                    let id = match had {
                        Some(id) => {
                            d.flow.set_look(id, dress.look.clone());
                            d.flow.set_kind(id, kind);
                            id
                        }
                        None => d.add(kind, dress.look.clone(), (n, code_of(i))),
                    };
                    d.made.insert(id, dress.clone());
                    if let Some(text) = text {
                        self.own_text(n, id, &text, &dress);
                    }
                    Some(id)
                }
            };
            self.b.rec_mut(n).make(i, id);
        }
        let list = &outer.list;
        let is_item = outer.item && outer.shows == Shows::Box;
        let sign = (is_item && which & 8 != 0).then(|| self.sign(n, outer));
        let marks = is_item && lists::is_inside(outer);
        let text = match sign.as_ref().map(|s| &s.says) {
            _ if !marks => None,
            Some(lists::Says::Text(t)) => Some(t.clone()),
            Some(lists::Says::Nothing) => None,
            _ => lists::mark(self.vm, n, &list.kind),
        };
        let dress = match &sign {
            Some(s) => Some(s.dress.clone()),
            None if text.is_some() => Some(lists::dress(self.vm, None, outer)),
            None => None,
        };
        let had = self.b.rec(n).and_then(|r| r.made()[2]);
        let Some(d) = self.doc_of(n) else { return };
        match sign {
            Some(s) => _ = d.signs.insert(n, s),
            None => _ = d.signs.remove(&n),
        }
        if which & 8 == 0 && !self.b.counted.is_empty() {
            self.b.counted.remove(&(n, 2));
        }
        let Some(d) = self.doc_of(n) else { return };
        let id = match (text.zip(dress), had) {
            (None, None) => None,
            (None, Some(id)) => {
                d.remove(id);
                None
            }
            (Some((t, dress)), had) => {
                let look = dress.look.clone();
                let id = match had {
                    Some(id) => {
                        d.flow.set_look(id, look);
                        id
                    }
                    None => d.add(Kind::Box, look, (n, 3)),
                };
                self.own_text(n, id, &t, &dress);
                Some(id)
            }
        };
        self.b.rec_mut(n).make(2, id);
    }
    /// The mark of an item that has styles of its own.
    fn sign(&mut self, n: NodeId, outer: &Rc<Dress>) -> lists::Sign {
        let which = beside(self.vm, 2);
        let rules = cascade::moving(self.vm, (n, which));
        let doc = page(self.vm).dom.node(n).doc;
        let mut dress = outer.clone();
        if let Some(mut d) = self.b.docs.remove(&doc) {
            dress = look::dress(
                self.vm,
                &mut d.wardrobe,
                &mut d.flow,
                (n, which),
                Trade::Pseudo,
                &rules,
                Some(outer),
                None,
            );
            self.b.docs.insert(doc, d);
        }
        dress = lists::dress(self.vm, Some((n, which)), &dress);
        self.b.counted.remove(&(n, 2));
        let says = match &*dress.content {
            "" | "normal" => lists::Says::Usual,
            "none" => lists::Says::Nothing,
            t if counters::is_counted(t) => {
                // It is written once all that is before it is there.
                self.b.counted.insert((n, 2), dress.clone());
                lists::Says::Text(String::new())
            }
            t => {
                let dom = &page(self.vm).dom;
                let text = content(dom, n, within(dom, t));
                text.map_or(lists::Says::Usual, |t| lists::Says::Text(bounded(dom, t)))
            }
        };
        lists::Sign { dress, says }
    }
    fn dress_made(
        &mut self,
        n: NodeId,
        i: usize,
        outer: &Rc<Dress>,
    ) -> Option<(Rc<Dress>, Option<String>, Kind)> {
        let which = beside(self.vm, i);
        let rules = cascade::moving(self.vm, (n, which));
        let doc = page(self.vm).dom.node(n).doc;
        let mut d = self.b.docs.remove(&doc)?;
        let dress = look::dress(
            self.vm,
            &mut d.wardrobe,
            &mut d.flow,
            (n, which),
            Trade::Pseudo,
            &rules,
            Some(outer),
            None,
        );
        self.b.docs.insert(doc, d);
        if i == DETAILS {
            self.b.rec_mut(n).more.get_or_insert_default().details = Some(dress.clone());
            return (dress.shows == Shows::Box).then_some((dress, None, Kind::Box));
        }
        if dress.shows == Shows::None {
            return None;
        }
        if dress.anchored && i < 2 {
            self.b.anchored.insert((n, i as u8 + 1));
        }
        if i < 2 && !matches!(&*dress.anchor_name, "" | "none") {
            self.b.named.insert((n, i as u8 + 1));
        }
        let (text, kind) = self.said((n, i as u8), &dress)?;
        Some((dress, text, kind))
    }
    /// What a pseudo-element says by its `content`, and what kind of box that
    /// makes. The number is the one that its counters are noted by.
    fn said(&mut self, at: (NodeId, u8), dress: &Rc<Dress>) -> Option<(Option<String>, Kind)> {
        let n = at.0;
        self.b.counted.remove(&at);
        if let Some(address) = picture_in(&dress.content) {
            if crate::scene::pictures::is_on(self.vm) {
                self.b.pictured.insert(n);
                let kind = sizes::picture_at(self.vm, &address);
                return Some((Some(String::new()), kind));
            }
        } else if let Some(Picture::Gradient(_)) = shown::picture(&dress.content) {
            return Some((Some(String::new()), sizes::any_size()));
        }
        if counters::is_counted(&dress.content) {
            // It is written once all that is before it is there.
            self.b.counted.insert(at, dress.clone());
            return Some((None, Kind::Box));
        }
        let dom = &page(self.vm).dom;
        let text = content(dom, n, within(dom, &dress.content))?;
        let text = bounded(dom, text);
        Some((Some(text), Kind::Box))
    }
    /// The boxes that go right into that of an element, with those of what is
    /// in it but has none itself. Such a one keeps no list: many may be in each
    /// other, and each would have all that is in those further in.
    fn boxes_in(&mut self, top: NodeId) -> Vec<Id> {
        enum One {
            Made(Option<Id>),
            Of(NodeId),
            Begin,
            End(Id),
        }
        let mut slots = Vec::new();
        let dom = &page(self.vm).dom;
        let is_root = |n: NodeId| dom.document_element(dom.node(n).doc) == Some(n);
        let mut out = Vec::new();
        let mut work = vec![One::Of(top)];
        while let Some(one) = work.pop() {
            let n = match one {
                One::Made(id) => {
                    out.extend(id);
                    continue;
                }
                One::Of(n) => n,
                One::Begin => {
                    slots.push(out.len());
                    continue;
                }
                One::End(id) => {
                    let inside = out.split_off(slots.pop().unwrap());
                    if let Some(d) = self.b.docs.get_mut(&dom.node(top).doc) {
                        d.flow.set_kids(id, inside);
                    }
                    out.push(id);
                    continue;
                }
            };
            let Some(r) = self.b.rec(n) else { continue };
            // What scrolls an element stands beside it, and for the outermost
            // one there is no room but in it.
            let own = self.b.parts.get(&n).filter(|_| !self.b.parts.is_empty());
            let own = own.filter(|_| r.id.is_none() || n != top || is_root(n));
            let (before, after) = own.map_or((None, Vec::new()), |o| o.around(r.mode()));
            match r.id {
                Some(id) if n != top => {
                    out.extend(before);
                    out.push(id);
                    out.extend(after);
                }
                _ if r.open => {
                    out.extend(before);
                    work.extend(after.into_iter().rev().map(|i| One::Made(Some(i))));
                    let made = r.made();
                    work.push(One::Made(made[1]));
                    work.push(One::Made(made[4]));
                    let mut kids = boxed_kids(dom, n).into_iter();
                    if made[DETAILS].is_some()
                        || made[SLOT_BEFORE].is_some()
                        || made[SLOT_AFTER].is_some()
                    {
                        // flat_kids has already moved the first summary to
                        // the front. Everything else belongs to the slot.
                        let summary = match kids.as_slice().first() {
                            Some(&k) if dom.is_html(k, &local_name!("summary")) => kids.next(),
                            _ => None,
                        };
                        work.extend(made[DETAILS].map(One::End));
                        work.push(One::Made(made[SLOT_AFTER]));
                        work.extend(kids.rev().map(One::Of));
                        work.push(One::Made(made[SLOT_BEFORE]));
                        if made[DETAILS].is_some() {
                            work.push(One::Begin);
                        }
                        work.extend(summary.map(One::Of));
                    } else {
                        work.extend(kids.rev().map(One::Of));
                    }
                    work.push(One::Made(made[0]));
                    work.push(One::Made(made[3]));
                    work.push(One::Made(made[2]));
                }
                _ => {}
            }
        }
        out
    }
    /// Puts the boxes of what is in an element into its own.
    fn gather(&mut self, n: NodeId) {
        let Some(id) = self.b.rec(n).and_then(|r| r.id) else {
            return;
        };
        let out = self.boxes_in(n);
        if let Some(d) = self.doc_of(n) {
            d.flow.set_kids(id, out);
        }
    }
    fn gather_all(&mut self) {
        self.climbed.clear();
        for n in std::mem::take(&mut self.gathers) {
            if self.b.rec(n).is_some_and(|r| r.open) {
                self.gather(n);
            }
        }
    }
    /// The same when some of them came or went, once all has been looked at.
    fn relist(&mut self, n: NodeId) {
        self.make_new(n);
        if self.b.rec(n).is_some_and(|r| r.id.is_some()) {
            self.gathers.insert(n);
        } else if self.climbed.insert(n) {
            if let Some(up) = self.around(n) {
                self.gather_later(up);
            }
        }
    }
    /// Makes the boxes of what has come into an element.
    fn make_new(&mut self, n: NodeId) {
        if !self.b.rec(n).is_some_and(|r| r.open) {
            return;
        }
        let new: Vec<NodeId> = boxed_kids(&page(self.vm).dom, n)
            .into_iter()
            .filter(|k| self.b.rec(*k).is_none())
            .collect();
        for k in new {
            // All in it is made now, whatever was still to be done there.
            self.b.marks.remove(&k);
            self.build(k, false);
        }
    }
    /// Notes the box that the boxes in an element go into. Many may have
    /// changed in the same one, so the way there is gone only once.
    fn gather_later(&mut self, n: NodeId) {
        let mut at = Some(n);
        while let Some(n) = at {
            let Some(r) = self.b.rec(n).filter(|r| r.open) else {
                return;
            };
            if r.id.is_some() {
                if self.gathers.insert(n) {
                    self.make_new(n);
                }
                return;
            }
            if !self.climbed.insert(n) {
                return;
            }
            self.make_new(n);
            at = self.around(n);
        }
    }
    fn drop_all(&mut self, n: NodeId) {
        if self.b.rec(n).is_some() {
            self.drop_kids(n);
            self.b.forget(n);
        }
    }
    /// Drops the boxes of a node that has come to where nothing is shown, and
    /// of what is in it but in no slot.
    fn drop_hidden(&mut self, n: NodeId) {
        let dom = &page(self.vm).dom;
        let n = dom.shadow(n).map_or(n, |s| s.host);
        if !dom.node(n).connected {
            return;
        }
        self.drop_unslotted(n);
        if self.b.rec(n).is_none() {
            return;
        }
        let dom = &page(self.vm).dom;
        let has_place = self.b.docs.contains_key(&dom.node(n).doc) && has_place(dom, n);
        let up = self.around(n);
        if !has_place || up.is_some_and(|u| !self.b.rec(u).is_some_and(|r| r.open)) {
            self.drop_all(n);
        }
    }
    /// What is beside a shadow tree and in none of its slots does not show, nor
    /// does what stands in a slot for want of anything else once something
    /// came. Nobody finds those from the boxes there will be. A slot that shows
    /// nothing is as good as none: what has come to it was elsewhere before.
    fn drop_unslotted(&mut self, host: NodeId) {
        let dom = &page(self.vm).dom;
        let Some(root) = dom.element(host).and_then(|e| e.shadow) else {
            return;
        };
        let is_open = |n: NodeId| self.b.rec(n).is_some_and(|r| r.open);
        let mut lost: Vec<NodeId> = dom
            .children(host)
            .filter(|&k| self.b.rec(k).is_some() && !dom.assigned_slot(k).is_some_and(is_open))
            .collect();
        let slots: Vec<NodeId> = match dom.shadow(root).map(|s| s.slots) {
            Some(SlotAssignment::Manual) => {
                let all = dom.manual_nodes.keys().copied();
                all.filter(|&s| dom.root(s) == root).collect()
            }
            _ => dom.slot_map(root).order.iter().map(|x| x.1).collect(),
        };
        for s in slots {
            let mut kids = dom.children(s).filter(|&k| self.b.rec(k).is_some());
            if let Some(first) = kids.next().filter(|_| dom.is_given(s)) {
                lost.push(first);
                lost.extend(kids);
            }
        }
        for k in lost {
            self.drop_all(k);
        }
    }
    /// Takes away all boxes within an element.
    fn drop_kids(&mut self, n: NodeId) {
        let mut work = boxed_kids(&page(self.vm).dom, n);
        while let Some(k) = work.pop() {
            if self.b.rec(k).is_some() {
                self.b.forget(k);
                work.extend(boxed_kids(&page(self.vm).dom, k));
            }
        }
        let rec = self.b.rec_mut(n);
        let made = rec.made();
        if let Some(m) = &mut rec.more {
            m.made = [None; EXTRAS.len()];
            m.details = None;
        }
        let id = self.b.rec(n).and_then(|r| r.id);
        if let Some(d) = self.doc_of(n) {
            for m in made.into_iter().flatten() {
                d.remove(m);
            }
            if let Some(id) = id {
                d.flow.set_kids(id, Vec::new());
            }
        }
    }

    // ---- Laying out ----

    fn lay_out_one(&mut self, doc: NodeId) {
        let Some(d) = self.b.docs.get_mut(&doc) else {
            return;
        };
        match self.over.clone().filter(|_| !self.cut) {
            Some(o) => self.cut = !d.flow.lay_out_unless(o, EVERY[1]),
            None if self.cut => {}
            None => d.flow.lay_out(),
        }
        if !self.cut {
            self.place_foreign(doc);
        }
    }
    /// Lays out all documents that are shown, each frame after the page it is
    /// in, since that says how large the frame is.
    fn lay_out(&mut self) {
        self.gather_all();
        if self.all {
            self.b.anew = Some(QuickSet::default());
        }
        if self.cut {
            return;
        }
        let p = page(self.vm);
        let main = p.main_doc();
        let size = [p.options.width as f32, p.options.height as f32];
        self.steer(main);
        self.count(main);
        if self.cut {
            return;
        }
        self.initials(main);
        if let Some(d) = self.b.docs.get_mut(&main) {
            d.flow.set_view(size);
        }
        self.lay_out_one(main);
        self.look_for_faults(main);
        let p = page(self.vm);
        let frames: Vec<NodeId> = crate::frame::documents(p).filter(|d| *d != main).collect();
        // One in a frame comes after the one that frame is in.
        let mut work = frames;
        let mut again = 0;
        while !work.is_empty() && again <= 32 && !self.cut {
            again += 1;
            let mut rest = Vec::new();
            let ahead: QuickSet<NodeId> = work.iter().copied().collect();
            for doc in std::mem::take(&mut work) {
                let p = page(self.vm);
                let Some(f) = crate::frame::frame_of(p, doc) else {
                    continue;
                };
                let own = crate::frame::popup::of(p, f).map(|w| w.place);
                if own.is_none() && !p.dom.node(f).connected {
                    continue;
                }
                let outer = p.dom.node(f).doc;
                if own.is_none() && (ahead.contains(&outer) || !self.b.docs.contains_key(&outer)) {
                    rest.push(doc);
                    continue;
                }
                let view = match own {
                    Some(w) => Some([w.width.into(), w.height.into()]),
                    None => self.b.content_size(p, f),
                };
                let old = view_of(p, doc);
                let Some(view) = view else {
                    if old.is_none() {
                        page(self.vm).part::<Views>().unseen.insert(doc);
                    }
                    if self.b.docs.contains_key(&doc) {
                        // Those without a box of their own know of others.
                        if let Some(r) = page(self.vm).dom.document_element(doc) {
                            self.drop_all(r);
                        }
                        self.b.drop_doc(doc);
                    }
                    continue;
                };
                let is_new = !self.b.docs.contains_key(&doc);
                let waits = self.b.anew.as_mut().is_some_and(|d| d.insert(doc));
                let v = page(self.vm).part::<Views>();
                let is_borrowed = !v.borrowed.is_empty() && v.borrowed.remove(&doc);
                if old != Some(view) || is_borrowed {
                    let is_told = old != Some(view);
                    let p = page(self.vm);
                    let v = p.part::<Views>();
                    v.of.insert(doc, view);
                    let was_unseen = v.unseen.remove(&doc);
                    if v.guessed.remove(&doc).is_some_and(|g| g != view) && v.is_watched {
                        v.has_guessed_wrong = true;
                        p.tasks.draw();
                    }
                    let v = p.part::<Views>();
                    // A window of its own hears of it from whoever sizes it.
                    if is_told
                        && (old.is_some() || was_unseen)
                        && own.is_none()
                        && !v.new.contains(&doc)
                    {
                        v.new.push(doc);
                        p.tasks.draw();
                    }
                    cascade::forget_in(page(self.vm), doc);
                    if let Some(d) = self.b.docs.get_mut(&doc) {
                        d.wardrobe.forget();
                    }
                    self.document(doc, true);
                } else {
                    self.document(doc, waits || is_new);
                }
                self.steer(doc);
                self.count(doc);
                if self.cut {
                    return;
                }
                self.initials(doc);
                if let Some(d) = self.b.docs.get_mut(&doc) {
                    d.flow.set_view(view.map(|x| x as f32));
                }
                self.lay_out_one(doc);
                self.look_for_faults(doc);
                if self.cut {
                    // Those that follow would hear of a wrong size.
                    return;
                }
            }
            work = rest;
        }
    }
}

/// Columns say how wide cells are, and nothing in them is shown. A group of
/// them has its columns, and nothing else either.
fn is_in_columns(outer: &Dress, own: Option<Display>) -> bool {
    match outer.look.display {
        Display::Column => true,
        Display::ColumnGroup => own != Some(Display::Column),
        _ => false,
    }
}

fn trade_of(p: &Page, n: NodeId, up: Option<NodeId>) -> Trade {
    use crate::forms::Type;
    let Some(up) = up else {
        return Trade::Root;
    };
    if crate::popover::in_top_layer(p, n) {
        return Trade::Top;
    }
    let e = p.dom.element(n);
    if e.is_some_and(|e| e.name.ns == ns!(svg) && &*e.name.local == "svg") {
        return Trade::Drawing;
    }
    if p.dom.foreign && foreign::drawing_of(&p.dom, n).is_some() {
        return Trade::Foreign;
    }
    let Some(e) = e.filter(|e| e.name.ns == ns!(html)) else {
        return Trade::Plain;
    };
    let is_old = || {
        let d = p.dom.document(p.dom.node(n).doc);
        d.is_some_and(|d| d.quirks == kobo_dom::Quirks::Quirks)
    };
    match &*e.name.local {
        "body"
            if p.dom
                .parent(up)
                .is_some_and(|d| p.dom.document(d).is_some()) =>
        {
            match is_old() {
                true => Trade::OldBody,
                false => Trade::Body,
            }
        }
        "td" | "th" if is_old() => Trade::OldCell,
        "p" | "pre" | "listing" | "plaintext" | "xmp" if is_old() => Trade::Paragraph,
        "blockquote" | "dir" | "dl" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "menu" | "ol"
        | "ul"
            if is_old() =>
        {
            Trade::Spaced
        }
        "button" => Trade::Button,
        "input" => match crate::forms::input_type(&p.dom, n) {
            Type::Submit | Type::Reset | Type::Button => Trade::Button,
            Type::Checkbox | Type::Radio => Trade::Tick,
            Type::Range => Trade::Slider,
            Type::Color => Trade::Swatch,
            Type::File => Trade::File,
            Type::Image | Type::Hidden => Trade::Thing,
            _ => Trade::Field,
        },
        "select" if crate::picker::is_drawn_by_page(p, n) => Trade::Plain,
        "select" if crate::choice::is_list(&p.dom, n) => Trade::List,
        "select" => Trade::Field,
        "fieldset" => Trade::Fieldset,
        // Elsewhere it is a block like any other.
        "legend"
            if p.dom
                .parent(n)
                .is_some_and(|u| p.dom.is_html(u, &local_name!("fieldset"))) =>
        {
            Trade::Legend
        }
        "audio" | "canvas" | "embed" | "iframe" | "img" | "meter" | "progress" | "textarea"
        | "video" => Trade::Thing,
        "br" | "wbr" => Trade::LineEnd,
        _ if crate::global::own_editable(&p.dom, n).is_some_and(|w| w != "false") => Trade::Written,
        _ => Trade::Plain,
    }
}
/// The same of those that have boxes. Of what is in a drawing only a
/// `foreignObject` has one.
pub(crate) fn boxed_kids(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let is_drawing = |e: &kobo_dom::Element| e.name.ns == ns!(svg) && &*e.name.local == "svg";
    match dom.foreign && dom.element(n).is_some_and(is_drawing) {
        true => foreign::within(dom, n),
        false => flat_kids(dom, n),
    }
}
/// What is laid out in an element: what is in its shadow tree, what goes into
/// a slot, or its own children.
pub(crate) fn flat_kids(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let Some(e) = dom.element(n) else {
        return Vec::new();
    };
    if let Some(s) = e.shadow {
        return dom.children(s).collect();
    }
    if dom.shadows && dom.is_html(n, &local_name!("slot")) {
        let given = dom.assigned_nodes(n);
        if !given.is_empty() {
            return given;
        }
    }
    let mut kids: Vec<NodeId> = dom.children(n).collect();
    if dom.is_html(n, &local_name!("details")) {
        // The summary comes first wherever it is written.
        let summary = |k: &NodeId| dom.is_html(*k, &local_name!("summary"));
        if let Some(i) = kids.iter().position(summary) {
            kids[..=i].rotate_right(1);
        }
    }
    kids
}
/// Whether the element around a node shows it. What is beside a shadow tree
/// needs a slot, and what stands in a slot for want of anything else goes when
/// something comes.
fn has_place(dom: &Dom, n: NodeId) -> bool {
    let Some(up) = dom.parent(n).filter(|_| dom.shadows) else {
        return true;
    };
    match dom.element(up).is_some_and(|e| e.shadow.is_some()) {
        true => dom.assigned_slot(n).is_some(),
        false => !dom.is_html(up, &local_name!("slot")) || !dom.is_given(up),
    }
}
/// The address, where all that is put there is a picture.
pub fn picture_in(t: &str) -> Option<Rc<str>> {
    use kobo_dom::token::Token;
    if !t.starts_with("url(") {
        return None;
    }
    let toks = crate::css::value::tokens(t);
    if let Token::Url(u) = &toks.first()?.t {
        return Some((&**u).into());
    }
    let mut cur = crate::css::value::Cur::new(&toks);
    match cur.enter()?.next()? {
        Token::Str(s) => Some((&**s).into()),
        _ => None,
    }
}
/// What `attr()` stands for.
fn attribute(dom: &Dom, n: NodeId, args: &crate::css::value::Cur) -> String {
    let Some(a) = args.word() else {
        return String::new();
    };
    let v = dom.attr(n, &LocalName::from(a.as_str()));
    v.map_or(String::new(), |t| t.to_str().to_string())
}
/// The text of a `content`; `None` when there is no box for it.
/// So many letters may be put before or after each element. A rule needs only
/// a few to say it of all elements there are, so the more there are, the fewer
/// letters each of them gets.
fn most_made(dom: &Dom) -> usize {
    (MADE / dom.size().next_power_of_two()).max(200)
}
const MADE: usize = 1 << 22;
/// The text a style gives for that, unless nobody could read what comes of it.
fn within<'a>(dom: &Dom, t: &'a str) -> &'a str {
    match t.len() > 8 * most_made(dom) {
        true => "",
        false => t,
    }
}
fn bounded(dom: &Dom, mut text: String) -> String {
    if let Some((at, _)) = text.char_indices().nth(most_made(dom)) {
        text.truncate(at);
    }
    text
}
fn content(dom: &Dom, n: NodeId, t: &str) -> Option<String> {
    use kobo_dom::token::Token;
    if matches!(t, "none" | "normal" | "") {
        return None;
    }
    let toks = crate::css::value::tokens(t);
    let mut cur = crate::css::value::Cur::new(&toks);
    let mut out = String::new();
    while !cur.done() {
        if let Some(name) = cur.function() {
            let Some(inner) = cur.enter() else { break };
            if name == "attr" {
                out += &attribute(dom, n, &inner);
            }
            continue;
        }
        match cur.next() {
            Some(Token::Str(s)) => out += s,
            // What follows is only to be read aloud.
            Some(Token::Delim('/')) => break,
            _ => {}
        }
    }
    Some(out)
}
