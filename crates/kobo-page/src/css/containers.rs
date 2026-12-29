//! Boxes that the styles of what is in them ask about: `@container`, and the
//! lengths that are shares of a container.
//!
//! How large a box is, only the layout knows, and the layout needs the styles.
//! So a container that is new is taken to be as large as the one around it.
//! Once all is laid out, what was asked of it is asked again, and only where
//! an answer has become another is what is in it looked at once more.

use super::cascade::{self, Key};
use super::media::{Cond, Extent};
use super::rules::{Rule, What};
use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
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
    pub vertical: bool,
}
/// What an answer came from, besides the styles.
type Grounds = [f64; 4];
struct Container {
    kind: Rc<Kind>,
    size: [f64; 2],
    /// By the rule and the number of the condition in it.
    asked: HashMap<(usize, usize), (Rc<Rule>, bool, Grounds)>,
}
#[derive(Default)]
pub struct Containers {
    all: HashMap<NodeId, Container>,
    /// There are rules that ask.
    pub asks: bool,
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
    let anyone = name.is_empty() && cond.is_some_and(|c| c.axes(false) == [false; 2]);
    while let Some(k) = at {
        let c = of(page(vm)).and_then(|c| c.all.get(&k.0));
        let fits = anyone
            || c.is_some_and(|c| {
                let needs = cond.map_or([false; 2], |c2| c2.axes(c.kind.vertical));
                (name.is_empty() || c.kind.names.split(' ').any(|x| x == name))
                    && (0..2).all(|a| c.kind.sized[a] || !needs[a])
            });
        if fits {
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
/// What a container says to a condition, which is written down.
fn answer(vm: &mut Vm, r: &Rc<Rule>, i: usize, cond: &Cond, k: Key) -> bool {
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
    let grounds = [size[0], size[1], env.em, env.rem];
    let of_styles = cond.asks_styles();
    if let Some((_, was, by)) = known.and_then(|c| c.asked.get(&key)) {
        if *by == grounds && !of_styles {
            return *was;
        }
    }
    let customs = of_styles.then(|| cascade::all_customs(vm, k));
    let style = |name: &str, want: Option<&str>| {
        let customs = customs.as_ref()?;
        cascade::says(customs.get(name).as_deref(), want, customs)
    };
    let extent = Extent {
        size,
        vertical,
        env,
    };
    let out = cond.holds_in(&extent, &style);
    if let Some(c) = page(vm).part::<Containers>().all.get_mut(&k.0) {
        c.asked.insert(key, (r.clone(), out, grounds));
    }
    out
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
        asked: HashMap::new(),
    };
    page(vm).part::<Containers>().all.insert(n, new);
    super::matching::became(vm, n);
    true
}
/// All whose sizes count.
pub fn sized(p: &Page) -> Vec<NodeId> {
    let all = of(p).into_iter().flat_map(|c| &c.all);
    all.map(|c| *c.0).collect()
}
/// Hears how large containers have become, `None` for those without a box.
/// Tells in which of them styles are different now.
pub fn measured(vm: &mut Vm, now: Vec<(NodeId, Option<[f64; 2]>)>) -> Vec<NodeId> {
    let shares = super::value::has_shares_of_containers();
    let mut out = Vec::new();
    for (n, size) in now {
        let all = &mut page(vm).part::<Containers>().all;
        let Some(size) = size else {
            all.remove(&n);
            continue;
        };
        let Some(c) = all.get_mut(&n) else { continue };
        let moved = (0..2).any(|i| c.kind.sized[i] && (c.size[i] - size[i]).abs() > 0.01);
        if !moved {
            continue;
        }
        c.size = size;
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
        if shares || differs(vm) {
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
