//! What is between two views of a page while one passes into the other: the
//! pseudo-elements that hold a picture of what had a `view-transition-name`
//! before and after, where these were and how large, and how they move.
//!
//! None of this is ever painted, as the page is shown as it is in the end. But
//! scripts ask these for their styles, move them and wait for their movements,
//! and style sheets speak of them.
//!
//! They are parts of the outermost element and get their rules with it. Rules
//! for `::view-transition-group(*)` are about each of them, so every hit of
//! such a rule is given to all that it is for. Pages that never pass from one
//! view into another do not come here.

use super::cascade::{self, Key, Styles};
use super::decl::{block_of, Holds};
use super::matching::{Hit, Source};
use super::objects::SharedBlock;
use super::rules::{Body, Rule};
use super::value::tokens;
use super::{index, moving, props};
use crate::page::{page, Page, Part};
use kobo_dom::select::{PseudoElement, ALONE};
use kobo_dom::token::Token;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// So many parts of a page can pass by themselves. The others go with what is
/// around them.
const MANY: usize = 300;

/// Where something is and how it is worn, as far as its picture goes by that.
#[derive(Clone, PartialEq)]
pub struct Snap {
    size: [f64; 2],
    way: [f64; 6],
    worn: [Rc<str>; WORN.len()],
}
const WORN: [&str; 6] = [
    "writing-mode",
    "direction",
    "text-orientation",
    "mix-blend-mode",
    "backdrop-filter",
    "color-scheme",
];
/// Something with a `view-transition-name`.
pub struct Found {
    /// The name and the classes as a selector would have them.
    name: String,
    classes: Vec<String>,
    of: NodeId,
    snap: Snap,
}
/// One name, with what had it before and what has it now.
struct Pair {
    name: String,
    classes: Vec<String>,
    old: Option<Snap>,
    new: Option<(NodeId, Snap)>,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Whole,
    Group,
    Pair,
    Old,
    New,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Whole => "view-transition",
            Kind::Group => "view-transition-group",
            Kind::Pair => "view-transition-image-pair",
            Kind::Old => "view-transition-old",
            Kind::New => "view-transition-new",
        }
    }
}
/// One of the pseudo-elements.
struct Piece {
    /// Its number among all pseudo-elements that anybody has spoken of.
    which: u16,
    kind: Kind,
    /// Which pair it belongs to, and which piece is around it.
    of: usize,
    around: u16,
    /// What it is like where no sheet says otherwise.
    usual: SharedBlock,
}
struct Tree {
    /// The outermost element of the page, whose parts all of these are.
    root: NodeId,
    all: Vec<Pair>,
    /// The new view is there and the pictures move. Before that nothing does.
    moves: bool,
    pieces: Vec<Piece>,
    frames: HashMap<String, Rc<Rule>>,
}
#[derive(Default)]
struct Trees(Vec<Tree>);
impl Part for Trees {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|t| !gone(t.root));
        for pair in self.0.iter_mut().flat_map(|t| &mut t.all) {
            // The picture of what is gone stays where it was last.
            if let Some((_, snap)) = pair.new.take_if(|new| gone(new.0)) {
                pair.old.get_or_insert(snap);
            }
        }
    }
}
fn tree(p: &Page, root: NodeId) -> Option<&Tree> {
    let all = &p.part_ref::<Trees>()?.0;
    all.iter().find(|t| t.root == root)
}

// ---- What styles ask ----

/// The number of the piece around one, or 0 for the element itself.
pub(super) fn around(p: &Page, k: Key) -> u16 {
    let piece = tree(p, k.0).and_then(|t| t.pieces.iter().find(|x| x.which == k.1));
    piece.map_or(0, |x| x.around)
}
/// Whether a pseudo-element is there because one view passes into another.
pub(super) fn is_piece(p: &Page, k: Key) -> bool {
    k.1 != 0 && tree(p, k.0).is_some_and(|t| t.pieces.iter().any(|x| x.which == k.1))
}
/// Whether it may move: only once the new view is there, and not while anything
/// around it is not shown.
pub(super) fn is_on(vm: &mut Vm, k: Key) -> bool {
    if !tree(page(vm), k.0).is_some_and(|t| t.moves) || !is_piece(page(vm), k) {
        return false;
    }
    let mut at = around(page(vm), k);
    while at != 0 {
        if &*cascade::named(vm, (k.0, at), "display") == "none" {
            return false;
        }
        at = around(page(vm), (k.0, at));
    }
    true
}
/// The keyframes that the pieces have where no sheet says otherwise.
pub(super) fn frames(p: &Page, root: NodeId, name: &str) -> Option<Rc<Rule>> {
    tree(p, root)?.frames.get(name).cloned()
}
/// Gives the pieces of an element their usual look and the hits of all rules
/// that are about them by a pattern.
pub(super) fn spread(
    vm: &mut Vm,
    n: NodeId,
    all: &mut Vec<(u16, Hit)>,
    late: &mut Vec<(u16, Hit)>,
) {
    let p = &*page(vm);
    let Some(t) = tree(p, n) else { return };
    let Some(s) = p.part_ref::<Styles>() else {
        return;
    };
    let give = |hits: &mut Vec<(u16, Hit)>| {
        let mut more = Vec::new();
        for (which, hit) in hits.iter().filter(|h| h.0 != 0) {
            let pattern = s.pseudos.get(usize::from(*which) - 1);
            let Some(pattern) = pattern.filter(|p| p.is_of_views() && p.arg.is_some()) else {
                continue;
            };
            let fits = |x: &&Piece| x.which != *which && t.fits(pattern, x);
            let to = t.pieces.iter().filter(fits);
            more.extend(to.map(|x| (x.which, hit.clone())));
        }
        hits.append(&mut more);
    };
    give(all);
    give(late);
    all.extend(t.pieces.iter().map(|x| {
        let hit = Hit {
            source: Source::Inline(x.usual.clone()),
            author: false,
            depth: 0,
            inline: false,
            moved: false,
            steps: 0,
        };
        (x.which, hit)
    }));
}
impl Tree {
    fn fits(&self, p: &PseudoElement, x: &Piece) -> bool {
        let (Some(arg), Some(pair)) = (&p.arg, self.all.get(x.of)) else {
            return false;
        };
        if *p.name != *x.kind.name() {
            return false;
        }
        let (arg, alone) = match arg.strip_suffix(ALONE) {
            Some(arg) => (arg, true),
            None => (&**arg, false),
        };
        let mut words = words(arg).into_iter();
        let name = words.next().unwrap_or("");
        let is_alone = || match x.kind {
            Kind::Whole => false,
            Kind::Group => self.all.len() == 1,
            Kind::Pair => true,
            Kind::Old => pair.new.is_none(),
            Kind::New => pair.old.is_none(),
        };
        (matches!(name, "" | "*") || name == pair.name)
            && words.all(|c| pair.classes.iter().any(|own| own == c))
            && (!alone || is_alone())
    }
}
/// The name and the classes that a pattern is written with. A dot that belongs
/// to a name has a stroke before it.
fn words(arg: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut is_kept) = (0, false);
    for (i, c) in arg.char_indices() {
        if is_kept {
            is_kept = false;
        } else if c == '\\' {
            is_kept = true;
        } else if c == '.' {
            out.push(&arg[from..i]);
            from = i + 1;
        }
    }
    out.push(&arg[from..]);
    out
}

/// The words in the `types` of a `@view-transition` rule, as scripts know them.
pub(super) fn types_of(b: &Body) -> Vec<String> {
    let text = b.get().value("types");
    let words = tokens(&text).into_iter().filter_map(|t| match t.t {
        Token::Ident(w) if w != "none" => Some(w.into_owned()),
        _ => None,
    });
    words.collect()
}

// ---- Looking at a view ----

/// All that passes by itself in a document as it is now, or `None` where two
/// have the same name.
pub fn look(vm: &mut Vm, doc: NodeId) -> Option<Vec<Found>> {
    crate::layout::refresh_for_script(vm);
    let id = props::id("view-transition-name");
    let dom = &page(vm).dom;
    let Some(root) = dom.document_element(doc) else {
        return Some(Vec::new());
    };
    let is_element = |n: &NodeId| dom.is_element(*n);
    let mut all: Vec<NodeId> = dom.descendants(doc).filter(is_element).collect();
    // Hardly any element has a name, and that is quickly said of its rules.
    all.retain(|n| *n == root || cascade::names(vm, (*n, 0)).has(id));
    let mut out: Vec<Found> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for n in all {
        if out.len() == MANY {
            break;
        }
        let k = (n, 0);
        let name = match cascade::names(vm, k).has(id) {
            true => cascade::value(vm, k, id),
            false => "root".into(),
        };
        let name = match &*name {
            "none" => continue,
            "auto" | "match-element" => own_name(page(vm), n, &name),
            name => name.to_string(),
        };
        let Some(snap) = snap_of(vm, n, n == root) else {
            continue;
        };
        if !names.insert(name.clone()) {
            return None;
        }
        let classes = cascade::named(vm, k, "view-transition-class");
        let classes = classes.split_ascii_whitespace().filter(|c| *c != "none");
        out.push(Found {
            name,
            classes: classes.map(String::from).collect(),
            of: n,
            snap,
        });
    }
    Some(out)
}
/// The name of an element that is to have one of its own: its `id`, or one that
/// nothing else can have.
fn own_name(p: &Page, n: NodeId, kind: &str) -> String {
    let id = p.dom.attr(n, &kobo_dom::local_name!("id"));
    match id.filter(|id| kind == "auto" && !id.is_empty()) {
        Some(id) => kobo_dom::token::ident(&id.to_str()),
        None => format!("-ua-auto-{}", n.raw()),
    }
}
/// Where an element is seen, or `None` where it is not shown at all.
fn snap_of(vm: &mut Vm, n: NodeId, is_root: bool) -> Option<Snap> {
    if !cascade::is_shown(vm, n) {
        return None;
    }
    const HERE: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let (mut way, size) = if is_root {
        let doc = page(vm).dom.node(n).doc;
        (HERE, view_size(page(vm), doc))
    } else if crate::layout::own(page(vm)).is_some() {
        crate::geometry::ask(vm, |b, p| b.border_seen(p, n)).flatten()?
    } else {
        let r = crate::geometry::box_of(vm, n)?;
        ([1.0, 0.0, 0.0, 1.0, r.x, r.y], [r.width, r.height])
    };
    // It turns about its middle, and not about the corner the way begins at.
    let [x, y] = size.map(|s| s / 2.0);
    way[4] += way[0] * x + way[2] * y - x;
    way[5] += way[1] * x + way[3] * y - y;
    if way.iter().chain(&size).any(|v| !v.is_finite()) {
        return None;
    }
    let worn = WORN.map(|name| cascade::named(vm, (n, 0), name));
    Some(Snap { size, way, worn })
}
/// How large what is seen of a document is.
pub fn view_size(p: &Page, doc: NodeId) -> [f64; 2] {
    crate::boxes::view_of(p, doc).unwrap_or_else(|| {
        let r = crate::layout::viewport(p);
        [r.width, r.height]
    })
}

// ---- Building it up ----

/// The page is seen as it was for the last time.
pub fn leave(vm: &mut Vm, root: NodeId, old: Vec<Found>) {
    let pair = |f: Found| Pair {
        name: f.name,
        classes: f.classes,
        old: Some(f.snap),
        new: None,
    };
    let tree = Tree {
        root,
        all: old.into_iter().map(pair).collect(),
        moves: false,
        pieces: Vec::new(),
        frames: HashMap::new(),
    };
    let trees = &mut page(vm).part::<Trees>().0;
    trees.retain(|t| t.root != root);
    trees.push(tree);
    build(vm, root);
}
/// The new view is there, and the pictures begin to move.
pub fn arrive(vm: &mut Vm, root: NodeId, new: Vec<Found>) {
    let trees = &mut page(vm).part::<Trees>().0;
    let Some(t) = trees.iter_mut().find(|t| t.root == root) else {
        return;
    };
    for f in new {
        let there = Some((f.of, f.snap));
        match t.all.iter().position(|p| p.name == f.name) {
            Some(i) => (t.all[i].new, t.all[i].classes) = (there, f.classes),
            None => t.all.push(Pair {
                name: f.name,
                classes: f.classes,
                old: None,
                new: there,
            }),
        }
    }
    t.moves = true;
    build(vm, root);
    super::motion::listened(vm, "animation");
    super::motion::follow_all(vm);
}
/// What has arrived may still change its place and size, and its picture goes
/// with it.
pub fn follow(vm: &mut Vm, root: NodeId) {
    let Some(t) = tree(page(vm), root) else {
        return;
    };
    let new = t.all.iter().map(|p| p.new.as_ref().map(|n| n.0));
    let new: Vec<Option<NodeId>> = new.collect();
    let mut is_other = false;
    for (i, n) in new.into_iter().enumerate() {
        let Some(n) = n.filter(|n| page(vm).dom.node(*n).connected) else {
            continue;
        };
        let Some(snap) = snap_of(vm, n, n == root) else {
            continue;
        };
        let trees = &mut page(vm).part::<Trees>().0;
        let t = trees.iter_mut().find(|t| t.root == root);
        let pair = t.and_then(|t| t.all.get_mut(i));
        if let Some((_, old)) = pair.and_then(|p| p.new.as_mut()) {
            is_other |= *old != snap;
            *old = snap;
        }
    }
    if is_other {
        build(vm, root);
    }
}
/// All of it is over.
pub fn clear(vm: &mut Vm, root: NodeId) {
    let trees = &mut page(vm).part::<Trees>().0;
    let many = trees.len();
    trees.retain(|t| t.root != root);
    if trees.len() != many {
        looks_otherwise(vm, root);
    }
}
fn looks_otherwise(vm: &mut Vm, root: NodeId) {
    super::motion::forget_ends(vm);
    crate::boxes::restyled(page(vm), &[root]);
}
/// Makes the pseudo-elements and what they are like by themselves.
fn build(vm: &mut Vm, root: NodeId) {
    let Some(t) = tree(page(vm), root) else {
        return;
    };
    let mut said = String::from(FADES);
    let mut plan: Vec<(Kind, usize, String)> = vec![(Kind::Whole, 0, WHOLE.into())];
    for (i, p) in t.all.iter().enumerate() {
        let has = [p.old.is_some(), p.new.is_some()];
        let is_both = t.moves && has == [true, true];
        let mut group = String::from(GROUP);
        // Until the new view is there nobody knows where any of it goes.
        let now = p.new.as_ref().map(|n| &n.1).or(p.old.as_ref());
        if let Some(now) = now.filter(|_| t.moves) {
            group += &place(now);
            for (name, v) in WORN.iter().zip(&now.worn) {
                group += &format!("{name}:{v};");
            }
        }
        if let Some(old) = p.old.as_ref().filter(|_| is_both) {
            let name = format!("-ua-view-transition-group-anim-{}", p.name);
            group += &format!("animation-name:{name};");
            let filter = &old.worn[4];
            let from = format!("{}backdrop-filter:{filter}", place(old));
            said += &format!("@keyframes {name}{{from{{{from}}}}}");
        }
        plan.push((Kind::Group, i, group));
        let apart = if is_both { "isolation:isolate" } else { "" };
        plan.push((Kind::Pair, i, format!("{PAIR}{TOLD}{apart}")));
        let blend = match is_both {
            true => ", -ua-mix-blend-mode-plus-lighter",
            false => "",
        };
        for (kind, is_there, fade) in [(Kind::Old, has[0], "out"), (Kind::New, has[1], "in")] {
            let moves = match t.moves {
                true => format!("animation-name:-ua-view-transition-fade-{fade}{blend}"),
                false => String::new(),
            };
            if is_there {
                plan.push((kind, i, format!("{PICTURE}{TOLD}{moves}")));
            }
        }
    }
    let names: Vec<Rc<str>> = t.all.iter().map(|p| p.name.as_str().into()).collect();
    let mut pieces: Vec<Piece> = Vec::new();
    for (kind, of, text) in plan {
        let name = PseudoElement {
            name: kind.name().into(),
            arg: names.get(of).filter(|_| kind != Kind::Whole).cloned(),
        };
        let which = cascade::pseudo(vm, &Rc::new(name));
        let outer = match kind {
            Kind::Whole => None,
            Kind::Group => Some(Kind::Whole),
            Kind::Pair => Some(Kind::Group),
            Kind::Old | Kind::New => Some(Kind::Pair),
        };
        let is_around = |x: &&Piece| Some(x.kind) == outer;
        let around = pieces.iter().rfind(is_around).map_or(0, |x| x.which);
        let usual = Rc::new(RefCell::new(block_of(&text, Holds::Properties)));
        pieces.push(Piece {
            which,
            kind,
            of,
            around,
            usual,
        });
    }
    let screen = super::watch::screen(vm);
    let own = index::fixed(&said, 0, &screen, &mut cascade::styles(vm).pseudos);
    let last = |(name, all): (&String, &index::Ranked)| Some((name.clone(), all.last()?.1.clone()));
    let frames = own.frames.iter().filter_map(last).collect();
    let trees = &mut page(vm).part::<Trees>().0;
    if let Some(t) = trees.iter_mut().find(|t| t.root == root) {
        (t.pieces, t.frames) = (pieces, frames);
    }
    looks_otherwise(vm, root);
}
fn place(s: &Snap) -> String {
    let [w, h] = s.size;
    let way = s.way.map(|v| v.to_string()).join(",");
    format!("width:{w}px;height:{h}px;transform:matrix({way});")
}
const WHOLE: &str = "position:absolute;inset:0";
const GROUP: &str = "position:absolute;top:0;left:0;animation-duration:0.25s;\
     animation-fill-mode:both;";
const PAIR: &str = "position:absolute;inset:0;";
const PICTURE: &str = "position:absolute;inset-block-start:0;inline-size:100%;block-size:auto;";
/// The pictures move as long as the group they are in.
const TOLD: &str = "animation-duration:inherit;animation-fill-mode:inherit;\
     animation-delay:inherit;animation-timing-function:inherit;\
     animation-iteration-count:inherit;animation-direction:inherit;\
     animation-play-state:inherit;";
const FADES: &str = "@keyframes -ua-view-transition-fade-out{to{opacity:0}}\
     @keyframes -ua-view-transition-fade-in{from{opacity:0}}\
     @keyframes -ua-mix-blend-mode-plus-lighter{\
     from{mix-blend-mode:plus-lighter}to{mix-blend-mode:plus-lighter}}";

// ---- What it does ----

/// How many milliseconds the pictures of a page still move at least, or `None`
/// when they are done.
pub fn lasts(vm: &mut Vm, root: NodeId) -> Option<f64> {
    let t = tree(page(vm), root)?;
    let all: Vec<u16> = t.pieces.iter().map(|x| x.which).collect();
    let own = super::motion::lasts(vm, root, &all);
    let by_scripts = crate::animation::is_moving_part(vm, root, "::view-transition");
    match by_scripts {
        // Nobody knows for how long.
        true => Some(own.unwrap_or(0.0)),
        false => own,
    }
}
/// What of a place in view is found while one view passes into another: only
/// the page as a whole, or all but what is seen as a picture.
pub enum Hides {
    All,
    These(Vec<NodeId>),
}
/// The same for a document, or `None` while nothing happens there.
pub fn hides(vm: &mut Vm, root: NodeId, at: (f64, f64)) -> Option<Hides> {
    let t = tree(page(vm), root)?;
    let (moves, whole) = (t.moves, t.pieces.first()?.which);
    if !moves {
        return Some(Hides::All);
    }
    let groups = t.pieces.iter().filter(|x| x.kind == Kind::Group);
    let groups: Vec<u16> = groups.map(|x| x.which).collect();
    let new = t.all.iter().filter_map(|p| p.new.as_ref()).map(|n| n.0);
    let hidden: Vec<NodeId> = new.filter(|n| *n != root).collect();
    if &*cascade::named(vm, (root, whole), "display") == "none" {
        return Some(Hides::These(hidden));
    }
    if touches(vm, (root, whole)) || groups.into_iter().any(|g| covers(vm, (root, g), at)) {
        return Some(Hides::All);
    }
    Some(Hides::These(hidden))
}
fn touches(vm: &mut Vm, k: Key) -> bool {
    &*cascade::named(vm, k, "pointer-events") != "none"
        && &*cascade::named(vm, k, "visibility") == "visible"
}
/// Whether the picture of something is over a place, where it is now.
fn covers(vm: &mut Vm, k: Key, (x, y): (f64, f64)) -> bool {
    if !touches(vm, k) || &*cascade::named(vm, k, "display") == "none" {
        return false;
    }
    let mut now = |name: &str| {
        let p = super::decl::Name::Long(props::id(name));
        let v = moving::read(vm, k, &p);
        v.unwrap_or_else(|| cascade::named(vm, k, name))
    };
    let mut long = |name: &str| now(name).strip_suffix("px").and_then(|v| v.parse().ok());
    let (Some(w), Some(h)): (Option<f64>, Option<f64>) = (long("width"), long("height")) else {
        return false;
    };
    let way = now("transform");
    let way = way
        .strip_prefix("matrix(")
        .and_then(|w| w.strip_suffix(')'));
    let way = way.map(|w| w.split(',').filter_map(|n| n.trim().parse::<f64>().ok()));
    let way: Vec<f64> = way.into_iter().flatten().collect();
    let [a, b, c, d, e, f] = way[..] else {
        return (0.0..w).contains(&x) && (0.0..h).contains(&y);
    };
    let whole = a * d - b * c;
    if whole == 0.0 {
        return false;
    }
    let (x, y) = (x - e - w / 2.0, y - f - h / 2.0);
    let (x, y) = ((d * x - c * y) / whole, (a * y - b * x) / whole);
    x.abs() <= w / 2.0 && y.abs() <= h / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_is_a_name_and_classes_with_dots_between_them() {
        assert_eq!(words("a.b.c"), ["a", "b", "c"]);
        assert_eq!(words(".b"), ["", "b"]);
        assert_eq!(words(r"a\.b.c"), [r"a\.b", "c"]);
        assert_eq!(words("*"), ["*"]);
    }
}
