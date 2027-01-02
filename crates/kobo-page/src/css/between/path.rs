//! What lies between two drawn lines that take the same steps.

use super::{number, Op};

/// Two `path()` with the same steps in the same order. Where one says how far
/// to go and the other where to, both are told by where they get.
pub fn both(a: &str, b: &str, op: Op) -> Option<String> {
    let ((rule, a), (other, b)) = (parts(a)?, parts(b)?);
    if rule != other || op == Op::Add {
        return None;
    }
    let (a, b) = (steps(a)?, steps(b)?);
    if a.len() != b.len() {
        return None;
    }
    let mut out: Vec<String> = Vec::with_capacity(a.len());
    for ((kind, m), (same, n)) in a.iter().zip(&b) {
        if kind != same {
            return None;
        }
        out.push(kind.to_string());
        for (i, (x, y)) in m.iter().zip(n).enumerate() {
            let sum = op.numbers(*x, *y);
            // The two that say which way an arc goes are yes or no.
            let is_flag = *kind == 'A' && (i == 3 || i == 4);
            out.push(match is_flag {
                true => u8::from(sum > 0.0).to_string(),
                false => number(sum),
            });
        }
    }
    Some(format!("path({rule}\"{}\")", out.join(" ")))
}
/// What stands before the steps, and these.
pub fn parts(t: &str) -> Option<(&str, &str)> {
    let inner = t.strip_prefix("path(")?.strip_suffix(')')?;
    let from = inner.find(['"', '\''])?;
    let (rule, d) = inner.split_at(from);
    Some((rule, d.get(1..d.len().checked_sub(1)?)?))
}
/// The steps as they are written, those in small letters told from where they
/// begin.
pub fn said(d: &str) -> Option<Vec<(char, Vec<f64>)>> {
    let mut out: Vec<(char, Vec<f64>)> = Vec::new();
    let mut rest = d;
    let mut what = ' ';
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        let Some(c) = rest.chars().next() else { break };
        if c.is_ascii_alphabetic() {
            what = c;
            rest = &rest[1..];
        } else if matches!(what, 'z' | 'Z' | ' ') {
            return None;
        }
        let kind = what.to_ascii_uppercase();
        let many = match kind {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            'Z' => 0,
            _ => return None,
        };
        let mut n = Vec::with_capacity(many);
        for i in 0..many {
            let is_flag = kind == 'A' && (i == 3 || i == 4);
            let (x, more) = match is_flag {
                true => {
                    let s = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
                    let x = s.chars().next().filter(|c| matches!(c, '0' | '1'))?;
                    (f64::from(u8::from(x == '1')), &s[1..])
                }
                false => crate::svg::shape::number(rest)?,
            };
            n.push(x);
            rest = more;
        }
        out.push((what, n));
        if kind == 'M' {
            what = if what == 'm' { 'l' } else { 'L' };
        }
    }
    Some(out)
}
fn steps(d: &str) -> Option<Vec<(char, Vec<f64>)>> {
    let mut out = said(d)?;
    let (mut at, mut start) = ([0.0; 2], [0.0; 2]);
    for (what, n) in &mut out {
        let kind = what.to_ascii_uppercase();
        if what.is_ascii_lowercase() {
            for (i, x) in n.iter_mut().enumerate() {
                *x += match kind {
                    'H' => at[0],
                    'V' => at[1],
                    'A' if i < 5 => 0.0,
                    'A' => at[i - 5],
                    _ => at[i % 2],
                };
            }
        }
        match kind {
            'H' => at[0] = n[0],
            'V' => at[1] = n[0],
            'Z' => at = start,
            _ => at = [n[n.len() - 2], n[n.len() - 1]],
        }
        if kind == 'M' {
            start = at;
        }
        *what = kind;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{both, Op};

    #[test]
    fn a_line_goes_over_into_one_with_the_same_steps() {
        let mix = |a: &str, b: &str| both(a, b, Op::Mix(0.5));
        assert_eq!(
            mix("path(\"M 0 0 H 10 z\")", "path(\"M 10 10 h 10 Z\")").as_deref(),
            Some("path(\"M 5 5 H 15 Z\")")
        );
        assert_eq!(
            mix(
                "path(evenodd, \"M0 0 1 1\")",
                "path(evenodd, \"m2 2 l1,1\")"
            )
            .as_deref(),
            Some("path(evenodd, \"M 1 1 L 2 2\")")
        );
        assert_eq!(mix("path(\"M 0 0 H 1\")", "path(\"M 0 0 V 1\")"), None);
        assert_eq!(mix("path(\"5 5\")", "path(\"5 5\")"), None);
    }
}
