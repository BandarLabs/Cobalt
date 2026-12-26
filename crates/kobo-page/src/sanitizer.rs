//! What `setHTML` and its relatives leave out of the markup they are given.

use crate::conv;
use crate::page::page;
use kobo_dom::stream::Kept;
use kobo_dom::{local_name, ns, Change, Data, Dom, LocalName, Namespace, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::collections::HashSet;

type Name = (Text, Text);
const HTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";

#[derive(Default)]
struct Named {
    name: Name,
    only: Option<Vec<Name>>,
    without: Vec<Name>,
}
/// The dictionary a script gives. What is missing is `None`.
#[derive(Default)]
pub struct Config {
    elements: Option<Vec<Named>>,
    remove: Vec<Name>,
    unwrap: Vec<Name>,
    targets: Option<Vec<Text>>,
    remove_targets: Vec<Text>,
    attributes: Option<Vec<Name>>,
    remove_attributes: Vec<Name>,
    comments: bool,
    data: bool,
    instructions: bool,
    /// Nothing that runs a script gets through, whatever the rest says.
    safe: bool,
    /// The list that holds when a script names none.
    usual: bool,
}

/// What `setHTML` lets through when a script does not say.
const USUAL: &[&str] = &[
    "html",
    "head",
    "title",
    "body",
    "article",
    "section",
    "nav",
    "aside",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hgroup",
    "header",
    "footer",
    "address",
    "p",
    "hr",
    "pre",
    "blockquote",
    "ol",
    "ul",
    "menu",
    "li",
    "dl",
    "dt",
    "dd",
    "figure",
    "figcaption",
    "main",
    "search",
    "div",
    "a",
    "em",
    "strong",
    "small",
    "s",
    "cite",
    "q",
    "dfn",
    "abbr",
    "ruby",
    "rt",
    "rp",
    "data",
    "time",
    "code",
    "var",
    "samp",
    "kbd",
    "sub",
    "sup",
    "i",
    "b",
    "u",
    "mark",
    "bdi",
    "bdo",
    "span",
    "br",
    "wbr",
    "ins",
    "del",
    "table",
    "caption",
    "colgroup",
    "col",
    "tbody",
    "thead",
    "tfoot",
    "tr",
    "td",
    "th",
];
const USUAL_SVG: &[&str] = &[
    "a",
    "circle",
    "defs",
    "desc",
    "ellipse",
    "foreignObject",
    "g",
    "line",
    "marker",
    "metadata",
    "path",
    "polygon",
    "polyline",
    "rect",
    "svg",
    "text",
    "textPath",
    "title",
    "tspan",
];
const USUAL_MATH: &[&str] = &[
    "math",
    "merror",
    "mfrac",
    "mi",
    "mmultiscripts",
    "mn",
    "mo",
    "mover",
    "mpadded",
    "mprescripts",
    "mroot",
    "mrow",
    "ms",
    "mspace",
    "msqrt",
    "mstyle",
    "msub",
    "msubsup",
    "msup",
    "mtable",
    "mtd",
    "mtext",
    "mtr",
    "munder",
    "munderover",
    "semantics",
];
/// Attributes that are let through on every element of the usual list, except
/// that HTML's own have to be at home on the element.
const USUAL_ATTRS: &[&str] = &["dir", "lang", "title"];
fn usual_attr(tag: &str, svg_or_math: bool, name: &str) -> bool {
    if USUAL_ATTRS.contains(&name) {
        return true;
    }
    if svg_or_math {
        // Drawing and formulas are described by attributes alone. Those that
        // name an address or an animation are the ones to keep out.
        return !matches!(name, "href" | "style" | "id" | "class" | "attributeName")
            || (tag == "a" && name == "href");
    }
    match tag {
        "a" => matches!(name, "href" | "hreflang" | "type"),
        "data" => name == "value",
        "time" => name == "datetime",
        "ins" | "del" => matches!(name, "cite" | "datetime"),
        "blockquote" | "q" => name == "cite",
        "ol" => matches!(name, "reversed" | "start" | "type"),
        "li" => name == "value",
        "col" | "colgroup" => name == "span",
        "td" => matches!(name, "colspan" | "headers" | "rowspan"),
        "th" => matches!(name, "abbr" | "colspan" | "headers" | "rowspan" | "scope"),
        _ => false,
    }
}

fn list(vm: &mut Vm, dict: Value, key: &str) -> Res<Option<Vec<Value>>> {
    match conv::member(vm, dict, key)? {
        Some(v) => conv::sequence(vm, v).map(Some),
        None => Ok(None),
    }
}
/// A name given as text or as an object with a namespace.
fn name(vm: &mut Vm, v: Value, usual_ns: &str) -> Res<Name> {
    if !v.is_object() {
        return Ok((Text::from(usual_ns), conv::text(vm, v)?));
    }
    let Some(local) = conv::member(vm, v, "name")? else {
        return Err(vm.type_error("The name is missing."));
    };
    let local = conv::text(vm, local)?;
    let ns = match conv::member(vm, v, "namespace")? {
        Some(ns) => conv::text_or_null(vm, ns)?.unwrap_or_default(),
        None => Text::from(usual_ns),
    };
    Ok((ns, local))
}
fn names(vm: &mut Vm, dict: Value, key: &str, usual_ns: &str) -> Res<Option<Vec<Name>>> {
    let Some(values) = list(vm, dict, key)? else {
        return Ok(None);
    };
    let names = values.into_iter().map(|v| name(vm, v, usual_ns));
    names.collect::<Res<Vec<Name>>>().map(Some)
}
fn targets(vm: &mut Vm, dict: Value, key: &str) -> Res<Option<Vec<Text>>> {
    let Some(values) = list(vm, dict, key)? else {
        return Ok(None);
    };
    let one = |v: Value| {
        if !v.is_object() {
            return conv::text(vm, v);
        }
        match conv::member(vm, v, "target")? {
            Some(t) => conv::text(vm, t),
            None => Err(vm.type_error("The target is missing.")),
        }
    };
    values.into_iter().map(one).collect::<Res<_>>().map(Some)
}

impl Config {
    /// Reads the `sanitizer` member of the options of a method. `None` when
    /// everything is to stay as it is.
    pub fn read(vm: &mut Vm, options: Value, safe: bool) -> Res<Option<Config>> {
        let given = conv::member(vm, options, "sanitizer")?;
        let usual = Config {
            safe,
            usual: true,
            ..Config::default()
        };
        let Some(v) = given else {
            return Ok(safe.then_some(usual));
        };
        if !v.is_object() {
            if conv::text(vm, v)?.to_str() == "default" {
                return Ok(Some(usual));
            }
            return Err(vm.type_error("There is no sanitizer of this name."));
        }
        let elements = match list(vm, v, "elements")? {
            None => None,
            Some(values) => {
                let mut all = Vec::new();
                for v in values {
                    let mut e = Named {
                        name: name(vm, v, HTML)?,
                        ..Named::default()
                    };
                    if v.is_object() {
                        e.only = names(vm, v, "attributes", "")?;
                        e.without = names(vm, v, "removeAttributes", "")?.unwrap_or_default();
                    }
                    all.push(e);
                }
                Some(all)
            }
        };
        let remove = names(vm, v, "removeElements", HTML)?;
        let only_targets = targets(vm, v, "processingInstructions")?;
        let remove_targets = targets(vm, v, "removeProcessingInstructions")?;
        let attributes = names(vm, v, "attributes", "")?;
        let remove_attributes = names(vm, v, "removeAttributes", "")?;
        if (elements.is_some() && remove.is_some())
            || (attributes.is_some() && remove_attributes.is_some())
            || (only_targets.is_some() && remove_targets.is_some())
        {
            return Err(
                vm.type_error("A list of what stays and one of what goes exclude each other.")
            );
        }
        Ok(Some(Config {
            elements,
            remove: remove.unwrap_or_default(),
            unwrap: names(vm, v, "replaceWithChildrenElements", HTML)?.unwrap_or_default(),
            instructions: remove_targets.is_some() || !safe,
            targets: only_targets,
            remove_targets: remove_targets.unwrap_or_default(),
            attributes,
            remove_attributes: remove_attributes.unwrap_or_default(),
            comments: conv::member_bool(vm, v, "comments", !safe)?,
            data: conv::member_bool(vm, v, "dataAttributes", !safe)?,
            safe,
            usual: false,
        }))
    }

    /// Takes out of a fragment what does not belong there.
    pub fn clean(&self, vm: &mut Vm, top: NodeId) {
        let dom = &mut page(vm).dom;
        let mut work: Vec<NodeId> = dom.children(top).collect();
        let mut gone: Vec<NodeId> = Vec::new();
        while let Some(n) = work.pop() {
            match self.judge(dom, n) {
                Kept::Whole => {}
                Kept::Nothing => {
                    dom.remove(n);
                    gone.push(n);
                    continue;
                }
                Kept::Children => {
                    let children: Vec<NodeId> = dom.children(n).collect();
                    let parent = dom.parent(n);
                    for c in children {
                        if let Some(p) = parent {
                            dom.insert(c, p, Some(n));
                        }
                        work.push(c);
                    }
                    dom.remove(n);
                    gone.push(n);
                    continue;
                }
            }
            if let Some(e) = dom.element(n) {
                let inner = [e.content, e.shadow, Some(n)].into_iter().flatten();
                for i in inner {
                    work.extend(dom.children(i));
                }
            }
        }
        // No custom element comes to life in what is gone, and no picture is
        // fetched for it.
        let mut out = HashSet::new();
        while let Some(n) = gone.pop() {
            out.insert(n);
            gone.extend(dom.children(n));
        }
        dom.changes
            .retain(|c| !matches!(c, Change::Made(n) | Change::Read(n) | Change::Handlers(n) if out.contains(n)));
    }
    /// What becomes of one node, whose attributes are cleaned when it stays.
    pub fn judge(&self, dom: &mut Dom, n: NodeId) -> Kept {
        let keep = match &dom.node(n).data {
            Data::Comment(_) => self.comments,
            Data::Instruction(b) => match &self.targets {
                Some(t) => t.contains(&b.0),
                None => self.instructions && !self.remove_targets.contains(&b.0),
            },
            Data::Element(e) => {
                let name = (Text::from(&*e.name.ns), Text::from(&*e.name.local));
                if self.unwrap.contains(&name) && !self.is_unsafe(&name) {
                    return Kept::Children;
                }
                self.keeps(&name)
            }
            _ => true,
        };
        if !keep {
            return Kept::Nothing;
        }
        if dom.is_element(n) {
            self.clean_attributes(dom, n);
        }
        Kept::Whole
    }
    fn is_unsafe(&self, (ns, local): &Name) -> bool {
        let (ns, local) = (ns.to_str(), local.to_str());
        self.safe
            && ((*ns == *HTML
                && matches!(&*local, "script" | "frame" | "iframe" | "object" | "embed"))
                || (*ns == *SVG && matches!(&*local, "script" | "use")))
    }
    fn keeps(&self, name: &Name) -> bool {
        if self.is_unsafe(name) || self.remove.contains(name) {
            return false;
        }
        if self.usual {
            let local = name.1.to_str();
            let list = match &*name.0.to_str() {
                HTML => USUAL,
                SVG => USUAL_SVG,
                _ => USUAL_MATH,
            };
            return list.contains(&&*local);
        }
        match &self.elements {
            Some(all) => all.iter().any(|e| e.name == *name),
            None => true,
        }
    }
    fn clean_attributes(&self, dom: &mut Dom, n: NodeId) {
        let Some(e) = dom.element(n) else { return };
        let tag = e.name.clone();
        let whole = (Text::from(&*tag.ns), Text::from(&*tag.local));
        let own = self.elements.iter().flatten().find(|x| x.name == whole);
        let mut gone: Vec<(Namespace, LocalName)> = Vec::new();
        for a in &e.attrs {
            let name = (Text::from(&*a.name.ns), Text::from(&*a.name.local));
            let local = &*a.name.local;
            let is_data = a.name.ns.is_empty() && local.starts_with("data-");
            let mut keep = !self.remove_attributes.contains(&name);
            if self.usual {
                let other = tag.ns != ns!(html);
                keep = usual_attr(&tag.local, other, local) || (is_data && self.data);
            } else if let Some(all) = &self.attributes {
                let named = own.and_then(|o| o.only.as_ref());
                keep = all.contains(&name)
                    || named.is_some_and(|o| o.contains(&name))
                    || (is_data && self.data);
            } else if let Some(only) = own.and_then(|o| o.only.as_ref()) {
                keep &= only.contains(&name) || (is_data && self.data);
            }
            if own.is_some_and(|o| o.without.contains(&name)) {
                keep = false;
            }
            if self.safe {
                let runs = local.starts_with("on") && a.name.ns.is_empty();
                keep &= !runs && !(leads_somewhere(&tag, &a.name.local) && is_script_url(&a.value));
            }
            if !keep {
                gone.push((a.name.ns.clone(), a.name.local.clone()));
            }
        }
        for (ns, local) in gone {
            dom.remove_attr_ns(n, &ns, &local);
            if ns.is_empty() && &*local == "is" {
                dom.forget_is(n);
            }
        }
    }
}
fn leads_somewhere(tag: &kobo_dom::QualName, attr: &LocalName) -> bool {
    match &*tag.local {
        "a" | "area" | "base" => *attr == local_name!("href"),
        "button" | "input" => *attr == local_name!("formaction"),
        "form" => *attr == local_name!("action"),
        "iframe" => *attr == local_name!("src"),
        _ => false,
    }
}
fn is_script_url(t: &Text) -> bool {
    let plain = |c: &char| !matches!(c, '\t' | '\n' | '\r');
    let s: String = t.to_str().chars().filter(plain).collect();
    let s = s.trim_start_matches(|c: char| c <= ' ');
    s.get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("javascript:"))
}
