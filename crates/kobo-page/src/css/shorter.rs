//! Gradients, filters and turns without what goes without saying in them.

use super::decl::{commas, words};
use super::value::{number, single};

/// A text with each function that `is_one` picks put differently, from its name
/// and what is between its brackets.
pub fn functions(
    text: &str,
    is_one: impl Fn(&str) -> bool,
    mut f: impl FnMut(&str, &str) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let from = rest[..open].trim_end_matches(is_name).len();
        let Some(end) = closing(&rest[open..]) else {
            break;
        };
        let name = &rest[from..open];
        let inner = &rest[open + 1..open + end];
        out.push_str(&rest[..from]);
        if is_one(name) {
            out.push_str(&f(name, inner));
        } else if inner.starts_with('"') {
            // The address of a file, whatever it looks like.
            out.push_str(&rest[from..=open + end]);
        } else {
            out.push_str(&rest[from..=open]);
            rest = &rest[open + 1..];
            continue;
        }
        rest = &rest[open + end + 1..];
    }
    out + rest
}
/// Where the bracket closes that a text begins with.
fn closing(text: &str) -> Option<usize> {
    let (mut depth, mut is_quoted, mut is_next) = (0u32, false, false);
    for (i, c) in text.char_indices() {
        match c {
            _ if is_next => is_next = false,
            '\\' => is_next = true,
            '"' => is_quoted = !is_quoted,
            '(' if !is_quoted => depth += 1,
            ')' if !is_quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Pictures with the gradients in them as short as they can be. `is_known` is
/// for values that have been worked out, in which places are no words any more.
pub fn pictures(text: &str, is_known: bool) -> String {
    let is_gradient = |n: &str| {
        let n = n.strip_prefix("repeating-").unwrap_or(n);
        matches!(n, "linear-gradient" | "radial-gradient" | "conic-gradient")
    };
    let is_set = |n: &str| matches!(n, "image-set" | "-webkit-image-set");
    if !text.contains("-gradient(") && !text.contains("image-set(") {
        return text.to_string();
    }
    let is_one = |n: &str| is_gradient(n) || is_set(n);
    functions(text, is_one, |name, inner| {
        if is_set(name) {
            let all = commas(inner).into_iter();
            let all: Vec<String> = all.map(|p| choice(p, is_known)).collect();
            return format!("image-set({})", all.join(", "));
        }
        let all = commas(inner);
        let first = words(all[0]);
        let is_stop = first.first().is_none_or(|w| !starts_gradient(w));
        if is_stop {
            return format!("{name}({inner})");
        }
        let stops = all[1..].join(", ");
        let how = head(name, &first, &stops, is_known);
        match how.is_empty() {
            true => format!("{name}({stops})"),
            false => format!("{name}({how}, {stops})"),
        }
    })
}
/// One of the pictures to choose from, with how fine it is and its kind.
fn choice(text: &str, is_known: bool) -> String {
    let mut all = words(text);
    let picture = match all.remove(0) {
        name if name.starts_with('"') => format!("url({name})"),
        other => pictures(&other, is_known),
    };
    let is_kind = |w: &String| w.starts_with("type(");
    let kind = all.iter().position(is_kind).map(|i| all.remove(i));
    let fine = match all.pop() {
        Some(w) if is_known && w.starts_with('-') => "0dppx".into(),
        Some(w) => w,
        None if is_known => "1dppx".into(),
        None => "1x".into(),
    };
    let kind = kind.map_or(String::new(), |k| format!(" {k}"));
    format!("{picture} {fine}{kind}")
}
/// Whether a word is about all of a gradient, and not about one of its colors.
fn starts_gradient(w: &str) -> bool {
    const ABOUT: [&str; 10] = [
        "to",
        "in",
        "at",
        "from",
        "circle",
        "ellipse",
        "closest-side",
        "farthest-side",
        "closest-corner",
        "farthest-corner",
    ];
    let is_number = w.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.' | '+'));
    is_number || ABOUT.contains(&w) || w.starts_with("calc(")
}
fn head(name: &str, all: &[String], stops: &str, is_known: bool) -> String {
    let at = |word: &str| all.iter().position(|w| w == word);
    // How colors are mixed may be said before or after all else.
    let (mut how, mut mixed) = (all.to_vec(), Vec::new());
    if let Some(i) = at("in") {
        let long = if all.get(i + 3).is_some_and(|w| w == "hue") {
            4
        } else {
            2
        };
        mixed = how.drain(i..(i + long).min(all.len())).collect();
    }
    let mut out: Vec<String> = Vec::new();
    let place = how.iter().position(|w| w == "at");
    let place = place.map(|i| how.split_off(i));
    match name.strip_prefix("repeating-").unwrap_or(name) {
        "linear-gradient" => {
            if how != ["to", "bottom"] {
                out.append(&mut how);
            }
        }
        "radial-gradient" => {
            let is_circle = how.iter().any(|w| w == "circle");
            let is_usual = |w: &String| matches!(&**w, "circle" | "ellipse" | "farthest-corner");
            let mut size: Vec<String> = how.iter().filter(|w| !is_usual(w)).cloned().collect();
            let is_length = size
                .first()
                .is_some_and(|w| !w.ends_with("side") && !w.ends_with("er"));
            if is_known && is_length {
                // Nothing is smaller than nothing.
                for w in &mut size {
                    if let Some((n, unit)) = single(w).filter(|s| s.0 < 0.0) {
                        *w = number(n.max(0.0)) + &unit;
                    }
                }
            }
            if is_circle && !is_length {
                out.push("circle".into());
            }
            out.append(&mut size);
        }
        _ => {
            let is_none = how
                .get(1)
                .and_then(|a| single(a))
                .is_some_and(|a| a.0 == 0.0);
            if !is_none {
                out.append(&mut how);
            }
        }
    }
    if let Some(p) = place {
        let mut p = p[1..].join(" ");
        if is_known {
            p = super::compute::places(&p, "object-position");
        }
        if !matches!(&*p, "center center" | "50% 50%") {
            out.push(format!("at {p}"));
        }
    }
    if let [_, space, rest @ ..] = &mixed[..] {
        // Colors named the old way are mixed as they always were.
        let is_new = ["color(", "lab(", "lch(", "color-mix("];
        let is_new = is_new.iter().any(|f| stops.contains(f));
        let space = if space == "xyz" { "xyz-d65" } else { space };
        if space != if is_new { "oklab" } else { "srgb" } {
            out.push(format!("in {space}"));
            if rest.first().is_some_and(|w| w != "shorter") {
                out.extend(rest.iter().cloned());
            }
        }
    }
    out.join(" ")
}

/// A list of filters. What takes a part of a whole takes no more than that.
/// `is_known` is for values that have been worked out, which say everything.
pub fn filters(text: &str, is_known: bool) -> String {
    const KNOWN: [&str; 10] = [
        "blur",
        "brightness",
        "contrast",
        "drop-shadow",
        "grayscale",
        "hue-rotate",
        "invert",
        "opacity",
        "saturate",
        "sepia",
    ];
    functions(
        text,
        |n| KNOWN.contains(&n),
        |name, inner| {
            let is_part = matches!(name, "grayscale" | "invert" | "opacity" | "sepia");
            let one = match (name, inner) {
                ("blur", "") if is_known => "0px".into(),
                ("hue-rotate", "") if is_known => "0deg".into(),
                ("drop-shadow", _) => {
                    let mut all = words(inner);
                    let sizes = all.iter().filter(|w| single(w).is_some()).count();
                    if is_known && sizes == 2 {
                        all.push("0px".into());
                    }
                    all.join(" ")
                }
                ("hue-rotate", _) => inner.into(),
                (_, "") if is_known => "1".into(),
                _ => match single(inner) {
                    Some((n, u)) if name == "blur" => {
                        number(if is_known { n.max(0.0) } else { n }) + &u
                    }
                    Some((n, u)) => {
                        let whole = if u == "%" { 100.0 } else { 1.0 };
                        let n = if is_part { n.min(whole) } else { n };
                        match is_known {
                            true => number(n.max(0.0) / whole),
                            false => number(n) + &u,
                        }
                    }
                    None => inner.into(),
                },
            };
            format!("{name}({one})")
        },
    )
}

/// A turn about one of the axes by its name.
pub fn turn(text: &str) -> String {
    let mut all = words(text);
    // The angle may come first.
    if all.len() > 1 && single(&all[0]).is_some_and(|a| !a.1.is_empty()) {
        all.rotate_left(1);
    }
    let of = |w: &String| single(w).filter(|n| n.1.is_empty()).map(|n| n.0);
    let axis = match &all[..] {
        [axis, _] if axis == "z" => Some(("", 1.0)),
        [x, y, z, _] => match (of(x), of(y), of(z)) {
            (Some(x), Some(0.0), Some(0.0)) if x != 0.0 => Some(("x ", x)),
            (Some(0.0), Some(y), Some(0.0)) if y != 0.0 => Some(("y ", y)),
            (Some(0.0), Some(0.0), Some(z)) if z != 0.0 => Some(("", z)),
            _ => None,
        },
        _ => None,
    };
    let angle = all.last().and_then(|a| Some((a, single(a)?)));
    match (axis, angle) {
        (Some((name, way)), Some((_, (n, unit)))) if way < 0.0 => {
            format!("{name}{}{unit}", number(-n))
        }
        (Some((name, _)), Some((angle, _))) => format!("{name}{angle}"),
        _ => all.join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_says_only_what_is_not_usual() {
        let given = |s: &str| pictures(s, false);
        assert_eq!(
            given("linear-gradient(to bottom, red, blue)"),
            "linear-gradient(red, blue)"
        );
        assert_eq!(
            given("radial-gradient(ellipse farthest-corner at center center, red, blue)"),
            "radial-gradient(red, blue)"
        );
        assert_eq!(
            given("linear-gradient(red, 25%, blue)"),
            "linear-gradient(red, 25%, blue)"
        );
        let known = |s: &str| pictures(s, true);
        assert_eq!(
            known("radial-gradient(circle -3px at right 10%, red, blue), url(\"a(b.png\")"),
            "radial-gradient(0px at 100% 10%, red, blue), url(\"a(b.png\")"
        );
        assert_eq!(
            known("conic-gradient(in hsl shorter hue from 3deg, red, blue)"),
            "conic-gradient(from 3deg in hsl, red, blue)"
        );
        assert_eq!(
            known("linear-gradient(in oklab, color(srgb 1 0 0), blue)"),
            "linear-gradient(color(srgb 1 0 0), blue)"
        );
    }
    #[test]
    fn each_picture_of_a_set_says_how_fine_it_is() {
        assert_eq!(
            pictures("-webkit-image-set(\"a\" type(\"b\"), url(\"c\") 2x)", false),
            "image-set(url(\"a\") 1x type(\"b\"), url(\"c\") 2x)"
        );
    }
    #[test]
    fn a_filter_says_everything_once_it_is_worked_out() {
        assert_eq!(filters("sepia(300%) blur()", false), "sepia(100%) blur()");
        assert_eq!(filters("sepia(30%) blur()", true), "sepia(0.3) blur(0px)");
        assert_eq!(
            filters("opacity(-2) contrast()", true),
            "opacity(0) contrast(1)"
        );
        assert_eq!(
            filters("url(\"a\") invert(2)", true),
            "url(\"a\") invert(1)"
        );
    }
    #[test]
    fn a_turn_about_an_axis_goes_by_its_name() {
        assert_eq!(turn("0.5 0 0 40grad"), "x 40grad");
        assert_eq!(turn("0 -1 0 400grad"), "y -400grad");
        assert_eq!(turn("400grad z"), "400grad");
        assert_eq!(turn("1 2 3 40deg"), "1 2 3 40deg");
    }
}
