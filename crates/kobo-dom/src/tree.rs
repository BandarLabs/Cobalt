//! The tree itself: nodes in one table, linked by number.
//!
//! The operations are those of the DOM standard, under its names where it has
//! one. They keep everything true that hangs on the tree: live ranges, the
//! table of identifiers, whether a node is in the page. What a script may have
//! to be told about is written to [`Dom::changes`] for whoever runs scripts.

use crate::attributes::Attributes;
use crate::text::Text;
use html5ever::{local_name, ns, LocalName, Namespace, Prefix, QualName};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::rc::{Rc, Weak};

/// A node's place in the table. A freed place is used again, so a number is
/// only good while something keeps its node; see [`Dom::free`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(NonZeroU32);
impl NodeId {
    pub fn from_raw(n: u32) -> Option<NodeId> {
        NonZeroU32::new(n).map(NodeId)
    }
    pub fn raw(self) -> u32 {
        self.0.get()
    }
    fn at(self) -> usize {
        self.0.get() as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: QualName,
    pub value: Text,
    /// The `Attr` node standing for it, once a script has asked for one.
    pub node: Option<NodeId>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CustomState {
    /// Not a custom element, nor will it be one.
    #[default]
    None,
    /// Has the name of one that is not defined yet.
    Undefined,
    Failed,
    /// Its constructor is running.
    Coming,
    Custom,
}

/// Which custom elements a tree knows. Zero is none, one is the page's own
/// `customElements`, and the rest are made by scripts for parts of a page.
pub type Registry = u16;
pub const NO_REGISTRY: Registry = 0;
pub const PAGE_REGISTRY: Registry = 1;

/// What the tree has to know of a custom element's definition. The rest is
/// with whoever runs scripts, under the same number.
#[derive(Clone, Debug)]
pub struct Definition {
    /// The name it was defined under, and the tag it is written with. They
    /// differ for `<button is="...">`.
    pub name: LocalName,
    pub local: LocalName,
    pub disable_shadow: bool,
    /// Whether its elements are controls of forms.
    pub form_associated: bool,
}

#[derive(Clone, Debug)]
pub struct Element {
    pub name: QualName,
    pub attrs: Attributes,
    /// The fragment inside a `template`.
    pub content: Option<NodeId>,
    pub shadow: Option<NodeId>,
    pub custom: CustomState,
    /// What `is` said when the element was made.
    pub is: Option<LocalName>,
    pub registry: Registry,
    /// The markup asked for none, and moving the element changes nothing.
    pub keep_no_registry: bool,
    /// The definition it was made or upgraded by, by its number.
    pub definition: Option<u32>,
    /// What a `script` or `style` element remembers, of [`script_flag`].
    pub script: u8,
}
pub mod script_flag {
    /// It has run, or been told that it never will.
    pub const STARTED: u8 = 1;
    /// The parser put it in and is the one to start it.
    pub const PARSED: u8 = 2;
    /// It need not run as soon as it can: `async` was set to false, or the
    /// parser put it in.
    pub const NOT_ASYNC: u8 = 4;
    /// The markup ended before it did, so it can never run.
    pub const CUT: u8 = 8;
    /// A `style` that the parser is still reading. It is told of once, when it
    /// is closed: one may have megabytes, which come in many pieces, and to go
    /// through all there is after each of them takes longer than all the rest.
    pub const OPEN: u8 = 16;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SlotAssignment {
    #[default]
    Named,
    Manual,
    /// For the tree that a control to choose by has of its own: the button that
    /// comes first in it goes to the slot of that name, and all else to the
    /// other one. What a page says of slots does not count.
    Picker,
}
#[derive(Clone, Debug)]
pub struct Shadow {
    pub host: NodeId,
    pub open: bool,
    pub delegates_focus: bool,
    pub slots: SlotAssignment,
    pub clonable: bool,
    pub serializable: bool,
    pub declarative: bool,
    pub available_to_internals: bool,
    pub registry: Registry,
    /// That it has no registry was asked for, and moving it changes nothing.
    pub keep_no_registry: bool,
    /// The `id` of the element inside that whoever names the host means.
    pub reference_target: Option<Text>,
    /// The style sheets that the markup asked for, as it was written.
    pub sheets: Option<Text>,
}
/// The first slot of each name in a shadow tree.
#[derive(Default, Debug)]
pub struct SlotMap {
    /// In tree order.
    pub order: Vec<(Text, NodeId)>,
    by_name: HashMap<Text, NodeId>,
}
impl SlotMap {
    pub fn get(&self, name: &Text) -> Option<NodeId> {
        self.by_name.get(name).copied()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Quirks {
    #[default]
    No,
    Limited,
    Quirks,
}

#[derive(Clone, Debug)]
pub struct DocumentData {
    /// An HTML document, as opposed to an XML one.
    pub html: bool,
    pub content_type: String,
    pub url: String,
    /// What relative addresses go by without a `base` element, if it is not
    /// `url`: a copy keeps what its original had.
    pub base: Option<String>,
    pub charset: String,
    pub quirks: Quirks,
    /// The document that the contents of this one's templates belong to.
    pub template_owner: Option<NodeId>,
    /// There is a window behind it, so its scripts run.
    pub has_window: bool,
    pub registry: Registry,
    /// A `template` with `shadowrootmode` in what is read into it becomes a
    /// shadow tree.
    pub declarative_shadows: bool,
    /// The realm of the engine its objects belong to.
    pub realm: u16,
}

#[derive(Clone, Debug)]
pub enum Data {
    Free(u32),
    Document(Box<DocumentData>),
    Doctype(Box<[Text; 3]>),
    Fragment(Option<Box<Shadow>>),
    Element(Box<Element>),
    Text(Text),
    CData(Text),
    Comment(Text),
    /// Target and data.
    Instruction(Box<(Text, Text)>),
    /// An `Attr` node. The value is in the owner's list while it has one.
    Attr {
        owner: Option<NodeId>,
        name: Box<QualName>,
        value: Text,
    },
}

#[derive(Clone, Debug)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub prev: Option<NodeId>,
    pub next: Option<NodeId>,
    pub first: Option<NodeId>,
    pub last: Option<NodeId>,
    /// The document it belongs to; itself for a document.
    pub doc: NodeId,
    /// What [`Dom::moves`] was when a child last came or went.
    pub children_since: u32,
    /// In a document, counting shadow trees as part of their host.
    pub connected: bool,
    /// Connected and in a shadow tree.
    shaded: bool,
    /// Only DOM storage has been charged. Layout must first reserve its share.
    pub(crate) layout_deferred: bool,
    /// The realm its object belongs to, when that is no longer the one of its
    /// document: a node keeps the realm it was made in.
    pub made_in: u16,
    pub data: Data,
}
/// The realm of a node is that of its document.
pub const OF_DOCUMENT: u16 = u16::MAX;

/// Something a script may have to hear about.
#[derive(Clone, Debug)]
pub enum Change {
    /// The parser made an element that fetches something by its attributes.
    Read(NodeId),
    /// A subtree came into a document.
    Connected(NodeId),
    /// A subtree left a document. The second is its former parent.
    Disconnected(NodeId, NodeId),
    /// The node moved to another document; the second is the old one.
    Adopted(NodeId, NodeId),
    /// The node went elsewhere without leaving; the second is its old parent.
    Moved(NodeId, NodeId),
    /// Written only while [`Dom::watched`], or when there are shadow trees.
    Children {
        target: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        prev: Option<NodeId>,
        next: Option<NodeId>,
    },
    Attribute {
        target: NodeId,
        name: LocalName,
        ns: Namespace,
        old: Option<Text>,
        new: Option<Text>,
    },
    /// Written only while [`Dom::watched`].
    Data { target: NodeId, old: Text },
    /// A text is another one now. Written only while [`Dom::follows_text`],
    /// and also when the parser adds to it.
    Text(NodeId),
    /// Something was put into this `script`, which is in a document. For a
    /// `style` it is also written when something in it changed or went.
    Filled(NodeId),
    /// An element was made whose name, or `is`, may be that of a custom
    /// element. Written only while there are definitions.
    Made(NodeId),
    /// The parser or a copy made an element that has event handlers in its
    /// attributes from the start.
    Handlers(NodeId),
}

/// Something that styles may hang on. Whoever keeps styles reads these and
/// finds out which of them are still right.
#[derive(Clone, Debug)]
pub enum Touch {
    /// A subtree is in a document now, or stands elsewhere in it.
    Came(NodeId),
    /// A node went from this parent. The elements before and after it follow.
    Left(NodeId, NodeId, [Option<NodeId>; 2]),
    Attribute {
        target: NodeId,
        name: LocalName,
        old: Option<Text>,
        new: Option<Text>,
    },
    /// What is written right in this node is another text.
    Text(NodeId),
    /// Which nodes the slots of this shadow tree show may be different.
    Slots(NodeId),
}
/// More of them than this are not worth being looked at one by one.
const TOUCHES: usize = 1 << 16;
/// Nor are they worth keeping more than so many bytes of text for them.
const TOUCHED: usize = 1 << 20;
#[derive(Default)]
pub struct Touches {
    /// Somebody reads them.
    pub on: bool,
    pub all: Vec<Touch>,
    /// How long the texts in them are together.
    pub texts: usize,
    /// There were too many, and some are missing.
    pub lost: bool,
    /// How many versions of the tree they stand for. Whoever raises it by
    /// hand, for something else that styles hang on, leaves a gap.
    pub steps: u64,
}
impl Touches {
    fn push(&mut self, t: Touch) {
        if self.on && !self.lost {
            if self.all.is_empty() {
                self.texts = 0;
            }
            if let Touch::Attribute { old, new, .. } = &t {
                self.texts += [old, new]
                    .map(|t| t.as_ref().map_or(0, Text::bytes))
                    .iter()
                    .sum::<usize>();
            }
            self.all.push(t);
            if self.all.len() > TOUCHES || self.texts > TOUCHED {
                self.all = Vec::new();
                self.lost = true;
            }
        }
    }
    /// Nodes have gone, and others may get their numbers.
    pub fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain_mut(|t| match t {
            Touch::Came(n) | Touch::Text(n) | Touch::Slots(n) => !gone(*n),
            Touch::Attribute { target, .. } => !gone(*target),
            Touch::Left(n, parent, beside) => {
                for b in beside {
                    *b = b.filter(|b| !gone(*b));
                }
                // One that is gone counts as its parent, of which nothing is
                // to be taken away.
                if gone(*n) {
                    *n = *parent;
                }
                !gone(*parent)
            }
        });
    }
}

/// See [`Dom::clone_one`].
pub(crate) type CloneWork = (NodeId, NodeId, (NodeId, Registry));

/// The two ends of a live range: a node and an offset in it.
pub type RangeEnds = Cell<((NodeId, u32), (NodeId, u32))>;
/// Where a `NodeIterator` is: its root, its node, and whether it is before it.
pub type IteratorPlace = Cell<(NodeId, NodeId, bool)>;

/// What [`Dom::nearest`] can look for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Near {
    Form,
    DataList,
    /// A `fieldset` that turns off what is in it.
    Disabled,
}
/// How many steps up from a node nothing is remembered.
const FAR: usize = 64;

/// What makes room for a node that is about to be put in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaving {
    Nothing,
    One(NodeId),
    All,
}

/// The name of a `DOMException`, and what to say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DomError(pub &'static str, pub &'static str);
pub type DomResult<T> = Result<T, DomError>;

/// A way to count siblings, an element, and which one it is.
pub(crate) type Places = HashMap<(usize, NodeId), i32>;
/// Which ones in long rows of siblings elements are.
#[derive(Default)]
pub(crate) struct Counted {
    /// Of the tree they were counted in.
    pub version: u64,
    pub places: Places,
    /// Lists that say what was counted. As long as they are here, no other one
    /// has their number.
    pub lists: Vec<Rc<crate::select::SelectorList>>,
}

/// What was found by looking, by what was looked for, and the version of the
/// tree it holds for.
type Found<K> = (u64, HashMap<K, Option<NodeId>>);

/// What goes in each slot of a shadow tree.
type Given = HashMap<NodeId, Vec<NodeId>>;

pub struct Dom {
    nodes: Vec<Node>,
    free: u32,
    /// Counts every change to the tree or an attribute, so that a list made
    /// from the tree can tell whether it is still right.
    pub version: u64,
    /// The same for less: nodes that came or went, elements that did, and
    /// `class` attributes that changed. Most lists depend on one of these
    /// only, and need not be made again when something else changes.
    pub moves: u32,
    pub element_moves: u64,
    pub class_changes: u64,
    /// Goes up when an element in the page gets an `id` or a name.
    pub namings: u64,
    pub changes: Vec<Change>,
    pub touches: Touches,
    /// Bytes that have come since somebody last set this to nothing, and how
    /// many may; see [`crate::weight`].
    pub grown: usize,
    pub room: usize,
    /// Something was left out for want of room.
    pub is_cut: bool,
    /// Controls the parser has read inside of a form, with that form.
    pub owned: Vec<(NodeId, NodeId)>,
    /// Somebody wants to hear of every change, not only those the page itself
    /// acts on.
    pub watched: bool,
    /// Somebody has to hear when a text changes, and nothing else.
    pub follows_text: bool,
    /// The place in a document that was last gone to, by its name, where a
    /// script has given the address another one since. `:target` stays there.
    pub gone_to: std::collections::HashMap<NodeId, String>,
    /// Somebody has to hear of children even where no document is above them.
    pub counts_children: bool,
    ranges: Vec<Weak<RangeEnds>>,
    iterators: Vec<Weak<IteratorPlace>>,
    /// Elements in a document by `id`. More than one may claim the same.
    ids: HashMap<Text, Vec<NodeId>>,
    /// The first of several with one `id` under a root, by the version of the
    /// tree they were looked for in. A thousand labels may ask for the same.
    firsts: RefCell<Found<(NodeId, Text)>>,
    /// What goes in each slot of the shadow trees that were asked for since
    /// the tree last changed, by the version it is for. There may be as many
    /// slots as there is to put in them.
    given: RefCell<(u64, HashMap<NodeId, Given>)>,
    /// What was found by looking for the nearest one around a node deep in the
    /// page, and the version of the tree it is for.
    near: RefCell<Found<(Near, NodeId)>>,
    pub(crate) places: RefCell<Counted>,
    /// A prefix with no attribute of this name, its last element and query
    /// root. Only one position, even in a very large document.
    pub(crate) before_attr: RefCell<Option<(LocalName, NodeId, NodeId)>>,
    /// The `base` elements in documents.
    bases: Vec<NodeId>,
    /// The same as `ids` for the elements a window knows by their `name`.
    names: HashMap<Text, Vec<NodeId>>,
    /// The other elements in documents by their `name`: controls, mostly.
    other_names: HashMap<Text, Vec<NodeId>>,
    /// The `template` each fragment of contents belongs to.
    templates: HashMap<NodeId, NodeId>,
    /// Where `slot.assign()` put a node.
    pub manual_slots: HashMap<NodeId, NodeId>,
    /// The same from the slot's side, in the order given.
    pub manual_nodes: HashMap<NodeId, Vec<NodeId>>,
    /// There is a shadow tree somewhere, so slots have to be thought of.
    pub shadows: bool,
    /// Whether a part of a page was ever made to stand in a drawing.
    pub foreign: bool,
    /// There may be a `selectedcontent` somewhere, which hardly any page has.
    shows_options: bool,
    pub(crate) choosing: crate::choosing::Choosing,
    /// The slots of the shadow trees, except those just changed.
    slot_maps: RefCell<HashMap<NodeId, Rc<SlotMap>>>,
    /// What the slots of a shadow tree were before they changed, for whoever
    /// tells the slots.
    pub old_slot_maps: Vec<(NodeId, Rc<SlotMap>)>,
    /// Nodes go from the parser's own document to the one it stood in for,
    /// and keep the custom elements they know.
    pub(crate) moving_home: bool,
    pub definitions: Vec<Definition>,
    by_definition: HashMap<(Registry, LocalName), u32>,
    /// The tags that some definition is for.
    defined_tags: HashSet<LocalName>,
    /// The registries of the windows of frames, beside the page's own.
    pub frame_registries: Vec<Registry>,
    /// The realm that new documents belong to.
    pub realm: u16,
    /// The instructions that keep a place for something, by its name.
    pub(crate) marks: HashMap<Text, Vec<NodeId>>,
    /// Templates that a parser has read whose markup is still to be fetched.
    pub fetched: Vec<NodeId>,
    /// New shadow trees whose markup asked for style sheets, which they are yet
    /// to be given.
    pub unstyled: Vec<NodeId>,
}

impl Default for Dom {
    fn default() -> Self {
        Dom::new()
    }
}

pub fn html_name(local: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(local))
}
/// A name in no namespace, as nearly all attributes have.
pub fn plain_name(local: LocalName) -> QualName {
    QualName::new(None, ns!(), local)
}

// ---- Making and freeing ----

impl Dom {
    pub fn new() -> Dom {
        let nobody = NodeId(NonZeroU32::MAX);
        Dom {
            nodes: vec![Node {
                parent: None,
                prev: None,
                next: None,
                first: None,
                last: None,
                doc: nobody,
                children_since: 0,
                connected: false,
                shaded: false,
                layout_deferred: false,
                made_in: OF_DOCUMENT,
                data: Data::Free(0),
            }],
            free: 0,
            version: 0,
            moves: 0,
            element_moves: 0,
            class_changes: 0,
            namings: 0,
            changes: Vec::new(),
            touches: Touches::default(),
            grown: 0,
            room: usize::MAX,
            is_cut: false,
            owned: Vec::new(),
            watched: false,
            follows_text: false,
            gone_to: Default::default(),
            counts_children: false,
            ranges: Vec::new(),
            iterators: Vec::new(),
            ids: HashMap::new(),
            firsts: RefCell::default(),
            given: RefCell::default(),
            near: RefCell::default(),
            places: RefCell::default(),
            before_attr: RefCell::default(),
            names: HashMap::new(),
            other_names: HashMap::new(),
            bases: Vec::new(),
            templates: HashMap::new(),
            manual_slots: HashMap::new(),
            manual_nodes: HashMap::new(),
            shadows: false,
            foreign: false,
            shows_options: false,
            choosing: Default::default(),
            slot_maps: RefCell::default(),
            old_slot_maps: Vec::new(),
            moving_home: false,
            definitions: Vec::new(),
            by_definition: HashMap::new(),
            defined_tags: HashSet::new(),
            frame_registries: Vec::new(),
            realm: 0,
            marks: HashMap::new(),
            fetched: Vec::new(),
            unstyled: Vec::new(),
        }
    }
    /// A node outside every tree.
    pub fn make(&mut self, doc: Option<NodeId>, data: Data) -> NodeId {
        self.grown += data.weigh(false);
        let at = if self.free == 0 {
            self.nodes.push(self.nodes[0].clone());
            self.nodes.len() as u32 - 1
        } else {
            let at = self.free;
            if let Data::Free(next) = self.nodes[at as usize].data {
                self.free = next;
            }
            at
        };
        let id = NodeId::from_raw(at).expect("place zero is never given out");
        let connected = matches!(data, Data::Document(_));
        let is_mark = matches!(data, Data::Instruction(_));
        if let Data::Element(e) = &data {
            self.shows_options |= e.name.local == local_name!("selectedcontent");
            self.choosing.any |= e.name.local == local_name!("option");
            self.foreign |= e.name.local == local_name!("foreignObject") && e.name.ns == ns!(svg);
        }
        self.nodes[at as usize] = Node {
            parent: None,
            prev: None,
            next: None,
            first: None,
            last: None,
            doc: doc.unwrap_or(id),
            children_since: 0,
            connected,
            shaded: false,
            layout_deferred: false,
            made_in: OF_DOCUMENT,
            data,
        };
        if is_mark {
            self.note_mark(id);
        }
        id
    }
    pub fn make_document(&mut self, data: DocumentData) -> NodeId {
        let realm = self.realm;
        self.make(
            None,
            Data::Document(Box::new(DocumentData { realm, ..data })),
        )
    }
    pub fn make_element(&mut self, doc: NodeId, name: QualName) -> NodeId {
        let html = name.ns == ns!(html);
        let template = html && name.local == local_name!("template");
        let custom = html && valid_custom_name(&name.local);
        let registry = self.document(doc).map_or(NO_REGISTRY, |d| d.registry);
        let id = self.make(
            Some(doc),
            Data::Element(Box::new(Element {
                name,
                attrs: Attributes::new(),
                content: None,
                shadow: None,
                custom: if custom {
                    CustomState::Undefined
                } else {
                    CustomState::None
                },
                is: None,
                script: 0,
                registry,
                keep_no_registry: false,
                definition: None,
            })),
        );
        if custom && !self.definitions.is_empty() {
            self.changes.push(Change::Made(id));
        }
        if template {
            let owner = self.template_owner(doc);
            let content = self.make(Some(owner), Data::Fragment(None));
            self.element_mut(id).expect("just made").content = Some(content);
            self.templates.insert(content, id);
        }
        id
    }
    /// Sets what `is` said, for an element just made.
    pub fn set_is(&mut self, id: NodeId, is: LocalName) {
        let Some(e) = self.element_mut(id) else {
            return;
        };
        e.is = Some(is);
        if e.name.ns == ns!(html) && e.custom == CustomState::None {
            e.custom = CustomState::Undefined;
            if !self.definitions.is_empty() {
                self.changes.push(Change::Made(id));
            }
        }
    }
    pub fn make_text(&mut self, doc: NodeId, text: Text) -> NodeId {
        self.make(Some(doc), Data::Text(text))
    }
    pub fn make_fragment(&mut self, doc: NodeId) -> NodeId {
        self.make(Some(doc), Data::Fragment(None))
    }
    /// The document that owns what is inside templates, so that nothing in
    /// them runs or loads.
    pub fn template_owner(&mut self, doc: NodeId) -> NodeId {
        let Data::Document(d) = &self.node(doc).data else {
            return doc;
        };
        if let Some(owner) = d.template_owner {
            return owner;
        }
        let data = DocumentData {
            url: "about:blank".into(),
            base: None,
            template_owner: None,
            has_window: false,
            quirks: Quirks::No,
            registry: NO_REGISTRY,
            ..(**d).clone()
        };
        let realm = data.realm;
        let owner = self.make_document(data);
        if let Some(d) = self.document_mut(owner) {
            d.realm = realm;
        }
        // Templates inside templates all belong to this one.
        for n in [doc, owner] {
            if let Data::Document(d) = &mut self.node_mut(n).data {
                d.template_owner = Some(owner);
            }
        }
        owner
    }
    /// Lets two nodes without parent and children take each other's number. What
    /// belongs to them as elements goes along.
    pub fn exchange(&mut self, a: NodeId, b: NodeId) {
        self.nodes.swap(a.at(), b.at());
        for (n, other) in [(a, b), (b, a)] {
            let Some(e) = self.element(n) else { continue };
            let attrs: Vec<NodeId> = e.attrs.iter().filter_map(|a| a.node).collect();
            let (content, shadow) = (e.content, e.shadow);
            for x in attrs {
                if let Data::Attr { owner, .. } = &mut self.node_mut(x).data {
                    *owner = owner.map(|o| if o == other { n } else { o });
                }
            }
            if let Some(c) = content {
                self.templates.insert(c, n);
            }
            if let Some(Data::Fragment(Some(s))) = shadow.map(|s| &mut self.node_mut(s).data) {
                s.host = n;
            }
        }
    }
    /// Gives a node's place back. Only for nodes nothing refers to any more;
    /// its links must lead to nodes freed along with it.
    pub fn free(&mut self, id: NodeId) {
        if self
            .before_attr
            .get_mut()
            .as_ref()
            .is_some_and(|p| p.1 == id || p.2 == id)
        {
            *self.before_attr.get_mut() = None;
        }
        if self.node(id).connected && self.is_element(id) {
            // It goes along with the whole document it was in.
            self.list(id, false);
        }
        if matches!(self.node(id).data, Data::Fragment(None)) {
            self.templates.remove(&id);
        }
        self.choosing.freed(id);
        if self.shadows {
            if let Some(slot) = self.manual_slots.remove(&id) {
                if let Some(list) = self.manual_nodes.get_mut(&slot) {
                    list.retain(|&n| n != id);
                }
            }
            for n in self.manual_nodes.remove(&id).unwrap_or_default() {
                self.manual_slots.remove(&n);
            }
            self.slot_maps.get_mut().remove(&id);
            self.old_slot_maps.retain(|x| x.0 != id);
        }
        let n = &mut self.nodes[id.at()];
        n.data = Data::Free(self.free);
        (n.parent, n.prev, n.next, n.first, n.last) = (None, None, None, None, None);
        (n.connected, n.shaded) = (false, false);
        self.free = id.raw();
    }
    pub(crate) fn all(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter()
    }
    /// One past the highest place in use.
    pub fn table_len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_free(&self, raw: u32) -> bool {
        self.nodes
            .get(raw as usize)
            .is_none_or(|n| matches!(n.data, Data::Free(_)))
    }
    /// Bytes held, roughly.
    pub fn bytes(&self) -> usize {
        self.nodes.capacity() * std::mem::size_of::<Node>()
    }
}

// ---- Reading ----

impl Dom {
    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.at()]
    }
    #[inline]
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.at()]
    }
    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.node(id).data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }
    /// For what is not an attribute; those go through [`Dom::set_attr`].
    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        match &mut self.node_mut(id).data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }
    pub fn document(&self, id: NodeId) -> Option<&DocumentData> {
        match &self.node(id).data {
            Data::Document(d) => Some(d),
            _ => None,
        }
    }
    pub fn document_mut(&mut self, id: NodeId) -> Option<&mut DocumentData> {
        match &mut self.node_mut(id).data {
            Data::Document(d) => Some(d),
            _ => None,
        }
    }
    pub fn shadow(&self, id: NodeId) -> Option<&Shadow> {
        match &self.node(id).data {
            Data::Fragment(Some(s)) => Some(s),
            _ => None,
        }
    }
    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.node(id).data, Data::Element(_))
    }
    /// Text or a CDATA section.
    pub fn is_text(&self, id: NodeId) -> bool {
        matches!(self.node(id).data, Data::Text(_) | Data::CData(_))
    }
    /// An HTML element with this local name.
    pub fn is_html(&self, id: NodeId, local: &LocalName) -> bool {
        self.element(id)
            .is_some_and(|e| e.name.local == *local && e.name.ns == ns!(html))
    }
    /// Drawings have scripts of their own.
    pub fn is_script(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| {
            e.name.local == local_name!("script") && matches!(e.name.ns, ns!(html) | ns!(svg))
        })
    }
    pub fn is_style(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| {
            e.name.local == local_name!("style") && matches!(e.name.ns, ns!(html) | ns!(svg))
        })
    }
    /// Whether the parser has yet to come to the end of a `style`.
    pub fn is_being_read(&self, id: NodeId) -> bool {
        let e = self.element(id);
        e.is_some_and(|e| e.script & script_flag::OPEN != 0) && self.is_style(id)
    }
    /// The parser has come to the end of an element.
    pub(crate) fn closed(&mut self, id: NodeId) {
        if self.is_being_read(id) {
            if let Some(e) = self.element_mut(id) {
                e.script &= !script_flag::OPEN;
            }
            self.restyled(Some(id));
        }
    }
    /// Writes down that the text in a style element is another.
    fn restyled(&mut self, id: Option<NodeId>) {
        let Some(id) = id.filter(|&id| self.node(id).connected && self.is_style(id)) else {
            return;
        };
        if self.is_being_read(id) {
            return;
        }
        if !matches!(self.changes.last(), Some(Change::Filled(n)) if *n == id) {
            self.changes.push(Change::Filled(id));
        }
    }
    pub fn local(&self, id: NodeId) -> Option<&LocalName> {
        self.element(id).map(|e| &e.name.local)
    }
    pub fn is_html_doc(&self, id: NodeId) -> bool {
        self.document(self.node(id).doc).is_some_and(|d| d.html)
    }
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }
    pub fn parent_element(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent.filter(|&p| self.is_element(p))
    }
    pub fn first(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).first
    }
    pub fn next(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).next
    }
    pub fn prev(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).prev
    }
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).first, |&c| self.node(c).next)
    }
    pub fn child_elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|&c| self.is_element(c))
    }
    /// The node after `id` in tree order, without leaving `root`.
    pub fn following(&self, id: NodeId, root: NodeId) -> Option<NodeId> {
        self.node(id).first.or_else(|| self.after(id, root))
    }
    /// The same going through shadow trees as well: the shadow root comes
    /// right after its host, before the host's children.
    pub fn following_composed(&self, id: NodeId, root: NodeId) -> Option<NodeId> {
        if let Some(shadow) = self.element(id).and_then(|e| e.shadow) {
            return Some(shadow);
        }
        if let Some(first) = self.first(id) {
            return Some(first);
        }
        let mut at = id;
        while at != root {
            if let Some(next) = self.next(at) {
                return Some(next);
            }
            if let Some(parent) = self.parent(at) {
                at = parent;
                continue;
            }
            at = self.shadow(at)?.host;
            if let Some(first) = self.first(at) {
                return Some(first);
            }
        }
        None
    }
    /// A node with everything below it, shadow trees included.
    pub fn composed_subtree(&self, top: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(top), move |&n| self.following_composed(n, top))
    }
    /// The first node in tree order that comes after all of `id`'s subtree.
    pub fn after(&self, id: NodeId, root: NodeId) -> Option<NodeId> {
        let mut at = id;
        while at != root {
            if let Some(next) = self.node(at).next {
                return Some(next);
            }
            at = self.node(at).parent?;
        }
        None
    }
    /// The node before `id` in tree order, without leaving `root`.
    pub fn preceding(&self, id: NodeId, root: NodeId) -> Option<NodeId> {
        if id == root {
            return None;
        }
        match self.node(id).prev {
            Some(mut at) => {
                while let Some(last) = self.node(at).last {
                    at = last;
                }
                Some(at)
            }
            None => self.node(id).parent,
        }
    }
    /// Everything below `root`, in tree order, without `root` itself.
    pub fn descendants(&self, root: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(root).first, move |&n| self.following(n, root))
    }
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).parent, |&n| self.node(n).parent)
    }
    pub fn root(&self, id: NodeId) -> NodeId {
        // Asked for each element of a deep page, the way up takes too long.
        let n = self.node(id);
        if n.connected && !n.shaded {
            return n.doc;
        }
        self.ancestors(id).last().unwrap_or(id)
    }
    /// Through shadow roots to their hosts.
    pub fn composed_root(&self, id: NodeId) -> NodeId {
        let mut root = self.root(id);
        while let Some(s) = self.shadow(root) {
            root = self.root(s.host);
        }
        root
    }
    /// The parent, or the host when it is a shadow root.
    pub fn composed_parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id)
            .parent
            .or_else(|| self.shadow(id).map(|s| s.host))
    }
    /// `outer` is `inner` or one of its ancestors.
    ///
    /// Looks up from the one and down from the other at once and stops where
    /// either ends: a small part of a very deep page is asked about often.
    pub fn contains(&self, outer: NodeId, inner: NodeId) -> bool {
        if outer == inner {
            return true;
        }
        let mut below = self.descendants(outer);
        for above in self.ancestors(inner) {
            if above == outer {
                return true;
            }
            match below.next() {
                Some(n) if n != inner => {}
                found => return found.is_some(),
            }
        }
        false
    }
    /// The same, counting a shadow tree and a template's contents as inside
    /// the element they belong to.
    ///
    /// Looks from both ends too. Pages build deep trees by putting one small
    /// thing after the other into the last one.
    pub fn holds(&self, outer: NodeId, inner: NodeId) -> bool {
        let mut below = Some(self.composed_subtree(outer));
        let mut at = Some(inner);
        while let Some(n) = at {
            if n == outer {
                return true;
            }
            match below.as_mut().map(Iterator::next) {
                Some(None) => return false,
                // What is in a template is not among these.
                Some(Some(b)) if self.is_html(b, &local_name!("template")) => below = None,
                _ => {}
            }
            at = self.composed_parent(n).or_else(|| self.template_of(n));
        }
        false
    }
    /// The nearest one of a kind around a node. Every control of a page asks
    /// for some of them, so what is far away is remembered for all between.
    pub fn nearest(&self, what: Near, n: NodeId) -> Option<NodeId> {
        let mut at = n;
        let mut far = Vec::new();
        let mut steps = 0;
        let found = loop {
            if steps >= FAR {
                let mut near = self.near.borrow_mut();
                if near.0 != self.version {
                    *near = (self.version, HashMap::default());
                }
                if let Some(&found) = near.1.get(&(what, at)) {
                    break found;
                }
                far.push(at);
            }
            let Some(around) = self.parent(at) else {
                break None;
            };
            let is_it = match what {
                Near::Form => self.is_html(around, &local_name!("form")),
                Near::DataList => self.is_html(around, &local_name!("datalist")),
                Near::Disabled => self.disables(around, at),
            };
            if is_it {
                break Some(around);
            }
            at = around;
            steps += 1;
        };
        if !far.is_empty() {
            let mut near = self.near.borrow_mut();
            near.1.extend(far.into_iter().map(|n| ((what, n), found)));
        }
        found
    }
    /// Whether a `fieldset` turns off the controls in this child.
    fn disables(&self, set: NodeId, child: NodeId) -> bool {
        if !self.is_html(set, &local_name!("fieldset"))
            || !self.has_attr(set, &local_name!("disabled"))
        {
            return false;
        }
        // The first legend is where a control that turns it on may stand.
        let legend = self
            .child_elements(set)
            .find(|&c| self.is_html(c, &local_name!("legend")));
        legend != Some(child)
    }
    /// The `template` whose contents this fragment is.
    pub fn template_of(&self, fragment: NodeId) -> Option<NodeId> {
        self.templates.get(&fragment).copied()
    }
    pub fn index_of(&self, id: NodeId) -> u32 {
        std::iter::successors(self.node(id).prev, |&n| self.node(n).prev).count() as u32
    }
    pub fn child_count(&self, id: NodeId) -> u32 {
        self.children(id).count() as u32
    }
    /// A node's length: units of text, or the number of children.
    pub fn length(&self, id: NodeId) -> u32 {
        match &self.node(id).data {
            Data::Doctype(_) | Data::Attr { .. } => 0,
            _ => match self.char_data(id) {
                Some(t) => t.len() as u32,
                None => self.child_count(id),
            },
        }
    }
    /// The text of a text, comment or instruction node.
    pub fn char_data(&self, id: NodeId) -> Option<&Text> {
        match &self.node(id).data {
            Data::Text(t) | Data::CData(t) | Data::Comment(t) => Some(t),
            Data::Instruction(b) => Some(&b.1),
            _ => None,
        }
    }
    fn char_data_mut(&mut self, id: NodeId) -> Option<&mut Text> {
        match &mut self.node_mut(id).data {
            Data::Text(t) | Data::CData(t) | Data::Comment(t) => Some(t),
            Data::Instruction(b) => Some(&mut b.1),
            _ => None,
        }
    }
    /// All the text below a node, one after the other.
    pub fn text_of(&self, id: NodeId) -> Text {
        let mut out = Text::new();
        for n in self.descendants(id) {
            if let Data::Text(t) | Data::CData(t) = &self.node(n).data {
                out.push(t);
            }
        }
        out
    }
    /// The text directly in a node.
    pub fn child_text(&self, id: NodeId) -> Text {
        let mut out = Text::new();
        for n in self.children(id) {
            if let Data::Text(t) | Data::CData(t) = &self.node(n).data {
                out.push(t);
            }
        }
        out
    }
    /// Which of two nodes comes first. Whole trees that have nothing to do with
    /// each other stand in an order too, always the same one, because a list
    /// can only be sorted if everything in it can be compared.
    pub fn order(&self, a: NodeId, b: NodeId) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        if a == b {
            return Ordering::Equal;
        }
        let path = |n: NodeId| {
            let mut p: Vec<NodeId> = self.ancestors(n).collect();
            p.reverse();
            p.push(n);
            p
        };
        let (pa, pb) = (path(a), path(b));
        let same = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
        if same == 0 {
            return pa[0].cmp(&pb[0]);
        }
        match (pa.get(same), pb.get(same)) {
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some(&x), Some(&y)) => {
                // Step outwards from one both ways, so that neighbours in a
                // long list are found at once.
                let (mut left, mut right) = (self.prev(x), self.next(x));
                loop {
                    if left == Some(y) {
                        return Ordering::Greater;
                    }
                    if right == Some(y) {
                        return Ordering::Less;
                    }
                    left = left.and_then(|n| self.prev(n));
                    right = right.and_then(|n| self.next(n));
                    if left.is_none() && right.is_none() {
                        return Ordering::Less;
                    }
                }
            }
        }
    }
    /// The first element in tree order under `root` with this `id`.
    pub fn by_id(&self, root: NodeId, id: &Text) -> Option<NodeId> {
        if id.is_empty() {
            return None;
        }
        if self.node(root).connected {
            let found = self.ids.get(id)?;
            return match found[..] {
                [one] => (self.root(one) == root).then_some(one),
                _ => {
                    let mut firsts = self.firsts.borrow_mut();
                    if firsts.0 != self.version {
                        *firsts = (self.version, HashMap::new());
                    }
                    let first = firsts.1.entry((root, id.clone())).or_insert_with(|| {
                        let here = found.iter().copied().filter(|&n| self.root(n) == root);
                        self.first_of(here.collect())
                    });
                    *first
                }
            };
        }
        self.descendants(root)
            .find(|&n| self.attr(n, &local_name!("id")) == Some(id))
    }
    /// How many nodes there are or were at the same time, in all documents.
    pub fn size(&self) -> usize {
        self.nodes.len()
    }
    /// Puts things into the order that the nodes they belong to have in the
    /// tree.
    pub fn sort<T>(&self, all: &mut [T], node: impl Fn(&T) -> NodeId) {
        // To compare two that are far from each other means to walk from one to
        // the other, which so many cannot afford.
        if all.len() < 16 {
            return all.sort_by(|a, b| self.order(node(a), node(b)));
        }
        let wanted: HashSet<NodeId> = all.iter().map(&node).collect();
        let mut on_the_way: HashSet<NodeId> = HashSet::new();
        let mut roots = Vec::new();
        for &n in &wanted {
            let mut at = n;
            while on_the_way.insert(at) {
                match self.parent(at) {
                    Some(p) => at = p,
                    None => {
                        roots.push(at);
                        break;
                    }
                }
            }
        }
        roots.sort_unstable();
        let mut places: HashMap<NodeId, usize> = HashMap::new();
        for r in roots {
            let mut at = Some(r);
            while let Some(n) = at {
                let goes_in = on_the_way.contains(&n);
                if goes_in && wanted.contains(&n) {
                    places.insert(n, places.len());
                }
                at = match goes_in {
                    true => self.following(n, r),
                    false => self.after(n, r),
                };
            }
        }
        all.sort_by_key(|x| places[&node(x)]);
    }
    fn first_of(&self, mut all: Vec<NodeId>) -> Option<NodeId> {
        self.sort(&mut all, |&n| n);
        all.first().copied()
    }
    /// Every element in a document that has this `id`, in no order.
    pub fn with_id(&self, id: &Text) -> &[NodeId] {
        self.ids.get(id).map_or(&[], |v| v)
    }
    /// Every element in a document that has this `name`, in no order.
    pub fn with_name<'a>(&'a self, name: &Text) -> impl Iterator<Item = NodeId> + 'a {
        let lists = [self.names.get(name), self.other_names.get(name)];
        lists.into_iter().flatten().flatten().copied()
    }
    /// The slot this node shows up in, when its parent has a shadow tree.
    pub fn assigned_slot(&self, id: NodeId) -> Option<NodeId> {
        if !self.shadows {
            return None;
        }
        let host = self.element(self.node(id).parent?)?;
        let root = host.shadow?;
        if self.shadow(root)?.slots == SlotAssignment::Manual {
            return self
                .manual_slots
                .get(&id)
                .copied()
                .filter(|&s| self.root(s) == root);
        }
        let name = self.slot_name(id)?;
        self.slot_map(root).get(&name)
    }
    /// The name of the slot a node asks for. `None` for what goes in no slot.
    pub fn slot_name(&self, id: NodeId) -> Option<Text> {
        match &self.node(id).data {
            Data::Element(_) if self.shadows && self.is_by_picker(id) => {
                Some(match self.is_first_button(id) {
                    true => Text::from("button"),
                    false => Text::new(),
                })
            }
            Data::Element(_) => Some(
                self.attr(id, &local_name!("slot"))
                    .cloned()
                    .unwrap_or_default(),
            ),
            Data::Text(_) | Data::CData(_) => Some(Text::new()),
            _ => None,
        }
    }
    /// Whether it is in a control that has a [`SlotAssignment::Picker`].
    fn is_by_picker(&self, id: NodeId) -> bool {
        let up = self.node(id).parent.and_then(|u| self.element(u));
        let root = up.and_then(|e| e.shadow).and_then(|r| self.shadow(r));
        root.is_some_and(|s| s.slots == SlotAssignment::Picker)
    }
    /// Whether an element is a button and the first element in a `select`.
    /// Such a one is what the control looks like while it is closed.
    pub fn is_first_button(&self, id: NodeId) -> bool {
        self.is_html(id, &local_name!("button"))
            && self
                .parent(id)
                .is_some_and(|u| self.is_html(u, &local_name!("select")))
            && std::iter::successors(self.prev(id), |&n| self.prev(n)).all(|n| !self.is_element(n))
    }
    pub fn is_slot(&self, id: NodeId) -> bool {
        self.is_html(id, &local_name!("slot"))
    }
    /// The slots of a shadow tree.
    pub fn slot_map(&self, root: NodeId) -> Rc<SlotMap> {
        if let Some(m) = self.slot_maps.borrow().get(&root) {
            return m.clone();
        }
        let mut map = SlotMap::default();
        for n in self.descendants(root).filter(|&n| self.is_slot(n)) {
            let name = self
                .attr(n, &local_name!("name"))
                .cloned()
                .unwrap_or_default();
            map.by_name.entry(name.clone()).or_insert_with(|| {
                map.order.push((name, n));
                n
            });
        }
        let map = Rc::new(map);
        self.slot_maps.borrow_mut().insert(root, map.clone());
        map
    }
    /// What is assigned to a slot, in order.
    pub fn assigned_nodes(&self, slot: NodeId) -> Vec<NodeId> {
        let root = self.root(slot);
        let Some(shadow) = self.shadow(root) else {
            return Vec::new();
        };
        let host = shadow.host;
        if shadow.slots == SlotAssignment::Manual {
            let list = self.manual_nodes.get(&slot);
            return list
                .into_iter()
                .flatten()
                .copied()
                .filter(|&n| self.parent(n) == Some(host))
                .collect();
        }
        self.in_slots(root, host, |g| g.get(&slot).cloned())
            .unwrap_or_default()
    }
    /// Whether anything is assigned to a slot.
    pub fn is_given(&self, slot: NodeId) -> bool {
        let root = self.root(slot);
        match self.shadow(root) {
            None => false,
            Some(s) if s.slots == SlotAssignment::Manual => !self.assigned_nodes(slot).is_empty(),
            Some(s) => self.in_slots(root, s.host, |g| g.contains_key(&slot)),
        }
    }
    fn in_slots<R>(&self, root: NodeId, host: NodeId, see: impl FnOnce(&Given) -> R) -> R {
        let mut all = self.given.borrow_mut();
        if all.0 != self.version {
            *all = (self.version, HashMap::new());
        }
        let given = all.1.entry(root).or_insert_with(|| {
            let slots = self.slot_map(root);
            let mut given = Given::new();
            for n in self.children(host) {
                if let Some(s) = self.slot_name(n).and_then(|name| slots.get(&name)) {
                    given.entry(s).or_default().push(n);
                }
            }
            given
        });
        see(given)
    }
    /// What a slot shows of something given to it: that itself, or if it is a
    /// slot of another tree, what that one holds.
    pub fn handed_on(&self, given: NodeId) -> Vec<NodeId> {
        match self.is_slot(given) && self.shadow(self.root(given)).is_some() {
            true => self.flattened_nodes(given),
            false => vec![given],
        }
    }
    /// What shows up in a slot after slots in slots have been resolved, and
    /// the slot's own content where nothing is assigned.
    pub fn flattened_nodes(&self, slot: NodeId) -> Vec<NodeId> {
        let inside = |slot: NodeId| {
            if self.shadow(self.root(slot)).is_none() {
                return Vec::new();
            }
            let mut list = self.assigned_nodes(slot);
            if list.is_empty() {
                list = self
                    .children(slot)
                    .filter(|&n| self.is_element(n) || self.is_text(n))
                    .collect();
            }
            list.reverse();
            list
        };
        let mut out = Vec::new();
        let mut work = inside(slot);
        while let Some(n) = work.pop() {
            if self.is_slot(n) && self.shadow(self.root(n)).is_some() {
                work.extend(inside(n));
            } else {
                out.push(n);
            }
        }
        out
    }
    /// The slots of the tree around `parent` are about to change, or just did,
    /// if there are any in `node`.
    fn slots_change(&mut self, parent: NodeId, node: NodeId) {
        if !self.shadows {
            return;
        }
        let root = self.root(parent);
        if self.shadow(root).is_none() || !self.slot_maps.get_mut().contains_key(&root) {
            return;
        }
        if self.is_slot(node) || self.descendants(node).any(|n| self.is_slot(n)) {
            self.forget_slots(root);
        }
    }
    fn forget_slots(&mut self, root: NodeId) {
        self.touches.push(Touch::Slots(root));
        if let Some(old) = self.slot_maps.get_mut().remove(&root) {
            if self.old_slot_maps.iter().all(|x| x.0 != root) {
                self.old_slot_maps.push((root, old));
            }
        }
    }
    /// Whether an element may be given a shadow tree, leaving aside whether it
    /// has one.
    pub fn may_have_shadow(&self, host: NodeId) -> DomResult<()> {
        let no = |why| Err(DomError("NotSupportedError", why));
        let Some(e) = self.element(host) else {
            return no("Only elements have shadow trees.");
        };
        let custom = valid_custom_name(&e.name.local);
        let known = custom
            || matches!(
                &*e.name.local,
                "article"
                    | "aside"
                    | "blockquote"
                    | "body"
                    | "div"
                    | "footer"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "header"
                    | "main"
                    | "nav"
                    | "p"
                    | "section"
                    | "span"
            );
        if e.name.ns != ns!(html) || !known {
            return no("This element cannot have a shadow tree.");
        }
        let disabled = self
            .definition_for(e.registry, &e.name, e.is.as_ref())
            .is_some_and(|i| self.definitions[i].disable_shadow);
        if disabled {
            return no("This custom element does without shadow trees.");
        }
        Ok(())
    }
    /// Gives an element a shadow tree. The caller has checked that it may have
    /// one.
    pub fn attach_shadow(&mut self, shadow: Shadow) -> NodeId {
        let host = shadow.host;
        let asks = shadow.sheets.as_ref().is_some_and(|t| !t.is_empty());
        let (doc, connected) = (self.node(host).doc, self.node(host).connected);
        let root = self.make(Some(doc), Data::Fragment(Some(Box::new(shadow))));
        let n = self.node_mut(root);
        (n.connected, n.shaded) = (connected, connected);
        if let Some(e) = self.element_mut(host) {
            e.shadow = Some(root);
        }
        self.shadows = true;
        self.step();
        self.touches.push(Touch::Slots(root));
        // Known to be empty, so that the first slots count as a change.
        self.slot_maps.get_mut().insert(root, Rc::default());
        if asks {
            self.unstyled.push(root);
        }
        root
    }
    /// Has whoever names the host of this shadow tree mean another element
    /// inside, or the host itself again.
    pub fn set_reference_target(&mut self, root: NodeId, id: Option<Text>) {
        if let Data::Fragment(Some(s)) = &mut self.node_mut(root).data {
            if s.reference_target != id {
                s.reference_target = id;
                self.step();
            }
        }
    }
    /// The element that is meant where this one is named: itself, or what the
    /// shadow trees say that lie in it and in what they name. `None` when they
    /// name something that is not there.
    pub fn meant_by(&self, named: NodeId) -> Option<NodeId> {
        let mut at = named;
        // Each step goes into a tree further down, so it comes to an end.
        while let Some(root) = self.element(at).and_then(|e| e.shadow) {
            let Some(id) = self.shadow(root).and_then(|s| s.reference_target.as_ref()) else {
                break;
            };
            at = self.by_id(root, id)?;
        }
        Some(at)
    }
    pub fn document_element(&self, doc: NodeId) -> Option<NodeId> {
        self.child_elements(doc).next()
    }
    /// The first child of the root element with this HTML name, for `head`.
    pub fn root_child(&self, doc: NodeId, local: &LocalName) -> Option<NodeId> {
        let root = self.document_element(doc)?;
        if !self.is_html(root, &local_name!("html")) {
            return None;
        }
        self.children(root).find(|&c| self.is_html(c, local))
    }
    pub fn body(&self, doc: NodeId) -> Option<NodeId> {
        let root = self.document_element(doc)?;
        if !self.is_html(root, &local_name!("html")) {
            return None;
        }
        self.children(root).find(|&c| {
            self.is_html(c, &local_name!("body")) || self.is_html(c, &local_name!("frameset"))
        })
    }
}

// ---- Attributes ----

impl Dom {
    /// An attribute without a namespace.
    pub fn attr(&self, id: NodeId, name: &LocalName) -> Option<&Text> {
        self.attr_ns(id, &ns!(), name)
    }
    pub fn has_attr(&self, id: NodeId, name: &LocalName) -> bool {
        self.attr(id, name).is_some()
    }
    #[inline]
    pub fn attr_ns(&self, id: NodeId, ns: &Namespace, local: &LocalName) -> Option<&Text> {
        let all = &self.element(id)?.attrs;
        Some(&all[all.place(ns, local)?].value)
    }
    /// Sets an attribute without a namespace, adding it when it is missing.
    pub fn set_attr(&mut self, id: NodeId, name: LocalName, value: Text) {
        self.set_attr_named(id, plain_name(name), value);
    }
    /// Sets the attribute with this namespace and local name. One already
    /// there keeps its prefix.
    pub fn set_attr_named(&mut self, id: NodeId, name: QualName, value: Text) {
        let Some(e) = self.element(id) else { return };
        match e.attrs.place(&name.ns, &name.local) {
            Some(i) => self.change_attr_at(id, i, value),
            None => self.append_attr(
                id,
                Attribute {
                    name,
                    value,
                    node: None,
                },
            ),
        }
    }
    /// Gives the attribute in place `i` another value.
    pub fn change_attr_at(&mut self, id: NodeId, i: usize, value: Text) {
        let Some(e) = self.element_mut(id) else {
            return;
        };
        let old = std::mem::replace(e.attrs.value_mut(i), value.clone());
        let name = e.attrs[i].name.clone();
        self.attr_changed(id, &name, Some(old), Some(value));
    }
    pub fn append_attr(&mut self, id: NodeId, a: Attribute) {
        let (name, value) = (a.name.clone(), a.value.clone());
        if let Some(node) = a.node {
            if let Data::Attr { owner, .. } = &mut self.node_mut(node).data {
                *owner = Some(id);
            }
        }
        let Some(e) = self.element_mut(id) else {
            return;
        };
        e.attrs.push(a);
        self.attr_changed(id, &name, None, Some(value));
    }
    pub fn remove_attr(&mut self, id: NodeId, name: &LocalName) -> bool {
        self.remove_attr_ns(id, &ns!(), name)
    }
    pub fn remove_attr_ns(&mut self, id: NodeId, ns: &Namespace, local: &LocalName) -> bool {
        let at = self.element(id).and_then(|e| e.attrs.place(ns, local));
        match at {
            Some(i) => {
                self.remove_attr_at(id, i);
                true
            }
            None => false,
        }
    }
    /// Takes an attribute off. Its `Attr` node, if there is one, keeps the
    /// value.
    pub fn remove_attr_at(&mut self, id: NodeId, i: usize) {
        let Some(e) = self.element_mut(id) else {
            return;
        };
        let a = e.attrs.remove(i);
        if let Some(node) = a.node {
            if let Data::Attr { owner, value, .. } = &mut self.node_mut(node).data {
                *owner = None;
                *value = a.value.clone();
            }
        }
        self.attr_changed(id, &a.name, Some(a.value), None);
    }
    /// Puts another attribute, of the same name, in place `i`. The one that was
    /// there keeps its value in its `Attr` node, if it has one.
    pub fn replace_attr_at(&mut self, id: NodeId, i: usize, a: Attribute) {
        let (name, value, node) = (a.name.clone(), a.value.clone(), a.node);
        let Some(e) = self.element_mut(id) else {
            return;
        };
        let old = e.attrs.replace(i, a);
        if let Some(n) = old.node {
            if let Data::Attr { owner, value, .. } = &mut self.node_mut(n).data {
                *owner = None;
                *value = old.value.clone();
            }
        }
        if let Some(n) = node {
            if let Data::Attr { owner, .. } = &mut self.node_mut(n).data {
                *owner = Some(id);
            }
        }
        self.attr_changed(id, &name, Some(old.value), Some(value));
    }
    /// The `Attr` node for the attribute in place `i`, made when first asked
    /// for.
    pub fn attr_node(&mut self, id: NodeId, i: usize) -> NodeId {
        let e = self.element(id).expect("only elements have attributes");
        if let Some(n) = e.attrs[i].node {
            return n;
        }
        let name = Box::new(e.attrs[i].name.clone());
        let doc = self.node(id).doc;
        let node = self.make(
            Some(doc),
            Data::Attr {
                owner: Some(id),
                name,
                value: Text::new(),
            },
        );
        let e = self.element_mut(id).expect("still one");
        e.attrs.set_node(i, node);
        node
    }
    /// The element an `Attr` node is on, and the place it has there.
    pub fn attr_node_place(&self, node: NodeId) -> Option<(NodeId, usize)> {
        let Data::Attr { owner, name, .. } = &self.node(node).data else {
            return None;
        };
        let owner = (*owner)?;
        let at = self.element(owner)?.attrs.place_of(node, name)?;
        Some((owner, at))
    }
    /// An `Attr` node's value, wherever it is kept.
    pub fn attr_node_value(&self, node: NodeId) -> Option<&Text> {
        let Data::Attr { owner, value, .. } = &self.node(node).data else {
            return None;
        };
        if owner.is_none_or(|o| self.element(o).is_none()) {
            return Some(value);
        }
        let (e, at) = self.attr_node_place(node)?;
        Some(&self.element(e)?.attrs[at].value)
    }
    /// The attributes of another element count for this one, or no longer do.
    /// Whoever keeps what follows from them looks again.
    pub fn attributes_from_elsewhere(&mut self, id: NodeId, name: LocalName) {
        self.step();
        if self.touches.on && self.node(id).connected {
            self.touches.push(Touch::Attribute {
                target: id,
                name,
                old: None,
                new: None,
            });
        }
    }
    fn attr_changed(&mut self, id: NodeId, name: &QualName, old: Option<Text>, new: Option<Text>) {
        self.step();
        if self.touches.on && self.node(id).connected {
            self.touches.push(Touch::Attribute {
                target: id,
                name: name.local.clone(),
                old: old.clone(),
                new: new.clone(),
            });
        }
        if let Some(v) = &new {
            self.grown += v.bytes() + crate::weight::ATTRIBUTE;
        }
        if old.is_none()
            && self
                .before_attr
                .get_mut()
                .as_ref()
                .is_some_and(|p| p.0 == name.local)
        {
            *self.before_attr.get_mut() = None;
        }
        if name.local == local_name!("class") {
            self.class_changes += 1;
        }
        if name.ns == ns!() && self.node(id).connected {
            let is_id = name.local == local_name!("id");
            let known = is_id || self.is_known_by_name(id);
            if is_id || name.local == local_name!("name") {
                let index = match (is_id, known) {
                    (true, _) => &mut self.ids,
                    (_, true) => &mut self.names,
                    _ => &mut self.other_names,
                };
                if let Some(old) = &old {
                    forget(index, id, old);
                }
                if let Some(new) = &new {
                    note(index, id, new);
                    self.namings += u64::from(known);
                }
            }
        }
        if self.shadows && name.ns == ns!() && name.local == local_name!("name") && self.is_slot(id)
        {
            let root = self.root(id);
            self.forget_slots(root);
        }
        self.changes.push(Change::Attribute {
            target: id,
            name: name.local.clone(),
            ns: name.ns.clone(),
            old,
            new,
        });
    }
    /// Says so if this new element has event handlers.
    pub(crate) fn note_handlers(&mut self, id: NodeId) {
        if self.element(id).is_some_and(|e| {
            e.attrs
                .iter()
                .any(|a| a.name.ns == ns!() && a.name.local.starts_with("on"))
        }) {
            self.changes.push(Change::Handlers(id));
        }
    }
    /// Whether a window gives this element to scripts by its `name`.
    fn is_known_by_name(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| {
            e.name.ns == ns!(html)
                && matches!(
                    e.name.local,
                    local_name!("embed")
                        | local_name!("form")
                        | local_name!("iframe")
                        | local_name!("frame")
                        | local_name!("img")
                        | local_name!("object")
                )
        })
    }
    /// The address in a document's first `base` element that has one.
    pub fn base_of(&self, doc: NodeId) -> Option<&Text> {
        let href = local_name!("href");
        let first: Vec<NodeId> = self
            .bases
            .iter()
            .copied()
            .filter(|&n| self.node(n).doc == doc && self.has_attr(n, &href))
            .filter(|&n| self.root(n) == doc)
            .collect();
        let first = self.first_of(first)?;
        self.attr(first, &href)
    }
    /// Whether any element in the page has this `id` or name.
    pub fn is_known(&self, name: &Text) -> bool {
        self.ids.contains_key(name) || self.names.contains_key(name)
    }
    /// The elements in a document's own tree that a window knows by a name,
    /// in tree order.
    pub fn known_as(&self, doc: NodeId, name: &Text) -> Vec<NodeId> {
        let mut found: Vec<NodeId> = self.with_id(name).to_vec();
        found.extend(self.names.get(name).into_iter().flatten());
        found.retain(|&n| self.root(n) == doc);
        self.sort(&mut found, |&n| n);
        found.dedup();
        found
    }
}

/// Puts a node into an index by `id` or name.
fn note(index: &mut HashMap<Text, Vec<NodeId>>, node: NodeId, key: &Text) {
    if !key.is_empty() {
        index.entry(key.clone()).or_default().push(node);
    }
}
fn forget(index: &mut HashMap<Text, Vec<NodeId>>, node: NodeId, key: &Text) {
    if let Some(list) = index.get_mut(key) {
        list.retain(|&n| n != node);
        if list.is_empty() {
            index.remove(key);
        }
    }
}

// ---- Changing the tree ----

impl Dom {
    /// What the standard checks before a node goes into `parent` in front of
    /// `child`.
    pub fn check_insert(
        &self,
        node: NodeId,
        parent: NodeId,
        child: Option<NodeId>,
    ) -> DomResult<()> {
        self.check_place(node, parent, child, Leaving::Nothing)
    }
    /// The same for `node` taking the place of `child`.
    pub fn check_replace(&self, node: NodeId, parent: NodeId, child: NodeId) -> DomResult<()> {
        self.check_place(node, parent, Some(child), Leaving::One(child))
    }
    /// The same for `node` taking the place of everything in `parent`.
    pub fn check_replace_all(&self, node: NodeId, parent: NodeId) -> DomResult<()> {
        self.check_place(node, parent, None, Leaving::All)
    }
    fn check_place(
        &self,
        node: NodeId,
        parent: NodeId,
        child: Option<NodeId>,
        leaving: Leaving,
    ) -> DomResult<()> {
        const HIERARCHY: &str = "HierarchyRequestError";
        let parent_is_doc = matches!(self.node(parent).data, Data::Document(_));
        if !parent_is_doc && !matches!(self.node(parent).data, Data::Fragment(_) | Data::Element(_))
        {
            return Err(DomError(HIERARCHY, "This node cannot have children."));
        }
        if (self.node(node).first.is_some() || self.is_element(node)) && self.holds(node, parent) {
            return Err(DomError(HIERARCHY, "The new child contains the parent."));
        }
        if let Some(child) = child {
            if self.node(child).parent != Some(parent) {
                return Err(DomError(
                    "NotFoundError",
                    "The reference node is not a child of this node.",
                ));
            }
        }
        match &self.node(node).data {
            Data::Fragment(_)
            | Data::Doctype(_)
            | Data::Element(_)
            | Data::Text(_)
            | Data::CData(_)
            | Data::Comment(_)
            | Data::Instruction(_) => {}
            _ => return Err(DomError(HIERARCHY, "This kind of node cannot be inserted.")),
        }
        if self.is_text(node) && parent_is_doc {
            return Err(DomError(HIERARCHY, "A document cannot contain text."));
        }
        if matches!(self.node(node).data, Data::Doctype(_)) && !parent_is_doc {
            return Err(DomError(HIERARCHY, "A doctype belongs in a document."));
        }
        if !parent_is_doc {
            return Ok(());
        }
        let everything = leaving == Leaving::All;
        let bad = |what| Err(DomError(HIERARCHY, what));
        let is_doctype = |n: NodeId| matches!(self.node(n).data, Data::Doctype(_));
        let stays = |n: &NodeId| !everything && leaving != Leaving::One(*n);
        // `child` itself counts as following when it stays.
        let doctype_follows = || {
            let from = match leaving {
                Leaving::One(l) => self.next(l),
                _ => child,
            };
            std::iter::successors(from, |&n| self.next(n)).any(is_doctype)
        };
        let element_check = || {
            if self.child_elements(parent).any(|n| stays(&n)) {
                return bad("A document has one root element.");
            }
            if doctype_follows() {
                return bad("The root element comes after the doctype.");
            }
            Ok(())
        };
        match &self.node(node).data {
            Data::Fragment(_) => {
                if self.children(node).any(|n| self.is_text(n)) {
                    return bad("A document cannot contain text.");
                }
                match self.child_elements(node).count() {
                    0 => Ok(()),
                    1 => element_check(),
                    _ => bad("A document has one root element."),
                }
            }
            Data::Element(_) => element_check(),
            Data::Doctype(_) => {
                if self.children(parent).any(|n| is_doctype(n) && stays(&n)) {
                    return bad("A document has one doctype.");
                }
                let before = match child {
                    Some(c) => std::iter::successors(self.prev(c), |&n| self.prev(n))
                        .any(|n| self.is_element(n)),
                    None => !everything && self.child_elements(parent).next().is_some(),
                };
                if before {
                    return bad("The doctype comes before the root element.");
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Puts a node, or everything in a fragment, in front of `child`, or last.
    /// The caller has checked that it may go there.
    pub fn insert(&mut self, node: NodeId, parent: NodeId, child: Option<NodeId>) {
        self.put(node, parent, child, false);
    }
    /// With `quiet`, whoever calls writes down that the parent has changed.
    fn put(&mut self, node: NodeId, parent: NodeId, child: Option<NodeId>, quiet: bool) {
        let child = if child == Some(node) {
            self.next(node)
        } else {
            child
        };
        let nodes: Vec<NodeId> = if matches!(self.node(node).data, Data::Fragment(_)) {
            let nodes: Vec<NodeId> = self.children(node).collect();
            if nodes.is_empty() {
                return;
            }
            for &n in &nodes {
                self.unlink(n);
            }
            if self.telling(node) {
                self.changes.push(Change::Children {
                    target: node,
                    added: Vec::new(),
                    removed: nodes.clone(),
                    prev: None,
                    next: None,
                });
            }
            nodes
        } else {
            vec![node]
        };
        let doc = self.node(parent).doc;
        for &n in &nodes {
            self.adopt(n, doc);
        }
        let prev = match child {
            Some(c) => self.prev(c),
            None => self.node(parent).last,
        };
        self.ranges_make_room(parent, child, nodes.len() as u32);
        for &n in &nodes {
            self.link(n, parent, child);
        }
        self.note_options(&nodes, parent);
        self.step();
        self.inserted(&nodes, parent, prev, child, quiet);
    }
    fn inserted(
        &mut self,
        nodes: &[NodeId],
        parent: NodeId,
        prev: Option<NodeId>,
        child: Option<NodeId>,
        quiet: bool,
    ) {
        if !quiet
            && (self.telling(parent)
                || (!self.node(parent).connected
                    && nodes
                        .iter()
                        .any(|&n| self.is_html(n, &local_name!("input")))))
        {
            self.changes.push(Change::Children {
                target: parent,
                added: nodes.to_vec(),
                removed: Vec::new(),
                prev,
                next: child,
            });
        }
        if self.node(parent).connected {
            if self.is_script(parent) {
                self.changes.push(Change::Filled(parent));
            }
            self.restyled(Some(parent));
            for &n in nodes {
                self.set_connected(n, true);
                self.touches.push(Touch::Came(n));
                self.changes.push(Change::Connected(n));
            }
        }
    }
    /// Whether anybody follows what becomes of the children of `parent`.
    /// Players and pictures do, in a page or not, since tracks and sources are
    /// read there, and so does a field that begins with the text in it.
    fn telling(&self, parent: NodeId) -> bool {
        self.watched
            || self.shadows
            || self.counts_children
            || self.element(parent).is_some_and(|e| {
                // A detached form still groups its radio buttons.
                (matches!(&*e.name.local, "video" | "audio" | "picture" | "textarea")
                    || (e.name.local == local_name!("form") && !self.node(parent).connected))
                    && e.name.ns == ns!(html)
            })
    }
    /// Once the whole document is known, leave space for its nodes and
    /// ordinary notifications. Keep growing incrementally when we can
    /// reuse slots or the document might run out of room.
    pub(crate) fn prepare_plain(&mut self, nodes: usize, reads: usize) {
        if self.free == 0 && nodes <= self.room.saturating_sub(self.grown) / crate::weight::ELEMENT
        {
            self.nodes.reserve(nodes);
            self.changes.reserve(nodes + reads);
        }
    }
    /// A fresh leaf in plain markup belongs to this document already. It
    /// cannot bring options, move a range at the end or leave another parent.
    /// The parser keeps insertion records only for a whole document, never
    /// for the private fragment it is still making.
    pub(crate) fn append_plain(&mut self, n: NodeId, parent: NodeId) {
        debug_assert_eq!(self.node(n).doc, self.node(parent).doc);
        debug_assert!(!self.is_html(n, &local_name!("option")));
        debug_assert!(self.parent(n).is_none() && self.first(n).is_none());
        let prev = self.node(parent).last;
        self.link(n, parent, None);
        self.step();
        if self.node(parent).connected {
            self.inserted(&[n], parent, prev, None, false);
        }
    }
    pub fn append(&mut self, node: NodeId, parent: NodeId) {
        self.insert(node, parent, None);
    }
    pub(crate) fn link(&mut self, n: NodeId, parent: NodeId, child: Option<NodeId>) {
        // Removal alone cannot introduce a match. A move also links.
        if self.before_attr.get_mut().is_some() && self.is_element(n) && self.node(parent).connected
        {
            *self.before_attr.get_mut() = None;
        }
        let prev = match child {
            Some(c) => self.node_mut(c).prev.replace(n),
            None => self.node_mut(parent).last.replace(n),
        };
        match prev {
            Some(p) => self.node_mut(p).next = Some(n),
            None => self.node_mut(parent).first = Some(n),
        }
        let me = self.node_mut(n);
        (me.parent, me.prev, me.next) = (Some(parent), prev, child);
        self.note_move(n, parent);
        self.slots_change(parent, n);
    }
    /// Takes a node out of its parent.
    pub fn remove(&mut self, node: NodeId) {
        let Some(parent) = self.node(node).parent else {
            return;
        };
        let (prev, next) = (self.prev(node), self.next(node));
        self.unlink(node);
        if self.telling(parent) {
            self.changes.push(Change::Children {
                target: parent,
                added: Vec::new(),
                removed: vec![node],
                prev,
                next,
            });
        }
    }
    fn unlink(&mut self, node: NodeId) {
        let Some(parent) = self.node(node).parent else {
            return;
        };
        self.ranges_let_go(node, parent);
        self.move_iterators(node);
        self.note_leaving(node, parent);
        self.cut(node, parent);
        self.step();
        self.restyled(Some(parent));
        if self.node(node).connected {
            self.set_connected(node, false);
            self.changes.push(Change::Disconnected(node, parent));
        }
    }
    /// The tree is another one, and the touches say how.
    fn step(&mut self) {
        self.version += 1;
        self.touches.steps += 1;
    }
    /// The page looks otherwise, though no element is another or has other
    /// styles. Whoever shows it goes by the version.
    pub fn is_to_be_shown_anew(&mut self) {
        self.step();
    }
    /// An element has other styles, though nothing in the tree has changed. To
    /// those who read the touches this is as if its `style` had.
    pub fn looks_otherwise(&mut self, n: NodeId) {
        self.as_if_changed(n, local_name!("style"));
    }
    /// An element has another size than its page gives it, by whoever shows
    /// the page. This is as if its `width` had changed, so what its attributes
    /// say of its styles is asked for again.
    pub fn sized_otherwise(&mut self, n: NodeId) {
        self.as_if_changed(n, local_name!("width"));
    }
    fn as_if_changed(&mut self, target: NodeId, name: LocalName) {
        self.step();
        if self.node(target).connected {
            self.touches.push(Touch::Attribute {
                target,
                name,
                old: None,
                new: None,
            });
        }
    }
    /// Gives an element other attributes for a moment, to look at what it was
    /// like with them. Nobody is told but those who read the touches; whoever
    /// calls this changes them back.
    pub fn swap_attrs(&mut self, n: NodeId, attrs: &mut Attributes) {
        *self.before_attr.get_mut() = None;
        let on = self.touches.on && self.node(n).connected;
        let Some(e) = self.element_mut(n) else { return };
        std::mem::swap(&mut e.attrs, attrs);
        // Where it goes, as the tree counts as the same one.
        self.given.get_mut().1.clear();
        let Some(e) = self.element(n) else { return };
        let value = |all: &Attributes, name: &QualName| {
            let at = all.place(&name.ns, &name.local)?;
            Some(all[at].value.clone())
        };
        let mut told: Vec<Touch> = Vec::new();
        let gone = attrs.iter().filter(|a| value(&e.attrs, &a.name).is_none());
        for a in e.attrs.iter().chain(gone) {
            let (old, new) = (value(attrs, &a.name), value(&e.attrs, &a.name));
            if on && old != new {
                told.push(Touch::Attribute {
                    target: n,
                    name: a.name.local.clone(),
                    old,
                    new,
                });
            }
        }
        self.step();
        told.into_iter().for_each(|t| self.touches.push(t));
    }
    fn note_leaving(&mut self, node: NodeId, parent: NodeId) {
        if !self.touches.on || !self.node(node).connected {
            return;
        }
        let beside = if self.is_element(node) {
            [
                std::iter::successors(self.prev(node), |&n| self.prev(n))
                    .find(|&n| self.is_element(n)),
                std::iter::successors(self.next(node), |&n| self.next(n))
                    .find(|&n| self.is_element(n)),
            ]
        } else {
            [None; 2]
        };
        self.touches.push(Touch::Left(node, parent, beside));
    }
    /// Moves the ends of live ranges behind `child` on, for so many nodes that
    /// are about to come in front of it.
    fn ranges_make_room(&mut self, parent: NodeId, child: Option<NodeId>, count: u32) {
        let (Some(child), true) = (child, self.has_ranges()) else {
            return;
        };
        let mut at = None;
        for r in self.live_ranges() {
            let (start, end) = r.get();
            let moved = [start, end].map(|(n, offset)| {
                let behind = n == parent
                    && offset > 0
                    && offset > *at.get_or_insert_with(|| self.index_of(child));
                (n, if behind { offset + count } else { offset })
            });
            r.set((moved[0], moved[1]));
        }
    }
    /// Moves the ends of live ranges out of a node that is about to leave its
    /// parent.
    fn ranges_let_go(&mut self, node: NodeId, parent: NodeId) {
        if !self.has_ranges() {
            return;
        }
        let mut at = None;
        for r in self.live_ranges() {
            let (start, end) = r.get();
            let moved = [start, end].map(|(n, offset)| {
                if n == parent {
                    let at = *at.get_or_insert_with(|| self.index_of(node));
                    (n, offset - u32::from(offset > at))
                } else if self.contains(node, n) {
                    (parent, *at.get_or_insert_with(|| self.index_of(node)))
                } else {
                    (n, offset)
                }
            });
            r.set((moved[0], moved[1]));
        }
    }
    /// What the standard checks before [`Dom::move_before`].
    pub fn check_move(&self, node: NodeId, parent: NodeId, child: Option<NodeId>) -> DomResult<()> {
        let bad = |why| Err(DomError("HierarchyRequestError", why));
        if self.composed_root(node) != self.composed_root(parent) {
            return bad("A node can only be moved within its tree.");
        }
        if self.holds(node, parent) {
            return bad("The new child contains the parent.");
        }
        if child.is_some_and(|c| self.parent(c) != Some(parent)) {
            return Err(DomError(
                "NotFoundError",
                "The reference node is not a child of this node.",
            ));
        }
        if !self.is_element(node) && self.char_data(node).is_none() {
            return bad("This kind of node cannot be moved.");
        }
        if matches!(self.node(parent).data, Data::Document(_)) {
            if self.is_text(node) {
                return bad("A document cannot contain text.");
            }
            let doctype_follows = || {
                std::iter::successors(child, |&n| self.next(n))
                    .any(|n| matches!(self.node(n).data, Data::Doctype(_)))
            };
            if self.is_element(node)
                && (self.child_elements(parent).next().is_some() || doctype_follows())
            {
                return bad("A document has one root element.");
            }
        }
        Ok(())
    }
    /// Puts a node elsewhere in its tree without its ever having left, so that
    /// it keeps what it would lose by that. The caller has checked it may go.
    pub fn move_before(&mut self, node: NodeId, parent: NodeId, child: Option<NodeId>) {
        let child = if child == Some(node) {
            self.next(node)
        } else {
            child
        };
        let Some(old) = self.node(node).parent else {
            return;
        };
        let (prev, next) = (self.prev(node), self.next(node));
        self.ranges_let_go(node, old);
        self.move_iterators(node);
        self.note_leaving(node, old);
        self.cut(node, old);
        let new_prev = match child {
            Some(c) => self.prev(c),
            None => self.node(parent).last,
        };
        self.ranges_make_room(parent, child, 1);
        self.link(node, parent, child);
        self.note_options(&[node], parent);
        self.step();
        if self.telling(old) || self.telling(parent) {
            self.changes.push(Change::Children {
                target: old,
                added: Vec::new(),
                removed: vec![node],
                prev,
                next,
            });
            self.changes.push(Change::Children {
                target: parent,
                added: vec![node],
                removed: Vec::new(),
                prev: new_prev,
                next: child,
            });
        }
        if self.node(node).connected {
            self.shade(node);
            self.touches.push(Touch::Came(node));
        }
        self.changes.push(Change::Moved(node, old));
    }
    /// Puts a node elsewhere while each range that begins or ends in it, or
    /// right beside it, goes along. An editor that puts a word into `<b>` wants
    /// the word to stay marked.
    pub fn insert_keeping_ranges(&mut self, node: NodeId, parent: NodeId, child: Option<NodeId>) {
        if !self.has_ranges() {
            return self.insert(node, parent, child);
        }
        let child = if child == Some(node) {
            self.next(node)
        } else {
            child
        };
        let old = self.parent(node).map(|p| (p, self.index_of(node)));
        let ranges: Vec<_> = self.live_ranges().map(|r| (r.get(), r)).collect();
        self.insert(node, parent, child);
        let new = self.index_of(node);
        for ((start, end), r) in ranges {
            let kept = [start, end].map(|(n, i)| {
                if self.contains(node, n) {
                    return (n, i);
                }
                let mut i = i;
                if let Some((p, at)) = old.filter(|(p, _)| *p == n) {
                    if i == at || i == at + 1 {
                        return (parent, new + (i - at));
                    }
                    i -= u32::from(i > at && p == n);
                }
                (n, i + u32::from(n == parent && i > new))
            });
            r.set((kept[0], kept[1]));
        }
    }
    /// Takes the links to a node away.
    fn cut(&mut self, node: NodeId, parent: NodeId) {
        self.slots_change(parent, node);
        let (prev, next) = (self.prev(node), self.next(node));
        match prev {
            Some(p) => self.node_mut(p).next = next,
            None => self.node_mut(parent).first = next,
        }
        match next {
            Some(n) => self.node_mut(n).prev = prev,
            None => self.node_mut(parent).last = prev,
        }
        let me = self.node_mut(node);
        (me.parent, me.prev, me.next) = (None, None, None);
        self.note_move(node, parent);
    }
    fn note_move(&mut self, node: NodeId, parent: NodeId) {
        self.moves = self.moves.wrapping_add(1);
        self.node_mut(parent).children_since = self.moves;
        if self.is_element(node) {
            self.element_moves += 1;
        }
    }
    /// Notes for a connected subtree whether it is in a shadow tree.
    fn shade(&mut self, top: NodeId) {
        let shaded = self.parent(top).is_some_and(|p| self.node(p).shaded);
        if self.node(top).shaded == shaded {
            return;
        }
        let mut at = Some(top);
        while let Some(n) = at {
            self.node_mut(n).shaded = shaded;
            at = self.following(n, top);
        }
    }
    /// Marks a subtree, with the shadow trees in it, as in the page or not.
    fn set_connected(&mut self, top: NodeId, connected: bool) {
        let mut work = Vec::new();
        let mut next = Some(top);
        let above = self.parent(top);
        let mut shaded = connected && above.is_some_and(|p| self.node(p).shaded);
        while let Some(root) = next {
            let mut at = Some(root);
            while let Some(n) = at {
                let me = self.node_mut(n);
                (me.connected, me.shaded) = (connected, shaded);
                if connected {
                    self.grow_shown(n);
                }
                if let Some(e) = self.element(n) {
                    work.extend(e.shadow);
                    self.list(n, connected);
                }
                at = self.following(n, root);
            }
            // The others are the shadow trees in it.
            shaded = connected;
            next = work.pop();
        }
    }
    /// Puts an element on the lists of what is in documents, or takes it off.
    fn list(&mut self, n: NodeId, connected: bool) {
        if self.is_html(n, &local_name!("base")) {
            if connected {
                self.bases.push(n);
            } else {
                self.bases.retain(|&b| b != n);
            }
        }
        let id = self.attr(n, &local_name!("id")).cloned();
        let name = self.attr(n, &local_name!("name")).cloned();
        let known = self.is_known_by_name(n);
        let change = if connected { note } else { forget };
        self.namings += u64::from(connected && (id.is_some() || (known && name.is_some())));
        if let Some(id) = id {
            change(&mut self.ids, n, &id);
        }
        if let Some(name) = name {
            let index = match known {
                true => &mut self.names,
                false => &mut self.other_names,
            };
            change(index, n, &name);
        }
    }
    /// Whether there may be a `selectedcontent` somewhere.
    pub fn shows_options(&self) -> bool {
        self.shows_options
    }
    /// Removes every child and puts `node` there instead, if there is one.
    pub fn replace_all(&mut self, parent: NodeId, node: Option<NodeId>) {
        let removed: Vec<NodeId> = self.children(parent).collect();
        let added: Vec<NodeId> = match node {
            Some(n) if matches!(self.node(n).data, Data::Fragment(_)) => self.children(n).collect(),
            Some(n) => vec![n],
            None => Vec::new(),
        };
        // One record tells the whole story, so the single steps say nothing.
        for &c in &removed {
            self.unlink(c);
        }
        if let Some(n) = node {
            self.put(n, parent, None, true);
        }
        if self.telling(parent) && (!added.is_empty() || !removed.is_empty()) {
            self.changes.push(Change::Children {
                target: parent,
                added,
                removed,
                prev: None,
                next: None,
            });
        }
    }
    /// Puts `node` in the place of `child`. The caller has checked it may go.
    pub fn replace(&mut self, node: NodeId, child: NodeId) {
        let Some(parent) = self.node(child).parent else {
            return;
        };
        let mut next = self.next(child);
        if next == Some(node) {
            next = self.next(node);
        }
        let prev = self.prev(child);
        let added: Vec<NodeId> = if matches!(self.node(node).data, Data::Fragment(_)) {
            self.children(node).collect()
        } else {
            vec![node]
        };
        if self.node(node).parent.is_some() {
            self.remove(node);
        }
        // Nothing is left to take away when a node replaces itself.
        let mut removed = Vec::new();
        if self.node(child).parent.is_some() {
            self.unlink(child);
            removed.push(child);
        }
        self.put(node, parent, next, true);
        if self.telling(parent) {
            self.changes.push(Change::Children {
                target: parent,
                added,
                removed,
                prev,
                next,
            });
        }
    }
    /// Moves a node, with all below it, to another document.
    pub fn adopt(&mut self, node: NodeId, doc: NodeId) {
        if self.node(node).parent.is_some() {
            self.remove(node);
        }
        let old = self.node(node).doc;
        if old == doc {
            return;
        }
        let realm_of = |dom: &Dom, doc| dom.document(doc).map_or(0, |d| d.realm);
        let (from, to) = (realm_of(self, old), realm_of(self, doc));
        let mut work = vec![(node, doc)];
        while let Some((root, doc)) = work.pop() {
            // Only the registry of a window comes and goes with the document.
            let registry = self.global_registry(doc);
            let follows = self.shadow(root).is_some_and(|s| {
                (s.registry == NO_REGISTRY && !s.keep_no_registry) || self.is_of_window(s.registry)
            });
            if let (true, Data::Fragment(Some(s))) = (follows, &mut self.node_mut(root).data) {
                s.registry = registry;
            }
            let home = self.moving_home;
            let mut at = Some(root);
            while let Some(n) = at {
                if from != to {
                    self.keep_realm(n, from);
                }
                self.node_mut(n).doc = doc;
                let had = self.element(n).map_or(NO_REGISTRY, |e| e.registry);
                // What knew no custom elements gets to know those of the new
                // window only where everything around it does.
                let loose = match self.node(n).parent.filter(|_| n != root) {
                    Some(up) if had == NO_REGISTRY => self.registry_at(up) == registry,
                    _ => had == NO_REGISTRY || self.is_of_window(had),
                };
                if let Some(e) = self.element_mut(n) {
                    let stays = home || (e.keep_no_registry && had == NO_REGISTRY);
                    if loose && !stays {
                        e.registry = registry;
                    }
                    let (shadow, content) = (e.shadow, e.content);
                    let attrs: Vec<NodeId> = e.attrs.iter().filter_map(|a| a.node).collect();
                    for a in attrs {
                        self.node_mut(a).doc = doc;
                    }
                    work.extend(shadow.map(|s| (s, doc)));
                    if let Some(c) = content {
                        let owner = self.template_owner(doc);
                        work.push((c, owner));
                    }
                }
                at = self.following(n, root);
            }
        }
        self.changes.push(Change::Adopted(node, old));
    }

    /// Notes where a node and its attributes were made, before they go to a
    /// document of another realm.
    fn keep_realm(&mut self, n: NodeId, realm: u16) {
        let count = self.element(n).map_or(0, |e| e.attrs.len());
        let attrs: Vec<NodeId> = (0..count).map(|i| self.attr_node(n, i)).collect();
        for n in attrs.into_iter().chain([n]) {
            let node = self.node_mut(n);
            if node.made_in == OF_DOCUMENT {
                node.made_in = realm;
            }
        }
    }
    /// The registry of the tree a node is in, for what is put there.
    pub fn registry_at(&self, id: NodeId) -> Registry {
        match &self.node(id).data {
            Data::Element(e) => e.registry,
            Data::Fragment(Some(s)) => s.registry,
            Data::Document(d) => d.registry,
            _ => self
                .document(self.node(id).doc)
                .map_or(NO_REGISTRY, |d| d.registry),
        }
    }
    /// Gives a document the registry of the window it has now, with all that is
    /// in it.
    pub fn set_registry(&mut self, doc: NodeId, registry: Registry) {
        if let Some(d) = self.document_mut(doc) {
            d.registry = registry;
        }
        let mut work = vec![doc];
        while let Some(root) = work.pop() {
            if let Data::Fragment(Some(s)) = &mut self.node_mut(root).data {
                if s.registry == NO_REGISTRY && !s.keep_no_registry {
                    s.registry = registry;
                }
            }
            let mut at = self.following(root, root);
            while let Some(n) = at {
                if let Some(e) = self.element_mut(n) {
                    if e.registry == NO_REGISTRY && !e.keep_no_registry {
                        e.registry = registry;
                    }
                    work.extend(e.shadow);
                }
                at = self.following(n, root);
            }
        }
    }
    /// The registry of a document's window, if it has one.
    fn global_registry(&self, doc: NodeId) -> Registry {
        self.document(doc)
            .map(|d| d.registry)
            .filter(|&r| self.is_of_window(r))
            .unwrap_or(NO_REGISTRY)
    }
    /// Whether a registry is the `customElements` of a window, which stays
    /// with the documents of that window.
    pub fn is_of_window(&self, r: Registry) -> bool {
        r == PAGE_REGISTRY || (r != NO_REGISTRY && self.frame_registries.contains(&r))
    }
    /// Has `registry` define `definition.local`. Gives the definition's number.
    pub fn define(&mut self, registry: Registry, definition: Definition) -> usize {
        let at = self.definitions.len();
        self.by_definition
            .insert((registry, definition.name.clone()), at as u32);
        self.defined_tags.insert(definition.local.clone());
        self.definitions.push(definition);
        at
    }
    /// The number of the definition a registry has under a name.
    pub fn defined(&self, registry: Registry, name: &LocalName) -> Option<usize> {
        if self.definitions.is_empty() || registry == NO_REGISTRY {
            return None;
        }
        self.by_definition
            .get(&(registry, name.clone()))
            .map(|&i| i as usize)
    }
    /// The definition for an element, found by its tag or its `is`.
    pub fn definition_for(
        &self,
        registry: Registry,
        name: &QualName,
        is: Option<&LocalName>,
    ) -> Option<usize> {
        if self.definitions.is_empty() || name.ns != ns!(html) {
            return None;
        }
        self.defined(registry, &name.local)
            .filter(|&i| self.definitions[i].local == name.local)
            .or_else(|| {
                self.defined(registry, is?)
                    .filter(|&i| self.definitions[i].local == name.local)
            })
    }
    pub fn definition_of(&self, id: NodeId) -> Option<usize> {
        if self.definitions.is_empty() {
            return None;
        }
        let e = self.element(id)?;
        if e.custom == CustomState::None {
            return None;
        }
        self.definition_for(e.registry, &e.name, e.is.as_ref())
    }
    /// Makes a new element one whose markup never had an `is`.
    pub fn forget_is(&mut self, id: NodeId) {
        if let Some(e) = self.element_mut(id) {
            e.is = None;
            if !valid_custom_name(&e.name.local) {
                e.custom = CustomState::None;
            }
        }
    }
    /// Whether a tag may be that of a custom element.
    pub fn is_defined_tag(&self, local: &LocalName) -> bool {
        self.defined_tags.contains(local)
    }

    /// A copy, with everything below it when `deep`. Listeners and what
    /// scripts attached are not the tree's to copy.
    pub fn clone_node(&mut self, node: NodeId, doc: Option<NodeId>, deep: bool) -> NodeId {
        self.clone_with(node, doc, deep, NO_REGISTRY)
    }
    /// The same, where elements without a registry are given this one.
    pub fn clone_with(
        &mut self,
        node: NodeId,
        doc: Option<NodeId>,
        deep: bool,
        registry: Registry,
    ) -> NodeId {
        let doc = doc.unwrap_or(self.node(node).doc);
        // An explicit list instead of recursion: pages nest thousands deep.
        let mut work = Vec::new();
        let top = self.clone_one(node, (doc, registry), deep, &mut work);
        while let Some((from, to, place)) = work.pop() {
            if self.is_full() {
                self.cut_short();
                break;
            }
            let copy = self.clone_one(from, place, true, &mut work);
            self.link(copy, to, None);
            if self.node(to).connected {
                self.set_connected(copy, true);
            }
        }
        top
    }
    /// Copies one node and adds to `work` what goes into it, the first last:
    /// the node to copy, the copy's parent, and the document it belongs to with
    /// the registry for elements that have none.
    pub(crate) fn clone_one(
        &mut self,
        node: NodeId,
        (doc, mut fallback): (NodeId, Registry),
        deep: bool,
        work: &mut Vec<CloneWork>,
    ) -> NodeId {
        let mut data = self.node(node).data.clone();
        let (mut content, mut shadow) = (None, None);
        match &mut data {
            Data::Document(d) => {
                d.template_owner = None;
                d.has_window = false;
                d.registry = NO_REGISTRY;
            }
            Data::Element(e) => {
                e.attrs.forget_nodes();
                e.script &= script_flag::STARTED;
                if e.custom != CustomState::None {
                    e.custom = CustomState::Undefined;
                    e.definition = None;
                }
                content = e.content.take();
                shadow = e
                    .shadow
                    .take()
                    .filter(|&s| self.shadow(s).is_some_and(|s| s.clonable));
            }
            Data::Attr { owner, value, .. } => {
                if let Some(v) = self.attr_node_value(node) {
                    *value = v.clone();
                }
                *owner = None;
            }
            Data::Fragment(shadow) => *shadow = None,
            _ => {}
        }
        if matches!(data, Data::Document(_)) {
            let copy = self.make(None, data);
            let realm = self.realm;
            if let Some(d) = self.document_mut(copy) {
                d.realm = realm;
            }
            if deep {
                self.clone_later(node, copy, (copy, fallback), work);
            }
            return copy;
        }
        let copy = self.make(Some(doc), data);
        self.note_handlers(copy);
        let registry = self.global_registry(doc);
        let some = !self.definitions.is_empty();
        if let Some(e) = self.element_mut(copy) {
            let without = |a: &Attribute| &*a.name.local == crate::parse::OWN_REGISTRY;
            if e.keep_no_registry && e.attrs.iter().any(without) {
                fallback = NO_REGISTRY;
            }
            if e.registry == NO_REGISTRY {
                e.registry = fallback;
            }
            let had = e.registry;
            if had != registry && self.is_of_window(had) {
                self.element_mut(copy).expect("a copy").registry = registry;
            }
            let e = self.element(copy).expect("a copy");
            if e.custom != CustomState::None && some {
                self.changes.push(Change::Made(copy));
            }
        }
        if let Some(from) = shadow {
            let mut s = self.shadow(from).expect("checked above").clone();
            s.host = copy;
            s.available_to_internals = s.declarative;
            if self.is_of_window(s.registry) {
                s.registry = registry;
            }
            let root = self.attach_shadow(s);
            self.clone_later(from, root, (doc, NO_REGISTRY), work);
        }
        if deep {
            self.clone_later(node, copy, (doc, fallback), work);
        }
        if let Some(from) = content {
            let owner = self.template_owner(doc);
            let fragment = self.make(Some(owner), Data::Fragment(None));
            self.element_mut(copy).expect("a copy").content = Some(fragment);
            self.templates.insert(fragment, copy);
            if deep {
                self.clone_later(from, fragment, (owner, NO_REGISTRY), work);
            }
        }
        copy
    }
    fn clone_later(
        &self,
        from: NodeId,
        to: NodeId,
        place: (NodeId, Registry),
        work: &mut Vec<CloneWork>,
    ) {
        let at = work.len();
        work.extend(self.children(from).map(|c| (c, to, place)));
        work[at..].reverse();
    }
}

// ---- Text ----

impl Dom {
    /// Replaces `count` units at `offset`, moving live ranges as the standard
    /// says.
    pub fn replace_data(
        &mut self,
        id: NodeId,
        offset: u32,
        count: u32,
        with: &Text,
    ) -> DomResult<()> {
        let len = self.length(id);
        if offset > len {
            return Err(DomError(
                "IndexSizeError",
                "The offset is past the end of the text.",
            ));
        }
        let count = count.min(len - offset);
        let added = with.len() as u32;
        self.grow_text(id, with.bytes());
        let old = self
            .watched
            .then(|| self.char_data(id).cloned().unwrap_or_default());
        if let Some(t) = self.char_data_mut(id) {
            t.splice(offset as usize, count as usize, with);
        }
        if matches!(self.node(id).data, Data::Instruction(_)) {
            self.note_mark(id);
        }
        self.step();
        self.touch_text(id);
        if let Some(old) = old {
            self.changes.push(Change::Data { target: id, old });
        }
        if self.follows_text {
            self.changes.push(Change::Text(id));
        }
        if let Some(p) = self.node(id).parent {
            if self.node(p).connected && self.is_script(p) {
                self.changes.push(Change::Filled(p));
            }
            self.restyled(Some(p));
        }
        self.each_range(|_, end| {
            if end.0 == id && end.1 > offset {
                end.1 = if end.1 <= offset + count {
                    offset
                } else {
                    end.1 + added - count
                };
            }
        });
        Ok(())
    }
    pub fn set_data(&mut self, id: NodeId, text: &Text) {
        let len = self.length(id);
        let _ = self.replace_data(id, 0, len, text);
    }
    fn touch_text(&mut self, id: NodeId) {
        if let Some(p) = self.node(id).parent.filter(|_| self.node(id).connected) {
            self.touches.push(Touch::Text(p));
        }
    }
    /// Adds text at the end without telling anybody; for the parser.
    pub fn push_text(&mut self, id: NodeId, more: &str) {
        self.step();
        self.touch_text(id);
        self.grow_text(id, more.len());
        if let Some(t) = self.char_data_mut(id) {
            t.push_str(more);
        }
        if self.follows_text {
            self.changes.push(Change::Text(id));
        }
        self.restyled(self.node(id).parent);
    }
    pub fn split_text(&mut self, id: NodeId, offset: u32) -> DomResult<NodeId> {
        let len = self.length(id);
        if offset > len {
            return Err(DomError(
                "IndexSizeError",
                "The offset is past the end of the text.",
            ));
        }
        let tail = self
            .char_data(id)
            .map(|t| t.slice(offset as usize, len as usize))
            .unwrap_or_default();
        let doc = self.node(id).doc;
        let data = match self.node(id).data {
            Data::CData(_) => Data::CData(tail),
            _ => Data::Text(tail),
        };
        let new = self.make(Some(doc), data);
        if let Some(parent) = self.node(id).parent {
            let next = self.next(id);
            self.insert(new, parent, next);
            let at = self.has_ranges().then(|| self.index_of(id));
            self.each_range(|_, end| {
                if end.0 == id && end.1 > offset {
                    *end = (new, end.1 - offset);
                } else if end.0 == parent && Some(end.1) == at.map(|a| a + 1) {
                    end.1 += 1;
                }
            });
        }
        self.replace_data(id, offset, len - offset, &Text::new())?;
        Ok(new)
    }
    /// `textContent = ...` for whatever kind of node it is.
    pub fn set_text(&mut self, id: NodeId, text: Text) {
        if self.char_data(id).is_some() {
            self.set_data(id, &text);
            return;
        }
        let node = (!text.is_empty()).then(|| {
            let doc = self.node(id).doc;
            self.make_text(doc, text)
        });
        self.replace_all(id, node);
    }
    /// Joins neighbouring text nodes below `root` and drops empty ones.
    pub fn normalize(&mut self, root: NodeId) {
        let texts: Vec<NodeId> = self
            .descendants(root)
            .filter(|&n| matches!(self.node(n).data, Data::Text(_)))
            .collect();
        for n in texts {
            let Some(parent) = self.node(n).parent else {
                continue;
            };
            if self.length(n) == 0 {
                self.remove(n);
                continue;
            }
            // Only if there is more to come does what stands in an empty node
            // move to where the texts meet.
            let more = std::iter::successors(self.next(n), |&s| self.next(s))
                .take_while(|&s| matches!(self.node(s).data, Data::Text(_)))
                .any(|s| self.length(s) > 0);
            while let Some(s) = self.next(n).filter(|_| more) {
                let Data::Text(more) = &self.node(s).data else {
                    break;
                };
                let (more, len) = (more.clone(), self.length(n));
                if !more.is_empty() {
                    let _ = self.replace_data(n, len, 0, &more);
                }
                if self.has_ranges() {
                    // `s` comes right after `n`, so only one count is needed.
                    let index = self.index_of(s);
                    self.each_range(|_, end| {
                        if end.0 == s {
                            *end = (n, end.1 + len);
                        } else if end.0 == parent && end.1 == index {
                            *end = (n, len);
                        }
                    });
                }
                self.remove(s);
            }
        }
    }
}

// ---- Things that follow the tree ----

impl Dom {
    pub fn new_range(&mut self, start: (NodeId, u32), end: (NodeId, u32)) -> Rc<RangeEnds> {
        // Sweep dead weak references before growing, not on every new
        // range: creating many live ranges must not scan the whole set.
        if self.ranges.len() == self.ranges.capacity() {
            self.ranges.retain(|r| r.strong_count() > 0);
        }
        let r = Rc::new(Cell::new((start, end)));
        self.ranges.push(Rc::downgrade(&r));
        r
    }
    pub fn new_iterator(&mut self, root: NodeId) -> Rc<IteratorPlace> {
        self.iterators.retain(|r| r.strong_count() > 0);
        let r = Rc::new(Cell::new((root, root, true)));
        self.iterators.push(Rc::downgrade(&r));
        r
    }
    fn has_ranges(&self) -> bool {
        !self.ranges.is_empty()
    }
    fn live_ranges(&self) -> impl Iterator<Item = Rc<RangeEnds>> + '_ {
        self.ranges.iter().filter_map(Weak::upgrade)
    }
    /// Visits both ends of every live range; the first argument says whether
    /// it is the start.
    fn each_range(&mut self, mut f: impl FnMut(bool, &mut (NodeId, u32))) {
        self.ranges.retain(|r| {
            let Some(r) = r.upgrade() else { return false };
            let (mut start, mut end) = r.get();
            f(true, &mut start);
            f(false, &mut end);
            r.set((start, end));
            true
        });
    }
    /// The step of removing a node that moves iterators standing on it.
    fn move_iterators(&mut self, gone: NodeId) {
        if self.iterators.is_empty() {
            return;
        }
        let list: Vec<Rc<IteratorPlace>> =
            self.iterators.iter().filter_map(Weak::upgrade).collect();
        for it in list {
            let (root, at, before) = it.get();
            if gone == root || !self.contains(gone, at) || !self.contains(root, gone) {
                continue;
            }
            if before {
                if let Some(next) = self.after(gone, root) {
                    it.set((root, next, true));
                    continue;
                }
            }
            let to = match self.prev(gone) {
                Some(mut p) => {
                    while let Some(last) = self.node(p).last {
                        p = last;
                    }
                    p
                }
                None => self.node(gone).parent.unwrap_or(root),
            };
            it.set((root, to, false));
        }
    }
}

/// Whether a custom element may have this name.
pub fn valid_custom_name(s: &str) -> bool {
    s.contains('-')
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && !s.contains(|c: char| {
            c.is_ascii_uppercase()
                || matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ' | '\0' | '/' | '>')
        })
        && !matches!(
            s,
            "annotation-xml"
                | "color-profile"
                | "font-face"
                | "font-face-src"
                | "font-face-uri"
                | "font-face-format"
                | "font-face-name"
                | "missing-glyph"
        )
}

/// `prefix:local` as it is written.
pub fn written(name: &QualName) -> String {
    match &name.prefix {
        Some(p) => format!("{p}:{}", name.local),
        None => name.local.to_string(),
    }
}
pub fn prefixed(prefix: Option<&str>, ns: Namespace, local: &str) -> QualName {
    QualName::new(prefix.map(Prefix::from), ns, LocalName::from(local))
}
