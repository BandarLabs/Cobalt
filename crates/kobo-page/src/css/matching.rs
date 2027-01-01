//! Which rules are for an element.
//!
//! All that is for an element and its pseudo-elements is found in one go and
//! kept until something changes that one of the rules may hang on. Elements
//! for which the same rules count share one [`Group`] of them.

use super::based;
use super::cascade::{self, styles, Names, Styles};
use super::containers::{self, Containers};
use super::decl;
use super::index::{self, Bloom, Candidate, Function, Index, Scope, Tree, Turn};
use super::lays;
use super::motion;
use super::objects::SharedBlock;
use super::rules::Rule;
use super::sheets;
use super::speaks::{self, kind_name, names_of, Felt, Name};
use super::steers;
use super::style::inline_block;
use crate::boxes::Over;
use crate::global::Way;
use crate::page::{page, Page};
use crate::ui::{Touched, WithTouched};
use kobo_dom::select::{Matcher, Memory, Part as Piece, SelectorList, FIXED};
use kobo_dom::tree::Touch;
use kobo_dom::{local_name, Dom, LocalName, NodeId, Text};
use kobo_js::shape::{QuickHasher, QuickMap, QuickSet};
use kobo_js::Vm;
use std::cell::{OnceCell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};

/// A block of declarations that is for an element, and how much it counts.
#[derive(Clone)]
pub struct Hit {
    pub source: Source,
    pub author: bool,
    /// How far out the tree is where it was written: 0 is the element's own.
    pub depth: i8,
    /// It is the `style` attribute.
    pub inline: bool,
    /// It is what an animation comes to, which wins over all rules but the
    /// important ones.
    pub moved: bool,
    /// Steps to the root of its scope. Of what animations come to, which one
    /// it is.
    pub steps: u32,
}
#[derive(Clone)]
pub enum Source {
    Rule(Rc<Index>, u32),
    /// A keyframe, with its stamp.
    Frame(Rc<Rule>, u32),
    Inline(SharedBlock),
}
/// The place in line of what a transition is at.
const PASSING: u32 = u32::MAX;
impl Hit {
    /// Whether it is what a transition is at.
    pub fn is_passing(&self) -> bool {
        self.moved && self.steps == PASSING
    }
}
impl Source {
    pub fn with<R>(&self, f: impl FnOnce(&decl::Block) -> R) -> R {
        match self {
            Source::Inline(b) => f(&b.borrow()),
            Source::Rule(ix, e) => ix.entries[*e as usize].with(f),
            Source::Frame(r, _) => match r.what.body() {
                Some(b) => f(&b.get()),
                None => f(&decl::Block::default()),
            },
        }
    }
    fn is(&self, o: &Source) -> bool {
        match (self, o) {
            (Source::Rule(a, x), Source::Rule(b, y)) => Rc::ptr_eq(a, b) && x == y,
            (Source::Frame(a, x), Source::Frame(b, y)) => Rc::ptr_eq(a, b) && x == y,
            (Source::Inline(a), Source::Inline(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
impl Hit {
    /// See [`index::Entry::marks`].
    pub fn marks(&self) -> u8 {
        let find = |b: &decl::Block| {
            let mut all = cascade::hiding(b);
            let mut more = |is: bool, mark: u8| all |= if is { mark } else { 0 };
            more(lays::is_moving(b), LAYS);
            more(motion::names_one(b), MOVES);
            more(motion::takes_time(b), SLOW);
            more(cascade::is_personal(b), OWN);
            more(motion::names_timeline(b), LINES);
            all
        };
        match &self.source {
            Source::Rule(ix, e) => {
                let e = &ix.entries[*e as usize];
                // There is no box for a first letter unless somebody asks for
                // one, and then a color alone is enough to do so.
                let is_letter = || {
                    let part = e.selector().element();
                    part.is_some_and(|p| &*p.name == "first-letter")
                };
                e.marks(|b| match b.list.is_empty() || !is_letter() {
                    true => find(b),
                    false => find(b) | LAYS,
                })
            }
            // Nothing in it makes another one move.
            Source::Frame(..) => self.source.with(find) & !(MOVES | SLOW),
            Source::Inline(b) if self.moved => find(&b.borrow()) & !(MOVES | SLOW),
            Source::Inline(b) => find(&b.borrow()),
        }
    }
    pub fn layer(&self) -> u32 {
        match &self.source {
            Source::Rule(ix, e) => ix.rank(ix.entries[*e as usize].layer),
            Source::Inline(_) if self.inline => u32::MAX,
            Source::Inline(_) | Source::Frame(..) => 0,
        }
    }
    pub fn specificity(&self) -> u32 {
        match &self.source {
            Source::Rule(ix, e) => ix.entries[*e as usize].selector().specificity(),
            Source::Inline(_) | Source::Frame(..) => 0,
        }
    }
    /// Where among all rules it is written.
    pub fn place(&self) -> (u32, u32) {
        match &self.source {
            Source::Rule(ix, e) => (ix.place.get(), *e),
            Source::Inline(_) | Source::Frame(..) => (0, 0),
        }
    }
    fn order(&self) -> (bool, bool, i8, u32, u32) {
        if self.moved {
            return (true, true, i8::MAX, self.steps, 0);
        }
        match &self.source {
            Source::Rule(ix, e) => (false, self.inline, self.depth, ix.place.get(), *e),
            Source::Inline(_) | Source::Frame(..) => (true, self.inline, self.depth, 0, 0),
        }
    }
    /// The same rule at the same place, though its sheet was read into another
    /// index meanwhile.
    fn says_as(&self, o: &Hit) -> bool {
        let source = match (&self.source, &o.source) {
            (Source::Rule(a, x), Source::Rule(b, y)) => {
                let (a, b) = (&a.entries[*x as usize], &b.entries[*y as usize]);
                let same = Rc::ptr_eq(&a.rule, &b.rule) && a.stamp == b.stamp;
                same && a.at == b.at && a.layer == b.layer
            }
            (a, b) => a.is(b),
        };
        source && self.steps == o.steps && self.depth == o.depth
    }
}
/// Something in it may move a box. The other marks are in [`super::cascade`].
pub const LAYS: u8 = 8;
/// It names an animation.
const MOVES: u8 = 16;
/// It lets changes take time.
pub const SLOW: u8 = 32;
/// What it comes to hangs on more than what is further out: on attributes of
/// the element, or on its place among others.
pub const OWN: u8 = 64;
/// It gives a timeline a name, or says who may use one.
pub const LINES: u8 = 128;

/// The rules for an element or one of its pseudo-elements.
#[derive(Default)]
pub struct Group {
    pub hits: Vec<Hit>,
    pub names: OnceCell<Names>,
    marks: OnceCell<u8>,
    key: OnceCell<u64>,
    /// See [`Group::moving`].
    moving: OnceCell<(Rc<[u16]>, bool)>,
    /// See [`customs_in`].
    customs: OnceCell<Rc<Group>>,
    /// See [`Group::goes_by`].
    goes_by: OnceCell<Option<Rc<[Rc<str>]>>>,
    /// What it says of longhands somebody asked for, where that is the same for
    /// every element that has it.
    pub said: RefCell<Vec<(u16, cascade::Raw)>>,
}
impl Group {
    /// Whether some of it may be another one tomorrow.
    pub fn is_open(&self) -> bool {
        // What attributes come to is never written into.
        let is = |h: &Hit| matches!(h.source, Source::Inline(_)) && h.depth != i8::MIN;
        self.hits.iter().any(is)
    }
    /// Whether something that a script may write into without another taking
    /// its place has a say in its animations.
    pub fn moves_freely(&self) -> bool {
        let is_open = |h: &Hit| matches!(h.source, Source::Inline(_));
        let mut open = self.hits.iter().filter(|h| is_open(h));
        open.any(|h| h.source.with(motion::has_a_say))
    }
    /// The custom properties its animations go by. `None` where that cannot be
    /// told.
    pub fn goes_by(&self) -> Option<&Rc<[Rc<str>]>> {
        if self.moves_freely() {
            return None;
        }
        let all = || {
            let mut out = Vec::new();
            for h in &self.hits {
                if !matches!(h.source, Source::Inline(_)) {
                    h.source.with(|b| motion::goes_by(b, &mut out))?;
                }
            }
            Some(out.into())
        };
        self.goes_by.get_or_init(all).as_ref()
    }
    pub fn marks(&self) -> u8 {
        let all = || self.hits.iter().fold(0, |all, h| all | h.marks());
        *self.marks.get_or_init(all)
    }
    fn moves(&self) -> impl Iterator<Item = &Hit> {
        self.hits.iter().filter(|h| h.marks() & LAYS != 0)
    }
    /// Two elements for which this is the same, and that take over the same
    /// from outside, are laid out alike.
    pub fn key(&self) -> u64 {
        *self.key.get_or_init(|| {
            let mut h = DefaultHasher::new();
            // Beside a float with a shape its round corners count too.
            let is_shaped = self.names().has(lays::outside());
            let rounds = |b: &decl::Block| {
                let is = |d: &decl::Decl| matches!(d.name, decl::Name::Long(p) if lays::rounds(p));
                b.list.iter().any(is)
            };
            for hit in &self.hits {
                if hit.marks() & LAYS == 0 && !(is_shaped && hit.source.with(rounds)) {
                    continue;
                }
                match &hit.source {
                    Source::Rule(ix, e) => {
                        let e = &ix.entries[*e as usize];
                        let rule = Rc::as_ptr(&e.rule) as usize;
                        (rule, e.stamp, e.at, hit.steps, hit.depth).hash(&mut h);
                    }
                    Source::Frame(r, stamp) => {
                        (Rc::as_ptr(r) as usize, stamp, hit.steps).hash(&mut h);
                    }
                    Source::Inline(b) => {
                        for d in &b.borrow().list {
                            match &d.name {
                                decl::Name::Long(p)
                                    if lays::moves(*p) || is_shaped && lays::rounds(*p) =>
                                {
                                    p.hash(&mut h);
                                }
                                decl::Name::Long(_) => continue,
                                decl::Name::Custom(n) => n.hash(&mut h),
                            }
                            (d.val.shown(), d.important, hit.inline).hash(&mut h);
                        }
                    }
                }
            }
            h.finish()
        })
    }
    /// The longhands that move boxes they speak of, and whether there are
    /// custom properties among them.
    pub fn moving(&self) -> (Rc<[u16]>, bool) {
        let both = self.moving.get_or_init(|| {
            let (mut all, mut custom) = (Vec::new(), false);
            for hit in self.moves() {
                hit.source.with(|b| {
                    for d in &b.list {
                        match &d.name {
                            decl::Name::Long(p) if lays::moves(*p) => all.push(*p),
                            decl::Name::Long(_) => {}
                            decl::Name::Custom(_) => custom = true,
                        }
                    }
                });
            }
            all.sort_unstable();
            all.dedup();
            (all.into(), custom)
        });
        both.clone()
    }
}
/// Those of an element, each with the number of the pseudo-element it is for.
/// The element's own comes first and is always there.
pub type Groups = Rc<[(u16, Rc<Group>)]>;

/// The group of these rules.
pub fn one_group(vm: &mut Vm, hits: Vec<Hit>) -> Rc<Group> {
    styles(vm).shared.one(hits)
}
/// Those of a group that have custom properties in them, as a group. Pages often
/// give the same long list of them to every element by one rule, whatever else
/// there is for each.
pub fn customs_in(vm: &mut Vm, g: &Rc<Group>) -> Rc<Group> {
    if let Some(c) = g.customs.get() {
        return c.clone();
    }
    let is_one = |d: &decl::Decl| matches!(d.name, decl::Name::Custom(_));
    let has = |h: &&Hit| h.source.with(|b| b.list.iter().any(is_one));
    let hits = g.hits.iter().filter(has).cloned().collect();
    let c = styles(vm).shared.one(hits);
    let is_steady = |h: &Hit| !matches!(h.source, Source::Inline(_));
    if g.hits.iter().all(is_steady) && !Rc::ptr_eq(&c, g) {
        let _ = g.customs.set(c.clone());
    }
    c
}
/// Siblings often collect the same long list of rules in class order.
/// Keep a bounded memory of the result in sheet order. A live result
/// keeps every index it mentions alive, even for duplicate class names.
struct Recent {
    rules: Vec<RuleKey>,
    groups: Weak<[(u16, Rc<Group>)]>,
}
impl Recent {
    fn same(&self, all: &[(u16, Hit)]) -> Option<Groups> {
        if self.rules.len() != all.len() {
            return None;
        }
        let groups = self.groups.upgrade()?;
        let same = |(h, k): (&(u16, Hit), &RuleKey)| rule_key(h) == Some(*k);
        all.iter().zip(&self.rules).all(same).then_some(groups)
    }
}
/// Index identity, entry, current sheet position, scope distance,
/// pseudo-element, tree depth and origin. A sheet may change position
/// without changing its index. Inline styles and animations stay out.
type RuleKey = (usize, u32, u32, u32, u16, i8, bool);
fn rule_key((which, hit): &(u16, Hit)) -> Option<RuleKey> {
    match &hit.source {
        Source::Rule(ix, e) if !hit.moved && !hit.inline => Some((
            Rc::as_ptr(ix) as usize,
            *e,
            ix.place.get(),
            hit.steps,
            *which,
            hit.depth,
            hit.author,
        )),
        _ => None,
    }
}

// Keep the same 2,048-key budget even when a component matches hundreds
// of rules. A long list should not evict the shorter ones between siblings.
const SHORT_SLOTS: usize = 16;
const SHORT_LIMIT: usize = 20;
const REGULAR_SLOTS: usize = 9;
const LONG_SLOTS: usize = 2;
const REGULAR_LIMIT: usize = 128;
const LONG_LIMIT: usize = 256;

/// Every group there is, so that equal ones are one.
#[derive(Default)]
pub struct Shared {
    groups: QuickMap<u64, Vec<Weak<Group>>>,
    recent: [Option<Recent>; SHORT_SLOTS + REGULAR_SLOTS + LONG_SLOTS],
    count: usize,
    /// How many there may be before those that nobody has any more are taken
    /// out.
    room: usize,
}
impl Shared {
    fn one(&mut self, hits: Vec<Hit>) -> Rc<Group> {
        match self.lookup(hits.iter()) {
            Ok(group) => group,
            Err(key) => self.insert(key, hits),
        }
    }
    // Look through the sorted hits in place. Most groups were already
    // interned for an earlier sibling, so a second Vec can be avoided.
    fn lookup<'a>(
        &mut self,
        hits: impl ExactSizeIterator<Item = &'a Hit> + Clone,
    ) -> Result<Rc<Group>, u64> {
        let mut h = QuickHasher::default();
        for hit in hits.clone() {
            match &hit.source {
                Source::Rule(ix, e) => (Rc::as_ptr(ix) as usize, *e).hash(&mut h),
                Source::Frame(r, stamp) => (Rc::as_ptr(r) as usize, stamp).hash(&mut h),
                Source::Inline(b) => (Rc::as_ptr(b) as usize).hash(&mut h),
            }
            (hit.steps, hit.depth).hash(&mut h);
        }
        if self.count > self.room {
            self.groups.retain(|_, l| {
                l.retain(|w| w.strong_count() > 0);
                !l.is_empty()
            });
            self.count = self.groups.values().map(Vec::len).sum();
            self.room = 2 * self.count + 1024;
        }
        let same = |g: &Rc<Group>| {
            let is = |(a, b): (&Hit, &Hit)| {
                a.source.is(&b.source) && a.steps == b.steps && a.depth == b.depth
            };
            g.hits.len() == hits.len() && g.hits.iter().zip(hits.clone()).all(is)
        };
        let key = h.finish();
        self.groups
            .get(&key)
            .and_then(|list| list.iter().filter_map(Weak::upgrade).find(same))
            .ok_or(key)
    }
    fn insert(&mut self, key: u64, hits: Vec<Hit>) -> Rc<Group> {
        let list = self.groups.entry(key).or_default();
        let g = Rc::new(Group {
            hits,
            ..Group::default()
        });
        list.push(Rc::downgrade(&g));
        self.count += 1;
        g
    }
}

/// Answers of the matcher about every element that was asked something.
#[derive(Default)]
pub struct Asks(RefCell<QuickMap<NodeId, Answers>>);
#[derive(Default)]
struct Answers {
    /// Two times the question, and one more for yes.
    list: Vec<usize>,
    /// The [`bit`] of each question. After a change to the page few questions
    /// matter, and most elements were never asked one of those.
    bits: u64,
}
/// One of 64 for a question, whether of a host from within its tree or not.
fn bit(question: usize) -> u64 {
    1 << (((question >> 1) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58)
}
impl Memory for Asks {
    fn known(&self, n: NodeId, q: usize) -> Option<bool> {
        let all = self.0.borrow();
        let code = all.get(&n)?.list.iter().find(|c| *c >> 1 == q)?;
        Some(code & 1 == 1)
    }
    fn keep(&self, n: NodeId, q: usize, yes: bool) {
        let mut all = self.0.borrow_mut();
        let of = all.entry(n).or_default();
        of.list.push(q << 1 | usize::from(yes));
        of.bits |= bit(q);
    }
}
impl Asks {
    pub fn clear(&mut self) {
        self.0.get_mut().clear();
    }
    pub fn retain(&mut self, f: impl Fn(NodeId) -> bool) {
        self.0.get_mut().retain(|n, _| f(*n));
    }
}
/// What kind of question one is, by what may turn the answer.
#[derive(Clone, Copy, PartialEq)]
enum About {
    /// Its place among its siblings.
    Place,
    /// Whether there is anything in it.
    Inside,
    /// `:has()`
    Has,
    Language,
    Way,
    Level,
    /// The state of the page and what attributes make of it.
    State,
}
fn about(p: &Piece) -> About {
    match p {
        Piece::Nth(_)
        | Piece::FirstChild
        | Piece::LastChild
        | Piece::OnlyChild
        | Piece::FirstOfType
        | Piece::LastOfType
        | Piece::OnlyOfType => About::Place,
        Piece::Empty => About::Inside,
        Piece::Has(_) => About::Has,
        Piece::Lang(_) => About::Language,
        Piece::Dir(_) => About::Way,
        Piece::Heading(_) => About::Level,
        _ => About::State,
    }
}
/// A question, what may turn its answer, and which runs of rules ask it.
pub struct Question {
    part: Piece,
    about: About,
    /// There are other questions within it.
    states: bool,
    /// What it hangs on may be anywhere in the tree.
    out: bool,
    /// See [`SelectorList::goes_by_names`].
    ///
    /// [`SelectorList::goes_by_names`]: kobo_dom::select::SelectorList::goes_by_names
    by_names: bool,
    runs: Vec<Rc<Index>>,
}

// ---- Finding them ----

/// The runs of rules of a document or a shadow tree.
pub fn rules_of(vm: &mut Vm, root: NodeId) -> Rc<[Rc<Index>]> {
    let doc = page(vm).dom.node(root).doc;
    let screen = super::watch::screen_of(vm, doc);
    let size = (screen.width, screen.height);
    if let Some(t) = styles(vm).trees.get(&root) {
        if t.size == size {
            return t.shared.clone();
        }
    }
    let mut all = sheets::listed(vm, root);
    all.extend(sheets::adopted(vm, root));
    let s = styles(vm);
    let t = s.tree_for(&all, size);
    let t = t.unwrap_or_else(|| Tree::new(&all, &screen, &mut s.pseudos));
    let shared = t.shared.clone();
    s.trees.insert(root, t);
    s.questions = None;
    hear_of_containers(vm, &shared);
    shared
}
/// Those who lay out have to know whether there are rules that ask them.
fn hear_of_containers(vm: &mut Vm, runs: &[Rc<Index>]) {
    if runs.iter().any(|r| r.asks) {
        page(vm).part::<Containers>().asks = true;
    }
    if runs.iter().any(|r| r.speaks.steers) {
        styles(vm).has_steering = true;
    }
    if runs.iter().any(|r| r.has_starting()) {
        styles(vm).has_starting = true;
    }
}
/// Whether the sheets of this page have been read, which waits for whoever asks
/// for a style first.
pub(super) fn has_read(vm: &mut Vm) -> bool {
    !styles(vm).trees.is_empty()
}
/// Whether a sheet of this page says from where elements come into view.
pub(super) fn has_starting(vm: &mut Vm) -> bool {
    if !super::rules::has_starting() {
        return false;
    }
    fresh(vm);
    let doc = page(vm).main_doc();
    rules_of(vm, doc);
    styles(vm).has_starting
}
fn usual(vm: &mut Vm) -> Rc<Index> {
    if let Some(i) = &styles(vm).usual {
        return i.clone();
    }
    let screen = super::watch::screen(vm);
    let ads = page(vm).options.closes_ads.then(crate::mending::ads);
    let s = styles(vm);
    let ads = ads.as_deref().unwrap_or("");
    let all = [include_str!("usual.css"), crate::mending::EVERYWHERE, ads].concat();
    let i = index::fixed(&all, 0, &screen, &mut s.pseudos);
    s.usual = Some(i.clone());
    s.questions = None;
    i
}
/// What is different in documents that are read as in old times.
fn in_quirks(vm: &mut Vm) -> Rc<Index> {
    if let Some(i) = &styles(vm).in_quirks {
        return i.clone();
    }
    let screen = super::watch::screen(vm);
    let s = styles(vm);
    let i = index::fixed(include_str!("quirks.css"), 1, &screen, &mut s.pseudos);
    s.in_quirks = Some(i.clone());
    s.questions = None;
    i
}
/// What is added for the site that a document is from.
fn mended(vm: &mut Vm, doc: NodeId) -> Option<Rc<Index>> {
    let d = page(vm).dom.document(doc)?;
    let (nth, site) = crate::mending::of(&d.url)?;
    if let Some(i) = styles(vm).mended.iter().find(|m| m.0 == nth) {
        return Some(i.1.clone());
    }
    let combined;
    let sheet = if !site.ads.is_empty() && page(vm).options.closes_ads {
        combined = [site.sheet, site.ads].concat();
        &combined
    } else if site.sheet.is_empty() {
        return None;
    } else {
        site.sheet
    };
    let screen = super::watch::screen(vm);
    let s = styles(vm);
    let i = index::fixed(sheet, 1, &screen, &mut s.pseudos);
    s.mended.push((nth, i.clone()));
    s.questions = None;
    Some(i)
}
fn host_of(vm: &mut Vm, root: NodeId) -> Option<NodeId> {
    page(vm).dom.shadow(root).map(|s| s.host)
}

/// The rules found for an element, each with the pseudo-element it is for.
#[derive(Default)]
struct Found {
    all: Vec<(u16, Hit)>,
    /// Those of pseudo-elements that ask a container, which may be the element
    /// itself. So its own rules have to be known before they are asked.
    late: Vec<(u16, Hit)>,
    /// Only what is said in `@starting-style` is looked for.
    is_starting: bool,
}
/// The rules for an element and its pseudo-elements in the moment before it is
/// shown. `None` if they are the same as always.
pub(super) fn starting(vm: &mut Vm, n: NodeId) -> Option<Groups> {
    let mut out = Found {
        is_starting: true,
        ..Found::default()
    };
    let root = page(vm).dom.root(n);
    let host = host_of(vm, root);
    for ix in rules_of(vm, root).iter().filter(|ix| ix.has_starting()) {
        collect(vm, ix, n, host, 0, true, &mut out);
    }
    if page(vm).dom.shadows {
        from_other_trees(vm, n, host, &mut out);
    }
    for (which, hit) in std::mem::take(&mut out.late) {
        let Source::Rule(ix, e) = &hit.source else {
            continue;
        };
        let rules = ix.entries[*e as usize].containers.as_deref();
        if containers::hold(vm, rules.unwrap_or_default(), n, true) {
            out.all.push((which, hit));
        }
    }
    if out.all.is_empty() {
        return None;
    }
    for (which, g) in groups(vm, n).iter() {
        out.all.extend(g.hits.iter().map(|h| (*which, h.clone())));
    }
    Some(sorted(vm, out.all))
}
/// The rules for an element and its pseudo-elements.
pub fn groups(vm: &mut Vm, n: NodeId) -> Groups {
    let connected = page(vm).dom.node(n).connected;
    if let Some(k) = styles(vm).kept_of(connected).get(&n) {
        return k.groups.clone();
    }
    let groups = gather(vm, n);
    if motion::is_on(page(vm)) {
        for (which, _) in groups.iter().filter(|g| g.1.marks() & SLOW != 0) {
            motion::met(vm, (n, *which));
        }
    }
    let kept = Kept {
        groups: groups.clone(),
        done: Vec::new(),
    };
    styles(vm).kept_of(connected).insert(n, kept);
    groups
}
/// What is known of an element.
pub struct Kept {
    pub groups: Groups,
    /// Its values and those of its pseudo-elements, as far as asked for.
    pub done: Vec<(u16, Rc<cascade::Done>)>,
}
fn gather(vm: &mut Vm, n: NodeId) -> Groups {
    let mut out = Found::default();
    if based::is_any() {
        let host = based::host_of_picker(&page(vm).dom, n);
        let is_own = |h: &NodeId| based::how(vm, *h) == based::How::Menu { picker: true };
        if let Some(host) = host.filter(is_own) {
            out.all = based::rules_of_picker(vm, host);
            return settled(vm, n, out);
        }
    }
    let own = usual(vm);
    collect(vm, &own, n, None, 0, false, &mut out);
    let dom = &page(vm).dom;
    let doc = dom.node(n).doc;
    let old = dom.document(doc).map(|d| d.quirks);
    if old == Some(kobo_dom::Quirks::Quirks) {
        let own = in_quirks(vm);
        collect(vm, &own, n, None, 0, false, &mut out);
    }
    if let Some(own) = mended(vm, doc) {
        collect(vm, &own, n, None, 0, false, &mut out);
    }
    let root = page(vm).dom.root(n);
    let host = host_of(vm, root);
    for ix in rules_of(vm, root).iter() {
        collect(vm, ix, n, host, 0, true, &mut out);
    }
    if page(vm).dom.shadows {
        from_other_trees(vm, n, host, &mut out);
    }
    let old = hints(vm, n).map(|b| (b, i8::MIN, false));
    let own = inline_block(vm, n).map(|b| (b, 0, true));
    for (b, depth, inline) in old.into_iter().chain(own) {
        let hit = Hit {
            source: Source::Inline(b),
            author: true,
            depth,
            inline,
            moved: false,
            steps: 0,
        };
        out.all.push((0, hit));
    }
    if steers::is_any() {
        steer(vm, n, &mut out);
    }
    super::views::spread(vm, n, &mut out.all, &mut out.late);
    settled(vm, n, out)
}
/// Goes through the rules for the buttons and marks that scroll something, if
/// there are any among those that were found.
fn steer(vm: &mut Vm, n: NodeId, out: &mut Found) {
    let Some(is_logical) = steers::spoken(page(vm), &out.all, &out.late) else {
        return;
    };
    let mut mode = cascade::Mode::default();
    if is_logical {
        // Its own rules say which way its lines go.
        let own: Vec<_> = out.all.iter().filter(|h| h.0 == 0).cloned().collect();
        ask_early(vm, n, &own);
        mode = cascade::base(vm, (n, 0)).mode;
    }
    let usual = steering(vm);
    collect(vm, &usual, n, None, 0, false, out);
    steers::sort_out(vm, n, &mode, &mut out.all, &mut out.late);
}
/// What is usual for the buttons and marks that scroll something.
fn steering(vm: &mut Vm) -> Rc<Index> {
    if let Some(i) = &styles(vm).steering {
        return i.clone();
    }
    let screen = super::watch::screen(vm);
    let s = styles(vm);
    let i = index::fixed(include_str!("markers.css"), 1, &screen, &mut s.pseudos);
    s.steering = Some(i.clone());
    s.questions = None;
    i
}
/// Adds what an index of the program itself has for an element.
pub(super) fn add_own(vm: &mut Vm, ix: &Rc<Index>, n: NodeId, all: &mut Vec<(u16, Hit)>) {
    let mut found = Found::default();
    collect(vm, ix, n, None, 0, false, &mut found);
    all.append(&mut found.all);
}
/// Lets values be asked for that hang on nothing but these rules.
pub(super) fn ask_early(vm: &mut Vm, n: NodeId, all: &[(u16, Hit)]) {
    let groups = sorted(vm, all.to_vec());
    for_now(vm, n, &groups);
}
/// Makes groups of what was found, once those that came late are asked, and
/// adds what animations come to.
fn settled(vm: &mut Vm, n: NodeId, mut found: Found) -> Groups {
    found.all.retain(|h| !h.1.moved);
    based::add(vm, n, &mut found.all);
    let mut groups = if found.late.is_empty() {
        let groups = sorted(vm, std::mem::take(&mut found.all));
        let moves = |g: &(u16, Rc<Group>)| g.1.marks() & MOVES != 0;
        let p = page(vm);
        let is_shown = !motion::laid_over(p, n).is_empty() || !crate::driven::seen(p, n).is_empty();
        if !is_shown && !groups.iter().any(moves) {
            return groups;
        }
        let hits = |g: &(u16, Rc<Group>)| {
            let which = g.0;
            let all: Vec<_> = g.1.hits.iter().map(|h| (which, h.clone())).collect();
            all
        };
        found.all = groups.iter().flat_map(hits).collect();
        groups
    } else {
        sorted(vm, found.all.clone())
    };
    if !found.late.is_empty() {
        for_now(vm, n, &groups);
        for (which, hit) in std::mem::take(&mut found.late) {
            if let Source::Rule(ix, e) = &hit.source {
                let rules = ix.entries[*e as usize].containers.as_deref();
                if containers::hold(vm, rules.unwrap_or_default(), n, true) {
                    found.all.push((which, hit));
                }
            }
        }
        groups = sorted(vm, found.all.clone());
    }
    let shown = motion::laid_over(page(vm), n);
    let seen = crate::driven::seen(page(vm), n);
    let moves = |g: &(u16, Rc<Group>)| g.1.marks() & MOVES != 0;
    if shown.is_empty() && seen.is_empty() && !groups.iter().any(moves) {
        return groups;
    }
    // Which animations it has, and which keyframe is seen, hangs on values it
    // has without them. Some of these may come from further out.
    let far = |h: &Hit| h.source.with(motion::goes_by_others);
    let by_others = groups.iter().any(|g| moves(g) && g.1.hits.iter().any(far));
    for_now(vm, n, &groups);
    if by_others {
        // What a pseudo-element says of its own may hang on any others.
        let mut moving = groups.iter().filter(|g| moves(g));
        let names = match (moving.next(), moving.next()) {
            (Some((0, g)), None) => g.goes_by().cloned(),
            _ => None,
        };
        let marks = marks_for(vm, n, names.as_ref());
        let of = styles(vm).asking.entry(n).or_insert(Some(Moves::default()));
        if of.is_some() {
            *of = Some(Moves { names, marks });
        }
    }
    let mut count = 0;
    let mut add = |which: u16, source: Source, is_passing: bool| {
        let hit = Hit {
            source,
            author: true,
            depth: 0,
            inline: false,
            moved: true,
            steps: if is_passing { PASSING } else { count },
        };
        count += 1;
        found.all.push((which, hit));
    };
    for (which, _) in groups.iter().filter(|g| moves(g)) {
        for r in motion::ends(vm, (n, *which)) {
            let stamp = r.stamp.get();
            add(*which, Source::Frame(r, stamp), false);
        }
    }
    for (which, b, is_passing) in shown {
        add(which, Source::Inline(b), is_passing);
    }
    for (which, b) in seen {
        add(which, Source::Inline(b), false);
    }
    sorted(vm, found.all)
}
/// What the animations of an element go by.
#[derive(Clone, Default)]
pub struct Moves {
    /// The custom properties, unless it may be any of them.
    names: Option<Rc<[Rc<str>]>>,
    marks: [u128; 2],
}
fn marks_for(vm: &mut Vm, n: NodeId, names: Option<&Rc<[Rc<str>]>>) -> [u128; 2] {
    let all = cascade::customs(vm, (n, 0));
    names.map_or_else(|| all.marks(), |names| all.marks_of(names))
}
/// Lets questions about an element be answered by a part of its rules. Whoever
/// calls this puts all of them in the place afterwards.
fn for_now(vm: &mut Vm, n: NodeId, groups: &Groups) {
    let own = Kept {
        groups: groups.clone(),
        done: Vec::new(),
    };
    let connected = page(vm).dom.node(n).connected;
    let s = styles(vm);
    s.kept_of(connected).insert(n, own);
    s.asked_early = true;
}
/// The keyframes of a name that an element can see: those of the tree in which
/// it is told to move and of those around that. Where that is not known, those
/// of its own tree, of the one it holds and of those around it.
pub fn frames(vm: &mut Vm, k: cascade::Key, name: &str) -> Option<Rc<Rule>> {
    let n = k.0;
    if k.1 != 0 && name.starts_with("-ua-") {
        if let Some(f) = super::views::frames(page(vm), n, name) {
            return Some(f);
        }
    }
    if page(vm).dom.shadows {
        if let Some(tree) = cascade::told_in(vm, k, "animation-name") {
            let trees = outward(vm, tree);
            return trees.into_iter().find_map(|tree| {
                let runs = rules_of(vm, tree);
                index::ruling(&runs, |r| r.frames.get(name))
            });
        }
    }
    let shadow = page(vm).dom.element(n).and_then(|e| e.shadow);
    let mut trees: Vec<NodeId> = shadow.into_iter().collect();
    let own = page(vm).dom.root(n);
    trees.extend(outward(vm, own));
    let of = |vm: &mut Vm, tree: NodeId| {
        let runs = rules_of(vm, tree);
        index::ruling(&runs, |r| r.frames.get(name))
    };
    if let Some(f) = trees.into_iter().find_map(|tree| of(vm, tree)) {
        return Some(f);
    }
    // A tree that shows it in a slot may say how it moves, and then has the
    // keyframes too.
    let mut at = n;
    for depth in 1..32 {
        at = page(vm).dom.assigned_slot(at)?;
        let tree = page(vm).dom.root(at);
        let host = host_of(vm, tree);
        let mut said = Found::default();
        for ix in rules_of(vm, tree)
            .iter()
            .filter(|ix| !ix.slotted.is_empty())
        {
            collect(vm, ix, n, host, -depth, true, &mut said);
        }
        let moves = |d: &decl::Decl| &*d.name.text() == "animation-name";
        let mut hits = said.all.iter().chain(&said.late);
        if hits.any(|h| h.1.source.with(|b| b.list.iter().any(moves))) {
            return of(vm, tree);
        }
    }
    None
}
/// A tree and those around it, the nearest first.
pub fn outward(vm: &mut Vm, tree: NodeId) -> Vec<NodeId> {
    let mut trees = vec![tree];
    while let Some(host) = host_of(vm, trees[trees.len() - 1]) {
        trees.push(page(vm).dom.root(host));
    }
    trees
}
/// The tree whose sheets have this run of rules, of all that may speak of an
/// element.
pub fn tree_with(vm: &mut Vm, n: NodeId, run: &Rc<Index>) -> Option<NodeId> {
    let own = page(vm).dom.root(n);
    let mut trees = outward(vm, own);
    trees.extend(page(vm).dom.element(n).and_then(|e| e.shadow));
    let mut at = n;
    for _ in 1..32 {
        let Some(slot) = page(vm).dom.assigned_slot(at) else {
            break;
        };
        at = slot;
        trees.push(page(vm).dom.root(at));
    }
    let has = |vm: &mut Vm, tree: NodeId| rules_of(vm, tree).iter().any(|r| Rc::ptr_eq(r, run));
    trees.into_iter().find(|tree| has(vm, *tree))
}
/// The function of a name for an element: that of its own tree or else of one
/// around it. The one in the layer that counts most does, and there the last.
pub fn function(vm: &mut Vm, n: NodeId, name: &str) -> Option<Rc<Function>> {
    let own = page(vm).dom.root(n);
    let mut trees = outward(vm, own);
    // What is said of a host from within has its functions there.
    trees.extend(page(vm).dom.element(n).and_then(|e| e.shadow));
    trees.into_iter().find_map(|tree| {
        let runs = rules_of(vm, tree);
        let all = runs.iter().flat_map(|ix| {
            let all = ix.functions.get(name).into_iter().flatten();
            all.map(|f| (ix.rank(f.layer), f))
        });
        all.max_by_key(|f| f.0).map(|f| f.1.clone())
    })
}
/// The depth of the tree an element is the host of, below that of any slot.
const WITHIN: i8 = -32;
fn from_other_trees(vm: &mut Vm, n: NodeId, host: Option<NodeId>, out: &mut Found) {
    // The tree an element is the host of has less to say than its own, and than
    // those it is slotted into, which are further out.
    let shadow = page(vm).dom.element(n).and_then(|e| e.shadow);
    if let Some(s) = shadow {
        for ix in rules_of(vm, s).iter().filter(|ix| ix.is_about(1)) {
            collect(vm, ix, n, Some(n), WITHIN, true, out);
        }
    }
    // And so do the trees it is slotted into, the further in the less.
    let mut at = n;
    for depth in 1..32 {
        let Some(slot) = page(vm).dom.assigned_slot(at) else {
            break;
        };
        let tree = page(vm).dom.root(slot);
        let host = host_of(vm, tree);
        for ix in rules_of(vm, tree).iter() {
            if ix.is_about(2) {
                collect(vm, ix, n, host, -depth, true, out);
            }
        }
        at = slot;
    }
    // Trees further out reach in by the names of parts, and `:host::part()`
    // does from within.
    if page(vm).dom.has_attr(n, &local_name!("part")) {
        let own = page(vm).dom.root(n);
        if host.is_some() {
            let from = [out.all.len(), out.late.len()];
            for ix in rules_of(vm, own).iter().filter(|ix| ix.is_about(3)) {
                collect(vm, ix, n, host, 1, true, out);
            }
            let hits = out.all[from[0]..].iter_mut();
            hits.chain(&mut out.late[from[1]..])
                .for_each(|h| h.1.depth = 0);
        }
        let mut inside = host;
        for depth in 1..32 {
            let Some(h) = inside else { break };
            let tree = page(vm).dom.root(h);
            inside = host_of(vm, tree);
            for ix in rules_of(vm, tree).iter().filter(|ix| ix.is_about(3)) {
                collect(vm, ix, n, inside, depth, true, out);
            }
        }
    }
}
/// What attributes from before there were styles say. They lose against any
/// rule. Equal ones are one block.
fn hints(vm: &mut Vm, n: NodeId) -> Option<SharedBlock> {
    let p = &*page(vm);
    let by_text = p.dom.node(n).connected && crate::global::goes_by_text(&p.dom, n);
    let by_text = by_text.then(|| crate::global::direction(p, n));
    let block = super::hints::of(p, n);
    let s = styles(vm);
    match by_text {
        Some(way) => s.by_text.insert(n, way),
        None => s.by_text.remove(&n),
    };
    let block = block?;
    let mut h = DefaultHasher::new();
    for d in &block.borrow().list {
        if let decl::Name::Long(p) = d.name {
            p.hash(&mut h);
        }
        d.val.shown().hash(&mut h);
    }
    let list = s.hints.entry(h.finish()).or_default();
    let old = list.iter().find(|b| b.borrow().list == block.borrow().list);
    if let Some(b) = old {
        return Some(b.clone());
    }
    list.push(block.clone());
    Some(block)
}
/// Makes groups of what was found.
fn sorted(vm: &mut Vm, mut all: Vec<(u16, Hit)>) -> Groups {
    let key = |x: &(u16, Hit)| (x.0, x.1.order());
    // A short stable sort needs no scratch allocation. On long lists it
    // pays to read the sheet position only once per hit.
    let shared = &mut styles(vm).shared;
    let mut save = None;
    if (3..=LONG_LIMIT).contains(&all.len()) && rule_key(&all[all.len() - 1]).is_some() {
        // The middle often belongs to a common reset sheet. Use the
        // last rule too, then verify the complete key before sharing.
        let hash = all.len()
            ^ all[all.len() / 2].1.place().1 as usize
            ^ (all[all.len() - 1].1.place().1 as usize).wrapping_mul(31);
        let slot = if all.len() <= SHORT_LIMIT {
            hash % SHORT_SLOTS
        } else if all.len() <= REGULAR_LIMIT {
            SHORT_SLOTS + hash % REGULAR_SLOTS
        } else {
            SHORT_SLOTS + REGULAR_SLOTS + hash % LONG_SLOTS
        };
        let recent = &mut shared.recent[slot];
        if let Some(groups) = recent.as_ref().and_then(|r| r.same(&all)) {
            return groups;
        }
        let mut rules = recent.take().map(|r| r.rules).unwrap_or_default();
        rules.clear();
        rules.reserve_exact(all.len());
        for hit in &all {
            let Some(k) = rule_key(hit) else { break };
            rules.push(k);
        }
        if rules.len() == all.len() {
            save = Some((slot, rules));
        }
    }
    if all.len() <= SHORT_LIMIT {
        all.sort_by_key(key);
    } else if !all.is_sorted_by_key(key) {
        all.sort_by_cached_key(key);
    }
    let groups = in_order(shared, all);
    if let Some((slot, rules)) = save {
        shared.recent[slot] = Some(Recent {
            rules,
            groups: Rc::downgrade(&groups),
        });
    }
    groups
}
fn in_order(shared: &mut Shared, mut all: Vec<(u16, Hit)>) -> Groups {
    // A class that is written twice finds its rules twice.
    all.dedup_by(|a, b| a.0 == b.0 && a.1.source.is(&b.1.source) && a.1.depth == b.1.depth);
    let mut out: Vec<(u16, Rc<Group>)> = Vec::new();
    if all.last().is_none_or(|x| x.0 == 0) {
        let group = match shared.lookup(all.iter().map(|(_, h)| h)) {
            Ok(group) => group,
            Err(key) => shared.insert(key, all.into_iter().map(|(_, h)| h).collect()),
        };
        return Rc::from([(0, group)]);
    }
    let mut hits = Vec::new();
    let mut of = 0;
    for (which, h) in all {
        if which != of {
            out.push((of, shared.one(std::mem::take(&mut hits))));
            of = which;
        }
        hits.push(h);
    }
    out.push((of, shared.one(hits)));
    out.into()
}
/// What of an index is for an element.
fn collect(
    vm: &mut Vm,
    ix: &Rc<Index>,
    n: NodeId,
    host: Option<NodeId>,
    depth: i8,
    author: bool,
    out: &mut Found,
) {
    let touched = cascade::touched(vm);
    let p = &*page(vm);
    let Some(s) = p.part_ref::<Styles>() else {
        return;
    };
    let states = WithTouched(p, &touched);
    let mut m = Matcher::styles(&p.dom, &states, n);
    m.host = host;
    // Nobody asks twice for what is so only once.
    if p.dom.node(n).connected && !out.is_starting {
        m.memory = Some(&s.asks);
    }
    // Whoever says how large a container is needs more than this borrows.
    let mut open: Vec<(usize, u32)> = Vec::new();
    let is_starting = out.is_starting;
    let mut look = |c: &Candidate, word: Option<&[u8]>| {
        let e = &ix.entries[c.entry as usize];
        let steps = match &e.scopes {
            None => m.matches_indexed(e.selector(), n, word).then_some(u32::MAX),
            Some(_) => in_scopes(&mut m, e, n),
        };
        let Some(steps) = steps else { return };
        let hit = Hit {
            source: Source::Rule(ix.clone(), c.entry),
            author,
            depth,
            inline: false,
            moved: false,
            steps: u32::MAX - steps,
        };
        match &e.containers {
            Some(_) if e.which != 0 => out.late.push((e.which, hit)),
            Some(_) => {
                open.push((out.all.len(), c.entry));
                out.all.push((0, hit));
            }
            None => out.all.push((e.which, hit)),
        }
    };
    match depth {
        _ if is_starting => {
            let which = match depth {
                0 => 0,
                WITHIN => 1,
                ..=-1 => 2,
                _ => 3,
            };
            ix.starting[which].iter().for_each(|c| look(c, None));
        }
        0 => {
            let mut above = None;
            let marks = s.marks(&p.dom, n);
            let mut all = |list: Option<&Vec<Candidate>>, word: Option<&[u8]>| {
                let Some(list) = list else { return };
                for c in list {
                    if c.may_be(marks, &mut above, || s.above(&p.dom, n)) {
                        look(c, word);
                    }
                }
            };
            if !ix.ids.is_empty() {
                if let Some(id) = p.dom.attr(n, &local_name!("id")) {
                    all(ix.ids.get(&id.loose_key()), None);
                }
            }
            if !ix.classes.is_empty() {
                if let Some(c) = p.dom.attr(n, &local_name!("class")) {
                    for (key, range) in c.word_ranges() {
                        let word = match c {
                            Text::Latin1(bytes) => Some(&bytes[range]),
                            Text::Wide(_) => None,
                        };
                        all(ix.classes.get(&key), word);
                    }
                }
            }
            if let Some(t) = p.dom.local(n) {
                all(ix.kinds.get(&kind_name(t)), None);
            }
            all(Some(&ix.rest), None);
        }
        WITHIN => ix.host.iter().for_each(|c| look(c, None)),
        ..=-1 => ix.slotted.iter().for_each(|c| look(c, None)),
        _ => ix.parts.iter().for_each(|c| look(c, None)),
    }
    if !(open.is_empty() && out.late.is_empty()) {
        styles(vm).asking.insert(n, None);
    }
    for (at, e) in open.into_iter().rev() {
        let rules = ix.entries[e as usize].containers.as_deref();
        if !containers::hold(vm, rules.unwrap_or_default(), n, false) {
            out.all.remove(at);
        }
    }
}
/// Whether a rule in `@scope` is for an element, and how far away the root of
/// the scope is.
fn in_scopes(m: &mut Matcher, e: &index::Entry, n: NodeId) -> Option<u32> {
    let scopes = e.scopes.as_ref()?;
    // Where an answer may be another one for each `:scope`, none is kept.
    let memory = m.memory;
    if !e.is_steady {
        m.memory = None;
    }
    let found = root_for(m, e, scopes, n);
    m.scope = None;
    m.memory = memory;
    found
}
fn root_for(m: &mut Matcher, e: &index::Entry, scopes: &[Rc<Scope>], n: NodeId) -> Option<u32> {
    let up = |m: &Matcher, a: NodeId| match m.host {
        Some(h) if h == a => None,
        _ => m.dom.parent_element(a).or_else(|| {
            let shadow = m.dom.parent(a).and_then(|p| m.dom.shadow(p))?;
            Some(shadow.host).filter(|h| m.host == Some(*h))
        }),
    };
    let (last, outer) = scopes.split_last()?;
    let fits = |m: &mut Matcher, way: &[NodeId], i: usize| {
        m.scope = Some(way[i]);
        let is_cut = |l: &Rc<SelectorList>| way[..=i].iter().any(|x| m.matches(l, *x));
        (i > 0 || !e.is_below)
            && !last.end.as_ref().is_some_and(is_cut)
            && m.matches_one(e.selector(), n)
    };
    let mut way = vec![n];
    if outer.is_empty() {
        // Most are near, so what is further out is only looked at when it has
        // to be.
        let mut i = 0;
        loop {
            m.scope = None;
            if begins(m, last, way[i]) && fits(m, &way, i) {
                return Some(i as u32);
            }
            way.push(up(m, way[i])?);
            i += 1;
        }
    }
    while let Some(a) = up(m, way[way.len() - 1]) {
        way.push(a);
    }
    // Of each scope the places where it begins, which are within the one
    // around it.
    m.scope = None;
    let mut roots: Vec<usize> = (0..way.len())
        .filter(|i| begins(m, &outer[0], way[*i]))
        .collect();
    for (around, one) in scopes.iter().zip(&scopes[1..]) {
        let mut is_root = vec![false; way.len()];
        for r in roots {
            m.scope = Some(way[r]);
            for i in (0..=r).rev() {
                if around.end.as_ref().is_some_and(|l| m.matches(l, way[i])) {
                    break;
                }
                is_root[i] = is_root[i] || begins(m, one, way[i]);
            }
        }
        roots = (0..way.len()).filter(|i| is_root[*i]).collect();
    }
    let found = roots.into_iter().find(|i| fits(m, &way, *i));
    found.map(|i| i as u32)
}
/// Whether a scope begins at an element.
fn begins(m: &Matcher, s: &Scope, n: NodeId) -> bool {
    if let Some(l) = &s.start {
        return m.matches(l, n);
    }
    // Without a start, the scope is where the sheet's element is.
    let owner = s.rule.home().and_then(|s| s.owner.get());
    let of = owner.and_then(|o| m.dom.parent(o));
    if let Some(host) = of.and_then(|p| m.dom.shadow(p)).map(|s| s.host) {
        return n == host;
    }
    match of.filter(|p| m.dom.is_element(*p) && !m.dom.is_html(*p, &local_name!("head"))) {
        Some(p) => p == n,
        None if m.host.is_some() => m.host == Some(n),
        None => m.dom.parent_element(n).is_none(),
    }
}
impl Styles {
    pub(super) fn kept_of(&mut self, connected: bool) -> &mut QuickMap<NodeId, Kept> {
        match connected {
            true => &mut self.kept,
            false => &mut self.loose,
        }
    }
    /// See [`index::marks_of`]. An element is asked for by one run of rules
    /// after the other.
    fn marks(&self, dom: &Dom, n: NodeId) -> u64 {
        match self.marked.get() {
            Some((of, marks)) if of == n => marks,
            _ => {
                let marks = index::marks_of(dom, n);
                self.marked.set(Some((n, marks)));
                marks
            }
        }
    }
    /// The names on all elements around one, in its own tree.
    fn above(&self, dom: &Dom, n: NodeId) -> Bloom {
        let mut all = self.blooms.borrow_mut();
        let mut path = Vec::new();
        let mut at = dom.parent_element(n);
        let mut b = loop {
            let Some(a) = at else { break Bloom::default() };
            if let Some(b) = all.get(&a) {
                break *b;
            }
            path.push(a);
            at = dom.parent_element(a);
        };
        while let Some(a) = path.pop() {
            speaks::any_name(dom, a, |name| {
                b.add(name);
                false
            });
            if let Some(e) = dom.element(a) {
                for attr in &e.attrs {
                    b.add(speaks::attr_name(&attr.name.local));
                }
            }
            all.insert(a, b);
        }
        b
    }
}

// ---- What a change means ----

/// Forgets what is out of date.
#[inline]
pub fn fresh(vm: &mut Vm) {
    // Most reads in a layout pass see the same tree. Keep the check
    // independent of the stack space used to process a batch of changes.
    let p = page(vm);
    let at = (p.dom.version, p.states, p.options.width, p.options.height);
    if p.styled != Some(at) {
        let ticks = p.ticks;
        refresh(vm, at, ticks);
    }
}

#[inline(never)]
fn refresh(vm: &mut Vm, at: (u64, u64, u32, u32), ticks: [u64; 2]) {
    let (_, _, w, h) = at;
    let s = sheets::sheets(vm);
    let (sheets, whole) = (s.version, s.whole);
    let now = (at.0, at.1, sheets, w, h);
    let s = styles(vm);
    if s.of == now && s.owed.is_none() {
        page(vm).styled = Some(at);
        return;
    }
    if s.owed.is_some() && page(vm).over.is_none() {
        // Whoever was broken off here may ask for more before it ends itself.
        // One of several steps does a little in any case, or there would be no
        // end to them.
        let (watcher, over) = crate::boxes::watch(vm);
        if over.is_some_and(|o| o()) {
            if let Some(w) = watcher {
                vm.heed(&w);
            }
            return;
        }
    }
    vm.heap.worked_long();
    let s = styles(vm);
    let old = std::mem::replace(&mut s.of, now);
    let before = std::mem::replace(&mut s.ticks, ticks);
    let turned = [0, 1].map(|i| ticks[i].wrapping_sub(before[i]));
    let known = s.whole == whole && (old.3, old.4) == (w, h);
    s.whole = whole;
    let t = &mut page(vm).dom.touches;
    let known = known && t.on && !t.lost;
    let touches = std::mem::take(&mut t.all);
    let told = std::mem::take(&mut t.steps);
    (t.on, t.lost) = (true, false);
    let s = styles(vm);
    s.shown.clear();
    // Whoever was asked for since the last change was answered by this.
    if s.touched.take().is_some_and(|t| s.answered != Some(t)) {
        s.answered = None;
    }
    s.styled = None;
    s.loose.clear();
    s.blooms.get_mut().clear();
    s.marked.set(None);
    if !known {
        s.forget();
        if old.2 != sheets || (old.3, old.4) != (w, h) {
            s.trees.clear();
        }
        return;
    }
    let owed = s.owed.take();
    let (watcher, over) = crate::boxes::watch(vm);
    let mut c = Catch::new(vm);
    c.over = over;
    if let Some(o) = owed {
        c.take_up(o);
    }
    if old.2 != sheets {
        // Layers may count otherwise now.
        styles(c.vm).alike.clear();
        c.sheets();
    }
    // A state changed, or the tree did without a touch for it.
    // What has only happened in controls is known to be that.
    let states = now.1.wrapping_sub(old.1) != turned[0];
    let untold = states || now.0.wrapping_sub(old.0) != told.wrapping_add(turned[1]);
    let checkbox = if !states
        && !untold
        && touches.is_empty()
        && old.2 == sheets
        && turned != [0; 2]
        && !c.page().dom.shadows
    {
        crate::forms::only_checkbox(c.page(), before)
    } else {
        None
    };
    c.up(touches, states, untold, turned != [0; 2], checkbox);
    if c.cut {
        if let Some(w) = watcher {
            vm.heed(&w);
        }
        // To ask for the size of a frame would come back here, to be broken
        // off again and to ask again.
        return;
    }
    // How large a frame is may hang on what was just found out.
    let trees: Vec<(NodeId, (f64, f64))> =
        styles(vm).trees.iter().map(|(r, t)| (*r, t.size)).collect();
    let mut done = Vec::new();
    for (root, size) in trees {
        let doc = page(vm).dom.node(root).doc;
        if done.contains(&doc) {
            continue;
        }
        let screen = super::watch::screen_of(vm, doc);
        if size != (screen.width, screen.height) {
            for n in cascade::forget_in(page(vm), doc) {
                styles(vm).turn(n);
            }
            done.push(doc);
        }
    }
}

/// Looks for the rules of some elements again: what scrolls beside them stands
/// otherwise now, and no selector of an element can ask for that.
pub fn look_at(vm: &mut Vm, all: &[NodeId]) {
    fresh(vm);
    if styles(vm).owed.is_some() {
        // Whoever goes on with that finds them out of date as well.
        return;
    }
    let mut c = Catch::new(vm);
    all.iter().for_each(|n| c.suspect(*n));
    c.look_again(false);
}

/// The same when it may be broken off: whether nothing is left to do.
pub fn is_fresh(vm: &mut Vm) -> bool {
    fresh(vm);
    styles(vm).owed.is_none()
}
/// A container has another size, or is one only now: what is in it may have
/// other rules, and other lengths where they are shares of it.
pub fn resized(vm: &mut Vm, n: NodeId) {
    fresh(vm);
    let mut c = Catch::new(vm);
    c.undo(n);
    if !styles(c.vm).asking.is_empty() {
        c.ask_containers();
    }
}

/// What is still to be done of finding out what a change has turned, when the
/// script that waited for it was ended. Until that is done nobody gets a style:
/// it comes first whenever one is asked for. Values that were worked out in
/// between are forgotten with those they hang on.
pub(super) struct Owed {
    suspects: Vec<NodeId>,
    undone: QuickSet<NodeId>,
    all_undone: bool,
    ask: Vec<(NodeId, usize)>,
    /// Elements whose rules ask a container and that had no turn yet.
    late: Vec<NodeId>,
}
impl Owed {
    pub fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.suspects.retain(|n| !gone(*n));
        self.undone.retain(|n| !gone(*n));
        self.ask.retain(|a| !gone(a.0));
        self.late.retain(|n| !gone(*n));
    }
}
/// After how many elements it is asked whether the script is over.
const EVERY: u32 = if cfg!(test) { 1 } else { 8 };

/// An element is a container only now, or of another kind, and everything in it
/// is about to be asked for its styles. What asks a container is forgotten
/// until then: some of it may be in a container further in, which turns up
/// later and would have to be told again.
pub fn became(vm: &mut Vm, n: NodeId) {
    fresh(vm);
    let mut c = Catch::new(vm);
    c.undo(n);
    let s = styles(c.vm);
    if s.asking.is_empty() {
        return;
    }
    for x in c.undone.iter().filter(|&&x| x != n) {
        if s.asking.remove(x).is_some() {
            s.kept.remove(x);
            s.asks.0.get_mut().remove(x);
        }
    }
    // Those before and after it ask it themselves.
    c.renew(n);
}

/// Finds out what of the styles a change may have turned.
struct Catch<'a> {
    vm: &'a mut Vm,
    /// Elements whose rules have to be looked for again.
    suspects: Vec<NodeId>,
    suspected: QuickSet<NodeId>,
    /// Elements for which the same rules hold as before, with something else
    /// laid over them.
    moved: Vec<NodeId>,
    /// Elements all of whose insides are among them already.
    wide: QuickSet<NodeId>,
    /// Those about which nothing is known any more, with all in them.
    dropped: QuickSet<NodeId>,
    /// Those whose values are forgotten, with all in them.
    undone: QuickSet<NodeId>,
    /// The values of all elements are forgotten.
    all_undone: bool,
    /// The same from work that was given up earlier.
    undone_before: QuickSet<NodeId>,
    /// Questions to ask again.
    ask: Vec<(NodeId, usize)>,
    /// Those left that ask a container, from work that was given up.
    late: Vec<NodeId>,
    /// Elements whose `:has()` is asked again already.
    climbed: QuickSet<NodeId>,
    /// It is asked again for another reason than that something came or left.
    renamed: bool,
    /// Something left the tree.
    left: bool,
    over: Option<Over>,
    asked: u32,
    /// The script that waits for this was ended.
    cut: bool,
    /// Elements that may still be gone past in search of those a change matters
    /// to. After many changes to a long row it is less work to look at each
    /// element once than to find out which of them may stay.
    patience: usize,
}
/// Attributes that scripts often set and that no pseudo-class of a state hangs
/// on, so that nothing has to be asked again anywhere else.
const NO_STATE: [&str; 14] = [
    "alt",
    "d",
    "decoding",
    "fill",
    "height",
    "loading",
    "role",
    "sizes",
    "src",
    "srcset",
    "stroke",
    "title",
    "transform",
    "width",
];
/// A checkbox can affect this relative selector only at an ancestor.
/// Siblings, filtered counts and tests of the validity of an unrelated
/// form all require the general walk.
fn local_to_checkbox(part: &Piece) -> bool {
    use kobo_dom::select::{Comb, State};
    let Piece::Has(list) = part else { return false };
    list.all.iter().all(|s| {
        s.parts.iter().all(|p| {
            matches!(
                p,
                Piece::Anchor
                    | Piece::Comb(Comb::Descendant | Comb::Child)
                    | Piece::Type { .. }
                    | Piece::Any(_)
                    | Piece::Id(_)
                    | Piece::Class(_)
                    | Piece::Attr(_)
                    | Piece::State(State::Checked, _)
            )
        })
    })
}

/// Kinds of questions that have to be asked of every element again.
#[derive(Default)]
struct Wanted {
    state: bool,
    /// Only those that what is in a control has a say in.
    controls: bool,
    checkbox: Option<NodeId>,
    language: bool,
    way: bool,
    level: bool,
    /// Those that hang on names anywhere in the tree.
    out: bool,
}

impl<'a> Catch<'a> {
    fn new(vm: &'a mut Vm) -> Catch<'a> {
        let patience = 1000 + 32 * styles(vm).kept.len();
        Catch {
            vm,
            patience,
            suspects: Vec::new(),
            suspected: QuickSet::default(),
            moved: Vec::new(),
            wide: QuickSet::default(),
            dropped: QuickSet::default(),
            undone: QuickSet::default(),
            all_undone: false,
            ask: Vec::new(),
            late: Vec::new(),
            undone_before: QuickSet::default(),
            climbed: QuickSet::default(),
            renamed: false,
            left: false,
            over: None,
            asked: 0,
            cut: false,
        }
    }
    fn page(&mut self) -> &mut Page {
        page(self.vm)
    }
    /// Whether to leave the rest for the next time.
    fn is_over(&mut self) -> bool {
        self.asked += 1;
        if self.asked >= EVERY && !self.cut {
            self.asked = 0;
            self.cut = self.over.as_ref().is_some_and(|o| o());
        }
        self.cut
    }
    fn owe(&mut self, suspects: Vec<NodeId>) {
        let mut undone = std::mem::take(&mut self.undone);
        undone.extend(self.undone_before.drain());
        let owed = Owed {
            suspects,
            undone,
            all_undone: self.all_undone,
            ask: std::mem::take(&mut self.ask),
            late: std::mem::take(&mut self.late),
        };
        styles(self.vm).owed = Some(owed);
        self.page().styled = None;
    }
    fn take_up(&mut self, o: Owed) {
        o.suspects.into_iter().for_each(|n| self.suspect(n));
        // What had come and left by then is not known any more.
        self.renamed = true;
        self.undone_before = o.undone;
        self.all_undone = o.all_undone;
        self.ask = o.ask;
        self.late = o.late;
    }
    fn suspect(&mut self, n: NodeId) {
        if styles(self.vm).kept.contains_key(&n) && self.suspected.insert(n) {
            self.suspects.push(n);
        }
    }
    /// Whether there is patience for so many elements more.
    fn bears(&mut self, more: usize) -> bool {
        self.patience = self.patience.saturating_sub(more);
        self.patience > 0
    }
    fn suspect_all(&mut self) {
        let all: Vec<NodeId> = styles(self.vm).kept.keys().copied().collect();
        all.into_iter().for_each(|n| self.suspect(n));
    }
    /// All runs of rules that are in use.
    fn runs(&mut self) -> Vec<Rc<Index>> {
        let s = styles(self.vm);
        let own = s.usual.iter().chain(&s.in_quirks).chain(&s.steering);
        let own = own.chain(s.mended.iter().map(|m| &m.1));
        let own = own.chain(s.based.runs());
        let all = own.chain(s.trees.values().flat_map(|t| &t.runs));
        all.cloned().collect()
    }

    /// Sheets came, went or have other rules.
    fn sheets(&mut self) {
        let vm = &mut *self.vm;
        super::motion::forget_ends(vm);
        let roots: Vec<NodeId> = styles(vm).trees.keys().copied().collect();
        let mut listed = sheets::by_root(vm);
        let mut turns: Vec<(NodeId, Turn)> = Vec::new();
        for root in roots {
            let mut all = listed.remove(&root).unwrap_or_default();
            all.extend(sheets::adopted(vm, root));
            if styles(vm).trees[&root].is_of(&all) {
                continue;
            }
            let doc = page(vm).dom.node(root).doc;
            let screen = super::watch::screen_of(vm, doc);
            let s = styles(vm);
            let Some(mut t) = s.trees.remove(&root) else {
                continue;
            };
            let turn = match s.tree_for(&all, (screen.width, screen.height)) {
                Some(same) => t.turn_to(same),
                None => t.renew(&all, &screen, &mut s.pseudos),
            };
            turns.push((root, turn));
            let shared = t.shared.clone();
            s.trees.insert(root, t);
            hear_of_containers(vm, &shared);
        }
        let has = |ix: &Rc<Index>| !ix.functions.is_empty();
        let makes = |t: &(NodeId, Turn)| t.1.gone.iter().chain(&t.1.come).any(has);
        let is_other = turns.iter().any(makes);
        if cascade::renew_known(vm) || is_other {
            let s = styles(vm);
            s.kept.values_mut().for_each(|k| k.done.clear());
            s.turned = None;
            self.all_undone = true;
        }
        if turns.is_empty() {
            return;
        }
        styles(vm).questions = None;
        // Another question may get the number of one that is gone.
        if turns.iter().any(|t| !t.1.gone.is_empty()) {
            let live: QuickSet<usize> = self
                .runs()
                .iter()
                .flat_map(|r| r.speaks.asked.keys().copied().collect::<Vec<_>>())
                .collect();
            for of in styles(self.vm).asks.0.get_mut().values_mut() {
                of.list
                    .retain(|c| *c >> 1 < FIXED || live.contains(&(c >> 1 & !1)));
            }
        }
        let kept: Vec<NodeId> = styles(self.vm).kept.keys().copied().collect();
        for (root, turn) in turns {
            let dom = &self.page().dom;
            let host = dom.shadow(root).map(|s| s.host);
            let mut both = turn.gone.iter().chain(&turn.come);
            let parts = dom.shadows && both.any(|r| !r.parts.is_empty());
            let (mut own, mut others) = (Vec::new(), Vec::new());
            for &n in &kept {
                if dom.root(n) == root {
                    own.push(n);
                } else if parts && dom.has_attr(n, &local_name!("part")) {
                    others.push(n);
                }
            }
            if let Some(h) = host {
                others.push(h);
                // What is in a slot may be in one further in too.
                let mut work: Vec<NodeId> = dom.children(h).collect();
                while let Some(n) = work.pop() {
                    others.push(n);
                    if dom.is_html(n, &local_name!("slot")) {
                        work.extend(dom.assigned_nodes(n));
                    }
                }
            }
            for n in own {
                // To look for all its rules again comes to the same, unless
                // they count in another order now.
                if !turn.anew && self.is_over() {
                    self.suspect(n);
                } else {
                    self.patch(n, host, &turn);
                }
            }
            let mut both = turn.gone.iter().chain(&turn.come);
            if both.any(|r| !r.frames.is_empty()) {
                // What is in it further in sees these keyframes too.
                let s = styles(self.vm);
                let moves = |n: &&NodeId| {
                    let all = s.kept.get(n).map(|k| &k.groups);
                    all.is_some_and(|g| g.iter().any(|g| g.1.marks() & MOVES != 0))
                };
                others.extend(kept.iter().filter(moves));
            }
            for n in others {
                self.suspect(n);
            }
        }
    }
    /// Takes hits from runs that are gone away and looks for those from new
    /// ones.
    fn patch(&mut self, n: NodeId, host: Option<NodeId>, turn: &Turn) {
        let old = match styles(self.vm).kept.get(&n) {
            Some(k) => k.groups.clone(),
            None => return,
        };
        let is_gone = |h: &Hit| match &h.source {
            Source::Rule(ix, _) => h.depth == 0 && turn.gone.iter().any(|g| Rc::ptr_eq(g, ix)),
            Source::Inline(_) | Source::Frame(..) => false,
        };
        let mut found = Found::default();
        for ix in &turn.come {
            collect(self.vm, ix, n, host, 0, true, &mut found);
        }
        let mut hits = old.iter().flat_map(|g| &g.1.hits);
        let had = !turn.gone.is_empty() && hits.any(is_gone);
        // Of a sheet that came most elements have nothing.
        if !had && found.all.is_empty() && found.late.is_empty() {
            return;
        }
        let mut all: Vec<(u16, Hit)> = Vec::new();
        for (which, g) in old.iter() {
            let stay = g.hits.iter().filter(|h| !is_gone(h));
            all.extend(stay.map(|h| (*which, h.clone())));
        }
        all.append(&mut found.all);
        found.all = all;
        let new = settled(self.vm, n, found);
        self.put(n, &old, new, turn.anew);
    }
    /// Gives an element the rules found for it now. With `anew` they may count
    /// in another order.
    fn put(&mut self, n: NodeId, old: &Groups, new: Groups, anew: bool) {
        let is_as = |a: &(u16, Rc<Group>), b: &(u16, Rc<Group>)| {
            let (x, y) = (&a.1.hits, &b.1.hits);
            let each = || x.len() == y.len() && x.iter().zip(y).all(|(a, b)| a.says_as(b));
            !anew && a.0 == b.0 && (Rc::ptr_eq(&a.1, &b.1) || each())
        };
        // The element itself always comes first. Compare it just once,
        // then the rules for any pseudo-elements.
        let own = is_as(&old[0], &new[0]);
        let all = own
            && old.len() == new.len()
            && old[1..].iter().zip(&new[1..]).all(|(a, b)| is_as(a, b));
        // Compare layout keys in order, without allocating two lists on
        // each change. A paint-only pseudo-element has no layout key.
        fn keys(g: &Groups) -> impl Iterator<Item = (u16, u64)> + '_ {
            let some = g.iter().filter(|g| g.0 == 0 || g.1.marks() & LAYS != 0);
            some.map(|g| (g.0, g.1.key()))
        }
        let lays = !all && (anew || keys(old).ne(keys(&new)));
        let s = styles(self.vm);
        let Some(k) = s.kept.get_mut(&n) else { return };
        k.groups = new;
        k.done.clear();
        if lays {
            s.turn(n);
        }
        // In a disclosure the children also inherit through
        // ::details-content. Its rules may change independently of the host.
        if !own || !all && self.page().dom.is_html(n, &local_name!("details")) {
            self.undo(n);
        }
        if !all && based::is_any() {
            self.drawn_otherwise(n);
        }
    }
    /// The rules for a control are also those for what opens by it, and what is
    /// in it may have others too. All of that is looked at again, even where it
    /// was before.
    fn drawn_otherwise(&mut self, n: NodeId) {
        let picker = based::picker_of(&page(self.vm).dom, n);
        let turned = based::take_turned(self.vm);
        let s = styles(self.vm);
        let all = picker.into_iter().chain(turned);
        let mut known: Vec<NodeId> = all.filter(|n| s.kept.contains_key(n)).collect();
        for n in &known {
            // Those that wait for their turn know by then.
            self.suspected.insert(*n);
        }
        self.suspects.append(&mut known);
    }
    /// Forgets the values of all in an element.
    fn undo(&mut self, n: NodeId) {
        if !self.undone.insert(n) {
            return;
        }
        let p = page(self.vm);
        let below = below(&p.dom, n, &self.undone);
        // Where they have other rules too, nobody goes through all again.
        self.undone.extend(&below);
        let s = p.part::<Styles>();
        for b in below.into_iter().chain([n]) {
            if let Some(k) = s.kept.get_mut(&b) {
                k.done.clear();
            }
        }
    }
    /// Forgets all about a node and what is in it.
    fn drop(&mut self, n: NodeId) {
        if self.dropped.contains(&n) {
            return;
        }
        let p = page(self.vm);
        let below = below(&p.dom, n, &self.dropped);
        let s = p.part::<Styles>();
        for b in below.into_iter().chain([n]) {
            s.kept.remove(&b);
            s.asks.0.get_mut().remove(&b);
            self.dropped.insert(b);
        }
    }

    /// Goes through all that has happened.
    fn up(
        &mut self,
        touches: Vec<Touch>,
        states: bool,
        untold: bool,
        controls: bool,
        checkbox: Option<NodeId>,
    ) {
        let mut wanted = Wanted {
            state: untold,
            controls,
            checkbox,
            ..Wanted::default()
        };
        let mut text = untold || controls;
        // Parents whose children are others now, with the first element after
        // each change.
        let mut rows: Vec<(NodeId, Vec<Option<NodeId>>)> = Vec::new();
        let mut row_of: QuickMap<NodeId, usize> = QuickMap::default();
        let mut attrs = Vec::new();
        // What is in these is shown in other slots now.
        let mut shown = Vec::new();
        let mut row = |parent: NodeId, next: Option<Option<NodeId>>| {
            let at = *row_of.entry(parent).or_insert_with(|| {
                rows.push((parent, Vec::new()));
                rows.len() - 1
            });
            rows[at].1.extend(next);
        };
        for t in touches {
            match t {
                Touch::Came(n) => {
                    if !self.page().dom.node(n).connected {
                        continue;
                    }
                    self.drop(n);
                    let dom = &self.page().dom;
                    let Some(parent) = dom.parent(n) else {
                        continue;
                    };
                    let next = dom.is_element(n).then(|| next_element(dom, n));
                    row(parent, next);
                    text = true;
                    wanted.state = true;
                }
                Touch::Left(n, parent, [_, next]) => {
                    self.left = true;
                    if n != parent && !self.page().dom.node(n).connected {
                        self.drop(n);
                    }
                    let next = next.filter(|&x| self.page().dom.parent(x) == Some(parent));
                    row(parent, Some(next));
                    text = true;
                    wanted.state = true;
                }
                Touch::Text(n) => {
                    row(n, None);
                    text = true;
                }
                Touch::Slots(root) => {
                    let host = self.page().dom.shadow(root).map(|s| s.host);
                    if let Some(h) = host {
                        shown.push(h);
                        wanted.state = true;
                    }
                }
                Touch::Attribute {
                    target,
                    name,
                    old,
                    new,
                } => match name {
                    local_name!("style") if old.is_none() && new.is_none() => {
                        // A view transition adds or removes pseudo-elements on
                        // its document root. A select can switch between list
                        // and menu rules. Neither can reuse the old matches.
                        let dom = &self.page().dom;
                        if dom.document_element(dom.node(target).doc) == Some(target)
                            || dom.is_html(target, &local_name!("select"))
                        {
                            self.suspect(target);
                        } else {
                            self.moved.push(target);
                        }
                    }
                    _ => attrs.push((target, name, old, new)),
                },
            }
        }
        let runs = self.runs();
        if runs.iter().any(|r| r.speaks.scoped) {
            // Somebody's rules may hang on anything.
            styles(self.vm).asks.clear();
            self.suspect_all();
            return self.look_again(states);
        }
        for (parent, nexts) in rows {
            if self.page().dom.node(parent).connected {
                self.children(&runs, parent, &nexts);
            }
        }
        for h in shown {
            if self.page().dom.node(h).connected {
                self.slotted(&runs, h);
            }
        }
        for (n, name, old, new) in attrs {
            if self.page().dom.node(n).connected {
                self.attribute(&runs, n, &name, (old.as_ref(), new.as_ref()), &mut wanted);
            }
        }
        if text || wanted.way {
            wanted.way = true;
            // A text says something new about few of them.
            let p = &*page(self.vm);
            let all = p.part_ref::<Styles>().map(|s| &s.by_text);
            let turned =
                |(n, way): (&NodeId, &Way)| (crate::global::direction(p, *n) != *way).then_some(*n);
            let turned: Vec<NodeId> = all.into_iter().flatten().filter_map(turned).collect();
            turned.into_iter().for_each(|n| self.suspect(n));
        }
        self.ask_again(&wanted);
        if self.patience == 0 {
            styles(self.vm).asks.clear();
            self.suspect_all();
        }
        self.look_again(states);
    }
    /// Another slot may show an element, or what is in it. Others may hang on
    /// what was answered about those, so the answers are not forgotten but
    /// asked for again.
    fn slotted(&mut self, runs: &[Rc<Index>], n: NodeId) {
        let none = QuickSet::default();
        let all = below(&page(self.vm).dom, n, &none);
        for b in all.into_iter().chain([n]) {
            self.suspect(b);
            self.questions_of(b, |_| true);
        }
        self.undo(n);
        self.renamed = true;
        self.climb(runs, n);
    }
    /// Other children are in an element now, or another text.
    fn children(&mut self, runs: &[Rc<Index>], parent: NodeId, nexts: &[Option<NodeId>]) {
        self.climb(runs, parent);
        self.questions_of(parent, |a| a == About::Inside);
        if nexts.is_empty() {
            return;
        }
        if self.page().dom.is_html(parent, &local_name!("head")) {
            // A `meta` may say the language of the page.
            let all: Vec<NodeId> = styles(self.vm).asks.0.get_mut().keys().copied().collect();
            for n in all {
                self.questions_of(n, |a| a == About::Language);
            }
        }
        if crate::boxes::is_in_formula(&self.page().dom, parent) {
            self.by_place(parent);
        }
        let beside = runs.iter().any(|r| r.speaks.has_beside);
        let kids: Vec<NodeId> = self.page().dom.child_elements(parent).collect();
        for &k in &kids {
            let wanted = |a| a == About::Place || (beside && a == About::Has);
            self.questions_of(k, wanted);
        }
        if styles(self.vm).personal {
            kids.iter().for_each(|&k| self.personal(k));
        }
        let mut names = Vec::new();
        if runs.iter().any(|r| !r.speaks.next.is_empty()) {
            for &n in nexts.iter().flatten() {
                names_of(&self.page().dom, n, &mut names);
                self.beside(runs, n, &names, |s| &s.next);
            }
        }
        if runs.iter().any(|r| !r.speaks.later.is_empty()) {
            // After the only change there was, or anywhere.
            let from = match nexts {
                [None] => kids.len(),
                [Some(n)] => kids.iter().position(|k| k == n).unwrap_or(0),
                _ => 0,
            };
            for &k in &kids[from..] {
                names_of(&self.page().dom, k, &mut names);
                self.beside(runs, k, &names, |s| &s.later);
            }
        }
    }
    /// The parts of a formula are what they are by their place in it.
    fn by_place(&mut self, parent: NodeId) {
        let kids: Vec<NodeId> = self.page().dom.child_elements(parent).take(20).collect();
        kids.into_iter().for_each(|k| self.suspect(k));
    }
    fn beside(
        &mut self,
        runs: &[Rc<Index>],
        n: NodeId,
        names: &[Name],
        pick: impl Fn(&speaks::Speaks) -> &QuickMap<Name, Felt>,
    ) {
        for r in runs {
            let map = pick(&r.speaks);
            if map.is_empty() {
                continue;
            }
            for name in names.iter().chain([&speaks::ANY]) {
                if let Some(f) = map.get(name) {
                    self.feel(n, f);
                }
            }
        }
    }
    /// Forgets the values of an element that may hang on its attributes or its
    /// place.
    fn personal(&mut self, n: NodeId) {
        let s = styles(self.vm);
        if !s.personal {
            return;
        }
        let has = |k: &Kept| k.groups.iter().any(|g| g.1.marks() & OWN != 0);
        if s.kept.get(&n).is_some_and(has) {
            s.turn(n);
            self.undo(n);
        }
    }
    /// The insides of an element have changed, so every `:has()` further out
    /// may.
    fn climb(&mut self, runs: &[Rc<Index>], from: NodeId) {
        let beside = runs.iter().any(|r| r.speaks.has_beside);
        let mut at = Some(from);
        while let Some(n) = at {
            if !self.climbed.insert(n) {
                break;
            }
            self.questions_of(n, |a| a == About::Has);
            if beside {
                let most = self.patience;
                let dom = &self.page().dom;
                let before = std::iter::successors(dom.prev(n), |&x| dom.prev(x));
                let before: Vec<NodeId> = before.take(most).collect();
                if !self.bears(before.len()) {
                    return;
                }
                for b in before {
                    self.questions_of(b, |a| a == About::Has);
                }
            }
            at = self.page().dom.composed_parent(n);
        }
    }
    fn attribute(
        &mut self,
        runs: &[Rc<Index>],
        n: NodeId,
        name: &LocalName,
        (old, new): (Option<&Text>, Option<&Text>),
        wanted: &mut Wanted,
    ) {
        if super::containers::ask_attributes(self.page()) {
            self.undo(n);
        }
        self.personal(n);
        let mut quiet = false;
        match &**name {
            "class" => quiet = true,
            "style" => {
                self.suspect(n);
                quiet = true;
            }
            "dir" => {
                wanted.way = true;
                self.suspect(n);
            }
            "lang" => wanted.language = true,
            "headingoffset" | "headingreset" => wanted.level = true,
            "slot" => self.slotted(runs, n),
            "exportparts" => {
                // What its parts are called further out.
                quiet = true;
                let dom = &self.page().dom;
                let mut all = below(dom, n, &QuickSet::default());
                all.retain(|b| dom.has_attr(*b, &local_name!("part")));
                all.into_iter().for_each(|b| self.suspect(b));
            }
            x => {
                quiet = x.starts_with("data-") || x.starts_with("aria-");
                if !quiet {
                    // It may be one that says what a style says now.
                    self.suspect(n);
                }
                quiet |= NO_STATE.contains(&x);
                let of_cells = matches!(x, "cellpadding" | "border" | "rules");
                let dom = &self.page().dom;
                let is_mark =
                    matches!(x, "accent" | "accentunder") && crate::boxes::is_in_formula(dom, n);
                if is_mark {
                    self.by_place(n);
                } else if of_cells && dom.is_html(n, &local_name!("table")) {
                    let all: Vec<NodeId> = dom.descendants(n).collect();
                    all.into_iter().for_each(|c| self.suspect(c));
                }
            }
        }
        wanted.state |= !quiet;
        if self.page().dom.shadows {
            // Trees that show it in a slot speak of it as well.
            self.suspect(n);
        }
        if self.page().dom.is_html(n, &local_name!("base")) {
            // Addresses start elsewhere now.
            let s = styles(self.vm);
            s.kept.values_mut().for_each(|k| k.done.clear());
        }
        let mut felt = Vec::new();
        for r in runs {
            r.speaks.attribute(name, old, new, &mut felt);
        }
        let (mut has, mut counts) = (false, false);
        for f in felt {
            self.feel(n, f);
            wanted.out |= f.out;
            has |= f.has;
            counts |= f.counts;
        }
        if has {
            self.renamed = true;
            self.climb(runs, n);
        }
        if counts && self.patience > 0 {
            let dom = &self.page().dom;
            let up = dom.parent(n);
            let beside: Vec<NodeId> = up.map_or(Vec::new(), |p| dom.child_elements(p).collect());
            self.bears(beside.len());
            for b in beside {
                self.questions_of(b, |a| a == About::Place);
            }
        }
    }
    /// Suspects those whom a change to an element matters to.
    fn feel(&mut self, n: NodeId, f: &Felt) {
        if f.own {
            self.suspect(n);
        }
        let Some(far) = f.far() else { return };
        // A host and its slots can carry a change across trees. Keep the
        // full walk in that case, including assigned nodes.
        let shadows = self.page().dom.shadows;
        if !far.within.is_empty() {
            if far.deep || shadows {
                self.within(n, &far.within);
            } else {
                let mut at = self.page().dom.child_elements(n).next();
                while let Some(k) = at.filter(|_| self.bears(1)) {
                    if far.within.includes(&self.page().dom, k) {
                        self.suspect(k);
                    }
                    at = next_element(&self.page().dom, k);
                }
            }
        }
        if !far.after.is_empty() {
            let mut at = next_element(&self.page().dom, n);
            while let Some(s) = at.filter(|_| self.bears(1)) {
                if far.after.includes(&self.page().dom, s) {
                    self.suspect(s);
                }
                if far.inside || shadows {
                    self.within(s, &far.after);
                }
                if !(far.later || shadows) {
                    break;
                }
                at = next_element(&self.page().dom, s);
            }
        }
    }
    fn within(&mut self, n: NodeId, whom: &speaks::Whom) {
        if self.wide.contains(&n) || self.patience == 0 {
            return;
        }
        let all = below(&page(self.vm).dom, n, &self.wide);
        self.bears(all.len());
        if whom.is_any() {
            self.wide.insert(n);
            all.into_iter().for_each(|b| self.suspect(b));
            return;
        }
        for b in all {
            if whom.includes(&self.page().dom, b) {
                self.suspect(b);
            }
        }
    }

    // ---- Questions ----

    fn questions(&mut self) -> Rc<QuickMap<usize, Question>> {
        if let Some(q) = &styles(self.vm).questions {
            return q.clone();
        }
        let more = |p: &Piece| p.question().is_some();
        let mut all: QuickMap<usize, Question> = QuickMap::default();
        for r in self.runs() {
            for (q, (part, felt)) in &r.speaks.asked {
                let one = all.entry(*q).or_insert_with(|| Question {
                    part: part.clone(),
                    about: about(part),
                    states: match part {
                        Piece::Has(l) | Piece::HasSlotted(l) => l.uses(&more),
                        Piece::Nth(n) => n.of.as_ref().is_some_and(|l| l.uses(&more)),
                        _ => false,
                    },
                    out: false,
                    by_names: matches!(part, Piece::Has(l) if l.goes_by_names()),
                    runs: Vec::new(),
                });
                one.out |= felt.out;
                one.runs.push(r.clone());
            }
        }
        let all = Rc::new(all);
        styles(self.vm).questions = Some(all.clone());
        all
    }
    /// Notes the questions of some kinds that an element was asked.
    fn questions_of(&mut self, n: NodeId, wanted: impl Fn(About) -> bool) {
        let known = self.questions();
        let asks = styles(self.vm).asks.0.get_mut();
        let Some(of) = asks.get(&n) else { return };
        for c in &of.list {
            if known.get(&(c >> 1 & !1)).is_some_and(|q| wanted(q.about)) {
                self.ask.push((n, c >> 1));
            }
        }
    }
    fn gather_questions(&mut self, w: &Wanted) {
        if !(w.state || w.controls || w.language || w.way || w.level || w.out) {
            return;
        }
        let known = self.questions();
        // Sheets ask nearly every element whether it is pointed at or has the
        // focus. While nobody does anything else on the page, a change to the
        // tree turns none of these answers.
        let mut still = false;
        if w.state {
            let now = cascade::touched(self.vm);
            let s = styles(self.vm);
            still = s.answered.as_ref() == Some(&now);
            s.answered = Some(now);
        }
        let is_still = |p: &Piece| match p {
            Piece::State(s, _) => still && Touched::tells_of(*s),
            _ => false,
        };
        let is_of_controls = |p: &Piece| match p {
            Piece::State(s, _) => crate::select::is_of_controls(*s),
            _ => true,
        };
        // Which of them may have other answers now, and the state it is about
        // if not every element can be in that. A page has a dozen of these and
        // was asked some thousand, so most are passed over by one bit.
        let mut bits = 0;
        // Fixed questions such as :checked have small even numbers. A
        // slot holds None when closed, Some(None) to ask every element,
        // or Some(Some(state)) to ask only elements that can be in it.
        let mut fixed = [None; FIXED / 2];
        let mut open = QuickMap::default();
        let mut checkbox = w.checkbox;
        for (id, q) in known.iter() {
            let again = match q.about {
                About::State => {
                    w.state && !is_still(&q.part) || w.controls && is_of_controls(&q.part)
                }
                About::Language => w.language,
                About::Way => w.way,
                About::Level => w.level,
                About::Has | About::Place | About::Inside => false,
            };
            let always = q.states || q.out && (w.state || w.controls || w.out);
            if again || always {
                if checkbox.is_some() && always && !local_to_checkbox(&q.part) {
                    checkbox = None;
                }
                let state = match q.part {
                    Piece::State(s, _) if !always && q.about == About::State => Some(s),
                    _ => None,
                };
                bits |= bit(*id);
                if *id < FIXED {
                    fixed[*id / 2] = Some(state);
                } else {
                    open.insert(*id, state);
                }
            }
        }
        if bits == 0 {
            return;
        }
        let p = page(self.vm);
        let Some(asks) = p.part_ref::<Styles>().map(|s| &s.asks) else {
            return;
        };
        // The default sheet asks these of nearly every element. While
        // nothing is open, only a previous yes can have changed. Check
        // across all documents, including shadow hosts in fullscreen.
        use kobo_dom::select::State;
        let fullscreen = crate::whole::is_on(p);
        let popovers = crate::popover::can_match_open(p);
        let mut visit = |n: &NodeId, of: &Answers| {
            if bits & of.bits == 0 {
                return;
            }
            for c in &of.list {
                let id = *c >> 1 & !1;
                if bits & bit(id) == 0 {
                    continue;
                }
                let state = if id < FIXED {
                    fixed[id / 2]
                } else {
                    open.get(&id).copied()
                };
                let Some(state) = state else { continue };
                let again = match state {
                    Some(State::Fullscreen) => fullscreen || c & 1 != 0,
                    Some(State::PopoverOpen) => popovers || c & 1 != 0,
                    Some(s) => crate::select::can_be(&p.dom, *n, s),
                    None => true,
                };
                if again {
                    self.ask.push((*n, *c >> 1));
                }
            }
        };
        let all = asks.0.borrow();
        if let Some(n) = checkbox {
            // Only the box and its containing fieldsets and form can
            // change validity. A form owner can be outside this subtree.
            // A descendant :has() may also change on any ancestor.
            let owner = crate::forms::owner(p, n);
            let outside = owner.filter(|&f| !p.dom.contains(f, n));
            for x in std::iter::once(n).chain(p.dom.ancestors(n)).chain(outside) {
                if let Some(of) = all.get(&x) {
                    visit(&x, of);
                }
            }
        } else {
            for (n, of) in &*all {
                visit(n, of);
            }
        }
    }
    /// Asks again, and tells those whom an answer matters to that is another
    /// one now.
    fn ask_again(&mut self, wanted: &Wanted) {
        // Gathering visits each element once and reads its remembered
        // questions together. Only earlier work (including an interrupted
        // pass) can overlap that batch.
        let mixed = !self.ask.is_empty();
        self.gather_questions(wanted);
        let known = self.questions();
        let mut ask = std::mem::take(&mut self.ask);
        if mixed {
            ask.sort_unstable_by_key(|a| (a.0.raw(), a.1));
            ask.dedup();
        }
        let mut turned = Vec::new();
        let over = self.over.clone().filter(|_| !self.cut);
        let mut left = if self.cut { 0 } else { ask.len() };
        let touched = cascade::touched(self.vm);
        {
            let p = &*page(self.vm);
            let states = WithTouched(p, &touched);
            let Some(s) = p.part_ref::<Styles>() else {
                return;
            };
            let few = !self.renamed && self.dropped.len() < s.kept.len() / 2;
            // The elements come in no order, and those of a page and of its
            // frames take turns.
            let mut all: Vec<(NodeId, Matcher)> = Vec::new();
            let mut at = 0;
            for (i, &(n, q)) in ask.iter().enumerate().take(left) {
                if i > 0 && i % EVERY as usize == 0 && over.as_ref().is_some_and(|o| o()) {
                    left = i;
                    break;
                }
                let Some(what) = known.get(&(q & !1)) else {
                    continue;
                };
                let doc = p.dom.node(n).doc;
                if all.get(at).is_none_or(|m| m.0 != doc) {
                    at = all.iter().position(|m| m.0 == doc).unwrap_or(all.len());
                    if at == all.len() {
                        all.push((doc, Matcher::styles(&p.dom, &states, n)));
                    }
                }
                let m = &mut all[at].1;
                // The rules of its own tree may speak of the host.
                m.host = match p.dom.shadows {
                    true => p.dom.shadow(p.dom.root(n)).map(|s| s.host),
                    false => None,
                };
                // Scripts put things in all the time, and a page that asks its
                // root for something is not to be gone through each time.
                let previous = s.asks.known(n, q);
                let new = match (&what.part, previous) {
                    (Piece::Has(l), Some(old)) if few && q & 1 == 0 && what.by_names => {
                        Some((l, old))
                    }
                    _ => None,
                };
                let now = match new {
                    Some((_, true)) if !self.left => true,
                    Some((l, false)) => m.has_among(l, n, self.dropped.iter().copied()),
                    _ => m.ask(&what.part, n, q & 1 == 1),
                };
                if previous == Some(!now) {
                    if let Some(of) = s.asks.0.borrow_mut().get_mut(&n) {
                        let mut same = of.list.iter_mut().filter(|c| **c >> 1 == q);
                        same.by_ref().for_each(|c| *c ^= 1);
                    }
                    turned.push((n, q & !1));
                }
            }
        }
        self.cut |= left < ask.len();
        self.ask = ask.split_off(left);
        for (n, q) in turned {
            for r in &known[&q].runs {
                self.feel(n, &r.speaks.asked[&q].1);
            }
        }
    }
    /// Looks for the rules of those that may have others.
    fn look_again(&mut self, states: bool) {
        if states {
            // What lies over the page is placed otherwise.
            let top = crate::popover::top_layer(self.page());
            let old = std::mem::replace(&mut styles(self.vm).top, top.clone());
            let left = old.iter().filter(|n| !top.contains(n));
            let come = top.iter().filter(|n| !old.contains(n));
            left.chain(come).for_each(|n| self.undo(*n));
        }
        let mut moved = std::mem::take(&mut self.moved);
        if styles(self.vm).glance.is_some() {
            moved.drain(..).for_each(|n| self.suspect(n));
        }
        let mut all = std::mem::take(&mut self.suspects);
        if let Some(g) = &mut styles(self.vm).glance {
            g.sift(&mut all);
        }
        let mut all = all.into_iter();
        while !self.cut {
            let Some(n) = all.next() else {
                // What is in a control that is drawn otherwise now comes to
                // be asked again only by that.
                if self.suspects.is_empty() {
                    break;
                }
                all = std::mem::take(&mut self.suspects).into_iter();
                continue;
            };
            self.renew(n);
            self.is_over();
        }
        let mut moved = moved.into_iter();
        while !self.cut {
            let Some(n) = moved.next() else { break };
            if self.suspected.insert(n) {
                match styles(self.vm).asking.get(&n) {
                    // Its rules may hold no longer, as some of them ask a
                    // container.
                    Some(None) => self.renew(n),
                    _ => self.move_again(n),
                }
                self.is_over();
            }
        }
        if self.cut {
            let mut left: Vec<NodeId> = all.chain(moved).collect();
            left.append(&mut self.suspects);
            return self.owe(left);
        }
        self.undone.extend(self.undone_before.drain());
        let other = self.all_undone || !self.undone.is_empty() || !self.late.is_empty();
        let s = styles(self.vm);
        let early = std::mem::take(&mut s.asked_early);
        if other && (early || !s.asking.is_empty()) {
            self.ask_containers();
        }
    }
    /// Looks for the rules of one element.
    fn renew(&mut self, n: NodeId) {
        let Some(old) = styles(self.vm).kept.get(&n).map(|k| k.groups.clone()) else {
            return;
        };
        let new = gather(self.vm, n);
        self.renewed(n, old, new);
    }
    /// The same where only the custom properties are other ones, and no rule
    /// asks a container. All that hangs on them is what its animations come to,
    /// and these are in place of the last ones among its rules.
    fn move_again(&mut self, n: NodeId) {
        let Some(old) = styles(self.vm).kept.get(&n).map(|k| k.groups.clone()) else {
            return;
        };
        let mut found = Found::default();
        for (which, g) in old.iter() {
            let own = g.hits.iter().filter(|h| !h.moved);
            found.all.extend(own.map(|h| (*which, h.clone())));
        }
        let new = settled(self.vm, n, found);
        self.renewed(n, old, new);
    }
    fn renewed(&mut self, n: NodeId, old: Groups, new: Groups) {
        let mut both = old.iter().zip(new.iter());
        let same = both.all(|(a, b)| a.0 == b.0 && Rc::ptr_eq(&a.1, &b.1));
        if !(same && old.len() == new.len()) {
            self.put(n, &old, new, false);
        } else if let Some(k) = styles(self.vm).kept.get_mut(&n) {
            // What was asked for while some of its rules were missing is not
            // to be kept.
            if !Rc::ptr_eq(&k.groups, &old) {
                k.done.clear();
            }
            k.groups = old;
        }
    }
    /// Rules may ask a container for its font or its custom properties, and
    /// some elements have other ones now.
    fn ask_containers(&mut self) {
        // While rules were looked for, somebody may have asked for values of an
        // element whose own turn came later.
        let mut tops = std::mem::take(&mut self.undone);
        tops.extend(std::mem::take(&mut self.late));
        for n in tops {
            self.undo(n);
        }
        if self.all_undone {
            let s = styles(self.vm);
            s.kept.values_mut().for_each(|k| k.done.clear());
        }
        // A local edit often invalidates only a handful of the elements
        // asking about a container. Start with the smaller set. The order is
        // fixed below by depth and node number.
        let s = styles(self.vm);
        let asked = |n: &NodeId| s.glance.as_ref().is_none_or(|g| g.is_asked(*n));
        let all: Vec<_> = if !self.all_undone && self.undone.len() < s.asking.len() {
            self.undone
                .iter()
                .copied()
                .filter(|n| s.asking.contains_key(n) && asked(n))
                .collect()
        } else {
            s.asking
                .keys()
                .copied()
                .filter(|n| (self.all_undone || self.undone.contains(n)) && asked(n))
                .collect()
        };
        let mut some = Vec::with_capacity(all.len());
        let mut depths: QuickMap<NodeId, usize> = QuickMap::default();
        let mut line = Vec::new();
        for n in all {
            line.clear();
            let mut at = Some((n, 0));
            while let Some(k) = at.filter(|k| !depths.contains_key(&k.0)) {
                line.push(k.0);
                at = cascade::above(self.vm, k);
            }
            let mut depth = at.map_or(0, |k| depths[&k.0]);
            for &x in line.iter().rev() {
                depth += 1;
                depths.insert(x, depth);
            }
            some.push((depths[&n], n));
        }
        // From the outside in, so that whoever is asked is done.
        some.sort_unstable_by_key(|s| (s.0, s.1.raw()));
        let mut some = some.into_iter().map(|s| s.1);
        while !self.cut {
            let Some(n) = some.next() else { return };
            // Any change to an outer element comes by here, and few of them
            // turn a custom property.
            let asked = styles(self.vm).asking.get(&n).cloned().flatten();
            let is_kept = styles(self.vm).kept.contains_key(&n);
            match asked.filter(|_| is_kept) {
                None => self.renew(n),
                Some(m) => {
                    if marks_for(self.vm, n, m.names.as_ref()) != m.marks {
                        self.move_again(n);
                    }
                }
            }
            self.is_over();
        }
        // What the others turn is all in them, and they come after what they
        // are in.
        self.late = some.collect();
        (self.all_undone, self.undone) = (false, QuickSet::default());
        self.owe(Vec::new());
    }
}
fn next_element(dom: &Dom, n: NodeId) -> Option<NodeId> {
    std::iter::successors(dom.next(n), |&x| dom.next(x)).find(|&x| dom.is_element(x))
}
/// The elements within one, in shadow trees and slots too, without those that
/// `known` holds and what is in them.
fn below(dom: &Dom, top: NodeId, known: &QuickSet<NodeId>) -> Vec<NodeId> {
    // Start with the children so a leaf, including an element containing
    // just text, needs no traversal stack when its style changes.
    let children = |n: NodeId, work: &mut Vec<NodeId>| {
        work.extend(dom.child_elements(n));
        if dom.shadows {
            if let Some(s) = dom.element(n).and_then(|e| e.shadow) {
                work.extend(dom.child_elements(s));
            }
            if dom.is_html(n, &local_name!("slot")) {
                let given = dom.assigned_nodes(n);
                work.extend(given.into_iter().filter(|&g| dom.is_element(g)));
            }
        }
    };
    let mut out = Vec::new();
    let mut work = Vec::new();
    children(top, &mut work);
    while let Some(n) = work.pop() {
        if !known.contains(&n) {
            out.push(n);
            children(n, &mut work);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    const SHEET: &str = "
        .a{color:rgb(1,0,0)} .b .c{width:31px} .a>.b{height:12px} .c+p{margin-left:3px}
        .b~i{color:rgb(2,0,0)} #x .c{padding-top:4px} p:first-child{padding-left:5px}
        p:nth-child(2n){margin-top:6px} i:last-of-type{padding-right:7px}
        div:empty{height:8px} div:has(.b){border-top:1px solid} div:has(> i + p){width:201px}
        [title]{text-indent:9px} [title=t] i{color:rgb(3,0,0)} :not(.a) > p{padding-bottom:2px}
        .d{--v:11px;font-size:20px} p{width:calc(100px + var(--v,0px))} .d .d{--v:13px}
        .b::before{content:'x';display:block;height:3px} .a.d::before{height:5px}
        div:lang(fr) p{margin-right:4px} :dir(rtl)>i{padding-left:9px}
        input:checked+p{height:17px} input:disabled~div{margin-left:8px}
        :is(.a,.b) :where(i,p).c{line-height:30px} div:nth-last-child(2 of .a){margin-top:9px}
        .k{container-type:inline-size;width:150px} .k.a{width:90px}
        p:has(:is(.a .c)){text-indent:3px} i:has(:not(.b p)){text-indent:4px} .c:has(:is(.a ~ .b i)){text-indent:5px}
        p:nth-child(2 of .k .b){text-indent:6px} div:has(:nth-child(2 of .a)){text-indent:7px}
        input:nth-child(1 of :checked){margin-bottom:3px} div:has(:checked)~p{margin-bottom:4px}
        :nth-last-child(1 of :empty){margin-bottom:5px} :nth-child(1 of :has(.d)){margin-bottom:6px}
        bdi:nth-child(odd of :dir(rtl)){margin-bottom:7px} div:has(slot,.d)+div{text-indent:8px}
        .a+bdi{margin-left:5px} input+.k{line-height:31px}
        div:has(.k > :not(.a) .c){letter-spacing:3px} i:has([title]){letter-spacing:6px}
        @container (width < 100px){p{letter-spacing:1px}}
        @container style(--v: 11px){i{letter-spacing:2px}}
        @media (min-width:1px){.c{margin-bottom:1px}}
        @keyframes slide{from{padding-top:2px}to{padding-bottom:var(--v,8px);--w:3px;font-size:14px}}
        @keyframes tint{to{color:rgb(11,0,0)!important;letter-spacing:4px}100%{letter-spacing:5px}}
        .d.a,.k+.c{animation:slide 9000000s forwards} .b.a{animation:9000000s tint var(--f,both),9000000s 2 slide alternate}
        .a .b::before{animation:slide 9000000s both} .c>*{border-top:var(--w,0px) solid}
        .a:focus-within{margin-right:1px} input:focus+*{margin-right:2px} :focus-visible~.b{margin-right:3px}
        div:has(:focus) .c{padding-right:4px} .k:focus{height:21px} div:active,label:hover{color:red}
        @layer one{.c{color:rgb(4,0,0)}} @layer two{.b{color:rgb(5,0,0)}}";
    /// The same for where scopes begin and end.
    const SCOPES: &str = "
        @scope (.a) to (.k){.c{border-top:3px solid} :scope{margin-top:10px} p:first-child{margin-right:9px}
            :scope>.b{text-indent:11px} i:not(:scope .d){letter-spacing:7px}}
        @scope (.d+*){i{padding-top:13px} .c{color:rgb(12,0,0)}} @scope (.b){@scope (.c){*{line-height:33px}}}
        @scope (div:has(.c)) to (:empty+i,.b:focus-within){p{height:23px} .a::before{height:9px}}
        @scope (p:nth-child(2 of .b)) to (.d){*{margin-left:12px}} @scope (#x) to ([title]>*){.k{margin-bottom:8px}}
        @scope to (.a .a){.d{padding-right:9px}} @scope (.c,:not(.b)){p+p{margin-bottom:9px}}";
    /// One of many changes, by a number that came by chance.
    const CHANGE: &str = "
        var seed = 1;
        function pick(n){ seed = (seed * 48271) % 2147483647; return seed % n }
        function one(){
            if (root.querySelectorAll('*').length < 6) root.append(make(), host, make(), make());
            var l = root.querySelectorAll('*'); return l[pick(l.length)] }
        var names = ['a','b','c','d','k'], tags = ['p','i','div','input','bdi'];
        function make(){
            var e = document.createElement(tags[pick(5)]);
            e.className = names[pick(5)] + ' ' + names[pick(5)];
            if (e.localName == 'input') e.type = 'checkbox';
            else if (pick(2)) e.textContent = 'some text';
            return e }
        var sheets = [];
        function change(){
            var e = one(), o = one();
            switch (pick(28)) {
            case 0: case 1: case 2: e.classList.toggle(names[pick(5)]); return 'class';
            case 3: case 4: e.append(make()); return 'append';
            case 5: e.before(make()); return 'before';
            case 6: if (root.querySelectorAll('*').length > 12) e.remove(); return 'remove';
            case 7: if (!e.contains(o)) o.append(e); return 'move';
            case 8: if (!e.contains(o)) o.before(e); return 'move before';
            case 9: e.toggleAttribute('title'); return 'title';
            case 10: e.setAttribute('title', 't'); return 'title t';
            case 11: e.id = pick(2) ? 'x' : 'y'; return 'id';
            case 12: e.textContent = pick(2) ? '' : 'other'; return 'text';
            case 13: e.lang = pick(2) ? 'fr' : 'en'; return 'lang';
            case 14: e.dir = ['rtl','auto','ltr'][pick(3)]; return 'dir';
            case 15: var i = root.querySelector('input'); if (i) i.checked = !i.checked; return 'tick';
            case 16: var i = root.querySelector('input'); if (i) i.disabled = !i.disabled; return 'disabled';
            case 17: e.style.cssText = ['', 'width:55px', '--v:11px', 'font-size:9px'][pick(4)]; return 'style';
            case 18:
                if (sheets.length > 3) { sheets.shift().remove(); return 'sheet gone' }
                var s = document.createElement('style');
                s.textContent = ['@keyframes slide{100%{margin-left:6px}}', '.a{padding-top:1px}', '@layer two{.c{color:rgb(6,0,0)}}',
                    'p+p{margin-top:2px}', '@layer one{i{width:9px}} .b{color:rgb(7,0,0)}',
                    '@property --v{syntax:\"<length>\";inherits:false;initial-value:2px}'][pick(6)];
                sheets.push(s); (pick(2) ? document.head : document.body).append(s); return 'sheet';
            case 19:
                var r = first.sheet;
                if (pick(2)) r.cssRules[pick(3)].style.color = 'rgb(8,' + pick(9) + ',0)';
                else if (pick(2)) r.insertRule('.d{margin-left:' + pick(5) + 'px}', r.cssRules.length);
                else if (r.cssRules.length > 3) r.deleteRule(r.cssRules.length - 1);
                return 'rules';
            case 20: var i = host.children[pick(host.children.length)];
                if (i) i.slot = pick(2) ? 's' : ''; return 'slot';
            case 21: e.textContent = pick(2) ? '\\u05d0\\u05d1' : 'ab'; return 'letters';
            case 22: var t = e.firstChild;
                if (t && t.nodeType == 3) t.data = pick(2) ? '\\u05d2 x' : 'x';
                return 'data';
            case 23: f.style.width = ['90px', '50%', '20em'][pick(3)]; return 'frame';
            case 24: inner[pick(inner.length)].classList.toggle(names[pick(2)]); return 'in the frame';
            case 27: if (pick(4) == 0) { document.activeElement.blur(); return 'blur' }
                if (e.localName != 'input') e.tabIndex = 0; e.focus(); return 'focus';
            case 26: e.style.cssText = ['animation:slide 9000000s both', '--f:none', 'padding-bottom:1px!important'][pick(3)];
                return 'animation';
            case 25: root.style.width = ['', '300px'][pick(2)]; return 'width' } }
        var host = document.createElement('div');
        host.className = 'b';
        host.innerHTML = '<p slot=s class=c>slotted</p><i>other</i>';
        host.attachShadow({mode: 'open'}).innerHTML = '<style>:host(.a) .in{color:rgb(0,0,1)}' +
            '::slotted(.b){color:rgb(0,0,2)} .in:has(:is(:host(.c) slot)){text-indent:1px}' +
            ':host-context(.d) .in{padding-left:2px} .in{font-size:12px}' +
            '</style><slot name=s></slot><div class=in><slot></slot></div>';
        root.append(host);
        var f = document.createElement('iframe');
        document.body.append(f);
        f.contentDocument.body.innerHTML = '<style>@media (width < 200px){.a{color:rgb(9,0,0)}}' +
            '.b{width:10vw} p{padding-left:1vh}</style><p class=a>in<i class=b>side</i></p>';
        var inner = f.contentDocument.querySelectorAll('p,i');
        function all(){
            var out = [], list = [...root.querySelectorAll('*'), host.shadowRoot.querySelector('.in'), ...inner];
            for (var e of list) {
                var s = getComputedStyle(e), b = getComputedStyle(e, '::before');
                out.push(e.localName + '.' + e.className + ' ' + [s.color, s.width, s.height, s.margin,
                    s.padding, s.fontSize, s.lineHeight, s.letterSpacing, s.textIndent, s.direction,
                    s.borderTopWidth, s.getPropertyValue('--v'), b.content, b.height,
                    e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight].join(' ')) }
            return out.join('\\n') }";

    fn page_of(code: &str) -> LivePage {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read("<!DOCTYPE html><body>");
        p.end();
        p.eval(code).expect("it runs");
        p
    }
    /// How many trees have rules, and how many indexes there are for them.
    fn indexes(p: &mut LivePage) -> (usize, usize) {
        let s = super::styles(&mut p.vm);
        let mut all: Vec<_> = { s.trees.values() }
            .flat_map(|t| &t.runs)
            .map(Rc::as_ptr)
            .collect();
        let trees = s.trees.values().filter(|t| !t.runs.is_empty()).count();
        all.sort_unstable();
        all.dedup();
        (trees, all.len())
    }
    const COMPONENTS: &str = "
        var one = new CSSStyleSheet(), two = new CSSStyleSheet();
        one.replaceSync('b{color:rgb(1,0,0)} @layer x{b{width:1px;display:block}}');
        two.replaceSync('b{color:rgb(2,0,0)}');
        var all = [], see = () => all.map(r => getComputedStyle(r.querySelector('b')).color
            .match(/\\d+/)[0]).join();
        for (var i = 0; i < 40; i++) {
            var host = document.body.appendChild(document.createElement('div'));
            var root = host.attachShadow({mode: 'open'});
            root.innerHTML = '<b>x</b>';
            root.adoptedStyleSheets = [one];
            all.push(root) }";

    #[test]
    fn repeated_style_elements_share_matching_but_not_cssom() {
        let mut p = page_of(
            r#"document.head.innerHTML = '<style>b{padding-left:3px}</style>'.repeat(40);
               document.body.innerHTML = '<b>x</b>';
               var first = document.styleSheets[0], last = document.styleSheets[39];
               var see = () => getComputedStyle(document.querySelector('b')).paddingLeft;"#,
        );
        assert_eq!(p.eval("see()").as_deref(), Ok("3px"));
        let entries: usize = super::styles(&mut p.vm)
            .trees
            .values()
            .flat_map(|t| &t.runs)
            .map(|ix| ix.entries.len())
            .sum();
        assert_eq!(entries, 1);
        assert_eq!(
            p.eval("first.cssRules[0] === last.cssRules[0]").as_deref(),
            Ok("false")
        );
        assert_eq!(
            p.eval("first.cssRules[0].style.paddingLeft='7px'; see()")
                .as_deref(),
            Ok("3px")
        );
        assert_eq!(
            p.eval("last.cssRules[0].style.paddingLeft='9px'; see()")
                .as_deref(),
            Ok("9px")
        );
        assert_eq!(p.eval("last.disabled = true; see()").as_deref(), Ok("3px"));
        assert_eq!(p.eval("while(document.head.children.length>1) document.head.lastElementChild.remove(); see()").as_deref(), Ok("7px"));
    }

    #[test]
    fn media_and_layer_rules_stay_distinct() {
        let mut p = page_of(
            r#"document.head.innerHTML = '<style>b{padding-left:3px}</style>' +
               '<style media="print">b{padding-left:3px}</style>' +
               '<style>@layer {b{margin-left:4px}}</style>'.repeat(2);
               document.body.innerHTML = '<b>x</b>';"#,
        );
        assert_eq!(
            p.eval("getComputedStyle(document.querySelector('b')).paddingLeft")
                .as_deref(),
            Ok("3px")
        );
        let entries: usize = super::styles(&mut p.vm)
            .trees
            .values()
            .flat_map(|t| &t.runs)
            .map(|ix| ix.entries.len())
            .sum();
        assert_eq!(entries, 3);
    }

    #[test]
    fn components_under_the_same_sheets_have_one_index() {
        let mut p = page_of(COMPONENTS);
        let ones = vec!["1"; 40].join(",");
        assert_eq!(p.eval("see()").as_deref(), Ok(&*ones));
        assert_eq!(indexes(&mut p), (40, 1));
        let alone = {
            let mut p = page_of(&COMPONENTS.replace("i < 40", "i < 1"));
            p.eval("see()").expect("it is asked");
            crate::page::Part::weigh(super::styles(&mut p.vm))
        };
        let all = crate::page::Part::weigh(super::styles(&mut p.vm));
        assert!(alone > 0 && all == alone, "{all} for all, {alone} for one");
        // Another sheet for all of them is again one for all.
        p.eval("for (var r of all) r.adoptedStyleSheets = [one, two]")
            .expect("they take it");
        let twos = vec!["2"; 40].join(",");
        assert_eq!(p.eval("see()").as_deref(), Ok(&*twos));
        let (trees, runs) = indexes(&mut p);
        assert!(trees == 40 && runs <= 2, "{runs} indexes");
    }

    #[test]
    fn a_change_in_one_component_is_not_felt_in_those_that_shared_its_index() {
        let mut p = page_of(COMPONENTS);
        p.eval("see()").expect("it is asked");
        let expect = |p: &mut LivePage, code: &str, with: &dyn Fn(usize) -> &'static str| {
            let all: Vec<&str> = (0..40).map(with).collect();
            let code = format!("{code}; see()");
            assert_eq!(p.eval(&code).as_deref(), Ok(&*all.join(",")), "{code}");
        };
        // One takes a sheet more, which counts more than what was there.
        expect(&mut p, "all[3].adoptedStyleSheets = [one, two]", &|i| {
            ["1", "2"][usize::from(i == 3)]
        });
        // One has it the other way round, and with a layer of its own.
        expect(
            &mut p,
            "var s = document.createElement('style');
             s.textContent = '@layer y, x; @layer y{b{color:rgb(9,0,0)!important}}';
             all[5].append(s)",
            &|i| match i {
                3 => "2",
                5 => "9",
                _ => "1",
            },
        );
        // Its sheet has other rules now, for all that are under it.
        expect(
            &mut p,
            "one.replaceSync('b{color:rgb(4,0,0)}')",
            &|i| match i {
                3 => "2",
                5 => "9",
                _ => "4",
            },
        );
        // The first one, whose index the others took, goes away.
        expect(
            &mut p,
            "all[0].adoptedStyleSheets = [two]; all[1].adoptedStyleSheets = []",
            &|i| match i {
                0 | 3 => "2",
                1 => "0",
                5 => "9",
                _ => "4",
            },
        );
    }

    #[test]
    fn restyling_rows_compares_element_and_pseudo_layout_separately() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  .row { width:80px; color:blue; font:10px/10px sans-serif }
                  .row::before { content:''; display:block; height:3px }
                  .wide .row { width:120px; color:red }
                  .ink .row::before { color:green }
                  .more .row::after { content:''; display:block; height:7px }
                </style>
                <main><div class=row>text</div><div class=row><span>text</span></div></main>`;
                const root = document.querySelector('main');
                function see(classes) {
                    root.className = classes;
                    return [...root.children].map(row => [
                        row.offsetWidth, row.offsetHeight,
                        getComputedStyle(row.firstElementChild || row).color,
                        getComputedStyle(row, '::before').color
                    ].join('/')).join('|');
                }"#,
        );
        // Both rows contain one 10px line, with or without a child element.
        for (classes, expected) in [
            ("", "80/13/rgb(0, 0, 255)/rgb(0, 0, 255)"),
            ("ink", "80/13/rgb(0, 0, 255)/rgb(0, 128, 0)"),
            ("ink more", "80/20/rgb(0, 0, 255)/rgb(0, 128, 0)"),
            ("wide more", "120/20/rgb(255, 0, 0)/rgb(255, 0, 0)"),
            ("wide", "120/13/rgb(255, 0, 0)/rgb(255, 0, 0)"),
            ("", "80/13/rgb(0, 0, 255)/rgb(0, 0, 255)"),
        ] {
            let script = format!("see('{classes}')");
            assert_eq!(
                p.eval(&script).unwrap(),
                format!("{expected}|{expected}"),
                "{classes}"
            );
        }
    }

    #[test]
    fn indexed_classes_still_match_the_whole_selector() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  .hit { margin-left: 1px }
                  .HIT { margin-left: 2px }
                  .parent > .hit:first-child { padding-left: 3px }
                  .parent .hit.other { padding-left: 4px }
                  .hit::before { content: 'a'; margin-top: 5px }
                </style>
                <div class="parent"><b class="x hit hit"></b></div>`;
                var b = document.querySelector('b');
                function see() {
                    var s = getComputedStyle(b);
                    return [s.marginLeft, s.paddingLeft, getComputedStyle(b, '::before').marginTop].join();
                }"#,
        );
        assert_eq!(p.eval("see()").as_deref(), Ok("1px,3px,5px"));
        assert_eq!(
            p.eval("b.className = 'HIT'; see()").as_deref(),
            Ok("2px,0px,0px")
        );
        assert_eq!(
            p.eval("b.className = 'α hit other'; see()").as_deref(),
            Ok("1px,4px,5px")
        );
    }

    #[test]
    fn long_class_lists_keep_late_matches_when_marks_are_full() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>.on .last[data-late] { padding-top: 7px }
                       .on #end > .last { padding-right: 9px }</style>
                <div><p id=end><i data-late></i></p></div>`;
                const el = document.querySelector('i'), box = document.querySelector('div');
                const many = Array.from({length: 1024}, (_,i) => 'c'+i).join(' ');
                el.className = many + ' last';
                function see() {
                    const s = getComputedStyle(el);
                    return [s.paddingTop, s.paddingRight].join();
                }"#,
        );
        assert_eq!(p.eval("see()").as_deref(), Ok("0px,0px"));
        assert_eq!(
            p.eval("box.className = 'on'; see()").as_deref(),
            Ok("7px,9px")
        );
        assert_eq!(
            p.eval("el.className = many + ' α'; see()").as_deref(),
            Ok("0px,0px")
        );
        assert_eq!(
            p.eval("el.className += ' last'; see()").as_deref(),
            Ok("7px,9px")
        );
        assert_eq!(
            p.eval("box.className = ''; see()").as_deref(),
            Ok("0px,0px")
        );
    }

    #[test]
    fn moving_a_connected_sheet_changes_which_rule_wins() {
        let mut p = page_of(
            r#"const a = document.createElement('style'), b = document.createElement('style');
               a.textContent = 'i { padding-left: 17px }';
               b.textContent = 'i { padding-left: 42px }';
               document.head.append(a, b);
               const item = document.createElement('i');
               document.body.append(item);
               function padding() { return getComputedStyle(item).paddingLeft; }"#,
        );
        assert_eq!(p.eval("padding()").as_deref(), Ok("42px"));
        assert_eq!(
            p.eval("document.head.append(a); padding()").as_deref(),
            Ok("17px")
        );
        assert_eq!(
            p.eval("document.head.append(b); padding()").as_deref(),
            Ok("42px")
        );
    }

    #[test]
    fn repeated_rule_lists_keep_sheet_order() {
        let mut p = page_of(
            r#"var a = document.createElement('style'), b = document.createElement('style');
               var names = [];
               for (var i = 0; i < 32; i++) {
                   a.textContent += '.c' + i + ' { padding-left: ' + i + 'px }';
                   names.unshift('c' + i);
               }
               b.textContent = '.c7 { padding-left: 51px }';
               document.head.append(a, b);
               function see() {
                   var e = document.createElement('div');
                   e.className = names.join(' ') + ' c7';
                   document.body.append(e);
                   return getComputedStyle(e).paddingLeft;
               }"#,
        );
        assert_eq!(p.eval("see() + ',' + see()").as_deref(), Ok("51px,51px"));
        assert_eq!(p.eval("b.remove(); see()").as_deref(), Ok("31px"));
        assert_eq!(p.eval("names.shift(); see()").as_deref(), Ok("30px"));
        assert_eq!(
            p.eval("document.head.append(b); see()").as_deref(),
            Ok("51px")
        );
    }

    #[test]
    fn long_rule_lists_share_pseudo_elements_and_follow_sheet_edits() {
        let mut p = page_of(
            r#"var a = document.createElement('style');
               a.textContent = '.item::before { content: "a"; padding-left: 10px }';
               for (var i = 1; i <= 180; i++)
                   a.textContent += '.item { margin-left: ' + i + 'px }';
               document.head.append(a);
               document.body.innerHTML = '<b class=item></b><b class=item></b>';
               function see() {
                   return [...document.querySelectorAll('b')].map(b =>
                       getComputedStyle(b).marginLeft + '/' +
                       getComputedStyle(b, '::before').paddingLeft).join();
               }"#,
        );
        assert_eq!(p.eval("see()").as_deref(), Ok("180px/10px,180px/10px"));
        // Both siblings must be using the same *ordered list*, not just
        // individual interned groups within it.
        let s = super::styles(&mut p.vm);
        let recent = s.shared.recent[super::SHORT_SLOTS + super::REGULAR_SLOTS..]
            .iter()
            .flatten()
            .find(|r| r.rules.len() >= 180)
            .expect("long list retained");
        let cached = recent.groups.upgrade().expect("siblings still live");
        let sharing = s.kept.values().filter(|k| Rc::ptr_eq(&k.groups, &cached));
        assert_eq!(sharing.count(), 2);
        assert_eq!(
            p.eval("a.sheet.deleteRule(180); a.sheet.cssRules[0].style.paddingLeft = '3px'; see()")
                .as_deref(),
            Ok("179px/3px,179px/3px")
        );
        assert_eq!(
            p.eval("document.querySelector('b').style.marginLeft = '8px'; see()")
                .as_deref(),
            Ok("8px/3px,179px/3px")
        );
    }

    #[test]
    fn computed_style_reads_on_distinct_nodes_do_not_exhaust_the_stack() {
        // In an optimized build a missed field lookup must still return
        // through a jump. A call per element used to exhaust the JS stack.
        let mut p = page_of("document.body.innerHTML = '<b></b>'.repeat(5000)");
        let read = "let total = 0;
            for (const el of document.querySelectorAll('b'))
                if (getComputedStyle(el).order === '0') total++;
            total";
        assert_eq!(p.eval(read).as_deref(), Ok("5000"));
    }

    #[test]
    fn closing_the_last_popover_changes_the_rules_that_matched_it() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
              <style>div:popover-open + b {order: 3}</style>
              <div popover id=a></div><b id=b></b><div popover id=c></div><b id=d></b>`;
            function see() { return getComputedStyle(b).order + getComputedStyle(d).order; }"#,
        );
        for (script, want) in [
            ("see()", "00"),
            ("a.showPopover(); see()", "30"),
            ("c.showPopover(); see()", "03"),
            ("c.hidePopover(); see()", "00"),
            ("document.body.append('text'); a.showPopover(); see()", "30"),
            ("a.hidePopover(); see()", "00"),
            ("a.popover='manual'; see()", "00"),
            ("a.showPopover(); see()", "30"),
            ("a.hidePopover(); see()", "00"),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn a_checkbox_updates_its_ancestors_siblings_and_external_form() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
             <style>
              section:has(input:checked) {order:1}
              input:checked + b {order:2}
              fieldset:invalid {order:3}
              form:invalid {order:4}
             </style>
             <form id=f></form><fieldset><section>
              <input id=a type=checkbox form=f required><b></b>
              <input id=c type=checkbox><b></b>
             </section></fieldset>`;
             function see() {
               return Array.from(document.querySelectorAll('form,fieldset,section,b'),
                  e=>getComputedStyle(e).order).join('');
             }"#,
        );
        for (script, want) in [
            ("see()", "43000"),
            ("a.checked=true; see()", "00120"),
            ("c.checked=true; see()", "00122"),
            ("a.checked=false; see()", "43102"),
            ("a.checked=true; c.checked=false; see()", "00120"),
            ("a.checked=false; see()", "43000"),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn a_checkbox_can_change_a_previous_sibling_and_filtered_counts() {
        let mut p = page_of(
            r#"document.body.innerHTML = `<style>
              b:has(+ input:checked) {order:1}
              input:nth-child(2 of :checked) {order:2}
             </style><b></b><input id=a type=checkbox><input id=c type=checkbox checked>`;
             const read = () => getComputedStyle(document.querySelector('b')).order
                  + getComputedStyle(c).order;"#,
        );
        assert_eq!(p.eval("read()").as_deref(), Ok("00"));
        assert_eq!(p.eval("a.checked=true; read()").as_deref(), Ok("12"));
        assert_eq!(p.eval("a.checked=false; read()").as_deref(), Ok("00"));
    }

    #[test]
    fn ancestor_attributes_follow_edits_and_moves() {
        let mut p = page_of(
            r#"document.body.innerHTML = `<style>
              [DATA-side=left] .tag {order:1}
              [data-side=right] > .tag {order:2}
             </style><div id=a><i class=tag></i></div><div id=b data-side=right></div>`;
             const item = document.querySelector('i'), read = () => getComputedStyle(item).order;"#,
        );
        for (script, want) in [
            ("read()", "0"),
            ("a.setAttribute('data-side','left'); read()", "1"),
            ("b.append(item); read()", "2"),
            ("b.removeAttribute('data-side'); read()", "0"),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn short_rule_lists_share_the_sorted_result_until_they_diverge() {
        let mut p = page_of(
            r#"document.body.innerHTML = `<style>
             .x {order:1} .y {order:2} .z {order:3} .z::before {content:"test"}
             </style><i id=a class="z y x"></i><i id=b class="z y x"></i>`;"#,
        );
        let page = super::page(&mut p.vm);
        let id = |s: &str| {
            page.dom
                .by_id(page.main_doc(), &super::Text::from(s))
                .unwrap()
        };
        let (a, b) = (id("a"), id("b"));
        super::fresh(&mut p.vm);
        let one = super::groups(&mut p.vm, a);
        let two = super::groups(&mut p.vm, b);
        assert!(Rc::ptr_eq(&one, &two));
        assert_eq!(
            p.eval("a.className='y x'; getComputedStyle(a).order+getComputedStyle(b).order")
                .as_deref(),
            Ok("23")
        );
    }

    #[test]
    fn direct_combinators_stop_at_the_children_and_the_next_element() {
        let mut p = page_of(
            r#"const repeated = '<span><b></b></span>'.repeat(256);
               document.body.innerHTML = '<div id=x><span>' + repeated +
                   '</span>text<span></span></div><!--gap-->text' + repeated;"#,
        );
        let page = super::page(&mut p.vm);
        let n = page
            .dom
            .by_id(page.main_doc(), &super::Text::from("x"))
            .unwrap();
        let selectors = ".near > span, .near + span, .later ~ span, .inside + span b";
        let list = kobo_dom::select::parse(selectors, &Default::default()).unwrap();
        let mut rules = super::speaks::Speaks::default();
        for s in &list.all {
            rules.add(s);
        }
        let mut visits = |name: &str| {
            let mut c = super::Catch::new(&mut p.vm);
            let before = c.patience;
            c.feel(n, &rules.classes[&super::Text::from(name).loose_key()]);
            before - c.patience
        };
        assert_eq!(visits("near"), 3);
        assert_eq!(visits("later"), 256);
        assert_eq!(visits("inside"), 2);
    }

    #[test]
    fn direct_and_longer_paths_from_the_same_class_stay_current() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  .on > span { order:1 }
                  .on em { order:2 }
                  .on + section { order:3 }
                  .on + section b { order:4 }
                  .on + section + section { order:5 }
                  .on ~ section i { order:6 }
                  :is(.near + section) > b { z-index:7 }
                </style>
                <div id=x><span><em></em></span></div>text<!--gap-->
                <section><b></b></section><section><i></i></section>`;
                function see() {
                    return [...document.querySelectorAll('span, em, section, b, i')].map(
                        n => getComputedStyle(n).order).join('') + '/' +
                        getComputedStyle(document.querySelector('b')).zIndex;
                }"#,
        );
        for (script, want) in [
            ("see()", "000000/auto"),
            ("x.className='on near'; see()", "123456/7"),
            ("x.className='near'; see()", "000000/7"),
            ("x.className=''; see()", "000000/auto"),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn a_class_in_nested_sibling_selectors_and_filtered_counts() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  :is(.hot + section) > b { order:1 }
                  :where(.hot + section + section) > b { order:2 }
                  section:has(+ .hot) > b { z-index:3 }
                  section:nth-child(2 of .hot, .tail) > b { z-index:4 }
                </style>
                <div><section id=a><b></b></section>
                     <section id=b><b></b></section>
                     <section class=tail><b></b></section></div>`;
                function see() {
                    return [...document.querySelectorAll('b')].map(n => {
                        const s = getComputedStyle(n);
                        return s.order + '/' + s.zIndex;
                    }).join();
                }"#,
        );
        for (script, want) in [
            ("see()", "0/auto,0/auto,0/auto"),
            ("a.className='hot'; see()", "0/auto,1/auto,2/4"),
            ("a.className=''; b.className='hot'; see()", "0/3,0/auto,1/4"),
            ("b.className=''; see()", "0/auto,0/auto,0/auto"),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn the_next_slot_can_style_its_assigned_nodes() {
        let mut p = page_of(
            r#"document.body.innerHTML = '<div id=x><span></span></div>';
                const root = x.attachShadow({mode:'open'});
                root.innerHTML = '<style>.on + slot::slotted(span) { order:5 }</style><i></i><slot></slot>';
                const marker = root.querySelector('i');
                function see() { return getComputedStyle(x.firstChild).order; }"#,
        );
        assert_eq!(p.eval("see()").as_deref(), Ok("0"));
        assert_eq!(p.eval("marker.className='on'; see()").as_deref(), Ok("5"));
        assert_eq!(p.eval("marker.className=''; see()").as_deref(), Ok("0"));
    }

    #[test]
    fn state_selectors_follow_controls_among_ordinary_elements() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  * { margin-left: 1px }
                  :checked + span { margin-left: 2px }
                  :disabled + span { margin-left: 3px }
                </style>
                <div></div><span></span><input type=checkbox><span></span>`;
                var input = document.querySelector('input');
                function margins() {
                    return [...document.querySelectorAll('span')].map(
                        n => getComputedStyle(n).marginLeft).join(',');
                }"#,
        );
        for (script, want) in [
            ("margins()", "1px,1px"),
            ("input.checked = true; margins()", "1px,2px"),
            ("input.disabled = true; margins()", "1px,3px"),
            (
                "input.disabled = input.checked = false; margins()",
                "1px,1px",
            ),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn what_a_script_does_to_a_control_is_seen_by_all_that_ask_for_it() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  :checked { order: 1 } :indeterminate { order: 2 } :placeholder-shown { order: 3 }
                  form:invalid { order: 4 } :out-of-range { order: 5 } form:has(:checked) { z-index: 6 }
                  :hover { order: 7 }
                </style>
                <form><input id=a type=checkbox><input id=b type=radio name=r>
                <input id=c type=radio name=r><input id=d placeholder=x required value=q>
                <input id=e type=number max=5 value=1><select id=s><option id=o>1<option id=u>2</select></form>`;
                see = () => ['form', '#a', '#b', '#c', '#d', '#e', '#o', '#u'].map(
                    s => getComputedStyle(document.querySelector(s)).order).join('')
                    + ' ' + getComputedStyle(document.forms[0]).zIndex;"#,
        );
        for (script, want) in [
            ("see()", "00220010 6"),
            ("s.selectedIndex = -1; see()", "00220000 auto"),
            ("a.checked = true; see()", "01220000 6"),
            ("a.indeterminate = true; see()", "02220000 6"),
            (
                "a.indeterminate = a.checked = false; b.checked = true; see()",
                "00100000 6",
            ),
            ("c.checked = true; see()", "00010000 6"),
            ("d.value = ''; see()", "40013000 6"),
            ("d.value = 'x'; e.value = 9; see()", "40010500 6"),
            ("e.value = 2; u.selected = true; see()", "00010001 6"),
            ("d.setCustomValidity('no'); see()", "40010001 6"),
            (
                "document.forms[0].reset(); d.setCustomValidity(''); see()",
                "00220010 6",
            ),
        ] {
            assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        }
    }

    #[test]
    fn state_and_structural_selectors_stay_current_across_batches() {
        let mut p = page_of(
            r#"document.body.innerHTML = `
                <style>
                  section { margin-left: 1px }
                  section:has(input:checked) { margin-left: 2px }
                  input + b { padding-left: 3px }
                  input:checked + b { padding-left: 4px }
                  input:disabled + b { padding-left: 5px }
                  input + b:nth-child(3) { padding-left: 6px }
                </style>
                <section><input type=checkbox><b></b></section>`;
                var box = document.querySelector('section'), input = box.firstChild;
                function see() {
                    return getComputedStyle(box).marginLeft + ',' +
                        getComputedStyle(box.lastChild).paddingLeft;
                }"#,
        );
        for (change, expected) in [
            ("", "1px,3px"),
            ("input.checked = true", "2px,4px"),
            ("input.disabled = true", "2px,5px"),
            (
                "input.checked = false; box.prepend(document.createElement('i'))",
                "1px,6px",
            ),
            ("box.firstChild.remove(); input.disabled = false", "1px,3px"),
        ] {
            assert_eq!(
                p.eval(&format!("{change}; see()")).as_deref(),
                Ok(expected),
                "{change}"
            );
        }
    }

    #[test]
    fn who_is_asked_before_the_rules_of_the_root_are_there_is_asked_again() {
        // In which order they come hangs on how many nodes there are.
        let mut wrong = Vec::new();
        for n in 0..60 {
            let options = Options {
                fonts: Some(Rc::new(kobo_flow::Average)),
                ..Options::default()
            };
            let net = Box::new(crate::net::Offline::new());
            let mut p = LivePage::new("https://a.test/", options, net);
            let more = "<b>.</b>".repeat(n);
            p.read(&format!(
                "<!DOCTYPE html><body>{more}<div><p>x<i class=k>y</i></p></div>"
            ));
            p.end();
            let ask = "getComputedStyle(document.body).color + document.body.offsetWidth * 0";
            assert_eq!(p.eval(ask).as_deref(), Ok("rgb(0, 0, 0)0"));
            p.eval(
                "var s = document.createElement('style'); s.textContent = \
                 ':root{--i:rgb(1,2,3)} .k{animation:b 9000000s infinite} body{color:var(--i)}' + \
                 '@keyframes b{0%,55%{opacity:1}to{opacity:.1}}'; document.head.append(s)",
            )
            .expect("it is added");
            if p.eval(ask).as_deref() != Ok("rgb(1, 2, 3)0") {
                wrong.push(n);
            }
        }
        assert!(wrong.is_empty(), "with {wrong:?} more");
    }
    #[test]
    fn what_is_kept_after_a_change_is_what_would_be_found_anew() {
        changes_by_chance(false);
    }
    #[test]
    fn boxes_that_were_broken_off_come_out_as_if_they_had_not_been() {
        changes_by_chance(true);
    }
    fn changes_by_chance(cut_too: bool) {
        for seed in 1..=if cfg!(debug_assertions) { 6 } else { 60 } {
            let options = Options {
                width: 500,
                height: 700,
                fonts: Some(Rc::new(kobo_flow::Average)),
                ..Options::default()
            };
            let net = Box::new(crate::net::Offline::new());
            let mut p = LivePage::new("https://a.test/", options, net);
            let scopes = if seed % 2 == 0 { SCOPES } else { "" };
            // Rules that ask a container have a way of their own.
            let asks = |l: &&str| l.contains("@container") || l.contains("var(--f");
            let some = SHEET.lines().filter(|l| seed % 3 != 0 || !asks(l));
            let sheet: String = some.collect();
            p.read(&format!(
                "<!DOCTYPE html><head><style id=first>.a{{}} .b{{}} .c{{}}</style>
                 <style>{sheet}{scopes}</style></head><body><div id=root><div class=a><p>one</p>
                 <i class=c>two</i><p class=b>three</p></div><div class='b k'><input type=checkbox>
                 <p>four</p><div></div><bdi dir=auto>five</bdi></div></div></body>"
            ));
            p.end();
            p.eval(&format!("{}; seed = {}", CHANGE.trim(), seed * 7919))
                .expect("it is read");
            p.eval("all()").expect("the page answers");
            let mut done = Vec::new();
            let mut chance = seed as u64;
            for step in 0..60 {
                done.push(p.eval("change()").expect("the page changes"));
                // The boxes are broken off anywhere, as for a script that is ended,
                // sometimes with more changes before they are gone on with.
                chance = (chance * 48_271) % 2_147_483_647;
                if cut_too && chance % 3 != 0 {
                    let after = Rc::new(std::cell::Cell::new((chance / 3 % 150) as u32));
                    crate::boxes::try_to_break_off(&mut p.vm, after);
                    for _ in 0..chance / 7 % 20 {
                        crate::layout::step(&mut p.vm, Some(std::time::Instant::now()));
                    }
                    if chance % 2 == 0 {
                        continue;
                    }
                }
                // Compare the same frame. Even the long animations in this
                // fixture can advance a fraction of a pixel between scripts.
                let now = p.page().time();
                p.page().frame_time = Some(now);
                let kept = p.eval("all()").expect("the page answers");
                super::cascade::forget_all(&mut p.vm);
                crate::boxes::fonts_changed(p.page());
                let anew = p.eval("all()").expect("the page answers");
                p.page().frame_time = None;
                if kept != anew {
                    let html = p.eval("root.outerHTML").unwrap_or_default();
                    let both = kept.lines().zip(anew.lines());
                    let other: Vec<_> = both.filter(|(a, b)| a != b).collect();
                    panic!("run {seed}, step {step} after {done:?}:\n{other:#?}\n{html}");
                }
            }
        }
    }
}
