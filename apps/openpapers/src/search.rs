//! What is asked of the archive's search, and what it answers.

use crate::licence::Licence;
use crate::reference::number_in;
use kobo_json::Value;
use kobo_xml::decode_entities;
use std::fmt::Write as _;

const SERVICE: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
/// How many papers one reply has. With their abstracts that is about 200 KB.
const AT_ONCE: usize = 25;
/// Only papers that may be set as pages are offered. Preprints are left out:
/// the store that has the pictures does not have them.
const OPEN: &str = "OPEN_ACCESS:y AND (LICENSE:\"cc by\" OR LICENSE:\"cc0\" OR \
                    LICENSE:\"cc by-sa\") AND NOT SRC:PPR";
/// The most of an abstract that is held. It is shown on one page.
const ABSTRACT: usize = 4_000;
/// The most authors named in a list. Some papers have four thousand.
const AUTHORS: usize = 8;

/// Subjects to begin with, each with the words looked for in a title.
pub const SUBJECTS: [(&str, &str); 10] = [
    ("Brain and nerves", "brain OR neurons OR cortex OR neural"),
    ("Cancer", "cancer OR tumour OR tumor OR carcinoma"),
    ("Ecology", "ecology OR ecosystem OR biodiversity OR habitat"),
    (
        "Evolution",
        "evolution OR evolutionary OR phylogeny OR fossil",
    ),
    ("Genes and genomes", "genome OR genomic OR genetics OR gene"),
    (
        "Heart and circulation",
        "heart OR cardiac OR cardiovascular",
    ),
    (
        "Infection and vaccines",
        "infection OR vaccine OR vaccination OR outbreak",
    ),
    (
        "Mental health",
        "\"mental health\" OR depression OR anxiety",
    ),
    ("Microbes", "microbiome OR bacteria OR bacterial"),
    ("Plants and crops", "plant OR plants OR crop OR crops"),
];

/// Something looked for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Query {
    Subject(usize),
    Words(String),
}

impl Default for Query {
    fn default() -> Self {
        Self::Words(String::new())
    }
}

/// How the papers are put in order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Order {
    #[default]
    Match,
    Newest,
}

impl Query {
    pub fn title(&self) -> String {
        match self {
            Self::Subject(at) => SUBJECTS
                .get(*at)
                .map_or_else(String::new, |(name, _)| (*name).to_owned()),
            Self::Words(words) => words.clone(),
        }
    }

    /// A subject is something to look through and words are something to find.
    pub fn first_order(&self) -> Order {
        match self {
            Self::Subject(_) => Order::Newest,
            Self::Words(_) => Order::Match,
        }
    }

    /// What is asked for, before what is open is asked for too.
    fn terms(&self) -> String {
        let words = match self {
            Self::Subject(at) => {
                let words = SUBJECTS.get(*at).map_or("", |(_, words)| words);
                return format!("TITLE:({words})");
            }
            Self::Words(words) => words,
        };
        let bare = words.trim().trim_start_matches("https://doi.org/");
        if bare.starts_with("10.") && bare.contains('/') && !bare.contains([' ', '"']) {
            return format!("DOI:\"{bare}\"");
        }
        // Words the search would take as instructions are only words here,
        // because each one is in quotation marks.
        let words: Vec<String> = words
            .split(|character: char| {
                !(character.is_alphanumeric() || "-'\u{2019}".contains(character))
            })
            .map(|word| word.trim_matches(['-', '\'', '\u{2019}']))
            .filter(|word| !word.is_empty())
            .take(20)
            .map(str::to_owned)
            .collect();
        let every: Vec<String> = words.iter().map(|word| format!("\"{word}\"")).collect();
        format!(
            "TITLE_ABS:({}) OR AUTH:\"{}\"",
            every.join(" AND "),
            words.join(" ")
        )
    }

    /// The address of one reply. `cursor` is where the last one ended.
    pub fn address(&self, order: Order, cursor: Option<&str>) -> String {
        let sort = match order {
            Order::Match => "",
            Order::Newest => "FIRST_PDATE_D desc",
        };
        ask(
            &format!("({}) AND {OPEN}", self.terms()),
            sort,
            cursor.unwrap_or("*"),
        )
    }

    /// Whether there is anything in it to look for.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Words(words) if !words.contains(char::is_alphanumeric))
    }
}

/// The paper somebody typed the number of: "PMC4758960", "pmc 4758960".
pub fn typed_paper(words: &str) -> Option<u32> {
    let words = words.trim().to_ascii_uppercase();
    let digits = words.strip_prefix("PMC")?.trim_start_matches([' ', ':']);
    number_in(&format!("PMC{digits}"))
}

/// The address that says what one paper is, whatever its licence.
pub fn about(number: u32) -> String {
    ask(&format!("PMCID:PMC{number}"), "", "*")
}

fn ask(query: &str, sort: &str, cursor: &str) -> String {
    format!(
        "{SERVICE}?query={}&sort={}&cursorMark={}&format=json&resultType=core&pageSize={AT_ONCE}",
        escaped(query),
        escaped(sort),
        escaped(cursor)
    )
}

/// Text as it is written in an address.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A paper as the search knows it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Paper {
    /// Its number in the archive, written "PMC4758960".
    pub number: u32,
    pub title: String,
    pub authors: String,
    pub journal: String,
    pub date: String,
    pub licence: Licence,
    pub doi: String,
    /// "Retracted", or nothing when nobody has said anything against it.
    pub standing: String,
    /// Not kept with the rest: the text of the paper begins with it.
    pub summary: String,
}

/// One reply: some papers, how many there are, and where to go on from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Found {
    pub papers: Vec<Paper>,
    pub count: u64,
    pub cursor: Option<String>,
}

/// Reads a reply. Nothing means that it was not a list of papers.
pub fn read(bytes: &[u8]) -> Option<Found> {
    let reply = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let results = reply.get("resultList")?.get("result")?.as_array()?;
    let count = reply.get("hitCount").and_then(Value::as_i64).unwrap_or(0);
    let cursor = reply
        .get("nextCursorMark")
        .and_then(Value::as_str)
        // A short reply is the last one, whatever it says.
        .filter(|_| results.len() >= AT_ONCE)
        .map(str::to_owned);
    Some(Found {
        papers: results.iter().filter_map(paper).collect(),
        count: u64::try_from(count).unwrap_or(0),
        cursor,
    })
}

fn paper(value: &Value) -> Option<Paper> {
    let text = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default();
    let number = number_in(text("pmcid"))?;
    let authors = text("authorString").trim_end_matches('.');
    let names: Vec<&str> = authors
        .split(", ")
        .filter(|name| !name.is_empty())
        .collect();
    let mut authors = names[..names.len().min(AUTHORS)].join(", ");
    match names.len().saturating_sub(AUTHORS) {
        0 => {}
        1 => authors.push_str(" and 1 other"),
        more => {
            let _ = write!(authors, " and {more} others");
        }
    }
    let journal = value
        .get("journalInfo")
        .and_then(|info| info.get("journal"))
        .and_then(|journal| journal.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut summary = plain(text("abstractText"));
    if summary.len() > ABSTRACT {
        let end = (0..=ABSTRACT)
            .rev()
            .find(|at| summary.is_char_boundary(*at));
        summary.truncate(end.unwrap_or(0));
    }
    Some(Paper {
        number,
        title: plain(text("title")).trim_end_matches('.').to_owned(),
        authors: plain(&authors),
        journal: plain(journal),
        date: day(text("firstPublicationDate")),
        licence: Licence::from_search(text("license")),
        doi: plain(text("doi")),
        standing: standing(value).to_owned(),
        summary,
    })
}

/// What has been said against a paper since it was published.
fn standing(value: &Value) -> &'static str {
    let list = |outer: &str, inner: &str| {
        value
            .get(outer)
            .and_then(|outer| outer.get(inner))
            .and_then(Value::as_array)
            .unwrap_or_default()
    };
    let retracted = list("pubTypeList", "pubType")
        .iter()
        .filter_map(Value::as_str)
        .any(|kind| kind.eq_ignore_ascii_case("retracted publication"));
    let said = |what: &str| {
        list("commentCorrectionList", "commentCorrection")
            .iter()
            .filter_map(|note| note.get("type").and_then(Value::as_str))
            .any(|kind| kind.eq_ignore_ascii_case(what))
    };
    if retracted || said("Retraction in") {
        "Retracted"
    } else if said("Expression of concern in") {
        "Expression of concern"
    } else if said("Erratum in") {
        "Corrected"
    } else {
        ""
    }
}

/// The words of a title or an abstract, which come with a little markup in
/// them, on one line.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        let Some(end) = rest.find('>').filter(|end| tag && *end < 80) else {
            out.push('<');
            rest = &rest[1..];
            continue;
        };
        match &rest[..=end] {
            // A heading inside an abstract, on the line it is about.
            "</h4>" => {
                out.truncate(out.trim_end_matches([':', '.', ' ']).len());
                out.push_str(": ");
            }
            // Some headings are only heavier words run into the sentence
            // before them.
            "<b>" if out.ends_with('.') => out.push(' '),
            "<h4>" | "<p>" | "</p>" | "<br>" | "<br/>" => out.push(' '),
            _ => {}
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    // Twice, because some of them were written with the marks escaped twice.
    let out = decode_entities(&decode_entities(&out));
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "2004-12-28" as "28 December 2004".
fn day(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = date.split('-');
    let year = parts.next().unwrap_or_default();
    if year.len() != 4 || year.parse::<u16>().is_err() {
        return String::new();
    }
    let month = parts
        .next()
        .and_then(|month| month.parse::<usize>().ok())
        .and_then(|month| MONTHS.get(month.checked_sub(1)?));
    let day = parts.next().and_then(|day| day.parse::<u8>().ok());
    match (month, day) {
        (Some(month), Some(day)) => format!("{day} {month} {year}"),
        (Some(month), None) => format!("{month} {year}"),
        _ => year.to_owned(),
    }
}

impl Paper {
    /// One line of a record. The fields have no tabs in them, because
    /// `plain` leaves none.
    pub fn encode(&self, out: &mut String) {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.number,
            self.title,
            self.authors,
            self.journal,
            self.date,
            self.licence.name,
            self.doi,
            self.standing
        );
    }

    /// Reads one back. A line with fewer fields came from an older version,
    /// and one with more from a newer.
    pub fn decode(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let number = fields.next()?.parse().ok().filter(|number| *number > 0)?;
        let mut next = || fields.next().unwrap_or_default().to_owned();
        Some(Self {
            number,
            title: next(),
            authors: next(),
            journal: next(),
            date: next(),
            licence: Licence {
                name: next(),
                link: String::new(),
            },
            doi: next(),
            standing: next(),
            summary: String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &[u8] = include_bytes!("../fixtures/replies/search.json");

    #[test]
    fn a_real_reply_gives_its_papers_with_their_licences() {
        let found = read(REPLY).expect("a list of papers");
        assert!(found.count > 0);
        assert!(found.papers.len() >= 8);
        for paper in &found.papers {
            assert!(paper.licence.allows(), "{paper:?}");
            assert!(!paper.title.is_empty() && !paper.title.contains('<'));
            assert!(!paper.date.is_empty());
        }
    }

    #[test]
    fn what_is_not_a_list_of_papers_is_refused() {
        for bytes in [
            &b""[..],
            b"<html>Service unavailable</html>",
            b"{\"hitCount\":3}",
            b"{\"resultList\":{\"result\":7}}",
            b"\xff\xfe",
            &REPLY[..REPLY.len() / 2],
        ] {
            assert_eq!(read(bytes), None);
        }
        let empty = read(b"{\"hitCount\":0,\"resultList\":{\"result\":[]}}").unwrap();
        assert_eq!(empty, Found::default());
    }

    #[test]
    fn a_result_with_no_open_copy_in_the_archive_is_left_out() {
        let reply = b"{\"hitCount\":2,\"resultList\":{\"result\":[{\"title\":\"A\"},\
                      {\"pmcid\":\"PMC7\",\"title\":\"B <i>c</i>.\",\"license\":\"cc by-nc\"}]}}";
        let found = read(reply).unwrap();
        assert_eq!(found.papers.len(), 1);
        assert_eq!(found.papers[0].title, "B c");
        assert!(!found.papers[0].licence.allows());
    }

    #[test]
    fn a_retraction_is_seen_wherever_it_is_said() {
        for reply in [
            "{\"pmcid\":\"PMC7\",\"pubTypeList\":{\"pubType\":[\"Retracted Publication\"]}}",
            "{\"pmcid\":\"PMC7\",\"commentCorrectionList\":{\"commentCorrection\":\
             [{\"type\":\"Erratum in\"},{\"type\":\"Retraction in\"}]}}",
        ] {
            let value = kobo_json::parse(reply).unwrap();
            assert_eq!(paper(&value).unwrap().standing, "Retracted");
        }
    }

    #[test]
    fn typed_words_cannot_change_what_is_asked() {
        let query = Query::Words("sleep) OR LICENSE:\"cc by-nc\" (x".to_owned());
        assert_eq!(
            query.terms(),
            "TITLE_ABS:(\"sleep\" AND \"OR\" AND \"LICENSE\" AND \"cc\" AND \"by-nc\" AND \"x\") \
             OR AUTH:\"sleep OR LICENSE cc by-nc x\""
        );
        let address = query.address(Order::Newest, Some("AoJ+x/=="));
        assert!(address.contains("cursorMark=AoJ%2Bx%2F%3D%3D"));
        assert!(!address.contains([' ', '"', '(']));
    }

    #[test]
    fn a_doi_and_a_number_find_the_paper_they_name() {
        let query = Query::Words("https://doi.org/10.1371/journal.pbio.0030030".to_owned());
        assert_eq!(query.terms(), "DOI:\"10.1371/journal.pbio.0030030\"");
        for words in ["PMC539064", " pmc 539064 ", "pmc:539064"] {
            assert_eq!(typed_paper(words), Some(539_064), "{words}");
        }
        for words in ["539064", "pmc", "PMC protein", ""] {
            assert_eq!(typed_paper(words), None, "{words}");
        }
        assert!(Query::Words(" ?! ".to_owned()).is_empty());
    }

    #[test]
    fn markup_in_an_abstract_becomes_words() {
        assert_eq!(
            plain("<h4>Aims</h4>To see if <i>p</i> &lt; 0.05.<h4>Results:</h4>x < y"),
            "Aims: To see if p < 0.05. Results: x < y"
        );
        assert_eq!(plain("One.<b>Two:</b> three"), "One. Two: three");
        assert_eq!(plain("a\tb\nc"), "a b c");
        assert_eq!(plain("<"), "<");
    }

    #[test]
    fn a_day_is_written_the_way_it_is_said() {
        assert_eq!(day("2004-12-28"), "28 December 2004");
        assert_eq!(day("2004-13-28"), "2004");
        assert_eq!(day("2004"), "2004");
        assert_eq!(day("soon"), "");
    }

    #[test]
    fn a_paper_reads_back_as_it_was_written_but_for_its_abstract() {
        let mut paper = read(REPLY).unwrap().papers.remove(0);
        let mut out = String::new();
        paper.encode(&mut out);
        paper.summary.clear();
        assert_eq!(Paper::decode(out.trim_end_matches('\n')), Some(paper));
        let old = Paper::decode("12\tA title").unwrap();
        assert_eq!((old.number, old.title.as_str()), (12, "A title"));
        assert!(!old.licence.allows());
        assert_eq!(Paper::decode("x\tA title"), None);
    }
}
