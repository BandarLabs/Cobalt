//! The numbers of typed values, apart from the objects scripts hold of them.

use crate::css::decl::commas;
use crate::css::value::{self, canonical, dimension, Calc, Cur, Kind};
use kobo_dom::token::Token;

/// What a number may measure, in the order a script is told it.
pub const BASES: [&str; 7] = [
    "length",
    "angle",
    "time",
    "frequency",
    "resolution",
    "flex",
    "percent",
];
pub const LENGTH: usize = 0;
pub const ANGLE: usize = 1;
const PERCENT: usize = 6;

/// How often each kind of measure is multiplied into a number, and what a
/// percentage in it stands for.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Type {
    pub powers: [i32; 7],
    pub hint: Option<usize>,
}
impl Type {
    pub fn of_unit(unit: &str) -> Type {
        let base = match value::unit(unit).map(|u| u.1) {
            _ if unit == "percent" => Some(PERCENT),
            Some(Kind::Length) => Some(LENGTH),
            Some(Kind::Angle) => Some(ANGLE),
            Some(Kind::Time) => Some(2),
            Some(Kind::Frequency) => Some(3),
            Some(Kind::Resolution) => Some(4),
            Some(Kind::Flex) => Some(5),
            _ => None,
        };
        let mut t = Type::default();
        if let Some(b) = base {
            t.powers[b] = 1;
        }
        t
    }
    /// The same with its percentages taken for this.
    fn hinted(mut self, hint: usize) -> Type {
        let share = std::mem::take(&mut self.powers[PERCENT]);
        self.powers[hint] = self.powers[hint].saturating_add(share);
        self.hint = Some(hint);
        self
    }
    /// Both with percentages standing for the same, if that can be.
    fn agreed(self, other: Type) -> Option<(Type, Type)> {
        Some(match (self.hint, other.hint) {
            (Some(a), Some(b)) if a != b => return None,
            (Some(a), None) => (self, other.hinted(a)),
            (None, Some(b)) => (self.hinted(b), other),
            _ => (self, other),
        })
    }
    /// What a sum of the two measures, `None` if they do not add up.
    pub fn plus(self, other: Type) -> Option<Type> {
        let (a, b) = self.agreed(other)?;
        if a.powers == b.powers {
            return Some(a);
        }
        (0..PERCENT)
            .map(|hint| (a.hinted(hint), b.hinted(hint)))
            .find(|(a, b)| a.powers == b.powers)
            .map(|x| x.0)
    }
    pub fn times(self, other: Type) -> Option<Type> {
        let (mut a, b) = self.agreed(other)?;
        for (x, y) in a.powers.iter_mut().zip(b.powers) {
            *x = x.checked_add(y)?;
        }
        Some(a)
    }
    pub fn inverted(mut self) -> Type {
        self.powers = self.powers.map(|p| p.saturating_neg());
        self
    }
    /// Whether it is one of these and nothing else. `None` is a plain number.
    pub fn is(&self, base: Option<usize>) -> bool {
        let mut want = Type::default();
        if let Some(b) = base {
            want.powers[b] = 1;
        }
        *self == want
    }
    /// The same for a place that takes a percentage of it, too.
    pub fn is_or_share(&self, base: usize) -> bool {
        self.is(Some(base)) || self.is(Some(PERCENT)) || *self == Type::default().one_of(base)
    }
    fn one_of(mut self, base: usize) -> Type {
        self.powers[base] = 1;
        self.hint = Some(base);
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Sum,
    Product,
    Negate,
    Invert,
    Min,
    Max,
    Clamp,
}
impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Sum => "sum",
            Op::Product => "product",
            Op::Negate => "negate",
            Op::Invert => "invert",
            Op::Min => "min",
            Op::Max => "max",
            Op::Clamp => "clamp",
        }
    }
    /// What the parts put together measure.
    pub fn kind(self, parts: impl IntoIterator<Item = Type>) -> Option<Type> {
        let mut parts = parts.into_iter();
        let first = parts.next()?;
        match self {
            Op::Negate => Some(first),
            Op::Invert => Some(first.inverted()),
            Op::Product => parts.try_fold(first, Type::times),
            _ => parts.try_fold(first, Type::plus),
        }
    }
}

/// A number with its unit, or arithmetic with such numbers.
#[derive(Clone, PartialEq, Debug)]
pub enum Num {
    Unit(f64, &'static str),
    Math(Op, Vec<Num>),
}
/// Units multiplied with one another, by the name, with how often each is.
type Units = Vec<(&'static str, i32)>;
/// Numbers of different measures that are added up.
type Total = Vec<(f64, Units)>;
/// More different measures than this are not multiplied out.
const MANY: usize = 1024;

/// A unit as scripts write it, `number` and `percent` among them.
pub fn unit(name: &str) -> Option<&'static str> {
    ["number", "percent"]
        .into_iter()
        .find(|u| u.eq_ignore_ascii_case(name))
        .or_else(|| value::unit(name).map(|u| u.0))
}
/// The number in another unit, if one can be turned into the other without
/// knowing about a font or a window.
fn converted(n: f64, from: &'static str, to: &'static str) -> Option<f64> {
    if from == to {
        return Some(n);
    }
    let ((a, x), (b, y)) = (canonical(from), canonical(to));
    (a == b).then_some(n * x / y)
}

impl Num {
    /// All in one unit, `None` if it is not one number or not of this kind.
    pub fn to(&self, to: &'static str) -> Option<f64> {
        if let Num::Unit(n, u) = self {
            return converted(*n, u, to);
        }
        let [(n, units)] = &self.total()?[..] else {
            return None;
        };
        converted(*n, single(units)?, to)
    }
    /// The numbers of different units it adds up to.
    pub fn units(&self) -> Option<Vec<(f64, &'static str)>> {
        let total = self.total()?.into_iter();
        total.map(|(n, u)| Some((n, single(&u)?))).collect()
    }
    fn total(&self) -> Option<Total> {
        let (op, parts) = match self {
            Num::Unit(n, "number") => return Some(vec![(*n, Vec::new())]),
            Num::Unit(n, u) => {
                let (u, by) = canonical(u);
                return Some(vec![(n * by, vec![(u, 1)])]);
            }
            Num::Math(op, parts) => (*op, parts),
        };
        let mut parts = parts.iter().map(Num::total);
        let mut out = parts.next()??;
        match op {
            Op::Sum => {
                for p in parts {
                    for (n, u) in p? {
                        add(&mut out, n, u);
                    }
                }
                let kinds = out.iter().map(|x| kind_of(&x.1));
                Op::Sum.kind(kinds.collect::<Option<Vec<Type>>>()?)?;
            }
            Op::Negate => out.iter_mut().for_each(|x| x.0 = -x.0),
            Op::Invert => {
                let [(n, units)] = &mut out[..] else {
                    return None;
                };
                *n = 1.0 / *n;
                units.iter_mut().for_each(|u| u.1 = -u.1);
            }
            Op::Product => {
                for p in parts {
                    let p = p?;
                    if out.len().checked_mul(p.len())? > MANY {
                        return None;
                    }
                    let mut all = Total::new();
                    for (a, u) in &out {
                        for (b, v) in &p {
                            add(&mut all, a * b, joined(u, v)?);
                        }
                    }
                    out = all;
                }
            }
            Op::Min | Op::Max | Op::Clamp => {
                let mut all = vec![out];
                for p in parts {
                    all.push(p?);
                }
                let same = |p: &Total| p.len() == 1 && p[0].1 == all[0][0].1;
                if !all.iter().all(same) {
                    return None;
                }
                let n = |i: usize| all.get(i).map_or(f64::NAN, |p| p[0].0);
                let numbers = all.iter().map(|p| p[0].0);
                let n = match op {
                    Op::Min => numbers.fold(f64::INFINITY, f64::min),
                    Op::Max => numbers.fold(f64::NEG_INFINITY, f64::max),
                    _ => n(1).min(n(2)).max(n(0)),
                };
                return Some(vec![(n, all.swap_remove(0).swap_remove(0).1)]);
            }
        }
        Some(out)
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        self.put(&mut out, false, false);
        out
    }
    /// `nested` inside of other arithmetic, `bare` where brackets of a function
    /// are around it already.
    fn put(&self, out: &mut String, nested: bool, bare: bool) {
        let (op, parts) = match self {
            Num::Unit(n, u) => {
                let u = match *u {
                    "number" => "",
                    "percent" => "%",
                    u => u,
                };
                return out.push_str(&dimension(*n, u));
            }
            Num::Math(op, parts) => (*op, parts),
        };
        if matches!(op, Op::Min | Op::Max | Op::Clamp) {
            out.push_str(op.name());
            out.push('(');
            for (i, p) in parts.iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { "" });
                p.put(out, true, true);
            }
            return out.push(')');
        }
        if !bare {
            out.push_str(if nested { "(" } else { "calc(" });
        }
        let (sign, turned) = match op {
            Op::Sum => (" + ", Some((Op::Negate, " - "))),
            Op::Product => (" * ", Some((Op::Invert, " / "))),
            _ => ("", None),
        };
        out.push_str(match op {
            Op::Negate => "-",
            Op::Invert => "1 / ",
            _ => "",
        });
        for (i, p) in parts.iter().enumerate() {
            if i == 0 {
                p.put(out, true, false);
                continue;
            }
            match (p, turned) {
                (Num::Math(o, inner), Some((t, sign))) if *o == t => {
                    out.push_str(sign);
                    inner.iter().for_each(|p| p.put(out, true, false));
                }
                _ => {
                    out.push_str(sign);
                    p.put(out, true, false);
                }
            }
        }
        if !bare {
            out.push(')');
        }
    }

    /// What a text stands for that is a number, a dimension or arithmetic and
    /// nothing else.
    pub fn read(text: &str) -> Option<Num> {
        let toks = value::tokens(text);
        if let [t] = &toks[..] {
            return Some(match &t.t {
                Token::Number(n) => Num::Unit(n.value, "number"),
                Token::Percent(n) => Num::Unit(n.value, "percent"),
                Token::Dimension(n, u) => Num::Unit(n.value, value::unit(u)?.0),
                _ => return None,
            });
        }
        let shares = [
            None,
            Some(Kind::Length),
            Some(Kind::Angle),
            Some(Kind::Time),
            Some(Kind::Frequency),
        ];
        let sum = shares.into_iter().find_map(|share| {
            let mut cur = Cur::new(&toks);
            let sum = Calc::read(&mut cur, share)?.0;
            cur.done().then_some(sum)
        })?;
        Num::of(&sum, true)
    }
    /// Arithmetic as the style sheets have it. `top` where nothing is around
    /// it, so that even a single number was written within `calc()`.
    fn of(c: &Calc, top: bool) -> Option<Num> {
        let all =
            |all: &[Calc]| -> Option<Vec<Num>> { all.iter().map(|c| Num::of(c, false)).collect() };
        Some(match c {
            Calc::Num(n, u) => {
                let n = Num::Unit(*n, if u.is_empty() { "number" } else { unit_of(u)? });
                match top {
                    true => Num::Math(Op::Sum, vec![n]),
                    false => n,
                }
            }
            Calc::Sum(parts) => {
                let mut parts = all(parts)?;
                for p in parts.iter_mut().skip(1) {
                    if let Num::Unit(n, u) = *p {
                        if n < 0.0 {
                            *p = Num::Math(Op::Negate, vec![Num::Unit(-n, u)]);
                        }
                    }
                }
                Num::Math(Op::Sum, parts)
            }
            Calc::Product(parts) => match &parts[..] {
                [Calc::Num(n, ""), rest] if *n == -1.0 => {
                    Num::Math(Op::Negate, vec![Num::of(rest, false)?])
                }
                parts => Num::Math(Op::Product, all(parts)?),
            },
            Calc::Invert(c) => Num::Math(Op::Invert, vec![Num::of(c, false)?]),
            Calc::Func(name, parts) => {
                let ops = [Op::Min, Op::Max, Op::Clamp];
                let op = ops.into_iter().find(|o| o.name() == *name)?;
                Num::Math(op, all(parts)?)
            }
            Calc::Word(_) | Calc::Far(_) | Calc::Count(_) => return None,
        })
    }
}
fn unit_of(u: &str) -> Option<&'static str> {
    match u {
        "%" => Some("percent"),
        u => unit(u),
    }
}
fn add(all: &mut Total, n: f64, units: Units) {
    match all.iter_mut().find(|x| x.1 == units) {
        Some(x) => x.0 += n,
        None => all.push((n, units)),
    }
}
fn joined(a: &Units, b: &Units) -> Option<Units> {
    let mut out = a.clone();
    for (u, n) in b {
        match out.iter_mut().find(|x| x.0 == *u) {
            Some(x) => x.1 = x.1.checked_add(*n)?,
            None => out.push((u, *n)),
        }
    }
    out.retain(|u| u.1 != 0);
    out.sort_unstable();
    Some(out)
}
fn kind_of(units: &Units) -> Option<Type> {
    units.iter().try_fold(Type::default(), |t, (u, n)| {
        let mut one = Type::of_unit(u);
        one.powers = one.powers.map(|p| p * n);
        t.times(one)
    })
}
fn single(units: &Units) -> Option<&'static str> {
    match units[..] {
        [] => Some("number"),
        [(u, 1)] => Some(u),
        _ => None,
    }
}

/// The arguments of a function as numbers.
pub fn arguments(text: &str) -> Option<Vec<Num>> {
    commas(text).into_iter().map(Num::read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Num {
        Num::read(s).unwrap_or(Num::Unit(f64::NAN, "number"))
    }

    #[test]
    fn arithmetic_is_written_with_only_the_brackets_it_needs() {
        for s in [
            "calc(1px + 1em)",
            "calc(1em - 8px)",
            "min(10px, 1em * 2)",
            "clamp(1px, 2em, 3px)",
            "3.5%",
            "calc(4px)",
        ] {
            let back = read(&read(s).write());
            assert_eq!(read(s), back, "{s}");
        }
        let two = || Num::Math(Op::Sum, vec![Num::Unit(1.0, "px"), Num::Unit(2.0, "em")]);
        let less = Num::Math(Op::Negate, vec![two()]);
        assert_eq!(less.write(), "calc(-(1px + 2em))");
        let max = Num::Math(Op::Max, vec![two(), less]);
        assert_eq!(max.write(), "max(1px + 2em, -(1px + 2em))");
    }
    #[test]
    fn a_number_is_turned_into_units_of_the_same_kind_only() {
        assert_eq!(read("1in").to("px"), Some(96.0));
        assert_eq!(read("calc(1in + 4px)").to("px"), Some(100.0));
        assert_eq!(read("1em").to("px"), None);
        assert_eq!(read("1vw").to("vh"), None);
        let ratio = Num::Math(Op::Invert, vec![Num::Unit(2.0, "px")]);
        let ratio = Num::Math(Op::Product, vec![Num::Unit(1.0, "in"), ratio]);
        assert_eq!(ratio.to("number"), Some(48.0));
    }
    #[test]
    fn a_percentage_added_to_a_length_is_one_of_a_length() {
        let sum = |a, b| Op::Sum.kind([Type::of_unit(a), Type::of_unit(b)]);
        let t = sum("px", "percent").unwrap_or_default();
        assert_eq!((t.powers[LENGTH], t.hint), (1, Some(LENGTH)));
        assert!(t.is_or_share(LENGTH) && !t.is_or_share(ANGLE));
        assert_eq!(sum("px", "s"), None);
    }
}
