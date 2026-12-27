//! A second, structural spelling of an equation. An author's macro may be
//! unknown to the local TeX parser even when its expansion is in the `MathML`.
use super::alphabets::unstyled;
use super::{drawn, Node};

pub(super) fn formula(nodes: &[Node]) -> Option<String> {
    let mut out = String::new();
    sequence(nodes, &mut out, 0)?;
    (!out.trim().is_empty()).then_some(out)
}

fn sequence(nodes: &[Node], out: &mut String, depth: usize) -> Option<()> {
    // Brackets in the markup grow to fit what is between them without being
    // told to, and in TeX they have to be told.
    if let [open, inside @ .., close] = nodes {
        if let (Some(left), Some(right)) = (bracket(open, true), bracket(close, false)) {
            if depth <= 64 && inside.iter().any(is_tall) {
                out.push_str(r"\left");
                out.push_str(left);
                sequence(inside, out, depth + 1)?;
                out.push_str(r"\right");
                out.push_str(right);
                return Some(());
            }
        }
    }
    for node in nodes {
        append(node, out, depth + 1)?;
    }
    Some(())
}

fn group(node: &Node, out: &mut String, depth: usize) -> Option<()> {
    out.push('{');
    append(node, out, depth + 1)?;
    out.push('}');
    Some(())
}

/// A bracket standing on its own at one end of a group.
fn bracket(node: &Node, opens: bool) -> Option<&'static str> {
    let Node::Elem { name, .. } = node else {
        return None;
    };
    if name != "mo" {
        return None;
    }
    let mark = crate::decode_entities(&drawn(std::slice::from_ref(node)));
    Some(match (mark.trim(), opens) {
        ("(", true) => "(",
        (")", false) => ")",
        ("[", true) => "[",
        ("]", false) => "]",
        ("{", true) => r"\{",
        ("}", false) => r"\}",
        ("|", _) => "|",
        _ => return None,
    })
}

/// Whether anything in a part is taller than a line of letters.
fn is_tall(node: &Node) -> bool {
    match node {
        Node::Elem { name, children } => {
            matches!(
                name.as_str(),
                "mfrac" | "mtable" | "munderover" | "munder" | "mroot"
            ) || children.iter().any(is_tall)
        }
        Node::Text(_) => false,
    }
}

/// The letters of a function's name, such as `lim` or `sin`.
fn name_of(nodes: &[Node]) -> Option<String> {
    let name = crate::decode_entities(&drawn(nodes)).trim().to_owned();
    (name.len() > 1 && name.chars().all(|letter| letter.is_ascii_alphabetic())).then_some(name)
}

/// Whether what stands under a symbol belongs directly under it: a sum's
/// range, or what a limit goes to.
fn takes_limits(base: &Node) -> bool {
    let base = std::slice::from_ref(base);
    let words = drawn(base);
    let mut symbols = words.trim().chars();
    let lone = symbols.next().filter(|_| symbols.next().is_none());
    lone.is_some_and(|symbol| "∑∏∐⋃⋂⋁⋀⨁⨂⨀⨆".contains(symbol)) || name_of(base).is_some()
}

/// A mark's own characters, and not the words that stand for one where it
/// cannot be drawn.
fn as_written(node: &Node) -> String {
    match node {
        Node::Text(text) => crate::decode_entities(text),
        Node::Elem { children, .. } => children.iter().map(as_written).collect(),
    }
}

/// Whether a part is a group with a brace over or under it, whose name goes
/// at the point of the brace.
fn is_braced(node: &Node) -> bool {
    match node {
        Node::Elem { name, children } if matches!(name.as_str(), "mover" | "munder") => children
            .get(1)
            .is_some_and(|mark| matches!(as_written(mark).trim(), "⏞" | "⏟")),
        Node::Elem { name, children } if name == "mrow" => {
            matches!(children.as_slice(), [only] if is_braced(only))
        }
        _ => false,
    }
}

/// Writes a symbol so that what follows is set over and under it. In braces
/// it would be a symbol like any other, with its limits at its side.
fn limited(base: &Node, out: &mut String, depth: usize) -> Option<()> {
    if let Some(name) = name_of(std::slice::from_ref(base)) {
        out.push_str(r"\operatorname*{");
        out.push_str(&name);
        out.push('}');
        return Some(());
    }
    if takes_limits(base) || is_braced(base) {
        return append(base, out, depth + 1);
    }
    group(base, out, depth)
}

/// Words inside a formula, with what TeX would act on made safe.
fn plain(words: &str, out: &mut String) {
    for ch in words.chars() {
        if matches!(ch, '{' | '}' | '$' | '%' | '#' | '&' | '_') {
            out.push('\\');
        }
        if ch == '\\' {
            out.push_str(r"\textbackslash{}");
        } else {
            out.push(ch);
        }
    }
}

/// The command for a mark over or under what comes next.
fn marked(name: &str, mark: &Node, out: &mut String, depth: usize) -> Option<()> {
    match (name, as_written(mark).trim()) {
        ("mover", "¯" | "‾") => out.push_str(r"\overline"),
        ("mover", "^" | "ˆ") => out.push_str(r"\hat"),
        ("mover", "→") => out.push_str(r"\vec"),
        ("mover", "˙") => out.push_str(r"\dot"),
        ("mover", "~" | "˜") => out.push_str(r"\tilde"),
        ("mover", "⏞") => out.push_str(r"\overbrace"),
        ("munder", "⏟") => out.push_str(r"\underbrace"),
        ("munder", "¯" | "‾" | "\u{332}") => out.push_str(r"\underline"),
        _ => {
            out.push_str(if name == "mover" {
                r"\overset"
            } else {
                r"\underset"
            });
            group(mark, out, depth)?;
        }
    }
    Some(())
}

/// A table of parts, or one row of it.
fn grid(name: &str, parts: &[Node], out: &mut String, depth: usize) -> Option<()> {
    if name == "mtable" {
        out.push_str(r"\begin{matrix}");
    }
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push_str(if name == "mtable" { r"\\" } else { "&" });
        }
        append(part, out, depth + 1)?;
    }
    if name == "mtable" {
        out.push_str(r"\end{matrix}");
    }
    Some(())
}

fn append(node: &Node, out: &mut String, depth: usize) -> Option<()> {
    if depth > 64 || out.len() > 32 * 1024 {
        return None;
    }
    let Node::Elem { name, children } = node else {
        if let Node::Text(value) = node {
            symbols(&crate::decode_entities(value), out);
        }
        return Some(());
    };
    match (name.as_str(), children.as_slice()) {
        ("annotation" | "annotation-xml" | "mphantom", _) => {}
        ("mspace", _) => out.push_str(r"\,"),
        ("mtext" | "ms", _) => {
            out.push_str(r"\text{");
            plain(&crate::decode_entities(&drawn(children)), out);
            out.push('}');
        }
        ("mfrac", [top, bottom]) => {
            out.push_str(r"\frac");
            group(top, out, depth)?;
            group(bottom, out, depth)?;
        }
        ("msqrt", _) => {
            out.push_str(r"\sqrt{");
            sequence(children, out, depth)?;
            out.push('}');
        }
        ("mroot", [base, index]) => {
            out.push_str(r"\sqrt[");
            append(index, out, depth + 1)?;
            out.push(']');
            group(base, out, depth)?;
        }
        ("msup" | "msub", [base, script]) => {
            group(base, out, depth)?;
            out.push(if name == "msup" { '^' } else { '_' });
            group(script, out, depth)?;
        }
        ("munderover", [base, below, above]) => {
            limited(base, out, depth)?;
            out.push('_');
            group(below, out, depth)?;
            out.push('^');
            group(above, out, depth)?;
        }
        ("munder", [base, below]) if takes_limits(base) || is_braced(base) => {
            limited(base, out, depth)?;
            out.push('_');
            group(below, out, depth)?;
        }
        // A name of several letters is a function's, and is set upright.
        ("mi", _) if name_of(children).is_some() => {
            out.push_str(r"\operatorname{");
            out.push_str(&name_of(children)?);
            out.push('}');
        }
        ("msubsup", [base, below, above]) => {
            group(base, out, depth)?;
            out.push('_');
            group(below, out, depth)?;
            out.push('^');
            group(above, out, depth)?;
        }
        ("mover", [base, above]) if is_braced(base) => {
            append(base, out, depth + 1)?;
            out.push('^');
            group(above, out, depth)?;
        }
        ("mover" | "munder", [base, mark]) => {
            marked(name, mark, out, depth)?;
            group(base, out, depth)?;
        }
        ("mtable" | "mtr", parts) => {
            grid(name, parts, out, depth)?;
        }
        _ => sequence(children, out, depth)?,
    }
    Some(())
}

// Use commands for operators whose Unicode spellings aren't in the math
// font. Braces and alignment markers in the document are literal symbols.
fn symbols(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '\u{2061}'..='\u{2064}' | '\u{200B}' | '\u{FEFF}' => {}
            '{' | '}' | '%' | '&' | '#' | '_' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '\\' => out.push_str(r"\backslash "),
            '^' => out.push_str(r"\text{ˆ}"),
            '−' => out.push('-'),
            '⩽' => out.push_str(r"\leqslant "),
            '⩾' => out.push_str(r"\geqslant "),
            '‖' | '∥' => out.push_str(r"\Vert "),
            '\u{2113}' => out.push_str(r"\ell "),
            '\u{210F}' => out.push_str(r"\hbar "),
            '′' => out.push_str(r"\prime "),
            '″' => out.push_str(r"\prime\prime "),
            '∎' => out.push_str(r"\blacksquare "),
            '☉' => out.push_str(r"\odot "),
            '°' => out.push_str(r"\circ "),
            _ => match unstyled(ch) {
                Some((letter, "")) => out.push(letter),
                Some((letter, style)) => {
                    out.push_str(style);
                    out.push('{');
                    out.push(letter);
                    out.push('}');
                }
                None => out.push(ch),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::math::with_presentation;

    #[test]
    fn a_range_goes_over_and_under_its_sum_and_a_name_is_set_upright() {
        let set = |markup: &str| {
            with_presentation(&format!("<math>{markup}</math>"))
                .1
                .unwrap_or_default()
        };
        assert_eq!(
            set("<munderover><mo>∑</mo><mi>n</mi><mi>N</mi></munderover><mi>a</mi>"),
            "∑_{n}^{N}a"
        );
        assert_eq!(
            set("<munder><mi>lim</mi><mi>n</mi></munder><mi>sin</mi><mi>x</mi>"),
            r"\operatorname*{lim}_{n}\operatorname{sin}x"
        );
        assert_eq!(
            set("<msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup>"),
            "{∫}_{0}^{1}"
        );
        assert_eq!(
            set("<munder><mi>x</mi><mo>_</mo></munder>"),
            r"\underset{\_}{x}"
        );
    }

    #[test]
    fn a_brace_under_a_group_carries_the_name_of_the_group() {
        let (_, source) = with_presentation(
            "<math><munder><mrow><munder><mi>A</mi><mo>⏟</mo></munder></mrow>\
             <mtext>polar</mtext></munder></math>",
        );
        assert_eq!(source.as_deref(), Some(r"\underbrace{A}_{\text{polar}}"));
    }

    #[test]
    fn brackets_grow_round_what_is_taller_than_a_line_and_not_round_a_letter() {
        let set = |markup: &str| {
            with_presentation(&format!("<math>{markup}</math>"))
                .1
                .unwrap_or_default()
        };
        assert_eq!(
            set("<mrow><mo>(</mo><mfrac><mi>a</mi><mi>b</mi></mfrac><mo>)</mo></mrow>"),
            r"\left(\frac{a}{b}\right)"
        );
        assert_eq!(
            set("<mo>[</mo><mtable><mtr><mtd><mn>1</mn></mtd></mtr></mtable><mo>]</mo>"),
            r"\left[\begin{matrix}1\end{matrix}\right]"
        );
        assert_eq!(set("<mo>(</mo><mi>x</mi><mo>)</mo>"), "(x)");
    }

    #[test]
    fn structural_alternative_keeps_indices_roots_and_matrix_cells() {
        let (_, source) = with_presentation(
            r#"<math><semantics><mtable>
            <mtr><mtd><msub><mi>x</mi><mn>1</mn></msub></mtd><mtd><mi>y</mi></mtd></mtr>
            <mtr><mtd><msqrt><mi>a</mi></msqrt></mtd><mtd><mfrac><mi>b</mi><mn>2</mn></mfrac></mtd></mtr>
            </mtable><annotation encoding="application/x-tex">\authorMacro</annotation></semantics></math>"#,
        );
        let source = source.expect("a typesetting source");
        assert_eq!(
            source,
            r"\begin{matrix}{x}_{1}&y\\\sqrt{a}&\frac{b}{2}\end{matrix}"
        );
        #[cfg(feature = "raster")]
        assert!(crate::math::raster(&source, 48.0).is_some());
    }

    #[test]
    fn a_styled_letter_is_rebuilt_as_the_letter_and_its_style() {
        let (words, source) = with_presentation(
            "<math><mrow><mo>|</mo><mi>\u{1d74e}</mi><mo>|</mo><msub><mi>\u{2112}</mi>\
             <mi>\u{1d409}</mi></msub></mrow></math>",
        );
        assert_eq!(words, "|\u{3c9}|L_J");
        assert_eq!(
            source.as_deref(),
            Some("|\\boldsymbol{\u{3c9}}|{\\mathcal{L}}_{\\mathbf{J}}")
        );
    }

    #[test]
    fn an_annotation_alone_never_becomes_its_own_alternative() {
        let (_, source) = with_presentation(
            r"<math><semantics><annotation>\authorMacro</annotation></semantics></math>",
        );
        assert!(source.is_none());
    }
}
