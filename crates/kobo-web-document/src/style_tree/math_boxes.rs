//! Geometry for measurable `MathML` space, padding, row and script boxes.
//! Keep normal token text in the inline typesetter. Do not rewrite the DOM.
use super::{Display, Length, Margin, Position, StyledNode};
use std::collections::BTreeMap;

const LIMIT: i32 = 16_384;
#[derive(Clone, Copy, Default)]
pub(super) struct Attributes {
    width: Option<i32>,
    ascent: Option<i32>,
    depth: Option<i32>,
    left: Option<i32>,
    right: Option<i32>,
    shift: i32,
}
impl Attributes {
    pub fn read<'a>(get: impl Fn(&str) -> Option<&'a str>, em: u32) -> Self {
        let dimension = |key: &str| {
            let raw = get(key)?.trim();
            let n = if let Some(units) = raw.strip_suffix("em") {
                units.parse::<f64>().ok()? * f64::from(em)
            } else if raw == "0" {
                0.
            } else {
                raw.strip_suffix("px")?.parse::<f64>().ok()?
            };
            #[allow(
                clippy::cast_possible_truncation,
                reason = "Finite offsets are bounded to the layout limit before rounding"
            )]
            (n.abs() <= f64::from(LIMIT)).then(|| n.round() as i32)
        };
        Self {
            width: dimension("width").filter(|&v| v >= 0),
            ascent: dimension("height").filter(|&v| v >= 0),
            depth: dimension("depth").filter(|&v| v >= 0),
            left: dimension("lspace"),
            right: dimension("rspace"),
            shift: dimension("voffset").unwrap_or(0),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Size {
    width: i32,
    ascent: i32,
    depth: i32,
}
impl Size {
    fn height(self) -> i32 {
        self.ascent + self.depth
    }
    fn fits(self) -> bool {
        self.width <= LIMIT && self.height() <= LIMIT
    }
}
fn pixels(v: Length, default: i32) -> i32 {
    if let Length::Px(px) = v {
        i32::try_from(px).unwrap_or(i32::MAX).min(LIMIT)
    } else {
        default
    }
}
fn place(node: &mut StyledNode, left: i32, top: i32) {
    node.style.positioned.position = Position::Absolute;
    node.style.positioned.offsets = [
        Margin::Px(top),
        Margin::Auto,
        Margin::Auto,
        Margin::Px(left),
    ];
}
fn fit(node: &mut StyledNode, size: Size) {
    let style = &mut node.style;
    style.display = Display::Block;
    if style.positioned.position == Position::Static {
        style.positioned.position = Position::Relative;
    }
    style.width = Length::Px(size.width.unsigned_abs());
    style.height = Length::Px(size.height().unsigned_abs());
}
fn children(nodes: &[StyledNode], index: usize) -> Vec<usize> {
    nodes[index]
        .children
        .iter()
        .copied()
        .filter(|&id| {
            nodes[id].style.display != Display::None
                && !nodes[id]
                    .text
                    .as_deref()
                    .is_some_and(|s| s.trim().is_empty())
        })
        .collect()
}

// Occupancy and track sizes are bounded independently of author spans.
// Resolve single-track minima first, then distribute any spanning deficit.
fn table(nodes: &mut [StyledNode], rows: &[usize], sizes: &[Option<Size>]) -> Option<Size> {
    const MAX: usize = 64;
    if rows.is_empty() || rows.len() > MAX {
        return None;
    }
    let mut occupied = [0; MAX];
    let mut widths = [0i32; MAX];
    let mut heights = [0i32; MAX];
    let mut cells = Vec::new();
    for (y, &row) in rows.iter().enumerate() {
        if nodes[row].tag != "mtr" {
            return None;
        }
        let mut x = 0;
        for cell in children(nodes, row) {
            if nodes[cell].tag != "mtd" {
                return None;
            }
            let size = sizes[cell]?;
            let (cols, lines) = nodes[cell].table_span;
            let cols = usize::try_from(cols.max(1)).ok()?;
            let lines = if lines == 0 {
                rows.len() - y
            } else {
                usize::try_from(lines).ok()?.min(rows.len() - y)
            };
            while *occupied.get(x)? > y {
                x += 1;
            }
            let stop = x.checked_add(cols)?;
            let span = occupied.get_mut(x..stop)?;
            if span.iter().any(|&end| end > y) {
                return None;
            }
            span.fill(y + lines);
            cells.push((cell, x, y, cols, lines, size));
            x = stop;
        }
    }
    if cells.is_empty() {
        return None;
    }
    let distribute = |tracks: &mut [i32], required: i32| {
        let mut missing = required - tracks.iter().sum::<i32>();
        for (idx, t) in tracks.iter_mut().rev().enumerate().rev() {
            let add = missing.max(0) / i32::try_from(idx + 1).unwrap_or(1);
            *t += add;
            missing -= add;
        }
    };
    cells.sort_by_key(|c| c.3);
    for &(_, x, _, cols, _, size) in &cells {
        distribute(&mut widths[x..x + cols], size.width);
    }
    cells.sort_by_key(|c| c.4);
    for &(_, _, y, _, lines, size) in &cells {
        distribute(&mut heights[y..y + lines], size.height());
    }
    let size = Size {
        width: widths.iter().sum(),
        ascent: heights.iter().sum(),
        depth: 0,
    };
    if !size.fits() {
        return None;
    }
    for (y, &row) in rows.iter().enumerate() {
        fit(
            &mut nodes[row],
            Size {
                ascent: heights[y],
                ..size
            },
        );
        place(&mut nodes[row], 0, heights[..y].iter().sum());
    }
    for (cell, x, _, _, _, _) in cells {
        place(&mut nodes[cell], widths[..x].iter().sum(), 0);
    }
    Some(size)
}

// A standalone row of tokens and simple fractions can be drawn without
// replacing adjacent prose. Measure conservatively in ems and center each
// operand over the rule. Nested mixed equations stay in the token flow.
fn fractions(nodes: &mut [StyledNode], root: usize) {
    use crate::computed_style::{BorderStyle, TextAlign};
    let mut row = children(nodes, root);
    if row.len() == 1 && nodes[row[0]].tag == "mrow" {
        row = children(nodes, row[0]);
    }
    if !row.iter().any(|&id| nodes[id].tag == "mfrac") || row.len() > 64 {
        return;
    }
    let em = nodes[root].style.font_size.clamp(8, 128);
    let inline = nodes[root].style.display == Display::Inline;
    // Inline numerators and denominators enter the first script style.
    // Measure them at the same reduced size used to paint their glyphs.
    let script = if inline { (em * 71 / 100).max(8) } else { em };
    let token = |id: usize, size: u32| {
        let node = &nodes[id];
        if !matches!(node.tag.as_str(), "mi" | "mn" | "mo" | "mtext") || node.children.len() != 1 {
            return None;
        }
        let text = nodes[node.children[0]].text.as_ref()?;
        let count = u32::try_from(text.chars().count()).ok()?;
        (count <= 32).then_some((count * size * 3 / 4).max(size / 2))
    };
    let mut items = Vec::new();
    let mut width = 0;
    for &id in &row {
        let (w, parts) = if nodes[id].tag == "mfrac" {
            let ids = children(nodes, id);
            let [a, b] = ids.as_slice() else {
                return;
            };
            let (Some(aw), Some(bw)) = (token(*a, script), token(*b, script)) else {
                return;
            };
            (aw.max(bw) + em / 4, Some([*a, *b]))
        } else if let Some(w) = token(id, em) {
            (w, None)
        } else {
            return;
        };
        items.push((id, width, w, parts));
        width += w;
    }
    if width > 16384 {
        return;
    }
    nodes[root].style.page.inline_math = nodes[root].style.display == Display::Inline;
    let h = script + 4;
    let row_id = nodes[row[0]].parent.unwrap_or(root);
    if row_id != root {
        nodes[root].children = vec![row_id];
    }
    nodes[row_id].children = row;
    for id in [root, row_id] {
        if nodes[id].style.display == Display::None {
            return;
        }
        nodes[id].style.display = Display::Block;
        if nodes[id].style.positioned.position == Position::Static {
            nodes[id].style.positioned.position = Position::Relative;
        }
        nodes[id].style.width = Length::Px(width);
        nodes[id].style.height = Length::Px(2 * h + 1);
    }
    for (id, x, w, parts) in items {
        place(
            &mut nodes[id],
            i32::try_from(x).unwrap_or_default(),
            if parts.is_some() {
                0
            } else {
                i32::try_from(h / 2).unwrap_or_default()
            },
        );
        let style = &mut nodes[id].style;
        style.display = Display::Block;
        style.width = Length::Px(w);
        style.text_align = TextAlign::Center;
        if let Some([a, b]) = parts {
            // Leave the fraction's own background visible around the
            // numerator and denominator. The rule spans the full width.
            nodes[id].style.height = Length::Px(2 * h + 1);
            nodes[id].children = vec![a, b];
            for n in [a, b] {
                let tid = nodes[n].children[0];
                if nodes[tid].style.font_size == em {
                    nodes[tid].style.font_size = script;
                }
                let s = &mut nodes[n].style;
                if s.font_size == em {
                    s.font_size = script;
                }
                s.display = Display::Block;
                let gap = (em / 8).min(w / 2);
                s.width = Length::Px(w - 2 * gap);
                s.margin_left = Margin::Px(i32::try_from(gap).unwrap_or_default());
                s.height = Length::Px(h);
                s.text_align = TextAlign::Center;
            }
            nodes[a].style.decor.border_width[2] = 1;
            nodes[a].style.decor.border_style[2] = BorderStyle::Solid;
        }
    }
}
fn tokens(nodes: &mut [StyledNode], i: usize) {
    let italic = nodes[i].tag == "mi";
    let Some(&id) = nodes[i].children.first() else {
        return;
    };
    let Some(text) = &mut nodes[id].text else {
        return;
    };
    // Invisible function application / multiplication operators have no
    // ink. Use the italic Latin letter when the math italic h is absent.
    text.retain(|c| !matches!(c, '⁡'..='⁤'));
    if italic && text == "ℎ" {
        *text = "h".into();
        nodes[id].style.font_style = crate::computed_style::FontStyle::Italic;
    }
}

// Operator spacing belongs outside the token background. A script or
// fraction attachment does not introduce row space between its operands.
fn operator(nodes: &mut [StyledNode], i: usize, attr: Attributes) {
    let [id] = nodes[i].children.as_slice() else {
        return;
    };
    let id = *id;
    let Some(text) = nodes[id].text.as_deref() else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let em = i32::try_from(nodes[i].style.font_size.clamp(1, 256)).unwrap_or(16);
    let units = match text {
        "*" | "∗" | "⋅" | "·" | "×" | "÷" => 3,
        "+" | "-" | "−" | "±" | "∓" => 4,
        "=" | "<" | ">" | "≥" | "≤" | "≠" | "≈" | "≡" => 5,
        _ => 0,
    };
    let mut child = i;
    let mut offset = 0;
    let mut compact = false;
    let mut gap = true;
    let mut phantom = false;
    // Walk only through the compact embellishment chain, with a fixed
    // bound even for adversarial nested markup.
    for _ in 0..24 {
        let Some(parent) = nodes[child].parent else {
            break;
        };
        let tag = nodes[parent].tag.as_str();
        if tag == "math" {
            break;
        }
        if tag == "mphantom" {
            phantom = true;
        }
        if matches!(
            tag,
            "msub"
                | "msup"
                | "msubsup"
                | "mmultiscripts"
                | "mover"
                | "munder"
                | "munderover"
                | "mfrac"
                | "mroot"
                | "msqrt"
        ) {
            let position = nodes[parent]
                .children
                .iter()
                .take(64)
                .filter(|&&k| nodes[k].text.as_ref().is_none_or(|t| !t.trim().is_empty()))
                .position(|&k| k == child)
                .unwrap_or(0);
            if position > 0 || tag == "msqrt" {
                gap = false;
            }
            if position > 0 && !matches!(tag, "mfrac" | "msqrt") {
                compact = true;
                offset += match (tag, position) {
                    ("msub" | "munder", _) | ("msubsup" | "munderover", 1) => em / 4,
                    ("mmultiscripts", n) if n % 2 == 1 => em / 4,
                    _ => -em / 3,
                };
            }
        }
        child = parent;
    }
    // Only inline tokens need advances here. A fraction already positioned
    // by the measurable box pass owns the width of its two operands.
    let default = (em * units + 9) / 18;
    let parent = nodes[i].style;
    let style = &mut nodes[id].style;
    style.page.operator_shift = Some(i16::try_from(offset).unwrap_or(0));
    style.positioned.hidden |= phantom;
    if compact {
        style.font_size = (style.font_size * 71 / 100).max(8);
    }
    if gap && parent.display == Display::Inline {
        style.margin_left = Margin::Px(attr.left.unwrap_or(default).max(0));
        style.margin_right = Margin::Px(attr.right.unwrap_or(default).max(0));
    }
    style.background_color = parent.used_background_color();
    nodes[i].style.background_color = None;
    nodes[i].style.background_current_color = false;
}

pub(super) fn layout(nodes: &mut [StyledNode], attrs: &BTreeMap<usize, Attributes>) {
    for i in 0..nodes.len() {
        match nodes[i].tag.as_str() {
            "mo" => {
                tokens(nodes, i);
                operator(nodes, i, attrs.get(&i).copied().unwrap_or_default());
            }
            "mi" => tokens(nodes, i),
            "math" => fractions(nodes, i),
            _ => {}
        }
        if nodes[i].tag == "semantics" {
            let first = children(nodes, i).first().copied();
            nodes[i].children.retain(|&child| Some(child) == first);
        }
    }
    if attrs.is_empty() {
        return;
    }
    let mut sizes = vec![None; nodes.len()];
    for i in (0..nodes.len()).rev() {
        let node = &nodes[i];
        if node.style.display == Display::None {
            continue;
        }
        let padded = node.tag == "mpadded";
        let scripts = match node.tag.as_str() {
            "math" | "mspace" | "mrow" | "mpadded" | "mtd" | "mtable" => 0,
            "munder" | "mover" => 2,
            "munderover" => 3,
            _ => continue,
        };
        let mut kids = children(nodes, i);
        if node.tag == "mtable" {
            if let Some(size) = table(nodes, &kids, &sizes) {
                fit(&mut nodes[i], size);
                sizes[i] = Some(size);
            }
            continue;
        }
        let space = node.tag == "mspace";
        if space {
            kids.clear();
        }
        if (kids.is_empty() && !space && !padded)
            || (scripts > 0 && kids.len() != scripts)
            || kids.iter().any(|&id| sizes[id].is_none())
        {
            continue;
        }
        if matches!(node.tag.as_str(), "mover" | "munderover") {
            kids.rotate_right(1);
        }
        let mut size = Size::default();
        for &k in &kids {
            let child = sizes[k].unwrap();
            if scripts > 0 {
                size.width = size.width.max(child.width);
                size.ascent = size.ascent.saturating_add(child.height());
            } else {
                size.width = size.width.saturating_add(child.width);
                size.ascent = size.ascent.max(child.ascent);
                size.depth = size.depth.max(child.depth);
            }
        }
        let a = attrs.get(&i).copied().unwrap_or_default();
        size.width = pixels(node.style.width, a.width.unwrap_or(size.width));
        size.ascent = pixels(node.style.height, a.ascent.unwrap_or(size.ascent));
        size.depth = a.depth.unwrap_or(size.depth);
        if !size.fits() {
            continue;
        }
        let mut left = a.left.unwrap_or(0);
        let mut top = 0;
        for &k in &kids {
            let child = sizes[k].unwrap();
            if scripts > 0 {
                place(&mut nodes[k], size.width / 2 - child.width / 2, top);
                top += child.height();
            } else {
                place(&mut nodes[k], left, size.ascent - child.ascent - a.shift);
                left += child.width;
            }
        }
        nodes[i].children = kids;
        fit(&mut nodes[i], size);
        sizes[i] = Some(size);
    }
}
