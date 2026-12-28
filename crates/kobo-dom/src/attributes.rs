//! The attributes of an element, in the order they came.

use crate::tree::written;
use crate::{Attribute, NodeId, Text};
use html5ever::{ns, LocalName, Namespace, QualName};
use std::collections::HashMap;
use std::ops::Deref;

/// Up to so many are looked through one by one, which is as quick as any other
/// way. Hardly an element has more.
const FEW: usize = 32;
/// So many may go before the places of the rest are written down anew.
const GONE: u32 = 1024;

#[derive(Clone, Debug)]
pub struct Attributes(Held);

/// The box keeps the usual kind as small as a plain list.
#[derive(Clone, Debug)]
enum Held {
    Few(Vec<Attribute>),
    Many(Box<Many>),
}
#[derive(Clone, Debug)]
struct Many {
    all: Vec<Attribute>,
    places: Places,
}

/// Where the attributes are, by name. What goes moves all behind it one place
/// to the front, so each is at its number or up to `gone` places before it.
#[derive(Clone, Debug, Default)]
struct Places {
    by_name: HashMap<(Namespace, LocalName), u32>,
    /// The first with a name as it is written, prefix and all, of those that
    /// have a prefix or a namespace. Few pages have any.
    written: HashMap<LocalName, u32>,
    gone: u32,
    /// One of the names is there twice, and only the first is known.
    doubled: bool,
}
impl Places {
    fn of(all: &[Attribute]) -> Places {
        let mut places = Places {
            by_name: HashMap::with_capacity(all.len()),
            ..Places::default()
        };
        for (i, a) in all.iter().enumerate() {
            places.add(&a.name, i);
        }
        places
    }
    fn add(&mut self, name: &QualName, at: usize) {
        let at = at as u32;
        let full = (name.ns.clone(), name.local.clone());
        self.doubled |= *self.by_name.entry(full).or_insert(at) != at;
        if !is_plain(name) {
            let written = LocalName::from(written(name));
            self.doubled |= *self.written.entry(written).or_insert(at) != at;
        }
    }
}
fn is_plain(name: &QualName) -> bool {
    name.prefix.is_none() && name.ns.is_empty()
}
/// Whether a name is written like this with its prefix.
fn is_written(name: &QualName, text: &str) -> bool {
    match &name.prefix {
        None => *name.local == *text,
        Some(p) => text
            .split_once(':')
            .is_some_and(|(x, y)| x == &**p && y == &*name.local),
    }
}

impl Default for Attributes {
    fn default() -> Self {
        Attributes::new()
    }
}
impl Deref for Attributes {
    type Target = [Attribute];
    #[inline]
    fn deref(&self) -> &[Attribute] {
        match &self.0 {
            Held::Few(all) => all,
            Held::Many(m) => &m.all,
        }
    }
}
impl<'a> IntoIterator for &'a Attributes {
    type Item = &'a Attribute;
    type IntoIter = std::slice::Iter<'a, Attribute>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl IntoIterator for Attributes {
    type Item = Attribute;
    type IntoIter = std::vec::IntoIter<Attribute>;
    fn into_iter(self) -> Self::IntoIter {
        match self.0 {
            Held::Few(all) => all.into_iter(),
            Held::Many(m) => m.all.into_iter(),
        }
    }
}
impl From<Vec<Attribute>> for Attributes {
    fn from(all: Vec<Attribute>) -> Self {
        Attributes(if all.len() > FEW {
            let places = Places::of(&all);
            Held::Many(Box::new(Many { all, places }))
        } else {
            Held::Few(all)
        })
    }
}
impl FromIterator<Attribute> for Attributes {
    fn from_iter<I: IntoIterator<Item = Attribute>>(all: I) -> Self {
        Vec::from_iter(all).into()
    }
}

impl Attributes {
    pub const fn new() -> Attributes {
        Attributes(Held::Few(Vec::new()))
    }
    /// Where the attribute with this namespace and local name is.
    #[inline]
    pub fn place(&self, ns: &Namespace, local: &LocalName) -> Option<usize> {
        match &self.0 {
            Held::Few(all) => all
                .iter()
                .position(|a| a.name.local == *local && a.name.ns == *ns),
            Held::Many(m) => m.place(ns, local),
        }
    }
    /// Where the first attribute is whose name is written like this.
    pub fn place_written(&self, name: &str) -> Option<usize> {
        match &self.0 {
            Held::Few(all) => all.iter().position(|a| is_written(&a.name, name)),
            Held::Many(m) => {
                let name = LocalName::from(name);
                let plain = m.place(&ns!(), &name);
                let other = m.places.written.get(&name);
                let other = other.and_then(|&at| m.back(at, |a| is_written(&a.name, &name)));
                plain.into_iter().chain(other).min()
            }
        }
    }
    /// Where the attribute is that this `Attr` node, of this name, stands for.
    pub fn place_of(&self, node: NodeId, name: &QualName) -> Option<usize> {
        let at = self.place(&name.ns, &name.local)?;
        if self[at].node == Some(node) {
            return Some(at);
        }
        self.iter().position(|a| a.node == Some(node))
    }
    pub fn push(&mut self, a: Attribute) {
        match &mut self.0 {
            Held::Few(all) => {
                all.push(a);
                if all.len() > FEW {
                    *self = std::mem::take(all).into();
                }
            }
            Held::Many(m) => {
                m.places.add(&a.name, m.all.len());
                m.all.push(a);
            }
        }
    }
    pub fn remove(&mut self, at: usize) -> Attribute {
        match &mut self.0 {
            Held::Few(all) => all.remove(at),
            Held::Many(m) => {
                let a = m.all.remove(at);
                if m.all.len() <= FEW / 2 {
                    self.0 = Held::Few(std::mem::take(&mut m.all));
                    return a;
                }
                m.places.gone += 1;
                if m.places.gone > GONE || m.places.doubled {
                    m.places = Places::of(&m.all);
                    return a;
                }
                if !is_plain(&a.name) {
                    m.places.written.remove(&LocalName::from(written(&a.name)));
                }
                m.places
                    .by_name
                    .remove(&(a.name.ns.clone(), a.name.local.clone()));
                a
            }
        }
    }
    /// Puts another attribute in the place of one.
    pub fn replace(&mut self, at: usize, a: Attribute) -> Attribute {
        let is_other = self[at].name != a.name;
        let old = std::mem::replace(&mut self.all_mut()[at], a);
        if let (Held::Many(m), true) = (&mut self.0, is_other) {
            m.places = Places::of(&m.all);
        }
        old
    }
    pub fn value_mut(&mut self, at: usize) -> &mut Text {
        &mut self.all_mut()[at].value
    }
    pub fn set_node(&mut self, at: usize, node: NodeId) {
        self.all_mut()[at].node = Some(node);
    }
    /// Copies of attributes have `Attr` nodes of their own.
    pub(crate) fn forget_nodes(&mut self) {
        self.all_mut().iter_mut().for_each(|a| a.node = None);
    }
    /// For what changes no name.
    fn all_mut(&mut self) -> &mut [Attribute] {
        match &mut self.0 {
            Held::Few(all) => all,
            Held::Many(m) => &mut m.all,
        }
    }
}
impl Many {
    fn place(&self, ns: &Namespace, local: &LocalName) -> Option<usize> {
        // The pair has to be owned to be looked up; both are numbers, mostly.
        let at = *self.places.by_name.get(&(ns.clone(), local.clone()))?;
        self.back(at, |a| a.name.local == *local && a.name.ns == *ns)
    }
    /// The one meant by a number that was right when it was written down.
    fn back(&self, at: u32, is: impl Fn(&Attribute) -> bool) -> Option<usize> {
        let last = (at as usize).min(self.all.len().checked_sub(1)?);
        let first = (at.saturating_sub(self.places.gone)) as usize;
        (first..=last).rev().find(|&i| is(&self.all[i]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{plain_name, prefixed};

    fn named(name: QualName) -> Attribute {
        Attribute {
            name,
            value: Text::new(),
            node: None,
        }
    }
    fn plain(name: &str) -> Attribute {
        named(plain_name(LocalName::from(name)))
    }
    /// Every place agrees with what a look at one after the other finds.
    fn check(all: &Attributes) {
        for a in all {
            let is = |b: &&Attribute| b.name.ns == a.name.ns && b.name.local == a.name.local;
            let first = all.iter().position(|b| is(&b));
            assert_eq!(all.place(&a.name.ns, &a.name.local), first);
            let name = written(&a.name);
            let first = all.iter().position(|b| is_written(&b.name, &name));
            assert_eq!(all.place_written(&name), first, "{name}");
        }
    }

    #[test]
    fn elements_are_no_larger_for_what_is_kept_of_many_attributes() {
        let plain = std::mem::size_of::<Vec<Attribute>>();
        assert_eq!(std::mem::size_of::<Attributes>(), plain);
    }
    #[test]
    fn many_attributes_are_found_after_others_came_and_went() {
        let mut all = Attributes::new();
        for i in 0..1500 {
            all.push(plain(&format!("a{i}")));
            if i % 100 == 7 {
                let ns = Namespace::from("urn:x");
                all.push(named(prefixed(Some("x"), ns, &format!("a{i}"))));
            }
            if i == 20 || i == 33 || i == 40 {
                check(&all);
            }
        }
        check(&all);
        // Taken from the front, the middle and the end.
        for i in 0..1300 {
            let at = [0, all.len() / 2, all.len() - 1][i % 3];
            let gone = all.remove(at).name;
            assert_eq!(all.place(&gone.ns, &gone.local), None);
            if i % 97 == 0 {
                check(&all);
                all.push(named(gone));
                check(&all);
            }
        }
        assert!(matches!(all.0, Held::Many(_)));
        while all.len() > 1 {
            all.remove(1);
            check(&all);
        }
        assert!(matches!(all.0, Held::Few(_)));
    }
    #[test]
    fn of_two_names_written_alike_the_first_counts_until_it_goes() {
        let mut all: Attributes = (0..40).map(|i| plain(&format!("a{i}"))).collect();
        let one = |ns: &str| named(prefixed(Some("x"), Namespace::from(ns), "y"));
        all.push(one("urn:1"));
        all.push(plain("x:y"));
        all.push(one("urn:2"));
        check(&all);
        assert_eq!(all.place_written("x:y"), Some(40));
        all.remove(40);
        check(&all);
        assert_eq!(all.place_written("x:y"), Some(40));
        all.remove(40);
        check(&all);
        assert_eq!(
            all[all.place_written("x:y").expect("there is one left")]
                .name
                .ns,
            *"urn:2"
        );
        let mut other = plain("z");
        other.name.ns = Namespace::from("urn:3");
        all.replace(3, other);
        check(&all);
        assert_eq!(all.place_written("a3"), None);
        assert_eq!(all.place_written("z"), Some(3));
    }
}
