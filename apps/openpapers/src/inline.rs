//! The words of a paragraph: emphasis, links, and formulas among them.

use crate::tree::{Element, Part};
use std::fmt::Write as _;

/// Text as it is written in a page.
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Whether some markup has anything to read in it.
pub fn is_blank(markup: &str) -> bool {
    let mut inside = false;
    markup.chars().all(|character| {
        match character {
            '<' => inside = true,
            '>' if inside => {
                inside = false;
                return true;
            }
            _ => {}
        }
        inside || character.is_whitespace()
    })
}

/// Things meant for a machine, or for a printer, or for another column of the
/// journal's own page.
pub fn is_silent(name: &str) -> bool {
    matches!(
        name,
        "object-id"
            | "alt-text"
            | "long-desc"
            | "permissions"
            | "tex-math"
            | "annotation"
            | "processing-meta"
            | "email"
            | "media"
            | "inline-supplementary-material"
            | "inline-graphic"
            | "graphic"
            | "sec-meta"
    )
}

/// The text of one part, which is nothing for an element.
pub fn text_of(part: &Part<'_>, next: Option<&Part<'_>>) -> String {
    let Part::Text(text) = part else {
        return String::new();
    };
    // A fold in the file between a letter and its index is not a space.
    let index = matches!(next, Some(Part::Element(e)) if e.name == "sub" || e.name == "sup");
    if index && text.trim().is_empty() && text.contains('\n') {
        String::new()
    } else {
        escaped(text)
    }
}

/// Everything inside an element, as the words of one paragraph.
pub fn inside(element: &Element<'_>) -> String {
    let mut out = String::new();
    // The genus and the species of a name are written with nothing between
    // them, for the journal's own page to set apart.
    let name = element.attribute("content-type") == "taxon-name";
    for (at, part) in element.parts.iter().enumerate() {
        match part {
            Part::Element(child) => {
                let after_another =
                    at > 0 && matches!(element.parts.get(at - 1), Some(Part::Element(_)));
                if name && after_another {
                    out.push(' ');
                }
                out.push_str(&run(child));
            }
            Part::Text(_) => out.push_str(&text_of(part, element.parts.get(at + 1))),
        }
    }
    out
}

/// The same with no space at either end.
pub fn trimmed(element: &Element<'_>) -> String {
    inside(element).trim().to_owned()
}

/// The paragraphs of an element that holds a few of them, run together.
pub fn joined(element: &Element<'_>) -> String {
    let parts: Vec<String> = element
        .children()
        .map(trimmed)
        .filter(|text| !text.is_empty())
        .collect();
    if parts.is_empty() {
        trimmed(element)
    } else {
        parts.join(" ")
    }
}

/// One element in the middle of a paragraph. One nobody has seen before costs
/// its meaning and not its words.
pub fn run(element: &Element<'_>) -> String {
    let wrapped = |tag: &str| {
        let words = inside(element);
        if words.is_empty() {
            words
        } else {
            format!("<{tag}>{words}</{tag}>")
        }
    };
    match element.name {
        "italic" => wrapped("em"),
        // Some journals say only that it is a species, and leave the slant
        // that goes with it to their own page.
        "named-content" if element.attribute("content-type") == "genus-species" => wrapped("em"),
        "bold" => wrapped("strong"),
        "sub" => wrapped("sub"),
        "sup" => wrapped("sup"),
        "underline" => wrapped("u"),
        "monospace" => wrapped("code"),
        "break" => "<br>".to_owned(),
        // Written with nothing in it, for the journal's own page to fill.
        "etal" if element.parts.is_empty() => "et al.".to_owned(),
        "xref" => {
            let words = inside(element);
            let target = element.attribute("rid");
            let points = matches!(
                element.attribute("ref-type").as_str(),
                "bibr"
                    | "sec"
                    | "fig"
                    | "table"
                    | "app"
                    | "boxed-text"
                    | "disp-formula"
                    | "statement"
                    | "fn"
                    | "table-fn"
            );
            match target.split_whitespace().next() {
                Some(target) if points && !words.is_empty() => {
                    format!("<a href=\"#{}\">{words}</a>", escaped(target))
                }
                _ => words,
            }
        }
        "ext-link" | "uri" | "self-uri" => {
            let words = inside(element);
            let mut target = element.attribute("href");
            if target.is_empty() {
                target = element.words();
            }
            if target.starts_with("https://") || target.starts_with("http://") {
                format!("<a href=\"{}\">{words}</a>", escaped(&target))
            } else {
                words
            }
        }
        "inline-formula" | "alternatives" | "disp-formula" => formula(element, false),
        "math" => maths(element, "", false),
        "fn" => format!(" ({})", trimmed(element)),
        "label" | "p" => format!("{} ", inside(element)),
        name if is_silent(name) => String::new(),
        _ => inside(element),
    }
}

/// A formula, from whichever of its spellings can be set. The number a
/// displayed one is known by goes on a line under it.
pub fn formula(element: &Element<'_>, displayed: bool) -> String {
    let latex = element.first("tex-math").map(tex).unwrap_or_default();
    let label = element.child("label").filter(|_| displayed);
    let mut out = if let Some(found) = element.first("math") {
        maths(found, &latex, displayed)
    } else if latex.is_empty() {
        let mut words = String::new();
        for (at, part) in element.parts.iter().enumerate() {
            match part {
                Part::Element(child) if child.name == "label" && displayed => {}
                Part::Element(child) => words.push_str(&run(child)),
                Part::Text(_) => words.push_str(&text_of(part, element.parts.get(at + 1))),
            }
        }
        if displayed && !is_blank(&words) {
            format!("<p>{}</p>", words.trim())
        } else {
            words
        }
    } else {
        let latex = escaped(&latex);
        format!(
            "<math alttext=\"{latex}\" display=\"{}\"><mtext>{latex}</mtext></math>",
            kind(displayed)
        )
    };
    if let Some(label) = label {
        let _ = write!(out, "<p>{}</p>", trimmed(label));
    }
    out
}

/// Whether a formula is given in a way that can be set, and not only drawn.
pub fn has_formula(element: &Element<'_>) -> bool {
    ["math", "tex-math"]
        .iter()
        .any(|name| element.first(name).is_some())
}

const fn kind(displayed: bool) -> &'static str {
    if displayed {
        "block"
    } else {
        "inline"
    }
}

/// The formula in a TeX document of its own, which is how publishers send
/// one: twenty lines of packages round a line of mathematics.
fn tex(element: &Element<'_>) -> String {
    let mut raw = String::new();
    element.raw(&mut raw);
    let start = raw
        .find("\\begin{document}")
        .map_or(0, |at| at + "\\begin{document}".len());
    let end = raw[start..]
        .find("\\end{document}")
        .map_or(raw.len(), |at| start + at);
    let mut line = raw[start..end].trim();
    for mark in ["$$", "$"] {
        let bare = line
            .strip_prefix(mark)
            .and_then(|line| line.strip_suffix(mark));
        if let Some(bare) = bare {
            line = bare;
            break;
        }
    }
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn maths(element: &Element<'_>, latex: &str, displayed: bool) -> String {
    let mut out = String::from("<math");
    if !latex.is_empty() {
        let _ = write!(out, " alttext=\"{}\"", escaped(latex));
    }
    let _ = write!(out, " display=\"{}\">", kind(displayed));
    symbols(element, &mut out);
    out.push_str("</math>");
    out
}

/// The symbols of a formula with the prefix taken off their names, and only
/// the attributes that change what they mean.
fn symbols(element: &Element<'_>, out: &mut String) {
    const KEPT: [&str; 6] = [
        "mathvariant",
        "open",
        "close",
        "separators",
        "accent",
        "linethickness",
    ];
    for part in &element.parts {
        match part {
            Part::Text(text) => out.push_str(&escaped(text.trim_matches('\n'))),
            Part::Element(child) if child.name.starts_with("annotation") => {}
            Part::Element(child) => {
                let _ = write!(out, "<{}", child.name);
                for name in KEPT {
                    let value = child.attribute(name);
                    if !value.is_empty() {
                        let _ = write!(out, " {name}=\"{}\"", escaped(&value));
                    }
                }
                out.push('>');
                symbols(child, out);
                let _ = write!(out, "</{}>", child.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    fn page(markup: &str) -> String {
        inside(&Source::new(markup).tree())
    }

    #[test]
    fn emphasis_and_indices_keep_their_meaning() {
        assert_eq!(
            page("H<sub>2</sub>O and <italic>E. coli</italic> <bold>K12</bold>"),
            "H<sub>2</sub>O and <em>E. coli</em> <strong>K12</strong>"
        );
        assert_eq!(
            page("<italic>a</italic>\n<sub>ij</sub> is"),
            "<em>a</em><sub>ij</sub> is"
        );
    }

    #[test]
    fn the_parts_of_a_species_name_are_set_apart() {
        let part =
            |words: &str| format!("<named-content content-type=\"rank\">{words}</named-content>");
        let name = |words: &str| {
            format!("<named-content content-type=\"taxon-name\">{words}</named-content>")
        };
        assert_eq!(
            page(&name(&(part("Tacca") + &part("khanhhoaensis")))),
            "Tacca khanhhoaensis"
        );
        assert_eq!(
            page(&name(&(part("T.") + " " + &part("bibracteata")))),
            "T. bibracteata"
        );
        assert_eq!(page(&(part("a") + &part("b"))), "ab");
        assert_eq!(
            page("<named-content content-type=\"genus-species\">C. elegans</named-content>"),
            "<em>C. elegans</em>"
        );
    }

    #[test]
    fn a_citation_points_at_its_reference_and_an_address_at_its_page() {
        assert_eq!(
            page("Seen <xref ref-type=\"bibr\" rid=\"B3 B4\">3</xref>."),
            "Seen <a href=\"#B3\">3</a>."
        );
        assert_eq!(
            page("<ext-link xlink:href=\"https://a.org/?x=1&amp;y=2\">here</ext-link>"),
            "<a href=\"https://a.org/?x=1&amp;y=2\">here</a>"
        );
        assert_eq!(
            page("<ext-link xlink:href=\"ftp://a\">here</ext-link>"),
            "here"
        );
    }

    #[test]
    fn an_unknown_element_costs_its_meaning_and_not_its_words() {
        assert_eq!(page("a <new-thing>b &lt; c</new-thing>"), "a b &lt; c");
        assert_eq!(page("a<media>Click here</media>"), "a");
    }

    #[test]
    fn a_formula_is_taken_out_of_the_document_it_was_sent_in() {
        let markup = "<alternatives><tex-math>\\documentclass{minimal}\n\\begin{document}\n\
                      $$x_{i} \\pm 1$$\n\\end{document}</tex-math>\
                      <mml:math><mml:mi>x</mml:mi></mml:math></alternatives>";
        assert_eq!(
            page(markup),
            "<math alttext=\"x_{i} \\pm 1\" display=\"inline\"><mi>x</mi></math>"
        );
    }

    #[test]
    fn a_displayed_formula_keeps_its_number() {
        let source = Source::new(
            "<disp-formula><label>(3)</label><mml:math><mml:mn>1</mml:mn></mml:math></disp-formula>",
        );
        let tree = source.tree();
        let out = formula(tree.child("disp-formula").unwrap(), true);
        assert_eq!(out, "<math display=\"block\"><mn>1</mn></math><p>(3)</p>");
    }

    #[test]
    fn markup_with_no_words_in_it_is_blank() {
        assert!(is_blank(" <em> </em>\n"));
        assert!(!is_blank("<em>a</em>"));
        assert!(!is_blank("3 &gt; 2"));
    }
}
