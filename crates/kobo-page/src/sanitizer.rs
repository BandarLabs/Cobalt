//! What `setHTML` and its relatives leave out of the markup they are given.
//!
//! A [`Config`] says it: which elements, attributes, comments and instructions
//! get through. A script writes one as a plain object, or keeps one in a
//! `Sanitizer` and changes it there. One that contradicts itself, or names a
//! thing twice, is refused, because it was surely meant in another way.
//!
//! The methods without `Unsafe` in their names promise that no script comes out
//! of the markup. So for them a config is copied and everything that could run
//! one is taken out of the copy, whatever the script has allowed. The parser
//! then asks the copy about every element before it stands anywhere, and about
//! every attribute before there is an element that has it.

mod object;
mod usual;

use crate::conv;
use crate::page::{page, Part};
use kobo_dom::stream::{Filter, Kept};
use kobo_dom::{Attribute, Data, LocalName, Namespace, QualName, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

pub use object::{install, new_sanitizer};

const HTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";
const MATH: &str = "http://www.w3.org/1998/Math/MathML";
const XLINK: &str = "http://www.w3.org/1999/xlink";

/// A namespace and a name in it. No namespace is the empty one.
type Name = (Namespace, LocalName);
type Names = HashSet<Name>;

/// Either all that gets through, or all that does not.
#[derive(Clone, Debug, PartialEq, Eq)]
enum List<T: Eq + Hash> {
    Only(HashSet<T>),
    Without(HashSet<T>),
}
/// What one element may have, beside or instead of what all may have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Allowed {
    only: Option<Names>,
    without: Option<Names>,
}
#[derive(Clone, Debug)]
enum Elements {
    Only(HashMap<Name, Allowed>),
    Without(Names),
}
#[derive(Clone, Debug)]
pub struct Config {
    elements: Elements,
    /// Elements that go while what is in them stays. A script can see whether
    /// it ever gave this list.
    unwrap: Option<Names>,
    attributes: List<Name>,
    instructions: List<LocalName>,
    comments: bool,
    /// Whether all `data-` attributes get through. Only a list of what gets
    /// through can be made longer that way.
    data: Option<bool>,
    /// Whether an address may be a script.
    script_urls: bool,
}

// ---- What scripts hand in ----

/// An element that a config lists: its name, and the two lists it may have.
type Listed = (Name, Option<Vec<Name>>, Option<Vec<Name>>);

/// A config as a script wrote it, with nothing filled in or looked at.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    elements: Option<Vec<Listed>>,
    remove: Option<Vec<Name>>,
    unwrap: Option<Vec<Name>>,
    instructions: Option<Vec<LocalName>>,
    remove_instructions: Option<Vec<LocalName>>,
    attributes: Option<Vec<Name>>,
    remove_attributes: Option<Vec<Name>>,
    comments: Option<bool>,
    data: Option<bool>,
    script_urls: Option<bool>,
}
impl Raw {
    fn is_empty(&self) -> bool {
        let lists = [
            &self.remove,
            &self.unwrap,
            &self.attributes,
            &self.remove_attributes,
        ];
        lists.iter().all(|l| l.is_none())
            && self.elements.is_none()
            && self.instructions.is_none()
            && self.remove_instructions.is_none()
            && [self.comments, self.data, self.script_urls] == [None; 3]
    }
}

fn atom(t: &Text) -> LocalName {
    LocalName::from(t.to_str())
}
/// A name given as text, or as an object that may say a namespace.
fn name(vm: &mut Vm, v: Value, usual_ns: &str) -> Res<Name> {
    if !v.is_object() && !v.is_nullish() {
        return Ok((Namespace::from(usual_ns), atom(&conv::text(vm, v)?)));
    }
    let Some(local) = conv::member(vm, v, "name")? else {
        return Err(vm.type_error("The name is missing."));
    };
    let local = atom(&conv::text(vm, local)?);
    let ns = match conv::member(vm, v, "namespace")? {
        Some(ns) => conv::text_or_null(vm, ns)?.unwrap_or_default().to_str(),
        None => usual_ns.into(),
    };
    Ok((Namespace::from(ns), local))
}
fn target(vm: &mut Vm, v: Value) -> Res<LocalName> {
    let v = match v.is_object() || v.is_nullish() {
        true => conv::member(vm, v, "target")?,
        false => Some(v),
    };
    match v {
        Some(t) => Ok(atom(&conv::text(vm, t)?)),
        None => Err(vm.type_error("The target is missing.")),
    }
}
fn listed(vm: &mut Vm, v: Value) -> Res<Listed> {
    let name = name(vm, v, HTML)?;
    if !v.is_object() {
        return Ok((name, None, None));
    }
    let only = names(vm, v, "attributes", "")?;
    Ok((name, only, names(vm, v, "removeAttributes", "")?))
}
fn list<T>(
    vm: &mut Vm,
    dict: Value,
    key: &str,
    mut one: impl FnMut(&mut Vm, Value) -> Res<T>,
) -> Res<Option<Vec<T>>> {
    let Some(v) = conv::member(vm, dict, key)? else {
        return Ok(None);
    };
    vm.root(v);
    let mut all = Vec::new();
    conv::each(vm, v, |vm, v| {
        all.push(one(vm, v)?);
        Ok(())
    })?;
    Ok(Some(all))
}
fn names(vm: &mut Vm, dict: Value, key: &str, usual_ns: &str) -> Res<Option<Vec<Name>>> {
    list(vm, dict, key, |vm, v| name(vm, v, usual_ns))
}
fn flag_of(vm: &mut Vm, v: Value) -> Res<bool> {
    Ok(vm.truthy(v))
}
fn flag(vm: &mut Vm, dict: Value, key: &str) -> Res<Option<bool>> {
    Ok(conv::member(vm, dict, key)?.map(|v| vm.truthy(v)))
}
impl Raw {
    /// Members of a dictionary are read in the order of the alphabet.
    fn read(vm: &mut Vm, v: Value) -> Res<Raw> {
        Ok(Raw {
            attributes: names(vm, v, "attributes", "")?,
            comments: flag(vm, v, "comments")?,
            data: flag(vm, v, "dataAttributes")?,
            elements: list(vm, v, "elements", listed)?,
            script_urls: flag(vm, v, "javascriptURLs")?,
            instructions: list(vm, v, "processingInstructions", target)?,
            remove_attributes: names(vm, v, "removeAttributes", "")?,
            remove: names(vm, v, "removeElements", HTML)?,
            remove_instructions: list(vm, v, "removeProcessingInstructions", target)?,
            unwrap: names(vm, v, "replaceWithChildrenElements", HTML)?,
        })
    }
}

/// What a script can give where a sanitizer is wanted.
#[derive(Clone, Debug)]
pub enum Given {
    /// `"default"`, or nothing where something has to be left out.
    Usual,
    Raw(Box<Raw>),
    /// What a `Sanitizer` held when it was given.
    Made(Box<Config>),
}
impl Given {
    fn read(vm: &mut Vm, v: Value) -> Res<Given> {
        if let Some(c) = object::config_of(vm, v) {
            return Ok(Given::Made(Box::new(c)));
        }
        Given::plain(vm, v)
    }
    /// The same where a `Sanitizer` is not taken for one.
    fn plain(vm: &mut Vm, v: Value) -> Res<Given> {
        if v.is_object() || v.is_nullish() {
            return Ok(Given::Raw(Box::new(Raw::read(vm, v)?)));
        }
        if conv::text(vm, v)?.eq_str("default") {
            return Ok(Given::Usual);
        }
        Err(vm.type_error("There is no sanitizer of this name."))
    }
    /// The config that is meant. What it does not speak of gets through only if
    /// `permissive`.
    pub fn config(self, vm: &mut Vm, permissive: bool) -> Res<Config> {
        match self {
            Given::Usual => Ok(usual::config()),
            Given::Made(c) => Ok(*c),
            Given::Raw(raw) => Config::new(*raw, permissive)
                .map_err(|why| vm.type_error(&format!("The sanitizer is not valid: {why}"))),
        }
    }
}

/// The options of the methods that read markup.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub sanitizer: Option<Given>,
    /// Whether scripts in the markup run once it is in its place.
    pub run: bool,
}
impl Options {
    /// `may_run` is for the methods that have `runScripts` at all.
    pub fn read(vm: &mut Vm, v: Value, may_run: bool) -> Res<Options> {
        if !v.is_nullish() && !v.is_object() {
            return Err(vm.type_error("The options are not an object."));
        }
        Ok(Options {
            run: may_run && conv::member_bool(vm, v, "runScripts", false)?,
            sanitizer: match conv::member(vm, v, "sanitizer")? {
                Some(v) => {
                    vm.root(v);
                    Some(Given::read(vm, v)?)
                }
                None => None,
            },
        })
    }
    /// Whether they ask for no more than what happens without any.
    pub fn say_nothing(&self) -> bool {
        let empty = match &self.sanitizer {
            Some(Given::Raw(r)) => r.is_empty(),
            Some(_) => false,
            None => true,
        };
        empty && !self.run
    }
    /// The same with a config of their own, which nobody can change any more.
    pub fn settled(self, vm: &mut Vm) -> Res<Options> {
        let sanitizer = match self.sanitizer {
            Some(g) => Some(Given::Made(Box::new(g.config(vm, true)?))),
            None => None,
        };
        Ok(Options { sanitizer, ..self })
    }
    /// The filter for the parser. `None` when everything is to stay as it is,
    /// which is never so where it has to be `safe`.
    pub fn rules(self, vm: &mut Vm, safe: bool) -> Res<Option<Rules>> {
        let given = match self.sanitizer {
            Some(g) => g,
            None if safe => Given::Usual,
            None => return Ok(None),
        };
        if matches!(given, Given::Usual) {
            // What goes by default is safe, and pages ask for it again and
            // again.
            let kept = &mut page(vm).part::<Usual>().0;
            let rules = kept.get_or_insert_with(|| {
                let mut c = usual::config();
                c.remove_unsafe();
                Rc::new(c)
            });
            return Ok(Some(Rules(rules.clone())));
        }
        let mut config = given.config(vm, !safe)?;
        if safe {
            config.remove_unsafe();
        }
        Ok(Some(Rules(Rc::new(config))))
    }
}
/// The usual rules, once somebody has asked for them.
#[derive(Default)]
struct Usual(Option<Rc<Config>>);
impl Part for Usual {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---- Configs ----

/// A set of what is in a list, if nothing is in it twice.
fn once<T: Eq + Hash>(all: Vec<T>) -> Result<HashSet<T>, &'static str> {
    let count = all.len();
    let set: HashSet<T> = all.into_iter().collect();
    match set.len() == count {
        true => Ok(set),
        false => Err("a list names something twice"),
    }
}
fn is_data((ns, local): &Name) -> bool {
    ns.is_empty() && local.starts_with("data-")
}
fn meet(a: &Names, b: &Names) -> bool {
    let (few, many) = if a.len() < b.len() { (a, b) } else { (b, a) };
    few.iter().any(|n| many.contains(n))
}
impl<T: Eq + Hash> List<T> {
    fn new(
        only: Option<Vec<T>>,
        without: Option<Vec<T>>,
        permissive: bool,
    ) -> Result<List<T>, &'static str> {
        match (only, without) {
            (Some(_), Some(_)) => Err("it says both what stays and what goes"),
            (Some(only), None) => once(only).map(List::Only),
            (None, Some(without)) => once(without).map(List::Without),
            (None, None) if permissive => Ok(List::Without(HashSet::new())),
            (None, None) => Ok(List::Only(HashSet::new())),
        }
    }
    fn lets(&self, x: &T) -> bool {
        match self {
            List::Only(all) => all.contains(x),
            List::Without(all) => !all.contains(x),
        }
    }
    /// Changes what becomes of something. False if that was so already.
    fn set(&mut self, x: T, lets: bool) -> bool {
        match (self, lets) {
            (List::Only(all), true) | (List::Without(all), false) => all.insert(x),
            (List::Only(all), false) | (List::Without(all), true) => all.remove(&x),
        }
    }
}
impl Allowed {
    fn new(only: Option<Names>, without: Option<Names>) -> Allowed {
        let without = match (&only, without) {
            (None, None) => Some(Names::new()),
            (_, w) => w,
        };
        Allowed { only, without }
    }
}

impl Config {
    fn new(raw: Raw, permissive: bool) -> Result<Config, &'static str> {
        // Of these two, neither is as good as an empty list of what goes.
        let attributes = List::new(raw.attributes, raw.remove_attributes, true)?;
        let elements = match (raw.elements, raw.remove) {
            (Some(_), Some(_)) => return Err("it says both what stays and what goes"),
            (Some(all), None) => {
                let count = all.len();
                let mut elements = HashMap::with_capacity(count);
                for (name, only, without) in all {
                    let only = only.map(once).transpose()?;
                    let without = without.map(once).transpose()?;
                    elements.insert(name, Allowed::new(only, without));
                }
                if elements.len() < count {
                    return Err("a list names something twice");
                }
                Elements::Only(elements)
            }
            (None, remove) => Elements::Without(once(remove.unwrap_or_default())?),
        };
        let data = match attributes {
            List::Only(_) => Some(raw.data.unwrap_or(permissive)),
            List::Without(_) => raw.data,
        };
        let c = Config {
            elements,
            unwrap: raw.unwrap.map(once).transpose()?,
            attributes,
            instructions: List::new(raw.instructions, raw.remove_instructions, permissive)?,
            comments: raw.comments.unwrap_or(permissive),
            data,
            script_urls: raw.script_urls.unwrap_or(permissive),
        };
        c.check().map(|()| c)
    }
    /// Refuses a config whose lists contradict one another.
    fn check(&self) -> Result<(), &'static str> {
        const TWICE: &str = "two lists speak of the same thing";
        for n in self.unwrap.iter().flatten() {
            if usual::stays_whole(n) {
                return Err("this element cannot be replaced by what is in it");
            }
            let is_listed = match &self.elements {
                Elements::Only(all) => all.contains_key(n),
                Elements::Without(all) => all.contains(n),
            };
            if is_listed {
                return Err(TWICE);
            }
        }
        let own = match &self.elements {
            Elements::Only(all) => all.values().collect(),
            Elements::Without(_) => Vec::new(),
        };
        let all_data = self.data == Some(true);
        match &self.attributes {
            List::Only(all) => {
                if all_data && all.iter().any(is_data) {
                    return Err(TWICE);
                }
                for e in own {
                    if let Some(only) = &e.only {
                        if meet(all, only) || (all_data && only.iter().any(is_data)) {
                            return Err(TWICE);
                        }
                    }
                    if e.without.iter().flatten().any(|n| !all.contains(n)) {
                        return Err("an element is denied what no element may have");
                    }
                }
            }
            List::Without(all) => {
                if self.data.is_some() {
                    return Err("data attributes need a list of what stays");
                }
                for e in own {
                    if e.only.is_some() && e.without.is_some() {
                        return Err("an element says both what stays and what goes");
                    }
                    if [&e.only, &e.without]
                        .into_iter()
                        .flatten()
                        .any(|l| meet(all, l))
                    {
                        return Err(TWICE);
                    }
                }
            }
        }
        Ok(())
    }

    // Each of these keeps the config free of contradictions, and says whether
    // it has changed anything.

    fn not_unwrapped(&mut self, n: &Name) -> bool {
        self.unwrap.as_mut().is_some_and(|all| all.remove(n))
    }
    fn allow_element(&mut self, (name, only, without): Listed) -> bool {
        let set = |l: Option<Vec<Name>>| l.map(|l| l.into_iter().collect::<Names>());
        let mut new = Allowed::new(set(only), set(without));
        let Elements::Only(elements) = &mut self.elements else {
            if new.only.is_some() || new.without.as_ref().is_some_and(|w| !w.is_empty()) {
                return false;
            }
            let mut changed = self.not_unwrapped(&name);
            if let Elements::Without(all) = &mut self.elements {
                changed |= all.remove(&name);
            }
            return changed;
        };
        match &self.attributes {
            List::Only(all) => {
                let data = self.data == Some(true);
                if let Some(only) = &mut new.only {
                    only.retain(|n| !all.contains(n) && !(data && is_data(n)));
                }
                if let Some(without) = &mut new.without {
                    without.retain(|n| all.contains(n));
                }
            }
            List::Without(all) => {
                if let Some(only) = &mut new.only {
                    let without = new.without.take().unwrap_or_default();
                    only.retain(|n| !without.contains(n) && !all.contains(n));
                }
                if let Some(without) = &mut new.without {
                    without.retain(|n| !all.contains(n));
                }
            }
        }
        let same = elements.get(&name) == Some(&new);
        if !same {
            elements.insert(name.clone(), new);
        }
        self.not_unwrapped(&name) || !same
    }
    fn remove_element(&mut self, n: Name) -> bool {
        let unwrapped = self.not_unwrapped(&n);
        let changed = match &mut self.elements {
            Elements::Only(all) => all.remove(&n).is_some(),
            Elements::Without(all) => all.insert(n),
        };
        changed || unwrapped
    }
    fn unwrap_element(&mut self, n: Name) -> bool {
        if usual::stays_whole(&n) {
            return false;
        }
        let changed = match &mut self.elements {
            Elements::Only(all) => all.remove(&n).is_some(),
            Elements::Without(all) => all.remove(&n),
        };
        self.unwrap.get_or_insert_default().insert(n) || changed
    }
    /// The lists that single elements have.
    fn own_lists(&mut self) -> impl Iterator<Item = &mut Allowed> {
        let own = match &mut self.elements {
            Elements::Only(all) => Some(all.values_mut()),
            Elements::Without(_) => None,
        };
        own.into_iter().flatten()
    }
    fn allow_attribute(&mut self, n: Name) -> bool {
        let is_only = matches!(self.attributes, List::Only(_));
        if is_only && self.data == Some(true) && is_data(&n) {
            return false;
        }
        if !self.attributes.set(n.clone(), true) {
            return false;
        }
        if is_only {
            for only in self.own_lists().filter_map(|e| e.only.as_mut()) {
                only.remove(&n);
            }
        }
        true
    }
    fn remove_attributes(&mut self, gone: &[Name]) -> bool {
        let mut changed = false;
        for n in gone {
            changed |= self.attributes.set(n.clone(), false);
        }
        let counts = matches!(self.attributes, List::Only(_));
        for e in self.own_lists() {
            for list in [&mut e.only, &mut e.without].into_iter().flatten() {
                let before = list.len();
                // Most have a few of their own, and what goes may be all there
                // is of handlers.
                if before < gone.len() {
                    list.retain(|n| !gone.contains(n));
                } else {
                    gone.iter().for_each(|n| _ = list.remove(n));
                }
                changed |= counts && list.len() < before;
            }
        }
        changed
    }
    fn set_data(&mut self, allow: bool) -> bool {
        let List::Only(all) = &mut self.attributes else {
            return false;
        };
        if self.data == Some(allow) {
            return false;
        }
        self.data = Some(allow);
        if allow {
            all.retain(|n| !is_data(n));
            for only in self.own_lists().filter_map(|e| e.only.as_mut()) {
                only.retain(|n| !is_data(n));
            }
        }
        true
    }
    /// Takes out all that could run a script.
    pub fn remove_unsafe(&mut self) -> bool {
        let mut changed = false;
        for n in usual::unsafe_elements() {
            changed |= self.remove_element(n);
        }
        changed |= self.remove_attributes(&usual::handlers());
        changed | std::mem::take(&mut self.script_urls)
    }
}

// ---- Judging ----

/// A config that nobody changes any more, for the parser to ask.
#[derive(Clone, Debug)]
pub struct Rules(Rc<Config>);
impl Rules {
    /// The same rules, or none, without all that could run a script.
    pub fn safe_within(around: Option<&Rules>) -> Rules {
        let mut c = match around {
            Some(r) => (*r.0).clone(),
            None => Config::new(Raw::default(), true).expect("nothing contradicts itself"),
        };
        c.remove_unsafe();
        Rules(Rc::new(c))
    }
}

impl Rules {
    /// Lets all through that cannot run a script, whoever reads it later.
    pub fn harmless(vm: &mut Vm) -> Res<Rules> {
        let mut config = Given::Raw(Box::default()).config(vm, true)?;
        config.remove_unsafe();
        // What is in it is markup to one reader and text to another.
        config.remove_element((Namespace::from(HTML), LocalName::from("noscript")));
        Ok(Rules(Rc::new(config)))
    }
}

impl Filter for Rules {
    fn node(&self, data: &Data) -> Kept {
        let c = &*self.0;
        let keeps = match data {
            Data::Comment(_) => c.comments,
            Data::Instruction(b) => c.instructions.lets(&atom(&b.0)),
            Data::Element(e) => {
                let name = (e.name.ns.clone(), e.name.local.clone());
                if c.unwrap.as_ref().is_some_and(|all| all.contains(&name)) {
                    return Kept::Children;
                }
                match &c.elements {
                    Elements::Only(all) => all.contains_key(&name),
                    Elements::Without(all) => !all.contains(&name),
                }
            }
            _ => true,
        };
        if keeps {
            Kept::Whole
        } else {
            Kept::Nothing
        }
    }
    fn attribute(&self, tag: &QualName, a: &Attribute) -> bool {
        let c = &*self.0;
        let name = (a.name.ns.clone(), a.name.local.clone());
        let own = match &c.elements {
            Elements::Only(all) => all.get(&(tag.ns.clone(), tag.local.clone())),
            Elements::Without(_) => None,
        };
        let has = |l: &Option<Names>| l.as_ref().map(|l| l.contains(&name));
        let (only, without) = own.map_or((None, None), |e| (has(&e.only), has(&e.without)));
        if without == Some(true) {
            return false;
        }
        let keeps = match &c.attributes {
            List::Only(all) => {
                all.contains(&name)
                    || only == Some(true)
                    || (c.data == Some(true) && is_data(&name))
            }
            List::Without(all) => only.unwrap_or(true) && !all.contains(&name),
        };
        keeps && (c.script_urls || !leads_to_script(tag, a))
    }
}
/// Whether following an address in this attribute would run a script, or the
/// attribute is one that lets an animation write such an address elsewhere.
fn leads_to_script(tag: &QualName, a: &Attribute) -> bool {
    let (ns, local) = (&*a.name.ns, &*a.name.local);
    let linked = local == "href" && (ns.is_empty() || ns == XLINK);
    let leads = match (&*tag.ns, &*tag.local) {
        (HTML, "a" | "area") => ns.is_empty() && local == "href",
        (HTML, "button" | "input") => ns.is_empty() && local == "formaction",
        (HTML, "form") => ns.is_empty() && local == "action",
        (SVG, "a") => linked,
        (SVG, "animate" | "animateTransform" | "set") => {
            let is_target = ns.is_empty() && local == "attributeName";
            return is_target && (a.value.eq_str("href") || a.value.eq_str("xlink:href"));
        }
        (MATH, _) => linked,
        _ => false,
    };
    leads && is_script_url(&a.value)
}
/// Whether an address is a script, as whoever follows it would see it: spaces
/// before it do not count, and neither do line ends and tabs anywhere.
fn is_script_url(t: &Text) -> bool {
    let mut left = t
        .units()
        .skip_while(|u| *u <= 32)
        .filter(|u| !matches!(u, 9 | 10 | 13));
    let same = |c: u8| left.next().is_some_and(|u| (u | 32) == u16::from(c));
    b"javascript".iter().copied().all(same) && left.next() == Some(u16::from(b':'))
}

#[cfg(test)]
mod tests;
