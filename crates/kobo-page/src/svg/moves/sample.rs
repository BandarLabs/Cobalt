//! What a movement in a drawing makes of a value at a moment.

use super::super::shape::{self, Outline};
use super::super::written;
use super::clock::{Spec, MOTION};
use super::{attr, whens, Group};
use crate::css::cascade;
use crate::css::matrix::{times, M, ONE};
use crate::css::props;
use crate::css::value::number;
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::Vm;

/// A value whose parts can stand between those of another.
#[derive(Clone, PartialEq, Debug)]
enum Worth {
    /// Numbers with their units.
    Numbers(Vec<(f64, String)>),
    /// Red, green, blue and how solid it is.
    Color([f64; 4]),
    Path(Vec<(char, [f64; 7])>),
    Text(String),
}
use Worth::{Color, Numbers, Path, Text};

/// One movement that is at work, or stays where it ended.
struct Act {
    spec: usize,
    begun: f64,
    /// The part of a round that it has gone, and the rounds before it.
    part: f64,
    round: f64,
}
/// Those that say what something is, the one that says it last at the end.
fn acts(vm: &mut Vm, g: &Group, n: NodeId, name: &str, now: f64) -> Vec<Act> {
    let mut out: Vec<Act> = whens(vm, g, now, |w| {
        let all = g.specs.iter().enumerate();
        let own = all.filter(|(_, s)| s.target == Some(n) && &*s.name == name);
        own.filter_map(|(spec, s)| {
            let (b, e) = w.at(spec, now)?;
            let is_on = now < e;
            let (part, round) = s.round(if is_on { now - b } else { e - b }, is_on)?;
            Some(Act {
                spec,
                begun: b,
                part,
                round,
            })
        })
        .collect()
    });
    out.sort_by(|a, b| a.begun.total_cmp(&b.begun));
    out
}

/// What scripts are told of a style with such a value.
pub fn computed(vm: &mut Vm, n: NodeId, name: &str, text: &str) -> Option<String> {
    use crate::css::decl::{Block, Holds};
    let mut b = Block::new(Holds::Properties);
    let text = match name {
        "d" if text.is_empty() => "none".into(),
        "d" => format!("path(\"{text}\")"),
        _ => text.to_string(),
    };
    if !b.set(name, &text, false) && !b.set(name, &format!("{text}px"), false) {
        return None;
    }
    let says = b.value(name);
    let k = (n, 0);
    match &*says {
        t if t == "inherit" || t == "currentcolor" && name == "color" => {
            let up = page(vm).dom.composed_parent(n)?;
            return super::style(vm, up, name)
                .or_else(|| Some(cascade::named(vm, (up, 0), name).to_string()));
        }
        "currentcolor" => {
            let own = super::style(vm, n, "color");
            return own.or_else(|| Some(cascade::named(vm, k, "color").to_string()));
        }
        _ => {}
    }
    let base = cascade::base(vm, k);
    // The colour of the letters is known before all else and not asked for
    // there, so this one is read like any other.
    let asked = if name == "color" { "stop-color" } else { name };
    let out = crate::css::compute::value(vm, k, props::id(asked), &says, "", &base);
    Some(out)
}
pub fn is_color(name: &str) -> bool {
    matches!(
        name,
        "color" | "fill" | "stroke" | "stop-color" | "flood-color" | "lighting-color"
    )
}
/// Attributes that are no properties and hold numbers, or lengths, only.
fn is_of_numbers(name: &str) -> bool {
    matches!(
        name,
        "x1" | "x2"
            | "y1"
            | "y2"
            | "dx"
            | "dy"
            | "fx"
            | "fy"
            | "fr"
            | "rotate"
            | "points"
            | "viewBox"
            | "offset"
            | "pathLength"
            | "startOffset"
            | "textLength"
            | "markerWidth"
            | "markerHeight"
            | "refX"
            | "refY"
            | "k1"
            | "k2"
            | "k3"
            | "k4"
            | "stdDeviation"
            | "baseFrequency"
            | "numOctaves"
            | "seed"
            | "scale"
            | "order"
            | "divisor"
            | "bias"
            | "radius"
            | "surfaceScale"
            | "diffuseConstant"
            | "specularConstant"
            | "specularExponent"
            | "kernelMatrix"
            | "kernelUnitLength"
            | "targetX"
            | "targetY"
            | "azimuth"
            | "elevation"
            | "z"
            | "pointsAtX"
            | "pointsAtY"
            | "pointsAtZ"
            | "limitingConeAngle"
            | "tableValues"
            | "slope"
            | "intercept"
            | "amplitude"
            | "exponent"
    )
}
/// Those that say the same twice when they are told only one number.
fn is_pair(name: &str) -> bool {
    matches!(
        name,
        "order" | "kernelUnitLength" | "stdDeviation" | "radius" | "baseFrequency"
    )
}
const TURNS: [(&str, f64); 3] = [
    ("deg", 1.0),
    ("rad", 180.0 / std::f64::consts::PI),
    ("grad", 0.9),
];
/// What a number with a unit is in dots, or in degrees.
fn measure(vm: &mut Vm, n: NodeId, name: &str, v: f64, unit: &str) -> Option<f64> {
    if name == "orient" {
        let own = TURNS.iter().find(|t| t.0.eq_ignore_ascii_case(unit));
        return Some(v * own.map_or(1.0, |t| t.1));
    }
    shape::read(vm, n, name, &format!("{}{unit}", number(v)))
}
/// `None` for what is no value of that name.
fn parse(vm: &mut Vm, n: NodeId, name: &str, text: &str) -> Option<Worth> {
    let text = text.trim();
    if is_color(name) {
        let t = computed(vm, n, name, text)?;
        let args = t.strip_prefix("rgb(").or_else(|| t.strip_prefix("rgba("));
        let args = args.and_then(|a| a.strip_suffix(')'));
        let all: Vec<f64> = args.map(super::super::numbers).unwrap_or_default();
        return Some(match all[..] {
            [r, g, b] => Color([r, g, b, 1.0]),
            [r, g, b, a] => Color([r, g, b, a]),
            _ => Text(t),
        });
    }
    if name == "d" {
        let (steps, _) = shape::steps(text);
        let is_wrong = steps.is_empty() && !matches!(text, "" | "none");
        return (!is_wrong).then_some(Path(steps));
    }
    if name == "viewBox" {
        // Four numbers and nothing else are a frame.
        let all = shape::whole_list(text).filter(|all| all.len() == 4)?;
        return Some(Numbers(
            all.into_iter().map(|v| (v, String::new())).collect(),
        ));
    }
    if name == "orient" {
        let told = shape::number(text).and_then(|(v, unit)| {
            let is_known = unit.is_empty() || TURNS.iter().any(|t| t.0.eq_ignore_ascii_case(unit));
            is_known.then(|| Numbers(vec![(v, unit.to_string())]))
        });
        return Some(told.unwrap_or_else(|| Text(text.into())));
    }
    if text.starts_with("calc(") && text.ends_with(')') && !is_of_numbers(name) {
        if let Some(v) = shape::read(vm, n, name, text) {
            return Some(Numbers(vec![(v, String::new())]));
        }
    }
    const UNITS: [&str; 10] = ["", "%", "em", "ex", "px", "in", "cm", "mm", "pt", "pc"];
    let mut all = Vec::new();
    let words = text.split(|c: char| c.is_ascii_whitespace() || c == ',');
    for w in words.filter(|w| !w.is_empty()) {
        match shape::number(w).filter(|x| UNITS.contains(&&*x.1.to_ascii_lowercase())) {
            Some((v, unit)) => all.push((v, unit.to_string())),
            None => {
                let is_right = match props::find(name) {
                    Some(props::Prop::Long(_)) => computed(vm, n, name, text).is_some(),
                    _ => !is_of_numbers(name),
                };
                return is_right.then(|| Text(text.into()));
            }
        }
    }
    if all.len() == 1 && is_pair(name) {
        all.push(all[0].clone());
    }
    Some(match all.is_empty() {
        true => Text(text.into()),
        false => Numbers(all),
    })
}
/// The steps of a path from the corner of the drawing on, whose letters are all
/// capitals.
fn from_corner(all: &[(char, [f64; 7])]) -> Vec<(char, [f64; 7])> {
    let (mut at, mut start) = ([0.0; 2], [0.0; 2]);
    let mut out = Vec::with_capacity(all.len());
    for &(c, mut v) in all {
        let up = c.to_ascii_uppercase();
        if c.is_ascii_lowercase() {
            let first = if up == 'A' { 5 } else { 0 };
            match up {
                'H' => v[0] += at[0],
                'V' => v[0] += at[1],
                _ => (first..7).for_each(|i| v[i] += at[(i - first) % 2]),
            }
        }
        let end = match up {
            'M' | 'L' | 'T' => [v[0], v[1]],
            'H' => [v[0], at[1]],
            'V' => [at[0], v[0]],
            'C' => [v[4], v[5]],
            'S' | 'Q' => [v[2], v[3]],
            'A' => [v[5], v[6]],
            _ => start,
        };
        if up == 'M' {
            start = end;
        }
        at = end;
        out.push((up, v));
    }
    out
}
/// Where each step of a path ends that is told from the corner on.
fn ends_of(all: &[(char, [f64; 7])]) -> Vec<(f64, f64)> {
    let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
    let mut out = Vec::with_capacity(all.len());
    for (c, v) in all {
        at = match c {
            'M' | 'L' | 'T' => (v[0], v[1]),
            'H' => (v[0], at.1),
            'V' => (at.0, v[0]),
            'C' => (v[4], v[5]),
            'S' | 'Q' => (v[2], v[3]),
            'A' => (v[5], v[6]),
            _ => start,
        };
        if *c == 'M' {
            start = at;
        }
        out.push(at);
    }
    out
}
/// Which way a path looks at its end when that is a curve: from the last point
/// that bends it. The lines that we make of a curve miss that by a little.
fn last_way(all: &[(char, [f64; 7])]) -> Option<f64> {
    let (c, v) = all.last()?;
    let (from, to) = match c {
        'C' => ((v[2], v[3]), (v[4], v[5])),
        'S' | 'Q' => ((v[0], v[1]), (v[2], v[3])),
        _ => return None,
    };
    let (x, y): (f64, f64) = (to.0 - from.0, to.1 - from.1);
    (x != 0.0 || y != 0.0).then(|| y.atan2(x).to_degrees())
}
impl Worth {
    /// Both added up, each so many times. `None` when they are too different.
    fn with(
        &self,
        by: f64,
        o: &Worth,
        times: f64,
        dots: &mut dyn FnMut(f64, &str) -> Option<f64>,
    ) -> Option<Worth> {
        let sum = |a: f64, b: f64| a * by + b * times;
        Some(match (self, o) {
            (Color(a), Color(b)) => Color(std::array::from_fn(|i| sum(a[i], b[i]))),
            (Numbers(a), Numbers(b)) if a.len() == b.len() => {
                let mut out = Vec::with_capacity(a.len());
                for ((x, u), (y, v)) in a.iter().zip(b) {
                    let none = |n: f64, u: &str| n == 0.0 && u.is_empty();
                    out.push(match () {
                        () if u == v || none(*y, v) => (sum(*x, *y), u.clone()),
                        () if none(*x, u) => (sum(*x, *y), v.clone()),
                        () => (sum(dots(*x, u)?, dots(*y, v)?), String::new()),
                    });
                }
                Numbers(out)
            }
            (Path(a), Path(b)) if a.len() == b.len() => {
                // What lies between two is told from the corner on, however
                // those two were told.
                let (a, b) = (from_corner(a), from_corner(b));
                let mut out = Vec::with_capacity(a.len());
                for ((c, x), (d, y)) in a.into_iter().zip(b) {
                    if c != d {
                        return None;
                    }
                    let mut v: [f64; 7] = std::array::from_fn(|i| sum(x[i], y[i]));
                    if c == 'A' {
                        // The two that are said by yes and no.
                        for i in [3, 4] {
                            v[i] = f64::from(u8::from(v[i] != 0.0));
                        }
                    }
                    out.push((c, v));
                }
                Path(out)
            }
            _ => return None,
        })
    }
    fn text(&self, name: &str) -> String {
        match self {
            Text(t) => t.clone(),
            Color(c) => {
                let [r, g, b] = [c[0], c[1], c[2]].map(|v| v.clamp(0.0, 255.0).round());
                match c[3] >= 1.0 {
                    true => format!("rgb({r}, {g}, {b})"),
                    false => format!("rgba({r}, {g}, {b}, {})", number(c[3].max(0.0))),
                }
            }
            Path(all) => shape::joined(all),
            Numbers(all) => {
                // These are told as whole numbers.
                let whole = matches!(
                    name,
                    "numOctaves" | "targetX" | "targetY" | "z-index" | "order"
                );
                let one = |(v, u): &(f64, String)| match whole {
                    true => number(v.round()) + u,
                    false => number(*v) + u,
                };
                all.iter().map(one).collect::<Vec<_>>().join(" ")
            }
        }
    }
    /// How far it is from one to another.
    fn far(&self, o: &Worth, dots: &mut dyn FnMut(f64, &str) -> Option<f64>) -> Option<f64> {
        let apart = o.with(1.0, self, -1.0, dots)?;
        let square = |all: &mut dyn Iterator<Item = f64>| all.map(|v| v * v).sum::<f64>().sqrt();
        Some(match apart {
            Numbers(all) => square(&mut all.iter().map(|v| v.0)),
            Color(c) => square(&mut c.into_iter()),
            _ => return None,
        })
    }
}

// ---- The way from one value to the next ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Discrete,
    Linear,
    Paced,
    Spline,
}
/// What the attributes say of how it goes from one to the next.
struct Pace {
    mode: Mode,
    times: Option<Vec<f64>>,
    curves: Vec<[f64; 4]>,
}
fn list(t: &str) -> Vec<&str> {
    let t = t.trim();
    let t = t.strip_suffix(';').unwrap_or(t);
    t.split(';').map(str::trim).collect()
}
impl Pace {
    /// `None` for one that is wrong, with which nothing moves. `many` is how
    /// many values there are.
    fn read(vm: &mut Vm, n: NodeId, usual: Mode, many: usize) -> Option<Pace> {
        let dom = &page(vm).dom;
        let mode = match attr(dom, n, "calcMode").as_deref() {
            Some("discrete") => Mode::Discrete,
            Some("linear") => Mode::Linear,
            Some("paced") => Mode::Paced,
            Some("spline") => Mode::Spline,
            _ => usual,
        };
        let mut times = None;
        if let Some(t) = attr(dom, n, "keyTimes").filter(|_| mode != Mode::Paced) {
            let all: Option<Vec<f64>> = list(&t).iter().map(|t| t.parse().ok()).collect();
            let all = all?;
            let is_up = all.windows(2).all(|w| w[0] <= w[1]);
            let in_range = all.iter().all(|t| (0.0..=1.0).contains(t));
            let ends = all.first() == Some(&0.0)
                && (mode == Mode::Discrete || all.last() == Some(&1.0) || many == 1);
            if all.len() != many || !is_up || !in_range || !ends {
                return None;
            }
            times = Some(all);
        }
        let mut curves = Vec::new();
        if mode == Mode::Spline {
            for t in list(&attr(dom, n, "keySplines")?) {
                let c = <[f64; 4]>::try_from(shape::whole_list(t)?).ok()?;
                if !c.iter().all(|v| (0.0..=1.0).contains(v)) {
                    return None;
                }
                curves.push(c);
            }
            let steps = times.as_ref().map_or(many, Vec::len);
            if curves.len() + 1 != steps {
                return None;
            }
        }
        Some(Pace {
            mode,
            times,
            curves,
        })
    }
    /// Between which two of so many values it is, and how far.
    fn at(&self, part: f64, many: usize, far: &dyn Fn(usize) -> f64) -> (usize, f64) {
        let last = many.saturating_sub(1);
        if last == 0 {
            return (0, 0.0);
        }
        match self.mode {
            Mode::Discrete => {
                let i = match &self.times {
                    Some(t) => t.iter().rposition(|t| *t <= part).unwrap_or(0),
                    None => (part * many as f64 + 1e-9) as usize,
                };
                (i.min(last), 0.0)
            }
            Mode::Paced => {
                let whole: f64 = (0..last).map(far).sum();
                let mut left = part * whole;
                for i in 0..last {
                    let own = far(i);
                    if left < own || i + 1 == last {
                        return (
                            i,
                            if own > 0.0 {
                                (left / own).min(1.0)
                            } else {
                                1.0
                            },
                        );
                    }
                    left -= own;
                }
                (last, 0.0)
            }
            Mode::Linear | Mode::Spline => {
                let (i, t) = match &self.times {
                    Some(t) => {
                        let i = t.iter().rposition(|t| *t <= part).unwrap_or(0);
                        let i = i.min(last.saturating_sub(1));
                        let room = t[i + 1] - t[i];
                        let own = part - t[i];
                        (
                            i,
                            if room > 0.0 {
                                (own / room).min(1.0)
                            } else {
                                1.0
                            },
                        )
                    }
                    None => {
                        let at = part * last as f64;
                        let i = (at as usize).min(last - 1);
                        (i, at - i as f64)
                    }
                };
                match self.curves.get(i).filter(|_| self.mode == Mode::Spline) {
                    Some(c) => (i, bend(c, t)),
                    None => (i, t),
                }
            }
        }
    }
}
/// How far a curve with these two hinges has come at a time.
fn bend(c: &[f64; 4], x: f64) -> f64 {
    let at = |a: f64, b: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        match at(c[0], c[2], mid) < x {
            true => low = mid,
            false => high = mid,
        }
    }
    at(c[1], c[3], (low + high) / 2.0)
}
/// The values of a movement, and how they stand to what is there without it.
struct Told {
    all: Vec<String>,
    /// It goes from what is there.
    from_there: bool,
    /// The last one is added to the first.
    by: bool,
    /// All of it is added to what is there.
    adds: bool,
}
fn told(vm: &mut Vm, n: NodeId) -> Option<Told> {
    let dom = &page(vm).dom;
    let get = |name: &str| attr(dom, n, name);
    let adds = get("additive").is_some_and(|a| a == "sum");
    let is_set = super::super::is(dom, n, "set");
    if let Some(v) = get("values").filter(|v| !v.is_empty() && !is_set) {
        return Some(Told {
            all: list(&v).into_iter().map(str::to_string).collect(),
            from_there: false,
            by: false,
            adds,
        });
    }
    let (from, to, by) = match is_set {
        true => (None, get("to"), None),
        false => (get("from"), get("to"), get("by")),
    };
    let one = |all: Vec<String>, from_there, by, adds| Told {
        all,
        from_there,
        by,
        adds,
    };
    Some(match (from, to, by) {
        (_, Some(to), _) if is_set => one(vec![to], false, false, false),
        (Some(from), Some(to), _) => one(vec![from, to], false, false, adds),
        (Some(from), None, Some(by)) => one(vec![from, by], false, true, adds),
        (None, Some(to), _) => one(vec![to], true, false, false),
        (None, None, Some(by)) => one(vec![by], false, true, true),
        _ => return None,
    })
}

/// What a value is at a time.
pub fn value(vm: &mut Vm, g: &Group, n: NodeId, name: &str, now: f64) -> Option<String> {
    let acts = acts(vm, g, n, name, now);
    if acts.is_empty() {
        return None;
    }
    let mut text: Option<String> = None;
    let mut worth: Option<Worth> = None;
    for a in &acts {
        let s = &g.specs[a.spec];
        if super::super::is(&page(vm).dom, s.node, "animateTransform") {
            let under = match text.take() {
                Some(t) => t,
                None => written(&page(vm).dom, n, name).unwrap_or_default(),
            };
            text = Some(turned(vm, s, a, &under).unwrap_or(under));
            continue;
        }
        let under = match worth.take() {
            Some(w) => w,
            None => under(vm, n, name),
        };
        worth = match one(vm, s, a, n, name, &under) {
            Some(w) => Some(w),
            // Nothing comes of one that is wrong.
            None => Some(under),
        };
    }
    text.or_else(|| Some(worth?.text(name)))
}
/// What is there without anything that moves.
fn under(vm: &mut Vm, n: NodeId, name: &str) -> Worth {
    let mut text = written(&page(vm).dom, n, name).unwrap_or_default();
    if page(vm).dom.node(n).connected {
        if let Some(props::Prop::Long(p)) = props::find(name) {
            if cascade::names(vm, (n, 0)).has(p) || is_color(name) {
                text = cascade::value(vm, (n, 0), p).to_string();
                if name == "d" {
                    let t = text
                        .strip_prefix("path(\"")
                        .and_then(|t| t.strip_suffix("\")"));
                    text = t.unwrap_or_default().into();
                }
            }
        }
    }
    parse(vm, n, name, &text).unwrap_or(Text(text))
}
fn one(vm: &mut Vm, s: &Spec, a: &Act, n: NodeId, name: &str, under: &Worth) -> Option<Worth> {
    let told = told(vm, s.node)?;
    let mut all: Vec<Worth> = Vec::with_capacity(told.all.len() + 1);
    for t in &told.all {
        all.push(parse(vm, n, name, t)?);
    }
    let mut dots = |v: f64, unit: &str| measure(vm, n, name, v, unit);
    if told.from_there {
        all.insert(0, under.clone());
    }
    if told.by {
        if all.len() == 2 {
            all[1] = all[0].with(1.0, &all[1], 1.0, &mut dots)?;
        } else {
            let zero = all[0].with(0.0, &all[0], 0.0, &mut dots)?;
            all.insert(0, zero);
        }
    }
    // Words do not go over into each other.
    let mut glides = true;
    let mut ways = Vec::with_capacity(all.len());
    for w in all.windows(2) {
        glides &= w[0].with(1.0, &w[1], 1.0, &mut dots).is_some();
        ways.push(w[0].far(&w[1], &mut dots).unwrap_or(1.0));
    }
    let many = all.len();
    let mut pace = Pace::read(vm, s.node, Mode::Linear, many)?;
    if !glides {
        pace.mode = Mode::Discrete;
        pace.times = pace.times.filter(|t| t.len() == many);
    }
    let (i, t) = pace.at(a.part, many, &|i| ways[i]);
    let mut dots = |v: f64, unit: &str| measure(vm, n, name, v, unit);
    let mut out = match t == 0.0 {
        true => all[i].clone(),
        false => all[i].with(1.0 - t, &all[i + 1], t, &mut dots)?,
    };
    // A dot is as long with its name as without it, and the value has the one
    // of the two that it is nearer to.
    let near = if t < 0.5 { i } else { (i + 1).min(many - 1) };
    if let (Numbers(own), Numbers(near)) = (&mut out, &all[near]) {
        for (own, near) in own.iter_mut().zip(near) {
            let is_plain = |u: &str| matches!(u, "" | "px");
            if t > 0.0 && is_plain(&own.1) && is_plain(&near.1) {
                own.1.clone_from(&near.1);
            }
        }
    }
    let sums = attr(&page(vm).dom, s.node, "accumulate").is_some_and(|a| a == "sum");
    let mut dots = |v: f64, unit: &str| measure(vm, n, name, v, unit);
    if sums && a.round > 0.0 && !told.from_there {
        if let Some(w) = out.with(1.0, &all[many - 1], a.round, &mut dots) {
            out = w;
        }
    }
    if told.adds {
        // To nothing at all, everything can be added.
        if let Some(w) = under.with(1.0, &out, 1.0, &mut dots) {
            out = w;
        }
    }
    Some(out)
}
/// What `animateTransform` makes of a list of transforms.
fn turned(vm: &mut Vm, s: &Spec, a: &Act, under: &str) -> Option<String> {
    let told = told(vm, s.node)?;
    let kind = attr(&page(vm).dom, s.node, "type");
    let kind = match kind.as_deref() {
        Some(k @ ("translate" | "scale" | "rotate" | "skewX" | "skewY")) => k,
        // One that names no kind there is moves nothing.
        Some(_) => return None,
        None => "translate",
    };
    let read = |t: &str| -> Option<Vec<f64>> {
        let all = shape::whole_list(t)?;
        Some(match (kind, &all[..]) {
            ("scale", [x]) => vec![*x, *x],
            ("translate", [x]) => vec![*x, 0.0],
            ("rotate", [a]) => vec![*a, 0.0, 0.0],
            ("scale" | "translate", [_, _]) | ("rotate", [_, _, _]) | ("skewX" | "skewY", [_]) => {
                all
            }
            _ => return None,
        })
    };
    let mut all: Vec<Vec<f64>> = told.all.iter().map(|t| read(t)).collect::<Option<_>>()?;
    if told.from_there || told.by && all.len() == 1 {
        all.insert(0, vec![0.0; all[0].len()]);
    }
    if told.by && all.len() == 2 {
        all[1] = all[0].iter().zip(&all[1]).map(|(a, b)| a + b).collect();
    }
    let many = all.len();
    let pace = Pace::read(vm, s.node, Mode::Linear, many)?;
    let far = |i: usize| {
        let pairs = all[i].iter().zip(&all[i + 1]);
        let mut way = pairs.map(|(a, b)| b - a);
        match kind {
            // Only the angle counts, not what it is about.
            "rotate" => way.next().unwrap_or(0.0).abs(),
            _ => way.map(|d| d * d).sum::<f64>().sqrt(),
        }
    };
    let (i, t) = pace.at(a.part, many, &far);
    let next = &all[(i + 1).min(many - 1)];
    let sums = attr(&page(vm).dom, s.node, "accumulate").is_some_and(|a| a == "sum");
    let more = if sums && !told.from_there {
        a.round
    } else {
        0.0
    };
    let mut out = Vec::with_capacity(3);
    for (j, v) in all[i].iter().enumerate() {
        out.push(number(v + (next[j] - v) * t + all[many - 1][j] * more));
    }
    let own = format!("{kind}({})", out.join(" "));
    Some(match told.adds {
        true if !under.is_empty() => format!("{under} {own}"),
        _ => own,
    })
}

// ---- Along a way ----

/// How `animateMotion` moves an element at a time.
pub fn motion(vm: &mut Vm, g: &Group, n: NodeId, now: f64) -> Option<M> {
    let acts = acts(vm, g, n, MOTION, now);
    let mut out = None;
    for a in &acts {
        let s = &g.specs[a.spec];
        if let Some((m, adds)) = along(vm, s, a, out) {
            out = Some(match out.filter(|_| adds) {
                Some(under) => times(&under, &m),
                None => m,
            });
        }
    }
    out
}
fn along(vm: &mut Vm, s: &Spec, a: &Act, under: Option<M>) -> Option<(M, bool)> {
    let dom = &page(vm).dom;
    let mut adds = attr(dom, s.node, "additive").is_some_and(|a| a == "sum");
    let named = dom
        .children(s.node)
        .find(|&k| super::super::is(dom, k, "mpath"));
    let mut way: Option<Outline> = None;
    let mut of_path: Option<NodeId> = None;
    // The path as it is written, from whose steps some things are known better
    // than from its outline.
    let mut steps: Vec<(char, [f64; 7])> = Vec::new();
    if let Some(m) = named {
        let id = written(dom, m, "href")?;
        let id = id.trim().strip_prefix('#')?;
        let of = dom.by_id(dom.root(m), &id.into())?;
        of_path = super::super::is(dom, of, "path").then_some(of);
        way = Some(shape::outline(vm, of));
    } else if let Some(d) = attr(dom, s.node, "path") {
        steps = from_corner(&shape::steps(&d).0);
        way = Some(Outline::of_path(&d));
    }
    if let Some(of) = of_path {
        let d = shape::path_of(vm, of);
        steps = from_corner(&shape::steps(&d).0);
    }
    // Places that are told one by one are those of a line.
    let is_line = way.is_none();
    let mut from_there = false;
    let way = match way {
        Some(w) => w,
        None => {
            let told = told(vm, s.node)?;
            let place = |t: &str| {
                let all = shape::whole_list(t)?;
                <[f64; 2]>::try_from(all).ok().map(|p| (p[0], p[1]))
            };
            let mut all: Vec<(f64, f64)> =
                told.all.iter().map(|t| place(t)).collect::<Option<_>>()?;
            from_there = told.from_there;
            adds = told.adds;
            if told.from_there || told.by && all.len() == 1 {
                let there = under.filter(|_| told.from_there);
                all.insert(0, there.map_or((0.0, 0.0), |m| (m[12], m[13])));
            }
            if told.by && all.len() == 2 {
                all[1] = (all[0].0 + all[1].0, all[0].1 + all[1].1);
            }
            Outline(vec![all])
        }
    };
    let whole = way.length();
    let points = attr(&page(vm).dom, s.node, "keyPoints").filter(|t| !t.is_empty());
    let points: Option<Vec<f64>> = match points {
        Some(t) => {
            let all = list(&t).into_iter().map(|t| t.parse::<f64>().ok());
            let all: Vec<f64> = all.collect::<Option<_>>()?;
            let fits = all.iter().all(|p| (0.0..=1.0).contains(p));
            Some(all).filter(|_| fits).map(Some)?
        }
        None => None,
    };
    let corners: Vec<(f64, f64)> = way.0.iter().flatten().copied().collect();
    let first = *corners.first()?;
    let far = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).hypot(b.1 - a.1);
    let jumps = attr(&page(vm).dom, s.node, "calcMode").is_some_and(|m| m == "discrete");
    let mut stands = None;
    let at = match &points {
        Some(p) => {
            let pace = Pace::read(vm, s.node, Mode::Paced, p.len())?;
            // Without a mode of its own it goes by the times that are told.
            let (i, t) = pace.at(a.part, p.len(), &|i| (p[i + 1] - p[i]).abs());
            let next = p.get(i + 1).copied().unwrap_or(p[i]);
            whole * (p[i] + (next - p[i]) * t)
        }
        // One that jumps goes from the end of one step to that of the next.
        None if jumps && !steps.is_empty() => {
            let ends = ends_of(&steps);
            let pace = Pace::read(vm, s.node, Mode::Discrete, ends.len())?;
            let (i, _) = pace.at(a.part, ends.len(), &|_| 1.0);
            stands = Some(*ends.get(i)?);
            Outline::of_path(&shape::joined(&steps[..=i])).length()
        }
        None => {
            // The corners of a curve that we made of lines are none of its own.
            let many = if is_line { corners.len() } else { 2 };
            let pace = Pace::read(vm, s.node, Mode::Paced, many)?;
            let own = |i: usize| match is_line {
                true => far(corners[i], corners[i + 1]),
                false => whole,
            };
            let (i, t) = pace.at(a.part, many, &own);
            let before: f64 = (0..i).map(own).sum();
            let next = if i + 1 < many { own(i) } else { 0.0 };
            before + next * t
        }
    };
    let ((mut x, mut y), mut angle) = match whole > 0.0 {
        true => way.along(at),
        false => (first, 0.0),
    };
    if at >= whole {
        angle = last_way(&steps).unwrap_or(angle);
    }
    if let Some(p) = stands {
        (x, y) = p;
    }
    let sums = attr(&page(vm).dom, s.node, "accumulate").is_some_and(|a| a == "sum");
    if sums && !from_there {
        let end = corners.last().copied().unwrap_or(first);
        (x, y) = (x + end.0 * a.round, y + end.1 * a.round);
    }
    let turn = attr(&page(vm).dom, s.node, "rotate").unwrap_or_default();
    let turn = match &*turn {
        "auto" => angle,
        "auto-reverse" => angle + 180.0,
        t => t.parse().unwrap_or(0.0),
    };
    let (sin, cos) = turn.to_radians().sin_cos();
    let mut m = ONE;
    (m[0], m[1], m[4], m[5]) = (cos, sin, -sin, cos);
    (m[12], m[13]) = (x, y);
    Some((m, adds))
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn page(inner: &str) -> LivePage {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read(&format!(
            "<svg id=s>{inner}</svg><script>s = document.querySelector('svg')</script>"
        ));
        p.end();
        p.run(std::time::Duration::from_millis(50));
        p
    }
    fn said(p: &mut LivePage, code: &str) -> String {
        p.eval(code).expect("the page answers")
    }

    #[test]
    fn a_length_in_a_drawing_is_told_as_it_is_at_a_time() {
        let mut p = page(
            "<rect id=r width=10 height=5 fill=red>
             <animate attributeName=width from=10 to=110 begin=1s dur=4s fill=freeze />
             <animate attributeName=fill values='red;currentcolor' begin=1s dur=4s />
             <animate attributeName=height by=5 dur=1s begin=0s;6s /></rect>",
        );
        let at = |p: &mut LivePage, t: f64| {
            said(
                p,
                &format!(
                    "s.pauseAnimations(); s.setCurrentTime({t});
                     [r.width.animVal.value, r.width.baseVal.value, r.height.animVal.value,
                      getComputedStyle(r).fill].join()"
                ),
            )
        };
        assert_eq!(at(&mut p, 0.5), "10,10,7.5,rgb(255, 0, 0)");
        assert_eq!(at(&mut p, 3.0), "60,10,5,rgb(128, 0, 0)");
        assert_eq!(at(&mut p, 6.5), "110,10,7.5,rgb(255, 0, 0)");
    }
    #[test]
    fn a_movement_with_a_value_that_is_none_does_nothing() {
        let mut p = page(
            "<g fill=lime><rect id=r width=10 height=5>
             <animate attributeName=width from=10 to='90   px' dur=4s />
             <animate attributeName=fill from='gr een' to=red dur=4s />
             <animate attributeName=visibility to=hidden dur=4s /></rect></g>",
        );
        let at = "s.pauseAnimations(); s.setCurrentTime(3); const c = getComputedStyle(r);
             [r.width.animVal.value, c.fill, c.visibility].join(' ')";
        assert_eq!(said(&mut p, at), "10 rgb(0, 255, 0) hidden");
    }
    #[test]
    fn one_movement_begins_when_another_ends() {
        let mut p = page(
            "<rect id=r x=1>
             <set id=a attributeName=x to=2 begin='0s;b.end' dur=1s />
             <set id=b attributeName=x to=3 begin='a.end' dur=1s />
             <set id=c attributeName=y to=4 begin='click' dur=1s /></rect>",
        );
        let at = "s.pauseAnimations(); [0.5, 1.5, 2.5, 7.5].map(t =>
            (s.setCurrentTime(t), r.x.animVal.value + ':' + b.getStartTime())).join()";
        assert_eq!(said(&mut p, at), "2:1,3:1,2:3,3:7");
        let click =
            "r.dispatchEvent(new Event('click')); c.getStartTime() + ',' + r.y.animVal.value";
        assert_eq!(said(&mut p, click), "7.5,4");
        assert_eq!(said(&mut p, "c.endElement(); r.y.animVal.value"), "0");
    }
    #[test]
    fn a_colour_that_moves_takes_along_what_is_painted_with_it() {
        let mut p = page(
            "<rect id=r width=10 height=5 color=red fill=currentColor>
             <animate attributeName=color from=red to=lime dur=4s /></rect>",
        );
        let at = "s.pauseAnimations(); s.setCurrentTime(1); const c = getComputedStyle(r);
             c.color + c.fill";
        assert_eq!(said(&mut p, at), "rgb(191, 64, 0)rgb(191, 64, 0)");
    }
    #[test]
    fn angles_and_pairs_of_numbers_go_over_into_each_other() {
        let mut p = page(
            "<marker id=m orient=0deg><animate attributeName=orient from=0deg to=200grad dur=4s />
             </marker><feGaussianBlur id=b stdDeviation=5>
             <animate attributeName=stdDeviation from=5 to='40 10' dur=4s /></feGaussianBlur>",
        );
        let at = "s.pauseAnimations(); s.setCurrentTime(2);
             [m.orientAngle.animVal.value, b.stdDeviationX.animVal, b.stdDeviationY.animVal].join()";
        assert_eq!(said(&mut p, at), "90,22.5,7.5");
    }
    #[test]
    fn a_movement_forgets_when_it_was_begun_once_time_goes_back_before_that() {
        let mut p = page(
            "<rect id=r><animate id=a attributeName=x from=30 to=90 dur=3s begin=indefinite
               fill=freeze /></rect>",
        );
        let at = "s.pauseAnimations(); s.setCurrentTime(1); a.beginElement();
             s.setCurrentTime(2); const all = [r.x.animVal.value];
             s.setCurrentTime(1.5); all.push(r.x.animVal.value);
             s.setCurrentTime(0); all.push(r.x.animVal.value);
             s.setCurrentTime(2); all.push(r.x.animVal.value); all.join()";
        assert_eq!(said(&mut p, at), "50,40,0,0");
    }
    #[test]
    fn what_begins_a_movement_may_happen_before_the_page_is_loaded() {
        let mut p = page(
            "<rect id=r><set id=a attributeName=x to=5 begin=indefinite />
             <set attributeName=y to=6 begin=a.beginEvent /></rect>
             <script>document.getElementById('a').beginElement()</script>",
        );
        p.run(std::time::Duration::from_millis(50));
        assert_eq!(
            said(&mut p, "r.x.animVal.value + ',' + r.y.animVal.value"),
            "5,6"
        );
    }
    #[test]
    fn a_movement_that_jumps_stands_where_the_steps_of_its_path_end() {
        let mut p = page(
            "<rect id=r width=10 height=10><animateMotion calcMode=discrete dur=3s fill=freeze
               path='M0,0 C50,0 50,100 100,100 L200,100' /></rect>",
        );
        let at = "s.pauseAnimations(); [0.5, 1.5, 2.5, 3].map(t => (s.setCurrentTime(t),
            m = r.getCTM(), m.e + ' ' + m.f)).join()";
        assert_eq!(said(&mut p, at), "0 0,100 100,200 100,200 100");
    }
    #[test]
    fn those_who_listen_are_told_when_a_movement_begins_and_ends() {
        let mut p = page(
            "<rect id=r><animate id=a attributeName=x to=5 begin=indefinite dur=20ms
               repeatCount=2 onend='log.push(event.type)' /></rect><script>log = []</script>",
        );
        said(
            &mut p,
            "a.addEventListener('beginEvent', e => log.push(e.type));
             a.addEventListener('repeatEvent', e => log.push(e.detail)); a.beginElement()",
        );
        p.run(std::time::Duration::from_millis(200));
        assert_eq!(said(&mut p, "log.join()"), "beginEvent,1,endEvent");
    }
    #[test]
    fn who_starts_a_movement_may_ask_to_hear_of_it_afterwards() {
        let mut p = page(
            "<rect><set id=a begin=indefinite attributeName=x to=20 dur=5s /></rect>
             <script>const log = []</script>",
        );
        let code = "a.beginElement(); a.addEventListener('beginEvent', e => log.push(e.type)); \
                    log.length";
        assert_eq!(said(&mut p, code), "0");
        p.run(std::time::Duration::from_millis(50));
        assert_eq!(said(&mut p, "log.join()"), "beginEvent");
    }
    #[test]
    fn an_element_goes_along_a_path_and_looks_the_way_it_goes() {
        let mut p = page(
            "<rect id=r width=10 height=10>
             <animateMotion path='M0 0H100V100' dur=4s rotate=auto fill=freeze /></rect>",
        );
        let at = "s.pauseAnimations(); [1, 3, 9].map(t => (s.setCurrentTime(t),
            m = r.getCTM(), [m.a, m.b, m.e, m.f].map(Math.round).join(' '))).join()";
        assert_eq!(said(&mut p, at), "1 0 50 0,0 1 100 50,0 1 100 100");
    }
}
