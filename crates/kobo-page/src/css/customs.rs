//! The custom properties of an element.
//!
//! Pages give hundreds of them to the outermost element, and all others take
//! them over. So a set holds only what is said at one element, and leads to
//! the one further out for all the rest.

use super::fill::Look;
use super::registry::{Is, Registered};
use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::rc::Rc;

/// Properties that were given a type, in the order in which they came.
#[derive(Default, Debug, PartialEq)]
pub struct Known {
    pub list: Vec<Registered>,
    /// The place of each in the list.
    at: HashMap<Rc<str>, usize>,
    /// What each starts with, read by its type.
    starts: Vec<Option<Rc<str>>>,
    /// The marks of what they start with, see [`Customs::marks`].
    marks: [u128; 2],
}
impl Known {
    /// `comes_to` says what a value is by its type.
    pub fn new(list: Vec<Registered>, comes_to: impl Fn(&str, Is) -> String) -> Known {
        let read = |r: &Registered| {
            let i = r.initial.as_ref()?;
            Some(match r.read(i).filter(|_| !r.is_open()) {
                Some((t, is)) => super::compute::addresses(&comes_to(&t, is), &r.base).into(),
                // White space that was written is something.
                None if i.trim().is_empty() => " ".into(),
                None => i.as_str().into(),
            })
        };
        let names = list.iter().enumerate();
        let mut known = Known {
            at: names.map(|(i, r)| (r.name.as_str().into(), i)).collect(),
            starts: list.iter().map(read).collect(),
            marks: [0; 2],
            list,
        };
        // Each name once, as only one of its types counts.
        for (name, &i) in &known.at {
            let sum = &mut known.marks[usize::from(!known.list[i].inherits)];
            *sum = sum.wrapping_add(mark(name, known.starts[i].as_deref()));
        }
        known
    }
    pub fn find(&self, name: &str) -> Option<&Registered> {
        self.at.get(name).map(|&i| &self.list[i])
    }
    pub fn start(&self, name: &str) -> Option<Rc<str>> {
        self.starts[*self.at.get(name)?].clone()
    }
    /// Whether an element that says nothing about it has what is further out.
    pub fn inherits(&self, name: &str) -> bool {
        self.find(name).is_none_or(|r| r.inherits)
    }
}

#[derive(Default, Debug)]
pub struct Customs {
    /// Said at this element. `None` is for one that has no value here,
    /// whatever is further out.
    own: HashMap<Rc<str>, Option<Rc<str>>>,
    up: Option<Rc<Customs>>,
    known: Rc<Known>,
    /// Those here and further out whose values have text from an attribute in
    /// them, see [`super::fill::Look::Told`]. Hardly any page has one.
    told: Option<Rc<HashSet<Rc<str>>>>,
    /// Some of its own are not taken over by what is within.
    stays: bool,
    /// The marks of all that have a value, added up: of those that what is
    /// within takes over, and of the others. Two sets say the same when these
    /// come to the same, so that hundreds of values need not be compared for
    /// each element.
    marks: [u128; 2],
}
/// A number for a property with this value. What it goes by is another one in
/// each run, so no page can choose values that are taken for each other.
fn mark(name: &str, value: Option<&str>) -> u128 {
    let Some(value) = value else { return 0 };
    thread_local! {
        static BY: [RandomState; 2] = [RandomState::new(), RandomState::new()];
    }
    BY.with(|by| {
        let [a, b] = by.each_ref().map(|s| s.hash_one((name, value)));
        u128::from(a) << 64 | u128::from(b)
    })
}
impl Customs {
    /// Those of an element that says nothing yet.
    pub fn within(up: Option<&Rc<Customs>>, known: &Rc<Known>) -> Customs {
        let mut c = Customs {
            own: HashMap::new(),
            up: up.cloned(),
            known: known.clone(),
            told: up.and_then(|u| u.told.clone()),
            stays: false,
            marks: [0; 2],
        };
        c.marks = match up {
            Some(u) if !same(&u.known, known) => {
                let mut sum = 0u128;
                for n in c.names() {
                    sum = sum.wrapping_add(mark(&n, c.get(&n).as_deref()));
                }
                [sum.wrapping_sub(known.marks[1]), known.marks[1]]
            }
            Some(u) => [u.marks[0], known.marks[1]],
            None => known.marks,
        };
        c
    }
    /// Those of an element in this one that says nothing at all.
    pub fn taken_over(self: &Rc<Customs>) -> Rc<Customs> {
        match self.stays {
            true => Rc::new(Customs::within(Some(self), &self.known)),
            false => self.clone(),
        }
    }
    /// What tells one set from another without a look at each value.
    pub fn marks(&self) -> [u128; 2] {
        self.marks
    }
    /// The same for a few of them.
    pub fn marks_of(&self, names: &[Rc<str>]) -> [u128; 2] {
        let each = names.iter().map(|n| mark(n, self.get(n).as_deref()));
        [each.fold(0, u128::wrapping_add), 0]
    }
    pub fn get(&self, name: &str) -> Option<Rc<str>> {
        if let Some(v) = self.own.get(name) {
            return v.clone();
        }
        if self.known.inherits(name) {
            let mut at = self.up.as_ref();
            while let Some(u) = at {
                if let Some(v) = u.own.get(name) {
                    return v.clone();
                }
                at = u.up.as_ref();
            }
        }
        self.known.start(name)
    }
    pub fn has_told(&self) -> bool {
        self.told.is_some()
    }
    pub fn is_told(&self, name: &str) -> bool {
        self.told.as_ref().is_some_and(|t| t.contains(name))
    }
    /// Says whether the value of one has text from an attribute in it.
    pub fn tell(&mut self, name: &Rc<str>, is: bool) {
        if is {
            Rc::make_mut(self.told.get_or_insert_default()).insert(name.clone());
        } else if self.is_told(name) {
            Rc::make_mut(self.told.get_or_insert_default()).remove(name);
        }
    }
    pub fn look(&self, name: &str) -> Look {
        match self.get(name) {
            Some(v) if self.is_told(name) => Look::Told(v),
            Some(v) => Look::Is(v),
            None => Look::Missing,
        }
    }
    pub fn set(&mut self, name: Rc<str>, value: Option<Rc<str>>) {
        let old = self.get(&name);
        if old == value {
            // Pages say hundreds of them again at element after element.
            return;
        }
        let stays = !self.known.inherits(&name);
        self.stays |= stays;
        let old = mark(&name, old.as_deref());
        let new = mark(&name, value.as_deref());
        let sum = &mut self.marks[usize::from(stays)];
        *sum = sum.wrapping_sub(old).wrapping_add(new);
        self.own.insert(name, value);
    }
    /// Puts it together with those further out that hold hardly more, so that
    /// the way to the outermost one stays short in a page of any depth.
    pub fn done(mut self) -> Rc<Customs> {
        if self.own.is_empty() {
            let up = self.up.as_ref();
            let is_as =
                |u: &&Rc<Customs>| !u.stays && u.told == self.told && same(&u.known, &self.known);
            if let Some(u) = up.filter(is_as) {
                return u.clone();
            }
        }
        while let Some(u) = self.up.take() {
            if u.up.is_none() || u.own.len() > 2 * self.own.len() {
                self.up = Some(u);
                break;
            }
            for (n, v) in &u.own {
                if self.known.inherits(n) && !self.own.contains_key(n) {
                    self.own.insert(n.clone(), v.clone());
                }
            }
            self.up = u.up.clone();
        }
        self.own.shrink_to_fit();
        Rc::new(self)
    }
    /// The names of all that have a value, in their order.
    pub fn names(&self) -> Vec<Rc<str>> {
        let mut all: BTreeSet<Rc<str>> = self.known.at.keys().cloned().collect();
        let mut at = Some(self);
        while let Some(c) = at {
            all.extend(c.own.keys().cloned());
            at = c.up.as_deref();
        }
        all.into_iter().filter(|n| self.get(n).is_some()).collect()
    }
}
/// Whether the same properties were given the same types.
fn same(a: &Rc<Known>, b: &Rc<Known>) -> bool {
    Rc::ptr_eq(a, b) || a == b
}
impl PartialEq for Customs {
    fn eq(&self, o: &Customs) -> bool {
        let sum = |c: &Customs| c.marks[0].wrapping_add(c.marks[1]);
        std::ptr::eq(self, o) || sum(self) == sum(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Rc<Known> {
        let one = |name: &str, inherits| Registered {
            name: name.into(),
            syntax: "*".into(),
            inherits,
            initial: Some("start".into()),
            base: "".into(),
        };
        let all = vec![one("--stays", false), one("--goes", true)];
        Rc::new(Known::new(all, |t, _| t.into()))
    }
    fn text(c: &Customs, n: &str) -> String {
        c.get(n).map_or("nothing".into(), |v| v.to_string())
    }
    #[test]
    fn what_is_not_said_comes_from_further_out_or_starts_anew() {
        let k = known();
        let mut a = Customs::within(None, &k);
        a.set("--a".into(), Some("1".into()));
        a.set("--stays".into(), Some("2".into()));
        a.set("--goes".into(), Some("3".into()));
        let a = a.done();
        let b = a.taken_over();
        assert_eq!(text(&b, "--a"), "1");
        assert_eq!(text(&b, "--stays"), "start");
        assert_eq!(text(&b, "--goes"), "3");
        assert_eq!(text(&b, "--other"), "nothing");
        // Nothing is left that stays, so the next one is the same.
        assert!(Rc::ptr_eq(&b, &b.taken_over()));
    }
    #[test]
    fn what_is_said_again_takes_no_room() {
        let k = known();
        let mut a = Customs::within(None, &k);
        a.set("--a".into(), Some("1".into()));
        let a = a.done();
        let mut b = Customs::within(Some(&a), &k);
        b.set("--a".into(), Some("1".into()));
        b.set("--b".into(), None);
        b.set("--stays".into(), Some("start".into()));
        assert!(Rc::ptr_eq(&b.done(), &a));
        let mut c = Customs::within(Some(&a), &k);
        c.set("--a".into(), Some("2".into()));
        c.set("--a".into(), Some("1".into()));
        c.set("--stays".into(), Some("3".into()));
        let c = c.done();
        assert_eq!(
            (text(&c, "--a"), text(&c, "--stays")),
            ("1".into(), "3".into())
        );
        // What stays with one is not for those within, whoever says it.
        let mut d = Customs::within(Some(&c), &k);
        d.set("--a".into(), Some("1".into()));
        assert_eq!(text(&d.done(), "--stays"), "start");
    }
    #[test]
    fn a_long_way_out_is_made_short() {
        let k = known();
        let mut at = Customs::within(None, &k);
        for i in 0..100 {
            at.set(format!("--n{i}").into(), Some("x".into()));
        }
        let mut at = at.done();
        for i in 0..1000 {
            let mut c = Customs::within(Some(&at), &k);
            c.set(format!("--m{}", i % 7).into(), Some(format!("{i}").into()));
            at = c.done();
        }
        assert_eq!(text(&at, "--m5"), "999");
        let far = std::iter::successors(Some(&at), |c| c.up.as_ref()).count();
        assert!(far < 8, "{far}");
        assert_eq!(at.names().len(), 109);
    }
    #[test]
    fn sets_are_equal_when_they_say_the_same() {
        let k = known();
        let mut a = Customs::within(None, &k);
        a.set("--a".into(), Some("1".into()));
        let a = a.done();
        let mut b = Customs::within(Some(&a), &k);
        b.set("--a".into(), Some("1".into()));
        let b = b.done();
        assert_eq!(*a, *b);
        let mut c = Customs::within(Some(&a), &k);
        c.set("--a".into(), None);
        assert_ne!(*a, *c.done());
    }
    #[test]
    fn the_marks_tell_the_same_as_all_values_one_by_one() {
        let k = known();
        let other = Rc::new(Known::new(vec![k.list[1].clone()], |t, _| t.into()));
        let names = ["--a", "--b", "--stays", "--goes"];
        let values = [None, Some("1"), Some("2"), Some("start")];
        let mut seed = 5u32;
        let mut pick = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize % n
        };
        let mut all = vec![Customs::within(None, &k).done()];
        for _ in 0..300 {
            let up = all[pick(all.len())].clone();
            let k = if pick(4) == 0 { &other } else { &k };
            let mut c = Customs::within(Some(&up), k);
            for _ in 0..pick(5) {
                c.set(names[pick(4)].into(), values[pick(4)].map(Rc::from));
            }
            all.push(c.done());
            all.push(all[all.len() - 1].taken_over());
        }
        let says = |c: &Customs| names.map(|n| c.get(n));
        for a in &all {
            for b in &all {
                assert_eq!(a == b, says(a) == says(b), "{a:?} {b:?}");
            }
        }
    }
}
