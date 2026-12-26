//! One entry of a paper's reference list.
//!
//! Some journals write a reference as a sentence with its parts marked, and
//! some give only the parts. The first is kept as it was written; the second
//! is put together here. Either way the machine's own numbers are taken off
//! the end and one link is put there: to the paper itself when the archive
//! has it, so that it opens in this application, and otherwise to its DOI.

use crate::inline::{escaped, inside, run, text_of, trimmed};
use crate::tree::{Element, Part};
use std::fmt::Write as _;

/// The page a paper of the archive is known by.
const ARCHIVE: &str = "https://europepmc.org/article/PMC/";

pub fn address(number: u32) -> String {
    format!("{ARCHIVE}PMC{number}")
}

/// The paper an address names, when it names one.
pub fn paper_in(address: &str) -> Option<u32> {
    number_in(address.strip_prefix(ARCHIVE)?)
}

/// The number in "PMC4758960".
pub fn number_in(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("PMC")?;
    let real = (1..=9).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit());
    real.then(|| digits.parse().ok()).flatten()
}

const KINDS: [&str; 4] = [
    "mixed-citation",
    "element-citation",
    "citation",
    "nlm-citation",
];

/// A whole entry, with the number it is cited by.
pub fn entry(reference: &Element<'_>) -> String {
    let number = reference
        .child("label")
        .map(Element::words)
        .unwrap_or_default();
    let number = number.trim_matches(['[', ']', '.', ' ']);
    let mut out = if number.is_empty() {
        String::new()
    } else {
        format!("{}. ", escaped(number))
    };
    let texts: Vec<String> = reference
        .all()
        .into_iter()
        .filter(|element| KINDS.contains(&element.name))
        .map(citation)
        .filter(|text| !text.is_empty())
        .collect();
    out.push_str(&texts.join(" "));
    if let Some(note) = reference.child("note") {
        let _ = write!(out, " {}", trimmed(note));
    }
    out
}

fn citation(element: &Element<'_>) -> String {
    let number = |kinds: &[&str]| {
        element
            .all()
            .into_iter()
            .find(|part| {
                part.name == "pub-id" && kinds.contains(&part.attribute("pub-id-type").as_str())
            })
            .map(Element::words)
            .unwrap_or_default()
    };
    let written = element
        .parts
        .iter()
        .any(|part| matches!(part, Part::Text(text) if !text.trim().is_empty()));
    let text = if element.name == "element-citation" || !written {
        built(element)
    } else {
        flat(element)
    };
    let mut text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // An initial's stop, and then the stop after the names.
    if !text.contains("...") {
        text = text.replace("..", ".");
    }
    let mut out = without_numbers(&text).to_owned();
    if !out.is_empty() && !out.ends_with(['.', '?', '!']) {
        out.push('.');
    }
    let paper = number(&["pmcid", "pmc"]);
    let mut doi = number(&["doi"]);
    if doi.is_empty() {
        doi = element
            .all()
            .into_iter()
            .find_map(doi_in)
            .unwrap_or_default();
    }
    let paper = paper.trim_start_matches("PMC");
    if let Some(number) = number_in(&format!("PMC{paper}")) {
        let _ = write!(out, " <a href=\"{}\">PMC{number}</a>", address(number));
        return out;
    }
    if doi.starts_with("10.") {
        let doi = escaped(&doi);
        let _ = write!(out, " <a href=\"https://doi.org/{doi}\">doi:{doi}</a>");
    }
    out
}

/// The DOI an address ends with.
fn doi_in(link: &Element<'_>) -> Option<String> {
    let address = link.attribute("href");
    let (_, doi) = address.split_once("doi.org/")?;
    doi.starts_with("10.").then(|| doi.to_owned())
}

/// The sentence as it was written, without the numbers and the links in it.
fn flat(element: &Element<'_>) -> String {
    let mut out = String::new();
    let mut before: Option<&str> = None;
    for (at, part) in element.parts.iter().enumerate() {
        let child = match part {
            Part::Element(child) => child,
            Part::Text(_) => {
                out.push_str(&text_of(part, element.parts.get(at + 1)));
                before = None;
                continue;
            }
        };
        let words = match child.name {
            "pub-id" => String::new(),
            "name" => person(child),
            // The same address goes at the end, once.
            "ext-link" if doi_in(child).is_some() => String::new(),
            "string-name" | "person-group" | "ext-link" => flat(child),
            _ => run(child),
        };
        if words.is_empty() {
            continue;
        }
        if let Some(before) = before {
            out.push_str(between(before, child.name));
        }
        out.push_str(&words);
        before = Some(child.name);
    }
    out
}

/// What stands between two parts of a reference that were written with
/// nothing between them, for the journal's own page to set apart. A change of
/// letter in the middle of a word is not such a part.
fn between(before: &str, after: &str) -> &'static str {
    const LETTERS: [&str; 10] = [
        "italic",
        "bold",
        "sub",
        "sup",
        "sc",
        "underline",
        "monospace",
        "roman",
        "named-content",
        "styled-content",
    ];
    let person = |name: &str| matches!(name, "name" | "string-name");
    if person(before) && person(after) {
        ", "
    } else if LETTERS.contains(&before) || LETTERS.contains(&after) {
        ""
    } else {
        " "
    }
}

/// What is left at the end when the numbers have been taken out: `doi:`,
/// `[PubMed]`, and the marks that stood between them.
fn without_numbers(text: &str) -> &str {
    const LEFT: [&str; 19] = [
        "[]",
        "()",
        "[PubMed]",
        "[PMC free article]",
        "[Google Scholar]",
        "[CrossRef]",
        "[DOI]",
        "[Ref list]",
        "https://doi.org",
        "http://doi.org",
        "https://dx.doi.org",
        "http://dx.doi.org",
        "doi",
        "DOI",
        "Doi",
        "PMID",
        "PMCID",
        "pmid",
        "pmcid",
    ];
    let mut rest = text;
    loop {
        let trimmed = rest.trim_end_matches([' ', '.', ',', ';', ':', '/']);
        let shorter = LEFT.iter().find_map(|left| {
            let before = trimmed.strip_suffix(*left)?;
            let apart = !before.ends_with(char::is_alphanumeric);
            apart.then_some(before)
        });
        match shorter {
            Some(shorter) => rest = shorter,
            // The mark that ends the sentence itself is kept.
            None => return rest.trim_end_matches([' ', ',', ';', ':', '/']),
        }
    }
}

fn person(element: &Element<'_>) -> String {
    ["surname", "given-names"]
        .iter()
        .filter_map(|part| element.child(part))
        .map(trimmed)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A reference given only as its parts.
fn built(element: &Element<'_>) -> String {
    let get = |name: &str| element.child(name).map(trimmed).unwrap_or_default();
    let mut people = Vec::new();
    for part in element.all() {
        match part.name {
            "name" | "string-name" if part.child("surname").is_some() => people.push(person(part)),
            "collab" => people.push(trimmed(part)),
            "etal" => people.push("et al".to_owned()),
            _ => {}
        }
    }
    let mut title = get("article-title");
    if title.is_empty() {
        title = get("chapter-title");
    }
    let mut place = get("source");
    if !place.is_empty() {
        place = format!("<em>{place}</em>");
    }
    let year = get("year");
    if !year.is_empty() {
        if !place.is_empty() {
            place.push(' ');
        }
        place.push_str(&year);
    }
    let volume = get("volume");
    if !volume.is_empty() {
        let _ = write!(place, ";{volume}");
        let issue = get("issue");
        if !issue.is_empty() {
            let _ = write!(place, "({issue})");
        }
    }
    let (first, last) = (get("fpage"), get("lpage"));
    let first = if first.is_empty() {
        get("elocation-id")
    } else {
        first
    };
    if !first.is_empty() {
        let _ = write!(place, ":{first}");
        if !last.is_empty() && last != first {
            let _ = write!(place, "\u{2013}{last}");
        }
    }
    let mut out = vec![people.join(", "), title, place, get("publisher-name")];
    out.extend(
        element
            .children()
            .filter(|part| part.name == "comment")
            .map(inside),
    );
    out.iter()
        .map(|part| part.trim().trim_end_matches('.'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    fn of(markup: &str) -> String {
        entry(Source::new(markup).tree().child("ref").unwrap())
    }

    #[test]
    fn a_written_reference_keeps_its_words_and_loses_its_numbers() {
        let markup = "<ref id=\"B2\"><label>[2]</label><mixed-citation><name><surname>Arends</surname>\
                      <given-names>J</given-names></name>, <etal/>. <article-title>On food</article-title>. \
                      <source>Clin Nutr</source>. <year>2017</year>;<volume>36</volume>:<fpage>11</fpage>. \
                      doi: <pub-id pub-id-type=\"doi\">10.1016/j.x</pub-id> [<pub-id pub-id-type=\"pmid\">1</pub-id>]\
                      </mixed-citation></ref>";
        assert_eq!(
            of(markup),
            "2. Arends J, et al. On food. Clin Nutr. 2017;36:11. \
             <a href=\"https://doi.org/10.1016/j.x\">doi:10.1016/j.x</a>"
        );
    }

    #[test]
    fn the_parts_of_a_reference_written_with_nothing_between_them_are_set_apart() {
        let markup = "<ref><mixed-citation><person-group><name><surname>Baruah</surname><given-names>S</given-names></name>\
                      <name><surname>Sarma</surname><given-names>J</given-names></name></person-group> \
                      (<year>2015</year>) <article-title>A flora, <italic>T</italic><sup>2</sup>.</article-title>\
                      <source>NeBio</source><volume>6</volume>(<issue>1</issue>): <fpage>18</fpage>.\
                      </mixed-citation></ref>";
        assert_eq!(
            of(markup),
            "Baruah S, Sarma J (2015) A flora, <em>T</em><sup>2</sup>. NeBio 6(1): 18."
        );
    }

    #[test]
    fn a_reference_given_in_parts_is_put_together() {
        let markup = "<ref><element-citation><person-group><name><surname>Roe</surname><given-names>A</given-names></name>\
                      <name><surname>Doe</surname><given-names>B</given-names></name></person-group>\
                      <article-title>On rice.</article-title><source>Crops</source><year>2004</year>\
                      <volume>3</volume><issue>2</issue><fpage>10</fpage><lpage>12</lpage></element-citation></ref>";
        assert_eq!(
            of(markup),
            "Roe A, Doe B. On rice. <em>Crops</em> 2004;3(2):10\u{2013}12."
        );
    }

    #[test]
    fn a_paper_the_archive_has_is_linked_there_and_not_to_its_doi() {
        let markup = "<ref><mixed-citation>A paper. <pub-id pub-id-type=\"doi\">10.1/x</pub-id> \
                      <pub-id pub-id-type=\"pmcid\">PMC123</pub-id></mixed-citation></ref>";
        assert_eq!(
            of(markup),
            "A paper. <a href=\"https://europepmc.org/article/PMC/PMC123\">PMC123</a>"
        );
        assert_eq!(paper_in(&address(123)), Some(123));
        for other in ["PMC", "PMCx", "PMC1/../2", "123", "PMC0123456789"] {
            assert_eq!(paper_in(&format!("{ARCHIVE}{other}")), None, "{other}");
        }
    }

    #[test]
    fn a_doi_given_only_as_an_address_is_linked_once() {
        let markup = "<ref><mixed-citation>A paper. 2019. <ext-link \
                      xlink:href=\"https://doi.org/10.1/x\">https://doi.org/10.1/x</ext-link>\
                      </mixed-citation></ref>";
        assert_eq!(
            of(markup),
            "A paper. 2019. <a href=\"https://doi.org/10.1/x\">doi:10.1/x</a>"
        );
    }

    #[test]
    fn what_a_number_leaves_behind_is_taken_off() {
        assert_eq!(without_numbers("A title. doi: . PMID: ."), "A title.");
        assert_eq!(
            without_numbers("A title? [PubMed] [Google Scholar]"),
            "A title?"
        );
        assert_eq!(without_numbers("By Prodoi"), "By Prodoi");
        assert_eq!(without_numbers(""), "");
    }
}
