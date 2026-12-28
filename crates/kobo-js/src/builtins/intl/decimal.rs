//! Exact decimal numbers, and rounding them the way the options ask.
//!
//! A double is taken as it prints, so that 1.005 with two digits becomes 1.01
//! although the double lies a little below. That is what readers expect and
//! what scripts have learned to rely on.

use super::{Options, Report};
use crate::number;
use crate::value::{Res, Value};
use crate::vm::Vm;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Class {
    Finite,
    Infinite,
    NotANumber,
}

/// `0.d1d2d3... * 10^point`, without zeros at either end.
#[derive(Clone, PartialEq, Debug)]
pub struct Decimal {
    pub class: Class,
    pub negative: bool,
    digits: Vec<u8>,
    point: i32,
}

/// The digits of a number as they are printed, without a sign.
#[derive(Clone, PartialEq, Debug)]
pub struct Shown {
    pub whole: String,
    pub fraction: String,
    pub negative: bool,
}
impl Shown {
    #[inline(never)]
    pub fn is_zero(&self) -> bool {
        !self
            .whole
            .bytes()
            .chain(self.fraction.bytes())
            .any(|b| b != b'0')
    }
}

impl Decimal {
    fn new(negative: bool, mut digits: Vec<u8>, mut point: i32) -> Decimal {
        let zeros = digits.iter().take_while(|&&d| d == 0).count();
        digits.drain(..zeros);
        point -= zeros as i32;
        while digits.last() == Some(&0) {
            digits.pop();
        }
        if digits.is_empty() {
            point = 0;
        }
        Decimal {
            class: Class::Finite,
            negative,
            digits,
            point,
        }
    }
    #[inline(never)]
    fn special(class: Class, negative: bool) -> Decimal {
        Decimal {
            class,
            negative,
            digits: Vec::new(),
            point: 0,
        }
    }

    #[inline(never)]
    pub fn from_f64(x: f64) -> Decimal {
        if x.is_nan() {
            return Decimal::special(Class::NotANumber, false);
        }
        let negative = x.is_sign_negative();
        if x.is_infinite() {
            return Decimal::special(Class::Infinite, negative);
        }
        let printed = number::to_exponential(x.abs(), None);
        let (mantissa, exponent) = printed.split_once('e').unwrap_or((&printed, "0"));
        let digits = mantissa
            .bytes()
            .filter(u8::is_ascii_digit)
            .map(|b| b - b'0');
        Decimal::new(
            negative,
            digits.collect(),
            exponent.parse().unwrap_or(0) + 1,
        )
    }

    /// Reads digits with an optional sign, point and exponent.
    #[inline(never)]
    pub fn parse(text: &str) -> Option<Decimal> {
        let (negative, text) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        if text == "Infinity" {
            return Some(Decimal::special(Class::Infinite, negative));
        }
        let (number, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        let plain = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let bare = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        if whole.len() + fraction.len() == 0
            || !plain(whole)
            || !plain(fraction)
            || bare.is_empty()
            || !plain(bare)
        {
            return None;
        }
        // An exponent past all sense means no end or nothing at all.
        let far = 1_000_000;
        let exponent = exponent
            .parse::<i32>()
            .unwrap_or(if exponent.starts_with('-') { -far } else { far });
        let digits = whole
            .bytes()
            .chain(fraction.bytes())
            .map(|b| b - b'0')
            .collect();
        let point = i32::try_from(whole.len())
            .ok()?
            .checked_add(exponent.clamp(-far, far))?;
        let x = Decimal::new(negative, digits, point);
        Some(match x.point {
            _ if x.is_zero() => x,
            ..=-20_000 => Decimal::new(negative, Vec::new(), 0),
            20_000.. if bare != "0" => Decimal::special(Class::Infinite, negative),
            _ => x,
        })
    }

    /// `ToIntlMathematicalValue`: strings and BigInts keep every digit.
    #[inline(never)]
    pub fn from_value(vm: &mut Vm, v: Value) -> Res<Decimal> {
        let v = if v.is_object() {
            vm.to_primitive(v, crate::vm::Hint::Number)?
        } else {
            v
        };
        if let Some(b) = v.as_bigint() {
            let text = vm.big(b).to_string_radix(10);
            return Ok(Decimal::parse(&text).unwrap_or(Decimal::special(Class::NotANumber, false)));
        }
        if let Some(s) = v.as_string() {
            let view = vm.heap.view(s);
            let (from, to) = number::trim(view, true, true);
            let text = view.slice(from, to).to_string_lossy();
            // A text too large or too small for a number is no end or nought.
            let near = vm.to_number(v)?;
            if near.is_finite() && near != 0.0 {
                if let Some(x) = Decimal::parse(&text) {
                    return Ok(x);
                }
            }
            return Ok(Decimal::from_f64(near));
        }
        Ok(Decimal::from_f64(vm.to_number(v)?))
    }

    #[inline(never)]
    pub fn is_zero(&self) -> bool {
        self.class == Class::Finite && self.digits.is_empty()
    }
    /// The power of ten of the first digit.
    #[inline(never)]
    pub fn magnitude(&self) -> i32 {
        if self.digits.is_empty() {
            0
        } else {
            self.point - 1
        }
    }
    /// The number times a power of ten.
    #[inline(never)]
    pub fn shifted(&self, by: i32) -> Decimal {
        let mut out = self.clone();
        if !out.digits.is_empty() {
            out.point += by;
        }
        out
    }

    /// Rounds to a multiple of `step * 10^at`.
    #[inline(never)]
    fn rounded(&self, at: i32, step: u32, mode: Mode) -> Decimal {
        let keep = self.point - at;
        let digit = |i: i32| {
            let i = usize::try_from(i).ok();
            i.and_then(|i| self.digits.get(i)).copied().unwrap_or(0)
        };
        if step == 1 && keep >= self.digits.len() as i32 {
            return self.clone();
        }
        // What is cut off, against one half.
        let first = digit(keep);
        let cut = if keep < 0 {
            &self.digits[..]
        } else {
            self.digits.get(keep as usize..).unwrap_or(&[])
        };
        let more = cut.iter().skip(usize::from(keep >= 0)).any(|&d| d != 0);
        let half = match (first, more) {
            _ if keep < 0 => i32::from(!cut.is_empty()),
            (0, false) => 0,
            (5, false) => 2,
            (0..=4, _) => 1,
            _ => 3,
        };
        // 0 nothing, 1 below a half, 2 a half, 3 above.
        let mut quotient = Vec::with_capacity(keep.max(0) as usize + 1);
        let mut rest = 0;
        for i in 0..keep {
            let n = rest * 10 + u32::from(digit(i));
            quotient.push((n / step) as u8);
            rest = n % step;
        }
        let part = match (i64::from(step) - 2 * i64::from(rest), half) {
            _ if rest == 0 && half == 0 => 0,
            (..=-1, _) | (0, 1..) => 3,
            (0, _) => 2,
            (1, half) => half.max(1),
            _ => 1,
        };
        let odd = quotient.last().is_some_and(|d| d % 2 == 1);
        let up = match (part, mode) {
            (0, _) | (_, Mode::Trunc) => false,
            (_, Mode::Expand) => true,
            (_, Mode::Ceil) => !self.negative,
            (_, Mode::Floor) => self.negative,
            (1, _) => false,
            (3, _) | (_, Mode::HalfExpand) => true,
            (_, Mode::HalfTrunc) => false,
            (_, Mode::HalfCeil) => !self.negative,
            (_, Mode::HalfFloor) => self.negative,
            (_, Mode::HalfEven) => odd,
        };
        if up {
            let mut i = quotient.len();
            loop {
                if i == 0 {
                    quotient.insert(0, 1);
                    break;
                }
                i -= 1;
                if quotient[i] == 9 {
                    quotient[i] = 0;
                } else {
                    quotient[i] += 1;
                    break;
                }
            }
        }
        // Back to the size it had.
        let mut carry = 0;
        for d in quotient.iter_mut().rev() {
            let n = u32::from(*d) * step + carry;
            *d = (n % 10) as u8;
            carry = n / 10;
        }
        while carry > 0 {
            quotient.insert(0, (carry % 10) as u8);
            carry /= 10;
        }
        let point = quotient.len() as i32 + at;
        Decimal::new(self.negative, quotient, point)
    }

    #[inline(never)]
    fn show(&self, least_whole: usize, least_fraction: usize) -> Shown {
        let at = |i: i32| {
            let i = usize::try_from(i).ok();
            let d = i.and_then(|i| self.digits.get(i)).copied().unwrap_or(0);
            char::from(b'0' + d)
        };
        let mut whole: String = (0..self.point).map(at).collect();
        if whole.len() < least_whole {
            whole.insert_str(0, &"0".repeat(least_whole - whole.len()));
        }
        // Below one the places before the first digit read as zeros.
        let mut fraction: String = (self.point..self.digits.len() as i32).map(at).collect();
        while fraction.len() < least_fraction {
            fraction.push('0');
        }
        Shown {
            whole,
            fraction,
            negative: self.negative,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    HalfExpand,
    HalfTrunc,
    HalfEven,
}
pub const MODES: [(&str, Mode); 9] = [
    ("ceil", Mode::Ceil),
    ("floor", Mode::Floor),
    ("expand", Mode::Expand),
    ("trunc", Mode::Trunc),
    ("halfCeil", Mode::HalfCeil),
    ("halfFloor", Mode::HalfFloor),
    ("halfExpand", Mode::HalfExpand),
    ("halfTrunc", Mode::HalfTrunc),
    ("halfEven", Mode::HalfEven),
];
const STEPS: [u32; 15] = [
    1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000,
];

/// What decides how many digits are shown.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rule {
    Fraction,
    Significant,
    /// Both, and the one that shows more or less of the number wins.
    More,
    Less,
}

#[derive(Clone, Debug)]
pub struct Digits {
    least_whole: usize,
    least_fraction: usize,
    most_fraction: usize,
    least_significant: usize,
    most_significant: usize,
    rule: Rule,
    step: u32,
    mode: &'static str,
    rounding: Mode,
    priority: &'static str,
    strip: bool,
}

impl Digits {
    #[inline(never)]
    pub fn fraction(least: usize, most: usize) -> Digits {
        Digits {
            least_whole: 1,
            least_fraction: least,
            most_fraction: most,
            least_significant: 1,
            most_significant: 21,
            rule: Rule::Fraction,
            step: 1,
            mode: "halfExpand",
            rounding: Mode::HalfExpand,
            priority: "auto",
            strip: false,
        }
    }

    /// The digits of a part of a time: cut off and not rounded.
    #[inline(never)]
    pub fn cut(least_whole: usize, least: usize, most: usize) -> Digits {
        Digits {
            least_whole,
            mode: "trunc",
            rounding: Mode::Trunc,
            ..Digits::fraction(least, most)
        }
    }

    /// `SetNumberFormatDigitOptions`. All options are read before any of them
    /// is judged together with another.
    #[inline(never)]
    pub fn read(
        vm: &mut Vm,
        options: &Options,
        least_usual: usize,
        most_usual: usize,
        compact: bool,
    ) -> Res<Digits> {
        let least_whole = options
            .number(vm, "minimumIntegerDigits", 1, 21)?
            .unwrap_or(1);
        let least_fraction = options.get(vm, "minimumFractionDigits")?;
        let most_fraction = options.get(vm, "maximumFractionDigits")?;
        let least_significant = options.get(vm, "minimumSignificantDigits")?;
        let most_significant = options.get(vm, "maximumSignificantDigits")?;
        let mark = vm.mark();
        for v in [
            least_fraction,
            most_fraction,
            least_significant,
            most_significant,
        ] {
            vm.root(v);
        }
        let step = options
            .number(vm, "roundingIncrement", 1, 5000)?
            .unwrap_or(1) as u32;
        if !STEPS.contains(&step) {
            return Err(vm.range_error("roundingIncrement value is out of range"));
        }
        let names = MODES.map(|m| m.0);
        let mode = options.choice(vm, "roundingMode", &names, "halfExpand")?;
        let priorities = ["auto", "morePrecision", "lessPrecision"];
        let priority = options.choice(vm, "roundingPriority", &priorities, "auto")?;
        let zeros = ["auto", "stripIfInteger"];
        let strip = options.choice(vm, "trailingZeroDisplay", &zeros, "auto")? != "auto";
        let most_usual = if step == 1 { most_usual } else { least_usual };

        let by_size = !least_significant.is_undefined() || !most_significant.is_undefined();
        let by_place = !least_fraction.is_undefined() || !most_fraction.is_undefined();
        let auto = priority == "auto";
        let needs_size = !auto || by_size;
        let needs_place = !auto || !(by_size || !by_place && compact);
        let mut out = Digits {
            least_whole,
            step,
            mode,
            rounding: MODES
                .iter()
                .find(|m| m.0 == mode)
                .map_or(Mode::HalfExpand, |m| m.1),
            priority,
            strip,
            ..Digits::fraction(0, 0)
        };
        if needs_size && by_size {
            let name = "minimumSignificantDigits";
            out.least_significant =
                super::in_range(vm, name, least_significant, 1, 21)?.unwrap_or(1);
            let name = "maximumSignificantDigits";
            let least = out.least_significant;
            out.most_significant =
                super::in_range(vm, name, most_significant, least, 21)?.unwrap_or(21);
        }
        if needs_place {
            let least = super::in_range(vm, "minimumFractionDigits", least_fraction, 0, 100)?;
            let most = super::in_range(vm, "maximumFractionDigits", most_fraction, 0, 100)?;
            (out.least_fraction, out.most_fraction) = match (least, most) {
                (None, None) => (least_usual, most_usual),
                (None, Some(most)) => (least_usual.min(most), most),
                (Some(least), None) => (least, most_usual.max(least)),
                (Some(least), Some(most)) if least <= most => (least, most),
                _ => return Err(vm.range_error("maximumFractionDigits value is out of range")),
            };
        }
        vm.release(mark);
        out.rule = match priority {
            "morePrecision" => Rule::More,
            "lessPrecision" => Rule::Less,
            _ if by_size => Rule::Significant,
            _ if needs_place => Rule::Fraction,
            _ => {
                // A compact number shows two digits when it is short.
                out.most_significant = 2;
                out.priority = "morePrecision";
                Rule::More
            }
        };
        if step != 1 {
            if out.rule != Rule::Fraction {
                return Err(vm.type_error("roundingIncrement only works with fraction digits"));
            }
            if out.least_fraction != out.most_fraction {
                return Err(vm.range_error(
                    "roundingIncrement needs the same least and most fraction digits",
                ));
            }
        }
        Ok(out)
    }

    /// `FormatNumericToString`
    #[inline(never)]
    pub fn show(&self, x: &Decimal) -> Shown {
        let by_place = || {
            let r = x.rounded(-(self.most_fraction as i32), self.step, self.rounding);
            (-(self.most_fraction as i32), self.least_fraction, r)
        };
        let by_size = || {
            let at = x.magnitude() + 1 - self.most_significant as i32;
            let r = x.rounded(at, 1, self.rounding);
            let least = self.least_significant as i32 - 1 - r.magnitude();
            // Rounding up can add a digit in front, and one less is cut then.
            (
                r.magnitude() + 1 - self.most_significant as i32,
                least.max(0) as usize,
                r,
            )
        };
        let (_, least, r) = match self.rule {
            Rule::Fraction => by_place(),
            Rule::Significant => by_size(),
            Rule::More | Rule::Less => {
                let (size, place) = (by_size(), by_place());
                if (size.0 <= place.0) == (self.rule == Rule::More) {
                    size
                } else {
                    place
                }
            }
        };
        let mut shown = r.show(self.least_whole, least);
        if self.strip && shown.fraction.bytes().all(|b| b == b'0') {
            shown.fraction.clear();
        }
        shown
    }

    #[inline(never)]
    pub fn report_sizes(&self, vm: &mut Vm, out: &mut Report) {
        out.number(vm, "minimumIntegerDigits", self.least_whole);
        if self.rule != Rule::Significant {
            out.number(vm, "minimumFractionDigits", self.least_fraction);
            out.number(vm, "maximumFractionDigits", self.most_fraction);
        }
        if self.rule != Rule::Fraction {
            out.number(vm, "minimumSignificantDigits", self.least_significant);
            out.number(vm, "maximumSignificantDigits", self.most_significant);
        }
    }
    #[inline(never)]
    pub fn report_rounding(&self, vm: &mut Vm, out: &mut Report) {
        out.number(vm, "roundingIncrement", self.step as usize);
        out.text(vm, "roundingMode", self.mode);
        out.text(vm, "roundingPriority", self.priority);
        let zeros = if self.strip { "stripIfInteger" } else { "auto" };
        out.text(vm, "trailingZeroDisplay", zeros);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(x: f64, d: &Digits) -> String {
        let s = d.show(&Decimal::from_f64(x));
        format!("{}|{}", s.whole, s.fraction)
    }

    #[test]
    fn numbers_are_rounded_as_they_print() {
        assert_eq!(show(1.005, &Digits::fraction(2, 2)), "1|01");
        assert_eq!(show(0.0, &Digits::fraction(2, 2)), "0|00");
        assert_eq!(show(999.999, &Digits::fraction(0, 2)), "1000|");
        assert_eq!(show(0.0004, &Digits::fraction(0, 3)), "0|");
        assert_eq!(show(0.05, &Digits::fraction(0, 1)), "0|1");
        assert_eq!(show(0.005, &Digits::fraction(0, 1)), "0|");
        assert_eq!(show(0.0123, &Digits::fraction(0, 6)), "0|0123");
        assert_eq!(show(1234.5678, &Digits::fraction(0, 3)), "1234|568");
        assert_eq!(
            show(1e21, &Digits::fraction(0, 3)),
            "1000000000000000000000|"
        );
    }

    #[test]
    fn significant_digits_reach_across_the_point() {
        let mut d = Digits::fraction(0, 0);
        d.rule = Rule::Significant;
        (d.least_significant, d.most_significant) = (3, 5);
        assert_eq!(show(1.0, &d), "1|00");
        assert_eq!(show(123_456.0, &d), "123460|");
        assert_eq!(show(0.001, &d), "0|00100");
        assert_eq!(show(99_999.9, &d), "100000|");
        assert_eq!(show(0.0, &d), "0|00");
    }

    #[test]
    fn every_way_of_rounding_treats_a_half_its_own_way() {
        let results = [
            (Mode::Ceil, "3", "-2"),
            (Mode::Floor, "2", "-3"),
            (Mode::Expand, "3", "-3"),
            (Mode::Trunc, "2", "-2"),
            (Mode::HalfCeil, "3", "-2"),
            (Mode::HalfFloor, "2", "-3"),
            (Mode::HalfExpand, "3", "-3"),
            (Mode::HalfTrunc, "2", "-2"),
            (Mode::HalfEven, "2", "-2"),
        ];
        for (mode, up, down) in results {
            let mut d = Digits::fraction(0, 0);
            d.rounding = mode;
            assert_eq!(d.show(&Decimal::from_f64(2.5)).whole, up, "{mode:?}");
            assert_eq!(
                d.show(&Decimal::from_f64(-2.5)).whole,
                down[1..],
                "{mode:?}"
            );
        }
    }

    #[test]
    fn steps_round_to_their_multiples() {
        let mut d = Digits::fraction(2, 2);
        d.step = 5;
        assert_eq!(show(1.02, &d), "1|00");
        assert_eq!(show(1.03, &d), "1|05");
        assert_eq!(show(1.025, &d), "1|05");
        assert_eq!(show(1.99, &d), "2|00");
        d.step = 2500;
        assert_eq!(show(12.4, &d), "0|00");
        assert_eq!(show(12.5, &d), "25|00");
        assert_eq!(show(40.0, &d), "50|00");
    }

    #[test]
    fn long_text_keeps_every_digit() {
        let x = Decimal::parse("-12345678901234567890.123456789").expect("a number");
        let s = Digits::fraction(0, 20).show(&x);
        assert_eq!(
            (s.whole.as_str(), s.negative),
            ("12345678901234567890", true)
        );
        assert_eq!(s.fraction, "123456789");
        assert_eq!(Decimal::parse("1e"), None);
        assert_eq!(Decimal::parse("."), None);
        assert_eq!(
            Decimal::parse("1e99999").map(|x| x.class),
            Some(Class::Infinite)
        );
    }
}
