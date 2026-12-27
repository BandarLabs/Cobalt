//! A bounded arena tree for html5ever to build into.
//!
//! html5ever decides where every node goes, which is the part of HTML parsing
//! that is hard to get right. This sink only stores what it is told, in one
//! vector indexed by handle, so there are no reference cycles to leak and no
//! recursion to overflow. It keeps nothing the document model does not read:
//! comments, processing instructions and the doctype are not stored.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::StrTendril;
use html5ever::{Attribute, LocalName, QualName};

pub type Handle = usize;

pub const DOCUMENT: Handle = 0;

#[derive(Debug)]
pub enum Data {
    Document,
    Element {
        name: QualName,
        attrs: Vec<(LocalName, String)>,
        template: Option<Handle>,
    },
    Text(String),
    /// A comment, doctype or instruction: kept as a node so html5ever can
    /// address it, but empty.
    Other,
}

#[derive(Debug)]
pub struct Node {
    pub data: Data,
    pub parent: Option<Handle>,
    pub children: Vec<Handle>,
}

/// Per-element attribute ceiling. The rest are dropped.
pub const MAX_ATTRIBUTES: usize = 32;
/// Longest attribute value kept, in bytes. A longer one is dropped whole.
/// Per-attribute value length cap. Measured 2026-12-14: the pinned Wikipedia article's longest
/// attribute value is 8,611 bytes and a heavier article carries one at 41,126 bytes, both of them
/// `data-mw` JSON. 2048 was below real pages and refused them; 64 KiB is above every value
/// measured and is still a cap. Document-level attribute BYTES are bounded separately, scaled per
/// node, the same shape as the custom-property budget.
pub const MAX_ATTRIBUTE_LEN: usize = 64 * 1024;
/// Document-level allowance for retained attribute bytes, scaled per node. Measured need:
/// 641,227 bytes over 9,839 tags = 65.2 B/tag, and 1,681,128 over 20,438 = 82.3 B/tag.
/// 512 B/node leaves roughly 6x to 8x headroom while staying proportional to the document.
pub const ATTR_BYTES_BASE: usize = 1024 * 1024;
pub const ATTR_BYTES_PER_NODE: usize = 512;
/// Deepest node the page view accepts, counting `html` as zero. The XML reader
/// and the painter both call themselves once per level, and running out of
/// stack ends the app with nothing to catch. A nested table costs the painter
/// the most, about 100 KB of a debug build's eight megabytes for its four
/// levels. The deepest page in our saved corpus reaches 33.
pub const MAX_PAGE_DEPTH: usize = 128;
/// Barrier-B retention budget (ext parse entries): oversize resource-reference
/// values - img[src], and link[href] NOT starting with data:text/css. (0, 0) is
/// off and byte-identical to the default behavior; per-parse, never process-global.
pub const RESOURCE_ATTR_PER_VALUE: usize = 256 * 1024;
pub const RESOURCE_ATTR_AGGREGATE: usize = 512 * 1024;

/// Shared data:text/css ASCII case-insensitive prefix test (Barrier-B pin P2):
/// the ONLY split between the stylesheet narrow path and the resource budget.
pub(crate) fn has_data_text_css_prefix(value: &str) -> bool {
    value
        .as_bytes()
        .get(..13)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"data:text/css"))
}

/// MEASUREMENT-ONLY scratch (isolated copy, not for adoption): drop log and a
/// per-(element,attribute) length exemption. Defaults are off and identical to head7.
pub mod measure {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;
    pub static LOG: Mutex<Vec<(String, String, usize, bool)>> = Mutex::new(Vec::new());
    /// 0 = off. Otherwise link[href], img[src], source[srcset] may be up to this many bytes.
    pub static EXEMPT_CAP: AtomicUsize = AtomicUsize::new(0);
    thread_local! { pub static TAG: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
}

pub struct Sink {
    nodes: RefCell<Vec<Node>>,
    text_bytes: Cell<usize>,
    exempt_bytes: Cell<usize>,
    /// Barrier-B opt-in per-parse retention of oversize resource-reference values
    /// (see `RESOURCE_ATTR_PER_VALUE`); (0, 0) is off and byte-identical to default.
    resource_attr: Cell<(usize, usize)>,
    res_attr_bytes: Cell<usize>,
    max_text_bytes: usize,
    pub(crate) errors: Cell<usize>,
    pub(crate) dropped_attributes: Cell<usize>,
    /// Drops caused ONLY by an over-long value on a `data-*` attribute with
    /// attribute-count room left: (count, distinct lowercase names, bounded).
    pub(crate) retained_attr_bytes: Cell<usize>,
    pub(crate) inert_drops: Cell<usize>,
    pub(crate) inert_names: RefCell<Vec<String>>,
    pub(crate) dropped_text: Cell<bool>,
    pub(crate) merged_attributes_dropped: Cell<usize>,
    pub(crate) attr_namespace_discarded: Cell<bool>,
    pub(crate) quirks_mode: Cell<QuirksMode>,
}

impl Sink {
    pub fn new(max_text_bytes: usize) -> Self {
        Self {
            nodes: RefCell::new(vec![Node {
                data: Data::Document,
                parent: None,
                children: Vec::new(),
            }]),
            text_bytes: Cell::new(0),
            exempt_bytes: Cell::new(0),
            resource_attr: Cell::new((0, 0)),
            res_attr_bytes: Cell::new(0),
            max_text_bytes,
            errors: Cell::new(0),
            dropped_attributes: Cell::new(0),
            retained_attr_bytes: Cell::new(0),
            inert_drops: Cell::new(0),
            inert_names: RefCell::new(Vec::new()),
            dropped_text: Cell::new(false),
            merged_attributes_dropped: Cell::new(0),
            attr_namespace_discarded: Cell::new(false),
            quirks_mode: Cell::new(QuirksMode::Quirks),
        }
    }

    /// Bytes of oversize `link[href]` values kept under an opt-in or measurement cap.
    pub(crate) fn retained_oversize_href_bytes(&self) -> usize {
        self.exempt_bytes.get()
    }

    /// Barrier-B opt-in: keep (whole, not counted as dropped) oversize img[src]
    /// and non-data:text/css link[href] values up to `per` bytes each and
    /// `aggregate` bytes per document. Deferred classes (a[href], meta[content],
    /// source[srcset], path[d], everything else) still drop and taint.
    pub fn set_resource_attr_caps(&self, per: usize, aggregate: usize) {
        self.resource_attr.set((per, aggregate));
    }

    /// Bytes of oversize resource-reference values kept under the Barrier-B budget.
    pub(crate) fn retained_resource_attr_bytes(&self) -> usize {
        self.res_attr_bytes.get()
    }

    pub fn len(&self) -> usize {
        self.nodes.borrow().len()
    }

    fn push(&self, data: Data) -> Handle {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Node {
            data,
            parent: None,
            children: Vec::new(),
        });
        nodes.len() - 1
    }

    fn detach(nodes: &mut [Node], child: Handle) {
        if let Some(parent) = nodes[child].parent.take() {
            nodes[parent].children.retain(|&c| c != child);
        }
    }

    /// Appends text, merging with a text node already in that position.
    fn text_at(&self, parent: Handle, before: Option<Handle>, text: &str) {
        let used = self.text_bytes.get();
        if used >= self.max_text_bytes {
            self.dropped_text.set(true);
            return;
        }
        let room = self.max_text_bytes - used;
        let text = if text.len() > room {
            self.dropped_text.set(true);
            let mut end = room;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            &text[..end]
        } else {
            text
        };
        self.text_bytes.set(used + text.len());
        let mut nodes = self.nodes.borrow_mut();
        let position = match before {
            Some(sibling) => nodes[parent].children.iter().position(|&c| c == sibling),
            None => Some(nodes[parent].children.len()),
        };
        let Some(position) = position else { return };
        if position > 0 {
            let previous = nodes[parent].children[position - 1];
            if let Data::Text(existing) = &mut nodes[previous].data {
                existing.push_str(text);
                return;
            }
        }
        nodes.push(Node {
            data: Data::Text(text.to_owned()),
            parent: Some(parent),
            children: Vec::new(),
        });
        let handle = nodes.len() - 1;
        nodes[parent].children.insert(position, handle);
    }

    fn node_at(&self, parent: Handle, before: Option<Handle>, child: Handle) {
        let mut nodes = self.nodes.borrow_mut();
        Self::detach(&mut nodes, child);
        let position = match before {
            Some(sibling) => nodes[parent].children.iter().position(|&c| c == sibling),
            None => Some(nodes[parent].children.len()),
        };
        let Some(position) = position else { return };
        nodes[child].parent = Some(parent);
        nodes[parent].children.insert(position, child);
    }

    fn keep_attrs(
        &self,
        existing: &mut Vec<(LocalName, String)>,
        attrs: Vec<Attribute>,
        losses: &Cell<usize>,
        tag: &str,
    ) {
        for attribute in attrs {
            // QualName namespace and prefix are independent. Observe both before
            // dedupe or limits can discard this evidence.
            if !attribute.name.ns.is_empty() || attribute.name.prefix.is_some() {
                self.attr_namespace_discarded.set(true);
            }
            if existing
                .iter()
                .any(|(name, _)| *name == attribute.name.local)
            {
                continue;
            }
            let exempt_cap = measure::EXEMPT_CAP.load(std::sync::atomic::Ordering::Relaxed);
            // Barrier-B pin P1: one boolean arm in the SAME combined drop
            // condition below - no early continue/return; the 32-attribute
            // count cap always applies. Pin P3: saturating_add aggregate.
            let (res_per, res_agg) = self.resource_attr.get();
            let resource = res_per > 0
                && (tag == "img" && &*attribute.name.local == "src"
                    || (tag == "link"
                        && &*attribute.name.local == "href"
                        && !has_data_text_css_prefix(&attribute.value)))
                && attribute.value.len() <= res_per
                && self
                    .res_attr_bytes
                    .get()
                    .saturating_add(attribute.value.len())
                    <= res_agg;
            // A data-URI stylesheet href is exempt from the attribute-length cap, always. The sheet's
            // size is judged by `data_stylesheet::MAX_DATA_SHEET_BYTES`, which is its own question:
            // base64 expands by four thirds, so a 64 KiB decoded sheet is about 85 KiB encoded and
            // would otherwise die at the 64 KiB attribute cap before the sheet limit was ever
            // consulted, leaving that limit unreachable and its reason code never emitted. Every
            // other attribute stays under the attribute cap.
            let data_sheet_href = tag == "link"
                && &*attribute.name.local == "href"
                && has_data_text_css_prefix(&attribute.value);
            let exempt = data_sheet_href
                || resource
                || (exempt_cap > 0
                    && matches!(
                        (tag, &*attribute.name.local),
                        ("link", "href") | ("img", "src") | ("source", "srcset")
                    )
                    && attribute.value.len() <= exempt_cap);
            // Retained inline-sheet href bytes: every data-URI stylesheet href that survives, since
            // they are exempt from the attribute cap by construction now. The counter answers "how
            // much inline sheet did this page hand us", which is what a caller wants to know.
            if data_sheet_href && existing.len() < MAX_ATTRIBUTES {
                self.exempt_bytes.set(
                    self.exempt_bytes
                        .get()
                        .saturating_add(attribute.value.len()),
                );
            }
            if resource
                && attribute.value.len() > MAX_ATTRIBUTE_LEN
                && existing.len() < MAX_ATTRIBUTES
            {
                self.res_attr_bytes.set(
                    self.res_attr_bytes
                        .get()
                        .saturating_add(attribute.value.len()),
                );
            }
            if existing.len() >= MAX_ATTRIBUTES
                || (attribute.value.len() > MAX_ATTRIBUTE_LEN && !exempt)
            {
                if attribute.value.len() > MAX_ATTRIBUTE_LEN || existing.len() >= MAX_ATTRIBUTES {
                    measure::LOG.lock().unwrap().push((
                        tag.to_owned(),
                        attribute.name.local.to_string(),
                        attribute.value.len(),
                        existing.len() >= MAX_ATTRIBUTES,
                    ));
                }
                if tag != "(merge)"
                    && existing.len() < MAX_ATTRIBUTES
                    && attribute.name.local.len() > 5
                    && attribute.name.local.as_bytes()[..5].eq_ignore_ascii_case(b"data-")
                {
                    // Only a `data-*` value can be lost inertly: nothing in the style or layout
                    // pipeline reads it. Every other dropped attribute stays a refusal, so it is
                    // counted in `losses` alone and never in the inert tally.
                    self.inert_drops
                        .set(self.inert_drops.get().saturating_add(1));
                    let mut names = self.inert_names.borrow_mut();
                    let lower = AsRef::<str>::as_ref(&attribute.name.local).to_ascii_lowercase();
                    if !names.contains(&lower) && names.len() < 64 {
                        names.push(lower);
                    } else if !names.contains(&lower) {
                        // Name list full: poison so the loss is never inert.
                        self.inert_drops.set(usize::MAX);
                    }
                }
                losses.set(losses.get().saturating_add(1));
                continue;
            }
            self.retained_attr_bytes.set(
                self.retained_attr_bytes
                    .get()
                    .saturating_add(attribute.value.len()),
            );
            existing.push((attribute.name.local, attribute.value.to_string()));
        }
    }

    pub fn into_nodes(self) -> Vec<Node> {
        self.nodes.into_inner()
    }
}

pub struct Name {
    name: QualName,
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.name)
    }
}

impl html5ever::interface::ElemName for Name {
    fn ns(&self) -> &html5ever::Namespace {
        &self.name.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.name.local
    }
}

/// Whether any node lies deeper than `limit`, counting the document's own
/// children as zero. Keeps its own stack: the page it is asked about may be
/// too deep to walk any other way.
pub(crate) fn nests_deeper_than(nodes: &[Node], limit: usize) -> bool {
    let mut stack: Vec<(Handle, usize)> = nodes[DOCUMENT]
        .children
        .iter()
        .map(|&child| (child, 0))
        .collect();
    while let Some((handle, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        stack.extend(nodes[handle].children.iter().map(|&c| (c, depth + 1)));
    }
    false
}

/// Whether XML source opens elements deeper than `limit`, counting the root
/// as zero. The XML reader calls itself for every open element, so this has
/// to be answered from the text, before the reader sees it. Anything this
/// scan cannot follow counts as too deep, which costs only the XML reading:
/// the caller still has the HTML parser.
fn xml_nests_deeper_than(text: &str, limit: usize) -> bool {
    let mut rest = text;
    let mut open = 0_usize;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        // Markup inside these is text to the XML reader, however it looks.
        let opaque = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter()
            .find(|(start, _)| rest.starts_with(start));
        if let Some((start, end)) = opaque {
            let body = &rest[start.len()..];
            let Some(length) = body.find(end) else {
                return true;
            };
            rest = &body[length + end.len()..];
            continue;
        }
        // A quoted attribute value may hold `>` or end in `/`.
        let mut quote = None;
        let Some(end) = rest.bytes().position(|byte| match (quote, byte) {
            (None, b'>') => true,
            (None, b'"' | b'\'') => {
                quote = Some(byte);
                false
            }
            (Some(mark), _) if mark == byte => {
                quote = None;
                false
            }
            _ => false,
        }) else {
            return true;
        };
        let tag = &rest[..end];
        if tag.starts_with("</") {
            open = open.saturating_sub(1);
        } else if !tag.ends_with('/') {
            open += 1;
            if open > limit + 1 {
                return true;
            }
        }
        rest = &rest[end + 1..];
    }
    false
}

/// A declared XHTML document has XML tree-building rules. HTML repair
/// would nest self-closing blocks and remove table parts in flex layouts.
/// Reuse the arena's attribute and text budgets. Never resolve a DTD.
pub(crate) fn xhtml(text: &str, limits: &crate::Limits, resources: bool) -> Option<Sink> {
    if text.len() > 512 * 1024 || !text.starts_with("<?xml ") {
        return None;
    }
    if xml_nests_deeper_than(text, MAX_PAGE_DEPTH) {
        return None;
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: u32::try_from(limits.max_nodes).ok()?,
    };
    let document = roxmltree::Document::parse_with_options(text, options).ok()?;
    let root = document.root_element();
    if !root.has_tag_name(("http://www.w3.org/1999/xhtml", "html")) {
        return None;
    }
    let sink = Sink::new(limits.max_text_bytes);
    if resources {
        sink.set_resource_attr_caps(RESOURCE_ATTR_PER_VALUE, RESOURCE_ATTR_AGGREGATE);
    }
    let mut stack = vec![(root, DOCUMENT, 0_usize)];
    while let Some((node, parent, depth)) = stack.pop() {
        if depth > MAX_PAGE_DEPTH || sink.len() >= limits.max_nodes {
            return None;
        }
        if node.is_text() {
            sink.append(&parent, NodeOrText::AppendText(node.text()?.into()));
        } else if node.is_element() {
            let tag = node.tag_name();
            let name = QualName::new(
                None,
                tag.namespace().unwrap_or_default().into(),
                tag.name().into(),
            );
            let attrs = node
                .attributes()
                .map(|a| Attribute {
                    name: QualName::new(
                        None,
                        a.namespace().unwrap_or_default().into(),
                        a.name().into(),
                    ),
                    value: a.value().into(),
                })
                .collect();
            let id = sink.create_element(name, attrs, ElementFlags::default());
            sink.append(&parent, NodeOrText::AppendNode(id));
            stack.extend(node.children().rev().map(|child| (child, id, depth + 1)));
        }
    }
    Some(sink)
}

impl TreeSink for Sink {
    type Handle = Handle;
    type Output = Self;
    type ElemName<'a> = Name;

    fn finish(self) -> Self {
        self
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {
        self.errors.set(self.errors.get().saturating_add(1));
    }

    fn get_document(&self) -> Handle {
        DOCUMENT
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> Name {
        match &self.nodes.borrow()[*target].data {
            Data::Element { name, .. } => Name { name: name.clone() },
            // html5ever only asks for the names of elements it created.
            _ => Name {
                name: QualName::new(None, html5ever::ns!(html), html5ever::local_name!("")),
            },
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        let mut kept = Vec::with_capacity(attrs.len().min(MAX_ATTRIBUTES));
        measure::TAG.with(|t| *t.borrow_mut() = name.local.to_string());
        self.keep_attrs(&mut kept, attrs, &self.dropped_attributes, &name.local);
        let template = flags.template.then(|| self.push(Data::Other));
        self.push(Data::Element {
            name,
            attrs: kept,
            template,
        })
    }

    fn create_comment(&self, _text: StrTendril) -> Handle {
        self.push(Data::Other)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Handle {
        self.push(Data::Other)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        match child {
            NodeOrText::AppendNode(node) => self.node_at(*parent, None, node),
            NodeOrText::AppendText(text) => self.text_at(*parent, None, &text),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        prev_element: &Handle,
        child: NodeOrText<Handle>,
    ) {
        let has_parent = self.nodes.borrow()[*element].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        match &self.nodes.borrow()[*target].data {
            Data::Element {
                template: Some(contents),
                ..
            } => *contents,
            _ => *target,
        }
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks_mode.set(mode);
    }

    fn append_before_sibling(&self, sibling: &Handle, new_node: NodeOrText<Handle>) {
        let Some(parent) = self.nodes.borrow()[*sibling].parent else {
            return;
        };
        match new_node {
            NodeOrText::AppendNode(node) => self.node_at(parent, Some(*sibling), node),
            NodeOrText::AppendText(text) => self.text_at(parent, Some(*sibling), &text),
        }
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        if let Data::Element {
            attrs: existing, ..
        } = &mut nodes[*target].data
        {
            measure::TAG.with(|t| *t.borrow_mut() = String::from("(merge)"));
            self.keep_attrs(existing, attrs, &self.merged_attributes_dropped, "(merge)");
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        Self::detach(&mut self.nodes.borrow_mut(), *target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let mut nodes = self.nodes.borrow_mut();
        let children = std::mem::take(&mut nodes[*node].children);
        for &child in &children {
            nodes[child].parent = Some(*new_parent);
        }
        nodes[*new_parent].children.extend(children);
    }
}

#[cfg(test)]
mod nesting_tests {
    use super::*;

    fn xhtml_page(body: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body>{body}</body></html>"
        )
    }

    fn read_as_xml(page: &str) -> bool {
        xhtml(page, &crate::Limits::DEFAULT, false).is_some()
    }

    #[test]
    fn only_elements_that_stay_open_count_towards_the_depth_of_an_xml_page() {
        let lookalikes = "<i>".repeat(MAX_PAGE_DEPTH * 2);
        for body in [
            format!("<!-- {lookalikes} -->"),
            format!("<![CDATA[{lookalikes}]]>"),
            format!("<?note {lookalikes}?>"),
            "<br/>".repeat(MAX_PAGE_DEPTH * 2),
            "<br class='a>b' />".repeat(MAX_PAGE_DEPTH * 2),
            "<i title='1/'>a</i>".repeat(MAX_PAGE_DEPTH * 2),
        ] {
            assert!(read_as_xml(&xhtml_page(&body)), "{}", &body[..20]);
        }
    }

    #[test]
    fn the_scan_and_the_xml_reader_agree_on_the_deepest_page() {
        // `html` is zero and `body` one, so this many more fit below them.
        let fits = MAX_PAGE_DEPTH - 1;
        let nested = |n: usize| xhtml_page(&format!("{}{}", "<i>".repeat(n), "</i>".repeat(n)));
        assert!(!xml_nests_deeper_than(&nested(fits), MAX_PAGE_DEPTH));
        assert!(read_as_xml(&nested(fits)));
        assert!(xml_nests_deeper_than(&nested(fits + 1), MAX_PAGE_DEPTH));
        assert!(!read_as_xml(&nested(fits + 1)));
    }

    #[test]
    fn xml_the_scan_cannot_follow_is_left_to_the_html_parser() {
        for body in ["<!-- never closed", "<![CDATA[ never closed", "<i title='"] {
            assert!(xml_nests_deeper_than(body, MAX_PAGE_DEPTH), "{body}");
        }
    }
}

#[cfg(test)]
mod source_fact_tests {
    use super::*;
    use crate::source_facts::ParsedSourceFacts;

    fn attr(local: &str, value: &str) -> Attribute {
        Attribute {
            name: QualName::new(None, html5ever::ns!(), local.into()),
            value: value.into(),
        }
    }

    fn element(sink: &Sink, attrs: Vec<Attribute>) -> Handle {
        sink.create_element(
            QualName::new(None, html5ever::ns!(html), "div".into()),
            attrs,
            ElementFlags::default(),
        )
    }

    #[test]
    fn both_attribute_paths_classify_all_rejections_after_duplicates() {
        for merge in [false, true] {
            let sink = Sink::new(100);
            let full: Vec<_> = (0..MAX_ATTRIBUTES)
                .map(|n| attr(&format!("a{n}"), "v"))
                .collect();
            let mut incoming = vec![attr("a0", &"x".repeat(MAX_ATTRIBUTE_LEN + 1))];
            incoming.extend([attr("new1", "v"), attr("a1", "v"), attr("new2", "v")]);
            let handle = if merge {
                let handle = element(&sink, full);
                sink.add_attrs_if_missing(&handle, incoming);
                handle
            } else {
                element(&sink, full.into_iter().chain(incoming).collect())
            };
            assert_eq!(sink.dropped_attributes.get(), if merge { 0 } else { 2 });
            assert_eq!(
                sink.merged_attributes_dropped.get(),
                if merge { 2 } else { 0 }
            );
            let nodes = sink.into_nodes();
            let Data::Element { attrs, .. } = &nodes[handle].data else {
                panic!()
            };
            assert_eq!(attrs.len(), MAX_ATTRIBUTES);
        }
    }

    #[test]
    fn both_paths_reject_oversized_new_but_not_oversized_existing() {
        for merge in [false, true] {
            let sink = Sink::new(100);
            let incoming = vec![
                attr("same", &"x".repeat(MAX_ATTRIBUTE_LEN + 1)),
                attr("new", &"x".repeat(MAX_ATTRIBUTE_LEN + 1)),
            ];
            if merge {
                let handle = element(&sink, vec![attr("same", "first")]);
                sink.add_attrs_if_missing(&handle, incoming);
            } else {
                element(
                    &sink,
                    vec![attr("same", "first")]
                        .into_iter()
                        .chain(incoming)
                        .collect(),
                );
            }
            assert_eq!(
                sink.dropped_attributes.get() + sink.merged_attributes_dropped.get(),
                1
            );
        }
    }

    #[test]
    fn namespace_uri_or_prefix_observed_before_any_filter_on_both_paths() {
        for merge in [false, true] {
            for namespace in [false, true] {
                for prefix in [false, true] {
                    let sink = Sink::new(100);
                    let mut incoming = attr("a0", &"x".repeat(MAX_ATTRIBUTE_LEN + 1));
                    incoming.name.ns = if namespace {
                        "urn:test".into()
                    } else {
                        html5ever::ns!()
                    };
                    incoming.name.prefix = prefix.then(|| "p".into());
                    let full: Vec<_> = (0..MAX_ATTRIBUTES)
                        .map(|n| attr(&format!("a{n}"), "v"))
                        .collect();
                    if merge {
                        let handle = element(&sink, full);
                        sink.add_attrs_if_missing(&handle, vec![incoming]);
                    } else {
                        element(&sink, full.into_iter().chain([incoming]).collect());
                    }
                    assert_eq!(sink.attr_namespace_discarded.get(), namespace || prefix);
                    assert_eq!(
                        sink.dropped_attributes.get() + sink.merged_attributes_dropped.get(),
                        0
                    );
                }
            }
        }
    }

    #[test]
    fn loss_accounting_saturates_on_both_paths() {
        let sink = Sink::new(100);
        sink.dropped_attributes.set(usize::MAX);
        sink.merged_attributes_dropped.set(usize::MAX);
        let handle = element(
            &sink,
            vec![attr("too_long", &"x".repeat(MAX_ATTRIBUTE_LEN + 1))],
        );
        sink.add_attrs_if_missing(
            &handle,
            vec![attr("other", &"x".repeat(MAX_ATTRIBUTE_LEN + 1))],
        );
        assert_eq!(sink.dropped_attributes.get(), usize::MAX);
        assert_eq!(sink.merged_attributes_dropped.get(), usize::MAX);
    }

    #[test]
    fn arena_scan_includes_detached_template_and_other_namespaces_once() {
        let sink = Sink::new(100);
        let parent = element(&sink, vec![]);
        let script = sink.create_element(
            QualName::new(None, html5ever::ns!(html), "script".into()),
            vec![],
            ElementFlags::default(),
        );
        sink.append(&parent, NodeOrText::AppendNode(script));
        sink.remove_from_parent(&script);
        sink.create_element(
            QualName::new(None, "urn:other".into(), "div".into()),
            vec![],
            ElementFlags::default(),
        );
        let mut template_flags = ElementFlags::default();
        template_flags.template = true;
        let template = sink.create_element(
            QualName::new(None, html5ever::ns!(html), "template".into()),
            vec![],
            template_flags,
        );
        let contents = sink.get_template_contents(&template);
        let input = sink.create_element(
            QualName::new(None, html5ever::ns!(html), "input".into()),
            vec![],
            ElementFlags::default(),
        );
        sink.append(&contents, NodeOrText::AppendNode(input));
        let mut facts = ParsedSourceFacts::from_sink(&sink, 0, false, false, false);
        facts.scan(&sink.into_nodes());
        assert!(facts.scan_completed);
        assert_eq!(facts.profile.scripts, 1);
        assert_eq!(facts.profile.forms, 1);
        assert_eq!(facts.profile.template, 1);
        assert_eq!(facts.profile.foreign_other, 1);
    }
}

#[cfg(test)]
mod profile_saturation_test {
    use super::*;
    use crate::source_facts::ParsedSourceFacts;

    #[test]
    fn saturated_profile_counts_cannot_wrap_to_zero() {
        let sink = Sink::new(100);
        sink.create_element(
            QualName::new(None, html5ever::ns!(html), "script".into()),
            vec![Attribute {
                name: QualName::new(None, html5ever::ns!(), "onclick".into()),
                value: "".into(),
            }],
            ElementFlags::default(),
        );
        let mut facts = ParsedSourceFacts::from_sink(&sink, 0, false, false, false);
        facts.profile.scripts = usize::MAX;
        facts.profile.interaction_attrs = usize::MAX;
        facts.scan(&sink.into_nodes());
        assert_eq!(facts.profile.scripts, usize::MAX);
        assert_eq!(facts.profile.interaction_attrs, usize::MAX);
    }
}

#[cfg(test)]
mod profile_mapping_tests {
    use super::*;
    use crate::source_facts::{ParsedSourceFacts, SourceProfile};

    #[test]
    fn every_refusing_html_tag_has_an_explicit_exact_profile_mapping() {
        type Mapping = (&'static [&'static str], fn(&SourceProfile) -> usize);
        let groups: &[Mapping] = &[
            (&["script"], |p| p.scripts),
            (
                &["form", "input", "button", "select", "textarea", "datalist"],
                |p| p.forms,
            ),
            (&["a", "area"], |p| p.links),
            (&["details", "summary"], |p| p.details_summary),
            (&["map"], |p| p.image_maps),
            (
                &[
                    "iframe", "frame", "frameset", "object", "embed", "applet", "noembed",
                    "noframes",
                ],
                |p| p.frames,
            ),
            (&["dialog"], |p| p.dialogs),
            (&["img", "picture", "source"], |p| p.images),
            (&["video", "audio", "track", "canvas"], |p| p.media),
            (&["link", "meta", "style"], |p| p.head_affecting),
            (&["template"], |p| p.template),
            (&["unknown", "custom-name", "noscript", "base"], |p| {
                p.unknown_custom
            }),
        ];
        for (tags, count) in groups {
            for tag in *tags {
                let sink = Sink::new(0);
                sink.create_element(
                    QualName::new(None, html5ever::ns!(html), (*tag).into()),
                    vec![],
                    ElementFlags::default(),
                );
                let mut f = ParsedSourceFacts::from_sink(&sink, 0, false, false, false);
                f.scan(&sink.into_nodes());
                assert_eq!(count(&f.profile), 1, "{tag}");
            }
        }
    }
}
