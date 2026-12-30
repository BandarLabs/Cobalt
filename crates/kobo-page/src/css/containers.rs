//! Boxes that the styles of what is in them ask about: `@container`, and the
//! lengths that are shares of a container.
//!
//! How large a box is, only the layout knows, and the layout needs the styles.
//! So a container that is new is taken to be as large as the one around it.
//! Once all is laid out, what was asked of it is asked again, and only where
//! an answer has become another is what is in it looked at once more.

use super::areas::{self, Ways};
use super::cascade::{self, Key};
use super::media::{self, Cond, Extent};
use super::rules::{Rule, What};
use super::value;
use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// What the styles of a box say about its being a container.
#[derive(Clone, PartialEq, Debug)]
pub struct Kind {
    pub names: Rc<str>,
    /// Whether its width and its height can be asked for.
    pub sized: [bool; 2],
    /// It would have these if it had a box that can.
    pub lacks: [bool; 2],
    /// Whether it can be asked how it is scrolled.
    pub scrolls: bool,
    /// Whether it can be asked which place it has got beside another box.
    pub placed: bool,
    pub vertical: bool,
    /// Whether lines go to the left, and whether they follow one another to
    /// the left or up.
    pub from_far: [bool; 2],
}
/// How a container stands to what is scrolled, side by side from the top on
/// and to the right.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Scrolling {
    /// The edges that it is held at while the rest goes by.
    pub stuck: [bool; 4],
    /// The sides to which there is more to see.
    pub more: [bool; 4],
    /// The way it was scrolled last.
    pub went: [bool; 4],
    /// Whether what is around it has stopped at it, across and down.
    pub snapped: [bool; 2],
    /// Which place it has got beside another box.
    pub taken: Taken,
}
/// A place out of a list, as that calls it. The first has no name.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Taken {
    pub name: Rc<str>,
    pub around: Ways,
    pub own: Ways,
}
impl Taken {
    fn is(&self, question: Option<&str>) -> bool {
        match question {
            None => !self.name.is_empty(),
            Some("none") => self.name.is_empty(),
            Some(q) if *q == *self.name => true,
            Some(q) => areas::parts(&self.name, self.around, self.own)
                .is_some_and(|p| areas::meets(q, p, self.around, self.own)),
        }
    }
}
/// What an answer came from, besides the styles.
type Grounds = ([f64; 2], [f64; 4], [f64; 4]);
struct Container {
    kind: Rc<Kind>,
    size: [f64; 2],
    scrolling: Scrolling,
    /// By the rule and the number of the condition in it.
    asked: HashMap<(usize, usize), (Rc<Rule>, bool, Grounds)>,
}
#[derive(Default)]
pub struct Containers {
    all: QuickMap<NodeId, Container>,
    /// There are rules that ask.
    pub asks: bool,
    /// Some of them for the attributes of an element.
    pub of_attributes: bool,
}
impl Part for Containers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|n, _| !gone(*n));
    }
}
fn of(p: &Page) -> Option<&Containers> {
    p.part_ref::<Containers>()
}
/// Whether what styles come to hangs on the layout.
pub fn matter(p: &Page) -> bool {
    of(p).is_some_and(|c| c.asks || !c.all.is_empty())
}
/// Whether what is in an element may look otherwise by its attributes, because
/// rules ask for these.
pub fn ask_attributes(p: &Page) -> bool {
    of(p).is_some_and(|c| c.of_attributes)
}
/// What the lengths in an element are shares of, by what those of the element
/// around it are.
pub fn around(p: &Page, up: NodeId, outer: [f64; 2]) -> [f64; 2] {
    let Some(c) = of(p).and_then(|c| c.all.get(&up)) else {
        return outer;
    };
    std::array::from_fn(|i| if c.kind.sized[i] { c.size[i] } else { outer[i] })
}

/// Whether all of these rules are for an element, or for a box made `within`
/// it, for which the element itself may be the container.
pub fn hold(vm: &mut Vm, rules: &[Rc<Rule>], n: NodeId, within: bool) -> bool {
    rules.iter().all(|r| {
        let What::Container { asks, .. } = &r.what else {
            return false;
        };
        (0..asks.len()).any(|i| one(vm, r, i, n, within))
    })
}
fn condition(r: &Rule, i: usize) -> Option<(&str, Option<&Cond>)> {
    match &r.what {
        What::Container { asks, .. } => asks.get(i).map(|a| (&*a.0, a.1.as_ref())),
        _ => None,
    }
}
fn one(vm: &mut Vm, r: &Rc<Rule>, i: usize, n: NodeId, within: bool) -> bool {
    let Some((name, cond)) = condition(r, i) else {
        return false;
    };
    let mut at = match within {
        true => Some((n, 0)),
        false => cascade::above(vm, (n, 0)),
    };
    // Any element can be asked for its styles, but one that is to have a name
    // or a size has to be a container.
    if cond.is_some_and(Cond::is_strange) {
        return false;
    }
    let scrolls = cond.is_some_and(Cond::asks_scrolling);
    let placed = cond.is_some_and(Cond::asks_place);
    let anyone =
        name.is_empty() && !scrolls && !placed && cond.is_some_and(|c| c.axes(false) == [false; 2]);
    while let Some(k) = at {
        let c = of(page(vm)).and_then(|c| c.all.get(&k.0));
        let kind = match c {
            Some(c) => Some(c.kind.clone()),
            None if anyone => None,
            None => boxless(vm, k),
        };
        let fits = |c: &Kind| {
            let needs = cond.map_or([false; 2], |c2| c2.axes(c.vertical));
            (name.is_empty() || c.names.split(' ').any(|x| x == name))
                && (0..2).all(|a| c.sized[a] || c.lacks[a] || !needs[a])
                && (c.scrolls || !scrolls)
                && (c.placed || !placed)
        };
        // It is the one to ask even if it has no size to tell.
        if anyone || kind.as_deref().is_some_and(fits) {
            break;
        }
        at = cascade::above(vm, k);
    }
    match (at, cond) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(k), Some(c)) => answer(vm, r, i, c, k),
    }
}
/// What an element that has no box at all is by its styles.
fn boxless(vm: &mut Vm, k: Key) -> Option<Rc<Kind>> {
    let names = cascade::names(vm, k);
    let is_one = |n: &str| names.has(super::props::id(n));
    if !is_one("container-type") && !is_one("container-name") {
        return None;
    }
    let mode = cascade::base(vm, k).mode;
    let names = cascade::named(vm, k, "container-name");
    let kind = cascade::named(vm, k, "container-type");
    Kind::of(&names, &kind, &mode, false).map(Rc::new)
}
impl Kind {
    /// What the styles say of an element, `None` if it is no container.
    pub fn of(names: &str, kind: &str, m: &cascade::Mode, has_box: bool) -> Option<Kind> {
        let has = |w: &str| kind.split(' ').any(|x| x == w);
        let (all, along, scrolls) = (has("size"), has("inline-size"), has("scroll-state"));
        let placed = has("anchored");
        if names == "none" && !all && !along && !scrolls && !placed {
            return None;
        }
        let axes = [all || along && !m.vertical, all || along && m.vertical];
        let (sized, lacks) = match has_box {
            true => (axes, [false; 2]),
            false => ([false; 2], axes),
        };
        Some(Kind {
            names: if names == "none" { "" } else { names }.into(),
            sized,
            lacks,
            scrolls: scrolls && has_box,
            placed: placed && has_box,
            vertical: m.vertical,
            from_far: [m.right_to_left != m.upward, m.block_from_far],
        })
    }
}
/// What a container says to a condition, which is written down.
fn answer(vm: &mut Vm, r: &Rc<Rule>, i: usize, cond: &Cond, k: Key) -> bool {
    // It may ask for the place of the container among its siblings.
    let is_counted = |t: &str| t.contains("sibling-");
    let counted = match &r.what {
        What::Container { conditions, .. } => {
            conditions.get(i).map(|c| &c.1).filter(|t| is_counted(t))
        }
        _ => None,
    };
    let counted = counted.map(|t| cascade::with_places(vm, k, t.clone()));
    let counted = counted.and_then(|t| media::of_container(&t, &value::tokens(&t)));
    let cond = counted.as_ref().unwrap_or(cond);
    let base = cascade::base(vm, k);
    let mut env = base.env;
    // Conditions refer to the container's CSS pixels. Layout and its own
    // font metrics are in scaled pixels, even if a descendant zooms again.
    env.em /= base.zoom;
    env.lh /= base.zoom;
    let key = (Rc::as_ptr(r) as usize, i);
    let known = of(page(vm)).and_then(|c| c.all.get(&k.0));
    let (size, vertical) = known.map_or(([0.0; 2], false), |c| (c.size, c.kind.vertical));
    let size = size.map(|n| n / base.zoom);
    let sized = known.map_or([false; 2], |c| c.kind.sized);
    let l = env.letters;
    let letters = l.ex + l.ch + l.cap;
    let [w, h] = env.around;
    let of_font = [env.em, env.rem, env.lh, letters];
    let grounds = (size, of_font, [w, h, env.width, env.height]);
    let of_styles = cond.asks_styles();
    if let Some((_, was, by)) = known.and_then(|c| c.asked.get(&key)) {
        if *by == grounds && !of_styles && !cond.asks_scrolling() && !cond.asks_place() {
            return *was;
        }
    }
    let state = known.map(|c| (c.kind.clone(), c.scrolling.clone()));
    let mut leaves = Vec::new();
    cond.leaves(&mut leaves);
    if of_styles && cond.text().contains("attr(") {
        page(vm).part::<Containers>().of_attributes = true;
    }
    let mut said: Vec<(*const Cond, bool)> = Vec::new();
    for c in leaves {
        let yes = match c {
            Cond::Style(..) | Cond::Range(..) => cascade::says(vm, k, c, &env),
            Cond::Scroll(what, side) => match &state {
                Some((kind, now)) => now.says(kind, what, *side),
                None => false,
            },
            Cond::Place(which) => {
                let which = which.as_deref();
                state.as_ref().is_some_and(|(_, now)| now.taken.is(which))
            }
            _ => continue,
        };
        said.push((std::ptr::from_ref(c), yes));
    }
    let others = |c: &Cond| {
        let at = std::ptr::from_ref(c);
        said.iter().find(|s| s.0 == at).map(|s| s.1)
    };
    let extent = Extent {
        size,
        sized,
        vertical,
        env,
    };
    let out = cond.holds_in(&extent, &others);
    if let Some(c) = page(vm).part::<Containers>().all.get_mut(&k.0) {
        c.asked.insert(key, (r.clone(), out, grounds));
    }
    out
}

impl Scrolling {
    /// What it says to `scroll-state()`.
    fn says(&self, kind: &Kind, what: &str, side: Option<&str>) -> bool {
        if what == "snapped" {
            let [x, y] = self.snapped;
            let [along, across] = if kind.vertical { [y, x] } else { [x, y] };
            return match side {
                None => x || y,
                Some("none") => !(x || y),
                Some("both") => x && y,
                Some("x") => x,
                Some("y") => y,
                Some("inline") => along,
                _ => across,
            };
        }
        let sides = match what {
            "stuck" => self.stuck,
            "scrollable" => self.more,
            _ => self.went,
        };
        let any = sides.contains(&true);
        let [x, y] = [sides[1] || sides[3], sides[0] || sides[2]];
        // The sides by their logical names, as places in the list above.
        let line = |far: bool| if kind.vertical { [0, 2] } else { [3, 1] }[usize::from(far)];
        let block = |far: bool| if kind.vertical { [3, 1] } else { [0, 2] }[usize::from(far)];
        let [line_from_far, block_from_far] = kind.from_far;
        match side {
            None => any,
            Some("none") => !any,
            Some("top") => sides[0],
            Some("right") => sides[1],
            Some("bottom") => sides[2],
            Some("left") => sides[3],
            Some("x") => x,
            Some("y") => y,
            Some("inline") => [x, y][usize::from(kind.vertical)],
            Some("block") => [y, x][usize::from(kind.vertical)],
            Some("inline-start") => sides[line(line_from_far)],
            Some("inline-end") => sides[line(!line_from_far)],
            Some("block-start") => sides[block(block_from_far)],
            _ => sides[block(!block_from_far)],
        }
    }
}

/// Hears of an element whose own styles are known, before anybody asks for
/// those of what is in it. Tells whether these are to be looked at anew.
pub fn meet(vm: &mut Vm, n: NodeId, kind: Option<&Rc<Kind>>) -> bool {
    let had = of(page(vm)).and_then(|c| c.all.get(&n)).map(|c| &c.kind);
    if had == kind {
        return false;
    }
    let Some(kind) = kind else {
        page(vm).part::<Containers>().all.remove(&n);
        super::matching::became(vm, n);
        return true;
    };
    let old = of(page(vm)).and_then(|c| c.all.get(&n)).map(|c| c.size);
    let size = old.unwrap_or_else(|| cascade::base(vm, (n, 0)).env.around);
    let new = Container {
        kind: kind.clone(),
        size,
        scrolling: Scrolling::default(),
        asked: HashMap::new(),
    };
    page(vm).part::<Containers>().all.insert(n, new);
    super::matching::became(vm, n);
    true
}
pub fn is_any(p: &Page) -> bool {
    of(p).is_some_and(|c| !c.all.is_empty())
}
/// All whose sizes count.
pub fn sized(p: &Page) -> Vec<(NodeId, bool)> {
    let all = of(p).into_iter().flat_map(|c| &c.all);
    all.map(|c| (*c.0, c.1.kind.scrolls)).collect()
}
/// How large a container is, and how it stands to what is scrolled.
pub type Measure = ([f64; 2], Scrolling);
/// Hears how large containers have become, `None` for those without a box.
/// Tells in which of them styles are different now.
pub fn measured(vm: &mut Vm, now: Vec<(NodeId, Option<Measure>)>) -> Vec<NodeId> {
    let shares = super::value::has_shares_of_containers();
    let mut out = Vec::new();
    for (n, size) in now {
        let all = &mut page(vm).part::<Containers>().all;
        let Some((size, scrolling)) = size else {
            all.remove(&n);
            continue;
        };
        let Some(c) = all.get_mut(&n) else { continue };
        let moved = (0..2).any(|i| c.kind.sized[i] && (c.size[i] - size[i]).abs() > 0.01);
        if !moved && c.scrolling == scrolling {
            continue;
        }
        (c.size, c.scrolling) = (size, scrolling);
        let asked: Vec<_> = c
            .asked
            .iter()
            .map(|(k, a)| (k.1, a.0.clone(), a.1))
            .collect();
        let differs = |vm: &mut Vm| {
            asked.iter().any(|(i, r, was)| {
                let cond = condition(r, *i).and_then(|c| c.1);
                cond.is_some_and(|c| answer(vm, r, *i, c, (n, 0)) != *was)
            })
        };
        if shares && moved || differs(vm) {
            if let Some(c) = page(vm).part::<Containers>().all.get_mut(&n) {
                c.asked.clear();
            }
            out.push(n);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 500,
            height: 700,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        p.end();
        p
    }
    fn said(p: &mut LivePage, js: &str) -> String {
        p.eval(js).expect("the page answers")
    }

    #[test]
    fn a_rule_in_a_container_query_counts_by_the_width_of_the_box_around() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body{margin:0} #c{container-type:inline-size;width:300px}
             @container (width < 400px){p{height:10px}}
             @container (min-width: 25em){p{height:20px}}
             @container (width >= 300px) and (height > 0){p{width:7px}}</style>
             <p id=o>a</p><div id=c><p id=i>b</p></div>",
        );
        let ask = "[getComputedStyle(i).height, i.offsetWidth, o.offsetHeight != 10]";
        assert_eq!(said(&mut p, ask), "10px,300,true");
        said(&mut p, "c.style.width = '450px'");
        assert_eq!(said(&mut p, ask), "20px,450,true");
        said(&mut p, "c.style.containerType = 'normal'");
        assert_ne!(said(&mut p, "i.offsetHeight"), "20");
    }
    #[test]
    fn inline_size_uses_the_containers_zoom_and_writing_mode() {
        let mut p = page_of(
            "<!DOCTYPE html><style>#c{container-type:inline-size;width:200px;height:100px;
             writing-mode:vertical-lr;font-size:10px;zoom:2}
             @container (inline-size > 120px){i{color:red}}
             @container (inline-size >= 10em){i{background-color:green}}</style>
             <div id=c><div style='zoom:2'><i id=inner>text</i></div></div>",
        );
        let ask = "[getComputedStyle(inner).color, getComputedStyle(inner).backgroundColor]";
        assert_eq!(said(&mut p, ask), "rgb(0, 0, 0),rgb(0, 128, 0)");
        said(&mut p, "c.style.height = '130px'");
        assert_eq!(said(&mut p, ask), "rgb(255, 0, 0),rgb(0, 128, 0)");
    }
    #[test]
    fn containers_in_containers_settle_from_the_outside_in() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body{margin:0} div{container-type:inline-size}
             #a{width:200px} @container (width: 200px){#b{width:100px}}
             @container (width: 100px){#c{width:50px}}
             @container (width: 50px){p{height:5cqw}}</style>
             <div id=a><div id=b><div id=c><p id=i>a</p></div></div></div>",
        );
        assert_eq!(said(&mut p, "[c.offsetWidth, i.offsetHeight]"), "50,3");
        assert_eq!(said(&mut p, "getComputedStyle(i).height"), "2.5px");
    }
    #[test]
    fn a_question_about_a_container_may_count_its_siblings_and_name_what_is_missing() {
        let mut p = page_of(
            "<!DOCTYPE html><style>
             @property --c { syntax: '<color>'; inherits: false; initial-value: red }
             div{container-type:inline-size;width:200px;--c:light-dark(white, black)}
             p{--a:0;--b:0;--d:0}
             @container (width = calc(100px * sibling-index())){p{--a:1}}
             @container style(--no: var(--nothing)){p{--b:1}}
             @container style(--c: white){p{--d:1}}
             @container not print{p{--a:2}}</style>
             <div><p id=i>a</p></div><div><p id=j>a</p></div>",
        );
        let ask = "[i, j].map(e => ['--a', '--b', '--d'].map(
            n => getComputedStyle(e).getPropertyValue(n)).join('')).join()";
        assert_eq!(said(&mut p, ask), "011,111");
    }
    #[test]
    fn a_container_that_rests_where_it_snaps_can_be_asked_for_that() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body{margin:0} #s{overflow:auto;height:100px;
             scroll-snap-type:y mandatory;container:s / scroll-state}
             #s div{container-type:scroll-state;height:100px;scroll-snap-align:start}
             p{margin:0;--a:no;--m:no} @container scroll-state(snapped: y){p{--a:yes}}
             @container s scroll-state(scrollable: bottom){p{--m:yes}}</style>
             <div id=s><div><p id=i></p></div><div><p id=j></p></div></div>",
        );
        let ask = "[i, j].map(e => ['--a', '--m'].map(
            n => getComputedStyle(e).getPropertyValue(n)).join(' ')).join()";
        let frames = "requestAnimationFrame(() => requestAnimationFrame(() => 0))";
        said(&mut p, frames);
        p.run(std::time::Duration::from_millis(600));
        assert_eq!(said(&mut p, ask), "yes yes,no yes");
        said(&mut p, &format!("s.scrollTop = 90; {frames}"));
        p.run(std::time::Duration::from_millis(600));
        assert_eq!(said(&mut p, ask), "no no,yes no");
        said(
            &mut p,
            &format!("s.scrollTop = 0; s.style.overflow = 'hidden'; {frames}"),
        );
        p.run(std::time::Duration::from_millis(600));
        assert_eq!(said(&mut p, ask), "yes no,no no");
    }
    #[test]
    fn a_name_picks_the_container_further_out() {
        let mut p = page_of(
            "<!DOCTYPE html><style>#a{container:outer / inline-size;width:400px}
             #b{container-type:inline-size;width:100px}
             @container outer (width: 400px){p{height:11px}}
             @container other (width > 0px){p{height:12px}}</style>
             <div id=a><div id=b><p id=i>a</p></div></div>",
        );
        assert_eq!(said(&mut p, "i.offsetHeight"), "11");
    }
    #[test]
    fn a_container_is_asked_for_its_custom_properties() {
        let mut p = page_of(
            "<!DOCTYPE html><style>
             @container style(--big: yes){p{height:30px}}
             @container style(not (--big)){p{height:31px}}
             @container style(--big){p::before{content:'x';display:block;width:9px}}
             </style><div id=c style='--big:  yes'><p id=i>a</p></div>",
        );
        assert_eq!(said(&mut p, "i.offsetHeight"), "30");
        // The paragraph has taken the property over, and it is what a box made
        // in it asks.
        let made = "getComputedStyle(i, '::before').width";
        assert_eq!(said(&mut p, made), "9px");
        said(&mut p, "c.style.removeProperty('--big')");
        assert_eq!(said(&mut p, "i.offsetHeight"), "31");
        assert_eq!(said(&mut p, made), "auto");
    }
    #[test]
    fn a_query_nobody_can_read_does_not_hold_and_nor_does_its_opposite() {
        let mut p = page_of(
            "<!DOCTYPE html><style>div{container-type:inline-size} p{height:5px}
             @container (hover: none){p{height:6px}}
             @container not scroll-state(stuck: top){p{height:7px}}
             @container (height > 0px){p{height:8px}}</style>
             <div><p id=i>a</p></div>",
        );
        assert_eq!(said(&mut p, "i.offsetHeight"), "5");
    }
}
