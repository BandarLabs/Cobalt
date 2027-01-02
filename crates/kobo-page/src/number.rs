//! How HTML writes numbers.

use kobo_dom::text::is_space;
use kobo_dom::Text;

fn is_digit(u: u16) -> bool {
    (48..=57).contains(&u)
}

/// The rules for parsing integers: white space, a sign, digits, and then
/// anything at all. Larger numbers than an attribute can mean are told apart
/// from no number, so the result has room for them.
pub fn integer(t: &Text) -> Option<f64> {
    let mut u = t.units().skip_while(|&u| is_space(u)).peekable();
    let minus = u.next_if_eq(&45).is_some();
    if !minus {
        u.next_if_eq(&43);
    }
    let mut x = None;
    while let Some(d) = u.next_if(|&u| is_digit(u)) {
        x = Some(x.unwrap_or(0.0) * 10.0 + f64::from(d - 48));
    }
    x.map(|x| if minus && x != 0.0 { -x } else { x })
}

/// The rules for parsing floating-point numbers, which also stop at the first
/// thing that does not belong.
pub fn real(t: &Text) -> Option<f64> {
    let mut u = t.units().skip_while(|&u| is_space(u)).peekable();
    let mut s = String::new();
    if u.next_if_eq(&45).is_some() {
        s.push('-');
    } else {
        u.next_if_eq(&43);
    }
    let mut digits = 0;
    while let Some(d) = u.next_if(|&u| is_digit(u)) {
        s.push(d as u8 as char);
        digits += 1;
    }
    if u.next_if_eq(&46).is_some() {
        s.push_str(if digits == 0 { "0." } else { "." });
        while let Some(d) = u.next_if(|&u| is_digit(u)) {
            s.push(d as u8 as char);
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if u.next_if(|&u| u == 101 || u == 69).is_some() {
        let mut e = String::from("e");
        if u.next_if_eq(&45).is_some() {
            e.push('-');
        } else {
            u.next_if_eq(&43);
        }
        let n = e.len();
        while let Some(d) = u.next_if(|&u| is_digit(u)) {
            e.push(d as u8 as char);
        }
        if e.len() > n {
            s.push_str(&e);
        }
    }
    let x: f64 = s.trim_end_matches('.').parse().ok()?;
    x.is_finite().then_some(x + 0.0)
}

/// A number written exactly as the standard says a valid one is.
pub fn valid_real(t: &Text) -> Option<f64> {
    let s = t.to_str();
    let rest = s.strip_prefix('-').unwrap_or(&s);
    let (number, power) = match rest.find(['e', 'E']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let good = match number.split_once('.') {
        Some((a, b)) => (a.is_empty() || digits(a)) && digits(b),
        None => digits(number),
    };
    let power = power.is_none_or(|p| digits(p.strip_prefix(['+', '-']).unwrap_or(p)));
    if !good || !power {
        return None;
    }
    s.parse().ok().filter(|x: &f64| x.is_finite())
}

/// The shortest text that is this number again, as scripts write numbers.
pub fn to_text(x: f64) -> String {
    kobo_js::number::to_string(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_end_at_the_first_strange_character() {
        assert_eq!(integer(&Text::from(" \n+12px")), Some(12.0));
        assert_eq!(integer(&Text::from("-0")), Some(0.0));
        assert_eq!(integer(&Text::from("+-1")), None);
        assert_eq!(integer(&Text::from("\u{a0}7")), None);
    }

    #[test]
    fn a_power_without_digits_is_not_part_of_the_number() {
        assert_eq!(real(&Text::from("1.5e+")), Some(1.5));
        assert_eq!(real(&Text::from("1.e2")), Some(100.0));
        assert_eq!(real(&Text::from(".5")), Some(0.5));
        assert_eq!(real(&Text::from(".")), None);
        assert_eq!(real(&Text::from("1.8e308")), None);
    }

    #[test]
    fn a_valid_number_has_no_plus_and_no_bare_point() {
        assert_eq!(valid_real(&Text::from("-.5")), Some(-0.5));
        for bad in ["+1", "1.", " 1", "1e", "", "-", "Infinity", "0x1"] {
            assert_eq!(valid_real(&Text::from(bad)), None, "{bad}");
        }
    }
}
