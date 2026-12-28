//! Parts of the page within a drawing: `foreignObject`.
//!
//! Charts and plans have the words in their boxes this way, so that they are
//! broken into lines. They are written into the drawing as its own text, with
//! the styles they have, line by line, on the ground that hides the lines of
//! the drawing behind them. Other things in there are left out.

use super::{attribute, escape};
use crate::css::cascade;
use crate::page::page;
use crate::scene::read;
use crate::scene::skin::{get, P};
use kobo_dom::tree::Data;
use kobo_dom::{ns, NodeId};
use kobo_js::Vm;
use kobo_paint::scene::Color;
use std::collections::HashMap;
use std::rc::Rc;

/// How a piece of text looks.
struct Look {
    /// The attributes that say so.
    says: String,
    font: String,
    size: f32,
    line: f32,
    /// Lines are not broken.
    whole: bool,
    /// The shares of the free room that are before a line.
    before: f32,
    /// What is behind the words, and whether it is as wide as all of it.
    ground: Option<(Color, bool)>,
}
struct Word {
    text: String,
    look: Rc<Look>,
    width: f32,
    /// There is a space before it.
    apart: bool,
    /// It begins a line.
    first: bool,
}
/// So many words are more than there are in any drawing.
const MOST: usize = 4000;

/// Whether what stands next to it says the same for those who cannot do this.
pub fn has_other(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    let up = dom.parent(n);
    let is_choice = up
        .and_then(|u| dom.local(u))
        .is_some_and(|l| &**l == "switch");
    is_choice && up.is_some_and(|u| dom.children(u).any(|c| c != n && dom.element(c).is_some()))
}
pub fn write(vm: &mut Vm, n: NodeId, out: &mut String) {
    let of = |vm: &mut Vm, name: &str| {
        let dom = &page(vm).dom;
        let e = dom.element(n);
        let a = e.and_then(|e| e.attrs.iter().find(|a| &*a.name.local == name));
        let v = a.map(|a| a.value.to_str().trim().trim_end_matches("px").to_string());
        v.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0)
    };
    let [x, y, w, h] = ["x", "y", "width", "height"].map(|a| of(vm, a));
    let words = words(vm, n);
    // Each line with its width and its height.
    let mut lines: Vec<(Vec<Word>, f32, f32)> = Vec::new();
    for word in words {
        let gap = if word.apart {
            word.look.size * 0.25
        } else {
            0.0
        };
        let full = |l: &(Vec<Word>, f32, f32)| {
            !word.look.whole && word.apart && l.1 + gap + word.width > w + 0.5
        };
        if word.first || lines.last().is_none_or(full) {
            lines.push((Vec::new(), 0.0, 0.0));
        }
        let Some(l) = lines.last_mut() else { return };
        l.1 += word.width + if l.0.is_empty() { 0.0 } else { gap };
        l.2 = l.2.max(word.look.line);
        l.0.push(word);
    }
    let all: f32 = lines.iter().map(|l| l.2).sum();
    let mut y = y + match in_middle(vm, n) {
        true => (h - all).max(0.0) / 2.0,
        false => 0.0,
    };
    for (words, wide, high) in lines {
        let Some(first) = words.first() else { continue };
        let before = first.look.before;
        let size = words.iter().map(|w| w.look.size).fold(0.0, f32::max);
        // Letters stand about so far below the middle of their line.
        let base = y + high / 2.0 + size * 0.35;
        if let Some((color, is_wide)) = words.iter().find_map(|w| w.look.ground) {
            let (left, wide) = match is_wide {
                true => (x, w),
                // The words may be drawn a little wider than they were measured.
                false => {
                    let more = size * 0.2;
                    (x + (w - wide) * before - more, wide + 2.0 * more)
                }
            };
            out.push_str(&format!(
                "<rect x=\"{left}\" y=\"{y}\" width=\"{wide}\" height=\"{high}\" stroke=\"none\""
            ));
            fill(color, out);
            out.push_str("/>");
        }
        y += high;
        let anchor = if before == 0.0 {
            "start"
        } else if before == 1.0 {
            "end"
        } else {
            "middle"
        };
        let at = x + w * before;
        out.push_str(&format!(
            "<text x=\"{at}\" y=\"{base}\" text-anchor=\"{anchor}\" stroke=\"none\">"
        ));
        let mut last: Option<Rc<Look>> = None;
        for (i, w) in words.into_iter().enumerate() {
            let same = last.as_ref().is_some_and(|l| Rc::ptr_eq(l, &w.look));
            if !same {
                out.push_str(if last.is_some() { "</tspan>" } else { "" });
                out.push_str("<tspan");
                out.push_str(&w.look.says);
                out.push('>');
            }
            if w.apart && i > 0 {
                out.push(' ');
            }
            escape(&w.text, out);
            last = Some(w.look);
        }
        out.push_str("</tspan></text>");
    }
}
/// All that is written in it, in the order of the page.
fn words(vm: &mut Vm, n: NodeId) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut looks: HashMap<NodeId, Rc<Look>> = HashMap::new();
    let (mut first, mut apart) = (true, false);
    let mut work: Vec<(NodeId, bool)> = kids(vm, n);
    while let Some((c, is_end)) = work.pop() {
        if is_end {
            first = true;
            continue;
        }
        let text = match &page(vm).dom.node(c).data {
            Data::Text(t) => t.to_str().to_string(),
            Data::Element(e) if e.name.ns == ns!(html) => {
                if matches!(&*e.name.local, "script" | "style" | "template") {
                    continue;
                }
                if &*e.name.local == "br" {
                    first = true;
                    continue;
                }
                let display = get(vm, (c, 0), P::Display);
                if &*display == "none" || &*get(vm, (c, 0), P::Visibility) == "hidden" {
                    continue;
                }
                if !display.starts_with("inline") && &*display != "contents" {
                    first = true;
                    work.push((c, true));
                }
                work.extend(kids(vm, c));
                continue;
            }
            _ => continue,
        };
        let Some(up) = page(vm).dom.parent(c) else {
            continue;
        };
        let look = match looks.get(&up) {
            Some(l) => l.clone(),
            None => {
                let l = Rc::new(look(vm, up, n));
                looks.insert(up, l.clone());
                l
            }
        };
        for part in text.split_inclusive(char::is_whitespace) {
            let word = part.trim_end();
            if !word.is_empty() {
                if out.len() >= MOST {
                    return out;
                }
                let width = crate::fonts::measure(vm, &look.font, word);
                out.push(Word {
                    text: word.to_string(),
                    look: look.clone(),
                    width: width.map_or(look.size * 0.5 * word.len() as f32, |w| w[0] as f32),
                    apart: apart && !first,
                    first,
                });
                (first, apart) = (false, false);
            }
            apart |= word.len() < part.len();
        }
    }
    out
}
/// The last one comes first, as it is taken from the end.
fn kids(vm: &mut Vm, n: NodeId) -> Vec<(NodeId, bool)> {
    let all = page(vm).dom.children(n).map(|c| (c, false));
    let mut all: Vec<_> = all.collect();
    all.reverse();
    all
}
fn fill(c: Color, out: &mut String) {
    let [r, g, b, a] = c.0;
    attribute("fill", &format!("rgb({r},{g},{b})"), out);
    if a < 255 {
        attribute("fill-opacity", &(f32::from(a) / 255.0).to_string(), out);
    }
}
/// The ground that a text has from the nearest boxes around it, up to the
/// drawing. Those far out are not asked, as each text would ask them again.
fn ground(vm: &mut Vm, n: NodeId, end: NodeId) -> Option<(Color, bool)> {
    let mut at = Some(n);
    for _ in 0..8 {
        let n = at.filter(|n| *n != end)?;
        let color = read::color(&cascade::named(vm, (n, 0), "background-color"));
        if let Some(c) = color.filter(|c| c.0[3] > 0) {
            let display = cascade::named(vm, (n, 0), "display");
            return Some((c, !display.starts_with("inline")));
        }
        at = page(vm).dom.parent(n);
    }
    None
}
fn look(vm: &mut Vm, n: NodeId, end: NodeId) -> Look {
    let ground = ground(vm, n, end);
    let mut of = |p: &str| cascade::named(vm, (n, 0), p);
    let [family, size, weight, style] =
        ["font-family", "font-size", "font-weight", "font-style"].map(&mut of);
    let [line, space, align, under] = [
        "line-height",
        "white-space-collapse",
        "text-align",
        "text-decoration-line",
    ]
    .map(&mut of);
    let wrap = of("text-wrap-mode");
    let color = read::color(&of("color")).unwrap_or(Color([0, 0, 0, 255]));
    let px = read::px(&size);
    let mut says = String::new();
    fill(color, &mut says);
    attribute("font-family", &family, &mut says);
    attribute("font-size", &px.to_string(), &mut says);
    attribute("font-weight", &weight, &mut says);
    attribute("font-style", &style, &mut says);
    if &*under != "none" {
        attribute("text-decoration", &under, &mut says);
    }
    let line = match line.strip_suffix("px") {
        Some(_) => read::px(&line),
        None => line.parse::<f32>().map_or(px * 1.2, |t| t * px),
    };
    Look {
        says,
        font: format!("{style} {weight} {size} {family}"),
        size: px,
        line,
        ground,
        whole: &*wrap == "nowrap" || space.starts_with("preserve"),
        before: match &*align {
            "center" | "-webkit-center" => 0.5,
            "right" | "end" | "-webkit-right" => 1.0,
            _ if is_centered(vm, n) => 0.5,
            _ => 0.0,
        },
    }
}
fn first_in(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    dom.children(n).find(|c| dom.element(*c).is_some())
}
fn is_centered(vm: &mut Vm, n: NodeId) -> bool {
    let up = page(vm).dom.parent(n);
    [Some(n), up].into_iter().flatten().any(|n| {
        page(vm).dom.element(n).is_some()
            && cascade::named(vm, (n, 0), "display").contains("flex")
            && cascade::named(vm, (n, 0), "justify-content").contains("center")
    })
}
/// Whether one of the first boxes puts what is in it in the middle.
fn in_middle(vm: &mut Vm, n: NodeId) -> bool {
    let first = first_in(vm, n);
    let second = first.and_then(|f| first_in(vm, f));
    [first, second].into_iter().flatten().any(|n| {
        let display = cascade::named(vm, (n, 0), "display");
        let line = match &*display {
            "table-cell" => "vertical-align",
            d if d.contains("flex") || d.contains("grid") => "align-items",
            _ => return false,
        };
        let v = cascade::named(vm, (n, 0), line);
        v.contains("middle") || v.contains("center")
    })
}
