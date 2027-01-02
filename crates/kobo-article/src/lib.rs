//! Turning a web page into a book for the reader.
//!
//! The owner sees an article in a browser and wants it on the Kobo, read the
//! way a browser's reader mode shows it: the story, its headings, figures and
//! captions, and nothing of the menus, share bars, cookie notices,
//! advertisements and lists of other stories around it. Both Send to Kobo
//! and Browse use this crate to turn the page into an EPUB.
//!
//! The work is four steps, each in a module of its own:
//!
//! 1. [`extract`] finds the article with a reader-mode extractor and reads
//!    the page's own description of it: title, byline, site, date, language
//!    and lead picture.
//! 2. [`body`] rebuilds the article from a short list of elements a book
//!    needs, leaves out the furniture a page set inside the story itself,
//!    and works out which copy of each picture to fetch.
//! 3. [`picture`] converts the fetched pictures for the panel.
//! 4. The book is written with `kobo_doc::epub::write_publication`: one
//!    page that opens with the headline and the lines round it, and closes
//!    with where the article came from.
//!
//! Everything is bounded: the page, the number of pictures, the bytes and
//! time spent on each, and the book. A page that cannot be made into a book
//! is refused with a sentence that says why.
//!
//! It runs on the owner's computer and, in Browse, on the reader itself.

pub use kobo_doc::address;
pub mod body;
pub mod book;
pub mod extract;
mod matching;
pub mod picture;
mod recipe;
mod streamed;
mod web;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kobo_doc::epub::{Page, Publication, Resource};

pub use web::{PublicWeb, Web};

/// The reference panel, 1072 by 1448. Pictures are fitted to it and never
/// enlarged.
pub const PANEL: (u32, u32) = (1072, 1448);

/// The largest page accepted. A long article with all its markup is a few
/// hundred kilobytes; the largest real pages measured were under 3 MB.
pub const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// What a fetch is for, which decides what the request says it accepts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Page,
    Picture,
}

/// One bounded request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub address: &'a str,
    /// The page the picture appears on.
    pub referer: Option<&'a str>,
    pub kind: Kind,
    pub max_bytes: usize,
    pub timeout: Duration,
}

/// What a fetch answered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer {
    pub body: Vec<u8>,
    /// Where the body was served from once redirects were followed, which
    /// is what a page's own relative addresses are resolved against.
    pub address: String,
}

/// Fetches what a page refers to. [`Web`] is the real one; tests answer from
/// a table.
pub trait Fetch {
    /// The answer, with the address it finally came from.
    ///
    /// # Errors
    ///
    /// A plain sentence saying what went wrong.
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String>;

    /// The size a picture will be, when it is still on its way and the words
    /// are wanted without it. The book keeps the picture's place, so that
    /// nothing on the page moves when it comes.
    fn on_its_way(&self, _address: &str) -> Option<(u32, u32)> {
        None
    }
}

/// A fetched page: its text, and the address it was served from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebPage {
    pub html: String,
    pub address: String,
}

/// Where a page comes from, which settles what the book says of it and what
/// is done to its pictures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    /// Saved from the web, and the book closes with a line saying where.
    Saved,
    /// Still open on the computer. Nothing was saved, so nothing says so.
    Open,
    /// A document open on the computer, with pictures made there for a
    /// reader's panel. A PNG that fits the panel is used as it is: making it
    /// again can only cost it something, and lettering most of all. Nothing
    /// is around the words that is not part of it.
    MadeHere,
}

/// How a clip is made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Options {
    /// Keep pictures in colour, for a colour panel.
    pub colour: bool,
    /// Fetch pictures at all.
    pub pictures: bool,
    pub panel: (u32, u32),
    /// The most pictures fetched from one page.
    pub max_pictures: usize,
    /// The most bytes downloaded for one picture.
    pub max_picture_bytes: usize,
    /// How long one picture may take.
    pub picture_timeout: Duration,
    /// How long all the pictures together may take. Pictures not reached by
    /// then are left out, so a slow image host cannot hold a clip forever.
    pub pictures_deadline: Duration,
    /// The largest book written.
    pub max_book_bytes: usize,
    pub origin: Origin,
    /// Keep formulas as the markup they are, for a reader that typesets it.
    /// Without this a formula is the line of text it says, which every
    /// reader can show.
    pub formulas: bool,
    /// How sentences begin that somebody had in front of them when they asked
    /// for the page. A page can hold several things to read, a question and
    /// its answers, and the largest is not always the one that is open. A
    /// story is refused when it lacks the first of these and most of the
    /// others. Empty when nobody was looking.
    pub seen: Vec<String>,
    /// The modified time written into the book. Left empty, the current
    /// time; tests set it so the same page gives the same bytes.
    pub modified: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            colour: false,
            pictures: true,
            panel: PANEL,
            max_pictures: 40,
            max_picture_bytes: 10 * 1024 * 1024,
            picture_timeout: Duration::from_secs(20),
            pictures_deadline: Duration::from_secs(90),
            max_book_bytes: 20 * 1024 * 1024,
            origin: Origin::Saved,
            formulas: false,
            seen: Vec::new(),
            modified: None,
        }
    }
}

/// Why a page was not made into a book.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The address is not an `http` or `https` address.
    BadAddress(String),
    /// The page could not be fetched.
    Unreachable(String),
    /// The address answered with something that is not a web page.
    NotAWebPage(&'static str),
    /// No block of readable text was found.
    NotAnArticle,
    /// The site answered with a check for people instead of the page.
    Blocked,
    /// The page says its story is behind a paywall, and holds too little
    /// of it to be the story.
    Paywalled,
    /// Most of what was found sits in menus, side notes or forms, which a
    /// book leaves out, so what would be saved is not the article.
    MostlyLeftOut,
    /// What was found is not the part of the page somebody had open.
    AnotherPart,
    /// The page has more elements than extraction will walk.
    TooComplex { elements: usize, limit: usize },
    /// The page itself is too large.
    PageTooLarge { bytes: usize, limit: usize },
    /// The text alone, without any pictures, is larger than a book may be.
    BookTooLarge { bytes: usize, limit: usize },
}

fn megabytes(bytes: usize) -> String {
    if bytes < 1024 * 1024 {
        return format!("{} KB", bytes.div_ceil(1024));
    }
    let tenths = bytes.saturating_mul(10) / (1024 * 1024);
    if tenths % 10 == 0 {
        format!("{} MB", tenths / 10)
    } else {
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadAddress(address) if address.is_empty() => {
                out.write_str("Enter a complete article link starting with http:// or https://.")
            }
            Self::BadAddress(address) => write!(
                out,
                "Invalid article link {address:?}. Use a full address starting with http:// or https://."
            ),
            Self::Unreachable(why) => write!(out, "The page could not be fetched: {why}."),
            Self::NotAWebPage(what) => {
                write!(out, "The address points to {what}, not a web page.")
            }
            Self::NotAnArticle => out.write_str(
                "No article found. Check that the link opens the article itself.",
            ),
            Self::Blocked => out.write_str(
                "The site requires human verification before it shows the article.",
            ),
            Self::Paywalled => out.write_str(
                "The full article is behind a paywall.",
            ),
            Self::MostlyLeftOut => out.write_str(
                "Most of this page's text is in menus, side notes or forms, so Cobalt can’t extract a complete article.",
            ),
            Self::AnotherPart => {
                out.write_str("The article on this page is not the part of it that is open.")
            }
            Self::TooComplex { elements, limit } => write!(
                out,
                "The page has {elements} elements. Cobalt can process up to {limit}."
            ),
            Self::PageTooLarge { bytes, limit } => write!(
                out,
                "This page is {}. The maximum page size is {}.",
                megabytes(*bytes),
                megabytes(*limit)
            ),
            Self::BookTooLarge { bytes, limit } => write!(
                out,
                "The article's text alone is {}, over the {} limit for a book.",
                megabytes(*bytes),
                megabytes(*limit)
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// A finished clip.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clipping {
    pub title: String,
    /// The site it came from, as the line over the book's headline names it.
    pub site: Option<String>,
    /// A file name for the book, from its title.
    pub file_name: String,
    pub epub: Vec<u8>,
    /// Pictures in the book.
    pub pictures: usize,
    /// Letters of the article's own text in the book, ignoring whitespace:
    /// what two books of the same page are weighed by.
    pub letters: usize,
    /// Plain sentences about anything left out, for the owner.
    pub notes: Vec<String>,
}

/// Turns a page's bytes into text, honouring the two encodings real pages
/// still use: UTF-8, and Windows-1252 written by older sites that call it
/// ISO-8859-1.
///
/// # Errors
///
/// [`Refusal::NotAWebPage`] for a PDF, a picture or other binary data, and
/// [`Refusal::PageTooLarge`] past [`MAX_PAGE_BYTES`].
pub fn page_text(bytes: &[u8]) -> Result<String, Refusal> {
    if bytes.len() > MAX_PAGE_BYTES {
        return Err(Refusal::PageTooLarge {
            bytes: bytes.len(),
            limit: MAX_PAGE_BYTES,
        });
    }
    let head = &bytes[..bytes.len().min(1024)];
    if head.starts_with(b"%PDF") {
        return Err(Refusal::NotAWebPage("a PDF"));
    }
    if head.starts_with(b"\x89PNG")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"GIF8")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
    {
        return Err(Refusal::NotAWebPage("a picture"));
    }
    if head.starts_with(b"PK\x03\x04") {
        return Err(Refusal::NotAWebPage("an archive"));
    }
    if head.contains(&0) {
        return Err(Refusal::NotAWebPage("binary data"));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }
    let declared = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    let single_byte = declared_charset(&declared).is_some_and(|charset| {
        matches!(
            charset.as_str(),
            "windows-1252"
                | "iso-8859-1"
                | "iso8859-1"
                | "latin1"
                | "latin-1"
                | "us-ascii"
                | "ascii"
                | "cp1252"
        )
    });
    if single_byte {
        return Ok(bytes.iter().map(|byte| windows_1252(*byte)).collect());
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// The first character set a page declares, lowercased, however the page
/// quoted it: `charset=x`, `charset="x"`, `charset='x'`, or inside a
/// `content` attribute.
fn declared_charset(head: &str) -> Option<String> {
    let lower = head.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("charset") {
        rest = &rest[at + "charset".len()..];
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start().trim_start_matches(['"', '\'']);
        let end = value
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '>' | '/'))
            .unwrap_or(value.len());
        if end > 0 {
            return Some(value[..end].to_owned());
        }
    }
    None
}

/// One Windows-1252 byte as a character.
fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        other => char::from(other),
    }
}

/// Fetches a page, answering where it was finally served from: a link that
/// redirects to the article names the article's pictures relative to the
/// article, not to the link.
///
/// # Errors
///
/// [`Refusal::BadAddress`] for an address that is not a web address,
/// [`Refusal::Unreachable`] when it cannot be fetched, and the refusals of
/// [`page_text`].
pub fn fetch_page(address: &str, fetch: &dyn Fetch) -> Result<WebPage, Refusal> {
    if !address::is_web_address(address) {
        return Err(Refusal::BadAddress(address.to_owned()));
    }
    let answer = fetch
        .fetch(&Request {
            address,
            referer: None,
            kind: Kind::Page,
            max_bytes: MAX_PAGE_BYTES + 1,
            timeout: Duration::from_secs(60),
        })
        .map_err(Refusal::Unreachable)?;
    let html = page_text(&answer.body)?;
    if is_a_check_for_people(&html) {
        return Err(Refusal::Blocked);
    }
    let html = if is_plain_text(&html) {
        plain_text_page(&html)
    } else {
        html
    };
    Ok(WebPage {
        html,
        address: answer.address,
    })
}

/// Tags any web page has near its top. A file with none of them in its
/// first few kilobytes is plain text, however its address ends.
const PAGE_TAGS: [&str; 9] = [
    "<!doctype",
    "<html",
    "<head",
    "<body",
    "<title",
    "<meta",
    "<p",
    "<div",
    "<br",
];

/// Whether a fetched document is plain text rather than a web page.
fn is_plain_text(text: &str) -> bool {
    let mut end = text.len().min(8 * 1024);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = text[..end].to_ascii_lowercase();
    !PAGE_TAGS.iter().any(|tag| head.contains(tag))
}

/// The longest first block of a text file that is taken for its title.
const TEXT_TITLE_CHARS: usize = 120;

/// A plain text file as a page of paragraphs.
///
/// A text file parts its paragraphs with blank lines and wraps its lines at
/// a fixed width. Read as a web page it was one paragraph, so a book of
/// fifty thousand words opened as a single block with no breaks at all.
/// Each run of lines between blank lines is one paragraph here, its lines
/// joined with spaces, and a short first run is the title.
fn plain_text_page(text: &str) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            if !current.is_empty() {
                blocks.push(current.join(" "));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current.join(" "));
    }
    let blocks = body::reflowed(blocks);
    let title = blocks
        .first()
        .filter(|first| first.chars().count() <= TEXT_TITLE_CHARS)
        .cloned();
    let mut page = String::from("<!DOCTYPE html><html><head>");
    if let Some(title) = &title {
        page.push_str(&format!("<title>{}</title>", body::escape(title)));
    }
    page.push_str("</head><body><article>");
    if let Some(title) = &title {
        page.push_str(&format!("<h1>{}</h1>", body::escape(title)));
    }
    for block in blocks.iter().skip(usize::from(title.is_some())) {
        page.push_str(&format!("<p>{}</p>", body::escape(block)));
    }
    page.push_str("</article></body></html>");
    page
}

/// Marks the services that stand between a site and a download leave on the
/// page they send instead of the one asked for.
///
/// The two widget class names are for sites that put a picture puzzle in a
/// page of their own: the page names only the site, and one paragraph says
/// why the puzzle is there. The last is the path a check that has the
/// browser work out a sum loads its script from, served by the site itself.
/// The questions after them, in their own list, are how a check drawn by a
/// site's own script reads once a browser has shown it.
const CHECK_MARKS: [&str; 13] = [
    "<title>just a moment...</title>",
    "cf-chl",
    "challenge-platform",
    "attention required! | cloudflare",
    "enable javascript and cookies to continue",
    "verify you are human",
    "px-captcha",
    "_incapsula_resource",
    "ddos-guard",
    "captcha-delivery.com",
    "g-recaptcha",
    "h-captcha",
    "/.within.website/",
];

/// How a check drawn by a site's own script reads once a browser has shown
/// it, with no service's mark left on it. A financial site's check came out
/// of the page reader as a book titled "Are you a robot?".
const CHECK_QUESTIONS: [&str; 2] = [
    "are you a robot?",
    "unusual activity from your computer network",
];

/// The most letters a book found on a check for people holds: the check's
/// few lines, the site's name and a line of its own advertising.
const CHECK_BOOK_LETTERS: usize = 1500;

/// The most readable text a check for people carries: a line or two, and a
/// button. A page with more to read than this is a page, whatever it quotes.
const CHECK_TEXT_CHARS: usize = 600;

/// Whether a page is a check for people rather than the page itself.
///
/// Such a page is small, has almost nothing to read, and says what it is in
/// a handful of fixed ways. All three are asked, so an article that quotes
/// "verify you are human" or writes about the services that ask it is never
/// taken for one. Saying "no article was found" about a page that was never
/// sent left the owner looking for something wrong with the page.
fn is_a_check_for_people(html: &str) -> bool {
    if html.len() > 64 * 1024 {
        return false;
    }
    let lower = html.to_ascii_lowercase();
    CHECK_MARKS
        .iter()
        .chain(CHECK_QUESTIONS.iter())
        .any(|mark| lower.contains(mark))
        && readable_chars(&lower) <= CHECK_TEXT_CHARS
}

/// Whether what was found on a page is a check for people asking its
/// question.
///
/// A page the browser has shown carries the site's whole layout and its
/// scripts around the check, so it can be too large and say too much for
/// the check on the page itself, and a financial site's check went out as
/// a book that way. What the extractor finds on such a page is the check's
/// own few lines, and those are asked instead.
fn is_a_check_found(article: &extract::Article, body: &body::Body) -> bool {
    if body::letters_kept(&body.nodes) > CHECK_BOOK_LETTERS {
        return false;
    }
    let mut text = article.title.to_lowercase();
    body::plain_text(&body.nodes, &mut text);
    let text = text.to_lowercase();
    CHECK_QUESTIONS
        .iter()
        .any(|question| text.contains(question))
}

/// Roughly how much a page gives to read: the characters outside its tags,
/// scripts and styles, with runs of space counted once.
fn readable_chars(html: &str) -> usize {
    let mut count = 0;
    let mut rest = html;
    let mut spaced = true;
    while let Some(open) = rest.find('<') {
        count += visible(&rest[..open], &mut spaced);
        let after = &rest[open..];
        let skipped = ["<script", "<style", "<noscript"].iter().find_map(|tag| {
            after.starts_with(tag).then(|| {
                let close = format!("</{}", &tag[1..]);
                after
                    .find(&close)
                    .map_or(after.len(), |at| at + close.len())
            })
        });
        let end = skipped.unwrap_or_else(|| after.find('>').map_or(after.len(), |at| at + 1));
        rest = &after[end..];
    }
    count + visible(rest, &mut spaced)
}

fn visible(text: &str, spaced: &mut bool) -> usize {
    let mut count = 0;
    for c in text.chars() {
        if c.is_whitespace() {
            if !*spaced {
                count += 1;
                *spaced = true;
            }
        } else {
            count += 1;
            *spaced = false;
        }
    }
    count
}

/// Said with a book of an abstract page whose paper could not be had.
pub const ABSTRACT_ONLY: &str =
    "The paper's full text could not be made into a book, so this is its abstract page.";

/// Makes the book `otherwise` would, unless `address` is an abstract page
/// whose paper is served in full, in which case the book is the paper.
///
/// The paper is tried first and the abstract kept as the fallback, since
/// only asking says whether a rendering exists. Whatever goes wrong with the
/// paper, a rendering that was never made, one too large for a book, a site
/// that timed out, the owner still gets the page they asked for, with a note
/// that it is the abstract.
fn preferring_full_text(
    address: &str,
    fetch: &dyn Fetch,
    options: &Options,
    otherwise: impl FnOnce() -> Result<Clipping, Refusal>,
) -> Result<Clipping, Refusal> {
    let Some(full) = address::full_text(address) else {
        return otherwise();
    };
    let paper =
        fetch_page(&full, fetch).and_then(|page| clip(&page.html, &page.address, fetch, options));
    if let Ok(paper) = paper {
        return Ok(paper);
    }
    let mut clipping = otherwise()?;
    clipping.notes.push(ABSTRACT_ONLY.to_owned());
    Ok(clipping)
}

/// Fetches the page at `address` and makes a book of its article, resolving
/// the page's addresses against where it was finally served from. An
/// abstract page is made into a book of its paper where the paper is served
/// in full ([`address::full_text`]).
///
/// # Errors
///
/// The refusals of [`fetch_page`] and [`clip`].
pub fn clip_address(
    address: &str,
    fetch: &dyn Fetch,
    options: &Options,
) -> Result<Clipping, Refusal> {
    preferring_full_text(address, fetch, options, || {
        let page = fetch_page(address, fetch)?;
        clip(&page.html, &page.address, fetch, options)
    })
}

/// Makes a book of a page a browser has already rendered, as [`clip`] does,
/// except that an abstract page is made into a book of its paper, as
/// [`clip_address`] does. The rendered page is the fallback, so nothing is
/// fetched twice.
///
/// # Errors
///
/// The refusals of [`clip`].
pub fn clip_rendered(
    html: &str,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
) -> Result<Clipping, Refusal> {
    preferring_full_text(page, fetch, options, || clip(html, page, fetch, options))
}

/// Words in a picture address that mark a site's logo, a stand-in image, or
/// a card drawn for link previews with the title lettered on it, which some
/// pages offer as their preview picture. None of them is a picture of the
/// story.
const NOT_A_LEAD: [&str; 16] = [
    "logo",
    "favicon",
    "placeholder",
    "default-",
    "fallback",
    "icon",
    "avatar",
    "social",
    "opengraph",
    "open_graph",
    "open-graph",
    "og-image",
    "og_image",
    "ogimage",
    "-card.",
    "_card.",
];

/// The narrowest a preview picture may be and still open a book. A
/// narrower one is a portrait of the writer or a badge, and is set small on
/// the page it came from.
const LEAD_WIDTH: u32 = 600;

/// The narrowest a preview picture that is plainly a landscape may be, and
/// how much wider than tall makes it one: three to two. A portrait or a
/// badge is square or upright. A photograph cut wide for a card is the
/// story's own picture served small, and a recipe without it has lost the
/// one picture it had.
const LANDSCAPE_LEAD: (u32, (u32, u32)) = (400, (3, 2));

/// Whether a preview picture of this size opens a book: wide enough, wide
/// and low enough, or tall enough to have been narrowed only by being
/// fitted under the opening's ceiling of `room` pixels.
fn opens_a_book(width: u32, height: u32, room: u32) -> bool {
    let (narrowest, (wide, tall)) = LANDSCAPE_LEAD;
    width >= LEAD_WIDTH
        || height >= room
        || (width >= narrowest && width.saturating_mul(tall) >= height.saturating_mul(wide))
}

/// "1 picture" or "3 pictures".
fn pictures_word(count: usize) -> String {
    if count == 1 {
        "1 picture".to_owned()
    } else {
        format!("{count} pictures")
    }
}

/// Each picture costs a manifest line and two archive headers as well as
/// its bytes.
const PER_PICTURE: usize = 512;

/// The least of an article a book may hold and still be offered as that
/// article, as a fraction of the text that was there to keep: half.
///
/// The rules that leave furniture out are guesses, and a guess that goes
/// wrong takes the story with it. A magazine article once clipped as "Saved"
/// with one paragraph of forty in the book, because nothing weighed what was
/// kept against what was dropped. Furniture inside a real article is a small
/// part of it, a twentieth or less on every page and fixture measured, so a
/// rule that has taken more than it left has not found furniture. Half is
/// the line: it is far from where honest clips sit, and past it "most of the
/// article is missing" is simply true.
const LEAST_KEPT: (usize, usize) = (1, 2);

/// Whether leaving `left_out` letters out of `body` cost it most of its
/// text, by [`LEAST_KEPT`].
fn lost_most(body: &body::Body, left_out: usize) -> bool {
    let kept = body::letters_kept(&body.nodes);
    let (least, of) = LEAST_KEPT;
    kept * of < (kept + left_out) * least
}

/// How much of a book's own text may be link text before it is a list of
/// links rather than something to read: two thirds. A post that cites its
/// sources at the end can be half links; an archive or a front page of
/// headlines is nearly all links.
const MOST_LINKS: (usize, usize) = (2, 3);

/// Whether what was found is a list of links rather than an article.
///
/// Either the text that would go in the book is itself mostly links, which
/// is an archive or an index taken whole. Or the page is mostly links and
/// what was found is a small part of the little it says outside them, which
/// is a section front: the extractor found no article there and handed back
/// the one teaser or programme note that scored best. A genuinely short post
/// on a site with a long sidebar passes the second test because the post is
/// nearly all of what its page says in plain text, however many links stand
/// around it.
fn is_list_of_links(page: extract::PageText, body: &body::Body) -> bool {
    let kept = body::letters_kept(&body.nodes);
    let linked = body::letters_linked(&body.nodes);
    let (most, of) = MOST_LINKS;
    if linked * of > kept * most {
        return true;
    }
    let page_is_mostly_links = page.linked * 2 > page.letters;
    let said_plainly = page.letters.saturating_sub(page.linked);
    page_is_mostly_links && kept.saturating_sub(linked) * 2 < said_plainly
}

/// The most letters a pictureless body may hold and still be weighed as a
/// scrap: under two lines of a page.
const SCRAP_LETTERS: usize = 100;

/// How many times a scrap's letters the page has to say outside its menus
/// before the scrap is taken for a leftover rather than the page's story.
const SCRAP_SHARE: usize = 4;

/// Whether what was found is a leftover line or two of a page that had no
/// article to find.
///
/// A page that fills itself in with scripts arrives as a shell: a banner, a
/// sign-in box, the labels of a search form. Once the boxes named as
/// furniture are gone, what the extractor has left to choose from is a
/// heading over the site's social links and the line saying who pays for
/// it, and those two lines went out as a book under the story's title. They
/// pass every other test: nothing in them is a link, and so little stood
/// beside them that most of it was kept. So the measure is the page: a
/// book of under two lines, with no picture, from a page that says several
/// times as much elsewhere, is not that page's story. A short notice on a
/// bare page is still a book, since it is most of what its page says.
///
/// What a page holds out of sight is weighed the same way. A page whose
/// script has not run can show nothing but a stand-in while the story sits
/// in it hidden, and then the stand-in is all there is to find: an
/// invisible `x` went out as a five-minute essay that way. Refused, the
/// page goes to a browser where there is one, which runs the script.
fn is_a_scrap(page: extract::PageText, body: &body::Body) -> bool {
    let kept = body::letters_kept(&body.nodes);
    let said_elsewhere = page.letters.max(page.hidden);
    kept < SCRAP_LETTERS && kept * SCRAP_SHARE < said_elsewhere && !has_pictures(&body.nodes)
}

fn has_pictures(nodes: &[body::Node]) -> bool {
    nodes.iter().any(|node| match node {
        body::Node::Text(_) => false,
        body::Node::Element(element) => has_pictures(&element.children),
        body::Node::Picture(_) => true,
    })
}

/// The fewest letters of a story a page that says it is behind a paywall
/// may hold and still be taken for the whole story: about four hundred
/// words.
///
/// A metered page that has not let the reader in shows its lead picture
/// and its caption, or that and the handful of paragraphs anyone may read,
/// which measured a couple of thousand letters. Some sites set the same
/// flag on every page and serve every word all the same, and the shortest
/// such story among a hundred and sixty clipped was well over twice this.
const PAYWALLED_LETTERS: usize = 2500;

/// Whether what was found is the part of a story a paywall lets through.
///
/// A metered news site came out as a book of its lead picture, the
/// picture's credit and the line saying where it came from, and the owner
/// had no way to know the story was missing until they opened it on the
/// reader. The page says plainly in its structured data that the story is
/// not free to read, and with that and a body far shorter than any story,
/// saying so is better than sending the picture. Neither alone is enough:
/// the flag is set on many stories served whole, and many short pages are
/// complete.
fn is_behind_a_paywall(article: &extract::Article, body: &body::Body) -> bool {
    article.paywalled && body::letters_kept(&body.nodes) < PAYWALLED_LETTERS
}

/// The article rebuilt for a book, with its lead figure put back, and
/// checked to be most of what the extractor found.
///
/// Text lost to names is recovered: a class or an id is the page's own word
/// for a box, the extractor's choice is a measurement of where the page's
/// text is, and when the two disagree about most of an article the word is
/// the one that is wrong. The body is rebuilt with names ignored, which lets
/// the page's real sign-up box back in beside the story, and that is the
/// better mistake. Text lost to what an element is cannot be recovered the
/// same way, since a form is a form whatever the page meant by it, so that
/// is refused in a sentence.
fn rebuilt_body(
    article: &extract::Article,
    page: &str,
    title: &str,
    formulas: bool,
) -> Result<body::Body, Refusal> {
    let content = dom_query::Document::from(article.content.as_str());
    let marked = content.select("#readability-page-1");
    let root = match marked.nodes().first() {
        Some(root) => *root,
        None => content
            .select("body")
            .nodes()
            .first()
            .copied()
            .ok_or(Refusal::NotAnArticle)?,
    };
    if let Some(figure) = &article.lead_figure {
        root.prepend_html(figure.as_str());
    }
    let rebuild = |names| {
        body::rebuild(
            &root,
            page,
            title,
            article.byline.as_deref(),
            article.dek.as_deref(),
            names,
            formulas,
        )
    };
    // Weighed together. Names and kinds each taking a third leave a third,
    // and neither alone had taken more than it left, so a book of a third
    // of its article went out as whole.
    let lost = |body: &body::Body| lost_most(body, body.left_to_names + body.left_to_kind);
    let mut body = rebuild(body::Names::Trusted);
    if lost(&body) && body.left_to_names > 0 {
        body = rebuild(body::Names::Ignored);
    }
    if let Some(published) = &article.published {
        body::drop_repeated_date(&mut body.nodes, published);
    }
    if is_behind_a_paywall(article, &body) {
        return Err(Refusal::Paywalled);
    }
    if is_a_check_found(article, &body) {
        return Err(Refusal::Blocked);
    }
    if !has_words(&body.nodes) {
        return Err(Refusal::NotAnArticle);
    }
    if lost(&body) {
        return Err(Refusal::MostlyLeftOut);
    }
    if is_list_of_links(article.page_text, &body) || is_a_scrap(article.page_text, &body) {
        return Err(Refusal::NotAnArticle);
    }
    Ok(body)
}

/// Who wrote the article: the page's own description of itself first, and
/// failing that the lines the article printed above its first paragraph. A
/// writer who gives the site their own name is named once, by the site.
fn byline_of(article: &extract::Article, body: &body::Body, site: Option<&str>) -> Option<String> {
    article
        .byline
        .clone()
        .or_else(|| body.credit.clone())
        .filter(|byline| !site.is_some_and(|site| site.trim().eq_ignore_ascii_case(byline.trim())))
}

/// The page's preview picture, for the opening of an article that kept
/// no picture of its own. Often it is the story's main photograph; a site's
/// logo offered in its place is recognised by name and passed over.
fn lead_picture(
    article: &extract::Article,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
    allowance: &mut Allowance,
) -> Option<picture::Prepared> {
    let lead = lead_address(article)?;
    let wanted = body::Picture {
        address: lead.to_owned(),
        alt: String::new(),
        opening: true,
    };
    let mut quiet = Vec::new();
    fetch_pictures(
        std::slice::from_ref(&wanted),
        page,
        fetch,
        options,
        allowance,
        &mut quiet,
    )
    .pop()
    .flatten()
    .filter(|ready| is_a_lead(ready, options))
}

/// Where the page's preview picture is, if its name does not give it away as
/// something else.
fn lead_address(article: &extract::Article) -> Option<&str> {
    let lead = article.lead_image.as_deref()?;
    let lower = lead.to_ascii_lowercase();
    (!NOT_A_LEAD.iter().any(|word| lower.contains(word))).then_some(lead)
}

fn is_a_lead(ready: &picture::Prepared, options: &Options) -> bool {
    opens_a_book(ready.width, ready.height, opening_room(options.panel).1)
}

/// Lets pictures into `room` bytes in page order, the lead first, and
/// answers how many did not fit.
fn fit_pictures(
    lead: &mut Option<picture::Prepared>,
    prepared: &mut [Option<picture::Prepared>],
    mut room: usize,
) -> usize {
    let mut over = 0;
    for picture in std::iter::once(lead).chain(prepared.iter_mut()) {
        if let Some(ready) = picture {
            let cost = ready.bytes.len() + PER_PICTURE;
            if cost <= room {
                room -= cost;
            } else {
                *picture = None;
                over += 1;
            }
        }
    }
    over
}

/// The book's picture files: the lead, then the body's in page order, each
/// carried only while a page still shows it.
fn picture_files(
    lead: Option<(picture::Prepared, String)>,
    prepared: Vec<Option<picture::Prepared>>,
    names: &[Option<String>],
    article_xhtml: &str,
) -> Vec<Resource> {
    let mut resources = Vec::new();
    if let Some((lead, name)) = lead {
        resources.push(Resource {
            name,
            media_type: lead.media_type.to_owned(),
            bytes: lead.bytes,
            cover: true,
        });
    }
    for (picture, name) in prepared.into_iter().zip(names) {
        if let (Some(picture), Some(name)) = (picture, name) {
            if !article_xhtml.contains(&format!("src=\"{name}\"")) {
                continue;
            }
            let cover = resources.is_empty();
            resources.push(Resource {
                name: name.clone(),
                media_type: picture.media_type.to_owned(),
                bytes: picture.bytes,
                cover,
            });
        }
    }
    resources
}

/// The file name each prepared picture will have.
fn picture_names(prepared: &[Option<picture::Prepared>]) -> Vec<Option<String>> {
    prepared
        .iter()
        .enumerate()
        .map(|(index, picture)| {
            picture
                .as_ref()
                .map(|picture| format!("images/{}.{}", index + 1, picture.extension))
        })
        .collect()
}

/// Writes the book, refusing one that came out over the limit.
fn write_book(
    publication: &Publication,
    sections: &[kobo_doc::epub::Section],
    limit: usize,
) -> Result<Vec<u8>, Refusal> {
    let text: usize = publication.pages.iter().map(|page| page.body.len()).sum();
    let epub = kobo_doc::epub::write_publication_with_sections(publication, &[sections])
        .map_err(|_| Refusal::BookTooLarge { bytes: text, limit })?;
    if epub.len() > limit {
        return Err(Refusal::BookTooLarge {
            bytes: epub.len(),
            limit,
        });
    }
    Ok(epub)
}

fn modified_time(options: &Options) -> String {
    options.modified.clone().unwrap_or_else(|| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        book::timestamp(now)
    })
}

fn check_page(html: &str, page: &str) -> Result<(), Refusal> {
    if !address::is_web_address(page) {
        return Err(Refusal::BadAddress(page.to_owned()));
    }
    if html.len() > MAX_PAGE_BYTES {
        return Err(Refusal::PageTooLarge {
            bytes: html.len(),
            limit: MAX_PAGE_BYTES,
        });
    }
    // Asked of every page, downloaded or rendered: a browser that could not
    // pass a check hands back the check, and that is no more an article than
    // the one a download got.
    if is_a_check_for_people(html) {
        return Err(Refusal::Blocked);
    }
    Ok(())
}

/// The body's pictures, then the lead picture when the body kept none, all
/// within one allowance.
fn all_pictures(
    article: &extract::Article,
    body: &body::Body,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
    notes: &mut Vec<String>,
) -> (Vec<Option<picture::Prepared>>, Option<picture::Prepared>) {
    let mut allowance = Allowance::new(options);
    let prepared = fetch_pictures(&body.pictures, page, fetch, options, &mut allowance, notes);
    let lead = if prepared.iter().any(Option::is_some) {
        None
    } else {
        lead_picture(article, page, fetch, options, &mut allowance)
    };
    (prepared, lead)
}

/// Makes a book of the article in `html`, which came from `page`.
///
/// # Errors
///
/// A [`Refusal`] saying why the page could not be made into a book.
pub fn clip(
    html: &str,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
) -> Result<Clipping, Refusal> {
    clip_as(html, page, fetch, options, None)
}

/// Makes a book of `html`, a passage the owner chose on `page` and made
/// into a page of its own.
///
/// The book says it came from `page`, as it did, but it is known by the
/// passage as well as the address. Known by the address alone, it would be
/// taken on the reader for the whole article from that page, and either
/// would replace the other.
///
/// # Errors
///
/// The refusals of [`clip`].
pub fn clip_selection(
    html: &str,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
) -> Result<Clipping, Refusal> {
    clip_as(html, page, fetch, options, Some(html))
}

/// What a book from `source` is known by, and a book of `passage` from it
/// when it holds only a passage.
///
/// A digest of the whole address rather than the address with its
/// punctuation flattened, which two different pages could share, and one
/// that differs for every passage, so that an article and the passages
/// taken from it never stand for one another. The kind is said in words,
/// so a person looking at a book can tell which it is.
#[must_use]
pub fn identifier(source: &str, passage: Option<&str>) -> String {
    match passage {
        None => format!(
            "urn:cobalt:article-{}",
            kobo_net::sha256::hex_digest(source.as_bytes())
        ),
        Some(passage) => {
            // An address never holds a zero byte, so the two cannot run
            // into each other.
            let mut both = source.as_bytes().to_vec();
            both.push(0);
            both.extend_from_slice(passage.as_bytes());
            format!("urn:cobalt:excerpt-{}", kobo_net::sha256::hex_digest(&both))
        }
    }
}

/// Whether a story is the part of its page that was open: it has the first of
/// the sentences that begin as `seen` do, or most of them. An answer that
/// quotes the question has one, and a promotion printed over an article is
/// the only one the article lacks.
///
/// Only letters and digits are held against each other: a screen has its own
/// spaces and quotation marks.
fn is_part_seen(body: &body::Body, dek: Option<&str>, seen: &[String]) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|letter| letter.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let seen: Vec<&String> = seen
        .iter()
        .filter(|sentence| !body::is_said_by_the_site(sentence))
        .collect();
    if seen.is_empty() {
        return true;
    }
    let mut text = dek.unwrap_or_default().to_owned();
    body::plain_text(&body.nodes, &mut text);
    let text = plain(&text);
    let found: Vec<bool> = seen
        .iter()
        .map(|sentence| text.contains(&plain(sentence)))
        .collect();
    found[0] || found.iter().filter(|found| **found).count() * 2 > found.len()
}

/// The story a page tells, what it is called and its text, when it is the
/// part of the page that was asked for.
fn story_of(
    html: &str,
    page: &str,
    options: &Options,
) -> Result<(extract::Article, String, body::Body), Refusal> {
    check_page(html, page)?;
    let article = extract::extract(html, page)?;
    let title = if article.title.is_empty() {
        address::host_of(page).unwrap_or_else(|| "Article".to_owned())
    } else {
        article.title.clone()
    };
    let body = rebuilt_body(&article, page, &title, options.formulas)?;
    if !is_part_seen(&body, article.dek.as_deref(), &options.seen) {
        return Err(Refusal::AnotherPart);
    }
    Ok((article, title, body))
}

fn clip_as(
    html: &str,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
    passage: Option<&str>,
) -> Result<Clipping, Refusal> {
    let mut draft = Draft::new(html, page, passage, options)?;
    let mut notes = Vec::new();
    (draft.prepared, draft.lead) = all_pictures(
        &draft.article,
        &draft.body,
        page,
        fetch,
        options,
        &mut notes,
    );
    draft.bind(options, notes)
}

/// An article that has been found in its page, and waits for its pictures.
///
/// [`clip`] fetches each picture and goes on when it is there. An app on the
/// reader cannot wait like that: it asks for something, gives the panel back
/// and is called when the answer comes. So it makes a draft, sees what the
/// draft [wants](Self::wanted), [gives](Self::give) it what arrives, and has
/// it [finished](Self::finish) with whatever is there by then.
#[derive(Debug)]
pub struct Draft {
    article: extract::Article,
    body: body::Body,
    title: String,
    page: String,
    identifier: String,
    prepared: Vec<Option<picture::Prepared>>,
    lead: Option<picture::Prepared>,
}

/// What stands over an article, beside its title.
struct Head {
    language: String,
    site: Option<String>,
    byline: Option<String>,
    date: Option<String>,
}

impl Head {
    fn of(article: &extract::Article, body: &body::Body, page: &str) -> Self {
        let language = article.language.clone().unwrap_or_else(|| "en".to_owned());
        let site = article.site.clone().or_else(|| address::host_of(page));
        Self {
            byline: byline_of(article, body, site.as_deref()),
            date: article
                .published
                .as_deref()
                .map(|date| book::spoken_date(date, &language))
                .or_else(|| body.dateline.clone()),
            language,
            site,
        }
    }
}

/// Finds the article in `html`, which came from `page`, for a book whose
/// pictures are still to come.
///
/// # Errors
///
/// The refusals of [`clip`].
pub fn draft(html: &str, page: &str) -> Result<Draft, Refusal> {
    Draft::new(html, page, None, &Options::default())
}

impl Draft {
    fn new(
        html: &str,
        page: &str,
        passage: Option<&str>,
        options: &Options,
    ) -> Result<Self, Refusal> {
        let (article, title, body) = story_of(html, page, options)?;
        // What the book says it was saved from, and what it is known by: the
        // same article reached under another name is the same book.
        let source = article.canonical.as_deref().unwrap_or(page);
        Ok(Self {
            identifier: identifier(source, passage),
            prepared: vec![None; body.pictures.len()],
            lead: None,
            title,
            page: page.to_owned(),
            article,
            body,
        })
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The addresses of the pictures the article shows, in page order. One
    /// that shows none is opened with the picture its page is announced by.
    #[must_use]
    pub fn wanted(&self) -> Vec<String> {
        if self.body.pictures.is_empty() {
            return lead_address(&self.article)
                .map(str::to_owned)
                .into_iter()
                .collect();
        }
        let mut wanted: Vec<String> = Vec::new();
        for picture in &self.body.pictures {
            if !wanted.contains(&picture.address) {
                wanted.push(picture.address.clone());
            }
        }
        wanted
    }

    /// Takes the file that came from `address`. One that cannot be used is
    /// left out, as [`clip`] leaves it out.
    pub fn give(&mut self, address: &str, bytes: &[u8], options: &Options) {
        let prepare = |opening: bool| {
            let room = if opening {
                opening_room(options.panel)
            } else {
                options.panel
            };
            picture::prepare(bytes, room, options.colour).ok()
        };
        if self.body.pictures.is_empty() {
            if lead_address(&self.article) == Some(address) {
                self.lead = prepare(true).filter(|ready| is_a_lead(ready, options));
            }
            return;
        }
        for (picture, ready) in self.body.pictures.iter().zip(&mut self.prepared) {
            if picture.address == address {
                *ready = prepare(picture.opening);
            }
        }
    }

    /// Makes the book with the pictures that have been given.
    ///
    /// # Errors
    ///
    /// [`Refusal::BookTooLarge`] when the text alone is over the limit.
    pub fn finish(self, options: &Options) -> Result<Clipping, Refusal> {
        self.bind(options, Vec::new())
    }

    /// The article as a page of its own, for a browser that shows it instead
    /// of the page it is from. It has the words of the book and is set by the
    /// style of the book, and its pictures stay where they are.
    #[must_use]
    pub fn as_page(self) -> String {
        let Self {
            article,
            mut body,
            title,
            page,
            ..
        } = self;
        let head = Head::of(&article, &body, &page);
        let names: Vec<Option<String>> = body
            .pictures
            .iter()
            .map(|picture| Some(picture.address.clone()))
            .collect();
        body::settle(&mut body.nodes, &names);
        let lead = lead_address(&article).filter(|_| names.is_empty());
        let mut text = format!(
            "<!DOCTYPE html>\n<html lang=\"{}\"><head><meta charset=\"utf-8\"/><title>{}</title>\n<style>{}</style></head><body>\n",
            body::escape(&head.language),
            body::escape(&title),
            book::STYLESHEET
        );
        text.push_str(&book::opening(&book::Opening {
            title: &title,
            site: head.site.as_deref(),
            dek: article.dek.as_deref(),
            byline: head.byline.as_deref(),
            date: head.date.as_deref(),
            lead,
        }));
        body::render_body(&body, &names, &mut text);
        text.push_str("</body></html>\n");
        text
    }

    fn bind(self, options: &Options, mut notes: Vec<String>) -> Result<Clipping, Refusal> {
        let Self {
            article,
            mut body,
            title,
            page,
            identifier,
            mut prepared,
            mut lead,
        } = self;
        let Head {
            language,
            site,
            byline,
            date,
        } = Head::of(&article, &body, &page);
        let source = article.canonical.as_deref().unwrap_or(&page);
        let opening = |lead: Option<&str>| {
            book::opening(&book::Opening {
                title: &title,
                site: site.as_deref(),
                dek: article.dek.as_deref(),
                byline: byline.as_deref(),
                date: date.as_deref(),
                lead,
            })
        };
        let closing = book::closing(source);

        // Text first: it is the book. Pictures then join in page order for as
        // long as they fit.
        let lead_name = lead
            .as_ref()
            .map(|lead| format!("images/lead.{}", lead.extension));
        let all_names = picture_names(&prepared);
        let mut text = opening(lead_name.as_deref());
        body::render_body(&body, &all_names, &mut text);
        // The package, navigation, style sheet and archive headers.
        let text_bytes = text.len() + closing.len() + book::STYLESHEET.len() + 16 * 1024;
        if text_bytes > options.max_book_bytes {
            return Err(Refusal::BookTooLarge {
                bytes: text_bytes,
                limit: options.max_book_bytes,
            });
        }
        let over_budget = fit_pictures(
            &mut lead,
            &mut prepared,
            options.max_book_bytes - text_bytes,
        );
        if over_budget > 0 {
            notes.push(format!(
                "Left out {} to keep the book under {}.",
                pictures_word(over_budget),
                megabytes(options.max_book_bytes)
            ));
        }

        let names: Vec<Option<String>> = prepared
            .iter()
            .zip(all_names)
            .map(|(picture, name)| picture.as_ref().and(name))
            .collect();
        body::settle(&mut body.nodes, &names);
        let sections = body::sections(&mut body.nodes, &title);
        let lead = lead.zip(lead_name);
        // One file: the opening, the story under it, and the closing line. A
        // file of its own for the opening would be a page of its own.
        let mut article_xhtml = opening(lead.as_ref().map(|(_, name)| name.as_str()));
        body::render_body(&body, &names, &mut article_xhtml);
        article_xhtml.push_str(&closing);
        let resources = picture_files(lead, prepared, &names, &article_xhtml);
        let pictures = resources.len();

        let epub = write_book(
            &Publication {
                title: title.clone(),
                author: byline,
                language,
                publisher: site.clone(),
                date: article.published.clone(),
                source: Some(source.to_owned()),
                identifier: Some(identifier),
                modified: modified_time(options),
                stylesheet: Some(book::STYLESHEET.to_owned()),
                pages: vec![Page {
                    title: title.clone(),
                    body: article_xhtml,
                }],
                resources,
            },
            &sections,
            options.max_book_bytes,
        )?;
        Ok(Clipping {
            file_name: book::file_name(&title),
            site,
            title,
            epub,
            pictures,
            letters: body::letters_kept(&body.nodes),
            notes,
        })
    }
}

/// Whether a document prints a title of its own: it opens with a heading, or
/// one near its start says what the document is called. A paper may have the
/// name of its journal over the title.
fn has_title(nodes: &[body::Node], title: &str) -> bool {
    let mut blocks = nodes.iter().filter_map(|node| match node {
        body::Node::Element(element) => Some(element),
        _ => None,
    });
    let is_heading = |element: &body::Element| matches!(element.name, "h1" | "h2" | "h3");
    let says = |element: &body::Element| {
        let mut text = String::new();
        body::plain_text(&element.children, &mut text);
        is_heading(element) && body::comparable(&text) == body::comparable(title)
    };
    blocks.next().is_some_and(is_heading) || blocks.take(7).any(says)
}

/// Makes a book of a page that is known to be the reading and nothing else:
/// a note, a letter, a document out of a word processor.
///
/// Nothing is looked for in it and nothing is left out by name. [`clip`]
/// guesses which box of a web page holds the story, and every guess it makes
/// is wrong about a page with no boxes: a list of notes is taken for a menu,
/// two lines for a leftover. `page` is only what the pictures' addresses are
/// read against, so the book does not say it was saved from there.
///
/// The title is printed over the text unless the text opens with a heading,
/// which is what somebody wrote as its title.
///
/// # Errors
///
/// [`Refusal::NotAnArticle`] when there is not a word or a picture in it,
/// and the size refusals of [`clip`].
pub fn document(
    html: &str,
    title: &str,
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
) -> Result<Clipping, Refusal> {
    if html.len() > MAX_PAGE_BYTES {
        return Err(Refusal::PageTooLarge {
            bytes: html.len(),
            limit: MAX_PAGE_BYTES,
        });
    }
    let content = dom_query::Document::from(html);
    let bodies = content.select("body");
    let root = bodies.nodes().first().ok_or(Refusal::NotAnArticle)?;
    let names = match options.origin {
        Origin::MadeHere => body::Names::Own,
        Origin::Saved | Origin::Open => body::Names::Ignored,
    };
    let mut body = body::rebuild(root, page, "", None, None, names, options.formulas);
    if !has_words(&body.nodes) && !has_pictures(&body.nodes) {
        return Err(Refusal::NotAnArticle);
    }
    let mut notes = Vec::new();
    let mut allowance = Allowance::new(options);
    let mut prepared = fetch_pictures(
        &body.pictures,
        page,
        fetch,
        options,
        &mut allowance,
        &mut notes,
    );
    let mut text = String::new();
    if !has_title(&body.nodes, title) && !title.trim().is_empty() {
        text.push_str("<h1>");
        text.push_str(&body::escape(title.trim()));
        text.push_str("</h1>\n");
    }
    let names = picture_names(&prepared);
    let mut measured = text.clone();
    body::render_body(&body, &names, &mut measured);
    let space = options
        .max_book_bytes
        .saturating_sub(measured.len() + book::STYLESHEET.len() + 16 * 1024);
    let over = fit_pictures(&mut None, &mut prepared, space);
    if over > 0 {
        notes.push(format!(
            "Left out {} to keep the book under {}.",
            pictures_word(over),
            megabytes(options.max_book_bytes)
        ));
    }
    let names: Vec<Option<String>> = prepared
        .iter()
        .zip(names)
        .map(|(picture, name)| picture.as_ref().and(name))
        .collect();
    body::settle(&mut body.nodes, &names);
    let sections = body::sections(&mut body.nodes, title);
    body::render_body(&body, &names, &mut text);
    let resources = picture_files(None, prepared, &names, &text);
    let pictures = resources.len();
    let title = Some(title.trim())
        .filter(|title| !title.is_empty())
        .unwrap_or("Untitled")
        .to_owned();
    let epub = write_book(
        &Publication {
            title: title.clone(),
            language: "en".to_owned(),
            identifier: Some(identifier(page, Some(html))),
            modified: modified_time(options),
            stylesheet: Some(book::STYLESHEET.to_owned()),
            pages: vec![Page {
                title: title.clone(),
                body: text,
            }],
            resources,
            ..Publication::default()
        },
        &sections,
        options.max_book_bytes,
    )?;
    Ok(Clipping {
        file_name: book::file_name(&title),
        site: None,
        title,
        epub,
        pictures,
        letters: body::letters_kept(&body.nodes),
        notes,
    })
}

fn has_words(nodes: &[body::Node]) -> bool {
    nodes.iter().any(|node| match node {
        body::Node::Text(text) => !text.trim().is_empty(),
        body::Node::Element(element) => has_words(&element.children),
        body::Node::Picture(_) => false,
    })
}

/// Fetches and prepares pictures in page order, within the count, size and
/// time allowed. Each answer is the prepared picture, or nothing when it was
/// not used.
/// What is left of one clip's picture budget: how many more may be fetched
/// and when fetching must stop. Shared by every pass, so the lead picture
/// tried after the body's cannot be a forty-first, or start after the time
/// has run out.
struct Allowance {
    pictures: usize,
    until: Instant,
}

impl Allowance {
    fn new(options: &Options) -> Self {
        Self {
            pictures: options.max_pictures,
            until: Instant::now() + options.pictures_deadline,
        }
    }
}

/// The share of the panel's height the picture a story opens with may take,
/// in hundredths.
///
/// The opening sets the headline, the standfirst and the credit above it,
/// and the story is meant to start under it on the same page. A picture is
/// placed whole or not at all, so one made to fill the panel went over to
/// the second page and took the start of the story with it, leaving the
/// first page a headline over white. Two fifths leaves room for a headline
/// of three lines above it and the first lines of the story below.
const OPENING_PICTURE_SHARE: u32 = 40;

/// The room the picture a story opens with is fitted to.
fn opening_room(panel: (u32, u32)) -> (u32, u32) {
    let height = u64::from(panel.1) * u64::from(OPENING_PICTURE_SHARE) / 100;
    (panel.0, u32::try_from(height).unwrap_or(panel.1).max(1))
}

fn fetch_pictures(
    pictures: &[body::Picture],
    page: &str,
    fetch: &dyn Fetch,
    options: &Options,
    allowance: &mut Allowance,
    notes: &mut Vec<String>,
) -> Vec<Option<picture::Prepared>> {
    if !options.pictures {
        return vec![None; pictures.len()];
    }
    let mut failed = 0;
    let mut beyond_count = 0;
    let mut beyond_time = 0;
    let mut out = Vec::with_capacity(pictures.len());
    for wanted in pictures {
        if allowance.pictures == 0 {
            beyond_count += 1;
            out.push(None);
            continue;
        }
        let left = allowance.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            beyond_time += 1;
            out.push(None);
            continue;
        }
        allowance.pictures -= 1;
        let room = if wanted.opening {
            opening_room(options.panel)
        } else {
            options.panel
        };
        if let Some(size) = fetch.on_its_way(&wanted.address) {
            out.push(picture::blank(size, room));
            continue;
        }
        let answer = fetch.fetch(&Request {
            address: &wanted.address,
            referer: Some(page),
            kind: Kind::Picture,
            max_bytes: options.max_picture_bytes,
            timeout: options.picture_timeout.min(left),
        });
        let ready = match answer.map(|answer| {
            (options.origin == Origin::MadeHere)
                .then(|| picture::as_it_is(&answer.body, options.panel))
                .flatten()
                .map_or_else(|| picture::prepare(&answer.body, room, options.colour), Ok)
        }) {
            Ok(Ok(ready)) => Some(ready),
            // An icon or a tracking pixel is meant to be left out, and is not
            // worth a note.
            Ok(Err(picture::Unusable::TooSmall)) => None,
            Ok(Err(_)) | Err(_) => {
                failed += 1;
                None
            }
        };
        out.push(ready);
    }
    if failed > 0 {
        notes.push(format!(
            "Left out {} that could not be fetched or used.",
            pictures_word(failed)
        ));
    }
    if beyond_count > 0 {
        notes.push(format!(
            "Left out {} past the first {}.",
            pictures_word(beyond_count),
            options.max_pictures
        ));
    }
    if beyond_time > 0 {
        notes.push(format!(
            "Left out {} because fetching pictures took too long.",
            pictures_word(beyond_time)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every page with the same body.
    struct Serves(&'static str);

    impl Fetch for Serves {
        fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
            Ok(Answer {
                body: self.0.as_bytes().to_vec(),
                address: request.address.to_owned(),
            })
        }
    }

    /// What the reader does in steps gives the same book as doing it at once.
    #[test]
    fn a_draft_that_is_given_its_pictures_becomes_the_same_book_as_a_clip() {
        struct Photos(Vec<u8>);
        impl Fetch for Photos {
            fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
                Ok(Answer {
                    body: self.0.clone(),
                    address: request.address.to_owned(),
                })
            }
        }
        let photo = picture::tests::photograph(1600, 900, image::ImageFormat::Jpeg);
        let options = Options {
            modified: Some("2026-12-26T00:00:00Z".into()),
            ..Options::default()
        };
        for figures in [
            "<figure><img src=\"/crab.jpg\"><figcaption>A crab.</figcaption></figure>\
             <figure><img src=\"/tide.jpg\"></figure>",
            "",
        ] {
            let html = format!(
                "<html><head><title>Tides</title>\
                 <meta property=\"og:image\" content=\"https://example.com/shore.jpg\"></head>\
                 <body><article><h1>Tides</h1>{}{figures}{}</article></body></html>",
                paragraph(1),
                paragraph(2).repeat(5)
            );
            let mut draft = draft(&html, PAGE).expect("an article");
            let wanted = draft.wanted();
            assert_eq!(wanted.len(), if figures.is_empty() { 1 } else { 2 });
            for address in wanted {
                draft.give(&address, &photo, &options);
            }
            let once = clip(&html, PAGE, &Photos(photo.clone()), &options);
            let steps = draft.finish(&options);
            assert_eq!(steps, once);
            assert!(steps.is_ok_and(|book| book.pictures > 0));
        }
    }

    /// A check for people sent in place of the page is said to be one, not
    /// called a page with no article on it.
    #[test]
    fn a_check_for_people_is_named_for_what_it_is() {
        let check = "<!DOCTYPE html><html><head><title>Just a moment...</title></head>\
                     <body><div id=\"challenge-platform\"></div></body></html>";
        assert_eq!(fetch_page(PAGE, &Serves(check)), Err(Refusal::Blocked));
        assert!(Refusal::Blocked.to_string().contains("human verification"));
        // An ordinary page is fetched as it was.
        let page = "<html><head><title>Tides</title></head><body><p>The tide.</p></body></html>";
        assert_eq!(
            fetch_page(PAGE, &Serves(page)).map(|page| page.html.len()),
            Ok(page.len())
        );
    }

    /// What a site says around its story is on the screen beside it, and says
    /// nothing of which part of the page is being read.
    #[test]
    fn a_story_is_the_part_on_the_screen_whatever_the_site_says_above_it() {
        let page = format!(
            "<html><head><title>Tides</title></head><body><p>Sponsored by: Harbour Paints, for \
             hulls of every size.</p><article><h1>Tides</h1>{}</article><p>This is Tides by the \
             harbour master, posted on Monday.</p></body></html>",
            (1..9).map(paragraph).collect::<String>()
        );
        let told = |seen: &[&str]| {
            let options = Options {
                seen: seen.iter().map(|&sentence| sentence.to_owned()).collect(),
                ..Options::default()
            };
            story_of(&page, PAGE, &options).map(|_| ())
        };
        let (paint, note) = (
            "Sponsored by: Harbour Paints",
            "This is Tides by the harbour",
        );
        assert_eq!(told(&[paint, "Paragraph 1. The tide comes", note]), Ok(()));
        assert_eq!(told(&[paint]), Ok(()));
        let elsewhere = [
            "A reply to it",
            "And a reply to that",
            "Paragraph 1. The tide comes",
        ];
        assert_eq!(told(&elsewhere), Err(Refusal::AnotherPart));
    }

    /// A short article that quotes the words a check uses is still an
    /// article: it has far more to read than any check.
    #[test]
    fn a_short_article_quoting_a_check_is_still_an_article() {
        let article = format!(
            "<html><head><title>Bots</title></head><body><h1>Why sites ask you to \
             verify you are human</h1>{}{}</body></html>",
            paragraph(1),
            paragraph(2).repeat(5)
        );
        assert!(article.len() < 64 * 1024);
        assert!(!is_a_check_for_people(&article));
        assert_eq!(
            fetch_page(PAGE, &Serves(Box::leak(article.into_boxed_str()))).map(|_| ()),
            Ok(())
        );
    }

    /// A rendered page that is still a check is refused as one, not cut into
    /// a book or called a page with no article.
    #[test]
    fn a_rendered_check_for_people_is_refused_as_one() {
        let check = "<html><head><title>Just a moment...</title></head><body>\
                     <p>Checking your browser</p><script>var cf_chl_opt={};</script></body></html>";
        assert_eq!(
            clip(check, PAGE, &Serves(""), &Options::default()).map(|_| ()),
            Err(Refusal::Blocked)
        );
    }

    /// A text file is read as paragraphs parted by blank lines, its wrapped
    /// lines joined, and its short first line as the title. A web page that
    /// merely has no paragraphs near its top is left as it is.
    #[test]
    fn a_plain_text_file_is_read_as_paragraphs_under_its_title() {
        let text = "Tides of the Harbour\n\nBy Jane Doe\n \nThe tide comes in twice a day,\npulled by the moon.\n\nThe boats sit\non the mud.\n";
        assert!(is_plain_text(text));
        let page = plain_text_page(text);
        assert_eq!(
            page,
            "<!DOCTYPE html><html><head><title>Tides of the Harbour</title></head><body><article>\
             <h1>Tides of the Harbour</h1><p>By Jane Doe</p>\
             <p>The tide comes in twice a day, pulled by the moon.</p>\
             <p>The boats sit on the mud.</p></article></body></html>"
        );
        assert!(!is_plain_text(
            "<html><body><section>Tides</section></body></html>"
        ));
        assert!(
            plain_text_page("Salt & sand < tide").contains("<h1>Salt &amp; sand &lt; tide</h1>")
        );
    }

    /// A site's own page around a picture puzzle, which names only the site
    /// and explains the puzzle in a paragraph, is a check like any other.
    #[test]
    fn a_page_holding_only_a_picture_puzzle_is_a_check_for_people() {
        let check = "<html><head><title>example.org</title></head><body>\
                     <h1>One more step</h1><p>Please complete the security check to reach \
                     example.org.</p><form><div class=\"g-recaptcha\" data-sitekey=\"x\"></div>\
                     </form><p>Completing it shows that a person is asking, and opens the \
                     site for a while.</p></body></html>";
        assert!(is_a_check_for_people(check));
        assert_eq!(
            clip(check, PAGE, &Serves(""), &Options::default()).map(|_| ()),
            Err(Refusal::Blocked)
        );
        // An article with a comment form under it is still the article.
        let mut article = String::from("<html><body><h1>Tides</h1>");
        for n in 1..=8 {
            article.push_str(&paragraph(n));
        }
        article.push_str("<form><div class=\"g-recaptcha\"></div></form></body></html>");
        assert!(!is_a_check_for_people(&article));
    }

    /// A check that has the browser work out a sum, served from the site's
    /// own address, is a check like any other.
    #[test]
    fn a_page_that_sets_the_browser_a_sum_is_a_check_for_people() {
        let check = "<html><head><title>A quick browser check</title><script type=\"module\" \
                     src=\"/.within.website/x/static/js/main.mjs\"></script></head><body>\
                     <h1>A quick browser check</h1><p>Your browser is given a sum to work out, \
                     which takes a few seconds, and then the page opens.</p></body></html>";
        assert!(is_a_check_for_people(check));
    }

    /// A check drawn by the site's own script, as the page reader shows it.
    #[test]
    fn a_page_asking_whether_the_reader_is_a_robot_is_a_check_for_people() {
        let check = "<html><head><title>Bloomberg - Are you a robot?</title></head><body>\
                     <h2>We've detected unusual activity from your computer network</h2>\
                     <p>To continue, please click the box below to let us know you're not a \
                     robot.</p><h3>Why did this happen?</h3><p>Please make sure your browser \
                     supports JavaScript and cookies.</p><p>Block reference ID: b5556ef9</p>\
                     </body></html>";
        assert_eq!(
            clip(check, PAGE, &Serves(""), &Options::default()).map(|_| ()),
            Err(Refusal::Blocked)
        );
    }

    /// The same check as a browser shows it, inside the site's layout and
    /// with more to read than a check alone, is refused on what was found.
    #[test]
    fn a_robot_check_shown_inside_a_site_layout_is_a_check_for_people() {
        let mut check = String::from(
            "<html><head><title>Bloomberg - Are you a robot?</title></head><body>\
             <nav><a href=\"/markets\">Markets</a><a href=\"/tech\">Technology</a></nav>\
             <main><h2>We've detected unusual activity from your computer network</h2>\
             <p>To continue, please click the box below to let us know you're not a \
             robot.</p><h3>Why did this happen?</h3><p>Please make sure your browser \
             supports JavaScript and cookies and that you are not blocking them from \
             loading. For more information you can review our Terms of Service and \
             Cookie Policy.</p><h3>Need Help?</h3><p>For inquiries related to this \
             message please contact our support team and provide the reference ID \
             below.</p><p>Block reference ID: b5556ef9-f4ab-11f1-adae-8a6281185736</p>\
             <p>Get the most important global markets news at your fingertips with a \
             subscription.</p></main>",
        );
        while check.len() < 70 * 1024 {
            check.push_str("<script>var layout = 'drawn by the site';</script>");
        }
        check.push_str("</body></html>");
        assert_eq!(
            clip(&check, PAGE, &Serves(""), &Options::default()).map(|_| ()),
            Err(Refusal::Blocked)
        );
    }

    /// A long article that happens to mention a captcha is not taken for one.
    #[test]
    fn an_article_about_captchas_is_not_a_check_for_people() {
        let mut long = String::from("<html><body><h1>On captchas</h1><p>verify you are human</p>");
        while long.len() < 70 * 1024 {
            long.push_str(&paragraph(1));
        }
        long.push_str("</body></html>");
        assert!(!is_a_check_for_people(&long));
    }

    const PAGE: &str = "https://example.org/essays/tides";

    /// A paragraph of the story, numbered so each can be looked for.
    fn paragraph(number: usize) -> String {
        format!(
            "<p>Paragraph {number}. The tide comes in twice a day, pulled by the moon and, to \
             a lesser degree, by the sun, and the harbour fills and empties with it.</p>"
        )
    }

    fn written(article_html: &str) -> Result<String, Refusal> {
        let article = extract::Article {
            content: format!("<div id=\"readability-page-1\">{article_html}</div>"),
            ..extract::Article::default()
        };
        let body = rebuilt_body(&article, PAGE, "Tides", false)?;
        let mut out = String::new();
        body::render_body(&body, &[], &mut out);
        Ok(out)
    }

    #[test]
    fn an_article_set_in_boxes_named_for_a_paywall_is_kept_whole() {
        // Three boxes, none of them most of the article by itself, so each
        // is taken for furniture and together they are the story.
        let boxed = |numbers: [usize; 2]| {
            format!(
                "<div class=\"paywall-content\">{}{}</div>",
                paragraph(numbers[0]),
                paragraph(numbers[1])
            )
        };
        let html = format!(
            "{}{}{}<form><p>Your email address</p><button>Sign up</button></form>{}",
            paragraph(1),
            boxed([2, 3]),
            boxed([4, 5]),
            boxed([6, 7]),
        );
        let out = written(&html).expect("a book");
        for number in 1..=7 {
            assert!(out.contains(&format!("Paragraph {number}.")), "{out}");
        }
        assert!(!out.contains("Sign up") && !out.contains("email address"));
    }

    #[test]
    fn furniture_that_is_the_smaller_part_of_an_article_is_still_left_out() {
        let html = format!(
            "{}{}<div class=\"related\">{}</div>{}",
            paragraph(1),
            paragraph(2),
            paragraph(3),
            paragraph(4),
        );
        let out = written(&html).expect("a book");
        assert!(out.contains("Paragraph 1.") && out.contains("Paragraph 4."));
        assert!(!out.contains("Paragraph 3."), "{out}");
    }

    #[test]
    fn text_lost_partly_to_names_and_partly_to_side_notes_is_weighed_together() {
        // A third in a box named for furniture, a third in a side note and a
        // third in the open: neither rule alone took more than was left.
        let html = format!(
            "{}{}<div class=\"promo\">{}{}</div><aside>{}{}</aside>",
            paragraph(1),
            paragraph(2),
            paragraph(3),
            paragraph(4),
            paragraph(5),
            paragraph(6),
        );
        let out = written(&html).expect("a book");
        for number in 1..=4 {
            assert!(out.contains(&format!("Paragraph {number}.")), "{out}");
        }
        assert!(!out.contains("Paragraph 5."), "{out}");
    }

    #[test]
    fn a_page_whose_text_is_mostly_in_its_forms_and_side_notes_is_refused_in_a_sentence() {
        let html = format!(
            "<p>Welcome back.</p><aside>{}{}</aside><form>{}</form>",
            paragraph(1),
            paragraph(2),
            paragraph(3),
        );
        let refusal = written(&html).expect_err("one line is not this page's article");
        assert_eq!(refusal, Refusal::MostlyLeftOut);
        assert_eq!(
            refusal.to_string(),
            "Most of this page's text is in menus, side notes or forms, so Cobalt can’t extract a complete article."
        );
    }

    #[test]
    fn a_preview_picture_opens_a_book_when_it_is_wide_or_a_small_landscape_and_not_when_it_is_a_badge(
    ) {
        let room = opening_room((1072, 1448)).1;
        assert!(opens_a_book(1072, 561, room));
        assert!(opens_a_book(440, 230, room), "a photograph cut for a card");
        assert!(!opens_a_book(400, 400, room), "a portrait");
        assert!(!opens_a_book(400, 300, room));
        assert!(!opens_a_book(200, 100, room), "a badge");
        assert!(
            opens_a_book(300, room, room),
            "a tall picture narrowed by the opening's ceiling"
        );
    }

    #[test]
    fn an_article_with_a_side_note_and_a_form_in_it_is_not_refused() {
        let html = format!(
            "{}<aside>{}</aside>{}<form><button>Sign up</button></form>{}",
            paragraph(1),
            paragraph(2),
            paragraph(3),
            paragraph(4),
        );
        let out = written(&html).expect("a book");
        assert!(out.contains("Paragraph 4.") && !out.contains("Paragraph 2."));
    }

    #[test]
    fn what_a_page_hides_is_not_counted_as_text_the_article_lost() {
        let html = format!(
            "<p>Shown.</p><div hidden>{}{}</div><div aria-hidden=\"true\">{}</div>",
            paragraph(1),
            paragraph(2),
            paragraph(3),
        );
        assert_eq!(written(&html).as_deref(), Ok("<p>Shown.</p>\n"));
    }

    /// A book publisher's excerpt page as it is served before its script
    /// runs, trimmed: custom elements that draw everything, and one link.
    #[test]
    fn a_page_whose_only_words_are_a_skip_link_is_refused_as_no_article() {
        let shell = r##"<!DOCTYPE html><html lang="en"><head><title>Excerpt from Hit Makers | Penguin Random House Canada</title>
            <meta property="og:site_name" content="Penguin Random House Canada"></head><body>
            <a id="skip-link" href="#main-content">Skip to main content</a>
            <div class="dialog-off-canvas-main-canvas"><div id="main-page" class="layout-container">
            <header role="banner"><div id="block-mainnavigation"><main-nav></main-nav></div></header>
            <main role="main"><a id="main-content" tabindex="-1"></a><div class="layout-content">
            <div id="block-penguin-content"><div class="layout layout--onecol"><book-excerpt-page></book-excerpt-page></div></div>
            </div></main><footer role="contentinfo"><nl-signup></nl-signup><footer-nav></footer-nav></footer>
            </div></div></body></html>"##;
        assert_eq!(
            clip(shell, PAGE, &Serves(""), &Options::default()).map(|_| ()),
            Err(Refusal::NotAnArticle)
        );
    }

    /// A metered news page as a browser shows it before the reader is let
    /// in: the lead picture and its credit, under structured data that says
    /// the story is not free.
    fn metered_page(flag: &str, story: &str) -> String {
        format!(
            r#"<!DOCTYPE html><html><head><title>What Is Glitter? - The New York Times</title>
            <script type="application/ld+json">{{"@type":"NewsArticle","headline":"What Is Glitter?",{flag}}}</script></head>
            <body><article id="story"><header><figure><img src="https://example.org/glitter.jpg" width="600" height="480" alt="">
            <figcaption><span>Ah, the shimmer of aluminum metalized polyethylene terephthalate.</span><span>Chris Maggio</span></figcaption></figure>
            <h1>What Is Glitter?</h1></header><section name="articleBody" class="meteredContent">{story}</section></article></body></html>"#
        )
    }

    #[test]
    fn a_story_behind_a_paywall_is_refused_when_the_page_holds_too_little_of_it() {
        let not_free = r#""hasPart":{"@type":"WebPageElement","isAccessibleForFree":false,"cssSelector":".meteredContent"}"#;
        let teaser = paragraph(1);
        assert_eq!(
            clip(
                &metered_page(not_free, &teaser),
                PAGE,
                &Serves(""),
                &Options::default()
            )
            .map(|_| ()),
            Err(Refusal::Paywalled)
        );
        assert!(Refusal::Paywalled.to_string().contains("behind a paywall"));
        // The same page with no flag is a short article, not a paywall.
        assert_ne!(
            clip(
                &metered_page(r#""isAccessibleForFree":true"#, &teaser),
                PAGE,
                &Serves(""),
                &Options::default()
            )
            .map(|_| ()),
            Err(Refusal::Paywalled)
        );
    }

    #[test]
    fn a_whole_story_is_kept_even_when_its_page_says_it_is_not_free() {
        let story: String = (1..=40).map(paragraph).collect();
        let clipping = clip(
            &metered_page(r#""isAccessibleForFree":false"#, &story),
            PAGE,
            &Serves(""),
            &Options::default(),
        )
        .expect("a book");
        assert!(clipping.letters > PAYWALLED_LETTERS);
    }
}
