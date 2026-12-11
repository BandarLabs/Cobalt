//! The opening, the closing line, the style sheet, and the file name.

use std::fmt::Write as _;

use crate::body::escape;

/// A light style sheet. The reader's own type settings rule the text; this
/// only gives the opening, figures, captions, code and tables the shape a
/// reader expects.
///
/// Every selector is a bare element or a bare class. The reading component
/// reads those and passes over anything more involved, so a rule written
/// against a class inside a section would be seen by some readers and not
/// by the one this book is most often opened in.
///
/// Paragraphs are set apart by a little space rather than by an indent. An
/// article written for a screen has short paragraphs, each its own step in
/// the argument, and set solid they ran together into a column with nowhere
/// to pause.
pub const STYLESHEET: &str = "\
p { margin-top: 0; margin-bottom: 0.45em; }
.site { font-size: 0.8em; letter-spacing: 0.03em; margin: 0 0 0.5em 0; }
h1 { font-size: 1.7em; line-height: 1.15; margin: 0 0 0.4em 0; }
.dek { font-style: italic; margin: 0 0 0.6em 0; }
.byline { font-size: 0.8em; margin: 0; }
.source { font-size: 0.8em; word-wrap: break-word; }
hr { border: 0; border-top: 1px solid #999; margin: 1.2em 0; }
figure { margin: 1.2em 0; text-align: center; }
img { max-width: 100%; height: auto; }
figcaption { font-size: 0.85em; font-style: italic; margin-top: 0.4em; }
blockquote { margin: 1em 1.5em; }
pre { white-space: pre-wrap; font-size: 0.85em; }
table { border-collapse: collapse; margin: 1em 0; }
th, td { border-bottom: 1px solid #bbb; padding: 0.3em 0.5em; vertical-align: top; text-align: left; }
sup, sub { font-size: 0.75em; line-height: 0; }
";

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

/// A `YYYY-MM-DD` date as a reader would write it: "5 November 2026" in
/// English, and the date as given in any other language, where an English
/// month would be wrong.
#[must_use]
pub fn spoken_date(date: &str, language: &str) -> String {
    let english = language.is_empty() || language.to_ascii_lowercase().starts_with("en");
    let parts: Vec<&str> = date.split('-').collect();
    if let (true, [year, month, day]) = (english, parts.as_slice()) {
        if let (Ok(month), Ok(day)) = (month.parse::<usize>(), day.parse::<u32>()) {
            if let Some(name) = month.checked_sub(1).and_then(|index| MONTHS.get(index)) {
                return format!("{day} {name} {year}");
            }
        }
    }
    date.to_owned()
}

/// What the article opens with.
pub struct Opening<'a> {
    pub title: &'a str,
    pub site: Option<&'a str>,
    /// The standfirst, when the page set one under its headline.
    pub dek: Option<&'a str>,
    pub byline: Option<&'a str>,
    pub date: Option<&'a str>,
    /// The lead picture's file name, when the article kept no picture of
    /// its own and the page's preview picture stands in for one.
    pub lead: Option<&'a str>,
}

/// Writes the opening: the lines above the story, which starts under them on
/// the same page.
///
/// It used to be a title page, a file of its own. The reader starts a page
/// at every file a book's contents name, so the first page of every article
/// was a headline, two short lines and a web address at the top of an
/// otherwise empty panel, and the story began overleaf. A magazine sets the
/// same things as the head of the article: where it ran, small; the
/// headline; the standfirst; who wrote it and when, on one quiet line; a
/// rule; and then the story.
///
/// The site, and the writer and date, are set in `<small>`, which is how the
/// markup says small print without a style sheet. Where the article came
/// from is not here: it is what a reader wants once, after reading, and is
/// the closing line.
#[must_use]
pub fn opening(page: &Opening<'_>) -> String {
    let mut out = String::new();
    if let Some(site) = page.site {
        let _ = writeln!(out, "<p class=\"site\"><small>{}</small></p>", escape(site));
    }
    let _ = writeln!(out, "<h1>{}</h1>", escape(page.title));
    if let Some(dek) = page.dek {
        let _ = writeln!(out, "<p class=\"dek\">{}</p>", escape(dek));
    }
    let credit: Vec<&str> = [page.byline, page.date].into_iter().flatten().collect();
    if !credit.is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"byline\"><small>{}</small></p>",
            escape(&credit.join(" \u{b7} "))
        );
    }
    out.push_str("<hr/>\n");
    if let Some(lead) = page.lead {
        let _ = writeln!(
            out,
            "<figure><img src=\"{}\" alt=\"\"/></figure>",
            escape(lead)
        );
    }
    out
}

/// The longest an address is written out in the closing line. Past this it
/// is a paragraph of query string, and the link under it still goes to the
/// whole of it.
const MAX_SHOWN_ADDRESS: usize = 90;

/// An address as a reader would say it: without the scheme, a leading
/// `www.`, a fragment or a trailing slash, and cut short when it runs on.
fn shown_address(address: &str) -> String {
    let bare = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .unwrap_or(address);
    let bare = bare.strip_prefix("www.").unwrap_or(bare);
    let bare = bare.split('#').next().unwrap_or(bare).trim_end_matches('/');
    if bare.chars().count() <= MAX_SHOWN_ADDRESS {
        return bare.to_owned();
    }
    let mut cut: String = bare.chars().take(MAX_SHOWN_ADDRESS).collect();
    cut.push('\u{2026}');
    cut
}

/// Writes the closing line: where the article was saved from, under a rule,
/// as small print.
#[must_use]
pub fn closing(source: &str) -> String {
    format!(
        "<hr/>\n<p class=\"source\"><small>Saved from <a href=\"{}\">{}</a></small></p>\n",
        escape(source),
        escape(&shown_address(source))
    )
}

/// The longest file name stem, in characters. Long enough to say what the
/// article is, short enough for every file system the reader's card uses.
const MAX_STEM: usize = 80;

/// A file name for the book, from its title.
///
/// Readable rather than slugged, since this is what the owner sees in a
/// folder, but stripped of the characters FAT file systems refuse.
#[must_use]
pub fn file_name(title: &str) -> String {
    let mut stem = String::new();
    for character in title.chars() {
        let character = match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            control if control.is_control() => ' ',
            other => other,
        };
        if character == ' ' && (stem.is_empty() || stem.ends_with(' ')) {
            continue;
        }
        stem.push(character);
    }
    let mut stem = stem.trim().trim_matches('.').trim().to_owned();
    if stem.chars().count() > MAX_STEM {
        let cut: String = stem.chars().take(MAX_STEM).collect();
        // End at a word where there is one, rather than mid-word.
        stem = match cut.rfind(' ') {
            Some(at) if at > MAX_STEM / 2 => cut[..at].to_owned(),
            _ => cut,
        };
        stem = stem.trim_end_matches([' ', '.', ',', ';', '-']).to_owned();
    }
    if stem.is_empty() {
        "Article".clone_into(&mut stem);
    }
    format!("{stem}.epub")
}

/// The current time as EPUB 3 wants its modified date.
#[must_use]
pub fn timestamp(seconds_since_epoch: u64) -> String {
    let days = seconds_since_epoch / 86_400;
    let rest = seconds_since_epoch % 86_400;
    let (year, month, day) = civil_date(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The calendar date `days` after 1970-01-01, by the proleptic Gregorian
/// calendar.
fn civil_date(days: u64) -> (u64, u64, u64) {
    // Shifted so that the year starts in March and the leap day falls last.
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_english_date_is_written_out_and_another_language_keeps_the_numbers() {
        assert_eq!(spoken_date("2026-11-05", "en-US"), "5 November 2026");
        assert_eq!(spoken_date("2026-01-30", ""), "30 January 2026");
        assert_eq!(spoken_date("2026-11-05", "de"), "2026-11-05");
    }

    #[test]
    fn the_file_name_is_the_title_without_characters_a_card_refuses() {
        assert_eq!(file_name("Tides: a/b \"study\"?"), "Tides a b study.epub");
        assert_eq!(file_name("  ...  "), "Article.epub");
        assert_eq!(file_name(""), "Article.epub");
    }

    #[test]
    fn a_long_title_is_cut_at_a_word() {
        let name = file_name(
            "New Chip-Based \u{2018}Tape Measure\u{2019} for Light Could Revolutionize Mobile Timekeeping and Enhance National Security",
        );
        assert_eq!(
            name,
            "New Chip-Based \u{2018}Tape Measure\u{2019} for Light Could Revolutionize Mobile Timekeeping.epub"
        );
    }

    #[test]
    fn the_modified_time_is_a_calendar_date_in_utc() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(timestamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(timestamp(1_794_139_200), "2026-11-08T12:00:00Z");
    }

    fn opening_of(dek: Option<&str>, byline: Option<&str>, date: Option<&str>) -> String {
        opening(&Opening {
            title: "Tides & Moons",
            site: Some("Example News"),
            dek,
            byline,
            date,
            lead: None,
        })
    }

    #[test]
    fn the_opening_sets_the_site_the_headline_the_standfirst_and_one_credit_line() {
        let page = opening_of(
            Some("What the harbour does twice a day."),
            Some("Jane Doe"),
            Some("5 November 2026"),
        );
        let site = page.find("<p class=\"site\"><small>Example News</small></p>");
        let title = page.find("<h1>Tides &amp; Moons</h1>");
        let dek = page.find("<p class=\"dek\">What the harbour does twice a day.</p>");
        let credit =
            page.find("<p class=\"byline\"><small>Jane Doe \u{b7} 5 November 2026</small></p>");
        let rule = page.find("<hr/>");
        assert!(site < title && title < dek && dek < credit && credit < rule);
        assert!(site.is_some() && rule.is_some());
    }

    #[test]
    fn an_opening_with_only_a_writer_or_only_a_date_has_no_stray_separator() {
        let writer = opening_of(None, Some("Jane Doe"), None);
        assert!(writer.contains("<p class=\"byline\"><small>Jane Doe</small></p>"));
        assert!(!writer.contains("class=\"dek\""));
        let date = opening_of(None, None, Some("5 November 2026"));
        assert!(date.contains("<p class=\"byline\"><small>5 November 2026</small></p>"));
    }

    #[test]
    fn an_opening_with_neither_writer_nor_date_has_no_credit_line_at_all() {
        let page = opening_of(None, None, None);
        assert!(!page.contains("class=\"byline\""));
        assert!(page.ends_with("<hr/>\n"));
    }

    #[test]
    fn the_opening_does_not_say_where_the_article_was_saved_from() {
        assert!(!opening_of(None, None, None).contains("Saved from"));
    }

    #[test]
    fn the_closing_line_links_to_the_whole_address_and_shows_it_without_its_scheme() {
        let line = closing("https://www.example.org/a/?b=1&c=2#top");
        assert!(line.starts_with("<hr/>"));
        assert!(line.contains("href=\"https://www.example.org/a/?b=1&amp;c=2#top\""));
        assert!(line.contains(">example.org/a/?b=1&amp;c=2</a>"));
    }

    #[test]
    fn a_long_address_is_cut_short_in_the_closing_line_and_kept_whole_in_its_link() {
        let long = format!("https://example.org/{}", "tide/".repeat(40));
        let line = closing(&long);
        assert!(line.contains(&format!("href=\"{long}\"")));
        assert!(line.contains("\u{2026}</a>"));
        assert!(shown_address(&long).chars().count() == MAX_SHOWN_ADDRESS + 1);
    }
}
