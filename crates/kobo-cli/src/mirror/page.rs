//! Making the pages Mirror shows.

use kobo_article::{Answer, Clipping, Fetch, Options, Request};
use kobo_mirror_format::Kind;
use std::fmt::Write as _;
use std::path::Path;

/// The panel a picture is made for when nothing is known about the reader:
/// the largest common one, which the others scale down from cleanly.
const PANEL: (u32, u32) = kobo_article::PANEL;

/// Room left in a page for its header and its text once the pictures are in.
const HEADER_ROOM: usize = 64 * 1024;

/// A page ready to hand over.
pub struct Made {
    pub title: String,
    /// What the book would be called in a folder.
    pub file_name: String,
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

/// How a page's book is made. The time written into it is fixed, so the same
/// page always makes the same bytes, which is how a page that has not
/// changed is known not to need sending.
pub fn options(pictures: bool) -> Options {
    Options {
        pictures,
        max_pictures: 24,
        pictures_deadline: std::time::Duration::from_secs(20),
        picture_timeout: std::time::Duration::from_secs(8),
        max_book_bytes: kobo_mirror_format::MOST_BYTES - HEADER_ROOM,
        modified: Some("2026-01-01T00:00:00Z".to_owned()),
        origin: kobo_article::Origin::Open,
        formulas: true,
        ..Options::default()
    }
}

/// Makes a book of what is on a page.
///
/// With an address it is a web page, and the story is looked for in it. When
/// there is none to find, or no address, the whole of it is the page: it was
/// what somebody had in front of them, so it is worth showing as it is.
///
/// `seen` is how the sentences on the screen begin. When the story found has
/// none of them, it is some other part of the page.
pub fn from_html(
    html: &str,
    title: &str,
    address: &str,
    fetch: &dyn Fetch,
    pictures: bool,
    seen: &[String],
) -> Result<Made, String> {
    let options = Options {
        seen: seen.to_vec(),
        ..options(pictures)
    };
    let web = kobo_article::address::is_web_address(address);
    let story = if web {
        kobo_article::clip(&titled(html, title), address, fetch, &options).ok()
    } else {
        None
    };
    let made: Clipping = if let Some(story) = story {
        story
    } else {
        let (base, title) = if web {
            (address, without_site(title, address))
        } else {
            (NOWHERE, title)
        };
        let whole = if web { main_part(html) } else { html };
        let origin = if web {
            kobo_article::Origin::Open
        } else {
            kobo_article::Origin::MadeHere
        };
        let options = Options { origin, ..options };
        kobo_article::document(whole, title, base, fetch, &options)
            .map_err(|refusal| refusal.to_string())?
    };
    Ok(made.into())
}

impl From<Clipping> for Made {
    fn from(made: Clipping) -> Self {
        Self {
            title: made.title,
            file_name: made.file_name,
            kind: Kind::Book,
            bytes: made.epub,
        }
    }
}

/// A tab's name without the site's, when that is what it ends in. The site is
/// known by its address: "Stack Overflow" and stackoverflow.com are one.
fn without_site<'a>(title: &'a str, address: &str) -> &'a str {
    let letters = |text: &str| -> String {
        text.chars()
            .filter(|letter| letter.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let host = kobo_article::address::host_of(address).unwrap_or_default();
    let is_site = |name: &str| {
        let name = letters(name);
        name == letters(&host) || host.split('.').any(|part| letters(part) == name)
    };
    [" - ", " | ", " \u{2013} ", " \u{2014} ", " \u{b7} "]
        .iter()
        .find_map(|mark| title.rsplit_once(mark).filter(|(_, name)| is_site(name)))
        .map_or(title, |(name, _)| name.trim_end())
}

/// What a page says is the main part of it, without the menus round it, or
/// all of it when it does not say.
fn main_part(html: &str) -> &str {
    let part = html.find("<main").and_then(|start| {
        let end = html.rfind("</main>")?;
        html.get(start..end)
    });
    part.filter(|part| part.len() > 200).unwrap_or(html)
}

/// The page with its name in it. One read off a screen is only what was
/// drawn, and its name was drawn on the tab.
fn titled<'a>(html: &'a str, title: &str) -> std::borrow::Cow<'a, str> {
    let starts = html.get(..html.len().min(4096)).unwrap_or(html);
    if title.trim().is_empty() || starts.to_ascii_lowercase().contains("<title") {
        return html.into();
    }
    format!(
        "<html><head><title>{}</title></head><body>{html}</body></html>",
        escape(title.trim())
    )
    .into()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Makes a book of a page made on this computer, whose pictures are files in
/// `folder` named plainly in it.
pub fn from_folder(html: &str, title: &str, folder: &Path) -> Result<Made, String> {
    let options = Options {
        // A paper has a formula every few lines, each a small picture. The
        // size of the whole is still held to what the reader takes.
        max_pictures: 600,
        origin: kobo_article::Origin::MadeHere,
        ..options(true)
    };
    kobo_article::document(html, title, NOWHERE, &Folder(folder), &options)
        .map(Made::from)
        .map_err(|refusal| refusal.to_string())
}

/// Answers for the pictures in one folder and nothing outside it.
struct Folder<'a>(&'a Path);

impl Fetch for Folder<'_> {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        let name = request
            .address
            .strip_prefix(NOWHERE)
            .filter(|name| {
                !name.is_empty()
                    && !name.starts_with('.')
                    && name
                        .chars()
                        .all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
            })
            .ok_or("That picture is not part of the page.")?;
        let body = std::fs::read(self.0.join(name)).map_err(|error| error.to_string())?;
        if body.len() > request.max_bytes {
            return Err("The picture is too large.".to_owned());
        }
        Ok(Answer {
            body,
            address: request.address.to_owned(),
        })
    }
}

/// What the pictures of a document with no address are read against. The
/// name is reserved for never existing, so nothing is ever fetched from it.
pub const NOWHERE: &str = "https://document.invalid/";

/// A picture fitted to the panel, in greys.
pub fn picture(bytes: &[u8], title: &str, kind: Kind) -> Result<Made, String> {
    let picture = kobo_image::decode(bytes)
        .and_then(|picture| picture.fit(PANEL.0, PANEL.1))
        .map_err(|error| error.to_string())?;
    let bytes = kobo_image::encode_png_grey(picture.width(), picture.height(), picture.grey())
        .map_err(|error| error.to_string())?;
    Ok(Made {
        title: title.to_owned(),
        file_name: String::new(),
        kind,
        bytes,
    })
}

/// Markdown as HTML, with its tables.
pub fn markdown(text: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let parser = Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES,
    );
    let mut out = String::with_capacity(text.len() * 3 / 2);
    html::push_html(&mut out, parser);
    out
}

/// Whether the page in `book` has a link to `address`.
pub fn links_to(book: &[u8], address: &str) -> bool {
    kobo_doc::epub::parse(book).is_ok_and(|book| {
        let mut links = book.outside.iter().chain(&book.links);
        links.any(|link| link.target.trim() == address)
    })
}

/// A short name for these bytes.
pub fn digest(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    digest.as_ref()[..12]
        .iter()
        .fold(String::new(), |mut name, byte| {
            let _ = write!(name, "{byte:02x}");
            name
        })
}

#[cfg(test)]
mod tests {
    use super::{digest, from_html, markdown};

    struct NoNetwork;

    impl kobo_article::Fetch for NoNetwork {
        fn fetch(
            &self,
            request: &kobo_article::Request<'_>,
        ) -> Result<kobo_article::Answer, String> {
            Err(format!("asked for {}", request.address))
        }
    }

    fn words(epub: &[u8]) -> String {
        let book = kobo_doc::epub::parse(epub).expect("a book opens");
        book.blocks
            .iter()
            .filter_map(|block| block.text())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn two_lines_with_no_address_are_a_page() {
        let made = from_html(
            "<p>Milk</p><p>Eggs</p>",
            "Shopping",
            "",
            &NoNetwork,
            true,
            &[],
        )
        .expect("a page");
        assert_eq!(words(&made.bytes), "Shopping\nMilk\nEggs");
    }

    #[test]
    fn a_page_made_here_reaches_only_the_pictures_beside_it() {
        use kobo_article::Fetch as _;
        let folder =
            std::env::temp_dir().join(format!("cobalt-mirror-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::write(folder.join("p1-2.png"), b"picture").expect("a file");
        let ask = |name: &str| {
            super::Folder(&folder).fetch(&kobo_article::Request {
                address: &format!("{}{name}", super::NOWHERE),
                referer: None,
                kind: kobo_article::Kind::Picture,
                max_bytes: 100,
                timeout: std::time::Duration::from_secs(1),
            })
        };
        assert_eq!(ask("p1-2.png").expect("the picture").body, b"picture");
        assert!(ask("../p1-2.png").is_err());
        assert!(ask("%2e%2e/p1-2.png").is_err());
        assert!(ask(".hidden").is_err());
        std::fs::remove_dir_all(&folder).expect("cleared");
    }

    #[test]
    fn a_page_read_off_the_screen_keeps_the_name_on_its_tab() {
        let story =
            "The kingfisher sits by the water and waits for a fish to come near. ".repeat(8);
        let html = format!("<article><p>{story}</p><p>{story}</p><p>{story}</p></article>");
        let made = from_html(
            &html,
            "Kingfishers & rivers",
            "https://example.org/birds/7",
            &NoNetwork,
            true,
            &[],
        )
        .expect("a page");
        assert_eq!(made.title, "Kingfishers & rivers");
    }

    #[test]
    fn a_document_that_opens_with_its_own_heading_is_not_titled_twice() {
        let made = from_html(
            "<h1>Minutes</h1><p>Present: all.</p>",
            "minutes-final-2",
            "",
            &NoNetwork,
            true,
            &[],
        )
        .expect("a page");
        assert_eq!(words(&made.bytes), "Minutes\nPresent: all.");
    }

    #[test]
    fn every_line_of_a_document_is_its_writers_whatever_a_web_page_would_mean_by_it() {
        let made = from_html(
            "<h2>Residual Learning</h2><h2>He, Zhang, Ren and Sun</h2><p>Share</p>\
             <p>Please subscribe to our plan.</p><p>Please subscribe to our plan.</p><h2>Notes</h2>",
            "paper",
            "",
            &NoNetwork,
            true,
            &[],
        )
        .expect("a page");
        assert_eq!(
            words(&made.bytes),
            "Residual Learning\nHe, Zhang, Ren and Sun\nShare\nPlease subscribe to our plan.\n\
             Please subscribe to our plan.\nNotes"
        );
    }

    #[test]
    fn a_title_under_the_name_of_its_journal_is_not_printed_over_it_again() {
        let made = |html: &str| {
            let made = from_html(html, "Adam: A Method", "", &NoNetwork, true, &[]);
            words(&made.expect("a page").bytes)
        };
        assert_eq!(
            made("<p>Published at ICLR 2015</p><h2>ADAM: A METHOD</h2><p>We introduce Adam.</p>"),
            "Published at ICLR 2015\nADAM: A METHOD\nWe introduce Adam."
        );
        assert_eq!(
            made("<p>We introduce Adam.</p><h2>Results</h2><p>It is quick.</p>"),
            "Adam: A Method\nWe introduce Adam.\nResults\nIt is quick."
        );
    }

    #[test]
    fn a_web_page_with_no_story_in_it_is_shown_whole() {
        let html = "<html><body><p>Out of office</p><p>Back on Monday</p></body></html>";
        let made = from_html(
            html,
            "Status",
            "https://example.org/status",
            &NoNetwork,
            true,
            &[],
        )
        .expect("a page");
        assert!(words(&made.bytes).contains("Back on Monday"));
    }

    #[test]
    fn a_question_on_the_screen_is_not_lost_to_its_longer_answers() {
        let answer = "A branch the processor guessed wrong costs it the work it had begun. ";
        let html = format!(
            "<nav><p>Jobs and companies</p></nav><main><div id=\"question\" class=\"question\">\
             <p>Why is it faster to add up a sorted array than an unsorted one?</p>\
             <p>This is the loop that adds them up, a hundred thousand times.</p></div>\
             <div id=\"answers\"><p>This is the loop that adds them up, in assembly.</p>{}</div></main>",
            format!("<div class=\"answer\"><p>{}</p></div>", answer.repeat(12)).repeat(5)
        );
        let open = |seen: &[String]| {
            let address = "https://example.org/questions/1";
            words(
                &from_html(&html, "Sorted arrays", address, &NoNetwork, true, seen)
                    .expect("a page")
                    .bytes,
            )
        };
        let shown = open(&[
            "Why is it faster to add up a sorted".to_owned(),
            "This is the loop that adds them up".to_owned(),
        ]);
        assert!(shown.contains("faster to add up a sorted array"));
        assert!(shown.contains("A branch the processor guessed wrong"));
        assert!(!shown.contains("Jobs and companies"));
    }

    #[test]
    fn a_tabs_name_loses_the_sites_and_nothing_else() {
        let named = |title| super::without_site(title, "https://stackoverflow.com/questions/1");
        assert_eq!(
            named("java - Sorted arrays - Stack Overflow"),
            "java - Sorted arrays"
        );
        assert_eq!(named("Sorted arrays - part 2"), "Sorted arrays - part 2");
    }

    #[test]
    fn the_same_page_makes_the_same_bytes() {
        let make = || {
            from_html("<p>Milk</p>", "Shopping", "", &NoNetwork, true, &[])
                .expect("a page")
                .bytes
        };
        assert_eq!(digest(&make()), digest(&make()));
    }

    #[test]
    fn a_table_in_markdown_stays_a_table() {
        assert!(markdown("| a | b |\n|---|---|\n| 1 | 2 |").contains("<table>"));
    }
}
