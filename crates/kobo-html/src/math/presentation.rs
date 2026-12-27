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
            for ch in crate::decode_entities(&drawn(children)).chars() {
                if matches!(ch, '{' | '}' | '$' | '%' | '#' | '&' | '_') {
                    out.push('\\');
                }
                if ch == '\\' {
                    out.push_str(r"\textbackslash{}");
                } else {
                    out.push(ch);
                }
            }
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
        ("msubsup" | "munderover", [base, below, above]) => {
            group(base, out, depth)?;
            out.push('_');
            group(below, out, depth)?;
            out.push('^');
            group(above, out, depth)?;
        }
        ("mover" | "munder", [base, mark]) => {
            match (name.as_str(), drawn(std::slice::from_ref(mark)).trim()) {
                ("mover", "¯" | "‾") => out.push_str(r"\overline"),
                ("mover", "^" | "ˆ") => out.push_str(r"\hat"),
                ("mover", "→") => out.push_str(r"\vec"),
                ("mover", "˙") => out.push_str(r"\dot"),
                ("mover", "~" | "˜") => out.push_str(r"\tilde"),
                _ => {
                    out.push_str(if name == "mover" {
                        r"\overset"
                    } else {
                        r"\underset"
                    });
                    group(mark, out, depth)?;
                }
            }
            group(base, out, depth)?;
        }
        ("mtable" | "mtr", parts) => {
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
