//! Which style sheets a document has: `style` and `link` elements, what they
//! import, and the sheets scripts adopted.

use super::media::{self, Named};
use super::objects::{css, thing, Thing};
use super::rules::{Rule, Sheet, What};
use crate::event::{fire, Target, QUIET};
use crate::net::{Arrival, Head, Rank, Request};
use crate::page::{page, Part};
use kobo_dom::{local_name, Data, Dom, LocalName, NodeId, Text};
use kobo_js::{Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A sheet on its way, with all it imports.
struct Group {
    owner: NodeId,
    /// The window whose `load` or scripts wait for it.
    realm: RealmId,
    /// Requests that have not been answered.
    left: Cell<u32>,
    failed: Cell<bool>,
    /// Scripts of the parser wait for it.
    blocks: Cell<bool>,
    /// The element wants another sheet by now.
    dead: Cell<bool>,
}
enum Whose {
    Link,
    Import(Rc<Rule>),
}
struct Load {
    group: Rc<Group>,
    whose: Whose,
    url: String,
    head: Head,
    body: Vec<u8>,
    /// The page does not want it from there.
    refused: bool,
}

#[derive(Default)]
pub struct Sheets {
    /// The sheet of each `style` and `link` that has one.
    of: HashMap<NodeId, Rc<Sheet>>,
    /// See [`in_order`].
    order: InOrder,
    /// Arrays behind `adoptedStyleSheets`.
    /// The documents those lists were made in.
    pub adopted_in: HashMap<NodeId, NodeId>,
    /// Links whose `disabled` was taken away, which turns even an alternate
    /// sheet on.
    enabled: std::collections::HashSet<NodeId>,
    /// The `style` that the page's rules refused last, with its text.
    refused: Option<(NodeId, String)>,
    pub adopted: HashMap<NodeId, Obj>,
    groups: HashMap<NodeId, Rc<Group>>,
    loading: HashMap<u64, Load>,
    /// Sheets that the page does not want, about to be told so.
    ready: Vec<Load>,
    /// `style` elements about to be told that they have loaded.
    telling: Vec<NodeId>,
    /// The set of sheets with a title that is in use, by document.
    preferred: HashMap<NodeId, String>,
    /// What comes into the tree now was put there by the parser.
    parsing: bool,
    /// Goes up when any sheet or its rules change.
    pub version: u64,
    /// Goes up with it when all has to be worked out anew, and not only what
    /// hangs on sheets that are others by their places or stamps.
    pub whole: u64,
}
impl Part for Sheets {
    fn weigh(&self) -> usize {
        self.of.values().map(|s| s.weigh()).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let loading = self.groups.values().filter(|g| !g.dead.get());
        loading
            .map(|g| g.owner)
            .chain(self.telling.clone())
            .collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|n, _| !gone(*n));
        self.order = InOrder::default();
        self.adopted.retain(|n, _| !gone(*n));
        self.adopted_in.retain(|n, _| !gone(*n));
        self.enabled.retain(|n| !gone(*n));
        self.refused = self.refused.take().filter(|r| !gone(r.0));
        self.groups.retain(|n, _| !gone(*n));
        self.preferred.retain(|n, _| !gone(*n));
    }
}
/// Whether what comes into the tree now was put there by the parser.
pub fn is_parsing(vm: &mut Vm) -> bool {
    sheets(vm).parsing
}
pub fn sheets(vm: &mut Vm) -> &mut Sheets {
    page(vm).part::<Sheets>()
}
/// Other sheets are in use, or one has other rules, which its stamp tells.
pub fn changed(vm: &mut Vm) {
    page(vm).styled = None;
    sheets(vm).version += 1;
}
/// Something about the sheets is different that no stamp tells of, so styles
/// have to be worked out anew.
pub fn changed_all(vm: &mut Vm) {
    page(vm).styled = None;
    let s = sheets(vm);
    s.version += 1;
    s.whole += 1;
}
/// Sheets in the order of the tree, each with the root of its tree and the
/// element it belongs to.
#[derive(Default)]
struct InOrder {
    /// The version of the tree this is for, unless sheets came or went since.
    of: Option<u64>,
    all: Rc<Vec<(NodeId, NodeId, Rc<Sheet>)>>,
}
/// The sheets of elements in their order. Scripts go through
/// `document.styleSheets` by numbers, so this is asked again and again.
fn in_order(vm: &mut Vm) -> Rc<Vec<(NodeId, NodeId, Rc<Sheet>)>> {
    let version = page(vm).dom.version;
    let s = sheets(vm);
    if s.order.of == Some(version) {
        return s.order.all.clone();
    }
    // Most are where they were, and a list that is in order already is sorted
    // with few questions.
    let mut left = s.of.clone();
    let mut all = Vec::with_capacity(left.len());
    for (_, n, _) in s.order.all.iter() {
        all.extend(left.remove(n).map(|s| (*n, *n, s)));
    }
    all.extend(left.into_iter().map(|(n, s)| (n, n, s)));
    let dom = &page(vm).dom;
    all.iter_mut().for_each(|x| x.0 = dom.root(x.1));
    dom.sort(&mut all, |x| x.1);
    let all = Rc::new(all);
    sheets(vm).order = InOrder {
        of: Some(version),
        all: all.clone(),
    };
    all
}
/// The sheets of all documents and shadow roots, as [`listed`] gives them.
pub fn by_root(vm: &mut Vm) -> HashMap<NodeId, Vec<Rc<Sheet>>> {
    let mut all: HashMap<NodeId, Vec<Rc<Sheet>>> = HashMap::new();
    for (root, _, s) in in_order(vm).iter() {
        all.entry(*root).or_default().push(s.clone());
    }
    all
}

/// Follows up what the parser put into the tree.
pub fn from_parser(vm: &mut Vm) -> Res<()> {
    sheets(vm).parsing = true;
    let done = crate::changes::settle(vm);
    sheets(vm).parsing = false;
    done
}

pub fn of(vm: &mut Vm, n: NodeId) -> Option<Rc<Sheet>> {
    sheets(vm).of.get(&n).cloned()
}
/// The sheets of a document or shadow root in their order, without those a
/// script adopted.
pub fn listed(vm: &mut Vm, root: NodeId) -> Vec<Rc<Sheet>> {
    let all = in_order(vm);
    let own = all.iter().filter(|x| x.0 == root);
    own.map(|x| x.2.clone()).collect()
}
/// Sheets that scripts made are for one document. A shadow root that has moved
/// to another one leaves them behind, unless one of the two is what holds the
/// contents of the templates of the other.
pub fn forget_adopted(vm: &mut Vm, root: NodeId) -> bool {
    let doc = page(vm).dom.node(root).doc;
    let s = sheets(vm);
    let Some(&list) = s.adopted.get(&root) else {
        return false;
    };
    let Some(old) = s.adopted_in.insert(root, doc).filter(|d| *d != doc) else {
        return false;
    };
    let dom = &page(vm).dom;
    let holds = |a, b| dom.document(a).is_some_and(|d| d.template_owner == Some(b));
    if !holds(old, doc) && !holds(doc, old) {
        // This is a list of its own that no script can have made to refuse it.
        let none = Value::from_u32(0);
        return vm.set(list, kobo_js::atom::Atom::LENGTH, none).is_ok();
    }
    false
}
/// Something went to another document, perhaps with shadow roots in it.
pub fn left_behind(vm: &mut Vm) {
    let all: Vec<NodeId> = sheets(vm).adopted.keys().copied().collect();
    for root in all {
        if forget_adopted(vm, root) {
            changed(vm);
        }
    }
}
pub fn adopted(vm: &mut Vm, root: NodeId) -> Vec<Rc<Sheet>> {
    forget_adopted(vm, root);
    let Some(&list) = sheets(vm).adopted.get(&root) else {
        return Vec::new();
    };
    let all = vm.heap.obj(list).elems().to_vec();
    all.into_iter()
        .filter_map(|v| match thing(vm, v) {
            Some(Thing::Sheet(s)) => Some(s),
            _ => None,
        })
        .collect()
}

/// Takes an element's sheet away.
fn drop_sheet(vm: &mut Vm, n: NodeId) {
    if let Some(s) = sheets(vm).of.remove(&n) {
        s.owner.set(None);
        sheets(vm).order.of = None;
        changed(vm);
    }
    abandon(vm, n);
}
/// Stops waiting for what an element asked for.
fn abandon(vm: &mut Vm, n: NodeId) {
    if let Some(g) = sheets(vm).groups.remove(&n) {
        g.dead.set(true);
        if !vm.has_realm(g.realm) {
            return;
        }
        vm.in_realm(g.realm, |vm| {
            if g.blocks.replace(false) {
                page(vm).scripts.sheets -= 1;
            } else {
                crate::reader::hold_load(vm, false);
            }
        });
    }
}
/// A frame shows another document now, and nobody waits for the sheets of the
/// one before.
pub fn forget(vm: &mut Vm, doc: NodeId) {
    let all: Vec<NodeId> = sheets(vm).groups.keys().copied().collect();
    for n in all {
        if page(vm).dom.node(n).doc == doc {
            abandon(vm, n);
        }
    }
    let told = std::mem::take(&mut sheets(vm).telling);
    let dom = &page(vm).dom;
    let left = told.into_iter().filter(|&n| dom.node(n).doc != doc);
    sheets(vm).telling = left.collect();
}
/// Something has another place now. Where a sheet stands decides which rules
/// have the last word.
pub fn moved(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    if p.part_ref::<Sheets>()
        .is_some_and(|s| s.of.keys().any(|&n| p.dom.contains(top, n)))
    {
        sheets(vm).order.of = None;
        changed(vm);
    }
}
/// Elements left the document, and their sheets with them.
pub fn removed(vm: &mut Vm) {
    // Most removals leave every sheet in place. Only keep the owners
    // we need after giving up the borrow to cancel their loads.
    let p = page(vm);
    let Some(s) = p.part_ref::<Sheets>() else {
        return;
    };
    let gone: Vec<_> =
        s.of.keys()
            .chain(s.groups.keys())
            .copied()
            .filter(|&n| !p.dom.node(n).connected)
            .collect();
    for n in gone {
        drop_sheet(vm, n);
    }
}

/// Whether a node is an instruction in front of an XML document that names a
/// sheet, which is as good as a link to it.
pub fn is_instruction(dom: &Dom, n: NodeId) -> bool {
    let is_one = match &dom.node(n).data {
        Data::Instruction(b) => b.0.to_str() == "xml-stylesheet",
        _ => false,
    };
    is_one
        && dom.parent(n).is_some_and(|up| {
            let doc = dom.document(up);
            doc.is_some_and(|d| !d.html)
        })
}
fn attr(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    if let Data::Instruction(b) = &page(vm).dom.node(n).data {
        let all = kobo_dom::instruction::attributes(&b.1);
        let own = all.into_iter().find(|a| a.0.to_str() == name);
        return own.map(|a| a.1.to_str());
    }
    let name = LocalName::from(name);
    page(vm).dom.attr(n, &name).map(Text::to_str)
}
fn is_css(kind: Option<String>) -> bool {
    kind.is_none_or(|k| k.is_empty() || k.eq_ignore_ascii_case("text/css"))
}
/// Gives an element its sheet. The first one with a title decides which of
/// those with titles are in use.
fn adopt(vm: &mut Vm, n: NodeId, sheet: Rc<Sheet>, alternate: bool) {
    let doc = page(vm).dom.node(n).doc;
    let title = sheet.title.borrow().clone();
    let turned_on = sheets(vm).enabled.contains(&n);
    if !title.is_empty() && !turned_on {
        let preferred = &mut sheets(vm).preferred;
        if !alternate && !preferred.contains_key(&doc) {
            preferred.insert(doc, title.clone());
        }
        let used = preferred.get(&doc) == Some(&title);
        sheet.disabled.set(!used);
    }
    sheet.owner.set(Some(n));
    sheets(vm).order.of = None;
    if let Some(old) = sheets(vm).of.insert(n, sheet) {
        old.owner.set(None);
    }
    changed(vm);
}
/// A `<meta http-equiv=default-style>` came into the page. It names the sheets
/// with a title that are in use from now on.
pub fn meta(vm: &mut Vm, n: NodeId) {
    let is_one = attr(vm, n, "http-equiv").is_some_and(|t| t.eq_ignore_ascii_case("default-style"));
    if !is_one {
        return;
    }
    let name = attr(vm, n, "content").unwrap_or_default();
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if name.is_empty() || p.dom.root(n) != doc {
        return;
    }
    let all = sheets(vm);
    let own = all.of.iter().filter(|(n, _)| !all.enabled.contains(n));
    let own: Vec<(NodeId, Rc<Sheet>)> = own.map(|(&n, s)| (n, s.clone())).collect();
    all.preferred.insert(doc, name.clone());
    all.order.of = None;
    for (n, sheet) in own {
        let title = sheet.title.borrow();
        if !title.is_empty() && page(vm).dom.node(n).doc == doc {
            sheet.disabled.set(*title != name);
        }
    }
    changed(vm);
}
/// Whether this document fetches anything.
fn is_shown(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    crate::legacy::is_seen(p, doc)
}
/// Fetches what the sheets of a page need that was read before a frame had it.
pub fn frame_shown(vm: &mut Vm, doc: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    let is_link = |n: NodeId| dom.is_html(n, &local_name!("link")) || is_instruction(dom, n);
    let all = dom.descendants(doc);
    let all: Vec<NodeId> = all.filter(|&n| is_link(n) || dom.is_style(n)).collect();
    for n in all {
        if page(vm).dom.is_style(n) {
            let Some(sheet) = of(vm, n) else { continue };
            let g = begin(vm, n, &sheet);
            fetch_imports(vm, &sheet, &g);
            end_of_one(vm, &g)?;
        } else {
            link(vm, n)?;
        }
    }
    Ok(())
}
/// Whether the end of the document is not to be told of yet: browsers do not
/// read past a sheet that is linked to within the body. Those that are measured
/// as soon as the page is read have their looks by then.
pub fn holds_end(vm: &mut Vm) -> bool {
    if page(vm).scripts.sheets == 0 {
        return false;
    }
    let of_blocking = { sheets(vm).groups.iter() }.filter(|(_, g)| g.blocks.get());
    let all: Vec<NodeId> = of_blocking.map(|(n, _)| *n).collect();
    let p = page(vm);
    let Some(body) = { p.document }.and_then(|d| p.dom.root_child(d, &local_name!("body"))) else {
        return false;
    };
    all.iter().any(|n| p.dom.ancestors(*n).any(|a| a == body))
}
/// Whether an element waits for its sheet, and if so, whether that is one the
/// parser has come to.
pub fn waits_for(vm: &mut Vm, n: NodeId) -> Option<bool> {
    sheets(vm).groups.get(&n).map(|g| g.blocks.get())
}
/// Whether a document waits for sheets.
pub fn is_waiting(vm: &mut Vm, doc: NodeId) -> bool {
    let all: Vec<NodeId> = sheets(vm).groups.keys().copied().collect();
    all.iter().any(|n| page(vm).dom.node(*n).doc == doc)
}

fn tell(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    match Target::of(vm, v) {
        Some(t) => fire(vm, t, kind, QUIET).map(|_| ()),
        None => Ok(()),
    }
}
/// Reads a `style` element that came into a document or has other text now.
pub fn style(vm: &mut Vm, n: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if !dom.node(n).connected || dom.is_being_read(n) {
        return Ok(());
    }
    if !is_css(attr(vm, n, "type")) {
        drop_sheet(vm, n);
        return Ok(());
    }
    let text = page(vm).dom.child_text(n).to_str();
    if let Some(old) = of(vm, n) {
        // Both its arrival and its text are told, and one sheet is enough.
        if !old.changed.get() && !css(vm).knows(&old) && old.is_from(&text) {
            return Ok(());
        }
    }
    drop_sheet(vm, n);
    let refused = sheets(vm).refused.take();
    if refused.is_some_and(|r| r.0 == n && r.1 == text) {
        return Ok(());
    }
    if !crate::csp::may_run(vm, Some(n), crate::csp::What::Style, &text) {
        sheets(vm).refused = Some((n, text));
        let v = crate::page::wrap(vm, n);
        crate::task::queue(vm, |vm, v| tell(vm, v, "error"), v);
        return Ok(());
    }
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let title = attr(vm, n, "title").unwrap_or_default();
    let in_shadow = page(vm).dom.root(n) != doc;
    let mut sheet = Sheet::new(&text, &base);
    sheet.is_old = crate::document::is_old(&page(vm).dom, doc);
    sheet.title = RefCell::new(if in_shadow { String::new() } else { title });
    let list = attr(vm, n, "media").unwrap_or_default();
    *sheet.media.borrow_mut() = media::parse(&list);
    let sheet = Rc::new(sheet);
    adopt(vm, n, sheet.clone(), false);
    if !is_shown(vm, n) {
        return Ok(());
    }
    let g = begin(vm, n, &sheet);
    fetch_imports(vm, &sheet, &g);
    end_of_one(vm, &g)
}
/// Notes that an element waits for its sheet. One answer is always owed, so
/// that nothing is finished before all has been asked for.
fn begin(vm: &mut Vm, n: NodeId, sheet: &Sheet) -> Rc<Group> {
    let p = page(vm);
    let main = p.document == Some(p.dom.node(n).doc);
    let blocks = main && sheets(vm).parsing && applies(vm, sheet);
    if blocks {
        page(vm).scripts.sheets += 1;
    } else {
        crate::reader::hold_load(vm, true);
    }
    let g = Rc::new(Group {
        owner: n,
        realm: vm.realm(),
        left: Cell::new(1),
        failed: Cell::new(false),
        blocks: Cell::new(blocks),
        dead: Cell::new(false),
    });
    sheets(vm).groups.insert(n, g.clone());
    g
}
/// Whether the media of a sheet are those of this screen.
pub fn applies(vm: &mut Vm, sheet: &Sheet) -> bool {
    let s = super::watch::screen(vm);
    let none = |_: &str| -> Option<Named> { None };
    media::matches(&sheet.media.borrow(), &s, &none)
}
pub fn is_for_screen(vm: &mut Vm, media: &str) -> bool {
    let blank = Sheet::new("", "");
    *blank.media.borrow_mut() = media::parse(media);
    applies(vm, &blank)
}
fn end_of_one(vm: &mut Vm, g: &Rc<Group>) -> Res<()> {
    g.left.set(g.left.get() - 1);
    if g.left.get() > 0 || g.dead.get() || !vm.has_realm(g.realm) {
        return Ok(());
    }
    vm.in_realm(g.realm, |vm| end_of_all(vm, g))
}
fn end_of_all(vm: &mut Vm, g: &Rc<Group>) -> Res<()> {
    let n = g.owner;
    sheets(vm).groups.remove(&n);
    let was_blocking = g.blocks.replace(false);
    if was_blocking {
        page(vm).scripts.sheets -= 1;
    }
    if !page(vm).dom.is_element(n) {
        // An instruction hears of nothing.
        if !was_blocking {
            crate::reader::hold_load(vm, false);
        }
        return Ok(());
    }
    if page(vm).dom.is_html(n, &local_name!("link")) {
        if !was_blocking {
            crate::reader::hold_load(vm, false);
        }
        let kind = if g.failed.get() { "error" } else { "load" };
        return fire(vm, Target::Node(n), kind, QUIET).map(|_| ());
    }
    // What is in the document itself is there at once, and its event comes
    // later all the same.
    if was_blocking {
        crate::reader::hold_load(vm, true);
    }
    if sheets(vm).telling.contains(&n) {
        crate::reader::hold_load(vm, false);
        return Ok(());
    }
    sheets(vm).telling.push(n);
    let v = crate::page::wrap(vm, n);
    let told = match g.failed.get() {
        true => |vm: &mut Vm, v| tell_style(vm, v, "error"),
        false => |vm: &mut Vm, v| tell_style(vm, v, "load"),
    };
    crate::task::queue(vm, told, v);
    Ok(())
}
fn tell_style(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    crate::reader::hold_load(vm, false);
    if let Some(Target::Node(n)) = Target::of(vm, v) {
        sheets(vm).telling.retain(|x| *x != n);
        fire(vm, Target::Node(n), kind, QUIET)?;
    }
    Ok(())
}

/// Asks for every sheet that one imports.
fn fetch_imports(vm: &mut Vm, sheet: &Rc<Sheet>, g: &Rc<Group>) {
    if !sheet.may_import() {
        return;
    }
    let all: Vec<Rc<Rule>> = sheet
        .rules()
        .iter()
        .filter(|r| matches!(r.what, What::Import { .. }))
        .cloned()
        .collect();
    for r in all {
        fetch_import(vm, sheet, r, g);
    }
}
fn fetch_import(vm: &mut Vm, sheet: &Rc<Sheet>, r: Rc<Rule>, g: &Rc<Group>) {
    let What::Import {
        url,
        asking,
        supports,
        ..
    } = &r.what
    else {
        return;
    };
    if let Some(s) = supports {
        let names = sheet.names.borrow().clone();
        let holds = super::decl::Holds::of_page(sheet.is_old);
        let yes = media::supports(s, &names, holds)
            .or_else(|| media::supports(&format!("({s})"), &names, holds));
        if yes != Some(true) {
            return;
        }
    }
    let Some(url) = crate::url::resolve(&sheet.base, url) else {
        return;
    };
    // One that imports itself would never come to an end.
    let mut at = Some(sheet.clone());
    let bare = |u: &str| u.split('#').next().unwrap_or("").to_string();
    while let Some(s) = at {
        if s.href.as_deref().is_some_and(|h| bare(h) == bare(&url)) {
            return;
        }
        let above = s.owner_rule.borrow().upgrade();
        at = above.and_then(|r| r.home());
    }
    let mut request = request(&url, asking.across.as_deref());
    request.policy = asking.policy.unwrap_or(sheet.policy());
    request.told = sheet.href.as_ref().map_or("", |_| &*sheet.base).into();
    // What a sheet names that the page may not read is not for it to hear of.
    request.initiator = if sheet.closed { "" } else { "css" };
    start(vm, g, Whose::Import(r), request);
}
/// What is asked for a sheet. `across` is what `crossorigin` says, if it is
/// there: another site has to agree then.
pub fn request(url: &str, across: Option<&str>) -> Request {
    let mut request = Request::get(url);
    request.initiator = "link";
    request.dest = "style";
    if let Some(how) = across {
        request.across(how);
    }
    let accept = "text/css,*/*;q=0.1";
    request.headers.push(("Accept".into(), accept.into()));
    request
}
fn start(vm: &mut Vm, g: &Rc<Group>, whose: Whose, mut request: Request) {
    g.left.set(g.left.get() + 1);
    if g.blocks.get() {
        request.rank = Rank::First;
    }
    let mut load = Load {
        group: g.clone(),
        whose,
        url: request.url.clone(),
        head: Head::default(),
        body: Vec::new(),
        refused: false,
    };
    let sheet = crate::csp::What::Sheet;
    load.refused = !match load.whose {
        Whose::Link => crate::csp::may_show(vm, g.owner, sheet, &load.url),
        _ => crate::csp::may_use_here(vm, sheet, &load.url),
    } || !is_described(vm, g.owner, &load);
    if load.refused {
        sheets(vm).ready.push(load);
        let read_it = |vm: &mut Vm, _| {
            // Those whose element wants another one by now are here as well.
            let load = sheets(vm).ready.remove(0);
            finish(vm, load, true)
        };
        crate::task::queue(vm, read_it, Value::UNDEFINED);
        return;
    }
    let blocks = crate::held::would_hold(page(vm), g.owner, g.blocks.get());
    let request = page(vm).sign(request);
    let id = page(vm).wire.borrow_mut().start(request);
    if blocks {
        page(vm).wire.borrow_mut().holds_paint(id);
    }
    sheets(vm).loading.insert(id, load);
}
/// A script put an `@import` into a sheet.
pub fn import_inserted(vm: &mut Vm, sheet: &Rc<Sheet>, r: &Rc<Rule>) {
    let mut top = sheet.clone();
    while let Some(s) = {
        let above = top.owner_rule.borrow().upgrade();
        above.and_then(|r| r.home())
    } {
        top = s;
    }
    let Some(n) = top.owner.get().filter(|n| is_shown(vm, *n)) else {
        return;
    };
    let g = match sheets(vm).groups.get(&n) {
        Some(g) => g.clone(),
        None => begin(vm, n, &top),
    };
    let new = g.left.get() == 1;
    fetch_import(vm, sheet, r.clone(), &g);
    if new && g.left.get() > 1 {
        g.left.set(g.left.get() - 1);
    } else if new {
        // Nothing was asked for, and nobody needs to hear of that.
        sheets(vm).groups.remove(&n);
        crate::reader::hold_load(vm, false);
    }
}

fn is_sheet_link(vm: &mut Vm, n: NodeId) -> Option<bool> {
    if !page(vm).dom.is_element(n) {
        let alternate = attr(vm, n, "alternate").is_some_and(|t| t == "yes");
        let good = is_instruction(&page(vm).dom, n) && is_css(attr(vm, n, "type"));
        return good.then_some(alternate);
    }
    let rel = attr(vm, n, "rel")?.to_ascii_lowercase();
    let has = |w: &str| rel.split_ascii_whitespace().any(|x| x == w);
    let alternate = has("alternate");
    let good = has("stylesheet") && is_css(attr(vm, n, "type"));
    (good && attr(vm, n, "disabled").is_none()).then_some(alternate)
}
/// Fetches the sheet of a `link` that came into the document or now means
/// another one.
pub fn link(vm: &mut Vm, n: NodeId) -> Res<()> {
    // The sheet it has stays until the new one is there.
    abandon(vm, n);
    let shown = page(vm).dom.node(n).connected && is_shown(vm, n);
    let href = attr(vm, n, "href").filter(|h| !h.is_empty());
    let own = is_sheet_link(vm, n);
    if own.is_none() && page(vm).dom.is_element(n) {
        crate::preload::link(vm, n);
    }
    let (Some(alternate), Some(href), true) = (own, href, shown) else {
        drop_sheet(vm, n);
        return Ok(());
    };
    let title = attr(vm, n, "title").unwrap_or_default();
    if alternate && title.is_empty() {
        drop_sheet(vm, n);
        return Ok(());
    }
    let Some(url) = crate::html::address(vm, n, &href.as_str().into()) else {
        if !page(vm).dom.is_element(n) {
            return Ok(());
        }
        let v = crate::page::wrap(vm, n);
        crate::task::queue(vm, |vm, v| tell(vm, v, "error"), v);
        return Ok(());
    };
    // Only its media matter here.
    let blank = Sheet::new("", "");
    let list = attr(vm, n, "media").unwrap_or_default();
    *blank.media.borrow_mut() = media::parse(&list);
    let g = begin(vm, n, &blank);
    if alternate && g.blocks.replace(false) {
        page(vm).scripts.sheets -= 1;
        crate::reader::hold_load(vm, true);
    }
    let across = attr(vm, n, "crossorigin");
    let mut request = request(&url, across.as_deref());
    request.policy = crate::fetch::policy::of_element(page(vm), n);
    if !applies(vm, &blank) {
        request.rank = Rank::Later;
    }
    start(vm, &g, Whose::Link, request);
    g.left.set(1);
    Ok(())
}
pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName) -> Res<()> {
    let dom = &page(vm).dom;
    let is_link = dom.is_html(n, &local_name!("link"));
    let turned_on = is_link && &**name == "disabled" && !dom.has_attr(n, &local_name!("disabled"));
    if turned_on {
        sheets(vm).enabled.insert(n);
    }
    let dom = &page(vm).dom;
    if !dom.node(n).connected || !(is_link || dom.is_style(n)) {
        return Ok(());
    }
    if is_link && is_sheet_link(vm, n).is_none() && &**name != "title" {
        // It may have been one until now.
        abandon(vm, n);
        drop_sheet(vm, n);
        crate::preload::link(vm, n);
        return Ok(());
    }
    if matches!(&**name, "crossorigin" | "imagesrcset" | "imagesizes") {
        return Ok(());
    }
    if &**name == "media" {
        let list = attr(vm, n, "media").unwrap_or_default();
        if let Some(s) = of(vm, n) {
            *s.media.borrow_mut() = media::parse(&list);
            s.stamp.set(s.stamp.get() + 1);
            changed(vm);
        }
        return Ok(());
    }
    if is_link {
        if &**name == "title" {
            if let Some(s) = of(vm, n) {
                *s.title.borrow_mut() = attr(vm, n, "title").unwrap_or_default();
                changed(vm);
            }
            return Ok(());
        }
        return link(vm, n);
    }
    if &**name == "type" {
        return style(vm, n);
    }
    Ok(())
}

/// The encoding a sheet names for itself in its first bytes.
fn own_charset(body: &[u8]) -> Option<String> {
    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some("utf-8".into());
    }
    let rest = body.strip_prefix(b"@charset \"")?;
    let end = rest.iter().take(100).position(|b| *b == b'"')?;
    let label = &rest[..end];
    if rest.get(end + 1) != Some(&b';') {
        return None;
    }
    let e = encoding_rs::Encoding::for_label(label)?;
    // It was just read as bytes, so it cannot be one with wide units.
    Some(match e.name() {
        n if n.starts_with("UTF-16") => "utf-8".into(),
        n => n.into(),
    })
}

/// The requests whose answers are sheets, or what sheets bring in.
pub fn asked(vm: &mut Vm) -> HashSet<u64> {
    sheets(vm).loading.keys().copied().collect()
}
/// Takes what came from the network, if it was asked for here.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> Res<bool> {
    let loading = &mut sheets(vm).loading;
    let Some(l) = loading.get_mut(&id) else {
        return Ok(false);
    };
    let failed = match what {
        Arrival::Sent(_) | Arrival::Picture(..) => return Ok(true),
        Arrival::Head(h) => {
            l.head = h.clone();
            return Ok(true);
        }
        Arrival::Data(d) => {
            l.body.extend_from_slice(d);
            return Ok(true);
        }
        Arrival::Done => false,
        Arrival::Failed(_) => true,
    };
    if let Some(l) = loading.remove(&id) {
        finish(vm, l, failed)?;
    }
    Ok(true)
}
/// The file is there as a whole, or will not come.
fn finish(vm: &mut Vm, mut l: Load, mut failed: bool) -> Res<()> {
    if l.group.dead.get() {
        return Ok(());
    }
    if l.head.url.is_empty() {
        l.head.url = l.url.clone();
    }
    let n = l.group.owner;
    // What did not come is a sheet all the same, with nothing in it. What the
    // page itself does not want is none.
    let is_missing = !l.refused && (failed || !(200..300).contains(&l.head.status));
    let is_unanswered = failed;
    if !failed && crate::csp::went_on(&l.url, &l.head.url) {
        let what = crate::csp::What::Sheet;
        failed = !crate::csp::may_go_on(vm, Some(n), what, (&l.head.url, &l.url));
    }
    match read(vm, n, &l).filter(|_| !failed) {
        None => {
            // A sheet that one of its imports is missing from has failed too,
            // though all that is there of it counts.
            l.group.failed.set(true);
            if matches!(l.whose, Whose::Link) && is_missing {
                let sheet = blank(vm, n, &l, is_unanswered);
                let alternate = is_sheet_link(vm, n).unwrap_or(false);
                adopt(vm, n, Rc::new(sheet), alternate);
            } else if matches!(l.whose, Whose::Link) {
                if let Some(s) = sheets(vm).of.remove(&n) {
                    s.owner.set(None);
                    sheets(vm).order.of = None;
                    changed(vm);
                }
            }
        }
        Some(sheet) => {
            let sheet = Rc::new(sheet);
            match &l.whose {
                Whose::Link => {
                    let alternate = is_sheet_link(vm, n).unwrap_or(false);
                    adopt(vm, n, sheet.clone(), alternate);
                }
                Whose::Import(r) => {
                    if let What::Import { sheet: at, .. } = &r.what {
                        *at.borrow_mut() = Some(sheet.clone());
                    }
                    if let Some(home) = r.home() {
                        home.renewed();
                    }
                    changed(vm);
                }
            }
            fetch_imports(vm, &sheet, &l.group);
        }
    }
    end_of_one(vm, &l.group)
}
/// The sheet of a link whose file could not be had. Whether that is there is
/// nobody's business if another site was asked or none answered.
fn blank(vm: &mut Vm, n: NodeId, l: &Load, is_unanswered: bool) -> Sheet {
    let own = crate::handler::page_origin(vm);
    let mut sheet = Sheet::new("", &l.head.url);
    sheet.href = Some(l.url.clone());
    sheet.closed = is_unanswered || l.head.is_foreign_to(&own) || has_been_away(l, &own);
    let dom = &page(vm).dom;
    sheet.is_old = crate::document::is_old(dom, dom.node(n).doc);
    sheet.title = RefCell::new(attr(vm, n, "title").unwrap_or_default());
    let list = attr(vm, n, "media").unwrap_or_default();
    *sheet.media.borrow_mut() = media::parse(&list);
    sheet
}
/// Whether another site was asked first and sent it back here.
fn has_been_away(l: &Load, own: &str) -> bool {
    l.url != l.head.url && !l.url.starts_with("data:") && crate::url::origin(&l.url) != own
}
/// Whether somebody asks for the file of a sheet over leave from its site, and
/// the digest that it is to have.
fn asked_how(vm: &mut Vm, n: NodeId, whose: &Whose) -> Option<(bool, String)> {
    match whose {
        Whose::Link => Some((
            attr(vm, n, "crossorigin").is_some(),
            attr(vm, n, "integrity").unwrap_or_default(),
        )),
        Whose::Import(r) => match &r.what {
            What::Import { asking, .. } => {
                let integrity = asking.integrity.clone().unwrap_or_default();
                Some((asking.across.is_some(), integrity))
            }
            _ => None,
        },
    }
}
/// Whether it has a digest where the page wants one for every sheet.
fn is_described(vm: &mut Vm, n: NodeId, l: &Load) -> bool {
    let (is_lent, integrity) = asked_how(vm, n, &l.whose).unwrap_or_default();
    let doc = page(vm).dom.node(n).doc;
    crate::fetch::required::may_bring(vm, doc, "style", &l.url, (&integrity, is_lent))
}
/// Makes a sheet of an answer, unless it is none.
fn read(vm: &mut Vm, n: NodeId, l: &Load) -> Option<Sheet> {
    let kind = l.head.kind();
    let own = crate::handler::page_origin(vm);
    let same = !l.head.is_foreign_to(&own);
    let doc = page(vm).dom.node(n).doc;
    let quirks = crate::document::is_old(&page(vm).dom, doc);
    // What names no type at all is as good as nothing, and old pages may be
    // wrong about their own files. But a site that wants its word taken
    // strictly has to have said that this is a sheet.
    let essence = crate::fetch::mime::of_header(kind.as_deref()).map(|m| m.essence());
    let is_css = essence.as_deref() == Some("text/css");
    let lenient = quirks && same && !l.head.url.starts_with("data:");
    let strict = crate::script::says_nosniff(&l.head);
    let good = is_css || (!strict && (essence.is_none() || lenient));
    if !good || !(200..300).contains(&l.head.status) {
        return None;
    }
    let mut closed = !same || has_been_away(l, &own);
    if let Some((is_across, integrity)) = asked_how(vm, n, &l.whose) {
        closed &= !is_across;
        if crate::fetch::sha::names_any(&integrity)
            && (closed || !crate::fetch::sha::matches(&l.body, &integrity))
        {
            return None;
        }
    }
    if !crate::fetch::sha::is_as_sent(&l.head.headers, &l.body) {
        return None;
    }
    let fallback = own_charset(&l.body)
        .or_else(|| {
            // A name that nobody knows says nothing.
            let known = |c: &String| encoding_rs::Encoding::for_label(c.trim().as_bytes());
            attr(vm, n, "charset").filter(|c| known(c).is_some())
        })
        .or_else(|| page(vm).dom.document(doc).map(|d| d.charset.clone()))
        .unwrap_or_default();
    let mark = l.body.starts_with(&[0xEF, 0xBB, 0xBF]);
    let kind = if mark { None } else { kind.as_deref() };
    let text = crate::script::decode_as(&l.body, kind, &fallback);
    let mut sheet = Sheet::new(&text, &l.head.url);
    sheet.href = Some(l.url.clone());
    sheet.policy = crate::fetch::policy::of_answer(&l.head.headers);
    sheet.closed = closed;
    sheet.is_old = quirks;
    match &l.whose {
        Whose::Link => {
            sheet.title = RefCell::new(attr(vm, n, "title").unwrap_or_default());
            let list = attr(vm, n, "media").unwrap_or_default();
            *sheet.media.borrow_mut() = media::parse(&list);
        }
        Whose::Import(r) => {
            *sheet.owner_rule.borrow_mut() = Rc::downgrade(r);
            if let What::Import { media, .. } = &r.what {
                sheet.media = media.clone();
            }
        }
    }
    Some(sheet)
}

/// For `element.sheet`.
pub fn sheet_of(vm: &mut Vm, n: NodeId) -> Value {
    match of(vm, n) {
        Some(s) => super::cssom::sheet_object(vm, &s),
        None => Value::NULL,
    }
}
