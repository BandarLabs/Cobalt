//! How a movement goes along: from how much of its time is over to how far it
//! has come.

use super::value::{self, number, Cur};
use kobo_dom::token::Token;

#[derive(Clone, PartialEq, Debug)]
pub enum Easing {
    Curve([f64; 4]),
    /// So many steps, with one at the start and one at the end or without.
    Steps(f64, bool, bool),
    /// Points with straight lines between them, in the order of their first
    /// numbers.
    Line(Vec<[f64; 2]>),
}
impl Easing {
    pub const LINEAR: Easing = Easing::Curve([0.0, 0.0, 1.0, 1.0]);

    pub fn read(text: &str) -> Option<Easing> {
        let toks = value::tokens(text);
        let mut cur = Cur::new(&toks);
        let is_word = |t: &Token| match t {
            Token::Ident(w) => Some(w.to_ascii_lowercase()),
            _ => None,
        };
        if let Some(w) = cur.peek().and_then(is_word) {
            cur.at += 1;
            let known = match &*w {
                "linear" => Easing::LINEAR,
                "ease" => Easing::Curve([0.25, 0.1, 0.25, 1.0]),
                "ease-in" => Easing::Curve([0.42, 0.0, 1.0, 1.0]),
                "ease-out" => Easing::Curve([0.0, 0.0, 0.58, 1.0]),
                "ease-in-out" => Easing::Curve([0.42, 0.0, 0.58, 1.0]),
                "step-start" => Easing::Steps(1.0, true, false),
                "step-end" => Easing::Steps(1.0, false, true),
                _ => return None,
            };
            return cur.done().then_some(known);
        }
        let name = cur.function()?;
        let mut args = cur.enter()?;
        let out = match &*name {
            "cubic-bezier" => {
                let mut all = [0.0; 4];
                for (i, n) in all.iter_mut().enumerate() {
                    if i > 0 {
                        args.take(&Token::Comma).then_some(())?;
                    }
                    *n = one(&mut args, "")?;
                }
                let fits = |x: f64| (0.0..=1.0).contains(&x);
                (fits(all[0]) && fits(all[2])).then_some(Easing::Curve(all))?
            }
            "steps" => {
                let many = one(&mut args, "")?;
                let way = match args.take(&Token::Comma) {
                    true => args.next().and_then(is_word)?,
                    false => "end".into(),
                };
                let (start, end) = match &*way {
                    "start" | "jump-start" => (true, false),
                    "end" | "jump-end" => (false, true),
                    "jump-both" => (true, true),
                    "jump-none" => (false, false),
                    _ => return None,
                };
                let least = if start || end { 1.0 } else { 2.0 };
                (many.fract() == 0.0 && many >= least).then_some(())?;
                Easing::Steps(many, start, end)
            }
            "linear" => Easing::Line(points(&mut args)?),
            _ => return None,
        };
        (args.done() && cur.done()).then_some(out)
    }

    /// The way a computed value says what is in the parentheses: with the
    /// place of each point, and with numbers that have a meaning.
    pub fn written(t: &str) -> Option<String> {
        let toks = value::tokens(t);
        let mut cur = Cur::new(&toks);
        let name = cur.function()?;
        let mut args = cur.enter()?;
        let t = match &*name {
            "linear" => {
                let one = |p: [f64; 2]| format!("{} {}%", number(p[1]), number(p[0] * 100.0));
                let all: Vec<String> = points(&mut args)?.into_iter().map(one).collect();
                format!("linear({})", all.join(", "))
            }
            "cubic-bezier" => {
                let mut all = Vec::new();
                for i in 0..4 {
                    if i > 0 {
                        args.take(&Token::Comma).then_some(())?;
                    }
                    let n = one(&mut args, "")?;
                    all.push(number(if i % 2 == 0 { n.clamp(0.0, 1.0) } else { n }));
                }
                format!("cubic-bezier({})", all.join(", "))
            }
            "steps" => {
                let many = one(&mut args, "")?;
                let is_none = t.contains("jump-none");
                let many = number(many.round().max(if is_none { 2.0 } else { 1.0 }));
                match t.split_once(',') {
                    Some((_, way)) => format!("steps({many},{way}"),
                    None => format!("steps({many})"),
                }
            }
            _ => return None,
        };
        Some(t)
    }

    /// `is_before` says that the movement has not begun, where a step that
    /// comes right at the start is still to be made.
    pub fn at(&self, x: f64, is_before: bool) -> f64 {
        match self {
            Easing::Curve(c) if c[0] == c[1] && c[2] == c[3] => x,
            // The numbers of a curve are written with six digits, so the last
            // of what comes of them say nothing.
            Easing::Curve(c) => (curve(*c, x) * 1e6).round() / 1e6,
            Easing::Steps(many, start, end) => {
                let mut step = (x * many + 1e-9).floor();
                if *start {
                    step += 1.0;
                }
                if is_before && (x * many).fract() == 0.0 {
                    step -= 1.0;
                }
                let jumps = match (start, end) {
                    (true, true) => many + 1.0,
                    (false, false) => many - 1.0,
                    _ => *many,
                };
                if x >= 0.0 {
                    step = step.max(0.0);
                }
                if x <= 1.0 {
                    step = step.min(jumps);
                }
                step / jumps
            }
            Easing::Line(all) => {
                let after = all.iter().position(|p| p[0] > x);
                let i = after.unwrap_or(all.len()).clamp(1, all.len() - 1);
                let ([x0, y0], [x1, y1]) = (all[i - 1], all[i]);
                match x1 - x0 {
                    0.0 if x < x0 => y0,
                    0.0 => y1,
                    d => y0 + (y1 - y0) * (x - x0) / d,
                }
            }
        }
    }
}
/// A number with this unit, which may be a sum that is worked out by itself.
fn one(cur: &mut Cur, unit: &str) -> Option<f64> {
    let from = cur.at;
    let found = match cur.next()? {
        Token::Number(n) if unit.is_empty() => Some(n.value),
        Token::Percent(n) if unit == "%" => Some(n.value),
        Token::Function(_) => {
            cur.at = from;
            match value::Calc::read(cur, None)?.0 {
                value::Calc::Num(n, u) if u == unit => Some(n),
                _ => None,
            }
        }
        _ => None,
    };
    if found.is_none() {
        cur.at = from;
    }
    found
}
/// What `linear()` holds. Places that are left out lie evenly between those
/// that are not.
fn points(args: &mut Cur) -> Option<Vec<[f64; 2]>> {
    let mut all: Vec<(Option<f64>, f64)> = Vec::new();
    let mut furthest = f64::NEG_INFINITY;
    loop {
        let mut places = [None; 2];
        places[0] = one(args, "%");
        if places[0].is_some() {
            places[1] = one(args, "%");
        }
        let y = one(args, "")?;
        for p in &mut places {
            if p.is_none() {
                *p = one(args, "%");
            }
        }
        let mut place = |p: f64| {
            furthest = furthest.max(p / 100.0);
            Some(furthest)
        };
        // One that begins without a place is at the start, and none is before it.
        let unsaid = (all.is_empty() && places[0].is_none()).then_some(0.0);
        let first = places[0].or(unsaid).and_then(&mut place);
        all.push((first, y));
        if let Some(second) = places[1].and_then(place) {
            all.push((Some(second), y));
        }
        if args.done() {
            break;
        }
        args.take(&Token::Comma).then_some(())?;
    }
    let last = all.len() - 1;
    if last == 0 {
        return Some(vec![[0.0, all[0].1], [1.0, all[0].1]]);
    }
    all[0].0 = all[0].0.or(Some(0.0));
    if all[last].0.is_none() {
        all[last].0 = Some(furthest.max(1.0));
    }
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(all.len());
    let mut i = 0;
    while let Some((at, y)) = all.get(i).copied() {
        if let Some(at) = at {
            out.push([at, y]);
            i += 1;
            continue;
        }
        let before = out.last().map_or(0.0, |p| p[0]);
        let open = all[i..].iter().take_while(|p| p.0.is_none()).count();
        let after = all.get(i + open).and_then(|p| p.0).unwrap_or(1.0);
        for n in 0..open {
            let share = (n + 1) as f64 / (open + 1) as f64;
            out.push([before + (after - before) * share, all[i + n].1]);
        }
        i += open;
    }
    Some(out)
}
fn curve([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
    if x1 == y1 && x2 == y2 {
        return x;
    }
    // Beyond its ends it goes on the way it came.
    let slope = |a: [f64; 2], b: [f64; 2]| match (a[0], b[0]) {
        (0.0, 0.0) if a[1] == 0.0 && b[1] == 0.0 => 1.0,
        (0.0, 0.0) => 0.0,
        (0.0, _) if a[1] == 0.0 => b[1] / b[0],
        (0.0, _) => 0.0,
        _ => a[1] / a[0],
    };
    if x <= 0.0 {
        return x * slope([x1, y1], [x2, y2]);
    }
    if x >= 1.0 {
        let back = slope([1.0 - x2, 1.0 - y2], [1.0 - x1, 1.0 - y1]);
        return 1.0 + (x - 1.0) * back;
    }
    let along = |a: f64, b: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // The first number never goes back as the way goes on.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..60 {
        let mid = (low + high) / 2.0;
        if along(x1, x2, mid) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    along(y1, y2, (low + high) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::Easing;

    fn at(text: &str, x: f64) -> f64 {
        let y = Easing::read(text).expect("an easing").at(x, false);
        (y * 1000.0).round() / 1000.0
    }
    #[test]
    fn a_movement_goes_along_a_curve_in_steps_or_from_point_to_point() {
        assert_eq!(at("ease", 0.5), 0.802);
        assert_eq!(at("cubic-bezier(0, 1.5, 1, 1.5)", 0.5), 1.25);
        assert_eq!(at("ease-in", 0.0), 0.0);
        assert_eq!(at("steps(2, start)", 0.5), 1.0);
        assert_eq!(at("steps(2)", 0.5), 0.5);
        assert_eq!(at("steps(3, jump-none)", 0.5), 0.5);
        assert_eq!(at("linear(0, 1 20% 40%, 0)", 0.7), 0.5);
        assert_eq!(at("linear(0, 0.2, 1)", 0.25), 0.1);
        assert_eq!(at("linear(0, 0.1 -10%, 1)", 0.5), 0.55);
        assert_eq!(at("linear", 1.5), 1.5);
        assert!(Easing::read("cubic-bezier(2, 0, 0, 0)").is_none());
        assert!(Easing::read("steps(1, jump-none)").is_none());
        assert!(Easing::read("linear()").is_none());
    }
}
