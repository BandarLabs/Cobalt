//! What `filter` asks for beyond the few amounts that nearly all pages use:
//! turned colors, sepia, and filters that stand in a drawing of the page.
//!
//! Of the latter those are done that take one thing after another from the
//! picture: softer, other colors, a shadow. What puts several pictures
//! together or makes clouds is left out as a whole, since half of such a chain
//! looks like nothing anybody meant.

use super::read;
use super::skin::{filter, Filters, PLAIN};
use crate::css::cascade;
use crate::css::value::{tokens, Cur};
use crate::page::page;
use crate::svg::numbers;
use kobo_dom::token::Token;
use kobo_dom::{LocalName, NodeId};
use kobo_js::Vm;
use kobo_paint::canvas::filter::Step;
use kobo_paint::scene::{Color, DropShadow, Tint, TintStep};

/// How bright each of the three colors looks, as filters count it.
const LIGHT: [f32; 3] = [0.213, 0.715, 0.072];

/// `None` when the usual way says all of it.
pub(super) fn of(vm: &mut Vm, n: NodeId, t: &str) -> Option<Filters> {
    let beyond = ["url(", "hue-rotate(", "sepia(", "saturate("];
    if !beyond.iter().any(|b| t.contains(b)) {
        return None;
    }
    // The rest of it, for which it does not matter where it stands.
    let mut out = filter(t);
    out.amounts = PLAIN;
    let mut steps = Vec::new();
    let mut all: Vec<Tint> = Vec::new();
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    while !c.done() {
        if let Some(Token::Url(u)) = c.peek() {
            let address = u.to_string();
            c.next();
            drawn(vm, n, &address, &mut out, &mut steps, &mut all);
            continue;
        }
        let Some(name) = c.function() else { break };
        let Some(mut inner) = c.enter() else { break };
        if name == "url" {
            if let Some(Token::Str(u)) = inner.next() {
                drawn(vm, n, u, &mut out, &mut steps, &mut all);
            }
            continue;
        }
        let much = amount(&name, &mut inner);
        steps.extend(mixed(&name, much).map(TintStep::Mix));
    }
    close(&mut steps, false, &mut all);
    out.tint = (!all.is_empty()).then(|| all.into());
    Some(out)
}
/// How much of it a filter asks for.
fn amount(name: &str, inner: &mut Cur) -> f32 {
    match inner.next() {
        Some(Token::Number(n)) => n.value as f32,
        Some(Token::Percent(n)) => n.value as f32 / 100.0,
        Some(Token::Dimension(n, unit)) => match &**unit {
            "rad" => (n.value as f32).to_degrees(),
            "turn" => n.value as f32 * 360.0,
            "grad" => n.value as f32 * 0.9,
            _ => n.value as f32,
        },
        _ if name == "hue-rotate" => 0.0,
        _ => 1.0,
    }
}
/// What a filter that only changes colors makes of them.
fn mixed(name: &str, amount: f32) -> Option<[f32; 20]> {
    let part = amount.clamp(0.0, 1.0);
    let same = |by: f32, more: f32| {
        let mut m = [0.0; 20];
        for i in 0..3 {
            m[i * 6] = by;
            m[i * 5 + 4] = more;
        }
        m[18] = 1.0;
        m
    };
    Some(match name {
        "grayscale" => saturate(1.0 - part),
        "saturate" => saturate(amount.max(0.0)),
        "sepia" => sepia(part),
        "hue-rotate" => turned(amount),
        "brightness" => same(amount.max(0.0), 0.0),
        "contrast" => same(amount.max(0.0), 0.5 - 0.5 * amount.max(0.0)),
        "invert" => same(1.0 - 2.0 * part, part),
        _ => return None,
    })
}
/// The same for what is drawn on a canvas, where each is done in its turn.
/// Those that stand in a drawing are looked for where the canvas is.
pub fn steps(vm: &mut Vm, n: NodeId, t: &str) -> Vec<Step> {
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    let mut out = Vec::new();
    while !c.done() && out.len() < MOST_STEPS {
        let named = match c.peek() {
            Some(Token::Url(u)) => {
                let address = u.to_string();
                c.next();
                Some(address)
            }
            _ => None,
        };
        if let Some(address) = named {
            told(vm, n, &address, &mut out);
            continue;
        }
        let Some(name) = c.function() else { break };
        let Some(mut inner) = c.enter() else { break };
        match &*name {
            "url" => {
                if let Some(Token::Str(u)) = inner.next() {
                    told(vm, n, u, &mut out);
                }
            }
            "blur" => {
                let sigma = read::read_size(&mut inner).map_or(0.0, |s| s.of(0.0));
                out.push(Step::Blur(sigma.max(0.0)));
            }
            "drop-shadow" => {
                let (mut lengths, mut color) = (Vec::new(), Color([0, 0, 0, 255]));
                while !inner.done() {
                    if let Some(s) = read::read_size(&mut inner) {
                        lengths.push(s.of(0.0));
                    } else if let Some(c) = read::read_color(&mut inner) {
                        color = c;
                    } else {
                        break;
                    }
                }
                if let [x, y, rest @ ..] = &lengths[..] {
                    out.push(Step::Shadow(DropShadow {
                        offset: [*x, *y],
                        sigma: rest.first().map_or(0.0, |s| s.max(0.0)),
                        color,
                    }));
                }
            }
            "opacity" => {
                let part = amount(&name, &mut inner).clamp(0.0, 1.0);
                out.push(Step::Fade(part));
            }
            _ => {
                let much = amount(&name, &mut inner);
                out.extend(mixed(&name, much).map(|m| {
                    Step::Tint(Tint {
                        steps: vec![TintStep::Mix(m)],
                        linear: false,
                    })
                }));
            }
        }
    }
    out
}
/// More filters than this in one list are not looked at.
const MOST_STEPS: usize = 64;
/// One that stands in a drawing, by its address.
fn told(vm: &mut Vm, n: NodeId, address: &str, out: &mut Vec<Step>) {
    let mut f = Filters {
        amounts: PLAIN,
        opacity: 1.0,
        shadow: None,
        blur: 0.0,
        tint: None,
    };
    let (mut steps, mut all) = (Vec::new(), Vec::new());
    drawn(vm, n, address, &mut f, &mut steps, &mut all);
    out.extend(all.into_iter().map(Step::Tint));
    if f.blur > 0.0 {
        out.push(Step::Blur(f.blur));
    }
    out.extend(f.shadow.map(Step::Shadow));
}
/// Leaves only so much of all that is there.
pub(super) fn faded(part: f32) -> Tint {
    let mut m = mix([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    m[18] = part;
    Tint {
        steps: vec![TintStep::Mix(m)],
        linear: false,
    }
}
/// Covers as much as the colors are bright, which wants something that covers
/// all of it.
pub(super) fn bright() -> Tint {
    let mut m = [0.0; 20];
    m[15..18].copy_from_slice(&LIGHT);
    Tint {
        steps: vec![TintStep::Mix(m)],
        linear: false,
    }
}
/// Puts away the steps so far, which are all worked out in the same way.
fn close(steps: &mut Vec<TintStep>, linear: bool, all: &mut Vec<Tint>) {
    if !steps.is_empty() {
        let steps = std::mem::take(steps);
        all.push(Tint { steps, linear });
    }
}
fn mix(rows: [[f32; 3]; 3]) -> [f32; 20] {
    let mut m = [0.0; 20];
    for (i, row) in rows.iter().enumerate() {
        m[i * 5..i * 5 + 3].copy_from_slice(row);
    }
    m[18] = 1.0;
    m
}
fn saturate(by: f32) -> [f32; 20] {
    mix(std::array::from_fn(|i| {
        std::array::from_fn(|j| LIGHT[j] * (1.0 - by) + if i == j { by } else { 0.0 })
    }))
}
fn sepia(part: f32) -> [f32; 20] {
    const WHOLE: [[f32; 3]; 3] = [
        [0.393, 0.769, 0.189],
        [0.349, 0.686, 0.168],
        [0.272, 0.534, 0.131],
    ];
    mix(std::array::from_fn(|i| {
        std::array::from_fn(|j| WHOLE[i][j] * part + if i == j { 1.0 - part } else { 0.0 })
    }))
}
fn turned(degrees: f32) -> [f32; 20] {
    let (s, c) = degrees.to_radians().sin_cos();
    const SIN: [[f32; 3]; 3] = [
        [-0.213, -0.715, 0.928],
        [0.143, 0.140, -0.283],
        [-0.787, 0.715, 0.072],
    ];
    mix(std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let own = if i == j { 1.0 } else { 0.0 };
            LIGHT[j] + c * (own - LIGHT[j]) + s * SIN[i][j]
        })
    }))
}

/// A filter of the page by its name. What was found is left as it was if there
/// is anything in it that is not done here.
fn drawn(
    vm: &mut Vm,
    n: NodeId,
    address: &str,
    out: &mut Filters,
    steps: &mut Vec<TintStep>,
    all: &mut Vec<Tint>,
) {
    let found = match super::others::split(vm, n, address) {
        Some((file, name)) => super::others::document(vm, &file).map(|doc| (doc, name)),
        None => {
            let name = address.split_once('#').map(|x| x.1.to_string());
            name.map(|name| (page(vm).dom.root(n), name))
        }
    };
    let dom = &page(vm).dom;
    let found = found.and_then(|(tree, name)| dom.by_id(tree, &name.as_str().into()));
    let Some(f) = found.filter(|f| dom.local(*f).is_some_and(|l| &**l == "filter")) else {
        return;
    };
    let kids: Vec<NodeId> = dom
        .children(f)
        .filter(|k| dom.element(*k).is_some())
        .collect();
    let mut made = Vec::new();
    let (mut blur, mut shadow) = (0.0f32, None);
    let mut last = String::from("SourceGraphic");
    for k in kids {
        let dom = &page(vm).dom;
        let get = |name: &str| {
            let t = dom.attr(k, &LocalName::from(name))?;
            Some(t.to_str().trim().to_string())
        };
        let Some(tag) = dom.local(k).map(ToString::to_string) else {
            return;
        };
        if !tag.starts_with("fe") {
            continue;
        }
        if get("in").is_some_and(|i| i != last) {
            return;
        }
        last = get("result").unwrap_or_default();
        let first = |name: &str, usual: f32| {
            let t = get(name).map(|t| numbers(&t));
            t.and_then(|t| t.first().copied())
                .map_or(usual, |x| x as f32)
        };
        match &*tag {
            "feGaussianBlur" => blur = blur.hypot(first("stdDeviation", 0.0).max(0.0)),
            "feColorMatrix" => {
                let values = get("values").map(|t| numbers(&t)).unwrap_or_default();
                let one = values.first().map(|x| *x as f32);
                let m = match get("type").as_deref() {
                    Some("saturate") => saturate(one.unwrap_or(1.0)),
                    Some("hueRotate") => turned(one.unwrap_or(0.0)),
                    Some("luminanceToAlpha") => {
                        let mut m = [0.0; 20];
                        m[15..18].copy_from_slice(&LIGHT);
                        m
                    }
                    _ if values.len() == 20 => std::array::from_fn(|i| values[i] as f32),
                    _ => continue,
                };
                made.push(TintStep::Mix(m));
            }
            "feComponentTransfer" => {
                let mut four: [Vec<f32>; 4] = Default::default();
                for f in dom.children(k) {
                    let i = match dom.local(f).map(|l| l.to_string()).as_deref() {
                        Some("feFuncR") => 0,
                        Some("feFuncG") => 1,
                        Some("feFuncB") => 2,
                        Some("feFuncA") => 3,
                        _ => continue,
                    };
                    four[i] = curve(&|name| {
                        let t = dom.attr(f, &LocalName::from(name))?;
                        Some(t.to_str().trim().to_string())
                    });
                }
                made.push(TintStep::Curves(four));
            }
            "feDropShadow" => {
                let offset = [first("dx", 2.0), first("dy", 2.0)];
                let sigma = first("stdDeviation", 2.0);
                let c = cascade::named(vm, (k, 0), "flood-color");
                let o = cascade::named(vm, (k, 0), "flood-opacity");
                let Color([r, g, b, a]) = read::color(&c).unwrap_or(Color([0, 0, 0, 255]));
                let a = f32::from(a) * o.parse().unwrap_or(1.0f32).clamp(0.0, 1.0);
                shadow = Some(DropShadow {
                    offset,
                    sigma,
                    color: Color([r, g, b, a as u8]),
                });
            }
            _ => return,
        }
    }
    out.blur = out.blur.hypot(blur);
    out.shadow = shadow.or(out.shadow);
    if !made.is_empty() {
        close(steps, false, all);
        let how = cascade::named(vm, (f, 0), "color-interpolation-filters");
        all.push(Tint {
            steps: made,
            linear: !how.eq_ignore_ascii_case("srgb"),
        });
    }
}
/// One part of the colors, as what it becomes at even steps. Nothing if it
/// stays as it is.
fn curve(get: &dyn Fn(&str) -> Option<String>) -> Vec<f32> {
    let one = |name: &str, usual: f32| {
        let t = get(name).map(|t| numbers(&t));
        t.and_then(|t| t.first().copied())
            .map_or(usual, |x| x as f32)
    };
    let table = || {
        let t = get("tableValues").map(|t| numbers(&t)).unwrap_or_default();
        t.into_iter()
            .take(256)
            .map(|x| x as f32)
            .collect::<Vec<_>>()
    };
    // So many that a bend or a jump is where it should be to the eye.
    let drawn = |f: &dyn Fn(f32) -> f32| (0..=255).map(|i| f(i as f32 / 255.0)).collect();
    match get("type").as_deref() {
        Some("table") => table(),
        Some("discrete") => {
            let t = table();
            match t.len() {
                0 => t,
                len => drawn(&|x| t[((x * len as f32) as usize).min(len - 1)]),
            }
        }
        Some("linear") => {
            let (slope, more) = (one("slope", 1.0), one("intercept", 0.0));
            drawn(&|x| x * slope + more)
        }
        Some("gamma") => {
            let (by, power) = (one("amplitude", 1.0), one("exponent", 1.0));
            let more = one("offset", 0.0);
            drawn(&|x| by * x.powf(power) + more)
        }
        _ => Vec::new(),
    }
}
