//! What styles an element has: which rules are for it, which of their values
//! win, and what those come to.
//!
//! Nothing is worked out before it is asked for. An element's rules are found
//! once, its values one by one. [`super::matching`] finds the rules, and what
//! a change makes of them.

use super::color::{self, Around, Rgba, BLACK};
use super::compute;
use super::containers;
use super::customs::{Customs, Known};
use super::decl::{self, Decl, Name, Val};
use super::fill::{self, fill, Filled, Look, Stop};
use super::grammar::WIDE;
use super::index::{self, Bloom, Index, Tree};
use super::lays;
use super::matching::{
    customs_in, fresh, groups, rules_of, Asks, Group, Hit, Kept, Owed, Question, Shared,
};
use super::matching::{Moves, Source, LAYS, LINES, OWN, SLOW};
use super::motion::Going;
use super::objects::SharedBlock;
use super::props::{self, Prop};
use super::registry::{Is, Registered};
use super::rules::{Rule, Sheet, What};
use super::value::{Env, Letters};
use crate::global::Way;
use crate::page::{page, Page, Part};
use crate::ui::Touched;
use kobo_dom::select::PseudoElement;
use kobo_dom::{local_name, ns, Dom, NodeId};
use kobo_flow::style::{Font, FontDetails, Letters as Kind};
use kobo_flow::Fonts;
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::Vm;
use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};

/// An element, or one of its pseudo-elements by a number.
pub type Key = (NodeId, u16);

/// What orders two declarations; the greater wins.
type Weight = (bool, u8, i8, bool, u32, u32, u32, (u32, u32), u32);

/// What of an element its other values and its children build on.
#[derive(Clone)]
pub struct Base {
    pub env: Env,
    pub color: Rgba,
    pub dark: bool,
    pub mode: Mode,
    pub weight: f64,
    /// How many times as large as usual all is, by `zoom` here and around it.
    pub zoom: f64,
    lines: LineHeight,
    family: Rc<str>,
    size: Size,
    /// How deep it stands in the scripts of a formula, and whether that has
    /// little room.
    pub depth: i32,
    pub compact: bool,
    adjust: Adjust,
}
/// Which letters are to be how high, by `font-size-adjust`. Lengths that are
/// told in letters are of those that are shown.
type Adjust = Option<(Kind, f32)>;
/// One that goes by the font itself changes nothing about its first face.
fn adjust(t: &str) -> Adjust {
    let (kind, share) = match t.split_once(' ') {
        Some(("ex-height", share)) => (Kind::Small, share),
        Some(("cap-height", share)) => (Kind::Capital, share),
        Some(_) => return None,
        None => (Kind::Small, t),
    };
    Some((kind, share.parse().ok()?))
}
/// Normal uses the font's own metrics, a number follows the element's
/// font size, and a length is inherited at its computed size.
#[derive(Clone, Copy, PartialEq)]
enum LineHeight {
    Normal,
    Number(f64),
    Length,
}

struct OwnFont {
    depth: i32,
    compact: bool,
    family: Rc<str>,
    weight: f64,
    size: Size,
    zoom: f64,
    adjust: Adjust,
}
/// How the size of a font was told.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Size {
    /// By a word such as `medium`, of which this is the number.
    Word(usize),
    /// As a share of one that was told by a word.
    Share,
    /// As a length.
    Fixed,
}
/// Which way lines and letters go.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Mode {
    pub vertical: bool,
    /// Lines begin at the right, for vertical ones.
    pub block_from_far: bool,
    /// Letters go from the bottom up.
    pub upward: bool,
    pub right_to_left: bool,
    /// Letters in vertical lines are not turned, whatever their script.
    pub upright: bool,
}

/// What the values of an element, or of a pseudo-element, come to, as far as
/// somebody asked. Elements side by side for which the same rules count share
/// one of these, and so do those in them.
#[derive(Default)]
pub struct Done {
    group: Rc<Group>,
    customs: RefCell<Option<Rc<Customs>>>,
    base: OnceCell<Rc<Base>>,
    /// Whether the size of its font, or how high its lines are, was said to
    /// hang on itself. Then it is as if nothing were said of that.
    circles: Cell<[bool; 2]>,
    /// By the number of the longhand.
    values: RefCell<Vec<(u16, Rc<str>)>>,
    /// Those of what is right within, by the rules and the pseudo-element.
    within: RefCell<QuickMap<usize, Vec<(u16, Weak<Done>)>>>,
}
impl Done {
    fn customs(&self) -> Option<Rc<Customs>> {
        self.customs.borrow().clone()
    }
    fn value(&self, p: u16) -> Option<Rc<str>> {
        let all = self.values.borrow();
        let at = all.binary_search_by_key(&p, |v| v.0).ok()?;
        Some(all[at].1.clone())
    }
    fn keep(&self, p: u16, v: Rc<str>) {
        let mut all = self.values.borrow_mut();
        match all.binary_search_by_key(&p, |v| v.0) {
            Ok(at) => all[at].1 = v,
            Err(at) => all.insert(at, (p, v)),
        }
    }
    /// The one for what is within and has these rules.
    fn one_within(&self, group: &Rc<Group>, which: u16) -> Rc<Done> {
        let mut all = self.within.borrow_mut();
        let of = Rc::as_ptr(group) as usize;
        if all.len() >= 64 && all.len().is_power_of_two() && !all.contains_key(&of) {
            all.retain(|_, l| {
                l.retain(|d| d.1.strong_count() > 0);
                !l.is_empty()
            });
        }
        let list = all.entry(of).or_default();
        let old = list.iter().find(|d| d.0 == which);
        if let Some(d) = old.and_then(|d| d.1.upgrade()) {
            return d;
        }
        let d = Rc::new(Done {
            group: group.clone(),
            ..Done::default()
        });
        list.retain(|d| d.0 != which);
        list.push((which, Rc::downgrade(&d)));
        d
    }
}

type Alike = (*const Group, Option<*const Customs>);
type OfAlike = (Rc<Group>, Option<Rc<Customs>>, Rc<Known>);
/// See the fields; most of them are the business of [`super::matching`].
#[derive(Default)]
pub struct Styles {
    /// See [`first_letters`].
    first_letters: Option<Letters>,
    /// What is drawn by lot in this page, by what it is drawn for.
    lots: std::hash::RandomState,
    /// The tree, the states, the sheets and the window these are for.
    pub(super) of: (u64, u64, u64, u32, u32),
    /// [`Page::ticks`] at that time.
    pub(super) ticks: [u64; 2],
    /// See [`sheets::Sheets::whole`].
    pub(super) whole: u64,
    /// The rules of each document and shadow tree.
    pub(super) trees: QuickMap<NodeId, Tree>,
    pub(super) usual: Option<Rc<Index>>,
    pub(super) in_quirks: Option<Rc<Index>>,
    /// Those for the buttons and marks that scroll something.
    pub(super) steering: Option<Rc<Index>>,
    /// Rules for single sites, by their numbers in [`crate::mending`].
    pub(super) mended: Vec<(usize, Rc<Index>)>,
    /// What is known of the elements that are in a document.
    pub(super) kept: QuickMap<NodeId, Kept>,
    /// The same of others, which any change forgets.
    pub(super) loose: QuickMap<NodeId, Kept>,
    pub(super) shared: Shared,
    /// Controls to choose by that a page draws itself.
    pub(super) based: super::based::Based,
    /// Blocks made of attributes, by what is in them.
    pub(super) hints: QuickMap<u64, Vec<SharedBlock>>,
    /// Elements whose direction hangs on the text in them, with what it was.
    pub(super) by_text: QuickMap<NodeId, Way>,
    /// Elements for which there are rules that ask a container, whether the
    /// answer was the right one or not, and those whose animations go by custom
    /// properties. Their rules hang on values from further out. Where it is only
    /// the animations, with the marks of the properties they went by.
    pub(super) asking: QuickMap<NodeId, Option<Moves>>,
    /// Somebody asked for values while rules were still being given out, and
    /// what is further out may not have had all of its own by then.
    pub(super) asked_early: bool,
    /// An element may be a container, which only the layout tells for sure.
    contains: bool,
    /// See [`has_met_told`].
    met_told: bool,
    /// Some sheets say from where elements come into view.
    pub(super) has_starting: bool,
    /// Rules of this page ask about scroll buttons, markers or their targets.
    pub(super) has_steering: bool,
    /// The elements the person points at or that have the focus.
    pub(super) touched: Option<Rc<Touched>>,
    /// The same as it was when all answers that hang on it alone were given.
    pub(super) answered: Option<Rc<Touched>>,
    pub(super) blooms: RefCell<QuickMap<NodeId, Bloom>>,
    /// The marks of the element asked for last.
    pub(super) marked: Cell<Option<(NodeId, u64)>>,
    pub(super) asks: Asks,
    /// Custom properties by the rules they are from and what is further out.
    /// Both are held, so that no others get their places.
    pub(super) alike: QuickMap<Alike, (OfAlike, Rc<Customs>)>,
    /// The same for elements that differ further out in what does not matter.
    pub(super) made: QuickMap<*const Group, Made>,
    /// See [`read_filled`].
    read: HashMap<(Prop, String), Option<Rc<decl::Set>>>,
    /// See [`put_in`]. By the property and the place of the text.
    put_in: QuickMap<(Prop, *const u8), PutIn>,
    /// Some element has values that hang on more than what is further out, see
    /// [`OWN`].
    pub(super) personal: bool,
    /// The children of one element, each with its place among the others, as
    /// the tree was then.
    places: Option<(NodeId, u64, QuickMap<NodeId, u32>)>,
    /// Work that a script was ended in.
    pub(super) owed: Option<Owed>,
    /// Set while somebody looks at the page as it was a moment ago.
    pub(super) glance: Option<Glance>,
    pub(super) questions: Option<Rc<QuickMap<usize, Question>>>,
    /// What lies over the page.
    pub(super) top: Vec<NodeId>,
    /// Elements that may be laid out otherwise since that was asked last.
    /// `None` is for all of them.
    pub(super) turned: Option<Vec<NodeId>>,
    /// The properties with a type that a document knows.
    known: QuickMap<NodeId, Rc<Known>>,
    pub(super) shown: QuickMap<NodeId, bool>,
    pub(super) styled: Option<(NodeId, bool)>,
    pub(super) pseudos: Vec<Rc<PseudoElement>>,
    /// Properties that scripts have registered.
    pub registered: Vec<Registered>,
    /// What tells how large letters are.
    fonts: Option<Rc<dyn Fonts>>,
}
impl Part for Styles {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    /// Only the rules, which a page of many components may have many times. The
    /// rest goes with the nodes, and is counted there.
    fn weigh(&self) -> usize {
        let mut seen: HashSet<*const index::Index> = HashSet::new();
        let runs = self.trees.values().flat_map(|t| &t.runs);
        { runs }
            .filter(|r| seen.insert(Rc::as_ptr(r)))
            .map(|r| r.weigh())
            .sum()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.trees.retain(|n, _| !gone(*n));
        self.questions = None;
        self.kept.retain(|n, _| !gone(*n));
        self.asks.retain(|n| !gone(n));
        self.based.freed(gone);
        if let Some(o) = &mut self.owed {
            o.freed(gone);
        }
        self.known.retain(|n, _| !gone(*n));
        self.by_text.retain(|n, _| !gone(*n));
        self.asking.retain(|n, _| !gone(*n));
        self.top.retain(|n| !gone(*n));
        if let Some(t) = &mut self.turned {
            t.retain(|n| !gone(*n));
        }
        self.loose.clear();
        self.touched = None;
        self.alike.clear();
        self.made.clear();
        self.blooms.get_mut().clear();
        self.marked.set(None);
        self.shown.clear();
        self.styled = None;
    }
}
/// More elements than this that have to be laid out anew need no list.
const TURNED: usize = 1 << 15;
impl Styles {
    /// The rules of another tree of nodes that is under the same sheets.
    pub(super) fn tree_for(&self, sheets: &[Rc<Sheet>], size: (f64, f64)) -> Option<index::Tree> {
        let mut all = self.trees.values();
        all.find_map(|t| t.for_another(sheets, size))
    }
    /// Forgets everything about elements.
    pub(super) fn forget(&mut self) {
        self.kept.clear();
        self.loose.clear();
        self.shared = Shared::default();
        self.based.forget();
        self.hints.clear();
        self.by_text.clear();
        self.asking.clear();
        self.blooms.get_mut().clear();
        self.marked.set(None);
        self.asks.clear();
        self.answered = None;
        self.touched = None;
        self.alike.clear();
        self.made.clear();
        self.owed = None;
        self.questions = None;
        self.known.clear();
        self.shown.clear();
        self.styled = None;
        self.turned = None;
    }
    /// Notes that an element may be laid out otherwise.
    pub(super) fn turn(&mut self, n: NodeId) {
        if let Some(all) = &mut self.turned {
            all.push(n);
            if all.len() > TURNED {
                self.turned = None;
            }
        }
    }
    pub(super) fn done_of(&self, k: Key) -> Option<&Rc<Done>> {
        let kept = self.kept.get(&k.0).or_else(|| self.loose.get(&k.0))?;
        kept.done.iter().find(|d| d.0 == k.1).map(|d| &d.1)
    }
    fn customs_of(&self, k: Key) -> Option<Rc<Customs>> {
        self.done_of(k)?.customs()
    }
    fn base_of(&self, k: Key) -> Option<Rc<Base>> {
        self.done_of(k)?.base.get().cloned()
    }
}
/// Those of the version the styles are for.
pub(super) fn touched(vm: &mut Vm) -> Rc<Touched> {
    if let Some(t) = &styles(vm).touched {
        return t.clone();
    }
    let t = Rc::new(Touched::of(page(vm)));
    styles(vm).touched = Some(t.clone());
    t
}
pub fn styles(vm: &mut Vm) -> &mut Styles {
    page(vm).part::<Styles>()
}

// ---- Which rules are for an element ----

/// The number of a pseudo-element, given out as they are met.
pub fn pseudo(vm: &mut Vm, p: &Rc<PseudoElement>) -> u16 {
    index::number(&mut styles(vm).pseudos, p)
}
pub fn pseudo_name(vm: &mut Vm, i: u16) -> Option<Rc<PseudoElement>> {
    let i = usize::from(i).checked_sub(1)?;
    styles(vm).pseudos.get(i).cloned()
}
/// The key of a pseudo-element that some rule is about, for one element.
pub fn styled_part(vm: &mut Vm, n: NodeId, name: &str) -> Option<Key> {
    fresh(vm);
    // On most pages no sheet speaks of it at all.
    let all = &styles(vm).pseudos;
    let i = all
        .iter()
        .position(|p| &*p.name == name && p.arg.is_none())?;
    let k = (n, u16::try_from(i + 1).ok()?);
    let is_there = groups(vm, n).iter().any(|g| g.0 == k.1);
    is_there.then_some(k)
}
fn group(vm: &mut Vm, k: Key) -> Rc<Group> {
    group_in(&groups(vm, k.0), k.1)
}
fn group_in(all: &[(u16, Rc<Group>)], which: u16) -> Rc<Group> {
    let own = all.iter().find(|g| g.0 == which);
    own.map_or_else(no_rules, |g| g.1.clone())
}
fn no_rules() -> Rc<Group> {
    thread_local! {
        static NONE: Rc<Group> = Rc::default();
    }
    NONE.with(Rc::clone)
}
/// The place for the values of an element. Those further out have theirs then
/// too.
/// What an element has its values from. It is another one as soon as any of
/// them may be another.
pub fn held(vm: &mut Vm, k: Key) -> Rc<Done> {
    fresh(vm);
    done(vm, k)
}
/// The same if nothing has happened to it since somebody asked.
pub fn held_already(vm: &mut Vm, k: Key) -> Option<Rc<Done>> {
    fresh(vm);
    styles(vm).done_of(k).cloned()
}
/// The rules of an element and the marks of its custom properties. `None` where
/// a script may write into one of the rules without another taking its place.
pub fn ruled_by(vm: &mut Vm, k: Key) -> Option<(Rc<dyn Any>, [u128; 2])> {
    let group = done(vm, k).group.clone();
    let is_open = |h: &Hit| matches!(h.source, Source::Inline(_));
    if group.marks() & OWN != 0 || group.hits.iter().any(is_open) {
        return None;
    }
    let marks = customs(vm, k).marks();
    Some((group, marks))
}
/// All that the animations of an element in the tree of a document go by: its
/// rules, by their place, the marks of the custom properties they go by, the
/// document and the sheets.
pub type Looks = (usize, [u128; 2], NodeId, (u64, u32, u32));
/// Those of an element, and its rules to be held as long as anybody remembers
/// their place. `None` where there is more to it.
pub fn looks_of(vm: &mut Vm, k: Key) -> Option<(Looks, Rc<dyn Any>)> {
    let dom = &page(vm).dom;
    let root = dom.root(k.0);
    // In and around a shadow tree keyframes come from more than one place.
    if dom.shadow(root).is_some() || dom.element(k.0).is_some_and(|e| e.shadow.is_some()) {
        return None;
    }
    let rules = done(vm, k).group.clone();
    if rules.moves_freely() || rules.marks() & OWN != 0 {
        return None;
    }
    // Pages turn properties on the outermost element all the time that no
    // animation goes by.
    let all = customs(vm, k);
    let marks = rules
        .goes_by()
        .map_or_else(|| all.marks(), |names| all.marks_of(names));
    let place = Rc::as_ptr(&rules).cast::<u8>() as usize;
    let of = styles(vm).of;
    Some(((place, marks, root, (of.2, of.3, of.4)), rules))
}
/// Whether an element has this longhand from the one around it.
pub fn is_taken_over(vm: &mut Vm, k: Key, p: u16) -> bool {
    matches!(raw(vm, k, p), Raw::Inherit)
}
fn done(vm: &mut Vm, k: Key) -> Rc<Done> {
    if let Some(d) = styles(vm).done_of(k) {
        return d.clone();
    }
    let mut last = None;
    for k in line(vm, k, |s, k| s.done_of(*k).is_some()) {
        let group = group(vm, k);
        // So that `was_named` knows of them, also where nothing is asked.
        if group.names().has(contains()) {
            styles(vm).contains = true;
        }
        let up = above(vm, k);
        let outer = up.and_then(|u| styles(vm).done_of(u).cloned());
        let own = outer.filter(|_| may_share(vm, k, &group));
        let d = match own {
            Some(o) => o.one_within(&group, k.1),
            None => Rc::new(Done {
                group,
                ..Done::default()
            }),
        };
        let connected = page(vm).dom.node(k.0).connected;
        if let Some(kept) = styles(vm).kept_of(connected).get_mut(&k.0) {
            kept.done.push((k.1, d.clone()));
        }
        last = Some(d);
    }
    last.unwrap_or_default()
}
fn contains() -> u16 {
    thread_local! {
        static ID: u16 = props::id("container-type");
    }
    ID.with(|p| *p)
}
/// Whether all that has the same rules in the same place has the same values:
/// not what lies over the page, nor what closed `details` leave out, nor what
/// may be a container, whose size is its own.
fn may_share(vm: &mut Vm, k: Key, group: &Group) -> bool {
    if group.marks() & OWN != 0 {
        styles(vm).personal = true;
        return false;
    }
    if k.1 != 0 {
        return true;
    }
    if group.names().has(contains()) {
        return false;
    }
    let p = page(vm);
    let up = p.dom.parent(k.0);
    let in_details = up.is_some_and(|u| p.dom.is_html(u, &local_name!("details")));
    !in_details && !crate::popover::in_top_layer(p, k.0) && !is_form_in_table(&p.dom, k.0)
}
/// Whether this is a form that stands between the parts of a table, where the
/// text of a page can put one. It takes no room there, whatever styles say.
pub(super) fn is_form_in_table(dom: &Dom, n: NodeId) -> bool {
    let is_part = |u: NodeId| {
        let tag = dom.local(u);
        tag.is_some_and(|t| matches!(&**t, "table" | "thead" | "tbody" | "tfoot" | "tr"))
    };
    dom.is_html(n, &local_name!("form")) && dom.is_html_doc(n) && dom.parent(n).is_some_and(is_part)
}

// ---- What hides an element ----

/// It or what is in it is not shown at all, it is placed on its own, it may be
/// cut off to next to nothing.
const GONE: u8 = 1;
const PLACED: u8 = 2;
const CUT: u8 = 4;

/// What declarations may do to keep an element from being seen. Those whose
/// value is only known at the element may do anything.
pub(super) fn hiding(b: &decl::Block) -> u8 {
    let mut out = 0;
    for d in &b.list {
        let Name::Long(p) = d.name else { continue };
        let what = match props::long(p).name {
            "display" | "visibility" => GONE,
            "position" => PLACED,
            "clip" | "clip-path" | "width" | "height" | "inline-size" | "block-size" => CUT,
            _ => continue,
        };
        let harmless = match &d.val {
            Val::Text(t) if WIDE.iter().any(|w| **w == **t) => false,
            Val::Text(t) => match what {
                GONE => !matches!(&**t, "none" | "hidden"),
                PLACED => !matches!(&**t, "absolute" | "fixed"),
                _ => {
                    let other = |unit: &str| {
                        let number = t.strip_suffix(unit).and_then(|n| n.parse::<f64>().ok());
                        number.is_some_and(|n| n != 1.0)
                    };
                    &**t == "auto" || &**t == "none" || other("px") || other("%")
                }
            },
            _ => false,
        };
        if !harmless {
            out |= what;
        }
    }
    out
}
/// Whether an element, whose parent is shown, may be hidden: `false` where no
/// declaration for it does that. This needs none of its values.
pub fn may_be_hidden(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    let all = group(vm, (n, 0)).marks();
    all & GONE != 0 || all & (PLACED | CUT) == PLACED | CUT
}

// ---- What the layout has to know ----

/// The rules for an element that have a say in its layout.
pub struct Moving {
    group: Rc<Group>,
    /// See [`lays::made_by`].
    pub made: u8,
}
impl Moving {
    /// Whether another element with the same rules, or this one tomorrow, may
    /// look different.
    pub fn is_personal(&self) -> bool {
        self.group.marks() & OWN != 0
    }
    /// See [`Group::key`].
    pub fn key(&self, more: u64) -> u64 {
        let mut h = DefaultHasher::new();
        (more, self.group.key()).hash(&mut h);
        h.finish()
    }
    /// See [`Group::moving`].
    pub fn names(&self) -> (Rc<[u16]>, bool) {
        self.group.moving()
    }
}
pub fn moving(vm: &mut Vm, k: Key) -> Moving {
    fresh(vm);
    let all = groups(vm, k.0);
    let mut made = 0;
    for (which, g) in all.iter() {
        if *which != k.1 && g.marks() & LAYS != 0 {
            let name = pseudo_name(vm, *which);
            made |= lays::made_by(name.as_ref());
        }
    }
    Moving {
        group: group_in(&all, k.1),
        made,
    }
}
/// The elements whose rules that move boxes are others since this was asked
/// last. `None` is for all of them.
pub fn turned(vm: &mut Vm) -> Option<Vec<NodeId>> {
    fresh(vm);
    styles(vm).turned.replace(Vec::new())
}
/// The `@font-face` rules in force in a document.
pub fn faces(vm: &mut Vm, doc: NodeId) -> Vec<Rc<Rule>> {
    fresh(vm);
    let all = rules_of(vm, doc);
    let mut all: Vec<(u32, Rc<Rule>)> = all
        .iter()
        .flat_map(|ix| ix.faces.iter().map(|(l, r)| (ix.rank(*l), r.clone())))
        .collect();
    all.sort_by_key(|r| r.0);
    all.into_iter().map(|r| r.1).collect()
}
/// The `@font-feature-values` rules in force in a document.
pub fn font_features(vm: &mut Vm, doc: NodeId) -> Vec<Rc<Rule>> {
    let all = rules_of(vm, doc);
    all.iter()
        .flat_map(|r| r.features.iter().cloned())
        .collect()
}
/// What a passing into another page or out of one is about, by the
/// `@view-transition` rule that counts in a document. `None` where that does not
/// ask for one.
pub fn passes(vm: &mut Vm, doc: NodeId) -> Option<Vec<String>> {
    fresh(vm);
    let all = rules_of(vm, doc);
    let rule = index::ruling(&all, |r| Some(&r.passing))?;
    let What::ViewTransition(body) = &rule.what else {
        return None;
    };
    let asks = body.get().value("navigation") == "auto";
    asks.then(|| super::views::types_of(body))
}
/// The `@position-try` rule with a name that is in force in the first of some
/// trees that has one.
pub fn position_try(vm: &mut Vm, trees: &[NodeId], name: &str) -> Option<Rc<Rule>> {
    fresh(vm);
    trees.iter().find_map(|tree| {
        let all = rules_of(vm, *tree);
        index::ruling(&all, |r| r.tries.get(name))
    })
}
/// The tree in which the last word on a property was said, and those around it:
/// a name in its value is looked for there.
pub fn said_in(vm: &mut Vm, k: Key, name: &str) -> Vec<NodeId> {
    let own = page(vm).dom.root(k.0);
    let said = match page(vm).dom.shadow(own).is_some()
        || page(vm)
            .dom
            .element(k.0)
            .is_some_and(|e| e.shadow.is_some())
        || page(vm).dom.assigned_slot(k.0).is_some()
    {
        true => {
            fresh(vm);
            let names = same_side(vm, k, props::id(name));
            found(&group(vm, k).hits, &names).pop()
        }
        false => None,
    };
    let tree = match said.map(|f| f.source) {
        Some(Source::Rule(run, _)) => super::matching::tree_with(vm, k.0, &run),
        _ => None,
    };
    super::matching::outward(vm, tree.unwrap_or(own))
}
/// The tree of the rule that has the last word on a longhand, as far as a rule
/// of a tree has. It may be asked while rules are still being given out.
pub(super) fn told_in(vm: &mut Vm, k: Key, name: &str) -> Option<NodeId> {
    let names = same_side(vm, k, props::id(name));
    match found(&group(vm, k).hits, &names).pop()?.source {
        Source::Rule(run, _) => super::matching::tree_with(vm, k.0, &run),
        _ => None,
    }
}
/// Whether what a longhand is told from outside of all rules is not heard: it is
/// said to be important, or something moves it.
pub fn is_held(vm: &mut Vm, k: Key, name: &str) -> bool {
    fresh(vm);
    let names = same_side(vm, k, props::id(name));
    let all = found(&group(vm, k).hits, &names);
    all.last().is_some_and(|f| f.weight.0 || f.weight.1 > 1)
}
/// The `@counter-style` rule with a name that is in force in a document.
pub fn counter_style(vm: &mut Vm, doc: NodeId, name: &str) -> Option<Rc<Rule>> {
    let all = rules_of(vm, doc);
    index::ruling(&all, |r| r.counts.get(name))
}
/// The number of what the sheets and the window are now.
pub fn sheets_now(vm: &mut Vm) -> (u64, u32, u32) {
    fresh(vm);
    let of = styles(vm).of;
    (of.2, of.3, of.4)
}
/// Everything is worked out anew.
#[cfg(test)]
pub fn forget_all(vm: &mut Vm) {
    styles(vm).forget();
}
/// Works everything about one document out anew, as after its frame has
/// another size: rules for such a window hold in there, and lengths may be
/// shares of it. Tells which elements it knew of.
pub fn forget_in(p: &mut Page, doc: NodeId) -> Vec<NodeId> {
    let dom = &p.dom;
    let Some(s) = p.part_ref::<Styles>() else {
        return Vec::new();
    };
    let is_in = |n: &&NodeId| dom.node(**n).doc == doc;
    let trees: Vec<NodeId> = s.trees.keys().filter(is_in).copied().collect();
    let known = s.kept.keys().chain(s.loose.keys());
    let all: Vec<NodeId> = known.filter(is_in).copied().collect();
    let s = p.part::<Styles>();
    for r in &trees {
        s.trees.remove(r);
    }
    s.known.remove(&doc);
    for n in &all {
        s.kept.remove(n);
        s.loose.remove(n);
        s.by_text.remove(n);
        s.asking.remove(n);
        s.shown.remove(n);
    }
    let gone: QuickSet<NodeId> = all.iter().copied().collect();
    s.asks.retain(|n| !gone.contains(&n));
    s.questions = None;
    s.styled = None;
    all
}
/// Lengths in the size of letters go by these fonts.
pub fn measure_by(p: &mut Page, fonts: Option<Rc<dyn Fonts>>) {
    let s = p.part::<Styles>();
    (s.fonts, s.first_letters) = (fonts, None);
    forget_values(p);
}
/// Those of the font that a page has before it says anything of one, which is
/// what queries about the window go by.
pub(super) fn first_letters(vm: &mut Vm) -> Letters {
    if let Some(known) = styles(vm).first_letters {
        return known;
    }
    let family = props::long(props::id("font-family")).initial;
    let (letters, _) = font_units(vm, family, 400.0, 16.0, None, false);
    styles(vm).first_letters = Some(letters);
    letters
}
fn font_units(
    vm: &mut Vm,
    family: &str,
    weight: f64,
    size: f64,
    adjust: Adjust,
    is_standing: bool,
) -> (Letters, f64) {
    let Some(fonts) = styles(vm).fonts.as_ref() else {
        return (Letters::default(), size * USUAL);
    };
    let font = Font {
        family: family.to_ascii_lowercase().into(),
        weight: weight as f32,
        size: size as f32,
        details: adjust.map(|(kind, share)| {
            Rc::new(FontDetails {
                adjust: Some((kind, Some(share))),
                ..FontDetails::default()
            })
        }),
        ..Font::default()
    };
    let letters = fonts.letters(&font).map(|values| {
        let [ex, ch, cap] = values.map(|x| (f64::from(x) * 1e6).round() / 1e6);
        Letters { ex, ch, cap }
    });
    // Fonts that do not say how large their letters are can still measure one.
    let mut letters = letters.unwrap_or_else(|| Letters {
        ch: match size > 0.0 {
            true => f64::from(fonts.width(&font, "0")) / size,
            false => Letters::default().ch,
        },
        ..Letters::default()
    });
    let m = fonts.metrics(&font);
    if is_standing && size > 0.0 {
        // A zero that stands on a line takes as much of it as it is high.
        letters.ch = f64::from(m.ascent + m.descent) / size;
    }
    (letters, f64::from(m.line))
}
/// The same, for when letters have another size.
pub fn forget_values(p: &mut Page) {
    p.part::<Styles>().forget();
}
/// The custom properties of an element, as one set that can be compared.
pub fn all_customs(vm: &mut Vm, k: Key) -> Rc<Customs> {
    fresh(vm);
    base(vm, k);
    customs(vm, k)
}

// ---- Which value wins ----

struct Found {
    weight: Weight,
    val: Val,
    source: Source,
    author: bool,
    inline: bool,
    layer: u32,
    depth: i8,
}
/// All declarations of a property for an element, the winner last.
fn found(hits: &[Hit], names: &[Name]) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for h in hits {
        h.source.with(|b| {
            for (at, d) in b.list.iter().enumerate() {
                if !names.contains(&d.name) {
                    continue;
                }
                out.push(found_in(h, d, at));
            }
        });
    }
    out.sort_by_key(|f| f.weight);
    out
}
fn found_in(h: &Hit, d: &Decl, at: usize) -> Found {
    Found {
        weight: weight(h, d.important, at as u32),
        val: d.val.clone(),
        source: h.source.clone(),
        author: h.author,
        inline: h.inline,
        layer: h.layer(),
        depth: h.depth,
    }
}
fn weight(h: &Hit, important: bool, at: u32) -> Weight {
    // What a transition is at wins over everything, or nothing important would
    // ever move.
    if h.is_passing() {
        return (
            true,
            u8::MAX,
            0,
            false,
            0,
            h.specificity(),
            h.steps,
            h.place(),
            at,
        );
    }
    let (origin, depth, layer) = if important {
        // What is important counts the other way round between origins, trees
        // and layers.
        let layer = if h.inline {
            u32::MAX
        } else {
            u32::MAX - 1 - h.layer()
        };
        (u8::from(!h.author), h.depth.saturating_neg(), layer)
    } else {
        (u8::from(h.author) + u8::from(h.moved), h.depth, h.layer())
    };
    (
        important,
        origin,
        depth,
        h.inline,
        layer,
        h.specificity(),
        h.steps,
        h.place(),
        at,
    )
}

/// The longhands that some declaration for an element may be about. Most
/// elements have few, so most questions are answered by this alone.
#[derive(Clone, Copy, Default)]
pub struct Names([u64; 8]);
impl Names {
    pub fn has(&self, p: u16) -> bool {
        let word = self.0.get(usize::from(p / 64));
        word.is_none_or(|w| w >> (p % 64) & 1 == 1)
    }
    fn add(&mut self, p: u16) {
        let mut one = |p: u16| {
            if let Some(w) = self.0.get_mut(usize::from(p / 64)) {
                *w |= 1 << (p % 64);
            }
        };
        // Which side a logical one is about hangs on the direction of text.
        match props::group(p) {
            Some(_) => props::members(p).iter().for_each(|i| one(*i)),
            None => one(p),
        }
    }
}
pub fn names(vm: &mut Vm, k: Key) -> Names {
    fresh(vm);
    group(vm, k).names()
}
impl Group {
    pub(super) fn names(&self) -> Names {
        *self.names.get_or_init(|| {
            let mut out = Names::default();
            for h in &self.hits {
                h.source.with(|b| {
                    for d in &b.list {
                        if let Name::Long(p) = d.name {
                            out.add(p);
                        }
                    }
                });
            }
            EVER.with(|e| {
                let mut all = e.get();
                all.0.iter_mut().zip(out.0).for_each(|(a, o)| *a |= o);
                e.set(all);
            });
            out
        })
    }
}
thread_local! {
    /// What the styles of any element were about so far.
    static EVER: std::cell::Cell<Names> = const { std::cell::Cell::new(Names([0; 8])) };
}
/// Whether the styles of any element that was looked at, and with it all those
/// around it, were ever about one of these.
pub fn was_named(all: &[u16]) -> bool {
    let names = EVER.with(std::cell::Cell::get);
    all.iter().any(|p| names.has(*p))
}
/// How many times as large as usual an element is by `zoom`. Its base is only
/// asked for that where any styles were ever about it, as nearly no page has it
/// and the base costs more than most values. This is to be asked after a value,
/// which is what looks at its rules and at those of all around it.
pub fn zoom(vm: &mut Vm, k: Key) -> f64 {
    thread_local! {
        static ZOOM: u16 = props::id("zoom");
    }
    match was_named(&[ZOOM.with(|p| *p)]) {
        true => base(vm, k).zoom,
        false => 1.0,
    }
}
/// Whether any styles were ever about `zoom`, for whoever has something to do
/// for each element that only an enlarged one needs.
pub fn is_any_zoomed() -> bool {
    was_named(&[props::id("zoom")])
}
/// Whether a sheet or the `style` attribute of the page says something about
/// one of these, which attributes such as `width` do not count as. What it has
/// taken back with `revert` and its like is as if it had never been said.
pub fn is_authored(vm: &mut Vm, k: Key, all: &[u16]) -> bool {
    let names = names(vm, k);
    if !all.iter().any(|p| names.has(*p)) {
        return false;
    }
    let group = group(vm, k);
    // The user agent already sets many border and background properties on
    // controls. Only resolve the cascade for declarations the page also made.
    let mut candidates = Names::default();
    for hit in &group.hits {
        if hit.author && (hit.inline || hit.depth != i8::MIN) {
            hit.source.with(|block| {
                for decl in &block.list {
                    if let Name::Long(p) = decl.name {
                        candidates.add(p);
                    }
                }
            });
        }
    }
    all.iter().filter(|p| candidates.has(**p)).any(|p| {
        // A physical border can undo a logical one and vice versa. Resolve
        // them in the same cascade order as the computed value.
        let mut said = if props::group(*p).is_some() {
            found(&group.hits, &same_side(vm, k, *p))
        } else {
            found(&group.hits, &[Name::Long(*p)])
        };
        while let Some(word) = said.last().and_then(|f| match &f.val {
            Val::Text(t) if matches!(&**t, "revert" | "revert-layer" | "revert-rule") => {
                Some(t.clone())
            }
            _ => None,
        }) {
            go_back(&mut said, &word);
        }
        let is_of_page = |f: &Found| f.author && (f.inline || f.depth != i8::MIN);
        said.iter().any(is_of_page)
    })
}

/// What a declaration, or the lack of one, says a value is.
#[derive(Clone)]
pub enum Raw {
    Inherit,
    Initial,
    /// A value, and the address its own addresses start from.
    Given(Rc<str>, Rc<str>),
}
fn raw(vm: &mut Vm, k: Key, p: u16) -> Raw {
    if k.1 != 0 {
        if let Some(raw) = raw_of_part(vm, k, p) {
            return raw;
        }
    }
    let d = done(vm, k);
    let group = &d.group;
    if !group.names().has(p) {
        let long = props::long(p);
        if long.inherited() {
            return Raw::Inherit;
        }
        if k.1 == 0 && super::hints::is_of_shape(p) {
            if let Some(t) = super::hints::of_shape(page(vm), k.0, long.name) {
                return Raw::Given(t, "".into());
            }
        }
        return Raw::Initial;
    }
    // Only properties named by this group can be in its raw value cache.
    if let Some((_, raw)) = group.said.borrow().iter().find(|s| s.0 == p) {
        return raw.clone();
    }
    if k.1 != 0 && is_of_letters(props::long(p).name) && is_painted_over(vm, k.1) {
        return Raw::Inherit;
    }
    let names = same_side(vm, k, p);
    let mut all = found(&group.hits, &names);
    if all.is_empty() && k.1 == 0 {
        // A rule about one side of a shape says nothing of the other.
        let own = super::hints::of_shape(page(vm), k.0, props::long(p).name);
        if let Some(t) = own {
            return Raw::Given(t, "".into());
        }
    }
    // Which side it is about, what stands in it and where an address starts
    // from are matters of the element.
    let is_far = |t: &str| t.contains("url(") || t.contains("image-set(");
    let is_plain = |f: &Found| matches!(&f.val, Val::Text(t) if !is_far(t));
    let is_same = names.len() == 1 && !group.is_open() && all.iter().all(is_plain);
    let raw = raw_of(vm, k, p, &names, &mut all);
    // That may only have been found out just now.
    let circles = d.circles.get();
    if circles != [false; 2]
        && ROUND
            .iter()
            .zip(circles)
            .any(|(n, c)| c && props::id(n) == p)
    {
        return Raw::Inherit;
    }
    if is_same && props::group(p).is_none() {
        group.said.borrow_mut().push((p, raw.clone()));
    }
    raw
}
/// What goes without saying for a part that is no box of its own, whatever
/// sheets say of it: most of what can be said would make no sense there.
fn raw_of_part(vm: &mut Vm, k: Key, p: u16) -> Option<Raw> {
    let long = props::long(p);
    if !takes(vm, k.1, p) {
        return Some(match long.inherited() {
            true => Raw::Inherit,
            false => Raw::Initial,
        });
    }
    let usual = usual_of_part(vm, k, p)?;
    let is_said = done(vm, k).group.names().has(p);
    (!is_said).then(|| Raw::Given(usual.into(), "".into()))
}
/// What a marker has where no sheet says anything of it.
fn usual_of_part(vm: &mut Vm, k: Key, p: u16) -> Option<&'static str> {
    let usual = match props::long(p).name {
        "unicode-bidi" => "isolate",
        "font-variant-numeric" => "tabular-nums",
        "text-transform" => "none",
        "text-indent" => "0px",
        _ => return None,
    };
    let is_marker = pseudo_name(vm, k.1).is_some_and(|w| &*w.name == "marker");
    is_marker.then_some(usual)
}
/// Whether a sheet can say this of a pseudo-element, by its number.
pub(super) fn takes(vm: &mut Vm, which: u16, p: u16) -> bool {
    let Some(part) = pseudo_name(vm, which) else {
        return true;
    };
    let name = props::long(p).name;
    let begins = |all: &[&str]| all.iter().any(|b| name.starts_with(b));
    let is_text = || {
        begins(&["font-", "animation-", "text-decoration-", "text-emphasis-"])
            || matches!(
                name,
                "color"
                    | "line-height"
                    | "letter-spacing"
                    | "word-spacing"
                    | "text-shadow"
                    | "text-transform"
            )
    };
    let is_line = || {
        begins(&["background-"])
            || matches!(
                name,
                "opacity"
                    | "text-justify"
                    | "text-underline-position"
                    | "text-underline-offset"
                    | "ruby-position"
                    | "baseline-shift"
                    | "baseline-source"
                    | "alignment-baseline"
                    | "dominant-baseline"
                    | "zoom"
                    | "-webkit-text-fill-color"
                    | "-webkit-text-stroke-color"
                    | "-webkit-text-stroke-width"
            )
    };
    match &*part.name {
        "first-line" => is_text() || is_line(),
        "first-letter" => {
            is_text()
                || is_line()
                || begins(&[
                    "border-",
                    "corner-",
                    "margin-",
                    "padding-",
                    "initial-letter",
                ])
                || matches!(name, "float" | "box-shadow")
        }
        "marker" => {
            is_text()
                || begins(&["transition-", "white-space", "text-wrap"])
                || matches!(
                    name,
                    "content"
                        | "quotes"
                        | "cursor"
                        | "direction"
                        | "unicode-bidi"
                        | "text-combine-upright"
                        | "text-orientation"
                        | "hyphens"
                        | "line-break"
                        | "overflow-wrap"
                        | "word-break"
                        | "tab-size"
                )
        }
        _ => true,
    }
}
fn raw_of(vm: &mut Vm, k: Key, p: u16, names: &[Name], all: &mut Vec<Found>) -> Raw {
    let missing = if props::long(p).inherited() {
        Raw::Inherit
    } else {
        Raw::Initial
    };
    while let Some(f) = all.pop() {
        let own: Option<Rc<str>> = match &f.val {
            Val::Text(t) => Some(t.clone()),
            Val::Var(t) => put_in(vm, k, p, Prop::Long(p), t).and_then(|s| first_text(s.iter(), p)),
            Val::Pending(short, t) => {
                put_in(vm, k, p, Prop::Short(*short), t).and_then(|s| {
                    // The shorthand may speak of the same side by its other
                    // name.
                    let is_it = |i: u16| names.iter().any(|n| *n == Name::Long(i));
                    first_text(s.iter().filter(|x| x.0 == p || is_it(x.0)), p)
                })
            }
        };
        // What cannot be read once everything is put in is as if unset.
        let Some(t) = own else { return missing };
        match &*t {
            "inherit" => return Raw::Inherit,
            "initial" => return Raw::Initial,
            "unset" => return missing,
            w @ ("revert" | "revert-layer" | "revert-rule") => {
                let word = w.to_string();
                all.push(f);
                go_back(all, &word);
            }
            _ => {
                let home = home_of(&f.source);
                if let Some(s) = &home {
                    super::whence::note(vm, s, &t);
                }
                // Finding out takes longer than most of what is done here, and
                // only what stands in brackets can be an address.
                let base = match t.contains('(') {
                    true => starts_from(vm, k, home),
                    false => "".into(),
                };
                return Raw::Given(t, base);
            }
        }
    }
    // All that was said has been taken back.
    match k.1 {
        0 => missing,
        _ => usual_of_part(vm, k, p).map_or(missing, |t| Raw::Given(t.into(), "".into())),
    }
}
/// The sheet that something is said in, if it is in one.
fn home_of(source: &Source) -> Option<Rc<Sheet>> {
    match source {
        Source::Rule(ix, e) => ix.entries[*e as usize].rule.home(),
        Source::Frame(r, _) => r.home(),
        Source::Inline(_) => None,
    }
}
/// Where addresses start from in what is said about an element: at the sheet
/// that says it, or at the document.
fn starts_from(vm: &mut Vm, k: Key, home: Option<Rc<Sheet>>) -> Rc<str> {
    home.map(|s| s.base.clone()).unwrap_or_else(|| {
        let doc = page(vm).dom.node(k.0).doc;
        crate::document::base_url(vm, doc).into()
    })
}
/// A longhand as the rules of an element have it, before anything is worked out
/// from it.
pub fn plain(vm: &mut Vm, k: Key, p: u16) -> Option<Rc<str>> {
    // Known for all with these rules, there is no need of a place for values.
    let group = group(vm, k);
    let said = group.said.borrow().iter().find(|s| s.0 == p).cloned();
    match said.map_or_else(|| raw(vm, k, p), |s| s.1) {
        Raw::Given(t, _) => Some(t),
        _ => None,
    }
}
/// A look at the page as it was, which ends with it as it is now. A change to
/// the outermost element may give all others new rules, twice in such a look,
/// though only a few are asked for. The rest keep theirs, as those are right
/// again by the end.
pub(super) struct Glance {
    asked: QuickSet<NodeId>,
    /// Elements that may have had other rules then, and nobody asked.
    spared: QuickSet<NodeId>,
    is_over: bool,
}
impl Glance {
    /// Whether anybody will ask for the styles of an element before the page is
    /// again as it is now, or it is already.
    pub fn is_asked(&self, n: NodeId) -> bool {
        self.is_over || self.asked.contains(&n)
    }
    /// Leaves out those whose rules need not be looked for.
    pub fn sift(&mut self, suspects: &mut Vec<NodeId>) {
        if self.is_over {
            // An element of which nothing was known came to its rules on the
            // way, so it is not among the spared and gets new ones here.
            return suspects.retain(|n| !self.spared.contains(n));
        }
        suspects.retain(|n| {
            let is_asked = self.asked.contains(n);
            if !is_asked {
                self.spared.insert(*n);
            }
            is_asked
        });
    }
}
/// The tree is about to be what it was, and only these elements will be asked
/// for their styles until [`looked_back`]. All has to be up to date.
pub(super) fn look_back(vm: &mut Vm, of: impl Iterator<Item = NodeId>) {
    let mut asked = QuickSet::default();
    for n in of {
        // What they inherit comes from those around them.
        let mut at = Some((n, 0));
        while let Some(k) = at.filter(|k| asked.insert(k.0)) {
            at = above(vm, k);
        }
    }
    styles(vm).glance = Some(Glance {
        asked,
        spared: QuickSet::default(),
        is_over: false,
    });
}
/// The tree is again what it was at this version, after somebody has looked at
/// what styles it had before.
pub(super) fn looked_back(vm: &mut Vm, version: u64) {
    if let Some(g) = &mut styles(vm).glance {
        g.is_over = true;
    }
    fresh(vm);
    styles(vm).glance = None;
    let p = page(vm);
    // The next change will get the number of the last one here.
    (p.dom.version, p.styled) = (version, None);
    styles(vm).of.0 = version;
}
/// The element and its parts, as far as a change of them may take time.
pub(super) fn that_take_time(vm: &mut Vm, n: NodeId) -> Vec<Key> {
    fresh(vm);
    let all = groups(vm, n);
    let slow = all.iter().filter(|g| g.1.marks() & SLOW != 0);
    slow.map(|g| (n, g.0)).collect()
}
/// Whether rules for an element give a timeline a name, or say who may use one.
pub fn has_timeline(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    group(vm, (n, 0)).marks() & LINES != 0
}
fn first_text<'a>(set: impl Iterator<Item = &'a (u16, Val)>, p: u16) -> Option<Rc<str>> {
    // A logical longhand has the grammar of the physical one.
    let all: Vec<_> = set.collect();
    let one = match &all[..] {
        [one] => Some(*one),
        _ => all.into_iter().find(|s| s.0 == p),
    };
    match &one?.1 {
        Val::Text(t) => Some(t.clone()),
        _ => None,
    }
}
/// How many sets of custom properties are remembered.
const ALIKE: usize = 1024;
/// How many texts are remembered, and how long the longest may be.
const READ: (usize, usize) = (1024, 512);
/// So many different answers are remembered for each declaration.
const ANSWERS: usize = 8;
/// What a declaration has come to where custom properties were put in.
struct PutIn {
    /// Held, so that no other text gets its place.
    _text: Rc<str>,
    /// The custom properties that were looked at, and what they had to say.
    answers: Vec<(Vec<(Rc<str>, Option<Rc<str>>)>, Option<Rc<decl::Set>>)>,
}
/// What a declaration says with these custom properties. One shorthand is asked
/// for each of its longhands, and again at every element that has it, so what
/// it came to is kept with all it hangs on.
fn put_in(vm: &mut Vm, k: Key, of: u16, p: Prop, text: &Rc<str>) -> Option<Rc<decl::Set>> {
    let map = &customs(vm, k);
    if done(vm, k).group.marks() & OWN != 0 || map.has_told() {
        return put_in_here(vm, k, of, p, text, map);
    }
    let key = (p, Rc::as_ptr(text).cast::<u8>());
    if let Some(known) = styles(vm).put_in.get(&key) {
        let fits =
            |asked: &[(Rc<str>, Option<Rc<str>>)]| asked.iter().all(|(n, v)| map.get(n) == *v);
        if let Some(a) = known.answers.iter().find(|a| fits(&a.0)) {
            return a.1.clone();
        }
    }
    // The rules of the element are not marked where a keyframe says this that
    // is only looked at to see how far an animation has come.
    if goes_by_more(text) {
        return put_in_here(vm, k, of, p, text, map);
    }
    let mut asked: Vec<(Rc<str>, Option<Rc<str>>)> = Vec::new();
    let mut look = |n: &str| {
        let v = map.get(n);
        if asked.iter().all(|a| *a.0 != *n) {
            asked.push((n.into(), v.clone()));
        }
        v.map_or(Look::Missing, Look::Is)
    };
    let whole = fill(text, &mut look).ok();
    if whole.as_ref().is_some_and(|t| t.contains("sibling-")) {
        return put_in_here(vm, k, of, p, text, map);
    }
    // Large ones are rare, and are not worth the room.
    let is_small = whole.as_ref().is_none_or(|t| t.len() <= READ.1);
    let set = whole.and_then(|t| read_filled(vm, p, t));
    if is_small {
        let all = &mut styles(vm).put_in;
        if all.len() >= READ.0 && !all.contains_key(&key) {
            all.clear();
        }
        let known = all.entry(key).or_insert_with(|| PutIn {
            _text: text.clone(),
            answers: Vec::new(),
        });
        if known.answers.len() >= ANSWERS {
            known.answers.remove(0);
        }
        known.answers.push((asked, set.clone()));
    }
    set
}
/// The same for what may come to another value at each element.
fn put_in_here(
    vm: &mut Vm,
    k: Key,
    of: u16,
    p: Prop,
    text: &Rc<str>,
    map: &Rc<Customs>,
) -> Option<Rc<decl::Set>> {
    let mut look = |n: &str| map.look(n);
    let by = Here {
        vm,
        k,
        name: props::name(p),
        by: By::Property(of),
        look: &mut look,
    };
    let filled = by.fill(text).ok()?;
    if filled.leads_out {
        return None;
    }
    let text = with_places(vm, k, filled.text);
    read_filled(vm, p, text)
}
/// With the numbers of siblings put in.
pub(super) fn with_places(vm: &mut Vm, k: Key, text: String) -> String {
    match text.contains("sibling-") {
        true => fill::counted(&text, place(vm, k.0)),
        false => text,
    }
}
/// Which of the elements next to it an element is, from 1, and how many there
/// are.
fn place(vm: &mut Vm, n: NodeId) -> [u32; 2] {
    let dom = &page(vm).dom;
    let version = dom.version;
    let Some(parent) = dom.parent(n) else {
        return [1, 1];
    };
    let known = styles(vm).places.take();
    let known = known.filter(|p| p.0 == parent && p.1 == version);
    let (.., all) = known.unwrap_or_else(|| {
        let kids = page(vm).dom.child_elements(parent);
        (parent, version, kids.zip(1..).collect())
    });
    let out = [
        all.get(&n).copied().unwrap_or(1),
        u32::try_from(all.len()).unwrap_or(u32::MAX),
    ];
    styles(vm).places = Some((parent, version, all));
    out
}
/// Whether something in a block hangs on more than custom properties.
pub(super) fn is_personal(b: &decl::Block) -> bool {
    let is = goes_by_more;
    b.list.iter().any(|d| match (&d.name, &d.val) {
        (_, Val::Var(t) | Val::Pending(_, t)) => is(t),
        // One with a type is a number, and so is worked out here.
        (Name::Custom(_), Val::Text(t)) => t.contains("sibling-"),
        _ => false,
    })
}
fn goes_by_more(t: &str) -> bool {
    let is = |t: &kobo_dom::token::Tok| match &t.t {
        kobo_dom::token::Token::Function(f) => fill::is_personal(f),
        _ => false,
    };
    t.contains('(') && super::value::tokens(t).iter().any(is)
}
/// Whom the lengths in a value go by.
enum By<'a> {
    /// The font a property of the element goes by.
    Property(u16),
    Env(&'a Env),
}
/// All that is known at one element, for [`fill::fill_by`].
struct Here<'a> {
    vm: &'a mut Vm,
    k: Key,
    /// The property as it is written, for what is drawn by lot.
    name: &'a str,
    by: By<'a>,
    /// The custom properties.
    look: &'a mut dyn FnMut(&str) -> Look,
}
impl Here<'_> {
    fn fill(mut self, text: &str) -> Result<Filled, Stop> {
        fill::fill_by(text, &mut self)
    }
    fn env(&mut self) -> Env {
        match self.by {
            By::Env(e) => *e,
            By::Property(p) => {
                let name = props::long(p).name;
                // Those that say what the font is go by the one further out.
                let early = name.starts_with("font")
                    || matches!(
                        name,
                        "line-height"
                            | "math-depth"
                            | "math-style"
                            | "color"
                            | "color-scheme"
                            | "zoom"
                            | "direction"
                            | "writing-mode"
                            | "text-orientation"
                    );
                match early {
                    true => outer_env(self.vm, self.k).1,
                    false => base(self.vm, self.k).env,
                }
            }
        }
    }
}
impl fill::Source for Here<'_> {
    fn property(&mut self, name: &str) -> Look {
        (self.look)(name)
    }
    fn further(&mut self, name: &str) -> Look {
        match above(self.vm, self.k) {
            Some(up) => customs(self.vm, up).look(name),
            None => registered(self.vm, self.k)
                .start(name)
                .map_or(Look::Missing, Look::Is),
        }
    }
    fn start(&mut self, name: &str) -> (Option<Rc<str>>, bool) {
        let known = registered(self.vm, self.k);
        (known.start(name), known.inherits(name))
    }
    fn draw(&mut self, lot: &fill::Lot) -> f64 {
        use std::hash::BuildHasher;
        let element = lot.element.then_some(self.k);
        let property = lot.property.then_some(self.name);
        let lots = &styles(self.vm).lots;
        let n = lots.hash_one((lot, element, property));
        // As many bits as the fraction has room for.
        (n >> 12) as f64 / (1u64 << 52) as f64
    }
    fn made(&mut self, name: &str) -> Option<Rc<fill::Made>> {
        made(self.vm, self.k, name)
    }
    fn attribute(&mut self, name: &str) -> Option<String> {
        let dom = &page(self.vm).dom;
        let e = dom.element(self.k.0)?;
        let lower;
        let name = match e.name.ns == kobo_dom::ns!(html) && dom.is_html_doc(self.k.0) {
            true => {
                lower = name.to_ascii_lowercase();
                &*lower
            }
            false => name,
        };
        let v = dom.attr(self.k.0, &kobo_dom::LocalName::from(name))?;
        Some(v.to_str().to_string())
    }
    fn read(&mut self, name: &str, text: &str) -> Option<String> {
        let known = registered(self.vm, self.k);
        Some(match known.find(name).filter(|r| !r.is_open()) {
            Some(r) => {
                let env = self.env();
                let (t, is) = r.read(text)?;
                let t = with_places(self.vm, self.k, t);
                let mut t = typed(&t, is, &env);
                // The accent may hang on this very value, so whoever uses it
                // finds that out.
                if !super::color::is_fixed(&t) && !super::accent::is_in(&t) {
                    if let Some(b) = styles(self.vm).base_of(self.k) {
                        let around = Around {
                            current: b.color,
                            dark: b.dark,
                        };
                        t = compute::colors(&t, &around);
                    }
                }
                super::grammar::plain(&super::value::tokens(&t))
            }
            // Without a type it is as it was written.
            None => text.trim().to_string(),
        })
    }
    fn typed(&mut self, syntax: &str, text: &str) -> Option<String> {
        let (read, is) = super::registry::read(syntax, text)?;
        if syntax.trim() == "*" {
            return Some(read);
        }
        let env = self.env();
        let read = with_places(self.vm, self.k, read);
        Some(typed(&read, is, &env))
    }
    fn worked_out(&mut self, text: &str) -> String {
        let env = self.env();
        let text = with_places(self.vm, self.k, text.to_string());
        super::grammar::resolve_math(&text, &env)
    }
    fn asks(&mut self, what: &str, text: &str) -> bool {
        use super::media;
        let bare = format!("({text})");
        if what == "supports" {
            let names = kobo_dom::select::Names::default();
            let doc = page(self.vm).dom.node(self.k.0).doc;
            let holds =
                super::decl::Holds::of_page(crate::document::is_old(&page(self.vm).dom, doc));
            let yes = media::supports(text, &names, holds)
                .or_else(|| media::supports(&bare, &names, holds));
            return yes == Some(true);
        }
        let doc = page(self.vm).dom.node(self.k.0).doc;
        let screen = super::watch::screen_of(self.vm, doc);
        let list = media::condition_of(text).or_else(|| media::condition_of(&bare));
        list.is_some_and(|q| media::matches(&[q], &screen, &|_| None))
    }
}
/// A function of the page with what it says at an element.
fn made(vm: &mut Vm, k: Key, name: &str) -> Option<Rc<fill::Made>> {
    let f = super::matching::function(vm, k.0, name)?;
    let What::Function { takes, returns, .. } = &f.rule.what else {
        return None;
    };
    let mut says = Vec::new();
    for (around, rule) in &f.says {
        let holds = |a: &Rc<[Rc<Rule>]>| containers::hold(vm, a, k.0, k.1 != 0);
        if !around.as_ref().is_none_or(holds) {
            continue;
        }
        let Some(body) = rule.what.body() else {
            continue;
        };
        let body = body.get();
        says.extend(body.list.iter().filter_map(|d| match &d.name {
            Name::Custom(n) => Some((n.clone(), d.val.shown().into())),
            Name::Long(_) => None,
        }));
    }
    Some(Rc::new(fill::Made {
        takes: takes.clone(),
        returns: returns.clone(),
        says,
    }))
}
/// Many elements come to the same text once all is put in.
fn read_filled(vm: &mut Vm, p: Prop, text: String) -> Option<Rc<decl::Set>> {
    if text.len() > READ.1 {
        return decl::parse(p, &text).map(Rc::new);
    }
    let key = (p, text);
    if let Some(known) = styles(vm).read.get(&key) {
        return known.clone();
    }
    let set = decl::parse(p, &key.1).map(Rc::new);
    let read = &mut styles(vm).read;
    if read.len() >= READ.0 {
        read.clear();
    }
    read.insert(key, set.clone());
    set
}
/// The names that lead to the same side of a box as this one does.
pub(super) fn same_side(vm: &mut Vm, k: Key, p: u16) -> Vec<Name> {
    if props::group(p).is_none() {
        return vec![Name::Long(p)];
    }
    let m = base(vm, k).mode;
    let from_far = m.right_to_left != m.upward;
    let all = props::same_side(p, m.vertical, m.block_from_far, from_far);
    all.iter().map(|i| Name::Long(*i)).collect()
}

// ---- Custom properties ----

/// Puts in what `var()` and its like stand for. `None` if there is nothing.
pub fn filled(text: &str, map: &Rc<Customs>) -> Option<String> {
    let mut look = |n: &str| match map.get(n) {
        Some(v) => Look::Is(v),
        None => Look::Missing,
    };
    fill(text, &mut look).ok()
}

/// Whether what a condition asks about the custom properties of an element is
/// so. What cannot be compared is not.
pub fn says(vm: &mut Vm, k: Key, cond: &super::media::Cond, env: &Env) -> bool {
    let map = all_customs(vm, k);
    let mut look = |n: &str| map.look(n);
    let mut here = Here {
        vm,
        k,
        name: "",
        by: By::Env(env),
        look: &mut look,
    };
    fill::is_so(cond, &mut here)
}
/// Has the rules of an element read, and tells whether what styles come to hangs
/// on the layout. Shares of a container do that only where there is one: those
/// of the window are known without, and any page before this one may have been
/// the one that had them.
pub fn hangs_on_boxes(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    let root = page(vm).dom.root(n);
    rules_of(vm, root);
    // So does which mark is that of what is seen, and which button leads on.
    // A different page on this thread may have had scroll markers. Making
    // this one lay out before getAnimations() can lose a pending transition.
    if containers::matter(page(vm)) || styles(vm).has_steering {
        return true;
    }
    super::value::has_shares_of_containers() && {
        done(vm, (n, 0));
        styles(vm).contains
    }
}

/// Whether an element is in a frame, and rules for it ask how large that is. The
/// page around it says so, which is laid out first then.
pub fn hangs_on_a_frame(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if crate::frame::frame_of(p, doc).is_none() {
        return false;
    }
    let root = p.dom.root(n);
    fresh(vm);
    rules_of(vm, root).iter().any(|r| r.sized)
}

fn registered(vm: &mut Vm, k: Key) -> Rc<Known> {
    let doc = page(vm).dom.node(k.0).doc;
    if let Some(known) = styles(vm).known.get(&doc) {
        return known.clone();
    }
    let known = Rc::new(known_in(vm, doc));
    styles(vm).known.insert(doc, known.clone());
    known
}
/// What scripts have registered counts more than what sheets say, and of those
/// the last one.
fn known_in(vm: &mut Vm, doc: NodeId) -> Known {
    let mut all = styles(vm).registered.clone();
    let runs = rules_of(vm, doc);
    let of_run = |ix: &'_ Rc<Index>| {
        let ranked = ix.registered.iter().map(|(l, r)| (ix.rank(*l), r.clone()));
        ranked.collect::<Vec<_>>()
    };
    let mut said: Vec<(u32, Registered)> = runs.iter().flat_map(of_run).collect();
    said.sort_by_key(|r| r.0);
    for (_, r) in said.into_iter().rev() {
        if all.iter().all(|a| a.name != r.name) {
            all.push(r);
        }
    }
    let env = plain_env(vm, doc);
    Known::new(all, |t, is| typed(t, is, &env))
}
/// Finds out whether other custom properties have a type now.
pub(super) fn renew_known(vm: &mut Vm) -> bool {
    let docs: Vec<NodeId> = styles(vm).known.keys().copied().collect();
    let mut other = false;
    for doc in docs {
        let now = known_in(vm, doc);
        if *styles(vm).known[&doc] != now {
            styles(vm).known.insert(doc, Rc::new(now));
            other = true;
        }
    }
    other
}
/// The custom properties of an element. All of its ancestors' are there when
/// this is asked, so it never goes further than one step out.
pub(super) fn customs(vm: &mut Vm, k: Key) -> Rc<Customs> {
    if let Some(c) = done(vm, k).customs() {
        return c;
    }
    let mut last = None;
    for k in line(vm, k, |s, k| s.customs_of(*k).is_some()) {
        let d = done(vm, k);
        let own = d.customs().unwrap_or_else(|| {
            let up = above(vm, k).and_then(|u| styles(vm).customs_of(u));
            let (outer, env) = outer_env(vm, k);
            let said = customs_in(vm, &d.group);
            let known = registered(vm, k);
            let is_free = said.marks() & OWN == 0 && !up.as_ref().is_some_and(|u| u.has_told());
            if is_free && says_none_of(&said.hits, &known) {
                let own = by_rules(vm, k, &said, up.as_ref(), &known, &env);
                d.customs.replace(Some(own.clone()));
                return own;
            }
            let (own, by_font) = own_customs(
                vm,
                k,
                &said.hits,
                &known,
                up.clone(),
                &env,
                None,
                &HashSet::new(),
            );
            d.customs.replace(Some(own.clone()));
            if by_font.is_empty() {
                return own;
            }
            // But one that says how large it is cannot go by that.
            let (circles, round) = circles(vm, k, &said.hits, &by_font);
            if circles != [false; 2] {
                d.circles.set(circles);
                let own = own_customs(vm, k, &said.hits, &known, up.clone(), &env, None, &round).0;
                d.customs.replace(Some(own));
            }
            // Lengths that hang on the font are those of the font of the
            // element itself, which may have been said by one of these.
            let (env, ..) = own_font(vm, k, outer.as_deref(), &env);
            let own = own_customs(vm, k, &said.hits, &known, up, &env, None, &round).0;
            d.customs.replace(Some(own.clone()));
            own
        });
        last = Some(own);
    }
    last.unwrap_or_default()
}
/// What the custom properties of some rules came to in one place, and what of
/// further out they hang on. Wherever that is the same they come to the same.
struct Recipe {
    asked: Vec<(Rc<str>, Option<Rc<str>>)>,
    came: Vec<(Rc<str>, Option<Rc<str>>)>,
}
pub(super) struct Made {
    /// Held, so that no others get their place.
    _group: Rc<Group>,
    /// The names in them, on both sides of the colon. `None` where a name may be
    /// written in another way.
    names: Option<HashSet<String>>,
    recipes: Vec<Recipe>,
}
/// So many different places are told apart for each group of rules.
const RECIPES: usize = 16;

/// Whether none of the custom properties in these rules has a type.
fn says_none_of(hits: &[Hit], known: &Known) -> bool {
    let is_free = |d: &Decl| match &d.name {
        Name::Custom(n) => known.find(n).is_none(),
        _ => true,
    };
    let mut hits = hits.iter();
    known.list.is_empty() || hits.all(|h| h.source.with(|b| b.list.iter().all(is_free)))
}
/// The custom properties of an element where none has a type. Many pages say
/// hundreds of them anew for every element by one rule, so what that comes to
/// is worked out once for all that agree in what it hangs on.
fn by_rules(
    vm: &mut Vm,
    k: Key,
    said: &Rc<Group>,
    up: Option<&Rc<Customs>>,
    known: &Rc<Known>,
    env: &Env,
) -> Rc<Customs> {
    // What a script writes into a `style` attribute changes in place.
    let is_steady = |h: &&Hit| !matches!(h.source, Source::Inline(_));
    if said.hits.iter().all(|h| is_steady(&h)) {
        return by_steady(vm, k, said, up, known, env);
    }
    let steady: Vec<Hit> = said.hits.iter().filter(is_steady).cloned().collect();
    let own: Vec<Hit> = said
        .hits
        .iter()
        .filter(|h| !is_steady(h))
        .cloned()
        .collect();
    if !steady.is_empty() {
        let steady = super::matching::one_group(vm, steady);
        let below = by_steady(vm, k, &steady, up, known, env);
        let names = styles(vm).made.get(&Rc::as_ptr(&steady));
        let names = names.and_then(|m| m.names.as_ref());
        let is_apart = |h: &Hit| {
            h.source.with(|b| {
                b.list.iter().all(|d| match &d.name {
                    Name::Custom(n) => names.is_some_and(|all| !all.contains(&**n)),
                    _ => true,
                })
            })
        };
        // Neither has a word in what the other says.
        if own.iter().all(is_apart) {
            return own_customs(vm, k, &own, known, Some(below), env, None, &HashSet::new()).0;
        }
    }
    own_customs(
        vm,
        k,
        &said.hits,
        known,
        up.cloned(),
        env,
        None,
        &HashSet::new(),
    )
    .0
}
fn by_steady(
    vm: &mut Vm,
    k: Key,
    said: &Rc<Group>,
    up: Option<&Rc<Customs>>,
    known: &Rc<Known>,
    env: &Env,
) -> Rc<Customs> {
    let alike = (Rc::as_ptr(said), up.map(Rc::as_ptr));
    if let Some((o, own)) = styles(vm).alike.get(&alike) {
        if Rc::ptr_eq(&o.2, known) {
            return own.clone();
        }
    }
    let bare = Customs::within(up, known);
    let further = |n: &str| bare.get(n);
    let s = styles(vm);
    let recipes = s.made.get(&Rc::as_ptr(said)).map(|m| &m.recipes);
    let fits = |r: &&Recipe| r.asked.iter().all(|(n, v)| further(n) == *v);
    let own = match recipes.and_then(|all| all.iter().find(fits)) {
        Some(r) => {
            let mut map = Customs::within(up, known);
            for (n, v) in &r.came {
                map.set(n.clone(), v.clone());
            }
            map.done()
        }
        None => {
            let mut asked = HashSet::new();
            let up = up.cloned();
            let own = own_customs(
                vm,
                k,
                &said.hits,
                known,
                up,
                env,
                Some(&mut asked),
                &HashSet::new(),
            )
            .0;
            let s = styles(vm);
            let value = |n: Rc<str>| (n.clone(), own.get(&n));
            let recipe = Recipe {
                asked: asked
                    .into_iter()
                    .map(|n| (n.clone(), further(&n)))
                    .collect(),
                came: names_said(&said.hits).into_iter().map(value).collect(),
            };
            if s.made.len() >= ALIKE && !s.made.contains_key(&Rc::as_ptr(said)) {
                s.made.clear();
            }
            let made = s.made.entry(Rc::as_ptr(said)).or_insert_with(|| Made {
                _group: said.clone(),
                names: names_in(&said.hits),
                recipes: Vec::new(),
            });
            if made.recipes.len() >= RECIPES {
                made.recipes.remove(0);
            }
            made.recipes.push(recipe);
            own
        }
    };
    let s = styles(vm);
    if s.alike.len() >= ALIKE {
        s.alike.clear();
    }
    let of = (said.clone(), up.cloned(), known.clone());
    s.alike.insert(alike, (of, own.clone()));
    own
}
fn names_said(hits: &[Hit]) -> HashSet<Rc<str>> {
    let mut all = HashSet::new();
    for h in hits {
        h.source.with(|b| {
            all.extend(b.list.iter().filter_map(|d| match &d.name {
                Name::Custom(n) => Some(n.clone()),
                _ => None,
            }));
        });
    }
    all
}
/// All custom names that some rules say or ask for, with some more that only
/// look like one.
fn names_in(hits: &[Hit]) -> Option<HashSet<String>> {
    let mut all: HashSet<String> = names_said(hits).iter().map(|n| n.to_string()).collect();
    let mut is_plain = true;
    for h in hits {
        h.source.with(|b| {
            for d in &b.list {
                if !matches!(d.name, Name::Custom(_)) {
                    continue;
                }
                let t = d.val.shown();
                is_plain &= !t.contains('\\');
                let is_part =
                    |c: char| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
                let parts = t.split(|c| !is_part(c)).filter(|w| w.starts_with("--"));
                all.extend(parts.map(str::to_string));
            }
        });
    }
    is_plain.then_some(all)
}
/// The properties that lengths hang on: units of letters on both, those of
/// lines on the second.
const ROUND: [&str; 2] = ["font-size", "line-height"];
/// Finds out whether one of these is said by a custom property that is a
/// length in shares of it, and gives all that lead back there.
fn circles(
    vm: &mut Vm,
    k: Key,
    hits: &[Hit],
    by_font: &[(Rc<str>, String)],
) -> ([bool; 2], HashSet<Rc<str>>) {
    let is_root = above(vm, k).is_none();
    let hangs = |t: &str, on_lines: bool| {
        super::value::tokens(t).iter().any(|t| match &t.t {
            kobo_dom::token::Token::Dimension(_, u) => {
                let u = u.to_ascii_lowercase();
                let of_root = u.starts_with('r');
                let is_line = u.ends_with("lh");
                (is_root || !of_root) && (is_line || !on_lines) && hangs_on_font(&format!("1{u}"))
            }
            _ => false,
        })
    };
    // What each says, by the declaration that counts.
    let mut said: HashMap<Rc<str>, Found> = HashMap::new();
    for h in hits {
        h.source.with(|b| {
            for (at, d) in b.list.iter().enumerate() {
                if let Name::Custom(n) = &d.name {
                    let f = found_in(h, d, at);
                    if said.get(n).is_none_or(|o| o.weight <= f.weight) {
                        said.insert(n.clone(), f);
                    }
                }
            }
        });
    }
    let named = |t: &str| -> Vec<Rc<str>> {
        let toks = super::value::tokens(t);
        let all = toks.iter().filter_map(|t| match &t.t {
            kobo_dom::token::Token::Ident(n) if n.starts_with("--") => Some(Rc::from(&**n)),
            _ => None,
        });
        all.collect()
    };
    let mut out = [false; 2];
    let mut all = HashSet::new();
    for (i, p) in ROUND.iter().enumerate() {
        let group = done(vm, k).group.clone();
        let p = props::id(p);
        let last = found(&group.hits, &[Name::Long(p)]).pop();
        let Some(Val::Var(t) | Val::Pending(_, t)) = last.map(|f| f.val) else {
            continue;
        };
        // Each with the one that leads to it.
        let mut way: Vec<(Rc<str>, usize)> = Vec::new();
        way.extend(named(&t).into_iter().map(|n| (n, usize::MAX)));
        let mut met: HashSet<Rc<str>> = way.iter().map(|w| w.0.clone()).collect();
        let mut at = 0;
        while let Some((n, _)) = way.get(at).cloned() {
            if let Some(f) = said.get(&n) {
                for x in named(f.val.shown()) {
                    if met.insert(x.clone()) {
                        way.push((x, at));
                    }
                }
            }
            at += 1;
        }
        for j in 0..way.len() {
            let mut back = |b: &(Rc<str>, String)| b.0 == way[j].0 && hangs(&b.1, i == 1);
            if !by_font.iter().any(&mut back) {
                continue;
            }
            out[i] = true;
            let mut j = j;
            while let Some((n, from)) = way.get(j) {
                if said.contains_key(n) {
                    all.insert(n.clone());
                }
                j = *from;
            }
        }
    }
    (out, all)
}
/// Tells also which of them are lengths by the font in `env`, with what they
/// said. What they
/// hang on of what is further out goes into `asked`.
#[allow(clippy::too_many_arguments)]
fn own_customs(
    vm: &mut Vm,
    k: Key,
    hits: &[Hit],
    known: &Rc<Known>,
    up: Option<Rc<Customs>>,
    env: &Env,
    mut asked: Option<&mut HashSet<Rc<str>>>,
    round: &HashSet<Rc<str>>,
) -> (Rc<Customs>, Vec<(Rc<str>, String)>) {
    // There may be hundreds of them, so all are looked for at once.
    let mut open: HashMap<Rc<str>, Vec<Found>> = HashMap::new();
    for h in hits {
        h.source.with(|b| {
            for (at, d) in b.list.iter().enumerate() {
                if let Name::Custom(n) = &d.name {
                    let all = open.entry(n.clone()).or_default();
                    all.push(found_in(h, d, at));
                }
            }
        });
    }
    if let (Some(u), true) = (&up, open.is_empty()) {
        return (u.taken_over(), Vec::new());
    }
    for all in open.values_mut() {
        all.sort_by_key(|f| f.weight);
    }
    let mut map = Customs::within(up.as_ref(), known);
    let mut by_font = Vec::new();
    let up = up.unwrap_or_default();
    // Those that others need come first. What goes round in a circle is
    // nothing: `low` is the outermost one on the way that one leads back to,
    // and those that do are held until that one is done.
    let mut order: Vec<Rc<str>> = open.keys().cloned().collect();
    order.sort();
    let is_own: HashSet<Rc<str>> = match asked {
        Some(_) => order.iter().cloned().collect(),
        None => HashSet::new(),
    };
    for n in order {
        let mut stack = vec![(n, usize::MAX)];
        let mut held: Vec<(Rc<str>, usize)> = Vec::new();
        while let Some((n, before)) = stack.last().cloned() {
            let here = stack.len() - 1;
            let mut low = before;
            let Some(all) = open.get(&n) else {
                stack.pop();
                continue;
            };
            let reg = known.find(&n);
            let mut look = |x: &str| match open.get_key_value(x) {
                Some((x, _)) => {
                    let on_way = stack.iter().position(|s| s.0 == *x);
                    let back = held.iter().find(|h| h.0 == *x).map(|h| h.1);
                    match on_way.or(back) {
                        Some(at) => {
                            low = low.min(at);
                            Look::Circle
                        }
                        None => Look::Later(x.clone()),
                    }
                }
                None => {
                    if let Some(asked) = asked.as_mut().filter(|_| !is_own.contains(x)) {
                        asked.insert(x.into());
                    }
                    map.look(x)
                }
            };
            let mut told = is_told_instead(hits, &n);
            let done = match all.last().map(|f| &f.val) {
                _ if round.contains(&n) => Custom::Initial,
                // Nothing is left once all that counted was reverted.
                None => Custom::Unset,
                // White space that was written is something, while a function
                // may come to nothing at all.
                Some(Val::Text(t)) if t.is_empty() => Custom::Is(" ".into()),
                Some(Val::Text(t)) => read_custom(t, || t.clone()),
                Some(v) => match (Here {
                    vm: &mut *vm,
                    k,
                    name: &n,
                    by: By::Env(env),
                    look: &mut look,
                })
                .fill(v.shown())
                {
                    Ok(f) => {
                        told |= f.told;
                        // What a function gives may end with white space.
                        let t = f.text.trim_start();
                        read_custom(t, || t.into())
                    }
                    Err(Stop::Nothing) => Custom::Nothing,
                    Err(Stop::Needs(x)) => {
                        stack[here].1 = low;
                        stack.push((x, usize::MAX));
                        continue;
                    }
                },
            };
            if low < here {
                stack.pop();
                stack[here - 1].1 = stack[here - 1].1.min(low);
                held.push((n, low));
                continue;
            }
            if low == here {
                stack.pop();
                let from = held.iter().position(|h| h.1 >= here);
                let all = held.split_off(from.unwrap_or(held.len()));
                for x in all.into_iter().map(|h| h.0).chain([n]) {
                    open.remove(&x);
                    if let Some(asked) = &mut asked {
                        asked.insert(x.clone());
                    }
                    fall_back(&mut map, &up, known, &x);
                }
                continue;
            }
            let inherits = reg.is_none_or(|r| r.inherits);
            if let (Some(asked), false) = (&mut asked, matches!(done, Custom::Is(_))) {
                asked.insert(n.clone());
            }
            match done {
                Custom::Revert(word) => {
                    if let Some(all) = open.get_mut(&n) {
                        go_back(all, word);
                    }
                    continue;
                }
                Custom::Initial => initial_custom(&mut map, known, &n),
                Custom::Unset if !inherits => initial_custom(&mut map, known, &n),
                Custom::Unset | Custom::Inherit => match up.get(&n) {
                    Some(v) => map.set(n.clone(), Some(v)),
                    None => initial_custom(&mut map, known, &n),
                },
                Custom::Nothing => fall_back(&mut map, &up, known, &n),
                Custom::Is(t) => {
                    let t = match reg.filter(|r| !r.is_open()) {
                        Some(r) => r.read(&t).map(|(read, is)| {
                            if hangs_on_font(&t) {
                                by_font.push((n.clone(), t.to_string()));
                            }
                            let t = with_places(vm, k, read);
                            let t = typed(&t, is, env);
                            // Whoever uses it does so from somewhere else.
                            let is_named = matches!(is, Is::Text | Is::Picture);
                            if !is_named || !t.contains("url(") {
                                return t.into();
                            }
                            let said = open.get(&n).and_then(|all| all.last());
                            let Some(source) = said.map(|f| f.source.clone()) else {
                                return t.into();
                            };
                            let from = starts_from(vm, k, home_of(&source));
                            compute::addresses(&t, &from).into()
                        }),
                        None => Some(t),
                    };
                    match t {
                        Some(t) => {
                            map.tell(&n, told);
                            map.set(n.clone(), Some(t));
                        }
                        None => fall_back(&mut map, &up, known, &n),
                    }
                }
            }
            open.remove(&n);
            stack.pop();
        }
    }
    (map.done(), by_font)
}
/// Whether this is what [`say_instead`] had to say, with text from an attribute
/// in it.
fn is_told_instead(hits: &[Hit], n: &Rc<str>) -> bool {
    let is_it = |d: &Decl| matches!(&d.name, Name::Custom(x) if x == n);
    let mut last = hits.iter().rev().take_while(|h| is_instead(h));
    last.any(|h| h.steps == TOLD && h.source.with(|b| b.list.iter().any(is_it)))
}
enum Custom {
    Is(Rc<str>),
    Nothing,
    Initial,
    Inherit,
    Unset,
    Revert(&'static str),
}
fn read_custom(t: &str, whole: impl FnOnce() -> Rc<str>) -> Custom {
    let word = WIDE.iter().find(|w| t.trim().eq_ignore_ascii_case(w));
    match word.copied() {
        None => Custom::Is(whole()),
        Some("initial") => Custom::Initial,
        Some("inherit") => Custom::Inherit,
        Some("unset") => Custom::Unset,
        Some(w) => Custom::Revert(w),
    }
}
/// Takes away what a `revert` of some kind, the last of these, does not want.
fn go_back(all: &mut Vec<Found>, word: &str) {
    let Some(f) = all.pop() else { return };
    let layer = |f: &Found| (f.author, f.inline, f.layer, f.depth);
    match word {
        "revert" => all.retain(|x| f.author && !x.author),
        // The steps of a movement are above all layers.
        "revert-layer" if matches!(f.source, Source::Frame(..)) => {
            all.retain(|x| !matches!(x.source, Source::Frame(..)));
        }
        // What is important in a layer comes before all that later ones say,
        // so those are gone back over with it.
        "revert-layer" if f.weight.0 => all.retain(|x| {
            (x.author, x.depth) != (f.author, f.depth) || (x.inline, x.layer) < (f.inline, f.layer)
        }),
        "revert-layer" => all.retain(|x| layer(x) != layer(&f)),
        _ => all.retain(|x| match (&x.source, &f.source) {
            (Source::Rule(a, x), Source::Rule(b, y)) => {
                let (a, b) = (&a.entries[*x as usize], &b.entries[*y as usize]);
                !Rc::ptr_eq(&a.rule, &b.rule)
            }
            (Source::Frame(a, _), Source::Frame(b, _)) => !Rc::ptr_eq(a, b),
            (Source::Inline(_), Source::Inline(_)) => false,
            _ => true,
        }),
    }
}
/// The value of a property whose own cannot be used.
fn fall_back(map: &mut Customs, up: &Customs, known: &Known, n: &Rc<str>) {
    // Without a type there is nothing it could be instead.
    if known.find(n).is_some_and(Registered::is_open) {
        return map.set(n.clone(), None);
    }
    match (known.find(n).filter(|r| r.inherits), up.get(n)) {
        (Some(_), Some(v)) => map.set(n.clone(), Some(v)),
        _ => initial_custom(map, known, n),
    }
}
fn initial_custom(map: &mut Customs, known: &Known, n: &Rc<str>) {
    map.set(n.clone(), known.start(n));
}
/// Whether there is a length in it that the font of an element decides.
fn hangs_on_font(t: &str) -> bool {
    let of_font = [
        "em", "ex", "ch", "cap", "ic", "lh", "rem", "rex", "rch", "rcap", "ric", "rlh",
    ];
    super::value::tokens(t).iter().any(|t| match &t.t {
        kobo_dom::token::Token::Dimension(_, u) => {
            of_font.iter().any(|f| u.eq_ignore_ascii_case(f))
        }
        _ => false,
    })
}
/// Whether a size of a font is a share of that around it.
fn hangs_on_outer(t: &str) -> bool {
    let of_font = ["em", "ex", "ch", "cap", "ic", "lh"];
    super::value::tokens(t).iter().any(|t| match &t.t {
        kobo_dom::token::Token::Percent(_) => true,
        kobo_dom::token::Token::Dimension(_, u) => {
            of_font.iter().any(|f| u.eq_ignore_ascii_case(f))
        }
        kobo_dom::token::Token::Ident(w) => matches!(&**w, "larger" | "smaller"),
        _ => false,
    })
}
/// What a value with a type comes to.
fn typed(text: &str, is: Is, env: &Env) -> String {
    if matches!(is, Is::Word | Is::Text) {
        return text.into();
    }
    let t = super::grammar::resolve_math(text, env);
    if is == Is::Whole {
        let whole = |w: &str| match w.trim_end_matches(',').parse::<f64>() {
            Ok(n) => {
                let end = if w.ends_with(',') { "," } else { "" };
                super::value::number((n + 0.5).floor()) + end
            }
            Err(_) => w.into(),
        };
        return t.split(' ').map(whole).collect::<Vec<_>>().join(" ");
    }
    // These are other ones where another color is around, or in a dark scheme.
    if !super::color::is_fixed(&t) {
        return t;
    }
    let around = Around {
        current: BLACK,
        dark: false,
    };
    compute::colors(&t, &around)
}
/// A custom property of an element, by its name.
pub fn custom(vm: &mut Vm, k: Key, name: &str) -> Option<Rc<str>> {
    fresh(vm);
    base(vm, k);
    customs(vm, k).get(name)
}
/// The parts of the value of a custom property with a type, `None` for one
/// without.
pub fn custom_items(vm: &mut Vm, k: Key, name: &str, text: &str) -> Option<(Vec<String>, Is)> {
    registered(vm, k).find(name)?.items(text)
}
/// The same as a script gets to see it, with all colors as they are here.
pub fn custom_shown(vm: &mut Vm, k: Key, name: &str) -> String {
    let v = custom(vm, k, name).unwrap_or_default();
    let is_accented = super::accent::is_in(&v);
    if super::color::is_fixed(&v) {
        return v.to_string();
    }
    let known = registered(vm, k);
    if known.find(name).is_none_or(Registered::is_open) {
        return v.to_string();
    }
    let b = base(vm, k);
    let around = Around {
        current: b.color,
        dark: b.dark,
    };
    if is_accented {
        let v = super::accent::filled(vm, k, name, &v);
        return compute::colors(&v, &around);
    }
    compute::colors(&v, &around)
}
/// The type of a custom property, where it has one.
pub(super) fn syntax_of(vm: &mut Vm, k: Key, name: &str) -> Option<String> {
    Some(registered(vm, k).find(name)?.syntax.clone())
}
/// The custom properties whose values have others between them.
pub(super) fn typed_names(vm: &mut Vm, k: Key) -> Vec<Rc<str>> {
    let known = registered(vm, k);
    let typed = known.list.iter().filter(|r| !r.is_open());
    typed.map(|r| r.name.as_str().into()).collect()
}
/// A value that was worked out already, as computed ones are written.
pub(super) fn custom_written(vm: &mut Vm, k: Key, name: &str, v: &Rc<str>) -> Rc<str> {
    let syntax = syntax_of(vm, k, name).unwrap_or_default();
    match syntax.contains("<integer>") && !syntax.contains("<number>") {
        true => typed(v, Is::Whole, &base(vm, k).env).into(),
        false => v.clone(),
    }
}
pub fn custom_names(vm: &mut Vm, k: Key) -> Vec<Rc<str>> {
    fresh(vm);
    base(vm, k);
    customs(vm, k).names()
}

// ---- What the values come to ----

/// Where an element takes over values from: the element around it as the page
/// is shown, through shadow trees and slots.
pub fn above(vm: &mut Vm, k: Key) -> Option<Key> {
    if k.1 != 0 {
        if pseudo_name(vm, k.1).is_some_and(|p| p.name.starts_with("details-content::")) {
            return Some(details_content(vm, k.0));
        }
        return Some((k.0, super::views::around(page(vm), k)));
    }
    let dom = &page(vm).dom;
    if let Some(s) = dom.assigned_slot(k.0) {
        return Some((s, 0));
    }
    let p = dom.parent(k.0)?;
    if let Some(s) = dom.shadow(p) {
        return Some((s.host, 0));
    }
    let e = dom.element(p)?;
    if e.name.local == local_name!("details") && e.name.ns == ns!(html) && !first_summary(dom, k.0)
    {
        return Some(details_content(vm, p));
    }
    Some((p, 0))
}

/// Only the first summary is outside the details content slot. Look back
/// only for summaries, so that all the children together take linear time.
pub(crate) fn first_summary(dom: &Dom, n: NodeId) -> bool {
    let summary = |c| dom.is_html(c, &local_name!("summary"));
    summary(n) && !std::iter::successors(dom.prev(n), |c| dom.prev(*c)).any(summary)
}
fn details_content(vm: &mut Vm, n: NodeId) -> Key {
    thread_local! {
        static SLOT: Rc<PseudoElement> = Rc::new(PseudoElement {
            name: "details-content".into(),
            arg: None,
        });
    }
    (n, SLOT.with(|slot| pseudo(vm, slot)))
}
/// The elements from the outermost one that is not done to this one.
fn line(vm: &mut Vm, k: Key, done: impl Fn(&Styles, &Key) -> bool) -> impl Iterator<Item = Key> {
    // When the parent is ready, the element itself needs no allocation.
    let mut out = Vec::new();
    let mut at = k;
    while let Some(u) = above(vm, at) {
        if done(styles(vm), &u) {
            break;
        }
        out.push(u);
        at = u;
    }
    out.into_iter().rev().chain(std::iter::once(k))
}
fn plain_env(vm: &mut Vm, n: NodeId) -> Env {
    let doc = page(vm).dom.node(n).doc;
    let o = super::watch::screen_of(vm, doc);
    Env {
        em: 16.0,
        rem: 16.0,
        lh: 18.0,
        rlh: 18.0,
        width: o.width,
        height: o.height,
        letters: Default::default(),
        root_letters: Default::default(),
        around: [o.width, o.height],
        vertical: false,
    }
}
pub fn base(vm: &mut Vm, k: Key) -> Rc<Base> {
    if let Some(b) = styles(vm).base_of(k) {
        return b;
    }
    for k in line(vm, k, |s, k| s.base_of(*k).is_some()) {
        let d = done(vm, k);
        if d.base.get().is_none() {
            let b = Rc::new(own_base(vm, k));
            let _ = d.base.set(b);
        }
    }
    match styles(vm).base_of(k) {
        Some(b) => b,
        None => Rc::new(own_base(vm, k)),
    }
}
/// Whether an element is a part of a drawing, and not the drawing itself.
fn is_in_drawing(vm: &mut Vm, n: NodeId) -> bool {
    let up = above(vm, (n, 0));
    let dom = &page(vm).dom;
    let is_svg = |n: NodeId| dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    is_svg(n) && up.is_some_and(|u| is_svg(u.0))
}
/// How high lines are that nobody has said anything about.
const USUAL: f64 = 1.15;
/// The lengths that hang on the font of an element, how many times that font
/// its lines are high, and what else is known of the font.
fn own_font(vm: &mut Vm, k: Key, up: Option<&Base>, outer: &Env) -> (Env, LineHeight, OwnFont) {
    // These are about no side of the box, so nothing asks for its base.
    let own = match raw(vm, k, props::id("zoom")) {
        Raw::Given(t, _) => compute::zoom(&t),
        _ => 1.0,
    };
    let around = up.map_or(1.0, |b| b.zoom);
    let mut zoom = (own * around).clamp(0.01, 100.0);
    if zoom != 1.0 && is_in_drawing(vm, k.0) {
        // A drawing is enlarged as a whole, and with it all lengths in it.
        zoom = 1.0;
    }
    let mut given = |name: &str| match raw(vm, k, props::id(name)) {
        Raw::Given(t, _) => Some(Some(t)),
        Raw::Initial => Some(None),
        Raw::Inherit => None,
    };
    // The size is worked out as if there were no zoom.
    let mut plain = *outer;
    plain.em /= around;
    plain.lh /= around;
    let outer = &plain;
    let mut env = *outer;
    let family = match given("font-family") {
        Some(t) => t.unwrap_or_default(),
        None => up.map_or_else(Rc::default, |b| b.family.clone()),
    };
    // Text of a typewriter is smaller unless its size is told in pixels, as
    // its letters look larger than others.
    let is_typed = |f: &str| f.trim().eq_ignore_ascii_case("monospace");
    let typed = is_typed(&family);
    let mut size = up.map_or(Size::Word(3), |b| b.size);
    let (outer_depth, outer_compact) = up.map_or((0, false), |b| (b.depth, b.compact));
    let depth = match given("math-depth") {
        Some(t) => {
            let t = t.unwrap_or_default();
            let more = t.strip_prefix("add(").and_then(|t| t.strip_suffix(')'));
            // A computed integer rounds ties towards positive infinity.
            let number = |t: &str| {
                t.trim().parse::<i32>().ok().or_else(|| {
                    let n = super::grammar::resolve_math(t, outer);
                    n.trim()
                        .parse::<f64>()
                        .ok()
                        .map(|n| (n + 0.5).floor() as i32)
                })
            };
            match (&*t, more) {
                ("auto-add", _) => outer_depth + i32::from(outer_compact),
                (_, Some(n)) => outer_depth.saturating_add(number(n).unwrap_or(0)),
                (t, _) => number(t).unwrap_or(0),
            }
        }
        None => outer_depth,
    }
    .clamp(-50, 50);
    let compact = match given("math-style") {
        Some(t) => t.as_deref() == Some("compact"),
        None => outer_compact,
    };
    env.em = match given("font-size") {
        // Scripts are smaller than what they stand at, and scripts of those
        // smaller again.
        Some(Some(t)) if &*t == "math" => {
            if depth != outer_depth && size != Size::Fixed {
                size = Size::Share;
            }
            let steps = f64::from(depth - outer_depth);
            (outer.em * 0.71f64.powf(steps)).clamp(0.0, 1e6)
        }
        Some(Some(t)) => {
            size = match compute::size_word(&t) {
                Some(n) => Size::Word(n),
                None if size == Size::Fixed || !hangs_on_outer(&t) => Size::Fixed,
                None => Size::Share,
            };
            compute::font_size(&t, outer)
        }
        Some(None) => {
            size = Size::Word(3);
            16.0
        }
        None => outer.em,
    };
    let changes = up.map_or(typed, |b| is_typed(&b.family) != typed);
    env.em = match (size, typed) {
        (Size::Word(n), true) => compute::TYPED[n],
        (Size::Word(n), false) if changes => compute::SIZES[n].1,
        (Size::Share, true) if changes => env.em * 13.0 / 16.0,
        (Size::Share, false) if changes => env.em * 16.0 / 13.0,
        _ => env.em,
    };
    env.em *= zoom;
    if up.is_none() {
        env.rem = env.em / zoom;
    }
    // Lines are as high as the font asks for unless it is said.
    env.lh = outer.lh * zoom;
    let mut length = env.lh;
    let lines = match given("line-height") {
        Some(Some(t)) => {
            // What hangs on the font has been enlarged with it.
            let t = match zoom == 1.0 {
                true => t,
                false => compute::zoomed(&t, zoom).into(),
            };
            if let Some(n) = compute::lines(&t, &env) {
                LineHeight::Number(n)
            } else if let Some(n) = compute::line_height(&t, &env) {
                length = n;
                LineHeight::Length
            } else {
                LineHeight::Normal
            }
        }
        Some(None) => LineHeight::Normal,
        None => up.map_or(LineHeight::Normal, |b| b.lines),
    };
    let weight = match given("font-weight") {
        Some(Some(t)) => {
            let t = super::grammar::resolve_math(&t, outer);
            compute::font_weight(&t, up.map_or(400.0, |b| b.weight))
        }
        Some(None) => 400.0,
        None => up.map_or(400.0, |b| b.weight),
    };
    thread_local! {
        static ADJUST: u16 = props::id("font-size-adjust");
    }
    let adjust = match was_named(&[ADJUST.with(|p| *p)]) {
        true => match given("font-size-adjust") {
            Some(t) => t.and_then(|t| adjust(&super::grammar::resolve_math(&t, outer))),
            None => up.and_then(|b| b.adjust),
        },
        false => None,
    };
    // A normal line has the same pixel-rounded metrics as the line box.
    // Reuse the parent's measurement when neither face nor size changed.
    let mut normal = env.lh;
    let upright = match given("text-orientation") {
        Some(t) => t.as_deref() == Some("upright"),
        None => up.is_some_and(|b| b.mode.upright),
    };
    let is_standing = outer.vertical && upright;
    if up.is_none_or(|b| {
        b.family != family
            || (b.mode.vertical && b.mode.upright) != is_standing
            || b.weight != weight
            || b.adjust != adjust
            || (lines == LineHeight::Normal && (b.lines != lines || b.env.em != env.em))
    }) {
        (env.letters, normal) = font_units(vm, &family, weight, env.em, adjust, is_standing);
    }
    env.lh = match lines {
        LineHeight::Normal => normal,
        LineHeight::Length => length,
        LineHeight::Number(n) => n * env.em,
    };
    if up.is_none() {
        env.rlh = env.lh / zoom;
        env.root_letters = env.letters;
    }
    let font = OwnFont {
        depth,
        compact,
        family,
        weight,
        size,
        zoom,
        adjust,
    };
    (env, lines, font)
}
/// What the values of an element start from: those around it.
fn outer_env(vm: &mut Vm, k: Key) -> (Option<Rc<Base>>, Env) {
    let around = above(vm, k);
    let up = around.and_then(|u| styles(vm).base_of(u));
    let mut outer = match &up {
        Some(b) => b.env,
        None => plain_env(vm, k.0),
    };
    if let Some(u) = around {
        outer.around = containers::around(page(vm), u.0, outer.around);
    }
    (up, outer)
}
fn own_base(vm: &mut Vm, k: Key) -> Base {
    let (up, mut outer) = outer_env(vm, k);
    // These are about no side of the box, so nothing asks for this base.
    let given = |vm: &mut Vm, name: &str| match raw(vm, k, props::id(name)) {
        Raw::Given(t, _) => Some(Some(t)),
        Raw::Initial => Some(None),
        Raw::Inherit => None,
    };
    let word = |vm: &mut Vm, name: &str| given(vm, name).map(|t| t.unwrap_or_default());
    let mut mode = up.as_ref().map_or(Mode::default(), |b| b.mode);
    if let Some(w) = word(vm, "writing-mode") {
        mode.vertical = !matches!(&*w, "" | "horizontal-tb");
        mode.block_from_far = matches!(&*w, "vertical-rl" | "sideways-rl");
        mode.upward = &*w == "sideways-lr";
    }
    if let Some(d) = word(vm, "direction") {
        mode.right_to_left = &*d == "rtl";
    }
    if let Some(t) = word(vm, "text-orientation") {
        mode.upright = &*t == "upright";
    }
    outer.vertical = mode.vertical;
    let (env, lines, font) = own_font(vm, k, up.as_deref(), &outer);
    let prefers = super::watch::screen(vm).dark;
    let scheme = given(vm, "color-scheme");
    let is_plain = match &scheme {
        Some(t) => t.as_deref().is_none_or(|t| t == "normal"),
        None => up.is_none(),
    };
    let scheme = match is_plain {
        true => {
            let said = super::scheme::of(page(vm), k.0);
            said.map(|t| Some(t.into())).or(scheme)
        }
        false => scheme,
    };
    let dark = match scheme {
        Some(t) => t.is_some_and(|t| {
            let has = |w: &str| t.split(' ').any(|x| x == w);
            has("dark") && (prefers || !has("light"))
        }),
        None => up.as_ref().is_some_and(|b| b.dark),
    };
    let around = Around {
        current: up.as_ref().map_or(BLACK, |b| b.color),
        dark,
    };
    let said = given(vm, "color");
    let said = match said {
        Some(Some(t)) if super::accent::is_in(&t) => {
            let accent = given(vm, "accent-color");
            let t = super::accent::in_color(vm, k, &t, accent, (&around, &env));
            Some(Some(Rc::from(t)))
        }
        said => said,
    };
    let color = match said {
        Some(Some(t)) => color::parse_with(&t, &env)
            .and_then(|c| c.resolve(&around))
            .unwrap_or(around.current),
        Some(None) => color::parse(props::long(props::id("color")).initial)
            .and_then(|c| c.resolve(&around))
            .unwrap_or(BLACK),
        None => around.current,
    };
    Base {
        env,
        color,
        dark,
        mode,
        weight: font.weight,
        lines,
        family: font.family,
        size: font.size,
        depth: font.depth,
        compact: font.compact,
        zoom: font.zoom,
        adjust: font.adjust,
    }
}

/// The computed value of a longhand, as a script reads it.
pub fn value(vm: &mut Vm, k: Key, p: u16) -> Rc<str> {
    fresh(vm);
    value_now(vm, k, p)
}
fn value_now(vm: &mut Vm, k: Key, p: u16) -> Rc<str> {
    if k.1 != 0 && is_painted_over(vm, k.1) {
        if let Some(at) = says_of_highlight(vm, k, p) {
            return own_value(vm, at, p);
        }
    }
    own_value(vm, k, p)
}
/// Whether a property says how large letters are and how far apart lines. Text
/// that is only painted in another way stays where it is.
fn is_of_letters(name: &str) -> bool {
    name == "line-height" || name.starts_with("font-")
}
/// Whether a pseudo-element is no box, but text of the element that is painted
/// in another way.
fn is_painted_over(vm: &mut Vm, which: u16) -> bool {
    pseudo_name(vm, which).is_some_and(|w| {
        matches!(
            &*w.name,
            "highlight"
                | "selection"
                | "target-text"
                | "search-text"
                | "spelling-error"
                | "grammar-error"
        )
    })
}
/// The key of the look that a highlight with this name has on an element, or of
/// that for all names. `None` where no sheet speaks of either.
pub fn highlight(vm: &mut Vm, n: NodeId, name: &str) -> Option<Key> {
    fresh(vm);
    let mut place = |arg: Option<&str>| {
        let is_it = |p: &Rc<PseudoElement>| &*p.name == "highlight" && p.arg.as_deref() == arg;
        styles(vm).pseudos.iter().position(is_it)
    };
    let i = place(Some(name)).or_else(|| place(None))?;
    Some((n, u16::try_from(i + 1).ok()?))
}
/// Which of the looks of a highlight has something to say of a property: that
/// for the element, that for all names there, or the same of an element further
/// out. All of them are taken over that way, also properties that otherwise
/// are not.
pub fn says_of_highlight(vm: &mut Vm, k: Key, p: u16) -> Option<Key> {
    let name = pseudo_name(vm, k.1)?;
    let any = name.arg.as_ref().and_then(|_| {
        let all = &styles(vm).pseudos;
        let is_it = |x: &Rc<PseudoElement>| x.arg.is_none() && x.name == name.name;
        u16::try_from(all.iter().position(is_it)? + 1).ok()
    });
    let mut at = Some((k.0, 0));
    while let Some((n, _)) = at {
        for which in std::iter::once(k.1).chain(any) {
            let k = (n, which);
            if group(vm, k).names().has(p) && !matches!(raw(vm, k, p), Raw::Inherit) {
                return Some(k);
            }
        }
        at = above(vm, (n, 0));
    }
    None
}
/// What an attribute of a shape says of a property. Elements that match the
/// same rules share what is kept of them, but each has its own attributes, so
/// this is asked for first and never kept.
fn shape_value(vm: &mut Vm, k: Key, p: u16) -> Option<Rc<str>> {
    if k.1 != 0 || !super::hints::is_of_shape(p) {
        return None;
    }
    let e = page(vm).dom.element(k.0)?;
    if e.name.ns != ns!(svg) {
        return None;
    }
    let group = group(vm, k);
    if group.names().has(p) {
        // Height and width are looked for together, as either may be the one
        // along the lines, but only one of them may be told.
        let names = same_side(vm, k, p);
        if props::group(p).is_none() || !found(&group.hits, &names).is_empty() {
            return None;
        }
    }
    let t = super::hints::of_shape(page(vm), k.0, props::long(p).name)?;
    let b = base(vm, k);
    Some(compute::value(vm, k, p, &t, "", &b).into())
}
fn own_value(vm: &mut Vm, k: Key, p: u16) -> Rc<str> {
    if let Some(v) = shape_value(vm, k, p) {
        return v;
    }
    let here = styles(vm).done_of(k);
    if let Some(v) = here.and_then(|d| d.value(p)) {
        return v;
    }
    let ready = here.and_then(|d| d.base.get()).cloned();
    let had_base = ready.is_some();
    let initial = ready.unwrap_or_else(|| base(vm, k));
    if props::long(p).name == "font-size" {
        // It may be another even where nothing is said of it, by the family.
        let v: Rc<str> = (super::value::number(initial.env.em) + "px").into();
        done(vm, k).keep(p, v.clone());
        return v;
    }
    // Out to the element that says what it is, and back.
    let mut takers = Vec::new();
    let mut at = k;
    let v = loop {
        if at != k {
            if let Some(v) = shape_value(vm, at, p) {
                break v;
            }
        }
        // Computing a missing base can itself populate the value cache.
        if at != k || !had_base {
            if let Some(v) = done(vm, at).value(p) {
                break v;
            }
        }
        let own = match raw(vm, at, p) {
            Raw::Inherit => match above(vm, at) {
                Some(u) => {
                    takers.push(at);
                    at = u;
                    continue;
                }
                None => None,
            },
            Raw::Initial => None,
            Raw::Given(t, base) => Some((t, base)),
        };
        let b = if at == k { initial } else { base(vm, at) };
        let (t, from): (Rc<str>, Rc<str>) = match own {
            Some((t, from)) => (by_outer_font(vm, at, p, t, &b.env), from),
            None => (props::long(p).initial.into(), "".into()),
        };
        let v: Rc<str> = compute::value(vm, at, p, &t, &from, &b).into();
        done(vm, at).keep(p, v.clone());
        break v;
    };
    let mut last = v;
    while let Some(t) = takers.pop() {
        last = compute::inherited(vm, t, p, last);
        done(vm, t).keep(p, last.clone());
    }
    last
}
/// What a property would be if nothing moved. Transforms keep their functions,
/// as those say which way a movement goes.
pub(super) fn apart(vm: &mut Vm, k: Key, p: &Name) -> Rc<str> {
    fresh(vm);
    let group = done(vm, k).group.clone();
    let is_moved = group.hits.iter().any(|h| h.moved);
    match p {
        Name::Long(l) if props::long(*l).name != "transform" => {
            match is_moved && group.names().has(*l) {
                true => as_if(vm, k, p, None),
                false => value_now(vm, k, *l),
            }
        }
        Name::Custom(n) if !is_moved => custom_shown(vm, k, n).into(),
        _ => as_if(vm, k, p, None),
    }
}
/// How long the em of an element is, by which its keyframes may go.
pub(super) fn em(vm: &mut Vm, k: Key) -> f64 {
    fresh(vm);
    base(vm, k).env.em
}
/// The marks of its custom properties.
pub(super) fn marks(vm: &mut Vm, k: Key) -> [u128; 2] {
    fresh(vm);
    customs(vm, k).marks()
}
/// What says something of the font itself goes by the one further out, and how
/// high lines are by that of those.
fn by_outer_font(vm: &mut Vm, k: Key, p: u16, t: Rc<str>, own: &Env) -> Rc<str> {
    let name = props::long(p).name;
    let env = match name {
        "line-height" if t.contains("lh") => {
            let (up, outer) = outer_env(vm, k);
            let is_root = above(vm, k).is_none();
            Env {
                // It is enlarged with all other lengths after this.
                lh: outer.lh / up.map_or(1.0, |b| b.zoom),
                rlh: if is_root { outer.rlh } else { own.rlh },
                ..*own
            }
        }
        _ if name.starts_with("font-") && t.contains('(') => outer_env(vm, k).1,
        _ => return t,
    };
    super::grammar::resolve_math(&t, &env).into()
}
/// A value as it was declared, where it takes nothing over any more.
pub fn given(vm: &mut Vm, k: Key, p: u16) -> Rc<str> {
    given_at(vm, k, p).0
}
/// The same with the element that it is said of.
pub fn given_at(vm: &mut Vm, k: Key, p: u16) -> (Rc<str>, Key) {
    let mut at = k;
    loop {
        match raw(vm, at, p) {
            Raw::Given(t, _) => return (t, at),
            Raw::Inherit => match above(vm, at) {
                Some(u) => at = u,
                None => return (props::long(p).initial.into(), at),
            },
            Raw::Initial => return (props::long(p).initial.into(), at),
        }
    }
}
/// Whether something important has the last word on a property, whatever moves.
pub(super) fn is_firm(vm: &mut Vm, k: Key, names: &[Name]) -> bool {
    fresh(vm);
    let all = found(&group(vm, k).hits, names);
    all.last().is_some_and(|f| f.weight.0)
}
/// What a longhand comes to on an element without its animations, or if one of
/// their keyframes had the last word. What a transformation does is told as it
/// was said, as that says more of the way than where it leads.
pub(super) fn as_if(vm: &mut Vm, k: Key, p: &Name, said: Option<(Val, Source)>) -> Rc<str> {
    fresh(vm);
    let mut hits: Vec<Hit> = {
        let group = done(vm, k).group.clone();
        if let (Name::Long(p), None) = (p, &said) {
            // Where nothing moves this has been found out before.
            if !group.hits.iter().any(|h| h.moved) {
                let said = raw(vm, k, *p);
                return come_to(vm, k, *p, said);
            }
        }
        // What else moves here is where it is, see [`say_instead`].
        let is_other =
            |h: &Hit| is_instead(h) && h.source.with(|b| b.list.iter().all(|d| d.name != *p));
        let all = group.hits.iter();
        all.filter(|h| !h.moved || is_other(h)).cloned().collect()
    };
    let p = match p {
        Name::Long(p) => *p,
        Name::Custom(n) => {
            hits.extend(said.map(|(_, source)| Hit {
                source,
                author: true,
                depth: 0,
                inline: false,
                moved: true,
                steps: 0,
            }));
            let up = above(vm, k).map(|u| customs(vm, u));
            let (known, b) = (registered(vm, k), base(vm, k));
            let none = HashSet::new();
            let (all, _) = own_customs(vm, k, &hits, &known, up, &b.env, None, &none);
            styles(vm).met_told |= all.is_told(n);
            return all.get(n).unwrap_or_default();
        }
    };
    let names = same_side(vm, k, p);
    let mut all = found(&hits, &names);
    if let Some((val, source)) = said {
        all.push(Found {
            weight: all.last().map_or(Weight::default(), |f| f.weight),
            val,
            source,
            author: true,
            inline: false,
            layer: u32::MAX,
            depth: 0,
        });
    }
    let said = raw_of(vm, k, p, &names, &mut all);
    come_to(vm, k, p, said)
}
/// What is known of some elements, put aside so that they can have other values
/// for a moment.
pub(super) struct Aside(Vec<(Key, Rc<Done>)>);
/// The mark of what is said instead for a moment, in [`Hit::steps`].
const INSTEAD: u32 = u32::MAX;
/// The same for a custom property with text from an attribute in it.
const TOLD: u32 = INSTEAD - 1;
/// Rules in a scope may have such numbers as well, for how near it begins.
fn is_instead(h: &Hit) -> bool {
    h.moved && h.steps >= TOLD
}
/// Whether a custom property that somebody asked for on the way to a value, as
/// it is somewhere between others, had text from an attribute in it. It is
/// asked once.
pub(super) fn has_met_told(vm: &mut Vm) -> bool {
    std::mem::take(&mut styles(vm).met_told)
}
pub(super) fn meet_told(vm: &mut Vm) {
    styles(vm).met_told = true;
}
/// Has the values of these elements worked out anew when somebody asks for them,
/// from the outermost one on. [`put_back`] has to follow.
pub(super) fn put_aside(vm: &mut Vm, all: &[Key]) -> Aside {
    let old: Vec<(Key, Rc<Done>)> = all.iter().map(|k| (*k, done(vm, *k))).collect();
    for (k, d) in &old {
        let new = Done {
            group: d.group.clone(),
            ..Done::default()
        };
        set_done(vm, *k, Rc::new(new));
    }
    Aside(old)
}
/// Has an element be under these rules, until [`put_back`].
pub(super) fn put_under(vm: &mut Vm, k: Key, group: Rc<Group>) -> Aside {
    let old = Aside(vec![(k, done(vm, k))]);
    let new = Done {
        group,
        ..Done::default()
    };
    set_done(vm, k, Rc::new(new));
    old
}
pub(super) fn put_back(vm: &mut Vm, old: Aside) {
    for (k, d) in old.0 {
        set_done(vm, k, d);
    }
}
/// An element that was put aside says this too, above all else.
/// Each comes with whether text from an attribute is in it.
pub(super) fn say_instead(vm: &mut Vm, k: Key, all: Vec<(Name, Rc<str>, bool)>) {
    let old = done(vm, k).group.clone();
    let mut group = Group::default();
    let own = old.hits.iter().filter(|h| !is_instead(h));
    group.hits.extend(own.cloned());
    group
        .hits
        .extend(all.into_iter().map(|(name, text, is_told)| {
            let list = vec![Decl {
                name,
                val: Val::Text(text),
                important: true,
            }];
            let block = decl::Block {
                list,
                ..decl::Block::default()
            };
            Hit {
                source: Source::Inline(Rc::new(RefCell::new(block))),
                author: true,
                depth: 0,
                inline: true,
                moved: true,
                steps: if is_told { TOLD } else { INSTEAD },
            }
        }));
    let new = Done {
        group: Rc::new(group),
        ..Done::default()
    };
    set_done(vm, k, Rc::new(new));
}
fn set_done(vm: &mut Vm, k: Key, new: Rc<Done>) {
    let connected = page(vm).dom.node(k.0).connected;
    let kept = styles(vm).kept_of(connected).get_mut(&k.0);
    if let Some(d) = kept.and_then(|e| e.done.iter_mut().find(|d| d.0 == k.1)) {
        d.1 = new;
    }
}
/// The value of a longhand as a transition goes by it, and whether that is the
/// color of the letters, whichever it is.
pub(super) fn to_go_by(vm: &mut Vm, k: Key, p: &Name) -> Going {
    // What is seen on its way is laid over the rules.
    let is_seen = super::motion::is_on(page(vm));
    let going = |text, by_letters| Going {
        text,
        by_letters,
        is_told: false,
    };
    let p = match p {
        Name::Long(p) => *p,
        Name::Custom(n) => {
            let by_letters = custom(vm, k, n).is_some_and(|t| &*t == "currentcolor");
            let text = match is_seen {
                true => apart(vm, k, &Name::Custom(n.clone())),
                false => custom_shown(vm, k, n).into(),
            };
            return Going {
                is_told: customs(vm, k).is_told(n),
                ..going(text, by_letters)
            };
        }
    };
    let name = props::long(p).name;
    if name == "transform" {
        return going(as_if(vm, k, &Name::Long(p), None), false);
    }
    if name.starts_with("min-") && &*given(vm, k, p) == "auto" {
        return going("auto".into(), false);
    }
    let by_letters = name.ends_with("-color") && {
        fresh(vm);
        let group = group(vm, k);
        let said = match is_seen && group.hits.iter().any(|h| h.moved) {
            true => {
                let still = group.hits.iter().filter(|h| !h.moved);
                let still: Vec<Hit> = still.cloned().collect();
                let names = same_side(vm, k, p);
                raw_of(vm, k, p, &names, &mut found(&still, &names))
            }
            false => raw(vm, k, p),
        };
        matches!(said, Raw::Given(t, _) if t.eq_ignore_ascii_case("currentcolor"))
    };
    let text = match is_seen {
        true => apart(vm, k, &Name::Long(p)),
        false => value(vm, k, p),
    };
    going(text, by_letters)
}
fn come_to(vm: &mut Vm, k: Key, p: u16, said: Raw) -> Rc<str> {
    let name = props::long(p).name;
    let (t, from): (Rc<str>, Rc<str>) = match (said, above(vm, k)) {
        (Raw::Inherit, Some(u)) => {
            let v = value(vm, u, p);
            return compute::inherited_as(vm, k, p, v, u);
        }
        (Raw::Given(t, base), _) => (t, base),
        _ => (props::long(p).initial.into(), "".into()),
    };
    let b = base(vm, k);
    let (up, outer) = outer_env(vm, k);
    match name {
        "font-size" => {
            // As in [`own_font`].
            let mut plain = outer;
            let around = up.map_or(1.0, |b| b.zoom);
            plain.em /= around;
            plain.lh /= around;
            let size = compute::font_size(&t, &plain) * b.zoom;
            (super::value::number(size) + "px").into()
        }
        "font-weight" => {
            let t = super::grammar::resolve_math(&t, &outer);
            let outer = up.map_or(400.0, |b| b.weight);
            super::value::number(compute::font_weight(&t, outer)).into()
        }
        "color" => {
            let around = super::color::Around {
                current: up.map_or(super::color::Around::NOBODY.current, |b| b.color),
                dark: b.dark,
            };
            if super::accent::is_in(&t) {
                let t = super::accent::filled(vm, k, name, &t);
                return compute::colors(&t, &around).into();
            }
            compute::colors(&t, &around).into()
        }
        "transform" => {
            let t = compute::zoomed_moves(&t, b.zoom);
            super::grammar::resolve_math(&t, &b.env).into()
        }
        "display" | "math-depth" => t,
        _ => {
            let t = by_outer_font(vm, k, p, t, &b.env);
            compute::value(vm, k, p, &t, &from, &b).into()
        }
    }
}
/// A value that was worked out already, as computed ones are written.
pub(super) fn written(vm: &mut Vm, k: Key, p: u16, v: &str) -> Rc<str> {
    let mut b = Base::clone(&base(vm, k));
    b.zoom = 1.0;
    let v = compute::within(p, v);
    compute::value(vm, k, p, &v, "", &b).into()
}
/// The value by name, for native code.
pub fn named(vm: &mut Vm, k: Key, name: &str) -> Rc<str> {
    value(vm, k, props::id(name))
}

/// Whether an element has styles at all: it is in a document that is shown and
/// not left out of its host's tree.
pub fn is_styled(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    if let Some((of, yes)) = styles(vm).styled {
        if of == n {
            return yes;
        }
    }
    let mut at = n;
    let yes = loop {
        // What closed details do not show has its styles all the same.
        if is_beside_tree(&page(vm).dom, at) {
            break false;
        }
        match above(vm, (at, 0)) {
            Some(u) => at = u.0,
            None => break page(vm).dom.node(at).connected,
        }
    };
    let doc = page(vm).dom.node(n).doc;
    let yes = yes
        && match crate::frame::frame_of(page(vm), doc) {
            Some(f) => crate::frame::popup::of(page(vm), f).is_some() || is_shown(vm, f),
            None => page(vm).main_doc() == doc,
        };
    styles(vm).styled = Some((n, yes));
    yes
}
/// What a host has beside its shadow tree shows only through a slot.
fn is_beside_tree(dom: &kobo_dom::Dom, n: NodeId) -> bool {
    let up = dom.parent(n).and_then(|p| dom.element(p));
    up.is_some_and(|e| e.shadow.is_some()) && dom.assigned_slot(n).is_none()
}
/// The same, and what closed details do not show.
pub fn is_left_out(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    if let Some(d) = dom
        .parent(n)
        .filter(|&d| dom.is_html(d, &local_name!("details")))
    {
        if !first_summary(dom, n) {
            let k = details_content(vm, d);
            return &*value_now(vm, k, props::id("display")) == "none"
                || &*value_now(vm, k, props::id("content-visibility")) == "hidden";
        }
    }
    is_beside_tree(dom, n)
}
/// Whether an element would be shown if no box around it left out its contents
/// with `content-visibility`.
pub fn would_show(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    let mut at = n;
    loop {
        let is_gone =
            page(vm).dom.is_element(at) && &*value_now(vm, (at, 0), props::id("display")) == "none";
        if is_gone || is_left_out(vm, at) {
            return false;
        }
        match above(vm, (at, 0)) {
            Some(u) => at = u.0,
            None => return page(vm).dom.node(at).connected,
        }
    }
}
/// Whether an element is in the page as it is shown: none around it has
/// `display: none` and it is not left out of its host's tree.
pub fn is_shown(vm: &mut Vm, n: NodeId) -> bool {
    fresh(vm);
    let mut path = Vec::new();
    let mut at = n;
    let mut yes = loop {
        if let Some(b) = styles(vm).shown.get(&at) {
            break *b;
        }
        path.push(at);
        if is_left_out(vm, at) {
            break false;
        }
        match above(vm, (at, 0)) {
            Some(u) => at = u.0,
            None => break page(vm).dom.node(at).connected,
        }
    };
    while let Some(x) = path.pop() {
        if yes && page(vm).dom.is_element(x) {
            let outer = above(vm, (x, 0));
            let hidden = "content-visibility";
            yes = &*value_now(vm, (x, 0), props::id("display")) != "none"
                && outer.is_none_or(|u| &*value_now(vm, u, props::id(hidden)) != "hidden");
        }
        styles(vm).shown.insert(x, yes);
    }
    yes
}

#[cfg(test)]
mod tests {
    use crate::css::{has_pointer_cursor, is_shown, value};
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use kobo_dom::{local_name, NodeId};

    fn read(html: &str) -> LivePage {
        let options = Options::default();
        let mut p = LivePage::new("https://a.example/", options, Box::new(Offline::new()));
        p.read(html);
        p.end();
        p.run(std::time::Duration::from_secs(1));
        p
    }
    fn by_id(p: &mut LivePage, id: &str) -> NodeId {
        let p = p.page();
        let mut all = p.dom.descendants(p.doc());
        let is = |n: &NodeId| {
            let own = p.dom.attr(*n, &local_name!("id"));
            own.is_some_and(|t| t.eq_str(id))
        };
        all.find(is).expect("the element is there")
    }

    #[test]
    fn the_last_winner_can_revert_through_several_layers() {
        let mut p = read(
            "<style>
                @layer first, second, third;
                @layer first { #x { padding-left: 2px; padding-left: 5px } }
                @layer second { #x { padding-left: 9px; padding-left: revert-layer } }
                @layer third { #x { padding-left: 12px; padding-left: revert-layer } }
             </style><p id=x>text</p>",
        );
        let x = by_id(&mut p, "x");
        assert_eq!(&*value(&mut p.vm, x, "padding-left"), "5px");
    }

    #[test]
    fn an_element_in_a_hidden_one_is_not_shown_whatever_it_says_itself() {
        let mut p = read(
            "<style>.off{display:none}</style><div class=off><p id=a style='display:block'>x</p>\
             </div><p id=b>y</p><details><summary id=c>s</summary><i id=d>t</i></details>",
        );
        for (id, yes) in [("a", false), ("b", true), ("c", true), ("d", false)] {
            let n = by_id(&mut p, id);
            assert_eq!(is_shown(&mut p.vm, n), yes, "{id}");
        }
    }
    #[test]
    fn repeated_values_follow_their_own_ancestor_and_pseudo_element() {
        let mut p = read(
            "<style>
             section { --size:10px; color:blue }
             section.hot { --size:14px; color:red }
             span { font-size:var(--size) }
             span::before { content:'x'; font-size:2em }
             </style><section id=a><div><span>one</span></div></section>
             <section><div><span>two</span></div></section>",
        );
        p.eval(
            "function see() {
            return [...document.querySelectorAll('span')].map(n => {
                const own = getComputedStyle(n), part = getComputedStyle(n, '::before');
                return [part.fontSize, own.fontSize, own.color, part.color].join('/');
            }).join('|');
        }",
        )
        .unwrap();
        let cold = "20px/10px/rgb(0, 0, 255)/rgb(0, 0, 255)";
        let hot = "28px/14px/rgb(255, 0, 0)/rgb(255, 0, 0)";
        for (class, first) in [("", cold), ("hot", hot), ("", cold)] {
            p.eval(&format!("a.className='{class}'")).unwrap();
            for _ in 0..2 {
                assert_eq!(p.eval("see()").unwrap(), format!("{first}|{cold}"));
            }
        }
    }
    #[test]
    fn shapes_with_shared_rules_keep_their_own_coordinates() {
        let mut p = read("<svg><circle id=a cx='7'/><circle id=b cx='19'/></svg>");
        let a = by_id(&mut p, "a");
        let b = by_id(&mut p, "b");
        for x in [7, 21, 7] {
            p.eval(&format!(
                "document.getElementById('a').setAttribute('cx', '{x}')"
            ))
            .unwrap();
            assert_eq!(value(&mut p.vm, a, "cx"), format!("{x}px"));
            assert_eq!(value(&mut p.vm, b, "cx"), "19px");
        }
    }
    #[test]
    fn a_thick_line_is_thicker_where_all_is_larger() {
        let mut p = read("<b id=a style='zoom:2;border:solid'>x</b>");
        let a = by_id(&mut p, "a");
        assert_eq!(&*value(&mut p.vm, a, "border-top-width"), "6px");
        let told = p.eval("getComputedStyle(document.querySelector('b')).borderTopWidth");
        assert_eq!(told.expect("it is told"), "3px");
    }
    #[test]
    fn a_transformation_moves_things_further_where_all_is_larger() {
        let mut p = read(
            "<b id=a style='zoom:2;transform:matrix(1,0,0,1,15,30)'>x</b>
             <p style='transform:matrix(1,0,0,1,10,20)'>
             <b id=b style='zoom:2;transform:inherit'>x</b></p>",
        );
        for (id, told) in [
            ("a", "matrix(1, 0, 0, 1, 30, 60)"),
            ("b", "matrix(1, 0, 0, 1, 20, 40)"),
        ] {
            let n = by_id(&mut p, id);
            assert_eq!(&*value(&mut p.vm, n, "transform"), told);
        }
        let told = p.eval("getComputedStyle(document.querySelector('#a')).transform");
        assert_eq!(told.expect("it is told"), "matrix(1, 0, 0, 1, 15, 30)");
    }
    #[test]
    fn lines_told_in_those_around_them_are_enlarged_once() {
        let mut p = read(
            "<div style='line-height:20px;zoom:2'><b id=a style='line-height:2lh'>x</b></div>
             <div style='line-height:20px'><b id=b style='line-height:2lh;zoom:2'>x</b></div>
             <div style='line-height:20px;zoom:2'><b id=c style='font-size:1lh'>x</b></div>",
        );
        for (id, name, told) in [
            ("a", "line-height", "80px"),
            ("b", "line-height", "80px"),
            ("c", "font-size", "40px"),
        ] {
            let n = by_id(&mut p, id);
            assert_eq!(&*value(&mut p.vm, n, name), told, "{id}");
        }
    }
    #[test]
    fn lengths_in_a_drawing_are_not_enlarged_as_the_drawing_is_as_a_whole() {
        let mut p = read(
            "<svg id=a style='zoom:2;stroke-width:3px;font-size:10px'>\
             <g id=b><rect id=c style='zoom:3;stroke-dasharray:4px;letter-spacing:1em'/></g></svg>",
        );
        for (id, name, wanted) in [
            ("a", "stroke-width", "6px"),
            ("a", "font-size", "20px"),
            ("b", "stroke-width", "3px"),
            ("c", "font-size", "10px"),
            ("c", "letter-spacing", "10px"),
            ("c", "stroke-dasharray", "4px"),
        ] {
            let n = by_id(&mut p, id);
            assert_eq!(&*value(&mut p.vm, n, name), wanted, "{id} {name}");
        }
    }
    #[test]
    fn a_length_from_further_out_grows_with_a_zoom_though_nothing_else_was_asked() {
        // The styles of a page without any are asked first.
        let mut p =
            read("<div id=o style='letter-spacing:4px'><b id=a>x</b><i><u id=b>y</u></i></div>");
        let [a, b] = ["a", "b"].map(|id| by_id(&mut p, id));
        assert_eq!(&*value(&mut p.vm, a, "letter-spacing"), "4px");
        p.eval("document.querySelector('i').style.zoom = 2")
            .expect("it is set");
        assert_eq!(&*value(&mut p.vm, a, "letter-spacing"), "4px");
        assert_eq!(&*value(&mut p.vm, b, "letter-spacing"), "8px");
        let told = p.eval("getComputedStyle(document.querySelector('u')).letterSpacing");
        assert_eq!(told.expect("it is told"), "4px");
    }
    #[test]
    fn scroll_controls_only_force_layout_in_the_page_that_asks_for_them() {
        for selector in [
            "a::scroll-marker",
            "a:target-current",
            "div:has(a:target-before)",
        ] {
            let mut p = read(&format!(
                "<style>{selector} {{ color: red }}</style><div><a id=a href='#a'>a</a></div>"
            ));
            let a = by_id(&mut p, "a");
            assert!(super::hangs_on_boxes(&mut p.vm, a), "{selector}");
        }
        let mut p = read(
            "<style>#a { left: 0; position: relative; transition: left 1s linear }
             .moving #a { left: 40px }</style><div id=a>move</div>",
        );
        let a = by_id(&mut p, "a");
        assert!(!super::hangs_on_boxes(&mut p.vm, a));
        let count = p.eval("document.body.className = 'moving'; document.getAnimations().length");
        assert_eq!(count.as_deref(), Ok("1"));
    }
    #[test]
    fn shares_of_a_container_hang_on_the_layout_only_where_there_is_one() {
        for (kind, yes) in [("container-type:size", true), ("color:red", false)] {
            let mut p = read(&format!(
                "<div style='{kind}'><b id=a style='margin:2cqw'>x</b></div>"
            ));
            let a = by_id(&mut p, "a");
            value(&mut p.vm, a, "margin-left");
            assert_eq!(super::hangs_on_boxes(&mut p.vm, a), yes, "{kind}");
        }
    }
    #[test]
    fn elements_that_say_the_same_of_themselves_share_what_was_read_until_one_changes() {
        let mut p = read("<p id=a style='color:red'>x<p id=b style='color:red'>y<p id=c>z");
        let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&mut p, id));
        let of = |p: &mut LivePage, n| crate::css::style::inline_block(&mut p.vm, n);
        let one = of(&mut p, a).expect("declarations");
        assert!(std::rc::Rc::ptr_eq(&one, &of(&mut p, b).expect("the same")));
        p.eval("a.style.color = 'blue'; c.setAttribute('style', 'color:red')")
            .expect("another colour");
        let said = [a, b, c].map(|n| value(&mut p.vm, n, "color"));
        assert_eq!(said, ["rgb(0, 0, 255)", "rgb(255, 0, 0)", "rgb(255, 0, 0)"]);
        assert!(std::rc::Rc::ptr_eq(&one, &of(&mut p, c).expect("the same")));
    }
    #[test]
    fn a_hand_shows_over_links_and_what_is_in_them() {
        let mut p = read(
            "<a href=/x><b id=a>x</b></a><a id=b>y</a>\
             <i id=c style='cursor:url(h.png), pointer'>z</i>",
        );
        for (id, yes) in [("a", true), ("b", false), ("c", true)] {
            let n = by_id(&mut p, id);
            assert_eq!(has_pointer_cursor(&mut p.vm, n), yes, "{id}");
        }
    }
    #[test]
    fn a_page_of_great_depth_has_styles_at_its_end() {
        let deep = "<div>".repeat(5_000);
        let html = format!("<style>body{{--a:3px;font-size:20px}}</style>{deep}<i id=a>");
        let mut p = read(&html);
        let n = by_id(&mut p, "a");
        assert_eq!(value(&mut p.vm, n, "--a"), "3px");
        assert_eq!(value(&mut p.vm, n, "font-size"), "20px");
        assert!(is_shown(&mut p.vm, n));
    }
    #[test]
    fn a_long_chain_of_properties_and_a_growing_one_both_end() {
        let mut css = String::from(":root{--a0:x;--b0:0123456789;");
        for i in 1..3000 {
            css += &format!("--a{i}:var(--a{});", i - 1);
        }
        for i in 1..60 {
            let b = i - 1;
            css += &format!("--b{i}:var(--b{b}) var(--b{b});");
        }
        let mut p = read(&format!("<style>{css}}}</style><i id=a>"));
        let n = by_id(&mut p, "a");
        assert_eq!(value(&mut p.vm, n, "--a2999"), "x");
        assert_eq!(value(&mut p.vm, n, "--b59"), "");
    }
    fn said(html: &str, id: &str, name: &str) -> String {
        let mut p = read(html);
        let n = by_id(&mut p, id);
        value(&mut p.vm, n, name).to_string()
    }
    #[test]
    fn lines_given_by_a_number_outlive_a_font_without_a_size() {
        let html = "<!DOCTYPE html><style>body{line-height:1.5}</style>
            <div style='font-size:0'><p id=a style='font-size:22px'>text</p></div>";
        assert_eq!(said(html, "a", "line-height"), "33px");
        let html = "<!DOCTYPE html><style>body{line-height:20px}</style>
            <div style='font-size:0'><p id=a style='font-size:22px'>text</p></div>";
        assert_eq!(said(html, "a", "line-height"), "20px");
    }
    #[test]
    fn a_property_with_a_type_is_a_length_by_the_font_of_the_element_itself() {
        let css = "@property --x{syntax:'<length>';inherits:true;initial-value:0px}
            #a{font-size:32px;--x:calc(1em/16)} p{width:calc(var(--x)*10)}
            #c{--size:20px;font-size:var(--size);--x:2em}";
        let html = format!(
            "<!DOCTYPE html><style>{css}</style>
             <p id=a>a</p><p id=b>b</p><div id=c><p id=d style='font-size:5px'>d</p></div>"
        );
        assert_eq!(said(&html, "a", "width"), "20px");
        assert_eq!(said(&html, "b", "width"), "0px");
        // What is within takes over the length, not how it was written.
        assert_eq!(said(&html, "d", "width"), "400px");
    }
    #[test]
    fn custom_properties_that_are_taken_from_the_same_rules_still_hang_on_what_is_further_out() {
        // Each rule is met again and again, below one that says something else
        // of what it asks for, and by elements that add their own.
        let css = ".s{--w:var(--u);--v:calc(var(--w) + 1px);--k:7px;--n:inherit;--c:var(--d);--d:var(--e,3px)}
            p{width:var(--w);height:var(--v);margin-left:var(--n,9px);padding-left:var(--c)}";
        // Some of the others have a type, or one that is asked for has.
        let types = [
            "",
            "@property --other{syntax:'*';inherits:true}",
            "@property --u{syntax:'<length>';inherits:true;initial-value:0px}",
            "@property --e{syntax:'<length>';inherits:false;initial-value:3px}",
        ];
        for (typed, last) in types.iter().zip(["4px", "4px", "4px", "3px"]) {
            let html = format!(
            "<!DOCTYPE html><style>{typed}{css}</style>
             <div style='--u:10px;--n:1px'><p class=s id=a>a</p><p class=s id=b style='--u:50px'>b</p></div>
             <div style='--u:20px;--e:4px'><p class=s id=c>c</p><p class=s id=d style='--k:1px;--z:2px'>d</p></div>
             <div style='--u:10px;--n:1px;--other:2px'><p class=s id=e>e</p>
             <p class=s id=f style='--z:var(--w);width:var(--z)'>f</p>
             <p class=s id=g style='--e:var(--c)'>g</p><p class=s id=h style='--W:1px;--w:5px'>h</p></div>"
        );
            for (id, want) in [
                ("a", ["10px", "11px", "1px", "3px"]),
                ("b", ["50px", "51px", "1px", "3px"]),
                ("c", ["20px", "21px", "9px", last]),
                ("d", ["20px", "21px", "9px", last]),
                ("e", ["10px", "11px", "1px", "3px"]),
                ("f", ["10px", "11px", "1px", "3px"]),
                // A ring of names, none of which has a value then.
                ("g", ["10px", "11px", "1px", "0px"]),
                ("h", ["5px", "6px", "1px", "3px"]),
            ] {
                let names = ["width", "height", "margin-left", "padding-left"];
                let got = names.map(|n| said(&html, id, n));
                assert_eq!(got, want.map(String::from), "{id} {typed}");
            }
        }
    }
}
