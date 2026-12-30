//! Makes the text of a drawing safe to read.
//!
//! The library that paints drawings ends the program on some numbers that
//! nobody means: a place so far out that a small box there has no size left, a
//! blur without end. So numbers beyond all use are brought back to the largest
//! or smallest one that is of any before it sees them.

mod nest;

use std::borrow::Cow;
use std::ops::Range;

/// Real drawings have coordinates of some hundred thousands and scales of some
/// millionths.
const MOST: f64 = 2e6;
const LEAST: f64 = 1e-7;
/// How far out and how small something may be that is told in parts of the box
/// it is for.
const PARTS: f64 = 100.0;
const PART: f64 = 1e-3;
/// How often something may be done for each pixel.
const TIMES: f64 = 10.0;

/// The longest thing in a drawing has at most this many dashes. Each of them
/// becomes a shape of its own while it is read.
const DASHES: f64 = 2e4;

/// How a number may be written where it stands.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Letters may stand right before a number.
    Path,
    /// They may not, as that is a name with a number in it.
    Plain,
    /// The same, and it is a part of a box, or its size.
    Place,
    Size,
    /// It says how often something is done.
    Count,
    /// The length of a dash.
    Dash,
}

/// The pixels of a drawing that a script puts on a canvas, as large as this.
/// `None` also where nobody here can paint drawings.
pub fn pixels(svg: &str, size: [u32; 2]) -> Option<crate::scene::Image> {
    #[cfg(feature = "drawings")]
    {
        let whole = crate::raster::Area {
            left: 0,
            top: 0,
            right: size[0] as i32,
            bottom: size[1] as i32,
        };
        let mut rgba = crate::pens::paint(&crate::pens::read(svg)?, size, whole)?;
        // They come multiplied with how much they cover.
        for p in rgba.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        let rgba = rgba.into();
        Some(crate::scene::Image { size, rgba })
    }
    #[cfg(not(feature = "drawings"))]
    {
        let _ = (svg, size);
        None
    }
}

/// The same drawing without addresses that lead out of it. Whoever paints it
/// has no way to a file either; this is a second lock on the same door.
fn alone(svg: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let (mut kept, mut at) = (0, 0);
    while let Some(i) = svg[at..].find("href") {
        at += i + 4;
        let rest = svg[at..].trim_start();
        let Some(rest) = rest.strip_prefix('=').map(str::trim_start) else {
            continue;
        };
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let from = svg.len() - rest.len() + 1;
        let end = svg[from..].find(quote).map_or(svg.len(), |i| from + i);
        let value = svg[from..end].trim_start();
        // Only what is known to stay inside is let through, as a path may be
        // written in many ways.
        if !value.starts_with('#') && !value.starts_with("data:") {
            out.push_str(&svg[kept..from]);
            kept = end;
        }
        at = end;
    }
    if kept == 0 {
        return svg.into();
    }
    out.push_str(&svg[kept..]);
    out.into()
}
/// The same drawing, but for numbers that are of no use, addresses that lead
/// out of it, and what is too deep in it. Nothing is left of one that can not
/// be painted at all.
pub fn tame(svg: &str) -> Cow<'_, str> {
    let mut svg = Cow::Borrowed(svg);
    let steps: [fn(&str) -> Cow<'_, str>; 3] = [
        alone,
        |s: &str| nest::shallow(s).unwrap_or_default(),
        numbers,
    ];
    for step in steps {
        if let Cow::Owned(new) = step(&svg) {
            svg = new.into();
        }
    }
    svg
}
fn numbers(svg: &str) -> Cow<'_, str> {
    let mut dash = 0.0;
    if svg.contains("stroke-dasharray") {
        // No line is much longer than the largest number.
        let mut most = 0.0;
        each_number(svg, &mut |_, _, _, n| most = n.max(most));
        dash = f64::min(most, MOST) / DASHES;
    }
    let mut out = String::new();
    let mut kept = 0;
    each_number(svg, &mut |r, kind, is_percent, old| {
        let by = if is_percent { 100.0 } else { 1.0 };
        let new = match kind {
            Kind::Path | Kind::Plain | Kind::Dash => old.min(MOST),
            Kind::Count => old.min(TIMES),
            Kind::Place | Kind::Size => old.min(PARTS * by),
        };
        let new = match kind {
            // One of no length may be meant, as a round cap makes it a dot.
            Kind::Dash if new > 0.0 => new.max(dash),
            Kind::Size if new < PART * by => 0.0,
            _ if new < LEAST => 0.0,
            _ => new,
        };
        if new != old {
            out.push_str(&svg[kept..r.start]);
            out.push_str(&new.to_string());
            kept = r.end;
        }
    });
    if kept == 0 {
        return Cow::Borrowed(svg);
    }
    out.push_str(&svg[kept..]);
    Cow::Owned(out)
}
/// Is told of a number: where it is, what for, whether it is a percentage, and
/// which it is without its sign.
type Tell<'a> = &'a mut dyn FnMut(Range<usize>, Kind, bool, f64);
fn each_number(svg: &str, f: Tell<'_>) {
    let b = svg.as_bytes();
    let mut i = 0;
    while let Some(at) = b[i..].iter().position(|c| *c == b'<') {
        i += at + 1;
        let rest = &b[i..];
        if rest.starts_with(b"!--") {
            i += find(rest, b"-->");
            continue;
        }
        let end = tag_end(b, i);
        let tag = &svg[i..end];
        let parts = in_parts(tag);
        let is_style = tag.starts_with("style") && !tag.ends_with('/');
        while i < end {
            let Some(q) = b[i..end].iter().position(|c| matches!(c, b'"' | b'\'')) else {
                break;
            };
            let from = i + q + 1;
            let to = from + find(&b[from..end], &b[i + q..=i + q]);
            let name = name_before(&svg[..i + q]);
            if name == "style" {
                in_style(svg, from..to, f);
            } else if let Some(kind) = kind_of(name, parts) {
                in_text(svg, from..to, kind, f);
            }
            i = (to + 1).min(end);
        }
        i = end;
        if is_style {
            let to = i + find(&b[i..], b"</");
            in_style(svg, i..to, f);
            i = to;
        }
    }
}
fn in_style(svg: &str, r: Range<usize>, f: Tell<'_>) {
    let mut at = r.start;
    while let Some(d) = svg[at..r.end].find("stroke-dasharray") {
        let from = at + d;
        let to = svg[from..r.end].find([';', '}']);
        let to = to.map_or(r.end, |t| from + t);
        in_text(svg, at..from, Kind::Plain, f);
        in_text(svg, from..to, Kind::Dash, f);
        at = to;
    }
    in_text(svg, at..r.end, Kind::Plain, f);
}
/// Where something is, or how long all is if it is nowhere.
fn find(all: &[u8], what: &[u8]) -> usize {
    let at = all.windows(what.len()).position(|w| w == what);
    at.unwrap_or(all.len())
}
fn tag_end(b: &[u8], from: usize) -> usize {
    let mut open = None;
    for (i, c) in b.iter().enumerate().skip(from) {
        match (open, c) {
            (None, b'>') => return i,
            (None, b'"' | b'\'') => open = Some(*c),
            (Some(o), c) if o == *c => open = None,
            _ => {}
        }
    }
    b.len()
}
/// The name of the attribute whose value begins after this.
fn name_before(text: &str) -> &str {
    let text = text.trim_end();
    let text = text.strip_suffix('=').unwrap_or("").trim_end();
    let from = text.rfind(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | '<'));
    &text[from.map_or(0, |i| i + 1)..]
}
/// Whether the place and the size of an element are parts of the box of
/// whatever uses it.
fn in_parts(tag: &str) -> bool {
    let name = tag.split(|c: char| c.is_ascii_whitespace()).next();
    let name = name.map_or("", |n| n.rsplit(':').next().unwrap_or(n));
    let has_other = tag.contains("userSpaceOnUse") || tag.contains("href");
    matches!(name, "filter" | "mask" | "pattern") && !has_other
}
fn kind_of(name: &str, parts: bool) -> Option<Kind> {
    // These are for others than who paints it.
    if name.starts_with("data-")
        || name.contains(':')
        || name.starts_with("xmlns")
        || name.ends_with("href")
    {
        return None;
    }
    Some(match name {
        "id" | "class" | "font-family" => return None,
        "d" => Kind::Path,
        "stroke-dasharray" => Kind::Dash,
        "order" | "numOctaves" => Kind::Count,
        "x" | "y" if parts => Kind::Place,
        "width" | "height" if parts => Kind::Size,
        _ => Kind::Plain,
    })
}
fn in_text(svg: &str, r: Range<usize>, kind: Kind, f: Tell<'_>) {
    let b = &svg.as_bytes()[..r.end];
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut i = r.start;
    // The last sign belongs to a name.
    let mut in_name = false;
    while i < b.len() {
        let c = b[i];
        let starts = digit(i) || c == b'.' && digit(i + 1);
        if !starts || in_name && kind != Kind::Path {
            in_name = match c {
                b'-' => in_name,
                b'+' | b'.' => false,
                _ => c.is_ascii_alphanumeric() || matches!(c, b'#' | b'_') || c >= 128,
            };
            i += 1;
            continue;
        }
        let from = i;
        while digit(i) {
            i += 1;
        }
        if b.get(i) == Some(&b'.') {
            i += 1;
            while digit(i) {
                i += 1;
            }
        }
        if matches!(b.get(i), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(b.get(i + 1), Some(b'-' | b'+')));
            if digit(i + 1 + sign) {
                i += 1 + sign;
                while digit(i) {
                    i += 1;
                }
            }
        }
        let Ok(old) = svg[from..i].parse::<f64>() else {
            continue;
        };
        f(from..i, kind, b.get(i) == Some(&b'%'), old);
    }
}

#[cfg(test)]
mod tests {
    use super::tame;

    #[cfg(feature = "drawings")]
    #[test]
    fn a_drawing_is_stretched_to_the_size_a_script_wants() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>
            <rect width='5' height='10' fill='#f00' fill-opacity='.5'/></svg>";
        let i = super::pixels(svg, [40, 10]).expect("it can be read");
        let at = |x: usize| <[u8; 4]>::try_from(&i.rgba[x * 4..x * 4 + 4]).unwrap();
        assert_eq!(at(18), [255, 0, 0, 128]);
        assert_eq!(at(22), [0; 4]);
    }
    #[test]
    fn addresses_that_lead_out_of_a_drawing_are_left_out() {
        for (from, to) in [
            ("<image href='/etc/x'/>", "<image href=''/>"),
            (
                "<a href = \"file:///x\" id='a'><use xlink:href='#b'/>",
                "<a href = \"\" id='a'><use xlink:href='#b'/>",
            ),
            ("<image href='&#47;x'/><b/>", "<image href=''/><b/>"),
            ("<image href='&e;'/>", "<image href=''/>"),
            ("<image href='/x", "<image href='"),
        ] {
            assert_eq!(tame(from), to);
        }
        for same in ["<image href='data:image/png,/x'/>", "<p>href</p>", "href="] {
            assert_eq!(tame(same), same);
        }
    }
    #[test]
    fn numbers_beyond_all_use_are_brought_back() {
        for (from, to) in [
            (
                "<g transform='scale(1e30)'/>",
                "<g transform='scale(2000000)'/>",
            ),
            (
                "<path d='M0-1e39l-9e9.5'/>",
                "<path d='M0-2000000l-2000000.5'/>",
            ),
            ("<g opacity=\"1e-30\"/>", "<g opacity=\"0\"/>"),
            (
                "<style>a{x:9999999px}</style>",
                "<style>a{x:2000000px}</style>",
            ),
            (
                "<feTurbulence numOctaves='99999'/>",
                "<feTurbulence numOctaves='10'/>",
            ),
            (
                "<path d='M0 1000' stroke-dasharray='0 .001'/><g style='stroke-dasharray:1e-5;x:0.01'/>",
                "<path d='M0 1000' stroke-dasharray='0 0.05'/><g style='stroke-dasharray:0.05;x:0.01'/>",
            ),
            (
                "<path d='M9 9h500000' stroke-dasharray='1 40'/>",
                "<path d='M9 9h500000' stroke-dasharray='25 40'/>",
            ),
            (
                "<filter x='-900%' y='-900' width='1e-9'/>",
                "<filter x='-900%' y='-100' width='0'/>",
            ),
        ] {
            assert_eq!(tame(from), to);
        }
    }
    #[test]
    fn what_is_of_use_or_no_number_stays_as_it_is() {
        for s in [
            "<path d='M10-5.5.5e2z'/>9999999999<!-- '9999999999' -->",
            "<g id='g9999999999' fill='#99999999' mask='url(#a-9999999999)'/>",
            "<image href='data:,9999999999' width='1em'/>",
            "<filter filterUnits='userSpaceOnUse' x='500' width='900'/>",
            "<g a=",
            "<style",
            "<g a='9",
        ] {
            assert!(matches!(tame(s), std::borrow::Cow::Borrowed(_)), "{s}");
        }
    }
}
