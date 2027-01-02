//! Reads HTML into the live document, a piece at a time.
//!
//! Reading stops at the end of every script, because the script may change the
//! document, or write more HTML that belongs right behind it, before the rest
//! may be read. The tree is lent to the parser for each piece and given back,
//! so a script that runs in between finds it where it always is.

use crate::patch::Patch;
pub use crate::plain::plain_document;
use crate::stream::{Filter, Pending, Place, Target};
use crate::text::Text;
use crate::tree::{
    script_flag, Attribute, Change, Data, Dom, NodeId, Quirks, Registry, Shadow, SlotAssignment,
    NO_REGISTRY,
};
use html5ever::buffer_queue::BufferQueue;
use html5ever::interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, Tracer, TreeSink};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::TokenizerResult;
use html5ever::{local_name, ns, LocalName, Namespace, QualName};
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};

pub struct Sink {
    dom: RefCell<Dom>,
    /// The document new nodes belong to.
    doc: NodeId,
    /// The one the parser believes it fills, which is another for markup that
    /// goes into a tree that is there already.
    page: NodeId,
    into: Option<Target>,
    text: Pending,
    /// Elements whose end has been read, for those who act on it.
    closed: RefCell<Vec<NodeId>>,
    /// Form controls and the form they were read inside of, which counts even
    /// when the markup put them elsewhere in the tree.
    line: Cell<u64>,
    /// The element that was made last, until it is put somewhere.
    fresh: Cell<Option<Fresh>>,
    /// Others that nobody has put anywhere yet. Where tags are closed in the
    /// wrong order, copies of elements are filled before they get a place.
    unplaced: RefCell<HashMap<NodeId, usize>>,
    /// How often the parser has looked at an open element. For every control,
    /// table and end that fits nothing it goes through all of them.
    looks: Cell<usize>,
    /// Custom elements made since the last look that have a definition.
    defined: RefCell<Vec<NodeId>>,
    /// The registry that shadow trees from the markup get, which is that of
    /// the document they end up in.
    of_shadows: Option<Registry>,
    /// Reading markup for some element, where the parser's idea of the form
    /// around a control does not count.
    in_fragment: bool,
    began: Cell<Option<NodeId>>,
    /// There is a drawing in the page, which may hold scripts too. The
    /// tokenizer knows only those of HTML.
    drawing: Cell<bool>,
    /// The templates being read whose contents go to a place kept for them, the
    /// innermost last.
    patches: RefCell<Vec<Patch>>,
    /// The tokenizer has just seen `<?`, which it takes for a comment.
    asked: Cell<bool>,
    /// The text is over, and what is unfinished now stays so.
    ending: Cell<bool>,
    /// Elements in formulas that hold HTML, as they said before the filter took
    /// the attribute away. How the text is read depends only on the text.
    hold_html: RefCell<HashSet<NodeId>>,
    /// An instruction without an end, which goes nowhere.
    unfinished: Cell<Option<NodeId>>,
    /// The `select` that is being read. The tree builder closes one without a
    /// word when an end or another control says so.
    select: Cell<Option<NodeId>>,
    /// The scripts in drawings that have not been read to their end.
    drawn: RefCell<Vec<NodeId>>,
    how: Reading,
}
/// What reading depends on, besides the text.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    /// Scripts run in this document, so a `noscript` holds text and nothing
    /// else.
    pub scripting: bool,
    /// Whether a `template` in a piece of a page may ask to become its parent's
    /// shadow tree. A whole document says so itself.
    pub shadows: bool,
    /// The scripts that are read never run.
    pub inert: bool,
    /// The custom elements a piece of a page knows, when they are not those of
    /// the place it is read for.
    pub registry: Option<Registry>,
}

pub struct Name<'a>(Ref<'a, QualName>);
impl std::fmt::Debug for Name<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl ElemName for Name<'_> {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

/// Gives an element that was just read the registry of the place it goes to, or
/// none where its tag asks for that.
pub(crate) fn registry_for(dom: &mut Dom, n: NodeId, parent: NodeId) {
    let without = dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html) && e.attrs.iter().any(|a| &*a.name.local == OWN_REGISTRY)
    });
    let registry = if without {
        NO_REGISTRY
    } else {
        dom.registry_at(parent)
    };
    let keep = registry == NO_REGISTRY
        && (without
            || dom.element(parent).is_some_and(|e| e.keep_no_registry)
            || dom.shadow(parent).is_some_and(|s| s.keep_no_registry));
    if let Some(e) = dom.element_mut(n) {
        e.registry = registry;
        e.keep_no_registry = keep;
    }
}

/// The attribute that keeps an element, and what is in it, without a registry
/// until a script gives it one.
pub const OWN_REGISTRY: &str = "customelementregistry";

fn convert(attrs: Vec<html5ever::Attribute>) -> impl Iterator<Item = Attribute> {
    attrs.into_iter().map(|mut a| {
        // The parser gives `xmlns` a prefix that is empty, which would show as
        // a colon in its name.
        a.name.prefix = a.name.prefix.filter(|p| !p.is_empty());
        Attribute {
            name: a.name,
            value: Text::from(&*a.value),
            node: None,
        }
    })
}

/// Whether an attribute of an `annotation-xml` says that there is HTML in it.
fn names_html(a: &Attribute) -> bool {
    let v = &a.value;
    a.name.ns == ns!()
        && a.name.local == local_name!("encoding")
        && (v.eq_ignore_case("text/html") || v.eq_ignore_case("application/xhtml+xml"))
}
fn says_html(attrs: &[Attribute]) -> bool {
    attrs.iter().any(names_html)
}

/// An element without a place, and how many changes there were before it was
/// made.
type Fresh = (NodeId, usize);

impl Sink {
    /// Whether an element gets its first place now.
    fn take_fresh(&self, n: NodeId) -> Option<usize> {
        match self.fresh.get() {
            Some((last, since)) if last == n => {
                self.fresh.set(None);
                Some(since)
            }
            _ => self.unplaced.borrow_mut().remove(&n),
        }
    }
    /// Which custom elements a new element knows follows from where it goes.
    fn take_registry(&self, dom: &mut Dom, n: NodeId, parent: NodeId) {
        registry_for(dom, n, parent);
        if dom.definition_of(n).is_some() {
            self.defined.borrow_mut().push(n);
        }
    }
    fn select_ends(&self) {
        if let Some(select) = self.select.take() {
            self.tree().select_ends(select);
        }
    }
    /// The tree, with all text in it that has been read so far.
    fn tree(&self) -> RefMut<'_, Dom> {
        let mut dom = self.dom.borrow_mut();
        self.text.flush(&mut dom);
        dom
    }
    /// Puts something where it goes in a tree that is there already. Without a
    /// place it goes nowhere.
    fn add_to(&self, t: &Target, place: Option<Place>, child: NodeOrText<NodeId>) {
        // Once something had no place to go to, nothing else goes anywhere.
        let place = place.filter(|_| !t.has_lost());
        let n = match child {
            NodeOrText::AppendText(s) => {
                let mut dom = self.dom.borrow_mut();
                // No text stands in a document, whatever the filter leaves out
                // between the two.
                let holds = |p: &Place| !matches!(dom.node(p.parent).data, Data::Document(_));
                if let Some(place) = place.filter(holds) {
                    self.text.add(&mut dom, place, &s);
                }
                return;
            }
            NodeOrText::AppendNode(n) if self.unfinished.get() == Some(n) => return,
            NodeOrText::AppendNode(n) => n,
        };
        let mut dom = self.tree();
        let since = self.take_fresh(n);
        let is_new = since.is_some() || !dom.is_element(n);
        let since = since.unwrap_or(dom.changes.len());
        let place = if is_new || !t.move_beside(n, place) {
            place
        } else {
            return;
        };
        let place = match is_new {
            true => t.admit(&mut dom, n, place),
            false => place,
        };
        let Some(place) = place else {
            if !is_new {
                return;
            }
            crate::stream::forget(&mut dom, n, since);
            return;
        };
        if is_new && self.begins_patch(&mut dom, n, place.parent) {
            return;
        }
        if dom.first(n).is_some() && dom.contains(n, place.parent) {
            // A script has moved the place into what is to go there.
            dom.remove(n);
            return;
        }
        if is_new {
            self.take_registry(&mut dom, n, place.parent);
            if t.is_out(place.parent, n) {
                crate::stream::forget(&mut dom, n, since);
            }
        }
        if fits(&dom, n, place.parent) {
            dom.insert(n, place.parent, place.before);
        }
    }
    /// Begins to fill the place that is kept for a template, if there is one.
    /// The template itself is not put anywhere then.
    fn begins_patch(&self, dom: &mut Dom, template: NodeId, parent: NodeId) -> bool {
        let Some(contents) = dom.element(template).and_then(|e| e.content) else {
            return false;
        };
        let name = match dom.attr(template, &local_name!("for")) {
            Some(t) if !t.is_empty() => t.clone(),
            _ => return false,
        };
        if dom.has_attr(template, &local_name!("src")) {
            dom.fetched.push(template);
            return false;
        }
        // What stands right in the body of the page may be for the head too.
        let scope = dom.parent(parent).filter(|&up| {
            let is_whole = match &self.into {
                Some(t) => t.place().parent != parent,
                None => !self.in_fragment,
            };
            is_whole
                && dom.is_html(parent, &local_name!("body"))
                && dom.document_element(self.doc) == Some(up)
        });
        let patch = dom.begin_patch(scope.unwrap_or(parent), &name, (template, contents));
        let found = patch.is_some();
        self.patches.borrow_mut().extend(patch);
        found
    }
    /// Who decides where the children of a node go. What the parser puts into
    /// its own document is only the root it wants for itself, unless it is this
    /// document that is being read.
    fn target_for(&self, parent: NodeId) -> Option<&Target> {
        let t = self.into.as_ref()?;
        (parent != self.page || t.root.get() == Some(parent)).then_some(t)
    }
    fn add(&self, parent: NodeId, before: Option<NodeId>, child: NodeOrText<NodeId>) {
        if let Some(t) = self.target_for(parent) {
            let dom = self.dom.borrow();
            let patches = self.patches.borrow();
            let patch = patches.iter().rev().find(|p| p.contents == parent);
            let place = match patch.map(|p| p.place(&dom)) {
                Some((parent, before)) => Some(Place { parent, before }),
                None => t.inside(&dom, parent),
            };
            drop((dom, patches));
            return self.add_to(t, place, child);
        }
        let dom = self.dom.borrow();
        let patches = self.patches.borrow();
        let patch = patches.iter().rev().find(|p| p.contents == parent);
        let (parent, before) = patch.map_or((parent, before), |p| p.place(&dom));
        drop((dom, patches));
        let n = match child {
            NodeOrText::AppendNode(n) if self.unfinished.get() == Some(n) => return,
            NodeOrText::AppendNode(n) => n,
            NodeOrText::AppendText(t) => {
                let mut dom = self.dom.borrow_mut();
                if !matches!(dom.node(parent).data, Data::Document(_)) {
                    self.text.add(&mut dom, Place { parent, before }, &t);
                }
                return;
            }
        };
        let mut dom = self.tree();
        if self.take_fresh(n).is_some() {
            if self.begins_patch(&mut dom, n, parent) {
                return;
            }
            self.take_registry(&mut dom, n, parent);
        }
        if dom.parent(n).is_some() {
            dom.remove(n);
        }
        if fits(&dom, n, parent) {
            dom.insert(n, parent, before);
        }
    }
}

/// Scripts can move what is half read, so that something would go into itself,
/// or into a document that has its element already. Then it goes nowhere.
fn fits(dom: &Dom, n: NodeId, parent: NodeId) -> bool {
    if !dom.is_element(n) {
        return true;
    }
    if matches!(dom.node(parent).data, Data::Document(_)) {
        return dom.document_element(parent).is_none();
    }
    let e = dom.element(n);
    let is_empty = dom.first(n).is_none()
        && e.is_some_and(|e| {
            let has_content = e.content.is_some_and(|c| dom.first(c).is_some());
            e.shadow.is_none() && !has_content
        });
    is_empty && n != parent || !dom.holds(n, parent)
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = Self;
    type ElemName<'a> = Name<'a>;

    fn finish(self) -> Self {
        self
    }
    fn parse_error(&self, what: Cow<'static, str>) {
        if what == "Saw ? in state TagOpen" {
            self.asked.set(true);
        }
    }
    fn get_document(&self) -> NodeId {
        self.page
    }
    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Name<'a> {
        self.looks.set(self.looks.get() + 1);
        Name(Ref::map(self.dom.borrow(), |d| {
            &d.element(*target)
                .expect("the parser asks about elements")
                .name
        }))
    }
    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<html5ever::Attribute>,
        _: ElementFlags,
    ) -> NodeId {
        let mut dom = self.dom.borrow_mut();
        let since = dom.changes.len();
        // The first is the root the parser wants for itself.
        let first = self.into.as_ref().filter(|t| t.root.get().is_none());
        let doc = if first.is_some() { self.page } else { self.doc };
        let attrs: Vec<Attribute> = convert(attrs).collect();
        let is_annotation = name.local == local_name!("annotation-xml");
        let holds_html = is_annotation && self.into.is_some() && says_html(&attrs);
        let attrs = match &self.into {
            Some(t) => attrs.into_iter().filter(|a| t.allows(&name, a)).collect(),
            None => attrs.into_iter().collect(),
        };
        let id = dom.make_element(doc, name);
        if let Some(t) = first {
            t.root.set(Some(id));
        }
        if holds_html {
            self.hold_html.borrow_mut().insert(id);
        }
        let e = dom.element_mut(id).expect("just made");
        e.attrs = attrs;
        let is = e
            .attrs
            .iter()
            .find(|a| &*a.name.local == "is" && a.name.ns == ns!())
            .map(|a| LocalName::from(a.value.to_str()));
        if let Some(e) = dom.element_mut(id) {
            if e.name.local == local_name!("script") {
                e.script = if self.how.inert {
                    script_flag::STARTED
                } else {
                    script_flag::PARSED | script_flag::NOT_ASYNC
                };
            } else if e.name.local == local_name!("style") && e.name.ns == ns!(html) {
                // Only of this kind the parser always says when it ends. One
                // in a drawing may be left behind without a word.
                e.script = script_flag::OPEN;
            }
        }
        if dom.is_html(id, &local_name!("select")) {
            self.select.set(Some(id));
            dom.select_begins(id);
        }
        if let Some(is) = is {
            dom.set_is(id, is);
        }
        if let Some(e) = dom.element(id).filter(|e| e.name.ns == ns!(svg)) {
            self.drawing.set(true);
            if e.name.local == local_name!("script") {
                self.drawn.borrow_mut().push(id);
            }
        }
        if dom.element(id).is_some_and(|e| e.name.ns == ns!(html)) {
            // It has broken out of the drawing, along with the scripts there.
            self.drawn.borrow_mut().clear();
        }
        if let Some((n, since)) = self.fresh.replace(Some((id, since))) {
            self.unplaced.borrow_mut().insert(n, since);
        }
        dom.note_handlers(id);
        let fetches = dom
            .local(id)
            .is_some_and(|l| matches!(&**l, "img" | "audio" | "video" | "input"));
        if fetches && dom.element(id).is_some_and(|e| !e.attrs.is_empty()) {
            dom.changes.push(crate::tree::Change::Read(id));
        }
        id
    }
    fn create_comment(&self, text: StrTendril) -> NodeId {
        let asked = self.asked.take();
        let found = asked.then(|| crate::instruction::from_markup(&text));
        let is_cut = self.ending.get()
            && (found.as_ref().is_some_and(|f| f.is_some()) || (asked && text.len() == 1));
        let data = match found.flatten() {
            Some(i) => Data::Instruction(Box::new(i)),
            None => Data::Comment(Text::from(&*text)),
        };
        let n = self.dom.borrow_mut().make(Some(self.doc), data);
        if is_cut {
            self.unfinished.set(Some(n));
        }
        n
    }
    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        let data = Data::Instruction(Box::new((Text::from(&*target), Text::from(&*data))));
        self.dom.borrow_mut().make(Some(self.doc), data)
    }
    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        self.add(*parent, None, child);
    }
    fn append_before_sibling(&self, sibling: &NodeId, child: NodeOrText<NodeId>) {
        if let Some(t) = &self.into {
            let place = t.before(&self.dom.borrow(), *sibling);
            return self.add_to(t, place, child);
        }
        let parent = self.dom.borrow().parent(*sibling);
        if let Some(parent) = parent {
            self.add(parent, Some(*sibling), child);
        }
    }
    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let dom = self.dom.borrow();
        let is_there = match &self.into {
            Some(t) => t.has(&dom, *element),
            None => dom.parent(*element).is_some(),
        };
        // A script may have put the table right into a template. What goes there
        // is read into its contents, where nothing stands behind it.
        let around = dom.parent(*element).and_then(|p| dom.element(p));
        let contents = around.and_then(|e| e.content);
        drop(dom);
        if let Some(parent) = contents {
            return match &self.into {
                Some(t) => {
                    let place = Place {
                        parent,
                        before: None,
                    };
                    self.add_to(t, Some(place), child)
                }
                None => self.add(parent, None, child),
            };
        }
        if is_there {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev, child);
        }
    }
    fn append_doctype_to_document(&self, name: StrTendril, public: StrTendril, system: StrTendril) {
        let mut dom = self.dom.borrow_mut();
        // A script may have been here first.
        let taken = |c: NodeId| matches!(dom.node(c).data, Data::Doctype(_) | Data::Element(_));
        if dom.children(self.page).any(taken) {
            return;
        }
        let data = [&name, &public, &system].map(|t| Text::from(&**t));
        let n = dom.make(Some(self.page), Data::Doctype(Box::new(data)));
        dom.append(n, self.page);
    }
    fn mark_script_already_started(&self, node: &NodeId) {
        // In a fragment every script hears this when it begins, and once more
        // when it is the one that the end of the text cuts off.
        let begins = self.in_fragment && self.began.replace(Some(*node)) != Some(*node);
        if begins && !self.how.inert {
            return;
        }
        if let Some(e) = self.dom.borrow_mut().element_mut(*node) {
            e.script |= script_flag::STARTED;
            if !begins {
                e.script |= script_flag::CUT;
            }
        }
    }
    fn pop(&self, node: &NodeId) {
        let is_option = self.dom.borrow().is_html(*node, &local_name!("option"));
        if is_option {
            self.tree().show_option(*node);
        }
        if self.select.get() == Some(*node) {
            self.select_ends();
        }
        self.dom.borrow_mut().closed(*node);
        self.closed.borrow_mut().push(*node);
    }
    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        let dom = self.dom.borrow();
        dom.element(*target)
            .and_then(|e| e.content)
            .unwrap_or(*target)
    }
    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }
    fn set_quirks_mode(&self, mode: QuirksMode) {
        let mut dom = self.dom.borrow_mut();
        // An address that is empty is as good as none.
        let is_old = |c: NodeId| match &dom.node(c).data {
            Data::Doctype(d) => {
                let public = d[1].to_str().to_ascii_lowercase();
                d[2].is_empty()
                    && (public.starts_with("-//w3c//dtd html 4.01 frameset//")
                        || public.starts_with("-//w3c//dtd html 4.01 transitional//"))
            }
            _ => false,
        };
        let mode = match dom.children(self.page).any(is_old) {
            true => QuirksMode::Quirks,
            false => mode,
        };
        let bare = !dom
            .children(self.page)
            .any(|c| matches!(dom.node(c).data, Data::Doctype(_)));
        if let Some(d) = dom.document_mut(self.page) {
            // Text and pictures, and pages that stand in an attribute, are not
            // from the old days for saying nothing about it.
            let made = d.content_type != "text/html" || d.url == "about:srcdoc";
            d.quirks = match mode {
                _ if bare && made => Quirks::No,
                QuirksMode::NoQuirks => Quirks::No,
                QuirksMode::LimitedQuirks => Quirks::Limited,
                QuirksMode::Quirks => Quirks::Quirks,
            };
        }
    }
    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<html5ever::Attribute>) {
        let mut dom = self.dom.borrow_mut();
        let Some(tag) = dom.element(*target).map(|e| e.name.clone()) else {
            return;
        };
        for a in convert(attrs) {
            if self.into.as_ref().is_some_and(|t| !t.allows(&tag, &a)) {
                continue;
            }
            if dom.attr_ns(*target, &a.name.ns, &a.name.local).is_none() {
                dom.append_attr(*target, a);
            }
        }
    }
    fn associate_with_form(&self, target: &NodeId, form: &NodeId, _: (&NodeId, Option<&NodeId>)) {
        if !self.in_fragment {
            self.dom.borrow_mut().owned.push((*target, *form));
        }
    }
    fn remove_from_parent(&self, target: &NodeId) {
        let mut dom = self.tree();
        // All but `body` are only on their way to another place, and stay where
        // they are when that is gone.
        if self.into.is_none() || dom.is_html(*target, &local_name!("body")) {
            dom.remove(*target);
        }
    }
    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        if self.into.as_ref().is_some_and(Target::has_lost) {
            return;
        }
        let mut dom = self.tree();
        let children: Vec<NodeId> = dom.children(*node).collect();
        for c in children {
            dom.remove(c);
            dom.append(c, *new_parent);
        }
        if let Some(t) = &self.into {
            t.move_inside(*node, *new_parent);
        }
    }
    fn is_mathml_annotation_xml_integration_point(&self, node: &NodeId) -> bool {
        let dom = self.dom.borrow();
        dom.element(*node)
            .is_some_and(|e| e.attrs.iter().any(names_html))
            || self.hold_html.borrow().contains(node)
    }
    fn set_current_line(&self, line: u64) {
        self.line.set(line);
    }
    fn allow_declarative_shadow_roots(&self, parent: &NodeId) -> bool {
        if self.into.is_some() {
            return self.how.shadows;
        }
        let dom = self.dom.borrow();
        dom.document(dom.node(*parent).doc)
            .is_some_and(|d| d.declarative_shadows)
    }
    fn attach_declarative_shadow(
        &self,
        host: &NodeId,
        template: &NodeId,
        attrs: &[html5ever::Attribute],
    ) -> bool {
        let mut dom = self.tree();
        if self.into.as_ref().is_some_and(|t| t.is_beside(*host)) {
            return false;
        }
        if let Some(t) = &self.into {
            // The filter may think nothing of the template, or of what makes it
            // a shadow tree.
            let mode = LocalName::from("shadowrootmode");
            if !t.wants(&dom, *template) || !dom.has_attr(*template, &mode) {
                return false;
            }
        }
        // Not all that stands in the markup need have got through.
        let is_there = |a: &&html5ever::Attribute| {
            self.into.is_none() || dom.attr_ns(*template, &a.name.ns, &a.name.local).is_some()
        };
        let attrs: Vec<_> = attrs.iter().filter(is_there).collect();
        let attr = |name: &str| attrs.iter().find(|a| &*a.name.local == name);
        let set = |name: &str| attr(name).is_some();
        let own = set("shadowrootcustomelementregistry");
        let shadow = Shadow {
            host: *host,
            open: attr("shadowrootmode").is_some_and(|a| a.value.eq_ignore_ascii_case("open")),
            delegates_focus: set("shadowrootdelegatesfocus"),
            slots: match attr("shadowrootslotassignment") {
                Some(a) if a.value.eq_ignore_ascii_case("manual") => SlotAssignment::Manual,
                _ => SlotAssignment::Named,
            },
            clonable: set("shadowrootclonable"),
            serializable: set("shadowrootserializable"),
            declarative: true,
            available_to_internals: true,
            registry: match self.of_shadows {
                _ if own => NO_REGISTRY,
                Some(r) => r,
                None => dom.registry_at(self.doc),
            },
            keep_no_registry: own,
            reference_target: attr("shadowrootreferencetarget").map(|a| Text::from(&*a.value)),
            sheets: attr("shadowrootadoptedstylesheets").map(|a| Text::from(&*a.value)),
        };
        if dom.may_have_shadow(*host).is_err()
            || dom.element(*host).is_some_and(|e| e.shadow.is_some())
        {
            return false;
        }
        let root = dom.attach_shadow(shadow);
        // What follows is read into the template's contents, which are now the
        // shadow tree. The template itself goes nowhere.
        if let Some(e) = dom.element_mut(*template) {
            e.content = Some(root);
        }
        true
    }
    // Called for one way an option can end, for which `pop` is not.
    fn maybe_clone_an_option_into_selectedcontent(&self, option: &NodeId) {
        self.tree().show_option(*option);
    }
}

/// The tree builder, watched for the end of the templates whose contents go
/// elsewhere. It says nothing about that itself.
struct Reader(TreeBuilder<NodeId, Sink>, Depth);

/// Elements are read into one another so deep and no deeper. What follows goes
/// beside the innermost one, as everybody does it: a page of tags without end
/// would take a time that grows with the square of their number.
const DEEPEST: usize = 512;

#[derive(Default)]
struct Depth {
    /// No less than the number of elements that are open.
    open: Cell<usize>,
    /// The names of those that were closed to make room. Their own ends come
    /// later and have nothing to end.
    closed: RefCell<Vec<LocalName>>,
}
/// Those whose end closes nothing but what is in them, and that the parser
/// looks through when it asks what is open.
fn may_close(name: &LocalName) -> bool {
    let s = &**name;
    matches!(
        s,
        "a" | "abbr"
            | "address"
            | "article"
            | "aside"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "blockquote"
            | "center"
            | "cite"
            | "code"
            | "dd"
            | "del"
            | "details"
            | "dfn"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "font"
            | "footer"
            | "form"
            | "header"
            | "hgroup"
            | "i"
            | "ins"
            | "kbd"
            | "label"
            | "li"
            | "listing"
            | "main"
            | "mark"
            | "menu"
            | "nav"
            | "nobr"
            | "ol"
            | "output"
            | "p"
            | "pre"
            | "q"
            | "s"
            | "samp"
            | "search"
            | "section"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "summary"
            | "sup"
            | "time"
            | "tt"
            | "u"
            | "ul"
            | "var"
    ) || s.contains('-')
}
impl std::ops::Deref for Reader {
    type Target = TreeBuilder<NodeId, Sink>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Reader {
    /// Counts what is open, and closes the innermost element where another one
    /// would go too deep. True for an end that has come before.
    fn keep_shallow(&self, token: &Token, line: u64) -> bool {
        let Token::TagToken(t) = token else {
            return false;
        };
        let d = &self.1;
        if t.kind == TagKind::EndTag {
            let mut closed = d.closed.borrow_mut();
            if !closed.is_empty() && d.open.get() < DEEPEST {
                if closed.last() == Some(&t.name) {
                    closed.pop();
                    return true;
                }
                closed.clear();
            }
            d.open.set(d.open.get().saturating_sub(1));
            return false;
        }
        d.open.set(d.open.get() + 1);
        if d.open.get() <= DEEPEST || t.self_closing {
            return false;
        }
        let all = Handles(RefCell::new(Vec::new()));
        self.0.trace_handles(&all);
        let all = all.0.into_inner();
        // The document comes first, then what is open from the outside in, and
        // then others that are not each in the one before.
        let name = {
            let dom = self.sink.dom.borrow();
            let open = all.get(1..).unwrap_or(&[]);
            let within = |w: &[NodeId]| dom.parent(w[1]) == Some(w[0]);
            let count = 1 + open.windows(2).take_while(|w| within(w)).count();
            if count >= DEEPEST {
                let last = dom.element(open[count - 1]).filter(|_| may_close(&t.name));
                let name = last.map(|e| e.name.local.clone()).filter(may_close);
                if name.is_none() {
                    // Tables within tables go on. They are counted again when
                    // there are many more.
                    d.open.set(0);
                }
                name
            } else {
                d.open.set(count + 1);
                None
            }
        };
        if let Some(name) = name {
            let end = Tag {
                kind: TagKind::EndTag,
                name: name.clone(),
                self_closing: false,
                attrs: Vec::new(),
                had_duplicate_attributes: false,
            };
            // Nothing that is closed here asks for anything.
            let _ = self.0.process_token(Token::TagToken(end), line);
            d.closed.borrow_mut().push(name);
            d.open.set(DEEPEST);
        }
        false
    }
    /// Ends the patches of all templates but those that are still open.
    fn end_patches(&self, open: &[NodeId]) {
        let mut dom = self.sink.tree();
        let all = std::mem::take(&mut *self.sink.patches.borrow_mut());
        for p in all {
            if open.contains(&p.template) {
                self.sink.patches.borrow_mut().push(p);
            } else {
                p.finish(&mut dom);
            }
        }
    }
}
impl TokenSink for Reader {
    type Handle = NodeId;
    fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<NodeId> {
        // One tag can stand for thousands of elements, so every one is a
        // reason to look. The end still closes what is open.
        if self.sink.dom.borrow().is_full() && !matches!(token, Token::EOFToken) {
            self.sink.dom.borrow_mut().cut_short();
            return TokenSinkResult::Continue;
        }
        // Text goes on over what is not text only as a change to what is there,
        // even when that does nothing else.
        if !matches!(
            token,
            Token::CharacterTokens(_) | Token::NullCharacterToken | Token::ParseError(_)
        ) {
            drop(self.sink.tree());
        }
        let ends = !self.sink.patches.borrow().is_empty()
            && matches!(&token, Token::TagToken(t)
                if t.kind == TagKind::EndTag && t.name == local_name!("template"));
        if self.keep_shallow(&token, line) {
            return TokenSinkResult::Continue;
        }
        // The only tags that can close a `select`. Those that come most often
        // in one do not, and are not worth a look at all that is open.
        let may_close = self.sink.select.get().is_some()
            && matches!(&token, Token::TagToken(t) if match t.kind {
                TagKind::EndTag => !matches!(&*t.name, "option" | "optgroup" | "button"),
                TagKind::StartTag => matches!(&*t.name, "select" | "input"),
            });
        let before = self.sink.select.get();
        let result = self.0.process_token(token, line);
        if may_close {
            let open = Handles(RefCell::new(Vec::new()));
            self.0.trace_handles(&open);
            if before.is_some_and(|s| !open.0.borrow().contains(&s)) {
                self.sink.select_ends();
            }
        }
        if ends {
            let open = Handles(RefCell::new(Vec::new()));
            self.0.trace_handles(&open);
            self.end_patches(&open.0.into_inner());
        }
        result
    }
    fn end(&self) {
        self.0.end();
        if !self.sink.patches.borrow().is_empty() {
            self.end_patches(&[]);
        }
    }
    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.0
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// Why reading paused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// All the text there was has been read.
    Hungry,
    /// Enough for once, and there is more to read. Somebody may have something
    /// to do that cannot wait.
    More,
    /// This script's end has been read, and it runs before anything after it.
    Script(NodeId),
    /// This custom element was just made and put in its place. Its constructor
    /// runs before anything in it is read.
    Custom(NodeId),
}

pub struct HtmlParser {
    tokenizer: Tokenizer<Reader>,
    /// Text not read yet: what came from outside first, then what each of the
    /// running scripts wrote, which goes in front of the ones before.
    input: Vec<BufferQueue>,
    /// The text at hand ends inside a tag that has to be read whole, so there
    /// is no use in going on before more comes.
    stuck: bool,
    /// No more text will come from outside.
    ended: bool,
    pace: Pace,
}

/// How much text the parser gets at once. It cannot be stopped in between, and
/// deep in a page a little text may take as long as a long page elsewhere.
struct Pace {
    /// So many bytes.
    piece: usize,
    /// How often it looked at open elements since somebody else had a turn.
    looks: usize,
}
impl Pace {
    /// Looks at open elements in one go, some hundredths of a second on a
    /// reader.
    pub const MOST: usize = 200_000;
    const PIECE: [usize; 2] = [16, 4096];
    const NEW: Pace = Pace {
        piece: Pace::PIECE[1],
        looks: 0,
    };
    /// Notes what a piece has cost.
    fn took(&mut self, bytes: usize, looks: usize) {
        self.looks += looks;
        let next = bytes * (Self::MOST / 2) / looks.max(1);
        // It may get deeper within the next piece too.
        let next = next.min(self.piece * 2);
        self.piece = next.clamp(Self::PIECE[0], Self::PIECE[1]);
    }
    fn is_over(&self) -> bool {
        self.looks >= Self::MOST
    }
}
/// The start of some text, about this long.
fn piece_of(text: &str, most: usize) -> usize {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    end
}

enum Found {
    Nothing,
    /// Where the tag ends.
    End(usize),
    /// Where a tag begins whose end is not there.
    Open(usize),
}
/// Looks for the first tag, at or after `from`, that may make a custom
/// element, begin a drawing, or end a script in one. What looks like one but stands in a comment or a script is found
/// too, which does no harm.
fn special_tag(dom: &Dom, text: &str, from: usize, drawing: bool) -> Found {
    let bytes = text.as_bytes();
    let mut at = from;
    while let Some(i) = text[at..].find('<') {
        let start = at + i;
        let name = start + 1;
        let ends = |b: &u8| b.is_ascii_whitespace() || matches!(b, b'/' | b'>' | b'<');
        let closing = usize::from(bytes.get(name) == Some(&b'/'));
        let after = bytes[name + closing..].iter().position(ends);
        let Some(len) = after.map(|n| n + closing) else {
            return if bytes.len() - name < 200 {
                Found::Open(start)
            } else {
                Found::Nothing
            };
        };
        at = name + len;
        let known = len > 0 && {
            let tag = &text[name..at];
            let own = tag.trim_start_matches('/');
            if own.eq_ignore_ascii_case("svg") || (drawing && own.eq_ignore_ascii_case("script")) {
                true
            } else if tag.bytes().any(|b| b.is_ascii_uppercase()) {
                dom.is_defined_tag(&LocalName::from(tag.to_ascii_lowercase()))
            } else {
                dom.is_defined_tag(&LocalName::from(tag))
            }
        };
        if !known {
            continue;
        }
        let (mut quote, mut last) = (None, b' ');
        for (j, &b) in bytes.iter().enumerate().skip(at) {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => continue,
                None if b == b'>' => return Found::End(j + 1),
                None if (b == b'"' || b == b'\'') && last == b'=' => quote = Some(b),
                None => {}
            }
            if !b.is_ascii_whitespace() {
                last = b;
            }
        }
        return Found::Open(start);
    }
    Found::Nothing
}

/// Whether text ends in the tag that ends a script in a drawing.
fn ends_script(text: &str) -> bool {
    let tag = text.rfind('<').map_or("", |i| &text[i + 1..]);
    let is = |t: &str| t.get(..6).is_some_and(|t| t.eq_ignore_ascii_case("script"));
    tag.strip_prefix('/').is_some_and(is) || (is(tag) && tag.ends_with("/>"))
}

struct Handles(RefCell<Vec<NodeId>>);
impl Tracer for Handles {
    type Handle = NodeId;
    fn trace_handle(&self, n: &NodeId) {
        self.0.borrow_mut().push(*n);
    }
}

/// A mark of the byte order is gone where bytes became text. In text it is a
/// letter like others, also at the start of a piece, which is where it would be
/// taken out. Pages compare what they wrote with what was read.
fn as_it_is() -> TokenizerOpts {
    TokenizerOpts {
        discard_bom: false,
        ..TokenizerOpts::default()
    }
}
impl HtmlParser {
    /// Reads a whole page into `doc`.
    pub fn new(doc: NodeId, how: Reading) -> HtmlParser {
        Self::with(Self::sink(doc, how, None))
    }
    /// The same, but leaves out what a filter does not want.
    pub fn filtered(doc: NodeId, how: Reading, filter: Box<dyn Filter>) -> HtmlParser {
        let mut sink = Self::sink(doc, how, None);
        sink.into = Some(Target::whole(doc, filter));
        Self::with(sink)
    }
    fn with(sink: Sink) -> HtmlParser {
        let how = sink.how;
        let builder = TreeBuilder::new(sink, Self::options(how.scripting, QuirksMode::NoQuirks));
        HtmlParser {
            tokenizer: Tokenizer::new(Reader(builder, Depth::default()), as_it_is()),
            input: vec![BufferQueue::default()],
            stuck: false,
            ended: false,
            pace: Pace::NEW,
        }
    }
    /// Reads markup as if it stood in `context`, piece by piece, into a place
    /// in the tree.
    pub fn into(
        dom: &mut Dom,
        context: NodeId,
        place: Place,
        how: Reading,
        filter: Option<Box<dyn Filter>>,
    ) -> HtmlParser {
        let context = dom.shadow(context).map_or(context, |s| s.host);
        let owner = dom.node(place.parent).doc;
        let before = dom.changes.len();
        let registry = dom.registry_at(place.parent);
        let page = stand_in(dom, owner, registry, how.shadows);
        let mut sink = Self::sink(owner, how, Some(dom.registry_at(owner)));
        sink.page = page;
        sink.into = Some(Target::new(place, filter));
        let tokenizer = inside(dom, context, sink);
        // The root element is nobody's business.
        dom.changes.truncate(before);
        HtmlParser {
            tokenizer,
            input: vec![BufferQueue::default()],
            stuck: false,
            ended: false,
            pace: Pace::NEW,
        }
    }
    fn sink(doc: NodeId, how: Reading, of_shadows: Option<Registry>) -> Sink {
        Sink {
            dom: RefCell::new(Dom::new()),
            doc,
            page: doc,
            into: None,
            text: Pending::default(),
            closed: RefCell::new(Vec::new()),
            line: Cell::new(1),
            fresh: Cell::new(None),
            unplaced: RefCell::default(),
            looks: Cell::new(0),
            defined: RefCell::new(Vec::new()),
            of_shadows,
            in_fragment: false,
            began: Cell::new(None),
            drawing: Cell::new(false),
            drawn: RefCell::new(Vec::new()),
            patches: RefCell::new(Vec::new()),
            asked: Cell::new(false),
            ending: Cell::new(false),
            hold_html: RefCell::default(),
            unfinished: Cell::new(None),
            select: Cell::new(None),
            how,
        }
    }
    fn options(scripting_enabled: bool, quirks_mode: QuirksMode) -> TreeBuilderOpts {
        TreeBuilderOpts {
            scripting_enabled,
            quirks_mode,
            ..TreeBuilderOpts::default()
        }
    }

    fn with_tree<T>(&self, dom: &mut Dom, run: impl FnOnce(&Self) -> T) -> T {
        std::mem::swap(&mut *self.tokenizer.sink.sink.dom.borrow_mut(), dom);
        let r = run(self);
        drop(self.tokenizer.sink.sink.tree());
        std::mem::swap(&mut *self.tokenizer.sink.sink.dom.borrow_mut(), dom);
        r
    }

    /// Adds text at the end of everything, as it comes from outside.
    pub fn push(&mut self, text: &str) {
        let text = StrTendril::from(text);
        if !text.is_empty() {
            self.input[0].push_back(text);
            self.stuck = false;
        }
    }
    /// Adds text where a script writes: before all that has not been read.
    /// What scripts wrote earlier, and is not read either, stays before it.
    pub fn write(&mut self, text: &str) {
        let text = StrTendril::from(text);
        if !text.is_empty() {
            self.input[self.input.len() - 1].push_back(text);
            self.stuck = false;
        }
    }
    /// A script that was read here is about to run. What it writes goes right
    /// behind it.
    pub fn begin_script(&mut self) {
        self.stuck = false;
        self.input.push(BufferQueue::default());
    }
    /// The script is done. What it wrote and nobody has read yet is now part
    /// of the text around it.
    pub fn end_script(&mut self) {
        if self.input.len() < 2 {
            return;
        }
        self.stuck = false;
        let left = self.input.pop().unwrap_or_default();
        let around = &self.input[self.input.len() - 1];
        let mut pieces = Vec::new();
        while let Some(t) = left.pop_front() {
            pieces.push(t);
        }
        for t in pieces.into_iter().rev() {
            around.push_front(t);
        }
    }
    /// How many scripts read here are running, one inside the other.
    pub fn depth(&self) -> usize {
        self.input.len() - 1
    }
    /// Whether there is anything to read before the place scripts write at.
    pub fn has_text(&self) -> bool {
        !self.stuck && !self.input[self.input.len() - 1].is_empty()
    }
    /// Reads until a script ends or the text runs out.
    pub fn step(&mut self, dom: &mut Dom) -> Step {
        let last = self.input.len() - 1;
        self.pace.looks = 0;
        self.tokenizer.sink.sink.defined.borrow_mut().clear();
        let result = self.feed_with_care(dom, last);
        let made = self.tokenizer.sink.sink.defined.borrow_mut().pop();
        match (result, made) {
            (TokenizerResult::Script(node), _) => Step::Script(node),
            (_, Some(made)) => Step::Custom(made),
            (TokenizerResult::EncodingIndicator(_), _) => self.step(dom),
            (TokenizerResult::Done, _) if self.pace.is_over() && self.has_text() => Step::More,
            (TokenizerResult::Done, _) => Step::Hungry,
        }
    }
    /// The next tag after which something may have to happen before the rest is
    /// read.
    fn special_tag(&self, dom: &Dom, text: &str, from: usize) -> Found {
        let drawing = &self.tokenizer.sink.sink.drawing;
        if dom.definitions.is_empty() && !drawing.get() && !text.contains("<svg") {
            return Found::Nothing;
        }
        special_tag(dom, text, from, drawing.get())
    }
    /// Reads on, but stops right behind the start tag of every custom element
    /// that has a definition, and behind scripts in drawings.
    fn feed_with_care(&mut self, dom: &mut Dom, last: usize) -> TokenizerResult<NodeId> {
        while let Some(mut text) = self.input[last].pop_front() {
            let mut found = self.special_tag(dom, &text, 0);
            while let Found::Open(at) = found {
                let Some(more) = self.input[last].pop_front() else {
                    break;
                };
                text.push_tendril(&more);
                found = self.special_tag(dom, &text, at);
            }
            let end = match found {
                Found::Nothing => piece_of(&text, self.pace.piece),
                Found::End(at) => at,
                // The rest of the tag is still on its way. What gets as long as
                // this is no tag.
                Found::Open(at) if !self.ended && text.len() - at < 1 << 16 => at,
                Found::Open(_) => text.len(),
            };
            let part = |from: usize, to: usize| text.subtendril(from as u32, (to - from) as u32);
            if end < text.len() {
                self.input[last].push_front(part(end, text.len()));
            }
            if end == 0 {
                self.stuck = true;
                break;
            }
            let queue = BufferQueue::default();
            queue.push_back(part(0, end));
            self.tokenizer.sink.sink.looks.set(0);
            let result = self.with_tree(dom, |p| p.tokenizer.feed(&queue));
            let looks = self.tokenizer.sink.sink.looks.replace(0);
            self.pace.took(end, looks);
            // Something is left when a script ended in between.
            let rest: Vec<StrTendril> = std::iter::from_fn(|| queue.pop_front()).collect();
            for t in rest.into_iter().rev() {
                self.input[last].push_front(t);
            }
            let sink = &self.tokenizer.sink.sink;
            if matches!(result, TokenizerResult::Done) && ends_script(&text[..end]) {
                if let Some(n) = sink.drawn.borrow_mut().pop() {
                    return TokenizerResult::Script(n);
                }
            }
            let made = !sink.defined.borrow().is_empty();
            if made || self.pace.is_over() || !matches!(result, TokenizerResult::Done) {
                return result;
            }
        }
        TokenizerResult::Done
    }
    /// No more text will come from outside, so what looks unfinished will stay
    /// so.
    pub fn finish(&mut self) {
        self.ended = true;
        self.stuck = false;
    }
    /// The text has ended: closes what is still open.
    pub fn end(&mut self, dom: &mut Dom) {
        self.tokenizer.sink.sink.ending.set(true);
        self.with_tree(dom, |p| p.tokenizer.end());
    }
    /// The nodes the parser will come back to, which have to live until it has.
    pub fn held(&self) -> Vec<NodeId> {
        let h = Handles(RefCell::new(Vec::new()));
        self.tokenizer.sink.trace_handles(&h);
        let mut all = h.0.into_inner();
        let sink = &self.tokenizer.sink.sink;
        all.extend_from_slice(&sink.drawn.borrow());
        all.extend(sink.into.iter().flat_map(Target::held));
        all.push(sink.page);
        all.extend(sink.patches.borrow().iter().flat_map(Patch::held));
        all
    }
    /// Whether the place in the tree that this markup goes to is gone.
    pub fn is_lost(&self, dom: &Dom) -> bool {
        let into = &self.tokenizer.sink.sink.into;
        into.as_ref().is_some_and(|t| t.is_lost(dom))
    }
    /// Whether something was to go there since.
    pub fn has_lost(&self) -> bool {
        let into = &self.tokenizer.sink.sink.into;
        into.as_ref().is_some_and(Target::has_lost)
    }
    /// How often the last step looked at open elements.
    #[cfg(test)]
    pub(crate) fn looks(&self) -> usize {
        self.pace.looks
    }
    pub fn line(&self) -> u64 {
        self.tokenizer.sink.sink.line.get()
    }
    pub fn take_closed(&self) -> Vec<NodeId> {
        std::mem::take(&mut *self.tokenizer.sink.sink.closed.borrow_mut())
    }
}

/// Reads HTML the way `innerHTML` does, as if it stood inside `context`. Gives
/// a fragment with the result, whose nodes belong to `context`'s document.
///
/// `context` may be a shadow root, which stands for its host but knows other
/// custom elements.
///
/// Scripts in it have started as far as they know, and never run.
pub fn parse_fragment(dom: &mut Dom, context: NodeId, html: &Text, how: Reading) -> NodeId {
    parse_fragment_unless(dom, context, html, how, &|| false)
}
/// The same, but leaves out the rest when it takes long and this says that
/// nobody waits for it any more.
pub fn parse_fragment_unless(
    dom: &mut Dom,
    context: NodeId,
    html: &Text,
    how: Reading,
    over: &dyn Fn() -> bool,
) -> NodeId {
    let registry = how.registry.unwrap_or_else(|| dom.registry_at(context));
    let how = Reading {
        registry: Some(registry),
        ..how
    };
    let context = dom.shadow(context).map_or(context, |s| s.host);
    let owner = dom.node(context).doc;
    let html = html.markup();
    if registry == dom.registry_at(owner) {
        if let Some(fragment) = crate::plain::read(dom, context, &html) {
            return fragment;
        }
    }
    parse_anything(dom, context, &html, how, None, over)
}
/// The same for markup of which a filter leaves something out. What it does not
/// want is never part of anything: it is made in a document without a window,
/// and nothing is fetched or run for it.
pub fn parse_fragment_filtered(
    dom: &mut Dom,
    context: NodeId,
    html: &Text,
    how: Reading,
    filter: Box<dyn Filter>,
    over: &dyn Fn() -> bool,
) -> NodeId {
    let registry = how.registry.unwrap_or_else(|| dom.registry_at(context));
    let how = Reading {
        registry: Some(registry),
        ..how
    };
    let context = dom.shadow(context).map_or(context, |s| s.host);
    parse_anything(dom, context, &html.to_str(), how, Some(filter), over)
}
/// The same without a look at how plain it is.
pub(crate) fn parse_anything(
    dom: &mut Dom,
    context: NodeId,
    html: &str,
    how: Reading,
    filter: Option<Box<dyn Filter>>,
    over: &dyn Fn() -> bool,
) -> NodeId {
    let registry = how.registry.unwrap_or_else(|| dom.registry_at(context));
    let owner = dom.node(context).doc;
    let before = dom.changes.len();
    let fetched = dom.fetched.len();
    let doc = stand_in(dom, owner, registry, how.shadows);
    let mut sink = HtmlParser::sink(doc, how, Some(dom.registry_at(owner)));
    let gathered = filter.is_some().then(|| dom.make_fragment(doc));
    if let Some(parent) = gathered {
        let place = Place {
            parent,
            before: None,
        };
        sink.into = Some(Target::new(place, filter));
    }
    let tokenizer = inside(dom, context, sink);
    std::mem::swap(&mut *tokenizer.sink.sink.dom.borrow_mut(), dom);
    let text = StrTendril::from(html);
    let (mut at, mut pace) = (0, Pace::NEW);
    while at < text.len() {
        let len = piece_of(&text[at..], pace.piece);
        let queue = BufferQueue::default();
        queue.push_back(text.subtendril(at as u32, len as u32));
        while !matches!(tokenizer.feed(&queue), TokenizerResult::Done) {}
        at += len;
        pace.took(len, tokenizer.sink.sink.looks.replace(0));
        if pace.is_over() {
            pace.looks = 0;
            if over() {
                break;
            }
        }
    }
    tokenizer.sink.sink.ending.set(true);
    tokenizer.end();
    drop(tokenizer.sink.sink.tree());
    std::mem::swap(&mut *tokenizer.sink.sink.dom.borrow_mut(), dom);
    // Only what is read into the page itself fetches markup.
    dom.fetched.truncate(fetched);

    let fragment = dom.make_fragment(owner);
    // It only stood in for the owner, so moving there means nothing.
    dom.moving_home = true;
    // The parser put everything in a root element of its own, or thinks so.
    let root = dom.document_element(doc);
    if let Some(from) = gathered.or(root) {
        let children: Vec<NodeId> = dom.children(from).collect();
        for c in children {
            dom.append(c, fragment);
        }
    }
    for done in root.into_iter().chain(gathered) {
        dom.remove(done);
        dom.free(done);
    }
    // What the filter left out still says that it belongs to this document, so
    // they go together, when nobody holds them any more.
    if gathered.is_none() {
        dom.free(doc);
    }
    dom.moving_home = false;
    // Nobody is to hear how the fragment came about.
    crate::parse::fragment_changes(dom, before);
    fragment
}

/// Compact only the changes made by this parse. Earlier entries may belong
/// to an outer parser. Keep creation and handler notifications in order.
pub(crate) fn fragment_changes(dom: &mut Dom, before: usize) {
    let mut next = before;
    for i in before..dom.changes.len() {
        if matches!(
            dom.changes[i],
            Change::Made(_) | Change::Read(_) | Change::Handlers(_)
        ) {
            if i != next {
                dom.changes.swap(i, next);
            }
            next += 1;
        }
    }
    dom.changes.truncate(next);
}

/// The parser wants a document of its own. This is one like `owner`, to be
/// thrown away after.
fn stand_in(dom: &mut Dom, owner: NodeId, registry: Registry, shadows: bool) -> NodeId {
    let of_templates = dom.template_owner(owner);
    let d = dom.document(owner).expect("every node belongs to one");
    let data = crate::tree::DocumentData {
        template_owner: Some(of_templates),
        has_window: false,
        registry,
        declarative_shadows: shadows,
        ..d.clone()
    };
    let realm = data.realm;
    let doc = dom.make_document(data);
    if let Some(d) = dom.document_mut(doc) {
        d.realm = realm;
    }
    doc
}
/// Something that reads markup as if it stood inside `context`.
fn inside(dom: &mut Dom, context: NodeId, mut sink: Sink) -> Tokenizer<Reader> {
    let quirks = match dom.document(sink.page).map(|d| d.quirks) {
        Some(Quirks::Limited) => QuirksMode::LimitedQuirks,
        Some(Quirks::Quirks) => QuirksMode::Quirks,
        _ => QuirksMode::NoQuirks,
    };
    // The contents of a template are cut off from what is around it.
    let in_template = dom.element(context).is_some_and(|e| e.content.is_some());
    let form = std::iter::once(context)
        .chain(dom.ancestors(context))
        .find(|&n| dom.is_html(n, &local_name!("form")))
        .filter(|_| !in_template);
    sink.in_fragment = true;
    let scripting = sink.how.scripting;
    std::mem::swap(&mut *sink.dom.borrow_mut(), dom);
    let builder =
        TreeBuilder::new_for_fragment(sink, context, form, HtmlParser::options(scripting, quirks));
    let options = TokenizerOpts {
        initial_state: Some(builder.tokenizer_state_for_context_elem(scripting)),
        ..as_it_is()
    };
    let tokenizer = Tokenizer::new(Reader(builder, Depth::default()), options);
    std::mem::swap(&mut *tokenizer.sink.sink.dom.borrow_mut(), dom);
    tokenizer
}
