//! `calc-size()`: a size worked out from another one, which may be one that
//! only the layout knows, such as `auto`.
//!
//! It is no part of [`Calc`], as it cannot stand within a sum: there would be
//! no telling then which of the words in it a percentage or a parent goes by.

use super::between::Op;
use super::value::{self, Calc, Cur, Env, Kind};
use kobo_dom::token::{Tok, Token};
use std::rc::Rc;

/// What the result is worked out from.
#[derive(Clone, PartialEq, Debug)]
pub enum Basis {
    /// The result does not go by any size.
    Any,
    Word(Rc<str>),
    Sum(Calc),
    Sized(Box<Resized>),
}
#[derive(Clone, PartialEq, Debug)]
pub struct Resized {
    pub basis: Basis,
    pub sum: Calc,
}
/// The name of the function as it stands in texts.
pub const OPENS: &str = "calc-size(";
/// How the word for the basis stands among the tokens of its sum. Nowhere else
/// may a sum hold it, so that it is no word that a page can write.
pub const SIZE: &str = "\0size";

/// Words for sizes that any property for one takes, but for `auto`.
const WORDS: [&str; 7] = [
    "min-content",
    "max-content",
    "fit-content",
    "stretch",
    "-webkit-fill-available",
    "-webkit-fit-content",
    "contain",
];
/// A sum of so many parts is not mixed with others: pages can write short ones
/// that grow without end where they are put into each other.
const LARGEST: usize = 4000;

fn is_basis(c: &Calc) -> bool {
    matches!(c, Calc::Far(t) if &**t == "size")
}
impl Resized {
    /// Reads the function that begins here. `more` are the words that only
    /// some properties take.
    pub fn read(cur: &mut Cur, more: &[&str]) -> Option<Resized> {
        Resized::within(cur, more, 0)
    }
    fn within(cur: &mut Cur, more: &[&str], depth: usize) -> Option<Resized> {
        if cur.function()? != "calc-size" || depth > value::DEEP {
            return None;
        }
        let mut inner = cur.enter()?;
        let basis = match inner.peek()? {
            Token::Ident(s) => {
                let s = s.to_ascii_lowercase();
                let known = |w: &&str| **w == *s;
                inner.at += 1;
                match &*s {
                    "any" => Basis::Any,
                    _ if WORDS.iter().chain(more).any(known) => Basis::Word(s.into()),
                    _ => return None,
                }
            }
            Token::Function(f) if f.eq_ignore_ascii_case("calc-size") => {
                Basis::Sized(Box::new(Resized::within(&mut inner, more, depth + 1)?))
            }
            _ => Basis::Sum(length(&mut inner)?),
        };
        if !inner.take(&Token::Comma) {
            return None;
        }
        let toks: Vec<Tok> = inner.toks[inner.at..].iter().map(marked).collect();
        let mut rest = Cur::new(&toks);
        let sum = length(&mut rest).filter(|_| rest.done())?;
        let goes_by_it = sum.has(&is_basis);
        (basis != Basis::Any || !goes_by_it).then_some(Resized { basis, sum })
    }
    /// Reads a text that is nothing else.
    pub fn of(text: &str) -> Option<Resized> {
        if !text.starts_with(OPENS) {
            return None;
        }
        let toks = value::tokens(text);
        let mut cur = Cur::new(&toks);
        let r = Resized::read(&mut cur, &["auto", "content"])?;
        cur.done().then_some(r)
    }
    /// With every length in pixels.
    #[must_use]
    pub fn resolve(self, env: &Env) -> Resized {
        Resized {
            basis: match self.basis {
                Basis::Sum(c) => Basis::Sum(c.resolve(env)),
                Basis::Sized(r) => Basis::Sized(Box::new(r.resolve(env))),
                b => b,
            },
            sum: self.sum.resolve(env),
        }
    }
    pub fn write(&self) -> String {
        let basis = match &self.basis {
            Basis::Any => "any".into(),
            Basis::Word(w) => w.to_string(),
            Basis::Sum(c) => c.inner(true),
            Basis::Sized(r) => r.write(),
        };
        format!("{OPENS}{basis}, {})", self.sum.inner(true))
    }
    /// What it all goes by in the end, and the sums from there on, each of
    /// which goes by the one before.
    pub fn steps(self) -> (Basis, Vec<Calc>) {
        let mut all = vec![self.sum];
        let mut basis = self.basis;
        while let Basis::Sized(r) = basis {
            all.push(r.sum);
            basis = r.basis;
        }
        all.reverse();
        (basis, all)
    }
    /// The same where the basis is a length, but as a sum that goes by nothing.
    /// A share is only known later, and stays the basis.
    fn by_nothing(self) -> Option<Resized> {
        match self.basis {
            Basis::Sum(from) if !from.has(&|c| matches!(c, Calc::Num(_, "%"))) => {
                let sum = put_in(self.sum, &from)?;
                let basis = Basis::Any;
                Some(Resized { basis, sum })
            }
            _ => Some(self),
        }
    }
    /// The same with one sum. `None` where that would be too long.
    fn flat(self) -> Option<Resized> {
        let (basis, all) = self.steps();
        let mut all = all.into_iter();
        let mut sum = all.next()?;
        for c in all {
            sum = put_in(c, &sum)?;
        }
        Some(Resized { basis, sum })
    }
}
/// So that `size` can be told from the words that any sum may hold.
fn marked<'a>(t: &Tok<'a>) -> Tok<'a> {
    let mut t = t.clone();
    if t.t.is_ident("size") {
        t.t = Token::Ident(SIZE.into());
    }
    t
}
fn length(cur: &mut Cur) -> Option<Calc> {
    let (c, kind) = Calc::read_sum(cur, Some(Kind::Length))?;
    (kind == Kind::Length).then_some(c)
}
/// The sum with this for the basis in it.
fn put_in(sum: Calc, basis: &Calc) -> Option<Calc> {
    if sum.count(&is_basis) * basis.count(&|_| true) + sum.count(&|_| true) > LARGEST {
        return None;
    }
    Some(sum.each(&|c| match is_basis(&c) {
        true => basis.clone(),
        false => c,
    }))
}
/// What a sum comes to in pixels, given the size it goes by and what
/// percentages in it are shares of.
pub fn come_to(sum: &Calc, size: f64, whole: f64) -> f64 {
    let c = sum.clone().each(&|c| match c {
        Calc::Num(n, "%") => Calc::Num(n / 100.0 * whole, "px"),
        c if is_basis(&c) => Calc::Num(size, "px"),
        c => c,
    });
    match c.simplify() {
        Calc::Num(n, "px") if !n.is_nan() => n,
        _ => 0.0,
    }
}

// ---- Mixing ----

/// Whether what lies between two values of a property may be a size worked out
/// from another one.
pub fn may_be(name: &str) -> bool {
    let name = name.strip_prefix("min-").unwrap_or(name);
    let name = name.strip_prefix("max-").unwrap_or(name);
    let is_size = matches!(name, "width" | "height" | "block-size" | "inline-size");
    is_size || name == "flex-basis"
}
/// Whether a value is a word for a size that the layout finds.
pub fn is_word(t: &str) -> bool {
    ["auto", "content"].iter().chain(&WORDS).any(|w| *w == t)
}
/// A value as one that goes by a size.
fn as_resized(t: &str) -> Option<Resized> {
    if t.starts_with(OPENS) {
        return Resized::of(t)?.flat();
    }
    if is_word(t) {
        let sum = Calc::Far("size".into());
        let basis = Basis::Word(t.into());
        return Some(Resized { basis, sum });
    }
    let toks = value::tokens(t);
    let mut cur = Cur::new(&toks);
    let sum = length(&mut cur).filter(|_| cur.done())?;
    let basis = Basis::Any;
    Some(Resized { basis, sum })
}
/// Whether [`both`] has to be asked what lies between two sizes. `words` says
/// that a page wants words for sizes to be mixed with lengths.
pub fn is_for(a: &str, b: &str, words: impl FnOnce() -> bool) -> bool {
    let is_sized = |t: &str| t.starts_with(OPENS);
    is_sized(a) || is_sized(b) || ((is_word(a) || is_word(b)) && words())
}
/// What lies between two sizes of which one goes by what the layout finds, and
/// `None` if there is nothing.
pub fn both(a: &str, b: &str, op: Op) -> Option<String> {
    let (a, b) = (as_resized(a)?, as_resized(b)?);
    let [x, y] = op.weights();
    let mix = |a: Calc, b: Calc| {
        let part = |x: f64, c: Calc| Calc::Product(vec![Calc::Num(x, ""), c]);
        Calc::Sum(vec![part(x, a), part(y, b)]).simplify()
    };
    let is_sum = |r: &Resized| matches!(r.basis, Basis::Sum(_));
    let (a, b) = match is_sum(&a) == is_sum(&b) {
        true => (a, b),
        false => (a.by_nothing()?, b.by_nothing()?),
    };
    let (basis, sum) = match (a.basis, b.basis) {
        (a_basis, b_basis) if a_basis == b_basis => (a_basis, mix(a.sum, b.sum)),
        (Basis::Any, basis) | (basis, Basis::Any) => (basis, mix(a.sum, b.sum)),
        (Basis::Sum(from), Basis::Sum(to)) => match a.sum == b.sum {
            true => (Basis::Sum(mix(from, to)), a.sum),
            false => {
                let sum = mix(put_in(a.sum, &from)?, put_in(b.sum, &to)?);
                (Basis::Sum(mix(from, to)), sum)
            }
        },
        _ => return None,
    };
    Some(Resized { basis, sum }.write())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(t: &str) -> Option<String> {
        Resized::of(t).map(|r| r.write())
    }

    #[test]
    fn a_sum_may_go_by_any_basis_but_one_that_is_not_said() {
        let same = [
            "calc-size(auto, size)",
            "calc-size(any, 30% + 50px)",
            "calc-size(calc-size(min-content, 30px), 25em)",
            "calc-size(min(30px, 2em), sign(size) * size)",
        ];
        for t in same {
            assert_eq!(written(t).as_deref(), Some(t));
        }
        assert_eq!(
            written("calc-size(fit-content, 30px + size / 2)").as_deref(),
            Some("calc-size(fit-content, 30px + (0.5 * size))")
        );
        for t in [
            "calc-size(any, size)",
            "calc-size(none, size)",
            "calc-size(30px)",
            "calc-size(0, 1px)",
            "calc-size(auto, 0)",
            "calc-size(auto, calc-size(any, 1px))",
        ] {
            assert_eq!(written(t), None, "{t}");
        }
    }

    #[test]
    fn a_sum_comes_to_pixels_once_the_size_is_known() {
        let r = Resized::of("calc-size(auto, max(size, 10px) * 2 + 10%)").unwrap();
        assert_eq!(come_to(&r.sum, 30.0, 50.0), 65.0);
        assert_eq!(come_to(&r.sum, 3.0, 0.0), 20.0);
    }

    #[test]
    fn sizes_mix_where_they_go_by_the_same_or_by_none() {
        let mix = |a: &str, b: &str| {
            let out = both(a, b, Op::Mix(0.25))?;
            let r = Resized::of(&out)?;
            let n = come_to(&r.sum, 100.0, 40.0);
            Some((out[OPENS.len()..].split(',').next()?.to_string(), n))
        };
        let of = |b: &str, n: f64| Some((b.to_string(), n));
        assert_eq!(mix("auto", "calc-size(auto, size * 2)"), of("auto", 125.0));
        assert_eq!(mix("0px", "auto"), of("auto", 25.0));
        assert_eq!(mix("calc-size(auto, size)", "50%"), of("auto", 80.0));
        assert_eq!(mix("auto", "calc-size(min-content, size)"), None);
        assert_eq!(
            mix(
                "calc-size(calc-size(auto, size / 2), size * 2)",
                "calc-size(auto, size * 5)"
            ),
            of("auto", 200.0)
        );
        assert_eq!(mix("auto", "calc-size(20px, size * 2)"), of("auto", 85.0));
        // A basis with a share in it keeps that, as it is not known then.
        assert_eq!(
            both("calc-size(20%, size)", "calc-size(60%, size)", Op::Mix(0.5)).as_deref(),
            Some("calc-size(40%, size)")
        );
    }

    #[test]
    fn sums_that_double_again_and_again_are_not_mixed() {
        let mut t = "auto".to_string();
        for _ in 0..24 {
            t = format!("calc-size({t}, size / 2 + size / 2)");
        }
        assert_eq!(both(&t, "calc-size(auto, size)", Op::Mix(0.5)), None);
    }

    #[test]
    fn a_word_is_mixed_with_a_length_only_if_a_page_wants_that() {
        assert!(!is_for("auto", "0px", || false));
        assert!(is_for("auto", "0px", || true));
        assert!(is_for("auto", "calc-size(auto, 0px)", || false));
        assert!(!is_for("10px", "0px", || true));
    }
}
