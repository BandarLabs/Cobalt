//! The rules that a tree of nodes is under, by what they ask of an element.
//!
//! The sheets of a tree are cut into runs, each with an index of its own. A
//! sheet that comes, goes or changes takes only its own run with it, and what
//! elements matched in the others still holds.

use super::decl;
use super::media::{self, Named};
use super::registry::Registered;
use super::rules::{Rule, Rules, Sheet, What};
use super::speaks::{
    any_name, asks_for_scope, attr_name, class_name, id_name, kind_name, Name, Speaks,
};
use kobo_dom::select::{Comb, Part as Piece, PseudoElement, Selector, SelectorList};
use kobo_dom::{Dom, NodeId};
use kobo_js::shape::QuickMap;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// An `@scope`, with selectors that say all they are about.
pub struct Scope {
    pub rule: Rc<Rule>,
    pub start: Option<Rc<SelectorList>>,
    pub end: Option<Rc<SelectorList>>,
}
pub type Scopes = Option<Rc<[Rc<Scope>]>>;
/// Rules with a name, each with its layer.
pub type Ranked = Vec<(u32, Rc<Rule>)>;
/// One of the selectors of a rule.
pub struct Entry {
    pub rule: Rc<Rule>,
    pub list: Rc<SelectorList>,
    pub at: u16,
    /// The pseudo-element it is for, by its number; 0 is the element itself.
    pub which: u16,
    pub layer: u32,
    /// See [`Rule::stamp`].
    pub stamp: u32,
    /// `@scope` rules around it, from the outside in.
    pub scopes: Scopes,
    /// It is not for the root of its scope, which it does not speak of.
    pub is_below: bool,
    /// What is asked about elements for it has the same answer whichever
    /// element `:scope` is.
    pub is_steady: bool,
    /// `@container` rules around it.
    pub containers: Option<Rc<[Rc<Rule>]>>,
    /// What its declarations may do, once somebody asked.
    marks: Cell<u8>,
}
/// Stands for marks that nobody has asked for.
const UNKNOWN: u8 = u8::MAX;
impl Entry {
    pub fn selector(&self) -> &Selector {
        &self.list.all[usize::from(self.at)]
    }
    pub fn with<R>(&self, f: impl FnOnce(&decl::Block) -> R) -> R {
        match self.rule.what.body() {
            Some(b) => f(&b.get()),
            None => f(&decl::Block::default()),
        }
    }
    pub fn marks(&self, find: impl FnOnce(&decl::Block) -> u8) -> u8 {
        if self.marks.get() == UNKNOWN {
            self.marks.set(self.with(find));
        }
        self.marks.get()
    }
}

/// An entry that may be for an element, and names that must be found on the
/// elements around it, as places in a [`Bloom`].
#[derive(Clone, Copy)]
pub struct Candidate {
    pub entry: u32,
    needs: [u32; 3],
    /// The marks of what the element itself must have, see [`marks_of`].
    own: u64,
}
impl Candidate {
    /// Whether an element with these marks may have all it must have.
    pub fn may_be(
        &self,
        marks: u64,
        above: &mut Option<Bloom>,
        read: impl FnOnce() -> Bloom,
    ) -> bool {
        // Most candidates, including common user-agent rules, need no
        // names above the subject. Build the filter on the first use.
        self.own & !marks == 0
            && (self.needs[0] == NOTHING || above.get_or_insert_with(read).may_fit(self))
    }
}
const NOTHING: u32 = u32::MAX;
/// Names, folded into few bits: one that is not in it is surely not there.
#[derive(Clone, Copy, Default)]
pub struct Bloom([u64; 16]);
fn place(n: Name) -> u32 {
    (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 44) as u32
}
impl Bloom {
    pub fn add(&mut self, n: Name) {
        let p = place(n);
        for bit in [p & 1023, p >> 10] {
            self.0[(bit >> 6) as usize] |= 1 << (bit & 63);
        }
    }
    fn has(&self, p: u32) -> bool {
        let one = |bit: u32| self.0[(bit >> 6) as usize] >> (bit & 63) & 1 == 1;
        one(p & 1023) && one(p >> 10)
    }
    fn may_fit(&self, c: &Candidate) -> bool {
        c.needs.iter().all(|&p| p == NOTHING || self.has(p))
    }
}
/// One bit for a name. Two names may share one, so a bit that is missing says
/// more than one that is there.
fn mark(n: Name) -> u64 {
    1 << (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58)
}
/// The names of an element, of its classes, its id and all its attributes as
/// marks. Most rules in the same drawer ask for one more of these that is not
/// there, and this tells so without a look at the selector.
pub fn marks_of(dom: &Dom, n: NodeId) -> u64 {
    let mut own = 0;
    if any_name(dom, n, |name| {
        own |= mark(name);
        own == u64::MAX
    }) {
        return own;
    }
    let attrs = dom.element(n).into_iter().flat_map(|e| &e.attrs);
    attrs.fold(own, |all, a| all | mark(attr_name(&a.name.local)))
}
/// What a compound asks of the element itself, as marks.
fn asked(compound: &[Piece]) -> u64 {
    compound.iter().fold(0, |all, p| {
        all | match p {
            Piece::Id(t) => mark(id_name(t.loose_key())),
            Piece::Class(t) => mark(class_name(t.loose_key())),
            Piece::Type { lower, .. } => mark(kind_name(lower)),
            Piece::Attr(a) => mark(attr_name(a.lower())),
            // What every one of them asks for.
            Piece::Is(l) | Piece::Where(l) => {
                let each = l.all.iter().filter(|s| !s.is_invalid());
                each.map(|s| asked(s.subject()))
                    .reduce(|a, b| a & b)
                    .unwrap_or(0)
            }
            _ => 0,
        }
    })
}
/// Names that a selector asks for on ancestors, up to three.
fn needs(s: &Selector) -> [u32; 3] {
    let mut out = [NOTHING; 3];
    let mut free = 0;
    let mut above = false;
    for p in &s.parts {
        let n = match p {
            Piece::Comb(Comb::Descendant | Comb::Child) => {
                above = true;
                continue;
            }
            Piece::Comb(Comb::Next | Comb::Later) => {
                above = false;
                continue;
            }
            // What is further out is in another tree.
            Piece::Comb(_) => break,
            Piece::Id(t) => id_name(t.loose_key()),
            Piece::Class(t) => class_name(t.loose_key()),
            Piece::Type { lower, .. } => kind_name(lower),
            // Values and namespaces still need the full matcher.
            Piece::Attr(a) => attr_name(a.lower()),
            _ => continue,
        };
        if above && free < out.len() {
            out[free] = place(n);
            free += 1;
        }
    }
    out
}

/// A function that the page makes, with what it says on this screen.
pub struct Function {
    pub rule: Rc<Rule>,
    pub layer: u32,
    /// Its blocks, each with the `@container` rules around it.
    pub says: Vec<(Around, Rc<Rule>)>,
}
pub struct Index {
    pub entries: Vec<Entry>,
    pub ids: QuickMap<u64, Vec<Candidate>>,
    /// By [`Text::loose_key`], as only the matcher has the last word.
    pub classes: QuickMap<u64, Vec<Candidate>>,
    pub kinds: QuickMap<Name, Vec<Candidate>>,
    pub rest: Vec<Candidate>,
    /// Those with `:host` in them, which are about the host of the tree.
    pub host: Vec<Candidate>,
    pub slotted: Vec<Candidate>,
    pub parts: Vec<Candidate>,
    /// Those in `@starting-style`, which are only for the moment before an
    /// element is shown and never found with the others: the ones for elements
    /// of the tree, and then as in the three before this.
    pub starting: [Vec<Candidate>; 4],
    pub registered: Vec<(u32, Registered)>,
    /// `@font-face` rules.
    pub faces: Ranked,
    /// What features of fonts are called, by `@font-feature-values`.
    pub features: Vec<Rc<Rule>>,
    /// `@view-transition`
    pub passing: Ranked,
    /// `@position-try` rules by their names.
    pub tries: HashMap<String, Ranked>,
    /// The `@counter-style` rules.
    pub counts: HashMap<String, Ranked>,
    /// `@keyframes` by name.
    pub frames: HashMap<String, Ranked>,
    /// `@function` by name, in their order.
    pub functions: HashMap<String, Vec<Rc<Function>>>,
    /// Some of the rules are in `@container`.
    pub asks: bool,
    /// Some hang on how large the window is. The one of a frame is as large as
    /// the page around it has made that.
    pub sized: bool,
    pub speaks: Speaks,
    /// Its place among those of the same tree; the greater wins.
    pub place: Cell<u32>,
    /// How much each layer counts.
    pub ranks: RefCell<Rc<[u32]>>,
    /// It brought new layers or names for media, which others build on.
    leads: bool,
    /// About how many bytes it takes.
    bytes: usize,
}
impl Default for Index {
    fn default() -> Index {
        Index {
            entries: Vec::new(),
            ids: QuickMap::default(),
            classes: QuickMap::default(),
            kinds: QuickMap::default(),
            rest: Vec::new(),
            host: Vec::new(),
            slotted: Vec::new(),
            parts: Vec::new(),
            starting: Default::default(),
            registered: Vec::new(),
            faces: Vec::new(),
            features: Vec::new(),
            passing: Ranked::new(),
            tries: HashMap::new(),
            counts: HashMap::new(),
            frames: HashMap::new(),
            functions: HashMap::new(),
            asks: false,
            speaks: Speaks::default(),
            place: Cell::new(0),
            ranks: RefCell::new(Rc::new([])),
            sized: false,
            leads: false,
            bytes: 0,
        }
    }
}
impl Index {
    pub fn weigh(&self) -> usize {
        self.bytes
    }
    fn count(&self) -> usize {
        // What a map has room for, with a byte for each place.
        fn map<K, V>(room: usize) -> usize {
            room * 8 / 7 * (size_of::<(K, V)>() + 1)
        }
        let lists = self.ids.values().chain(self.classes.values());
        let lists = lists.chain(self.kinds.values());
        let few = [&self.rest, &self.host, &self.slotted, &self.parts];
        let few = few.into_iter().chain(&self.starting);
        let candidates: usize = lists.chain(few).map(Vec::capacity).sum();
        self.entries.capacity() * size_of::<Entry>()
            + candidates * size_of::<Candidate>()
            + map::<u64, Vec<Candidate>>(self.ids.capacity() + self.classes.capacity())
            + map::<Name, Vec<Candidate>>(self.kinds.capacity())
            + self.speaks.weigh()
    }
    /// Whether some rules may be for elements outside of the tree: for its host,
    /// for what is slotted into it, or for parts within others, by their place
    /// in [`Index::starting`].
    pub fn is_about(&self, which: usize) -> bool {
        let all = [&self.rest, &self.host, &self.slotted, &self.parts];
        !all[which].is_empty() || !self.starting[which].is_empty()
    }
    /// Whether some rules are for the moment before an element is shown.
    pub fn has_starting(&self) -> bool {
        self.starting.iter().any(|l| !l.is_empty())
    }
    pub fn rank(&self, layer: u32) -> u32 {
        self.ranks.borrow()[layer as usize]
    }
}

#[derive(Clone)]
struct Layers {
    /// Name and, in the order they were met, those within.
    all: Vec<(String, Vec<usize>)>,
}
impl Default for Layers {
    fn default() -> Layers {
        Layers {
            all: vec![(String::new(), Vec::new())],
        }
    }
}
impl Layers {
    fn child(&mut self, of: usize, name: &str) -> usize {
        let found = self.all[of].1.iter().find(|i| self.all[**i].0 == name);
        if let (Some(i), false) = (found, name.is_empty()) {
            return *i;
        }
        let i = self.all.len();
        self.all.push((name.into(), Vec::new()));
        self.all[of].1.push(i);
        i
    }
    fn path(&mut self, of: usize, name: &str) -> usize {
        name.split('.').fold(of, |at, n| self.child(at, n))
    }
    /// The rank of each: what is in a layer itself counts more than what is
    /// in layers within it.
    fn ranks(&self) -> Rc<[u32]> {
        let mut out = vec![0; self.all.len()];
        let mut next = 0;
        let mut work = vec![(0, false)];
        while let Some((i, seen)) = work.pop() {
            if seen {
                out[i] = next;
                next += 1;
            } else {
                work.push((i, true));
                work.extend(self.all[i].1.iter().rev().map(|c| (*c, false)));
            }
        }
        out.into()
    }
}

/// The number of a pseudo-element, given out as they are met.
pub fn number(all: &mut Vec<Rc<PseudoElement>>, p: &Rc<PseudoElement>) -> u16 {
    // Some go by an older name too, and styles for the one are for the other.
    let newer = match &*p.name {
        "-webkit-file-upload-button" => Some("file-selector-button"),
        "-webkit-input-placeholder" => Some("placeholder"),
        _ => None,
    };
    if p.steers() {
        super::steers::begin();
    }
    let p = &match newer {
        Some(name) => Rc::new(PseudoElement {
            name: name.into(),
            arg: p.arg.clone(),
        }),
        None => p.clone(),
    };
    let at = all.iter().position(|x| x == p).unwrap_or_else(|| {
        if &*p.name == "picker" {
            super::based::note();
        }
        all.push(p.clone());
        all.len() - 1
    });
    at as u16 + 1
}

/// Rules of one kind around another, from the outside in.
fn in_scope(
    all: &Scopes,
    rule: &Rc<Rule>,
    start: &Option<Rc<SelectorList>>,
    end: &Option<Rc<SelectorList>>,
) -> Scopes {
    let mut start = start.as_ref().map(|l| rule.filled(l));
    if all.is_some() {
        start = start.map(|l| Rc::new(l.below_scope()));
    }
    let end = end.as_ref().map(|l| l.nested_in(None).below_scope());
    let own = Rc::new(Scope {
        rule: rule.clone(),
        start,
        end: end.map(Rc::new),
    });
    let all = all.iter().flat_map(|s| s.iter().cloned());
    Some(all.chain([own]).collect())
}
fn add(to: &mut HashMap<String, Ranked>, name: &str, layer: usize, r: &Rc<Rule>) {
    let all = to.entry(name.into()).or_default();
    all.push((layer as u32, r.clone()));
}
/// The rule of a name that counts: the last one in the layer that counts most.
pub fn ruling<'a>(
    runs: &'a [Rc<Index>],
    of: impl Fn(&'a Index) -> Option<&'a Ranked>,
) -> Option<Rc<Rule>> {
    let all = runs.iter().flat_map(|ix| {
        let all = of(ix).into_iter().flatten();
        all.map(|(layer, r)| (ix.rank(*layer), r))
    });
    all.max_by_key(|r| r.0).map(|r| r.1.clone())
}
pub type Around = Option<Rc<[Rc<Rule>]>>;
fn with(all: &Around, more: &Rc<Rule>) -> Around {
    let all = all.iter().flat_map(|s| s.iter().cloned());
    Some(all.chain([more.clone()]).collect())
}
struct Builder<'a> {
    index: Index,
    layers: &'a mut Layers,
    screen: &'a media::Screen,
    named: &'a mut HashMap<String, Named>,
    pseudos: &'a mut Vec<Rc<PseudoElement>>,
    /// The rules that are read now are in `@starting-style`.
    is_starting: bool,
}
impl Builder<'_> {
    fn holds(&mut self, m: &super::rules::Media) -> bool {
        let named = |n: &str| self.named.get(n).cloned();
        let m = m.borrow();
        self.index.sized |= m.iter().any(media::Query::asks_size);
        media::matches(&m, self.screen, &named)
    }
    fn sheet(&mut self, s: &Rc<Sheet>, layer: usize, scopes: &Scopes, depth: u32) {
        if s.disabled.get() || depth > 32 || !self.holds(&s.media) {
            return;
        }
        let rules = s.rules().clone();
        self.rules(&rules, layer, scopes, depth);
    }
    /// Rules may be nested as deep as a page likes, so the way is kept here.
    fn rules(&mut self, rules: &Rules, layer: usize, scopes: &Scopes, depth: u32) {
        let mut work = vec![(rules.clone(), 0, layer, scopes.clone(), None, false)];
        while let Some((rules, mut i, layer, scopes, containers, starts)) = work.pop() {
            self.is_starting = starts;
            while i < rules.len() {
                let r = rules[i].clone();
                i += 1;
                let mut inner = layer;
                let mut within: Scopes = scopes.clone();
                let mut asking: Around = containers.clone();
                let mut starting = starts;
                match &r.what {
                    What::Style { .. } => self.style(&r, &r, layer, &scopes, &containers),
                    What::Nested(_) => {
                        let mut above = r.above();
                        while let Some(a) = above {
                            if matches!(a.what, What::Style { .. } | What::Scope { .. }) {
                                self.style(&r, &a, layer, &scopes, &containers);
                                break;
                            }
                            above = a.above();
                        }
                    }
                    // Nor does it bring a layer where it does not count.
                    What::Import { media, .. } if !self.holds(media) => {}
                    What::Import {
                        layer: name,
                        sheet,
                        scope,
                        ..
                    } => {
                        let to = match name.as_deref() {
                            Some("") => self.layers.child(layer, ""),
                            Some(n) => self.layers.path(layer, n),
                            None => layer,
                        };
                        if let Some(s) = sheet.borrow().clone() {
                            if let Some([start, end]) = scope {
                                within = in_scope(&scopes, &r, start, end);
                            }
                            self.sheet(&s, to, &within, depth + 1);
                        }
                    }
                    What::Media { media, .. } if !self.holds(media) => continue,
                    What::Supports { holds: false, .. } => continue,
                    What::Layer { name, .. } if name.is_empty() => {
                        inner = self.layers.child(layer, "");
                    }
                    What::Layer { name, .. } => inner = self.layers.path(layer, name),
                    What::Layers(names) => {
                        for n in names {
                            self.layers.path(layer, n);
                        }
                    }
                    What::Scope { start, end, .. } => {
                        within = in_scope(&scopes, &r, start, end);
                    }
                    What::FontFace(_) => self.index.faces.push((layer as u32, r.clone())),
                    What::FontFeatures { .. } => self.index.features.push(r.clone()),
                    What::ViewTransition(_) => self.index.passing.push((layer as u32, r.clone())),
                    What::PositionTry { name, .. } => {
                        add(&mut self.index.tries, name, layer, &r);
                    }
                    What::Function { name, rules, .. } => {
                        let mut says = Vec::new();
                        self.function(&rules.borrow().clone(), &None, 0, &mut says);
                        let f = Rc::new(Function {
                            rule: r.clone(),
                            layer: layer as u32,
                            says,
                        });
                        let all = self.index.functions.entry(name.clone());
                        all.or_default().push(f);
                    }
                    What::CounterStyle { name, .. } => {
                        let name = name.borrow();
                        let name = crate::boxes::usual_name(&name);
                        add(&mut self.index.counts, &name, layer, &r);
                    }
                    What::Keyframes { name, .. } => {
                        add(&mut self.index.frames, &name.borrow(), layer, &r);
                    }
                    What::CustomMedia { name, fixed, media } => {
                        let now = match fixed {
                            Some(b) => Named::Always(*b),
                            None => Named::List(media.borrow().clone()),
                        };
                        self.named.insert(name.clone(), now);
                        self.index.leads = true;
                    }
                    What::Property {
                        name,
                        syntax,
                        inherits,
                        initial,
                    } => {
                        let base = r.sheet.borrow().upgrade().map(|s| s.base.clone());
                        let own = Registered {
                            name: name.clone(),
                            syntax: syntax.clone(),
                            inherits: *inherits,
                            initial: initial.clone(),
                            base: base.unwrap_or_default(),
                        };
                        self.index.registered.push((layer as u32, own));
                    }
                    What::Container { .. } => {
                        self.index.asks = true;
                        asking = with(&containers, &r);
                    }
                    What::Starting { .. } => starting = true,
                    _ => {}
                }
                let has = matches!(
                    r.what,
                    What::Style { .. }
                        | What::Media { .. }
                        | What::Supports { .. }
                        | What::Layer { .. }
                        | What::Container { .. }
                        | What::Scope { .. }
                        | What::Starting { .. }
                );
                if let Some(own) = r.what.rules().filter(|o| has && !o.borrow().is_empty()) {
                    work.push((rules, i, layer, scopes, containers, starts));
                    work.push((own.borrow().clone(), 0, inner, within, asking, starting));
                    break;
                }
            }
        }
    }
    /// The blocks of a function that count here.
    fn function(
        &mut self,
        rules: &Rules,
        around: &Around,
        depth: u32,
        out: &mut Vec<(Around, Rc<Rule>)>,
    ) {
        // The reader lets no more into each other.
        if depth > 64 {
            return;
        }
        for r in rules {
            let mut within = around.clone();
            match &r.what {
                What::Nested(_) => {
                    out.push((around.clone(), r.clone()));
                    continue;
                }
                What::Media { media, .. } if !self.holds(media) => continue,
                What::Supports { holds: false, .. } => continue,
                What::Media { .. } | What::Supports { .. } => {}
                What::Container { .. } => {
                    self.index.asks = true;
                    within = with(around, r);
                }
                _ => continue,
            }
            if let Some(own) = r.what.rules() {
                let own = own.borrow().clone();
                self.function(&own, &within, depth + 1, out);
            }
        }
    }
    /// `from` is the rule whose selectors count.
    fn style(
        &mut self,
        r: &Rc<Rule>,
        from: &Rc<Rule>,
        layer: usize,
        scopes: &Scopes,
        containers: &Around,
    ) {
        let list = match &from.what {
            What::Scope { .. } => scope_itself(),
            _ => match from.full() {
                Some(l) => l,
                None => return,
            },
        };
        let speaks_of_it = |s: &Selector| s.uses(&|p| matches!(p, Piece::Scope));
        let is_one = |s: &Selector| !s.parts.iter().any(|p| matches!(p, Piece::Comb(_)));
        // One compound is just not for the root. What is asked of elements
        // further out must be so within the scope.
        let is_far = |s: &Selector| !is_one(s) && !speaks_of_it(s);
        let list = match scopes.is_some() && list.all.iter().any(is_far) {
            true => Rc::new(list.below_scope()),
            false => list,
        };
        for (i, s) in list.all.iter().enumerate() {
            if s.is_invalid() {
                continue;
            }
            // Keep the slot's generated content separate from the host's.
            // Preserve the original selector for matching and specificity.
            let nested = if s.is_deeper() {
                let mut parts = s.subject().iter().filter_map(|p| match p {
                    Piece::Element(e) => Some(&*e.name),
                    _ => None,
                });
                let name = match (parts.next(), parts.next(), parts.next()) {
                    (Some("details-content"), Some("before"), None) => "details-content::before",
                    (Some("details-content"), Some("after"), None) => "details-content::after",
                    _ => continue,
                };
                Some(Rc::new(PseudoElement {
                    name: name.into(),
                    arg: None,
                }))
            } else {
                None
            };
            // Nobody waits for a change in what these are for.
            let starts = self.is_starting;
            if !starts {
                self.index.speaks.add(s);
            }
            let mut is_steady = true;
            for one in scopes.iter().flat_map(|s| s.iter()) {
                let [start, end] = [&one.start, &one.end].map(|l| l.as_deref());
                let mut all = start.into_iter().chain(end).chain([&*list]);
                is_steady &= !all.any(asks_for_scope);
                if !starts {
                    self.index.speaks.add_scope(s, start, end);
                }
            }
            self.index.speaks.scoped |= !is_steady && !starts;
            let entry = self.index.entries.len() as u32;
            let which = nested
                .as_ref()
                .or_else(|| s.element())
                .map_or(0, |p| number(self.pseudos, p));
            self.index.entries.push(Entry {
                rule: r.clone(),
                list: list.clone(),
                at: i as u16,
                which,
                layer: layer as u32,
                stamp: r.stamp.get(),
                scopes: scopes.clone(),
                is_below: scopes.is_some() && is_one(s) && !speaks_of_it(s),
                is_steady,
                containers: containers.clone(),
                marks: Cell::new(UNKNOWN),
            });
            let ix = &mut self.index;
            let subject = s.subject();
            let c = Candidate {
                entry,
                needs: needs(s),
                own: asked(subject),
            };
            let [rest, host, slotted, parts] = match starts {
                true => ix.starting.each_mut(),
                false => [&mut ix.rest, &mut ix.host, &mut ix.slotted, &mut ix.parts],
            };
            let mut pick: Option<&mut Vec<Candidate>> = None;
            if s.parts.iter().any(|p| matches!(p, Piece::Slotted(_))) {
                pick = Some(slotted);
            } else if s.parts.iter().any(|p| matches!(p, Piece::PartNames(_))) {
                pick = Some(parts);
            } else if subject
                .iter()
                .any(|p| matches!(p, Piece::Host(_) | Piece::HostContext(_)))
            {
                pick = Some(host);
            } else {
                // `:is(:host, a)` may be about either.
                // So may one about the root of a scope.
                let is_root = scopes.is_some() && speaks_of_it(s);
                if is_root || subject.iter().any(may_be_host) {
                    host.push(c);
                }
                for p in subject {
                    match p {
                        // There are few of these, and they are asked once.
                        _ if starts => break,
                        Piece::Id(t) => {
                            pick = Some(ix.ids.entry(t.loose_key()).or_default());
                            break;
                        }
                        Piece::Class(t) => {
                            pick = Some(ix.classes.entry(t.loose_key()).or_default());
                        }
                        Piece::Type { lower, .. } if pick.is_none() => {
                            pick = Some(ix.kinds.entry(kind_name(lower)).or_default());
                        }
                        _ => {}
                    }
                }
            }
            pick.unwrap_or(rest).push(c);
        }
    }
}
fn may_be_host(p: &Piece) -> bool {
    match p {
        Piece::Is(l) | Piece::Where(l) | Piece::Not(l) => {
            l.uses(&|p| matches!(p, Piece::Host(_) | Piece::HostContext(_)))
        }
        _ => false,
    }
}
/// `:where(:scope)`, for declarations that stand in `@scope` itself.
fn scope_itself() -> Rc<SelectorList> {
    thread_local! {
        static SCOPE: Rc<SelectorList> = Rc::new(
            kobo_dom::select::parse(":where(:scope)", &Default::default()).unwrap_or_default(),
        );
    }
    SCOPE.with(Rc::clone)
}

/// A sheet as it was when it was read into an index: which one, how often a
/// script had changed it, whether it was turned off.
#[derive(Clone)]
struct Seen(Rc<Sheet>, u32, bool);
impl Seen {
    fn now(s: &Rc<Sheet>) -> Seen {
        Seen(s.clone(), s.stamp.get(), s.disabled.get())
    }
}
impl PartialEq for Seen {
    fn eq(&self, o: &Seen) -> bool {
        Rc::ptr_eq(&self.0, &o.0) && self.1 == o.1 && self.2 == o.2
    }
}

/// All sheets of a document or a shadow tree.
pub struct Tree {
    pub runs: Vec<Rc<Index>>,
    /// The same, for those who match against them.
    pub shared: Rc<[Rc<Index>]>,
    seen: Vec<Vec<Seen>>,
    layers: Layers,
    named: HashMap<String, Named>,
    /// The size of the window it is shown in.
    pub size: (f64, f64),
    /// All sheets were read in one go, and nothing was changed since. Then it
    /// is what any tree of nodes with these sheets would get.
    is_plain: bool,
    /// Held by each tree that has the same runs as this one.
    alike: Rc<()>,
}
impl Default for Tree {
    fn default() -> Tree {
        Tree {
            runs: Vec::new(),
            shared: Rc::new([]),
            seen: Vec::new(),
            layers: Layers::default(),
            named: HashMap::new(),
            size: (0.0, 0.0),
            is_plain: false,
            alike: Rc::default(),
        }
    }
}
/// More runs than this are made one again.
const RUNS: usize = 16;
/// What became of the runs of a tree.
#[derive(Default)]
pub struct Turn {
    pub gone: Vec<Rc<Index>>,
    pub come: Vec<Rc<Index>>,
    /// The layers are in another order, so what counts most may be another
    /// rule even where the same ones match.
    pub anew: bool,
}
impl Tree {
    pub fn new(
        sheets: &[Rc<Sheet>],
        screen: &media::Screen,
        pseudos: &mut Vec<Rc<PseudoElement>>,
    ) -> Tree {
        let mut t = Tree {
            size: (screen.width, screen.height),
            is_plain: true,
            ..Tree::default()
        };
        let all: Vec<Seen> = sheets.iter().map(Seen::now).collect();
        if !all.is_empty() {
            let run = t.run(&all, screen, pseudos);
            t.runs.push(run);
            t.seen.push(all);
        }
        t.settle();
        t
    }
    /// The same sheets with the same rules as this tree has them.
    pub fn is_of(&self, sheets: &[Rc<Sheet>]) -> bool {
        let mut old = self.seen.iter().flatten();
        sheets.iter().all(|s| old.next() == Some(&Seen::now(s))) && old.next().is_none()
    }
    /// The same for another tree of nodes that is under the same sheets. Pages
    /// made of components have hundreds of them, and an index may take half a
    /// megabyte.
    pub fn for_another(&self, sheets: &[Rc<Sheet>], size: (f64, f64)) -> Option<Tree> {
        let fits = self.is_plain && !self.runs.is_empty() && self.size == size;
        (fits && self.is_of(sheets)).then(|| Tree {
            runs: self.runs.clone(),
            shared: self.shared.clone(),
            seen: self.seen.clone(),
            layers: self.layers.clone(),
            named: self.named.clone(),
            size,
            is_plain: true,
            alike: self.alike.clone(),
        })
    }
    /// Puts another one in place of this one, which has other sheets.
    pub fn turn_to(&mut self, new: Tree) -> Turn {
        let old = std::mem::replace(self, new);
        Turn {
            anew: old.layers.all != self.layers.all,
            gone: old.runs,
            come: self.runs.clone(),
        }
    }
    fn run(
        &mut self,
        sheets: &[Seen],
        screen: &media::Screen,
        pseudos: &mut Vec<Rc<PseudoElement>>,
    ) -> Rc<Index> {
        let before = self.layers.all.len();
        let mut b = Builder {
            index: Index::default(),
            layers: &mut self.layers,
            screen,
            named: &mut self.named,
            pseudos,
            is_starting: false,
        };
        // Keep every sheet in Seen. Editing, disabling or removing either
        // copy then rebuilds the affected run, including the skipped rules.
        for (i, s) in sheets.iter().enumerate() {
            if sheets.get(i + 1).is_some_and(|next| next.0.repeats(&s.0)) {
                continue;
            }
            b.sheet(&s.0, 0, &None, 0);
        }
        let mut index = b.index;
        index.leads |= self.layers.all.len() > before;
        index.entries.shrink_to_fit();
        let (ids, classes) = (index.ids.values_mut(), index.classes.values_mut());
        let kinds = index.kinds.values_mut();
        ids.chain(classes).chain(kinds).for_each(Vec::shrink_to_fit);
        index.bytes = index.count();
        Rc::new(index)
    }
    fn settle(&mut self) {
        let ranks = self.layers.ranks();
        for (i, r) in self.runs.iter().enumerate() {
            // The first ones are those that every page has.
            r.place.set(i as u32 + 2);
            *r.ranks.borrow_mut() = ranks.clone();
        }
        self.shared = self.runs.iter().cloned().collect();
    }
    /// Brings the runs up to date with the sheets there are now.
    pub fn renew(
        &mut self,
        sheets: &[Rc<Sheet>],
        screen: &media::Screen,
        pseudos: &mut Vec<Rc<PseudoElement>>,
    ) -> Turn {
        let new: Vec<Seen> = sheets.iter().map(Seen::now).collect();
        // Runs at the start and at the end that are as they were.
        let (mut head, mut from) = (0, 0);
        while head < self.seen.len() && new[from..].starts_with(&self.seen[head]) {
            from += self.seen[head].len();
            head += 1;
        }
        let (mut tail, mut to) = (self.seen.len(), new.len());
        while tail > head && new[from..to].ends_with(&self.seen[tail - 1]) {
            tail -= 1;
            to -= self.seen[tail].len();
        }
        if head == tail && from == to {
            return Turn::default();
        }
        if Rc::strong_count(&self.alike) > 1 {
            // Where its runs stand and how much their layers count is written
            // into them, and is to stay so for the others.
            return self.turn_to(Tree::new(sheets, screen, pseudos));
        }
        self.is_plain = false;
        let mut turn = Turn::default();
        let leads = self.runs[head..tail].iter().any(|r| r.leads);
        if !leads && self.runs.len() < RUNS {
            // The sheet that is different gets a run of its own, since it is
            // likely to be so again.
            let old: Vec<Seen> = self.seen[head..tail].concat();
            let mid = &new[from..to];
            let first = mid.iter().zip(&old).take_while(|(a, b)| a == b).count();
            let left = mid.len().min(old.len()) - first;
            let ends = mid.iter().rev().zip(old.iter().rev());
            let last = mid.len() - ends.take(left).take_while(|(a, b)| a == b).count();
            let cuts: Vec<Vec<Seen>> = [&mid[..first], &mid[first..last], &mid[last..]]
                .into_iter()
                .filter(|c| !c.is_empty())
                .map(<[Seen]>::to_vec)
                .collect();
            for c in &cuts {
                let r = self.run(c, screen, pseudos);
                turn.come.push(r);
            }
            if turn.come.iter().all(|r| !r.leads) || tail == self.runs.len() {
                let come = turn.come.iter().cloned();
                turn.gone = self.runs.splice(head..tail, come).collect();
                self.seen.splice(head..tail, cuts);
                // Layers that are new come after all others, which keep their
                // order.
                self.settle();
                return turn;
            }
        }
        self.turn_to(Tree::new(sheets, screen, pseudos))
    }
}
/// Rules that are the same on every page.
pub fn fixed(
    text: &str,
    place: u32,
    screen: &media::Screen,
    pseudos: &mut Vec<Rc<PseudoElement>>,
) -> Rc<Index> {
    let sheet = Rc::new(Sheet::new(text, "about:blank"));
    let t = Tree::new(&[sheet], screen, pseudos);
    let run = t.runs.into_iter().next().unwrap_or_default();
    run.place.set(place);
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ancestor_names_are_requested_only_for_surviving_ancestor_tests() {
        let mut above = None;
        let could = |css: &str, marks, above: &mut Option<Bloom>, read: fn() -> Bloom| {
            let list = kobo_dom::select::parse(css, &Default::default()).unwrap();
            let s = &list.all[0];
            let c = Candidate {
                entry: 0,
                needs: needs(s),
                own: asked(s.subject()),
            };
            c.may_be(marks, above, read)
        };
        let unused: fn() -> Bloom = || panic!("read the ancestors");
        assert!(could("span.icon", u64::MAX, &mut above, unused));
        assert!(could("div + span", u64::MAX, &mut above, unused));
        assert!(!could("div span", 0, &mut above, unused));
        assert!(could("div > span", u64::MAX, &mut above, || {
            let mut bloom = Bloom::default();
            bloom.add(kind_name("div"));
            bloom
        }));
        assert!(!could("section span", u64::MAX, &mut above, unused));
        assert!(could("div span", u64::MAX, &mut above, unused));
    }
}
