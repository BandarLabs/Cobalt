//! Reading `MathML` as a line of text.
//!
//! A paper is mostly prose with formulae set into it, and the formulae are
//! `MathML` by the time they reach a reader: arXiv renders LaTeX with `LaTeXML`,
//! which emits presentation `MathML` wrapped in `<semantics>` alongside an
//! `<annotation encoding="application/x-tex">` holding the original source.
//!
//! Stripping the tags and keeping the text, which is what a general HTML
//! converter does, produces *both* -- the rendered form and the LaTeX, run
//! together with no space between them. `4\times` came out as `44\times` and
//! `\sim 14\times` as `14\sim 14\times`. Every number in every formula was
//! doubled and every operator arrived as a backslash command. That is not a
//! rendering that needs improving; it is two renderings on top of each other.
//!
//! So the element is read rather than stripped. The annotation is dropped, the
//! presentation is walked, and what comes back is one line of characters.
//!
//! # Why not the LaTeX
//!
//! The annotation is right there and is what the author wrote, which makes it
//! tempting. But it is source, not text:
//! `\displaystyle\theta^{*}_{q,a^{*}(q)}(N)=\operatorname{argmax}_{\theta}` is
//! harder to read than the thing it describes. The presentation markup already
//! carries the characters an author would have used -- `θ`, `∗`, `=` -- and
//! only the structure needs saying.
//!
//! # Why some of the structure is written in ASCII
//!
//! Unicode has superscripts and subscripts, and `10⁻³` reads better than
//! `10^(-3)` to everybody. They are also sparse: there is no subscript `q`
//! and no superscript `θ`. So a script made only of characters that have a
//! small form is written in them, and any other is spelled with `^` or `_`
//! and grouped with parentheses when it is longer than a single character.
//! Never half of one and half of the other. The faces the reader draws with
//! have every small character the table in `scripts` names.

mod alphabets;
#[cfg(feature = "raster")]
mod lines;
mod presentation;
mod scripts;
mod written;

pub use written::text as written;

/// Sets a formula the way its author's typesetter would have.
///
/// Takes the LaTeX the converter left beside the markup and returns a PNG of
/// the formula laid out properly: a fraction with a rule through it, a radical
/// with a hood over its argument, a sum with its limits above and below. The
/// alternative this replaces is a line of text that spells the same formula
/// sideways, which is readable but is not mathematics.
///
/// `em` is the size of the surrounding text in pixels, because a formula that
/// does not match the line it interrupts is worse than one set plainly.
///
/// Returns `None` when the source will not parse or will not draw. There is no
/// half-drawn formula: the caller is expected to fall back to [`render`],
/// which cannot fail.
#[cfg(feature = "raster")]
#[must_use]
pub fn raster(latex: &str, em: f32) -> Option<Vec<u8>> {
    raster_style(latex, em, false)
}

/// Use text style for limits and fractions that share a line with prose.
/// Reject oversize inline rasters before the renderer allocates an RGBA canvas.
#[cfg(feature = "raster")]
#[must_use]
pub fn raster_inline(latex: &str, em: f32) -> Option<Vec<u8>> {
    raster_style(latex, em, true)
}

/// The line of prose a formula is set into, in pixels from the line's top.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Line {
    /// From one baseline to the next.
    pub height: u32,
    /// From the top of the line to the baseline its letters stand on.
    pub baseline: u32,
}

/// The place on the page a formula is typeset for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// The size of the text around the formula, in pixels.
    pub em: f32,
    /// The widest the picture may be.
    pub width: u32,
    /// The tallest it may be when it stands on its own.
    pub height: u32,
    /// The line it shares with words, or nothing when it stands on its own.
    pub line: Option<Line>,
}

/// The smallest a formula is set, in pixels to the em. Below this it is a
/// smudge on the panel, and the line of text it would replace says more.
#[cfg(feature = "raster")]
const SMALLEST_EM: f32 = 6.0;

/// Typesets a formula at the size it will be shown.
///
/// Nothing is left for the page to scale afterwards. A picture drawn large
/// and brought down has every stroke resampled, and strokes a pixel or two
/// wide come out grey where the letters beside them are black. So a formula
/// too tall for its line, or too wide for the column it shares with words, is
/// set in smaller type here instead of being shrunk there. One standing on
/// its own is broken over several lines first; see [`lines`].
///
/// A formula sharing a line with words stands on their baseline. The page
/// centres an inline picture on its line and is not told where the baseline
/// inside it runs, so the picture carries enough blank paper above or below
/// the ink for the centre of the one to put the baseline of the other in
/// place.
#[cfg(feature = "raster")]
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn raster_in(latex: &str, room: &Room) -> Option<Vec<u8>> {
    use ratex_layout::to_display_list;
    use ratex_render::{render_to_png, RenderOptions};

    let tree = read(latex)?;
    let mut set = set_type(&tree, room.line.is_some())?;
    // One blank pixel round an inline formula, for the edge of a stroke that
    // falls between two pixels. Any more would be read as a space.
    let padding = if room.line.is_some() {
        1.0
    } else {
        room.em / 8.0
    };
    let mut em = room.em;
    // A pixel short, because the picture's width is rounded up to a whole one.
    let widest = room.width as f32 - 2.0 * padding - 1.0;
    let mut whole = widest / (set.width as f32 * em);
    if room.line.is_none() {
        let tallest = room.height as f32 - 2.0 * padding - 1.0;
        whole = whole.min(tallest / (set.total_height() as f32 * em));
        let page = lines::Page {
            em: f64::from(em),
            width: f64::from(widest),
            height: f64::from(tallest),
        };
        if f64::from(whole) < lines::LEAST_WHOLE {
            if let Some((over, size)) = lines::broken(&tree, page, f64::from(whole)) {
                set = over;
                whole = size as f32;
            }
        }
    }
    if whole < 1.0 {
        em *= whole;
    }
    let (height, depth) = (set.height as f32, set.depth as f32);
    if let Some(line) = room.line {
        let tallest = line.height as f32 - 2.0 * padding;
        // Each part is rounded up to a whole pixel, so the two pixels that can
        // add are left out of what the ink may fill.
        if (height * em).ceil() + (depth * em).ceil() > tallest {
            em = (tallest - 2.0) / (height + depth);
        }
        if !em.is_finite() || em < SMALLEST_EM {
            return None;
        }
        let (above, below) = stand_on_baseline(height * em, depth * em, tallest, line);
        set.height = f64::from(above / em);
        // A hair short, so that rounding cannot add a row of pixels and move
        // the centre by half of one.
        set.depth = f64::from((below - 0.02) / em);
    }
    if !em.is_finite() || em < SMALLEST_EM {
        return None;
    }
    render_to_png(
        &to_display_list(&set),
        &RenderOptions {
            font_size: em,
            padding,
            ..RenderOptions::default()
        },
    )
    .ok()
}

/// How far a picture has to reach above and below the baseline of the ink in
/// it, so that centring it on `line` puts that baseline on the line's own.
#[cfg(feature = "raster")]
#[allow(clippy::cast_precision_loss)]
fn stand_on_baseline(height: f32, depth: f32, tallest: f32, line: Line) -> (f32, f32) {
    let (height, depth) = (height.ceil(), depth.ceil());
    let lift = 2.0 * line.baseline as f32 - line.height as f32;
    let (above, below) = if height - depth < lift {
        (depth + lift, depth)
    } else {
        (height, height - lift)
    };
    if above + below <= tallest {
        return (above, below);
    }
    // Too little of the line left to do it exactly: the ink is what matters,
    // so it gets the whole line and sits as near its baseline as it fits.
    let above = above.min(tallest - depth).max(height);
    (above, (tallest - above).max(depth))
}

#[cfg(feature = "raster")]
fn raster_style(latex: &str, em: f32, inline: bool) -> Option<Vec<u8>> {
    use ratex_layout::to_display_list;
    use ratex_render::{render_to_png, RenderOptions};

    let list = to_display_list(&set_type(&read(latex)?, inline)?);
    if inline
        && (!(1.0..=64.0).contains(&em)
            || (list.width + 0.25) * f64::from(em) > 960.0
            || (list.height + list.depth + 0.25) * f64::from(em) > 160.0)
    {
        return None;
    }
    // A formula is ink on the page like the text around it, so it is drawn on
    // white and left for the picture pipeline to dither with everything else.
    render_to_png(
        &list,
        &RenderOptions {
            font_size: em,
            padding: em / 8.0,
            ..RenderOptions::default()
        },
    )
    .ok()
}

/// Reads a formula's source into the tree the typesetter lays out.
#[cfg(feature = "raster")]
fn read(latex: &str) -> Option<Vec<ratex_parser::ParseNode>> {
    // A second name for the double-struck letters, from a package the parser
    // does not carry.
    let latex = &latex.replace(r"\mathds", r"\mathbb");
    ratex_parser::parser::parse(latex)
        .or_else(|error| {
            // LaTeXML leaves an empty optional alignment after array even
            // where the renderer expects the mandatory column list directly.
            if !latex.contains(r"\begin{array}[]") {
                return Err(error);
            }
            ratex_parser::parser::parse(&latex.replace(r"\begin{array}[]", r"\begin{array}"))
        })
        .ok()
}

/// Lays a formula out in ems, in the style of a sentence or of a display.
#[cfg(feature = "raster")]
fn set_type(tree: &[ratex_parser::ParseNode], inline: bool) -> Option<ratex_layout::LayoutBox> {
    use ratex_layout::{layout, LayoutOptions};
    use ratex_types::math_style::MathStyle;

    let options = LayoutOptions {
        style: if inline {
            MathStyle::Text
        } else {
            MathStyle::Display
        },
        ..LayoutOptions::default()
    };
    let set = layout(tree, &options);
    every_glyph_is_ours(&set).then_some(set)
}

/// Whether the faces this carries can draw every character of a formula.
///
/// One they cannot is left out of the picture without a word: a blank as wide
/// as the letter, in an equation that then says something else. The renderer
/// looks through the machine's own fonts first, so a computer hides this and a
/// reader, which has none of them, does not. A formula refused here is set
/// from its other spelling, or read as the words it stands for.
#[cfg(feature = "raster")]
fn every_glyph_is_ours(set: &ratex_layout::LayoutBox) -> bool {
    use ratex_font::{get_char_metrics, FontId};
    use ratex_types::display_item::DisplayItem;

    ratex_layout::to_display_list(set)
        .items
        .iter()
        .all(|item| match item {
            DisplayItem::GlyphPath {
                font, char_code, ..
            } => {
                char::from_u32(*char_code).is_some_and(char::is_whitespace)
                    || FontId::parse(font)
                        .into_iter()
                        .chain([FontId::MainRegular])
                        .any(|face| get_char_metrics(face, *char_code).is_some())
            }
            _ => true,
        })
}

/// Renders one `<math>` element as a line of text.
///
/// Takes the whole element, opening tag included, and returns what should
/// stand in its place. Anything it cannot make sense of comes back as the
/// characters it found, which is what the converter would have produced
/// anyway: this can leave a formula plain but never blanks one.
#[must_use]
pub fn render(element: &str) -> String {
    linear(element, &parse(inner(element)))
}

/// The searchable spelling and a typesetting source derived from `MathML`.
/// The second spelling is only used if the author's TeX fails to draw.
#[must_use]
pub fn with_presentation(element: &str) -> (String, Option<String>) {
    let nodes = parse(inner(element));
    (linear(element, &nodes), presentation::formula(&nodes))
}

fn linear(element: &str, nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        draw(node, &mut out);
    }
    // Formulae are set into a sentence, so what is returned is joined to the
    // words either side of it and cannot carry the layout whitespace the
    // markup was indented with.
    let drawn = apply_functions(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // A trailing operator has no right-hand side to hang on, and `LaTeXML`
    // answers that by leaving it out of the rendering altogether: `4\times`
    // arrives as the presentation `<mn>4</mn>` and nothing else. The paper's
    // own abstract claims a speed-up of "4x", so dropping the operator loses
    // the claim. Where the source says everything the rendering said and more,
    // the source is the one that kept it.
    let source = from_source(element);
    if !source.is_empty() && source.len() > drawn.len() && source.starts_with(&drawn) {
        return source;
    }
    drawn
}

/// Sets a function apart from what it is applied to: `log m` and `log(m)`.
///
/// `MathML` marks the place with a character that prints nothing, which is
/// carried this far so that both of its sides can be seen. Dropped where it
/// stood, `\log m\log n` became the word `logmlogn`.
fn apply_functions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(APPLIED) {
        out.push_str(before);
        // A function name after a letter is a word of its own as well, but
        // where that name began is not marked; one before it is.
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '√' || c == '|') {
            out.push(' ');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The character `MathML` puts between a function and its argument.
const APPLIED: char = '\u{2061}';

/// The commands that turn up as a formula's whole content.
///
/// Short on purpose. This is not a LaTeX reader -- it exists for the fragments
/// `LaTeXML` declines to render, which are lone operators and relations, and a
/// command missing from here simply leaves the rendering as it was.
const COMMANDS: [(&str, &str); 18] = [
    ("\\leqslant", "≤"),
    ("\\geqslant", "≥"),
    ("\\times", "\u{d7}"),
    ("\\sim", "~"),
    ("\\approx", "\u{2248}"),
    ("\\leq", "\u{2264}"),
    ("\\geq", "\u{2265}"),
    ("\\neq", "\u{2260}"),
    ("\\pm", "\u{b1}"),
    ("\\cdot", "\u{b7}"),
    ("\\to", "\u{2192}"),
    ("\\rightarrow", "\u{2192}"),
    ("\\infty", "\u{221e}"),
    ("\\ll", "\u{226a}"),
    ("\\gg", "\u{226b}"),
    ("\\percent", "%"),
    ("\\%", "%"),
    ("\\ ", " "),
];

/// Reads the LaTeX the element carries alongside its rendering.
///
/// Returns nothing unless the whole of it is plain characters and commands
/// from [`COMMANDS`]. Anything with structure in it -- a fraction, a
/// subscript, a brace group -- is a formula the presentation markup renders
/// better than this could, so it is left to the presentation.
fn from_source(element: &str) -> String {
    let Some(start) = element.find("<annotation") else {
        return String::new();
    };
    let after = &element[start..];
    let Some(open) = after.find('>') else {
        return String::new();
    };
    let Some(close) = after.find("</annotation") else {
        return String::new();
    };
    if open + 1 > close {
        return String::new();
    }
    let source = crate::decode_entities(&after[open + 1..close]);
    let mut out = String::new();
    let mut rest = source.as_str();
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some((command, replacement)) = COMMANDS
            .iter()
            .filter(|(command, _)| {
                tail.strip_prefix(command).is_some_and(|suffix| {
                    // A control word ends at the first non-letter. Never
                    // paste an unknown command's suffix onto an operator.
                    !command.ends_with(|c: char| c.is_ascii_alphabetic())
                        || !suffix.starts_with(|c: char| c.is_ascii_alphabetic())
                })
            })
            // The longest match, so that `\rightarrow` is not read as `\r`.
            .max_by_key(|(command, _)| command.len())
        else {
            return String::new();
        };
        out.push_str(replacement);
        rest = &tail[command.len()..];
    }
    out.push_str(rest);
    if out.contains(['{', '}', '^', '_']) {
        return String::new();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The content between a `<math>` tag and its closing tag.
fn inner(element: &str) -> &str {
    let after = element
        .find('>')
        .map_or(element, |at| &element[at.saturating_add(1)..]);
    match after.rfind("</math") {
        Some(at) => &after[..at],
        None => after,
    }
}

/// One piece of the markup: characters, or an element holding more pieces.
#[derive(Debug)]
enum Node {
    Text(String),
    Elem { name: String, children: Vec<Node> },
}

/// Builds the tree.
///
/// Forgiving in the same way the rest of this crate is: an unclosed element
/// simply owns what follows it, and a closing tag with nothing open is
/// ignored. Neither can lose the characters around it.
fn parse(markup: &str) -> Vec<Node> {
    let mut stack: Vec<(String, Vec<Node>)> = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut rest = markup;
    while let Some(at) = rest.find('<') {
        let text = &rest[..at];
        if !text.trim().is_empty() {
            push(&mut stack, &mut nodes, Node::Text(text.to_owned()));
        }
        let tail = &rest[at..];
        let Some(end) = tail.find('>') else {
            // A tag that never closes is a truncated tag, not prose. The text
            // before it has already been taken; clearing what is left is what
            // stops the loop taking it a second time on the way out.
            rest = "";
            break;
        };
        let inside = &tail[1..end];
        rest = &tail[end + 1..];
        let closing = inside.starts_with('/');
        let empty = inside.ends_with('/');
        let name = crate::element_name(inside);
        if name.is_empty() {
            continue;
        }
        if closing {
            // Unwind to the matching open element. A stray close is dropped
            // rather than allowed to collapse the whole stack.
            if let Some(at) = stack.iter().rposition(|(open, _)| *open == name) {
                while stack.len() > at {
                    let (open, children) = stack.pop().expect("checked by rposition");
                    push(
                        &mut stack,
                        &mut nodes,
                        Node::Elem {
                            name: open,
                            children,
                        },
                    );
                }
            }
        } else if empty {
            push(
                &mut stack,
                &mut nodes,
                Node::Elem {
                    name,
                    children: Vec::new(),
                },
            );
        } else {
            stack.push((name, Vec::new()));
        }
    }
    if !rest.trim().is_empty() {
        push(&mut stack, &mut nodes, Node::Text(rest.to_owned()));
    }
    while let Some((name, children)) = stack.pop() {
        push(&mut stack, &mut nodes, Node::Elem { name, children });
    }
    nodes
}

/// Adds a node to whatever is currently open, or to the top level.
fn push(stack: &mut [(String, Vec<Node>)], nodes: &mut Vec<Node>, node: Node) {
    match stack.last_mut() {
        Some((_, children)) => children.push(node),
        None => nodes.push(node),
    }
}

/// Writes one node.
fn draw(node: &Node, out: &mut String) {
    match node {
        Node::Text(text) => push_characters(text, out),
        Node::Elem { name, children } => draw_element(name, children, out),
    }
}

/// Writes the children of a node, in order.
fn draw_all(children: &[Node], out: &mut String) {
    for child in children {
        draw(child, out);
    }
}

/// Renders children to their own string, for the places that need to measure
/// what came back before deciding how to set it.
fn drawn(children: &[Node]) -> String {
    let mut out = String::new();
    draw_all(children, &mut out);
    out
}

fn draw_element(name: &str, children: &[Node], out: &mut String) {
    match name {
        // The LaTeX source, and the tag that introduces it. Dropping these is
        // the whole reason this module exists.
        "annotation" | "annotation-xml" => {}
        // `<semantics>` holds the presentation first and the annotation after,
        // so taking everything but the annotation is taking the presentation.
        "math" | "semantics" | "mrow" | "mstyle" | "mpadded" | "menclose" => {
            draw_all(children, out);
        }
        "msub" => script(children, out, "_"),
        "msup" => script(children, out, "^"),
        // Limits sit under and over their operator in print and after it in
        // a line, which is how they are read aloud either way, so they are set
        // exactly as a subscript and a superscript are -- unless what is set
        // over the base is an accent, which is a different thing wearing the
        // same markup. `\hat{x}` is `<mover><mi>x</mi><mo>^</mo></mover>`, and
        // read as a superscript it came out `x^^`: the marker this writes,
        // then the mark itself. The mark alone says it.
        "munder" => accented(children, out, "_"),
        "mover" => accented(children, out, "^"),
        "msubsup" => {
            let (base, rest) = children
                .split_first()
                .map_or((None, &[][..]), |(head, tail)| (Some(head), tail));
            if let Some(base) = base {
                draw(base, out);
            }
            if let Some(under) = rest.first() {
                attach(out, "_", &drawn(std::slice::from_ref(under)));
            }
            if let Some(over) = rest.get(1) {
                attach(out, "^", &drawn(std::slice::from_ref(over)));
            }
        }
        // A fraction is the one construction that cannot be written in a line
        // without saying where it ends, so both halves are grouped unless a
        // half is a single character.
        "mfrac" => {
            let top = children
                .first()
                .map(|node| drawn(std::slice::from_ref(node)));
            let bottom = children
                .get(1)
                .map(|node| drawn(std::slice::from_ref(node)));
            match (top, bottom) {
                (Some(top), Some(bottom)) => {
                    out.push_str(&grouped(&top));
                    out.push('/');
                    out.push_str(&grouped(&bottom));
                }
                (Some(only), None) | (None, Some(only)) => out.push_str(&only),
                (None, None) => {}
            }
        }
        "msqrt" => {
            out.push('\u{221a}');
            out.push_str(&grouped(&drawn(children)));
        }
        // A root's degree comes first in the markup and reads first in text.
        "mroot" => {
            let radicand = children
                .first()
                .map(|node| drawn(std::slice::from_ref(node)));
            let degree = children
                .get(1)
                .map(|node| drawn(std::slice::from_ref(node)));
            if let Some(degree) = degree {
                out.push_str(&degree);
            }
            out.push('\u{221a}');
            out.push_str(&grouped(&radicand.unwrap_or_default()));
        }
        "munderover" => draw_element("msubsup", children, out),
        // A table is a system of equations or a matrix. Rows are separated so
        // the reader can tell where one ends, since a line cannot stack them.
        "mtable" => {
            let rows: Vec<String> = children
                .iter()
                .map(|row| drawn(std::slice::from_ref(row)))
                .filter(|row| !row.trim().is_empty())
                .collect();
            out.push_str(&rows.join("; "));
        }
        "mtr" | "mlabeledtr" => {
            let cells: Vec<String> = children
                .iter()
                .map(|cell| drawn(std::slice::from_ref(cell)))
                .filter(|cell| !cell.trim().is_empty())
                .collect();
            out.push_str(&cells.join(" "));
        }
        // Everything unrecognised keeps its characters. A construction this
        // does not know is still text somebody wrote.
        _ => draw_all(children, out),
    }
}

/// Sets a base and the thing attached to it.
fn script(children: &[Node], out: &mut String, marker: &str) {
    let Some((base, rest)) = children.split_first() else {
        return;
    };
    draw(base, out);
    let attached = drawn(rest);
    attach(out, marker, &attached);
}

/// Sets what stands over or under a base, as an accent when it is one.
///
/// A hat and an exponent are the same markup in `MathML` and different things
/// on the page: `\hat{x}` and `x^{2}` are both a base with something raised
/// over it, and only the second is being raised. An accent is written as the
/// mark alone, which is what a reader without the drawn form has to go on.
fn accented(children: &[Node], out: &mut String, marker: &str) {
    let Some((base, rest)) = children.split_first() else {
        return;
    };
    let over = drawn(rest);
    let over = over.trim();
    draw(base, out);
    if is_accent(over) {
        out.push_str(over);
        return;
    }
    attach(out, marker, over);
}

/// Whether a string is one of the marks a typesetter sets over a letter.
///
/// The ones `LaTeXML` writes for `\hat`, `\bar`, `\tilde`, `\dot`, `\ddot`,
/// `\check`, `\breve`, `\acute`, `\grave` and `\vec`, in both the spacing and
/// the plain spellings it chooses between.
fn is_accent(over: &str) -> bool {
    const MARKS: [&str; 15] = [
        "^", "\u{2c6}", "\u{af}", "\u{203e}", "~", "\u{2dc}", "\u{2d9}", "\u{a8}", "\u{2c7}",
        "\u{2d8}", "\u{b4}", "`", "\u{2192}", "\u{20d7}", "\u{2015}",
    ];
    MARKS.contains(&over)
}

/// Raises or lowers an argument.
///
/// In small characters when all of it has them. Otherwise with `^` or `_`,
/// grouping when the argument is more than a single character so that `x^θy`
/// cannot be read as `x^(θy)`.
fn attach(out: &mut String, marker: &str, attached: &str) {
    let attached = attached.trim();
    if attached.is_empty() {
        return;
    }
    let small = if marker == "^" {
        scripts::raised(attached)
    } else {
        scripts::lowered(attached)
    };
    if let Some(small) = small {
        out.push_str(&small);
        return;
    }
    out.push_str(marker);
    out.push_str(&grouped(attached));
}

/// Parenthesises unless the text is a single character or already bracketed.
fn grouped(text: &str) -> String {
    let text = text.trim();
    // A number is one thing however many digits it takes.
    if text.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return text.to_owned();
    }
    if text.chars().take(2).count() < 2 {
        return text.to_owned();
    }
    if starts_and_ends_bracketed(text) {
        return text.to_owned();
    }
    format!("({text})")
}

/// Whether the text is already wrapped in one matched pair of brackets.
fn starts_and_ends_bracketed(text: &str) -> bool {
    let mut characters = text.chars();
    let (Some(first), Some(last)) = (characters.next(), characters.next_back()) else {
        return false;
    };
    if !matches!((first, last), ('(', ')') | ('[', ']') | ('{', '}')) {
        return false;
    }
    // Only when that pair is the outermost one: `(a)+(b)` opens and closes
    // with brackets and is not a bracketed group.
    let mut depth = 0i32;
    for (at, character) in text.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 && at + character.len_utf8() < text.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// Appends the characters of a leaf, dropping what has no drawing.
fn push_characters(text: &str, out: &mut String) {
    for character in text.chars() {
        // `MathML` marks where a multiplication or a function application is
        // meant without printing anything for it. They are structure, not
        // characters, and on a panel they are at best nothing and at worst a
        // missing-glyph box in the middle of a formula.
        if matches!(character, '\u{2062}'..='\u{2064}' | '\u{200b}' | '\u{feff}') {
            continue;
        }
        // Preserve the operator in the linear fallback when a table cell
        // or the picture budget rules out typesetting. Several distinct
        // Unicode sizes of the same operator are absent in the reading face.
        match character {
            '⩽' => out.push('≤'),
            '⩾' => out.push('≥'),
            '∥' => out.push_str("||"),
            '∖' => out.push('\\'),
            '≪' => out.push_str("<<"),
            '≫' => out.push_str(">>"),
            '⋙' => out.push_str(">>>"),
            '⟹' => out.push_str("=>"),
            '⟺' => out.push_str("<=>"),
            '⟼' => out.push_str("|->"),
            '⨁' => out.push('⊕'),
            '⨂' => out.push('⊗'),
            '⋀' => out.push('∧'),
            '⨆' => out.push_str(" sqcup "),
            '⋮' => out.push_str(" (vertical dots) "),
            '⋱' => out.push_str(" (diagonal dots) "),
            '⏟' => out.push_str(" (underbrace) "),
            _ => out.push(plain(character).unwrap_or(character)),
        }
    }
}

/// Folds a mathematical alphanumeric symbol onto the letter it is drawn from.
///
/// `𝔼` and `𝟙` are the expectation and the indicator, and a paper uses them
/// constantly. They live in a plane the reading face does not cover, so drawn
/// as themselves they are holes. The letter underneath is the letter the
/// author would have typed, and `E` and `1` are what a reader says out loud,
/// so that is what is drawn.
fn plain(character: char) -> Option<char> {
    alphabets::unstyled(character).map(|(letter, _)| letter)
}

#[cfg(test)]
mod tests {
    use super::render;
    #[test]
    fn control_words_do_not_leave_a_suffix_in_the_equation() {
        assert_eq!(
            render(r"<math><mo>⩽</mo><annotation>\leqslant</annotation></math>"),
            "≤"
        );
        assert_eq!(
            render(r"<math><mo>≥</mo><annotation>\geqother</annotation></math>"),
            "≥"
        );
    }

    #[test]
    fn a_function_named_in_words_stands_apart_from_its_argument() {
        assert_eq!(
            render("<math><mi>log</mi><mo>\u{2061}</mo><mi>m</mi></math>"),
            "log m"
        );
        assert_eq!(
            render("<math><mi>log</mi><mo>\u{2061}</mo><mo>(</mo><mi>m</mi><mo>)</mo></math>"),
            "log(m)"
        );
    }

    #[test]
    fn linear_notation_keeps_operator_direction_and_norm_bars() {
        assert_eq!(
            render("<math><mo>∥</mo><mi>x</mi><mo>∥</mo><mo>⩽</mo><mi>y</mi></math>"),
            "||x||≤y"
        );
    }

    /// The defect this module was written for: `LaTeXML` ships the rendered
    /// form and the LaTeX source in the same element, so keeping the text of
    /// both printed every formula twice.
    #[test]
    fn the_latex_source_beside_a_formula_is_not_read_as_part_of_it() {
        let doubled =
            "<math alttext=\"4\\times\"><semantics><mrow><mn>4</mn><mo>\u{d7}</mo></mrow>\
             <annotation encoding=\"application/x-tex\">4\\times</annotation></semantics></math>";
        assert_eq!(render(doubled), "4\u{d7}");
    }

    #[test]
    fn a_subscript_and_a_superscript_are_set_where_they_attach() {
        let squared = "<math><msup><mi>x</mi><mn>2</mn></msup></math>";
        assert_eq!(render(squared), "x\u{b2}");
        let indexed = "<math><msub><mi>a</mi><mi>n</mi></msub></math>";
        assert_eq!(render(indexed), "a\u{2099}");
        // No small theta exists, so the marker says it.
        let greek = "<math><msub><mi>a</mi><mi>\u{3b8}</mi></msub></math>";
        assert_eq!(render(greek), "a_\u{3b8}");
    }

    /// `x^2y` would be read as `x` raised to `2y`, which is a different
    /// statement from the one the markup made.
    #[test]
    fn an_attachment_of_more_than_one_character_says_where_it_ends() {
        let markup = "<math><msup><mi>e</mi><mrow><mi>i</mi><mi>\u{3c0}</mi></mrow></msup></math>";
        assert_eq!(render(markup), "e^(i\u{3c0})");
    }

    #[test]
    fn a_fraction_is_written_on_the_line_with_its_halves_kept_apart() {
        let markup =
            "<math><mfrac><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><mn>2</mn></mfrac></math>";
        assert_eq!(render(markup), "(a+b)/2");
    }

    #[test]
    fn a_square_root_covers_exactly_what_was_under_it() {
        let markup = "<math><msqrt><mrow><mi>x</mi><mo>+</mo><mn>1</mn></mrow></msqrt></math>";
        assert_eq!(render(markup), "\u{221a}(x+1)");
    }

    /// The invisible operators are structure. Drawn, they are missing-glyph
    /// boxes in the middle of a formula.
    #[test]
    fn the_marks_that_were_never_meant_to_be_seen_are_not_drawn() {
        let markup = "<math><mrow><mi>f</mi><mo>\u{2061}</mo><mrow><mo>(</mo><mi>x</mi>\
             <mo>)</mo></mrow></mrow></math>";
        assert_eq!(render(markup), "f(x)");
    }

    /// A paper writes the expectation and the indicator constantly, and both
    /// live in a plane the reading face does not cover.
    #[test]
    fn a_letter_the_panel_cannot_draw_is_folded_onto_the_one_it_is_drawn_from() {
        let markup = "<math><msub><mi>\u{1d53c}</mi><mi>y</mi></msub></math>";
        assert_eq!(render(markup), "E_y");
        let indicator = "<math><mn>\u{1d7d9}</mn></math>";
        assert_eq!(render(indicator), "1");
    }

    /// A hat is a hat and not an exponent, though the markup is the same.
    ///
    /// `\hat{x}` is `<mover><mi>x</mi><mo>^</mo></mover>`, exactly the shape
    /// `x^{2}` has, and read as a superscript it wrote the marker and then the
    /// mark: the reconstruction in arXiv:2609.09143 read `x^^` on a Clara BW.
    /// A limit under a sum is the same markup again and is still a limit.
    #[test]
    fn an_accent_is_written_as_the_mark_rather_than_as_something_raised() {
        let hat = "<math><mover accent=\"true\"><mi>x</mi><mo>^</mo></mover></math>";
        assert_eq!(render(hat), "x^");
        let bar = "<math><mover accent=\"true\"><mi>x</mi><mo>\u{af}</mo></mover></math>";
        assert_eq!(render(bar), "x\u{af}");
        let vector = "<math><mover accent=\"true\"><mi>v</mi><mo>\u{2192}</mo></mover></math>";
        assert_eq!(render(vector), "v\u{2192}");
        // Still a limit when what is over the base is not a mark.
        let sum = "<math><munder><mo>\u{2211}</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn>\
                   </mrow></munder></math>";
        assert_eq!(render(sum), "\u{2211}\u{1d62}\u{208c}\u{2081}");
        // And still an exponent when it was written as one.
        let square = "<math><msup><mi>x</mi><mn>2</mn></msup></math>";
        assert_eq!(render(square), "x\u{b2}");
    }

    /// Including the letters that were given code points before that plane
    /// existed, which is where `LaTeXML` writes the common ones.
    ///
    /// `\mathcal{L}` is `\u{2112}`, not the `\u{1d4db}` of the run above, and
    /// `\mathbb{R}` is `\u{211d}`: Unicode put the letters mathematicians were
    /// already using into Letterlike Symbols and left holes in the later block
    /// where they would have been. Folding only the later block meant a paper
    /// whose loss is called `\mathcal{L}` drew a box on every second line --
    /// photographed off a Clara BW as `\u{2112}_(VQ)` reading `▯_(VQ)`.
    #[test]
    fn the_script_capitals_a_paper_names_its_losses_with_are_folded_too() {
        let loss = "<math><msub><mi>\u{2112}</mi><mrow><mi>V</mi><mi>Q</mi></mrow></msub></math>";
        assert_eq!(render(loss), "L_(VQ)");
        let reals = "<math><msup><mi>\u{211d}</mi><mi>k</mi></msup></math>";
        assert_eq!(render(reals), "R\u{1d4f}");
        let script = "<math><mrow><mi>\u{212c}</mi><mi>\u{2130}</mi><mi>\u{2131}</mi>\
                      <mi>\u{2133}</mi><mi>\u{2113}</mi></mrow></math>";
        assert_eq!(render(script), "BEFMl");
        // Not everything in the block is a letter wearing a style, and the
        // ones that are not are left as the characters they are.
        let numero = "<math><mtext>\u{2116}</mtext></math>";
        assert_eq!(render(numero), "\u{2116}");
    }

    /// Nothing here may lose characters. A construction this does not know is
    /// still something an author wrote.
    #[test]
    fn an_unknown_construction_keeps_its_characters_rather_than_vanishing() {
        let markup = "<math><munderover><mo>\u{2211}</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn>\
             </mrow><mi>n</mi></munderover></math>";
        let text = render(markup);
        assert!(text.contains('\u{2211}'), "{text}");
        assert!(text.contains('\u{207f}'), "{text}");
    }

    /// `LaTeXML` leaves a trailing operator out of the rendering entirely, so
    /// the paper's own claim of a "4x" speed-up reached the panel as "4".
    #[test]
    fn an_operator_the_rendering_dropped_is_taken_from_the_source() {
        let dangling = "<math alttext=\"4\\times\"><semantics><mn>4</mn>\
             <annotation encoding=\"application/x-tex\">4\\times</annotation></semantics></math>";
        assert_eq!(render(dangling), "4\u{d7}");
        let about = "<math alttext=\"\\sim 14\\times\"><semantics><mn>14</mn>\
             <annotation encoding=\"application/x-tex\">\\sim 14\\times</annotation>\
             </semantics></math>";
        // The source says more here but does not begin with what was drawn, so
        // the drawn form stands rather than being replaced by a guess.
        assert_eq!(render(about), "14");
    }

    /// The source is only ever preferred when it agrees with the rendering and
    /// carries more. A formula with real structure is rendered better by the
    /// presentation markup than by its own LaTeX.
    #[test]
    fn a_formula_with_structure_is_read_from_its_rendering_not_its_source() {
        let structured = "<math alttext=\"\\frac{a}{b}\"><semantics>\
             <mfrac><mi>a</mi><mi>b</mi></mfrac>\
             <annotation encoding=\"application/x-tex\">\\frac{a}{b}</annotation></semantics></math>";
        assert_eq!(render(structured), "a/b");
    }

    #[test]
    fn markup_that_never_closes_is_read_rather_than_dropped() {
        assert_eq!(render("<math><mi>x</mi"), "x");
        assert_eq!(render("<math><mrow><mi>y</mi></math>"), "y");
        assert_eq!(render(""), "");
    }
}
#[cfg(all(test, feature = "raster"))]
mod raster_tests {
    use super::{raster_in, read, set_type, stand_on_baseline, Line, Room};

    const LINE: Line = Line {
        height: 66,
        baseline: 44,
    };

    const SENTENCE: Room = Room {
        em: 37.0,
        width: 900,
        height: 1060,
        line: Some(LINE),
    };

    /// The width and height a PNG says it has.
    fn size(png: &[u8]) -> (u32, u32) {
        let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        (side(16), side(20))
    }

    #[test]
    fn a_formula_centred_on_its_line_stands_on_the_baseline_of_the_words() {
        // An x, a fraction, a deep index and a tall sum.
        for (height, depth) in [(16.0, 0.0), (32.4, 13.0), (16.0, 9.2), (30.0, 28.0)] {
            let (above, below) = stand_on_baseline(height, depth, 64.0, LINE);
            assert!(above >= height && below >= depth, "ink was cut off");
            if above + below < 64.0 {
                let top = (66.0 - (above + below)) / 2.0;
                assert!((top + above - 44.0).abs() < 0.01, "{height} over {depth}");
            }
        }
    }

    #[test]
    fn an_inline_formula_never_outgrows_its_line_or_its_column() {
        let tall = r"\sum_{\substack{i=1\\ j=1}}^{n}\frac{\frac{a}{b}}{\frac{c}{d}}";
        let long = "a+b+c+d+e+f+g+h+i+j+k+l+m+n+o+p+q+r+s+t+u+v+w+x+y+z=0";
        for latex in ["x", r"\frac{1}{2}", tall, long] {
            let (width, height) = size(&raster_in(latex, &SENTENCE).expect(latex));
            assert!(height <= 66 && width <= 900, "{latex}: {width} by {height}");
        }
    }

    #[test]
    fn a_formula_is_set_as_large_as_the_words_it_is_set_among() {
        let twice = Room {
            em: 74.0,
            width: 900,
            height: 1060,
            line: None,
        };
        let once = Room { em: 37.0, ..twice };
        let (small, _) = size(&raster_in("x+y", &once).unwrap());
        let (large, _) = size(&raster_in("x+y", &twice).unwrap());
        assert!(large.abs_diff(small * 2) <= 2, "{small} and {large}");
    }

    #[test]
    fn a_letter_no_face_here_can_draw_refuses_the_formula() {
        let sets = |latex: &str| set_type(&read(latex).unwrap(), true).is_some();
        assert!(!sets("\u{1d74e}(B)"));
        assert!(sets(r"\boldsymbol{\omega}(B)"));
        assert!(sets(r"\mathds{1}_{A}"));
    }
}
