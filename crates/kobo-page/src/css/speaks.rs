//! What the selectors of a sheet speak of, so that a change to the tree is
//! felt by those elements only whose rules may hang on it.
//!
//! Names (classes, ids, attributes) lead to the elements around the changed
//! one that a selector carries them to. Everything else a selector may ask,
//! such as `:hover`, `:first-child` or `:has()`, is a question: its answers are
//! kept while elements are matched, and after a change they are asked for
//! again. An answer that is the same as before is felt by nobody.

use kobo_dom::select::{AttrTest, Comb, Part, Selector, SelectorList, State};
use kobo_dom::{is_space, local_name, Dom, LocalName, NodeId, Text};
use kobo_js::shape::QuickMap;
use std::collections::HashSet;

/// What an element can be found by: a class, an id or the name of its kind,
/// each a [`Text::loose_key`] that tells the three apart.
pub type Name = u64;
/// Stands for every element.
pub const ANY: Name = 0;
pub fn class_name(key: u64) -> Name {
    key | 1
}
pub fn id_name(key: u64) -> Name {
    key.rotate_left(17) | 1
}
/// Letters count the same whether large or small.
pub fn kind_name(kind: &str) -> Name {
    let key = kind.bytes().fold(0xcbf2_9ce4_8422_2325, |key: u64, b| {
        (key ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0000_0100_0000_01b3)
    });
    key.rotate_left(34) | 1
}
/// The name of an attribute, whatever its value.
pub fn attr_name(name: &str) -> Name {
    kind_name(name).rotate_left(13)
}
/// Visit the names until one suffices. Descendant invalidation and the
/// selector filters need not allocate a list or finish a long class value.
pub fn any_name(dom: &Dom, n: NodeId, mut takes: impl FnMut(Name) -> bool) -> bool {
    let Some(e) = dom.element(n) else {
        return false;
    };
    if takes(kind_name(&e.name.local)) {
        return true;
    }
    for a in &e.attrs {
        if a.name.ns.is_empty() {
            if a.name.local == local_name!("class") {
                if a.value.loose_word_keys().map(class_name).any(&mut takes) {
                    return true;
                }
            } else if a.name.local == local_name!("id") && takes(id_name(a.value.loose_key())) {
                return true;
            }
        }
    }
    false
}
/// All that an element can be found by, [`ANY`] left out.
pub fn names_of(dom: &Dom, n: NodeId, out: &mut Vec<Name>) {
    out.clear();
    any_name(dom, n, |name| {
        out.push(name);
        false
    });
}
/// What the elements a compound is for can all be found by: the rarest there
/// is.
pub fn name_in(compound: &[Part]) -> Name {
    let mut out = ANY;
    let mut rank = 0;
    for p in compound {
        let (r, n) = match p {
            Part::Id(t) => (3, id_name(t.loose_key())),
            Part::Class(t) => (2, class_name(t.loose_key())),
            Part::Type { lower, .. } => (1, kind_name(lower)),
            _ => continue,
        };
        // Of several classes the last one tells them apart best.
        if r >= rank {
            (rank, out) = (r, n);
        }
    }
    out
}

/// Which elements some are among.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Whom(Vec<Name>);
/// More names than this say no more than that it may be any element.
const MANY: usize = 48;
impl Whom {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn is_any(&self) -> bool {
        self.0.first() == Some(&ANY)
    }
    fn add(&mut self, n: Name) {
        if self.is_any() || self.0.contains(&n) {
            return;
        }
        if n == ANY || self.0.len() >= MANY {
            self.0 = vec![ANY];
        } else {
            self.0.push(n);
        }
    }
    fn takes(&self, name: Name) -> bool {
        self.0.contains(&name)
    }
    pub fn includes(&self, dom: &Dom, n: NodeId) -> bool {
        self.is_any() || any_name(dom, n, |name| self.takes(name))
    }
}
/// Who feels a change to an element.
#[derive(Clone, Default, Debug)]
pub struct Felt {
    /// The element itself.
    pub own: bool,
    /// The name stands within `:has()`, whose answer for an element further
    /// out may be another now.
    pub has: bool,
    /// It says which siblings are counted.
    pub counts: bool,
    /// It is part of a question about an element that need not be further out
    /// or beside this one, as `.a` is in `:has(:is(.a .b))`.
    pub out: bool,
    far: Option<Box<Far>>,
}
#[derive(Clone, Default, Debug)]
pub struct Far {
    /// Its children, and for a deeper selector their descendants too.
    pub within: Whom,
    pub deep: bool,
    /// Its next sibling, possibly further siblings and their descendants.
    pub after: Whom,
    pub later: bool,
    pub inside: bool,
}
impl Felt {
    pub fn far(&self) -> Option<&Far> {
        self.far.as_deref()
    }
    fn add(&mut self, at: At, subject: Name) {
        match at {
            At::Own => self.own = true,
            At::Within { deep } => {
                let far = self.far.get_or_insert_default();
                far.within.add(subject);
                far.deep |= deep;
            }
            At::After { later, inside } => {
                let far = self.far.get_or_insert_default();
                far.after.add(subject);
                far.later |= later;
                far.inside |= inside;
            }
        }
    }
}
/// Where the subject may be, seen from the current compound as the
/// selector is read from right to left.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Own,
    Within { deep: bool },
    After { later: bool, inside: bool },
}
impl At {
    fn across(self, c: Comb) -> Self {
        match c {
            Comb::Next | Comb::Later => Self::After {
                // A + B + C can reach beyond A's immediate neighbour.
                later: c == Comb::Later || matches!(self, Self::After { .. }),
                // A + B C reaches into B but never into a sibling of B.
                inside: matches!(self, Self::Within { .. } | Self::After { inside: true, .. }),
            },
            _ => Self::Within {
                deep: c != Comb::Child || self != Self::Own,
            },
        }
    }
}

pub type Asked = (Option<AttrTest>, Felt);
/// With more questions about one attribute every change to it is felt.
const MANY_ASKED: usize = 256;

#[derive(Default)]
pub struct Speaks {
    pub classes: QuickMap<u64, Felt>,
    pub ids: QuickMap<u64, Felt>,
    /// Each attribute with what is asked about its value, and `None` for what
    /// feels every change. Sheets with `[class*=icon]` are common, and hardly
    /// any change to a class turns the answer.
    pub attrs: Vec<(LocalName, Vec<Asked>)>,
    /// Classes that begin like this.
    pub prefixes: Vec<(Text, Felt)>,
    /// Questions by their number. One with `out` looks at elements anywhere.
    pub asked: QuickMap<usize, (Part, Felt)>,
    /// Whom it matters to which element stands right before one that has this
    /// name, or which ones stand anywhere before it.
    pub next: QuickMap<Name, Felt>,
    pub later: QuickMap<Name, Felt>,
    /// `:has()` looks at siblings somewhere.
    pub has_beside: bool,
    /// Which scroll controls are in use can depend on layout.
    pub steers: bool,
    /// Something in it hangs on more than is told here, so that any change
    /// may be felt by anybody.
    pub scoped: bool,
}
impl Speaks {
    /// About how many bytes it takes.
    pub fn weigh(&self) -> usize {
        fn map<K, V>(room: usize) -> usize {
            room * 8 / 7 * (size_of::<(K, V)>() + 1)
        }
        map::<u64, Felt>(self.classes.capacity() + self.ids.capacity())
            + map::<usize, (Part, Felt)>(self.asked.capacity())
            + map::<Name, Felt>(self.next.capacity() + self.later.capacity())
    }
}
/// Whether a question in it asks for `:scope`, which is another element each
/// time, so that no answer can be kept.
pub fn asks_for_scope(l: &SelectorList) -> bool {
    let is_scope = |p: &Part| matches!(p, Part::Scope);
    l.uses(&|p| match p {
        Part::Has(l) | Part::HasSlotted(l) => l.uses(&is_scope),
        Part::Nth(n) => n.of.as_ref().is_some_and(|l| l.uses(&is_scope)),
        _ => false,
    })
}
/// What is around a compound while a selector is walked through.
#[derive(Clone, Copy)]
struct Seen {
    at: At,
    subject: Name,
    /// Within `:has()`, or in what `:nth-child(of)` counts.
    has: bool,
    counts: bool,
    /// From here on a combinator leads away from what `:has()` or
    /// `:nth-child(of)` looks at, and `out` tells that one did.
    loose: bool,
    out: bool,
    depth: u32,
}
impl Speaks {
    pub fn add(&mut self, s: &Selector) {
        let seen = Seen {
            at: At::Own,
            // Whoever is slotted or a part is named elsewhere.
            subject: name_in(s.subject()),
            has: false,
            counts: false,
            loose: false,
            out: false,
            depth: 0,
        };
        self.walk(s, seen);
    }
    /// A rule for this selector stands in an `@scope`. Where that begins and
    /// where it ends is up to elements that the one it is for is in, or is.
    pub fn add_scope(
        &mut self,
        s: &Selector,
        start: Option<&SelectorList>,
        end: Option<&SelectorList>,
    ) {
        for l in start.into_iter().chain(end) {
            for at in [At::Own, At::Within { deep: true }] {
                let seen = Seen {
                    at,
                    subject: name_in(s.subject()),
                    has: false,
                    counts: false,
                    loose: false,
                    out: false,
                    depth: 0,
                };
                self.list(l, seen);
            }
        }
    }
    fn list(&mut self, l: &SelectorList, seen: Seen) -> bool {
        // Nobody writes them nested so deep.
        if seen.depth > 32 {
            self.scoped = true;
            return false;
        }
        let depth = seen.depth + 1;
        let walk = |s| self.walk(s, Seen { depth, ..seen });
        l.all.iter().map(walk).fold(false, |all, one| all | one)
    }
    /// Tells whether something in it looks away from what it is asked about.
    fn walk(&mut self, s: &Selector, mut seen: Seen) -> bool {
        let mut leads = false;
        let add = |f: &mut Felt, seen: &Seen| {
            f.out |= seen.out;
            if seen.has {
                f.has = true;
            } else {
                f.counts |= seen.counts;
                f.add(seen.at, seen.subject);
            }
        };
        let mut from = 0;
        for (i, p) in s.parts.iter().enumerate() {
            if !seen.has {
                if let Some(q) = p.question() {
                    let of = self.asked.entry(q);
                    let of = of.or_insert_with(|| (p.clone(), Felt::default()));
                    of.1.add(seen.at, seen.subject);
                }
            }
            match p {
                Part::Comb(c) => {
                    let beside = matches!(c, Comb::Next | Comb::Later);
                    if beside && !seen.has {
                        let map = match c {
                            Comb::Next => &mut self.next,
                            _ => &mut self.later,
                        };
                        // Of an inner list this need not be all it asks.
                        let whom = name_in(&s.parts[from..i]);
                        add(map.entry(whom).or_default(), &seen);
                    }
                    self.has_beside |= beside && seen.has;
                    seen.out |= seen.loose;
                    leads |= seen.loose;
                    seen.at = seen.at.across(*c);
                    from = i + 1;
                }
                Part::Element(e) if e.steers() => self.steers = true,
                Part::State(State::TargetCurrent | State::TargetBefore | State::TargetAfter, _) => {
                    self.steers = true;
                }
                Part::Id(t) => add(self.ids.entry(t.loose_key()).or_default(), &seen),
                Part::Class(t) => add(self.classes.entry(t.loose_key()).or_default(), &seen),
                Part::ClassPrefix(t) => {
                    let mut f = Felt::default();
                    add(&mut f, &seen);
                    self.prefixes.push((t.to_ascii_lower(), f));
                }
                Part::Attr(a) => add(self.attr(a.lower(), Some(a)), &seen),
                Part::Link(_) | Part::Visited => add(self.attr(&local_name!("href"), None), &seen),
                Part::PartNames(_) => add(self.attr(&LocalName::from("part"), None), &seen),
                Part::Is(l) | Part::Where(l) | Part::Not(l) | Part::Slotted(l) => {
                    let loose = seen.has || seen.counts;
                    leads |= self.list(l, Seen { loose, ..seen });
                }
                // These are about the host, and what is in its tree feels it.
                Part::Host(Some(l)) | Part::HostContext(l) => {
                    let out = seen.has || seen.counts;
                    let seen = Seen { out, ..seen };
                    leads |= out;
                    self.list(l, seen);
                    let inner = Seen {
                        at: At::Within { deep: true },
                        subject: ANY,
                        ..seen
                    };
                    self.list(l, inner);
                }
                Part::Has(l) => {
                    let inner = Seen {
                        has: true,
                        // Whom siblings are counted for is beside them.
                        out: seen.out || seen.counts,
                        ..seen
                    };
                    let out = self.list(l, inner);
                    self.looks_out(p, out);
                    leads |= out || seen.counts;
                }
                Part::HasSlotted(l) => {
                    // Asked again whenever anything but a class changes, and
                    // so it is told of classes as `:has()` is.
                    let inner = Seen {
                        has: true,
                        out: true,
                        ..seen
                    };
                    self.list(l, inner);
                    self.looks_out(p, true);
                    leads |= seen.has || seen.counts;
                }
                Part::Nth(n) => {
                    if let Some(l) = &n.of {
                        let inner = Seen {
                            counts: true,
                            loose: true,
                            // Those beside one are not all further out.
                            out: seen.out || seen.has,
                            ..seen
                        };
                        let out = self.list(l, inner);
                        self.looks_out(p, out);
                        leads |= out || seen.has;
                    }
                }
                _ => {}
            }
        }
        leads
    }
    fn looks_out(&mut self, p: &Part, out: bool) {
        let asked = p.question().and_then(|q| self.asked.get_mut(&q));
        if let Some(a) = asked {
            a.1.out |= out;
        }
    }
    fn attr(&mut self, name: &LocalName, test: Option<&AttrTest>) -> &mut Felt {
        let at = self.attrs.iter().position(|a| a.0 == *name);
        let at = at.unwrap_or_else(|| {
            self.attrs.push((name.clone(), Vec::new()));
            self.attrs.len() - 1
        });
        let all = &mut self.attrs[at].1;
        let known = all.iter().position(|a| a.0.as_ref() == test);
        let (at, test) = match known {
            Some(i) => (Some(i), None),
            None if all.len() >= MANY_ASKED => (all.iter().position(|a| a.0.is_none()), None),
            None => (None, test),
        };
        let at = at.unwrap_or_else(|| {
            all.push((test.cloned(), Felt::default()));
            all.len() - 1
        });
        &mut all[at].1
    }
    /// Who feels that an attribute has another value.
    pub fn attribute<'a>(
        &'a self,
        name: &LocalName,
        old: Option<&Text>,
        new: Option<&Text>,
        out: &mut Vec<&'a Felt>,
    ) {
        if let Some((_, all)) = self.attrs.iter().find(|a| a.0 == *name) {
            let turns = |t: &Option<AttrTest>| t.as_ref().is_none_or(|t| t.turns(old, new));
            out.extend(all.iter().filter(|a| turns(&a.0)).map(|a| &a.1));
        }
        if *name == local_name!("class") {
            if !self.classes.is_empty() && old != new {
                let (a, b) = (words(old), words(new));
                if a.len() <= SHORT && b.len() <= SHORT {
                    let gone = a.iter().filter(|k| !b.contains(k));
                    let come = b.iter().filter(|k| !a.contains(k));
                    out.extend(
                        gone.chain(come)
                            .filter_map(|(key, _)| self.classes.get(key)),
                    );
                } else {
                    // Bound temporary storage by the sheet, even for a
                    // huge attribute full of unrelated or repeated words.
                    // Conservatively recheck each affected rule once.
                    let mut seen = HashSet::new();
                    for key in old.into_iter().chain(new).flat_map(Text::loose_word_keys) {
                        if let Some(felt) = self.classes.get(&key) {
                            if seen.insert(key) {
                                out.push(felt);
                            }
                        }
                    }
                }
            }
            for (p, f) in &self.prefixes {
                let begins = |t: Option<&Text>| t.is_some_and(|t| has_word_from(t, p));
                if begins(old) || begins(new) {
                    out.push(f);
                }
            }
        } else if *name == local_name!("id") {
            let both = old.into_iter().chain(new);
            out.extend(both.filter_map(|t| self.ids.get(&t.loose_key())));
        }
    }
}
/// The loose key indexes the rules, but a class can change case at the
/// same time that another word comes or goes. Compare the words too.
/// Changing storage width can conservatively cause an extra check.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Word<'a> {
    Latin1(&'a [u8]),
    Wide(&'a [u16]),
}
const SHORT: usize = 32;

fn words(t: Option<&Text>) -> Vec<(u64, Word<'_>)> {
    t.into_iter()
        .flat_map(|t| {
            t.word_ranges().map(move |(key, range)| {
                let word = match t {
                    Text::Latin1(bytes) => Word::Latin1(&bytes[range]),
                    Text::Wide(units) => Word::Wide(&units[range]),
                };
                (key, word)
            })
        })
        .take(SHORT + 1)
        .collect()
}
/// Whether a word in a text begins like this one, whose letters are small.
fn has_word_from(t: &Text, p: &Text) -> bool {
    let low = t.to_ascii_lower();
    let units: Vec<u16> = low.units().collect();
    let start: Vec<u16> = p.units().collect();
    units.split(|&u| is_space(u)).any(|w| w.starts_with(&start))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speaks(css: &str) -> Speaks {
        let l = kobo_dom::select::parse(css, &Default::default()).expect("it can be read");
        let mut m = Speaks::default();
        for s in &l.all {
            m.add(s);
        }
        m
    }
    fn class(m: &Speaks, old: &str, new: &str) -> Vec<Felt> {
        let mut out = Vec::new();
        let (old, new) = (Text::from(old), Text::from(new));
        m.attribute(&local_name!("class"), Some(&old), Some(&new), &mut out);
        out.into_iter().cloned().collect()
    }
    #[test]
    fn a_change_that_turns_no_answer_about_an_attribute_is_felt_by_nobody() {
        let m = speaks("[class*=icon] *, [class$=' on' i] b");
        assert!(class(&m, "a", "a loaded").is_empty());
        assert!(class(&m, "icon-a", "icon-b").is_empty());
        assert_eq!(class(&m, "a", "a icon-b").len(), 1);
        assert_eq!(class(&m, "a On", "a off").len(), 1);
        // What is asked about too often is felt at every change.
        let many: Vec<String> = (0..400).map(|i| format!("[class*=x{i}] i")).collect();
        let m = speaks(&many.join(","));
        assert!(!class(&m, "a", "b").is_empty());
    }
    #[test]
    fn a_class_is_felt_by_those_that_the_selectors_carry_it_to() {
        let m = speaks(".a, .b p.x, .c + i, p:has(.d), :not(.e) i");
        let one = |f: Vec<Felt>| f.into_iter().next().expect("somebody feels it");
        let own = one(class(&m, "a x", "x"));
        assert!(own.own && own.far().is_none());
        let far = one(class(&m, "x", "b x"));
        let far = far.far().expect("it is felt further in");
        assert!(far.after.is_empty());
        assert!(far.within.takes(class_name(Text::from("x").loose_key())));
        assert!(!far.within.takes(class_name(Text::from("y").loose_key())));
        let after = one(class(&m, "", "c"));
        assert!(after.far().is_some_and(|f| f.after.takes(kind_name("i"))));
        assert!(one(class(&m, "d", "")).has);
        assert!(one(class(&m, "e", ""))
            .far()
            .is_some_and(|f| !f.within.is_empty()));
        assert!(class(&m, "a", "a other").is_empty());
        assert!(!class(&m, "a other", "A").is_empty());
        assert!(class(&m, "a b", "b a").is_empty());
        let many = "other ".repeat(2048);
        assert!(class(&m, &many, "unrelated").is_empty());
        assert_eq!(class(&m, &format!("{many}a a"), "A").len(), 1);
    }
    #[test]
    fn a_name_in_a_question_that_looks_further_out_is_told_from_one_that_does_not() {
        let m = speaks(
            ".p:has(.a .b), .p:has(:is(.c .d)), .p:nth-child(2 of .e .f), .p:has(:is(:host(.g) i))",
        );
        let out = |c: &str| class(&m, c, "").iter().any(|f| f.out);
        assert!(!out("a") && !out("b") && !out("d") && !out("f") && !out("p"));
        assert!(out("c") && out("e") && out("g"));
        assert_eq!(m.asked.values().filter(|a| a.1.out).count(), 3);
    }
    #[test]
    fn where_a_scope_begins_and_ends_is_felt_by_what_is_in_it() {
        let of = |css: &str| kobo_dom::select::parse(css, &Default::default()).unwrap();
        let mut m = Speaks::default();
        m.add_scope(&of("p.x").all[0], Some(&of(".a > .b")), Some(&of(".c")));
        for name in ["a", "b", "c"] {
            let all = class(&m, name, "");
            assert_eq!(all[0].own, name != "a", "{name}");
            let far = all[0].far().expect("it is felt further in");
            assert!(far.within.takes(class_name(Text::from("x").loose_key())));
            assert!(!far.within.takes(class_name(Text::from("y").loose_key())));
        }
        assert!(!asks_for_scope(&of(":scope > a:has(b), :not(:scope)")));
        assert!(asks_for_scope(&of("a:not(:has(:is(:scope)))")));
    }
    #[test]
    fn a_question_is_kept_with_whom_its_answer_matters_to() {
        let m = speaks("a:hover, li:first-child b, ul:has(:hover) i");
        assert_eq!(m.asked.len(), 3);
        let hover = m.asked.values().find(|a| matches!(a.0, Part::State(..)));
        assert!(hover.is_some_and(|h| h.1.own && h.1.far().is_none()));
    }
}
