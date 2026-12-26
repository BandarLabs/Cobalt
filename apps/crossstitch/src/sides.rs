//! Pages of words beside a chart: how to add one, and what one says about
//! itself. One page as a rule, and more where the type is large or the
//! chart's own notes are long.

use kobo_sdk::{Chrome, DiagnosticSeverity, DisplayMetrics, Screen, ScreenBuilder};

/// One thing on such a page.
#[derive(Clone)]
pub enum Part {
    Heading(String),
    Command(&'static str),
    Text(String),
    Facts(Vec<(String, String)>),
    Button(&'static str, &'static str),
}

impl Part {
    fn put(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match self {
            Self::Heading(text) => screen.heading(text.clone()),
            Self::Command(text) => screen.command(text),
            Self::Text(text) => screen.text(text.clone()),
            Self::Facts(facts) => screen.facts(facts.clone()),
            Self::Button(name, label) => screen.outlined_button(name, *label),
        }
    }
}

fn put(top: &ScreenBuilder, parts: &[Part]) -> ScreenBuilder {
    parts
        .iter()
        .fold(top.clone(), |screen, part| part.put(screen))
}

fn numbered(screen: ScreenBuilder, page: usize, pages: usize) -> Screen {
    let number = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
    screen
        .page_turns("page-previous", "page-next")
        .page_position(number(page + 1), number(pages))
        .build()
}

fn fits(metrics: &DisplayMetrics, screen: &Screen) -> bool {
    screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .issues
        .iter()
        .all(|issue| issue.severity != DiagnosticSeverity::Error)
}

/// The page asked for, or the last there is, with its number and how many
/// there are.
pub fn page(
    metrics: &DisplayMetrics,
    top: &ScreenBuilder,
    parts: Vec<Part>,
    page: usize,
) -> (Screen, usize, usize) {
    let whole = put(top, &parts).build();
    if fits(metrics, &whole) {
        return (whole, 0, 1);
    }
    let fit = |parts: &[Part]| fits(metrics, &numbered(put(top, parts), 0, 2));
    let parts: Vec<Part> = parts
        .into_iter()
        .flat_map(|part| match part {
            Part::Text(text) => halved(text, &|text| fit(&[Part::Text(text.to_owned())]))
                .into_iter()
                .map(Part::Text)
                .collect(),
            other => vec![other],
        })
        .collect();
    let mut pages: Vec<Vec<Part>> = vec![Vec::new()];
    for part in parts {
        let last = pages.len() - 1;
        pages[last].push(part);
        if pages[last].len() > 1 && !fit(&pages[last]) {
            let over = pages[last].pop();
            pages.push(over.into_iter().collect());
        }
    }
    let page = page.min(pages.len() - 1);
    (
        numbered(put(top, &pages[page]), page, pages.len()),
        page,
        pages.len(),
    )
}

/// Text in as few pieces as fit a page each, cut between words.
fn halved(text: String, fits: &dyn Fn(&str) -> bool) -> Vec<String> {
    let middle = text.len() / 2;
    let gap = text
        .char_indices()
        .filter(|(_, character)| *character == ' ')
        .map(|(at, _)| at)
        .min_by_key(|at| at.abs_diff(middle));
    match gap {
        Some(gap) if !fits(&text) => {
            let mut pieces = halved(text[..gap].to_owned(), fits);
            pieces.extend(halved(text[gap + 1..].to_owned(), fits));
            pieces
        }
        _ => vec![text],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_between_words_and_loses_none_of_them() {
        let text = "Work the outline last in one strand. ".repeat(20);
        let pieces = halved(text.clone(), &|piece| piece.len() <= 100);
        assert!(pieces.iter().all(|piece| piece.len() <= 100));
        assert_eq!(pieces.join(" "), text);
        assert_eq!(halved("x".repeat(300), &|_| false).len(), 1);
    }
}
