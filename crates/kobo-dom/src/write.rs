//! Turns nodes back into HTML, as `innerHTML` reads and as Browse lays out.

use crate::parse::OWN_REGISTRY;
use crate::text::Text;
use crate::tree::{written, Data, Dom, NodeId, NO_REGISTRY};
use html5ever::{local_name, ns, LocalName};

/// Elements that have no end tag.
pub fn is_void(local: &LocalName) -> bool {
    matches!(
        *local,
        local_name!("area")
            | local_name!("base")
            | local_name!("basefont")
            | local_name!("bgsound")
            | local_name!("br")
            | local_name!("col")
            | local_name!("embed")
            | local_name!("frame")
            | local_name!("hr")
            | local_name!("img")
            | local_name!("input")
            | local_name!("keygen")
            | local_name!("link")
            | local_name!("meta")
            | local_name!("param")
            | local_name!("source")
            | local_name!("track")
            | local_name!("wbr")
    )
}

/// Elements whose text is written as it is.
fn is_raw(local: &LocalName, scripting: bool) -> bool {
    matches!(
        *local,
        local_name!("style")
            | local_name!("script")
            | local_name!("xmp")
            | local_name!("iframe")
            | local_name!("noembed")
            | local_name!("noframes")
            | local_name!("plaintext")
    ) || (scripting && *local == local_name!("noscript"))
}

/// What HTML is written into.
pub trait Out {
    fn part(&mut self, t: &Text, from: usize, to: usize);
    fn word(&mut self, s: &str);
}
impl Out for Text {
    fn part(&mut self, t: &Text, from: usize, to: usize) {
        match (&mut *self, t) {
            (Text::Latin1(a), Text::Latin1(b)) => a.extend_from_slice(&b[from..to]),
            (Text::Wide(a), Text::Wide(b)) => a.extend_from_slice(&b[from..to]),
            _ => self.push(&t.slice(from, to)),
        }
    }
    fn word(&mut self, s: &str) {
        self.push_str(s);
    }
}
impl Out for String {
    fn part(&mut self, t: &Text, from: usize, to: usize) {
        t.write_part(from, to, self);
    }
    fn word(&mut self, s: &str) {
        self.push_str(s);
    }
}

pub fn escape_text(t: &Text, out: &mut impl Out) {
    escape(t, out, |u| match u {
        0x26 => Some("&amp;"),
        0xA0 => Some("&nbsp;"),
        0x3C => Some("&lt;"),
        0x3E => Some("&gt;"),
        _ => None,
    });
}
pub fn escape_attr(t: &Text, out: &mut impl Out) {
    escape(t, out, |u| match u {
        0x26 => Some("&amp;"),
        0xA0 => Some("&nbsp;"),
        0x22 => Some("&quot;"),
        0x3C => Some("&lt;"),
        0x3E => Some("&gt;"),
        _ => None,
    });
}
pub(crate) fn escape(t: &Text, out: &mut impl Out, name: impl Fn(u16) -> Option<&'static str>) {
    let mut from = 0;
    for (i, u) in t.units().enumerate() {
        if let Some(n) = name(u) {
            out.part(t, from, i);
            out.word(n);
            from = i + 1;
        }
    }
    out.part(t, from, t.len());
}

/// Adds attributes to the start tag of an element.
pub type Extra<'a> = &'a dyn Fn(NodeId, &mut Text);

pub struct Options<'a> {
    /// The page's scripts run, so a `noscript` was read as text.
    pub scripting: bool,
    /// Called at each start tag to add attributes of its own.
    pub extra: Option<Extra<'a>>,
    /// Which shadow trees to write, as templates.
    pub shadow: Option<&'a dyn Fn(NodeId) -> bool>,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            scripting: true,
            extra: None,
            shadow: None,
        }
    }
}

/// What is inside a node, as HTML.
pub fn inner_html(dom: &Dom, node: NodeId, options: &Options<'_>) -> Text {
    let mut out = Text::new();
    let start = match dom.element(node) {
        Some(e) if e.name.ns == ns!(html) && is_void(&e.name.local) => return out,
        Some(e) => e.content.unwrap_or(node),
        None => node,
    };
    write_shadow(dom, node, options, &mut out);
    write_children(dom, start, options, &mut out);
    out
}
/// A node with all that is in it, as HTML.
pub fn outer_html(dom: &Dom, node: NodeId, options: &Options<'_>) -> Text {
    let mut out = Text::new();
    write_nodes(dom, vec![Work::Node(node)], options, &mut out);
    out
}

/// Whether an element knows other custom elements than what is around it. That
/// cannot be written down, only that there is something to see to.
pub fn hides_registry(dom: &Dom, n: NodeId) -> bool {
    let Some(e) = dom.element(n) else {
        return false;
    };
    !dom.is_of_window(e.registry)
        && e.name.ns == ns!(html)
        && e.registry != dom.registry_at(dom.parent(n).unwrap_or(dom.node(n).doc))
        && !e
            .attrs
            .iter()
            .any(|a| a.name.ns == ns!() && &*a.name.local == OWN_REGISTRY)
}

enum Work {
    Node(NodeId),
    End(NodeId),
    /// The end tag of a shadow root's template.
    Template,
}

fn write_shadow(dom: &Dom, node: NodeId, options: &Options<'_>, out: &mut Text) {
    let Some(root) = dom.element(node).and_then(|e| e.shadow) else {
        return;
    };
    if options.shadow.is_some_and(|wanted| wanted(root)) {
        start_shadow(dom, root, out);
        write_children(dom, root, options, out);
        out.push_str("</template>");
    }
}
fn start_shadow(dom: &Dom, root: NodeId, out: &mut Text) {
    let Some(s) = dom.shadow(root) else { return };
    let of_doc = dom.registry_at(dom.node(root).doc);
    let own_registry = s.registry != of_doc || (of_doc != NO_REGISTRY && !dom.is_of_window(of_doc));
    out.push_str("<template shadowrootmode=\"");
    out.push_str(if s.open { "open" } else { "closed" });
    out.push_str("\"");
    for (set, name) in [
        (s.delegates_focus, "shadowrootdelegatesfocus"),
        (s.serializable, "shadowrootserializable"),
        (
            s.slots == crate::tree::SlotAssignment::Manual,
            "shadowrootslotassignment",
        ),
        (s.clonable, "shadowrootclonable"),
    ] {
        if set {
            let value = if name == "shadowrootslotassignment" {
                "manual"
            } else {
                ""
            };
            out.push_str(&format!(" {name}=\"{value}\""));
        }
    }
    let empty = own_registry.then(Text::new);
    for (value, name) in [
        (s.reference_target.as_ref(), "shadowrootreferencetarget"),
        (empty.as_ref(), "shadowrootcustomelementregistry"),
        (s.sheets.as_ref(), "shadowrootadoptedstylesheets"),
    ] {
        if let Some(value) = value {
            out.push_str(&format!(" {name}=\""));
            escape_attr(value, out);
            out.push_str("\"");
        }
    }
    out.push_str(">");
}
fn write_children(dom: &Dom, node: NodeId, options: &Options<'_>, out: &mut Text) {
    let mut work: Vec<Work> = dom.children(node).map(Work::Node).collect();
    work.reverse();
    write_nodes(dom, work, options, out);
}

/// Works through a list, last first, without recursion: pages nest deeper than
/// the stack of the reader's threads would bear.
fn write_nodes(dom: &Dom, mut work: Vec<Work>, options: &Options<'_>, out: &mut Text) {
    while let Some(w) = work.pop() {
        let n = match w {
            Work::Node(n) => n,
            Work::End(n) => {
                if let Some(e) = dom.element(n) {
                    out.push_str(&format!("</{}>", tag(&e.name)));
                }
                continue;
            }
            Work::Template => {
                out.push_str("</template>");
                continue;
            }
        };
        match &dom.node(n).data {
            Data::Element(e) => {
                out.push_str("<");
                out.push_str(&tag(&e.name));
                if let Some(is) = &e.is {
                    if !e.attrs.iter().any(|a| &*a.name.local == "is") {
                        out.push_str(" is=\"");
                        escape_attr(&Text::from(&**is), out);
                        out.push_str("\"");
                    }
                }
                if hides_registry(dom, n) {
                    out.push_str(&format!(" {OWN_REGISTRY}=\"\""));
                }
                for a in &e.attrs {
                    out.push_str(" ");
                    out.push_str(&attr_name(&a.name));
                    out.push_str("=\"");
                    escape_attr(&a.value, out);
                    out.push_str("\"");
                }
                if let Some(extra) = options.extra {
                    extra(n, out);
                }
                out.push_str(">");
                if e.name.ns == ns!(html) && is_void(&e.name.local) {
                    continue;
                }
                work.push(Work::End(n));
                let from = e.content.unwrap_or(n);
                let at = work.len();
                work.extend(dom.children(from).map(Work::Node));
                work[at..].reverse();
                if let Some(root) = e.shadow {
                    if options.shadow.is_some_and(|wanted| wanted(root)) {
                        start_shadow(dom, root, out);
                        work.push(Work::Template);
                        let at = work.len();
                        work.extend(dom.children(root).map(Work::Node));
                        work[at..].reverse();
                    }
                }
            }
            Data::Text(t) | Data::CData(t) => {
                let raw = dom.parent(n).and_then(|p| dom.element(p)).is_some_and(|e| {
                    e.name.ns == ns!(html) && is_raw(&e.name.local, options.scripting)
                });
                if raw {
                    out.push(t);
                } else {
                    escape_text(t, out);
                }
            }
            Data::Comment(t) => {
                out.push_str("<!--");
                out.push(t);
                out.push_str("-->");
            }
            Data::Instruction(b) => {
                out.push_str("<?");
                out.push(&b.0);
                out.push_str(" ");
                out.push(&b.1);
                out.push_str("?>");
            }
            Data::Doctype(d) => {
                out.push_str("<!DOCTYPE ");
                out.push(&d[0]);
                out.push_str(">");
            }
            Data::Document(_) | Data::Fragment(_) => {
                let at = work.len();
                work.extend(dom.children(n).map(Work::Node));
                work[at..].reverse();
            }
            Data::Attr { .. } | Data::Free(_) => {}
        }
    }
}

fn tag(name: &html5ever::QualName) -> String {
    if name.ns == ns!(html) || name.ns == ns!(svg) || name.ns == ns!(mathml) {
        name.local.to_string()
    } else {
        written(name)
    }
}
fn attr_name(name: &html5ever::QualName) -> String {
    match name.ns {
        ns!() => name.local.to_string(),
        ns!(xml) => format!("xml:{}", name.local),
        ns!(xmlns) if name.local == local_name!("xmlns") => "xmlns".into(),
        ns!(xmlns) => format!("xmlns:{}", name.local),
        ns!(xlink) => format!("xlink:{}", name.local),
        _ => written(name),
    }
}
