//! Numbers to text, text to numbers, and the arithmetic whose rules differ
//! from what the hardware or the system library gives.
//!
//! The readers this runs on have no quick 64-bit division, so the common cases
//! (small integers in, small integers out) stay within 32 bits.

use crate::atom::View;
use std::fmt::Write;

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const TWO_POW_52: f64 = 4_503_599_627_370_496.0;
const TWO_POW_28: f64 = 268_435_456.0;

// ---------------------------------------------------------------------------
// Numbers to text
// ---------------------------------------------------------------------------

/// Formatting target on the stack, so that printing a number allocates only
/// the string it returns.
struct Scratch<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Scratch<N> {
    fn new() -> Self {
        Scratch {
            bytes: [0; N],
            len: 0,
        }
    }
    fn text(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl<const N: usize> Write for Scratch<N> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.len + s.len();
        let Some(room) = self.bytes.get_mut(self.len..end) else {
            return Err(std::fmt::Error);
        };
        room.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// Decimal digits with the exponent of the first one: 1234.5 is "12345", 3.
struct Decimal {
    /// Holds 101 asked-for digits plus the extra one used for rounding.
    digits: [u8; 104],
    len: usize,
    exp: i32,
}

impl Decimal {
    /// Reads what the `e` format wrote: `d.ddde-dd`.
    fn read(text: &[u8]) -> Decimal {
        let mut out = Decimal {
            digits: [b'0'; 104],
            len: 0,
            exp: 0,
        };
        let mut at = 0;
        while at < text.len() && text[at] != b'e' {
            if text[at] != b'.' {
                out.digits[out.len] = text[at];
                out.len += 1;
            }
            at += 1;
        }
        let mut negative = false;
        for &b in text.get(at + 1..).unwrap_or(&[]) {
            if b == b'-' {
                negative = true;
            } else {
                out.exp = out.exp * 10 + i32::from(b - b'0');
            }
        }
        if negative {
            out.exp = -out.exp;
        }
        out
    }

    /// The fewest digits that still read back as `x`.
    fn shortest(x: f64) -> Decimal {
        let mut buf = Scratch::<32>::new();
        // 17 digits, a point and an exponent always fit.
        let _ = write!(buf, "{x:e}");
        let mut out = Decimal::read(buf.text());
        // Two candidates can be equally near; the even one is wanted, and the
        // formatter does not promise that. It takes 15 digits to be inexact.
        if out.len >= 15 && out.digits[out.len - 1] & 1 == 1 {
            out.prefer_even(x);
        }
        out
    }

    fn prefer_even(&mut self, x: f64) {
        if !is_multiple_of_ten_to(x, self.exp - self.len as i32) {
            return;
        }
        let len = self.len;
        let mut buf = Scratch::<32>::new();
        let _ = write!(buf, "{x:.len$e}");
        let exact = Decimal::read(buf.text());
        // Below this one lies the exact value, half a step away or less.
        if exact.digits[len] == b'5' && exact.digits[len - 1] < self.digits[len - 1] {
            let mut even = Scratch::<32>::new();
            self.digits[len - 1] -= 1;
            let _ = write!(even, "{}e{}", self.text(), self.exp + 1 - len as i32);
            if ascii(even.text()).parse() != Ok(x) {
                self.digits[len - 1] += 1;
            }
        }
    }

    /// `count` digits of `x` rounded from its exact value, with an exact half
    /// going up. The standard formatter sends halves to the even digit, so a
    /// half is looked for with one digit more than asked.
    fn rounded(x: f64, count: usize) -> Decimal {
        let mut buf = Scratch::<128>::new();
        let _ = write!(buf, "{x:.count$e}");
        let mut out = Decimal::read(buf.text());
        let last = out.digits[count];
        out.len = count;
        if last < b'5' {
            return out;
        }
        if last > b'5' || is_multiple_of_ten_to(x, out.exp - count as i32) {
            out.increment();
            return out;
        }
        // The five may itself be the result of rounding: ask again.
        let mut buf = Scratch::<128>::new();
        let _ = write!(buf, "{x:.*e}", count - 1);
        Decimal::read(buf.text())
    }

    /// One more in the last place.
    fn increment(&mut self) {
        for at in (0..self.len).rev() {
            if self.digits[at] < b'9' {
                self.digits[at] += 1;
                return;
            }
            self.digits[at] = b'0';
        }
        self.digits[0] = b'1';
        self.exp += 1;
    }

    fn text(&self) -> &str {
        ascii(&self.digits[..self.len])
    }

    /// The `1.5e+7` form.
    fn push_exponential(&self, out: &mut String) {
        out.push_str(ascii(&self.digits[..1]));
        if self.len > 1 {
            out.push('.');
            out.push_str(ascii(&self.digits[1..self.len]));
        }
        out.push('e');
        out.push(if self.exp < 0 { '-' } else { '+' });
        let mut buf = [0; 12];
        out.push_str(write_int(self.exp.abs(), &mut buf));
    }

    /// The plain form, without an exponent.
    fn push_plain(&self, out: &mut String) {
        let digits = self.text();
        let point = self.exp + 1;
        if point <= 0 {
            out.push_str("0.");
            push_zeros(out, -point as usize);
            out.push_str(digits);
        } else if point as usize >= self.len {
            out.push_str(digits);
            push_zeros(out, point as usize - self.len);
        } else {
            out.push_str(&digits[..point as usize]);
            out.push('.');
            out.push_str(&digits[point as usize..]);
        }
    }
}

/// Every caller passes digits and letters it has just written.
fn ascii(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or("")
}

fn push_zeros(out: &mut String, count: usize) {
    for _ in 0..count {
        out.push('0');
    }
}

/// `x` as an odd number times a power of two. `x` is finite and above zero.
fn odd_part(x: f64) -> (u64, i32) {
    let bits = x.to_bits();
    let biased = ((bits >> 52) & 0x7FF) as i32;
    let fraction = bits & ((1 << 52) - 1);
    let (m, e) = if biased == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1 << 52), biased - 1075)
    };
    let zeros = m.trailing_zeros();
    (m >> zeros, e + zeros as i32)
}

/// Whether `x / 10^power` is a whole number, exactly.
fn is_multiple_of_ten_to(x: f64, power: i32) -> bool {
    let (mut m, e) = odd_part(x);
    if e < power {
        return false;
    }
    // 5^23 is above 2^53, so a larger power cannot divide.
    if power > 22 {
        return false;
    }
    for _ in 0..power.max(0) {
        if m % 5 != 0 {
            return false;
        }
        m /= 5;
    }
    true
}

/// Writes an integer at the end of `buf` and returns the part used.
pub fn write_int(n: i32, buf: &mut [u8; 12]) -> &str {
    const PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839\
4041424344454647484950515253545556575859606162636465666768697071727374757677787980818283848586878889\
90919293949596979899";
    let mut rest = n.unsigned_abs();
    let mut at = buf.len();
    while rest >= 100 {
        let pair = (rest % 100) as usize * 2;
        rest /= 100;
        at -= 2;
        buf[at] = PAIRS[pair];
        buf[at + 1] = PAIRS[pair + 1];
    }
    if rest >= 10 {
        let pair = rest as usize * 2;
        at -= 2;
        buf[at] = PAIRS[pair];
        buf[at + 1] = PAIRS[pair + 1];
    } else {
        at -= 1;
        buf[at] = b'0' + rest as u8;
    }
    if n < 0 {
        at -= 1;
        buf[at] = b'-';
    }
    ascii(&buf[at..])
}

pub fn int_to_string(n: i32) -> String {
    write_int(n, &mut [0; 12]).to_owned()
}

/// `Number::toString` in base ten.
pub fn to_string(x: f64) -> String {
    let mut out = String::new();
    push_number(&mut out, x);
    out
}

/// Appends what [`to_string`] returns, for callers building longer text.
pub fn push_number(out: &mut String, x: f64) {
    let whole = x as i32;
    if f64::from(whole) == x {
        out.push_str(write_int(whole, &mut [0; 12]));
        return;
    }
    if let Some(word) = not_finite(x) {
        out.push_str(word);
        return;
    }
    out.reserve(24);
    if x < 0.0 {
        out.push('-');
    }
    let d = Decimal::shortest(x.abs());
    if (-6..21).contains(&d.exp) {
        d.push_plain(out);
    } else {
        d.push_exponential(out);
    }
}

fn not_finite(x: f64) -> Option<&'static str> {
    if x.is_finite() {
        None
    } else if x.is_nan() {
        Some("NaN")
    } else if x > 0.0 {
        Some("Infinity")
    } else {
        Some("-Infinity")
    }
}

/// `Number.prototype.toString(radix)`. The language leaves the number of
/// fraction digits open; this stops at the first digit where the text can only
/// mean `x`, working in doubles, which is what scripts have come to expect
/// down to the last digit. Large integers likewise fill with zeros the places
/// a double says nothing about.
pub fn to_radix(x: f64, radix: u32) -> String {
    if radix == 10 {
        return to_string(x);
    }
    if let Some(word) = not_finite(x) {
        return word.to_owned();
    }
    debug_assert!((2..=36).contains(&radix));
    let value = x.abs();
    if value < 4_294_967_296.0 && f64::from(value as u32) == value {
        return whole_to_radix(value as u32, radix, x < 0.0);
    }
    let base = f64::from(radix);
    let mut whole = value.floor();
    let mut rest = value - whole;
    let mut fraction: Vec<u8> = Vec::new();
    // Half the distance to the next double: digits below this are noise.
    let next = f64::from_bits(value.to_bits() + 1);
    let mut noise = (0.5 * (next - value)).max(f64::from_bits(1));
    if rest >= noise {
        loop {
            rest *= base;
            noise *= base;
            let digit = rest as u8;
            fraction.push(digit);
            rest -= f64::from(digit);
            let rounds_up = rest > 0.5 || (rest == 0.5 && digit & 1 == 1);
            if rounds_up && rest + noise > 1.0 {
                // Carry through any run of highest digits, up to the point.
                loop {
                    match fraction.pop() {
                        None => {
                            whole += 1.0;
                            break;
                        }
                        Some(d) if u32::from(d) + 1 < radix => {
                            fraction.push(d + 1);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                break;
            }
            if rest < noise {
                break;
            }
        }
    }
    // Written backwards: the whole part comes out lowest digit first.
    let mut reversed: Vec<u8> = Vec::new();
    while whole / base >= 2.0 * TWO_POW_52 {
        whole /= base;
        reversed.push(0);
    }
    loop {
        let digit = whole % base;
        reversed.push(digit as u8);
        whole = (whole - digit) / base;
        if whole <= 0.0 {
            break;
        }
    }
    let mut out = String::with_capacity(reversed.len() + fraction.len() + 2);
    if x < 0.0 {
        out.push('-');
    }
    out.extend(
        reversed
            .iter()
            .rev()
            .map(|&d| char::from(DIGITS[usize::from(d)])),
    );
    if !fraction.is_empty() {
        out.push('.');
        out.extend(fraction.iter().map(|&d| char::from(DIGITS[usize::from(d)])));
    }
    out
}

fn whole_to_radix(mut n: u32, radix: u32, negative: bool) -> String {
    let mut buf = [0_u8; 33];
    let mut at = buf.len();
    loop {
        at -= 1;
        if radix.is_power_of_two() {
            buf[at] = DIGITS[(n & (radix - 1)) as usize];
            n >>= radix.trailing_zeros();
        } else {
            buf[at] = DIGITS[(n % radix) as usize];
            n /= radix;
        }
        if n == 0 {
            break;
        }
    }
    if negative {
        at -= 1;
        buf[at] = b'-';
    }
    ascii(&buf[at..]).to_owned()
}

/// `Number.prototype.toFixed`. The caller has checked that `digits` is at most
/// 100. From 1e21 up, and for what is not finite, the answer is `to_string`'s.
pub fn to_fixed(x: f64, digits: usize) -> String {
    let value = x.abs();
    if x.is_nan() || value >= 1e21 {
        return to_string(x);
    }
    let mut out = String::with_capacity(digits + 24);
    if x < 0.0 {
        out.push('-');
    }
    let start = out.len();
    if digits == 0 {
        // Adding a half first could itself round, so the half is compared.
        let mut whole = value.trunc();
        if value - whole >= 0.5 {
            whole += 1.0;
        }
        let _ = write!(out, "{whole:.0}");
        return out;
    }
    let more = digits + 1;
    let _ = write!(out, "{value:.more$}");
    match out.pop() {
        Some('0'..='4') => return out,
        Some('5') if value == 0.0 || !is_multiple_of_ten_to(value, -(more as i32)) => {
            // Rounded to a five, from either side: ask again.
            out.truncate(start);
            let _ = write!(out, "{value:.digits$}");
            return out;
        }
        _ => {}
    }
    // Up by one in the last place.
    let mut bytes = std::mem::take(&mut out).into_bytes();
    let mut carried = true;
    for b in bytes[start..].iter_mut().rev() {
        match *b {
            b'.' => {}
            b'9' => *b = b'0',
            _ => {
                *b += 1;
                carried = false;
                break;
            }
        }
    }
    if carried {
        bytes.insert(start, b'1');
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// `Number.prototype.toExponential`; `None` asks for as many digits as needed.
/// The caller has checked that `digits` is at most 100.
pub fn to_exponential(x: f64, digits: Option<usize>) -> String {
    if let Some(word) = not_finite(x) {
        return word.to_owned();
    }
    let mut out = String::with_capacity(digits.unwrap_or(17) + 8);
    if x < 0.0 {
        out.push('-');
    }
    decimal_with(x.abs(), digits.map(|d| d + 1)).push_exponential(&mut out);
    out
}

/// `Number.prototype.toPrecision`. The caller has checked 1..=100.
pub fn to_precision(x: f64, precision: usize) -> String {
    if let Some(word) = not_finite(x) {
        return word.to_owned();
    }
    let mut out = String::with_capacity(precision + 8);
    if x < 0.0 {
        out.push('-');
    }
    let d = decimal_with(x.abs(), Some(precision));
    if d.exp < -6 || d.exp >= precision as i32 {
        d.push_exponential(&mut out);
    } else {
        d.push_plain(&mut out);
    }
    out
}

fn decimal_with(value: f64, digits: Option<usize>) -> Decimal {
    match digits {
        _ if value == 0.0 => Decimal {
            digits: [b'0'; 104],
            len: digits.unwrap_or(1),
            exp: 0,
        },
        None => Decimal::shortest(value),
        Some(count) => Decimal::rounded(value, count),
    }
}

// ---------------------------------------------------------------------------
// Text to numbers
// ---------------------------------------------------------------------------

/// WhiteSpace or LineTerminator.
#[inline]
pub fn is_space(unit: u16) -> bool {
    match unit {
        9..=13 | 32 | 0xA0 => true,
        0..=0x167F => false,
        0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF => true,
        _ => false,
    }
}

/// The range left after dropping space from the chosen ends.
pub fn trim(s: View<'_>, start: bool, end: bool) -> (usize, usize) {
    let mut from = 0;
    let mut to = s.len();
    if start {
        while from < to && is_space(s.at(from)) {
            from += 1;
        }
    }
    if end {
        while to > from && is_space(s.at(to - 1)) {
            to -= 1;
        }
    }
    (from, to)
}

/// The value of a digit in bases up to 36; anything else is 255.
#[inline]
pub(crate) fn digit_value(unit: u16) -> u8 {
    match unit {
        0x30..=0x39 => unit as u8 - b'0',
        0x41..=0x5A => unit as u8 - b'A' + 10,
        0x61..=0x7A => unit as u8 - b'a' + 10,
        _ => 255,
    }
}

/// Runs `read` on the text as bytes. A unit that does not fit becomes 0xFF,
/// which no number contains.
fn with_bytes<T>(s: View<'_>, read: impl FnOnce(&[u8]) -> T) -> T {
    match s {
        View::Latin1(bytes) => read(bytes),
        View::Wide(units) => {
            let narrow = |u: u16| u8::try_from(u).unwrap_or(0xFF);
            let mut small = [0_u8; 32];
            if units.len() <= small.len() {
                for (to, &from) in small.iter_mut().zip(units) {
                    *to = narrow(from);
                }
                read(&small[..units.len()])
            } else {
                read(&units.iter().map(|&u| narrow(u)).collect::<Vec<u8>>())
            }
        }
    }
}

/// How much of `text` is an unsigned decimal literal: `1`, `1.`, `.5`, `1e3`.
/// Zero when it does not begin with one.
fn decimal_prefix(text: &[u8]) -> usize {
    let run = |from: usize| {
        text[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = run(0);
    let mut end = whole;
    if text.get(end) == Some(&b'.') {
        let fraction = run(end + 1);
        if whole + fraction == 0 {
            return 0;
        }
        end += 1 + fraction;
    } else if whole == 0 {
        return 0;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(text.get(end + 1), Some(b'+' | b'-')));
        let digits = if end + 1 + sign <= text.len() {
            run(end + 1 + sign)
        } else {
            0
        };
        if digits > 0 {
            end += 1 + sign + digits;
        }
    }
    end
}

/// The value of text [`decimal_prefix`] accepted whole.
fn decimal_value(text: &[u8]) -> f64 {
    if text.len() <= 9 && text.iter().all(u8::is_ascii_digit) {
        return f64::from(
            text.iter()
                .fold(0_u32, |n, &b| n * 10 + u32::from(b - b'0')),
        );
    }
    if text.len() > 10_000 {
        return long_decimal_value(text);
    }
    ascii(text).parse().unwrap_or(f64::NAN)
}

/// The standard parser clips exponents, which is only wrong when the digits
/// themselves run on long enough to bring the value back into range. Here the
/// digits are cut to what can matter and the exponent is worked out in full.
fn long_decimal_value(text: &[u8]) -> f64 {
    let split = text
        .iter()
        .position(|b| matches!(b, b'e' | b'E'))
        .unwrap_or(text.len());
    let mut exponent = 0_i64;
    let tail = text.get(split + 1..).unwrap_or(&[]);
    for b in tail.iter().filter(|b| b.is_ascii_digit()) {
        exponent = exponent
            .saturating_mul(10)
            .saturating_add(i64::from(b - b'0'));
    }
    // Far beyond any text's length, and safe to add to.
    exponent = exponent.min(1 << 60);
    if tail.first() == Some(&b'-') {
        exponent = -exponent;
    }
    // No double needs more than 767 digits; one more records "and then some".
    const KEEP: usize = 800;
    let mut kept = String::with_capacity(KEEP + 32);
    let mut after_point = false;
    let mut dropped = false;
    for &b in &text[..split] {
        if b == b'.' {
            after_point = true;
            continue;
        }
        if kept.len() < KEEP {
            if b != b'0' || !kept.is_empty() {
                kept.push(char::from(b));
            }
            exponent -= i64::from(after_point);
        } else {
            dropped |= b != b'0';
            exponent += i64::from(!after_point);
        }
    }
    if kept.is_empty() {
        return 0.0;
    }
    if dropped {
        kept.push('1');
        exponent -= 1;
    }
    let _ = write!(kept, "e{}", exponent.clamp(-9999, 9999));
    kept.parse().unwrap_or(f64::NAN)
}

/// Digits of a base that is a power of two, rounded once to the nearest double.
fn power_of_two_value(digits: impl Iterator<Item = u8>, bits: u32) -> f64 {
    let mut top = 0_u64;
    let mut below = 0_usize;
    let mut rest = false;
    for d in digits {
        if top >> (64 - bits) == 0 {
            top = (top << bits) | u64::from(d);
        } else {
            below += bits as usize;
            rest |= d != 0;
        }
    }
    // Once digits are left out `top` has at least 60 bits, so the lowest one
    // lies far below the rounding point and can stand for all of them.
    let value = (top | u64::from(rest)) as f64;
    if below == 0 {
        value
    } else if below > 1023 {
        f64::INFINITY
    } else {
        value * f64::from_bits((1023 + below as u64) << 52)
    }
}

/// The digits after `0x`, `0o` or `0b`: base bits and where they start.
pub(crate) fn radix_prefix(first: u16, second: u16) -> Option<u32> {
    if first != u16::from(b'0') {
        return None;
    }
    match second as u8 {
        _ if second > 127 => None,
        b'x' | b'X' => Some(4),
        b'o' | b'O' => Some(3),
        b'b' | b'B' => Some(1),
        _ => None,
    }
}

/// StringToNumber.
pub fn string_to_number(s: View<'_>) -> f64 {
    let (from, to) = trim(s, true, true);
    if from == to {
        return 0.0;
    }
    with_bytes(s.slice(from, to), |text| {
        if text.len() > 1 {
            if let Some(bits) = radix_prefix(u16::from(text[0]), u16::from(text[1])) {
                let digits = &text[2..];
                let fine = |&b: &u8| digit_value(u16::from(b)) < 1 << bits;
                if digits.is_empty() || !digits.iter().all(fine) {
                    return f64::NAN;
                }
                return power_of_two_value(digits.iter().map(|&b| digit_value(u16::from(b))), bits);
            }
        }
        let (negative, text) = split_sign(text);
        let value = if text == b"Infinity" {
            f64::INFINITY
        } else if !text.is_empty() && decimal_prefix(text) == text.len() {
            decimal_value(text)
        } else {
            return f64::NAN;
        };
        if negative {
            -value
        } else {
            value
        }
    })
}

fn split_sign(text: &[u8]) -> (bool, &[u8]) {
    match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    }
}

/// The global `parseFloat`: the longest number the text starts with.
pub fn parse_float(s: View<'_>) -> f64 {
    let (from, to) = trim(s, true, false);
    with_bytes(s.slice(from, to), |text| {
        let (negative, text) = split_sign(text);
        let value = if text.starts_with(b"Infinity") {
            f64::INFINITY
        } else {
            match decimal_prefix(text) {
                0 => return f64::NAN,
                len => decimal_value(&text[..len]),
            }
        };
        if negative {
            -value
        } else {
            value
        }
    })
}

/// The global `parseInt`; `radix` is the second argument after ToInt32. Exact
/// rounding for base ten and the powers of two; the other bases round once per
/// group of digits, as the language allows, and are exact up to 2^53.
pub fn parse_int(s: View<'_>, radix: i32) -> f64 {
    let (mut from, to) = trim(s, true, false);
    let mut negative = false;
    if from < to && matches!(s.at(from), 0x2B | 0x2D) {
        negative = s.at(from) == 0x2D;
        from += 1;
    }
    let mut radix = match radix {
        0 => 0,
        2..=36 => radix as u32,
        _ => return f64::NAN,
    };
    if matches!(radix, 0 | 16)
        && to - from >= 2
        && radix_prefix(s.at(from), s.at(from + 1)) == Some(4)
    {
        from += 2;
        radix = 16;
    }
    if radix == 0 {
        radix = 10;
    }
    let mut end = from;
    while end < to && u32::from(digit_value(s.at(end))) < radix {
        end += 1;
    }
    if end == from {
        return f64::NAN;
    }
    let digits = s.slice(from, end);
    let value = if radix == 10 {
        with_bytes(digits, decimal_value)
    } else if radix.is_power_of_two() {
        power_of_two_value(digits.units().map(digit_value), radix.trailing_zeros())
    } else {
        grouped_value(digits, radix)
    };
    if negative {
        -value
    } else {
        value
    }
}

fn grouped_value(digits: View<'_>, radix: u32) -> f64 {
    let mut value = 0.0_f64;
    let mut group = 0_u32;
    let mut scale = 1_u32;
    // Leading zeros are left out so that they cannot shift the groups.
    for unit in digits.units().skip_while(|&u| u == 0x30) {
        if scale * radix > u32::MAX / 36 {
            value = value * f64::from(scale) + f64::from(group);
            group = 0;
            scale = 1;
        }
        group = group * radix + u32::from(digit_value(unit));
        scale *= radix;
    }
    value * f64::from(scale) + f64::from(group)
}

// ---------------------------------------------------------------------------
// Conversions between number types
// ---------------------------------------------------------------------------

/// ToInt32.
#[inline]
pub fn to_int32(x: f64) -> i32 {
    let near = x as i32;
    if f64::from(near) == x {
        near
    } else {
        wrap_int32(x)
    }
}

/// ToInt32 of a number of ordinary size, without looking at its bits. Nothing
/// for one so large that its low bits are not simply those of the whole part.
#[inline(always)]
pub fn quick_int32(x: f64) -> Option<i32> {
    // The conversion to 64 bits is one instruction only on wide machines.
    #[cfg(target_pointer_width = "64")]
    {
        let n = x as i64;
        (n != i64::MAX && n != i64::MIN).then_some(n as i32)
    }
    #[cfg(not(target_pointer_width = "64"))]
    {
        let n = x as i32;
        if n != i32::MAX && n != i32::MIN {
            Some(n)
        } else if (0.0..4_294_967_296.0).contains(&x) {
            Some(x as u32 as i32)
        } else {
            Some(to_int32(x))
        }
    }
}

/// ToUint32.
#[inline]
pub fn to_uint32(x: f64) -> u32 {
    to_int32(x) as u32
}

/// The low 32 bits of the whole part, taken from the double's own bits so that
/// no 64-bit division is needed.
fn wrap_int32(x: f64) -> i32 {
    let bits = x.to_bits();
    let shift = ((bits >> 52) & 0x7FF) as i32 - 1075;
    let fraction = bits & ((1 << 52) - 1) | (1 << 52);
    let low = match shift {
        -52..=-1 => (fraction >> -shift) as u32,
        0..=31 => (fraction << shift) as u32,
        // Below one, or a multiple of 2^32, or not finite.
        _ => 0,
    };
    if x < 0.0 {
        low.wrapping_neg() as i32
    } else {
        low as i32
    }
}

/// `Math.fround`.
#[inline]
pub fn fround(x: f64) -> f64 {
    f64::from(x as f32)
}

/// The nearest half-precision number. Going through single precision first
/// would round twice and miss by one now and then.
pub fn f64_to_f16_bits(x: f64) -> u16 {
    let bits = x.to_bits();
    let sign = (bits >> 48) as u16 & 0x8000;
    if x.is_nan() {
        return 0x7E00;
    }
    let exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
    if exp > 15 {
        return sign | 0x7C00;
    }
    if exp < -25 {
        return sign;
    }
    let fraction = bits & ((1 << 52) - 1) | (1 << 52);
    // Below the smallest exponent the number loses a digit for each step.
    let shift = 42 + (-14 - exp).max(0) as u32;
    let mut kept = (fraction >> shift) as u16;
    let rest = fraction & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    if rest > half || (rest == half && kept & 1 == 1) {
        kept += 1;
    }
    // `kept` still has its leading one, which adds the last step to the
    // exponent; a carry out of it lands there too, up to infinity.
    let base = if exp < -14 { 0 } else { (exp + 14) as u16 } << 10;
    sign | (base + kept)
}

pub fn f16_bits_to_f64(bits: u16) -> f64 {
    let exp = i32::from((bits >> 10) & 0x1F);
    let fraction = f64::from(bits & 0x3FF);
    let value = match exp {
        0 => fraction / 16_777_216.0,
        31 if fraction == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1024.0 + fraction) * f64::from_bits(((exp - 25 + 1023) as u64) << 52),
    };
    if bits & 0x8000 != 0 {
        -value
    } else {
        value
    }
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

/// `Number::exponentiate`. Two answers differ from the system library's: a NaN
/// exponent always gives NaN, and so does one to an infinite power.
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 2.0 {
        return x * x;
    }
    if y == 0.5 && x > 0.0 {
        return x.sqrt();
    }
    if y.is_nan() || (y.is_infinite() && x.abs() == 1.0) {
        return f64::NAN;
    }
    // Whole numbers to small powers: while the product fits a double nothing
    // is rounded, and multiplying is much quicker than the general routine.
    let n = y as i32;
    if (1..=64).contains(&n) && f64::from(n) == y && f64::from(x as i32) == x {
        let (mut result, mut square, mut left) = (1.0_f64, x, n);
        loop {
            if left & 1 == 1 {
                result *= square;
            }
            left >>= 1;
            if left == 0 || square.abs() >= TWO_POW_52 {
                break;
            }
            square *= square;
        }
        if left == 0 && result.abs() <= TWO_POW_52 {
            return result;
        }
    }
    x.powf(y)
}

/// `Math.round`: halves go up, and the sign of zero is kept.
#[inline]
pub fn round(x: f64) -> f64 {
    let toward_zero = f64::from(x as i32);
    let whole = if x.abs() < 2_147_483_647.0 {
        toward_zero
    } else if x.abs() < TWO_POW_52 {
        x.trunc()
    } else {
        // Already whole, or not a number at all.
        return x;
    };
    let rest = x - whole;
    let step = if rest >= 0.5 {
        1.0
    } else if rest < -0.5 {
        -1.0
    } else {
        0.0
    };
    (whole + step).copysign(x)
}

pub fn expm1(x: f64) -> f64 {
    // A zero keeps its sign whatever the library does.
    if x == 0.0 {
        x
    } else {
        x.exp_m1()
    }
}

pub fn log1p(x: f64) -> f64 {
    if x == 0.0 {
        x
    } else {
        x.ln_1p()
    }
}

pub fn cbrt(x: f64) -> f64 {
    if x == 0.0 {
        x
    } else {
        x.cbrt()
    }
}

/// Written out here because the obvious formula overflows for large `x` and
/// loses every digit for small ones.
pub fn asinh(x: f64) -> f64 {
    let a = x.abs();
    if !a.is_finite() || a < 1.0 / TWO_POW_28 {
        return x;
    }
    let value = if a > TWO_POW_28 {
        a.ln() + std::f64::consts::LN_2
    } else if a > 2.0 {
        (2.0 * a + 1.0 / ((a * a + 1.0).sqrt() + a)).ln()
    } else {
        let square = a * a;
        (a + square / (1.0 + (1.0 + square).sqrt())).ln_1p()
    };
    value.copysign(x)
}

pub fn acosh(x: f64) -> f64 {
    if x < 1.0 || x.is_nan() {
        f64::NAN
    } else if x > TWO_POW_28 {
        x.ln() + std::f64::consts::LN_2
    } else if x > 2.0 {
        (2.0 * x - 1.0 / (x + (x * x - 1.0).sqrt())).ln()
    } else {
        let above = x - 1.0;
        (above + (2.0 * above + above * above).sqrt()).ln_1p()
    }
}

pub fn atanh(x: f64) -> f64 {
    let a = x.abs();
    if a < 1.0 / TWO_POW_28 {
        return x;
    }
    if a > 1.0 || x.is_nan() {
        return f64::NAN;
    }
    if a == 1.0 {
        return f64::INFINITY.copysign(x);
    }
    let double = a + a;
    let ratio = if a < 0.5 {
        double + double * a / (1.0 - a)
    } else {
        double / (1.0 - a)
    };
    (0.5 * ratio.ln_1p()).copysign(x)
}

/// `Math.hypot`. An infinity wins over a NaN. Each value is divided by the
/// largest so that no square leaves the range, and the sum carries what each
/// addition lost.
pub fn hypot(values: &[f64]) -> f64 {
    let mut largest = 0.0_f64;
    let mut nan = false;
    for v in values {
        if v.is_infinite() {
            return f64::INFINITY;
        }
        nan |= v.is_nan();
        largest = largest.max(v.abs());
    }
    if nan {
        return f64::NAN;
    }
    if largest == 0.0 {
        return 0.0;
    }
    let (mut sum, mut lost) = (0.0, 0.0);
    for v in values {
        let ratio = v.abs() / largest;
        let term = ratio * ratio - lost;
        let next = sum + term;
        lost = (next - sum) - term;
        sum = next;
    }
    sum.sqrt() * largest
}

const SUM_LIMBS: usize = 68;

/// The sum behind `Math.sumPrecise`: every double is a whole multiple of
/// 2^-1074, so all of them are added as one long integer and rounded once at
/// the end.
///
/// Special values need no care from the caller. NaN, or infinities of both
/// signs, give NaN; one infinity gives itself. With nothing added, or only
/// negative zeros, the result is -0, as the function asks.
pub struct ExactSum {
    /// 32 bits of the total in each, with room above for the carries of many
    /// additions.
    limbs: [i64; SUM_LIMBS],
    /// Additions since carries were last settled.
    pending: u32,
    /// The plain sum of what is not finite, which has the right answer.
    special: f64,
    only_minus_zero: bool,
}

impl Default for ExactSum {
    fn default() -> Self {
        Self::new()
    }
}

impl ExactSum {
    pub fn new() -> ExactSum {
        ExactSum {
            limbs: [0; SUM_LIMBS],
            pending: 0,
            special: 0.0,
            only_minus_zero: true,
        }
    }

    pub fn add(&mut self, x: f64) {
        if !x.is_finite() {
            self.special += x;
            return;
        }
        let bits = x.to_bits();
        if bits == 1 << 63 {
            return;
        }
        self.only_minus_zero = false;
        let biased = ((bits >> 52) & 0x7FF) as usize;
        let mut fraction = bits & ((1 << 52) - 1);
        if biased > 0 {
            fraction |= 1 << 52;
        }
        let place = biased.saturating_sub(1);
        let (at, shift) = (place / 32, place % 32);
        let low = u64::from(fraction as u32) << shift;
        let high = (fraction >> 32) << shift;
        let parts = [
            low & 0xFFFF_FFFF,
            (low >> 32) + (high & 0xFFFF_FFFF),
            high >> 32,
        ];
        for (limb, part) in self.limbs[at..at + 3].iter_mut().zip(parts) {
            if x < 0.0 {
                *limb -= part as i64;
            } else {
                *limb += part as i64;
            }
        }
        self.pending += 1;
        if self.pending == 1 << 29 {
            self.settle();
        }
    }

    /// Moves carries up, leaving 32 bits in all but the top limb, which holds
    /// the sign.
    fn settle(&mut self) {
        let mut carry = 0;
        for limb in &mut self.limbs[..SUM_LIMBS - 1] {
            let total = *limb + carry;
            *limb = total & 0xFFFF_FFFF;
            carry = total >> 32;
        }
        self.limbs[SUM_LIMBS - 1] += carry;
        self.pending = 0;
    }

    pub fn finish(&mut self) -> f64 {
        if self.special != 0.0 {
            // NaN is unequal to zero too.
            return self.special;
        }
        if self.only_minus_zero {
            return -0.0;
        }
        self.settle();
        let negative = self.limbs[SUM_LIMBS - 1] < 0;
        let mut limbs = self.limbs;
        if negative {
            for limb in &mut limbs {
                *limb = -*limb;
            }
            let mut carry = 0;
            for limb in &mut limbs {
                let total = *limb + carry;
                *limb = total & 0xFFFF_FFFF;
                carry = total >> 32;
            }
        }
        let value = round_limbs(&limbs);
        if negative {
            -value
        } else {
            value
        }
    }
}

/// The double nearest to a long integer times 2^-1074.
fn round_limbs(limbs: &[i64; SUM_LIMBS]) -> f64 {
    let Some(top) = limbs.iter().rposition(|&l| l != 0) else {
        return 0.0;
    };
    let length = top * 32 + 64 - limbs[top].leading_zeros() as usize;
    if length <= 53 {
        // Small enough to be the double's own bits, subnormal or not.
        return f64::from_bits(limbs[0] as u64 | ((limbs[1] as u64) << 32));
    }
    let shift = length - 53;
    let (at, bit) = (shift / 32, shift % 32);
    let limb = |i: usize| limbs.get(i).map_or(0, |&l| l as u64);
    let mut kept = (limb(at) | (limb(at + 1) << 32)) >> bit;
    if bit > 0 {
        kept |= limb(at + 2) << (64 - bit);
    }
    kept &= (1 << 53) - 1;
    let half_at = shift - 1;
    let half = (limb(half_at / 32) >> (half_at % 32)) & 1 == 1;
    let below = limb(half_at / 32) & ((1 << (half_at % 32)) - 1) != 0
        || limbs[..half_at / 32].iter().any(|&l| l != 0);
    if half && (below || kept & 1 == 1) {
        kept += 1;
    }
    if shift >= 2046 {
        return f64::INFINITY;
    }
    // The leading one of `kept`, and any carry out of it, add to the exponent.
    f64::from_bits(((shift as u64) << 52) + kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(s: &str) -> f64 {
        string_to_number(View::Latin1(s.as_bytes()))
    }
    fn int(s: &str, radix: i32) -> f64 {
        parse_int(View::Latin1(s.as_bytes()), radix)
    }

    #[test]
    fn numbers_print_in_the_shortest_form_that_reads_back() {
        let cases = [
            (0.0, "0"),
            (-0.0, "0"),
            (-1.5, "-1.5"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (5e-324, "5e-324"),
            (0.1 + 0.2, "0.30000000000000004"),
            (f64::MAX, "1.7976931348623157e+308"),
            (-2_147_483_648.0, "-2147483648"),
            (f64::NAN, "NaN"),
            (123_456_789_012.5, "123456789012.5"),
            (f64::NEG_INFINITY, "-Infinity"),
        ];
        for (x, text) in cases {
            assert_eq!(to_string(x), text);
        }
        for n in [0, 9, 10, 99, 100, 12_345, i32::MAX, i32::MIN] {
            assert_eq!(int_to_string(n), n.to_string());
        }
    }

    #[test]
    fn an_exact_half_rounds_up_and_anything_less_rounds_down() {
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(-2.5, 0), "-3");
        assert_eq!(to_fixed(0.499_999_999_999_999_94, 0), "0");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(1.45, 1), "1.4");
        assert_eq!(to_fixed(8.345, 2), "8.35");
        assert_eq!(to_fixed(9.995, 2), "9.99");
        assert_eq!(to_fixed(99.875, 2), "99.88");
        assert_eq!(to_fixed(-0.0, 2), "0.00");
        assert_eq!(to_fixed(-0.000_000_1, 2), "-0.00");
        assert_eq!(to_exponential(25.0, Some(0)), "3e+1");
        assert_eq!(to_exponential(12_345.0, Some(3)), "1.235e+4");
        assert_eq!(to_exponential(0.0, Some(2)), "0.00e+0");
        assert_eq!(to_exponential(123_456.0, None), "1.23456e+5");
        assert_eq!(to_precision(99.95, 3), "100");
        assert_eq!(to_precision(1e21, 3), "1.00e+21");
        assert_eq!(to_precision(0.000_001, 7), "0.000001000000");
        assert_eq!(to_precision(1e23, 1), "1e+23");
    }

    #[test]
    fn other_bases_print_digits_until_the_value_is_certain() {
        assert_eq!(to_radix(255.0, 16), "ff");
        assert_eq!(to_radix(-0.5, 2), "-0.1");
        assert_eq!(to_radix(0.1, 3), "0.0022002200220022002200220022002201");
        assert_eq!(to_radix(1e21, 36), "5v1j4f4ds7c000");
    }

    #[test]
    fn text_reads_as_the_nearest_number_or_not_at_all() {
        for (text, x) in [
            ("", 0.0),
            (" \t\u{a0}", 0.0),
            (" 12 ", 12.0),
            ("0x1F", 31.0),
            ("0b101", 5.0),
            ("0O17", 15.0),
            ("1.", 1.0),
            (".5", 0.5),
            ("1e3", 1000.0),
            ("-Infinity", f64::NEG_INFINITY),
            ("1e400", f64::INFINITY),
            ("0x20000000000001", 9_007_199_254_740_992.0),
            ("0x20000000000003", 9_007_199_254_740_996.0),
        ] {
            assert_eq!(
                string_to_number(View::Wide(&text.encode_utf16().collect::<Vec<_>>())),
                x,
                "{text}"
            );
        }
        for text in [
            "-0x1", "0x", "0b2", "1e", ".", "+", "inf", "nan", "infinity", "1_0", "1 2", "--1",
            "1f",
        ] {
            assert!(num(text).is_nan(), "{text}");
        }
        assert!(num("-0").is_sign_negative());
        let zeros = "0".repeat(700_000);
        assert_eq!(num(&format!("0.{zeros}12345e700001")), 1.2345);
        assert_eq!(num(&format!("12345{zeros}e-700001")), 1234.5);
    }

    #[test]
    fn prefixes_parse_as_far_as_they_go() {
        let float = |s: &str| parse_float(View::Latin1(s.as_bytes()));
        assert_eq!(float(" 2.75abc"), 2.75);
        assert_eq!(float("1e+x"), 1.0);
        assert_eq!(float("-Infinityx"), f64::NEG_INFINITY);
        assert!(float(".e1").is_nan() && float("").is_nan());
        assert_eq!(int("0x1f", 0), 31.0);
        assert_eq!(int("0x1f", 10), 0.0);
        assert_eq!(int("12px", 0), 12.0);
        assert_eq!(int("z", 36), 35.0);
        assert!(int("0x", 16).is_nan() && int("1", 1).is_nan() && int("", 10).is_nan());
        assert!(int("-0", 10).is_sign_negative());
    }

    #[test]
    fn wrapping_to_32_bits_keeps_the_low_bits() {
        for (x, n) in [
            (4_294_967_296.0, 0),
            (4_294_967_295.0, -1),
            (-4_294_967_297.0, -1),
            (2_147_483_648.0, i32::MIN),
            (1e300, 0),
            (f64::NAN, 0),
            (f64::INFINITY, 0),
            (-0.9, 0),
            (2_147_483_649.5, -2_147_483_647),
        ] {
            assert_eq!(to_int32(x), n, "{x}");
        }
    }

    #[test]
    fn half_precision_rounds_once() {
        assert_eq!(f64_to_f16_bits(65_519.999_999), 0x7BFF);
        assert_eq!(f64_to_f16_bits(65_520.0), 0x7C00);
        assert_eq!(f64_to_f16_bits(2_f64.powi(-25)), 0);
        assert_eq!(f64_to_f16_bits(2_f64.powi(-25) * 1.000_000_000_1), 1);
        assert_eq!(f64_to_f16_bits(1.000_488_281_250_001), 0x3C01);
        for bits in 0..=u16::MAX {
            let x = f16_bits_to_f64(bits);
            assert!(x.is_nan() || f64_to_f16_bits(x) == bits);
        }
    }

    #[test]
    fn rounding_and_powers_follow_the_language() {
        assert_eq!(round(-1.5), -1.0);
        assert_eq!(round(0.499_999_999_999_999_94), 0.0);
        assert!(round(-0.2).is_sign_negative() && round(-0.5).is_sign_negative());
        assert_eq!(round(4_503_599_627_370_495.5), 4_503_599_627_370_496.0);
        assert!(pow(1.0, f64::INFINITY).is_nan() && pow(1.0, f64::NAN).is_nan());
        assert_eq!(pow(f64::NAN, 0.0), 1.0);
        assert_eq!(pow(3.0, 20.0), 3_486_784_401.0);
        assert_eq!(pow(-2.0, 63.0), -9_223_372_036_854_775_808.0);
        assert_eq!(hypot(&[3.0, 4.0]), 5.0);
        assert_eq!(hypot(&[f64::NAN, f64::INFINITY]), f64::INFINITY);
    }

    #[test]
    fn a_precise_sum_rounds_only_at_the_end() {
        let sum = |xs: &[f64]| {
            let mut s = ExactSum::new();
            xs.iter().for_each(|&x| s.add(x));
            s.finish()
        };
        assert_eq!(sum(&[1e20, 0.1, -1e20]), 0.1);
        assert_eq!(sum(&[f64::MAX, f64::MAX, -f64::MAX]), f64::MAX);
        assert_eq!(sum(&[f64::MAX, f64::MAX]), f64::INFINITY);
        assert_eq!(sum(&[-5e-324, -5e-324]), -1e-323);
        assert!(sum(&[]).is_sign_negative() && sum(&[-0.0, -0.0]).is_sign_negative());
        assert!(sum(&[1.0, -1.0]).is_sign_positive() && sum(&[0.0, -0.0]).is_sign_positive());
        assert!(sum(&[f64::INFINITY, f64::NEG_INFINITY]).is_nan());
        assert_eq!(sum(&[f64::INFINITY, -1.0]), f64::INFINITY);
    }
}
