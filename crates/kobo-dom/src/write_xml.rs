//! Turns nodes into XML, as `XMLSerializer` does.
//!
//! The steps and the names in them are those of the standard, oddities
//! included: the prefixes it picks are what scripts have come to expect.

use crate::parse::OWN_REGISTRY;
use crate::text::Text;
use crate::tree::{Attribute, Data, Dom, NodeId};
use crate::write::is_void;
use crate::xml::{is_char, is_name};
use html5ever::{local_name, ns, Namespace, QualName};
use std::collections::{HashMap, HashSet};

/// Writes a node with all that is in it. With `strict`, what would not be
/// well-formed is refused.
pub fn to_xml(dom: &Dom, node: NodeId, strict: bool) -> Result<Text, &'static str> {
    let mut w = Writer {
        dom,
        strict,
        out: Text::new(),
        prefixes: vec![(ns!(xml), "xml".into())],
        next: 1,
    };
    w.all(node)?;
    Ok(w.out)
}

struct Writer<'a> {
    dom: &'a Dom,
    strict: bool,
    out: Text,
    /// Which prefixes stand for each namespace, the nearest last.
    prefixes: Vec<(Namespace, String)>,
    /// The number of the next prefix made up here.
    next: u32,
}
enum Work {
    /// A node, and the namespace names without a prefix have around it.
    Node(NodeId, Namespace),
    /// An end tag, and how many prefixes there were before the element.
    End(String, usize),
}

/// What an element's own attributes say about namespaces.
#[derive(Default)]
struct Declared {
    default: Option<String>,
    prefixes: HashMap<String, String>,
}

impl Writer<'_> {
    fn all(&mut self, node: NodeId) -> Result<(), &'static str> {
        let mut work = vec![Work::Node(node, ns!())];
        while let Some(w) = work.pop() {
            let (n, around) = match w {
                Work::Node(n, around) => (n, around),
                Work::End(name, prefixes) => {
                    self.out.push_str(&format!("</{name}>"));
                    self.prefixes.truncate(prefixes);
                    continue;
                }
            };
            let dom = self.dom;
            let mut inner = |from: NodeId, around: &Namespace| {
                let at = work.len();
                work.extend(dom.children(from).map(|c| Work::Node(c, around.clone())));
                work[at..].reverse();
            };
            match &dom.node(n).data {
                Data::Element(e) => {
                    let before = self.prefixes.len();
                    let (name, around) = if crate::write::hides_registry(dom, n) {
                        let mut attrs = e.attrs.to_vec();
                        attrs.insert(
                            0,
                            Attribute {
                                name: QualName::new(None, ns!(), OWN_REGISTRY.into()),
                                value: Text::new(),
                                node: None,
                            },
                        );
                        self.start(&e.name, &attrs, &around)?
                    } else {
                        self.start(&e.name, &e.attrs, &around)?
                    };
                    let from = e.content.unwrap_or(n);
                    if dom.first(from).is_none() {
                        let html = e.name.ns == ns!(html);
                        let end = match html {
                            true if is_void(&e.name.local) => " />",
                            true => ">",
                            false => "/>",
                        };
                        self.out.push_str(end);
                        if end == ">" {
                            self.out.push_str(&format!("</{name}>"));
                        }
                        self.prefixes.truncate(before);
                        continue;
                    }
                    self.out.push_str(">");
                    work.push(Work::End(name, before));
                    let at = work.len();
                    work.extend(dom.children(from).map(|c| Work::Node(c, around.clone())));
                    work[at..].reverse();
                }
                Data::Document(_) => {
                    if self.strict && dom.document_element(n).is_none() {
                        return Err("The document has no root element.");
                    }
                    inner(n, &around);
                }
                Data::Fragment(_) => inner(n, &around),
                Data::Text(t) => {
                    self.check(t)?;
                    let mut out = std::mem::take(&mut self.out);
                    escape_text(t, &mut out);
                    self.out = out;
                }
                Data::CData(t) => {
                    self.out.push_str("<![CDATA[");
                    self.out.push(t);
                    self.out.push_str("]]>");
                }
                Data::Comment(t) => {
                    self.check(t)?;
                    let s = t.to_str();
                    if self.strict && (s.contains("--") || s.ends_with('-')) {
                        return Err("A comment in XML cannot have two hyphens in a row.");
                    }
                    self.out.push_str("<!--");
                    self.out.push(t);
                    self.out.push_str("-->");
                }
                Data::Instruction(b) => {
                    if self.strict {
                        let target = b.0.to_str();
                        if target.contains(':') || target.eq_ignore_ascii_case("xml") {
                            return Err("XML has no such instruction.");
                        }
                        self.check(&b.1)?;
                        if b.1.to_str().contains("?>") {
                            return Err("The instruction ends too early.");
                        }
                    }
                    self.out.push_str("<?");
                    self.out.push(&b.0);
                    self.out.push_str(" ");
                    self.out.push(&b.1);
                    self.out.push_str("?>");
                }
                Data::Doctype(d) => self.doctype(d)?,
                Data::Attr { .. } | Data::Free(_) => {}
            }
        }
        Ok(())
    }
    fn check(&self, t: &Text) -> Result<(), &'static str> {
        if self.strict && (t.well_formed() != *t || !t.to_str().chars().all(is_char)) {
            return Err("There is a character XML does not have.");
        }
        Ok(())
    }
    fn doctype(&mut self, d: &[Text; 3]) -> Result<(), &'static str> {
        if self.strict {
            let system = d[2].to_str();
            self.check(&d[2])?;
            if system.contains('"') && system.contains('\'') {
                return Err("The doctype cannot be written.");
            }
        }
        self.out.push_str("<!DOCTYPE ");
        self.out.push(&d[0]);
        if !d[1].is_empty() {
            self.out.push_str(" PUBLIC \"");
            self.out.push(&d[1]);
            self.out.push_str("\"");
        } else if !d[2].is_empty() {
            self.out.push_str(" SYSTEM");
        }
        if !d[2].is_empty() {
            self.out.push_str(" \"");
            self.out.push(&d[2]);
            self.out.push_str("\"");
        }
        self.out.push_str(">");
        Ok(())
    }

    /// "Retrieve a preferred prefix string"
    fn preferred(&self, ns: &Namespace, prefix: Option<&str>) -> Option<String> {
        let mut last = None;
        for (_, p) in self.prefixes.iter().filter(|p| p.0 == *ns) {
            if Some(p.as_str()) == prefix {
                return Some(p.clone());
            }
            last = Some(p);
        }
        last.cloned()
    }
    fn knows(&self, ns: &str, prefix: &str) -> bool {
        self.prefixes.iter().any(|p| &*p.0 == ns && p.1 == prefix)
    }
    fn made_up(&mut self, ns: &Namespace) -> String {
        let p = format!("ns{}", self.next);
        self.next += 1;
        self.prefixes.push((ns.clone(), p.clone()));
        p
    }
    /// "Record the namespace information"
    fn declared(&mut self, attrs: &[Attribute]) -> Declared {
        let mut d = Declared::default();
        for a in attrs.iter().filter(|a| a.name.ns == ns!(xmlns)) {
            let value = a.value.to_str();
            if a.name.prefix.is_none() {
                d.default = Some(value);
                continue;
            }
            let prefix = a.name.local.to_string();
            if *value == *ns!(xml) || self.knows(&value, &prefix) {
                continue;
            }
            self.prefixes
                .push((Namespace::from(value.as_str()), prefix.clone()));
            d.prefixes.insert(prefix, value);
        }
        d
    }
    /// Writes a start tag without its last bracket. Gives the name for the end
    /// tag, and the namespace names inside have without a prefix.
    fn start(
        &mut self,
        name: &QualName,
        attrs: &[Attribute],
        around: &Namespace,
    ) -> Result<(String, Namespace), &'static str> {
        if self.strict && (name.local.contains(':') || !is_name(&name.local)) {
            return Err("XML has no such element name.");
        }
        self.out.push_str("<");
        let mut d = self.declared(attrs);
        let local = &*name.local;
        let default = d.default.as_deref().map(Namespace::from);
        let mut inside = around.clone();
        let mut skip_default = false;
        let qualified;
        if name.ns == *around {
            skip_default = default.is_some();
            qualified = if name.ns == ns!(xml) {
                format!("xml:{local}")
            } else {
                local.to_string()
            };
            self.out.push_str(&qualified);
        } else {
            let prefix = name.prefix.as_deref();
            let mut candidate = self.preferred(&name.ns, prefix);
            if prefix == Some("xmlns") {
                if self.strict {
                    return Err("No element in XML can be called xmlns.");
                }
                candidate = Some("xmlns".into());
            }
            match (candidate, prefix) {
                (Some(p), _) => {
                    qualified = format!("{p}:{local}");
                    if let Some(default) = default.filter(|d| *d != ns!(xml)) {
                        inside = default;
                    }
                    self.out.push_str(&qualified);
                }
                (None, Some(prefix)) => {
                    let mut prefix = prefix.to_string();
                    if d.prefixes.contains_key(&prefix) {
                        prefix = self.made_up(&name.ns);
                    } else {
                        self.prefixes.push((name.ns.clone(), prefix.clone()));
                    }
                    d.prefixes.insert(prefix.clone(), name.ns.to_string());
                    qualified = format!("{prefix}:{local}");
                    self.out.push_str(&format!("{qualified} xmlns:{prefix}=\""));
                    escape_attr(&Text::from(&*name.ns), &mut self.out);
                    self.out.push_str("\"");
                    if let Some(default) = default {
                        inside = default;
                    }
                }
                (None, None) => {
                    qualified = local.to_string();
                    inside = name.ns.clone();
                    self.out.push_str(local);
                    if default.as_ref() != Some(&name.ns) {
                        skip_default = true;
                        self.out.push_str(" xmlns=\"");
                        escape_attr(&Text::from(&*name.ns), &mut self.out);
                        self.out.push_str("\"");
                    }
                }
            }
        }
        self.attributes(attrs, &d, skip_default)?;
        Ok((qualified, inside))
    }
    fn attributes(
        &mut self,
        attrs: &[Attribute],
        d: &Declared,
        skip_default: bool,
    ) -> Result<(), &'static str> {
        let mut taken = HashSet::new();
        for a in attrs {
            let (ns, local) = (&a.name.ns, &a.name.local);
            // Left over from HTML, where it means nothing.
            if !self.strict && ns.is_empty() && *local == local_name!("xmlns") {
                continue;
            }
            if self.strict && !taken.insert((ns, local)) {
                return Err("An attribute is there twice.");
            }
            let mut prefix = None;
            if *ns == ns!(xmlns) {
                let value = a.value.to_str();
                let own = a.name.prefix.as_deref();
                if *value == *ns!(xml)
                    || (own.is_none() && skip_default)
                    || (own.is_some()
                        && d.prefixes.get(&**local) != Some(&value)
                        && self.knows(&value, local))
                {
                    continue;
                }
                if self.strict && (*value == *ns!(xmlns) || (value.is_empty() && own.is_some())) {
                    return Err("This namespace cannot be declared.");
                }
                prefix = own.map(|_| "xmlns".to_string());
            } else if !ns.is_empty() {
                prefix = self.preferred(ns, a.name.prefix.as_deref());
                if prefix.is_none() {
                    let p = self.made_up(ns);
                    self.out.push_str(&format!(" xmlns:{p}=\""));
                    escape_attr(&Text::from(&**ns), &mut self.out);
                    self.out.push_str("\"");
                    prefix = Some(p);
                }
            }
            if self.strict {
                let bare_xmlns = ns.is_empty() && *local == local_name!("xmlns");
                if local.contains(':') || !is_name(local) || bare_xmlns {
                    return Err("XML has no such attribute name.");
                }
                self.check(&a.value)?;
            }
            self.out.push_str(" ");
            if let Some(p) = prefix {
                self.out.push_str(&p);
                self.out.push_str(":");
            }
            self.out.push_str(local);
            self.out.push_str("=\"");
            escape_attr(&a.value, &mut self.out);
            self.out.push_str("\"");
        }
        Ok(())
    }
}
/// Unlike HTML, XML has no name for the space that does not break.
fn escape_text(t: &Text, out: &mut Text) {
    crate::write::escape(t, out, |u| match u {
        0x26 => Some("&amp;"),
        0x3C => Some("&lt;"),
        0x3E => Some("&gt;"),
        _ => None,
    });
}
/// White space too, which reading would otherwise turn into plain spaces.
fn escape_attr(t: &Text, out: &mut Text) {
    crate::write::escape(t, out, |u| match u {
        0x26 => Some("&amp;"),
        0x3C => Some("&lt;"),
        0x3E => Some("&gt;"),
        0x22 => Some("&quot;"),
        9 => Some("&#9;"),
        10 => Some("&#10;"),
        13 => Some("&#13;"),
        _ => None,
    });
}
