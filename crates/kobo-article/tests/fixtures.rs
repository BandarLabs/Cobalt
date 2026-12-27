//! Real and imitation web pages made into books, and checked for what a
//! reader should and should not find in them.
//!
//! The real pages say whether extraction works on pages nobody here wrote.
//! The imitation ones carry every kind of furniture at once, so that each
//! kind has a test that fails when it comes back. Furniture is checked to be
//! in the page before it is checked to be gone from the book, so a test can
//! never pass because the words were not there to begin with.
//!
//! Pictures are answered here rather than fetched, so the tests run offline.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use kobo_article::{clip, Answer, Clipping, Fetch, Kind, Options, Request};
use kobo_doc::zip::Archive;

/// Answers every picture request with a picture, except addresses saying
/// `missing`, and records what was asked for. A page, when one is set, is
/// answered as served from its own address, as after a redirect.
#[derive(Default)]
struct Pictures {
    asked: RefCell<Vec<String>>,
    page: Option<(String, String)>,
}

fn encoded(image: &image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).expect("encodes");
    out.into_inner()
}

fn photograph() -> Vec<u8> {
    let image = image::RgbImage::from_fn(320, 240, |x, y| {
        let noise = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761);
        image::Rgb([
            u8::try_from(noise & 0xff).unwrap_or(0),
            u8::try_from((noise >> 8) & 0xff).unwrap_or(0),
            u8::try_from((noise >> 16) & 0xff).unwrap_or(0),
        ])
    });
    encoded(&image.into(), image::ImageFormat::Jpeg)
}

fn diagram() -> Vec<u8> {
    let image = image::GrayImage::from_fn(300, 200, |x, y| {
        image::Luma([if (x / 20 + y / 20) % 2 == 0 { 0 } else { 255 }])
    });
    encoded(&image.into(), image::ImageFormat::Png)
}

impl Fetch for Pictures {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        if let (Kind::Page, Some((html, served_from))) = (request.kind, &self.page) {
            return Ok(Answer {
                body: html.clone().into_bytes(),
                address: served_from.clone(),
            });
        }
        self.picture(request).map(|body| Answer {
            body,
            address: request.address.to_owned(),
        })
    }
}

impl Pictures {
    fn picture(&self, request: &Request<'_>) -> Result<Vec<u8>, String> {
        assert_eq!(request.kind, Kind::Picture, "only pictures are fetched");
        self.asked.borrow_mut().push(request.address.to_owned());
        if request.address.contains("missing") {
            return Err("the site answered with an error".to_owned());
        }
        if request.address.contains("pixel") || request.address.contains("beacon") {
            return Ok(encoded(
                &image::RgbImage::new(1, 1).into(),
                image::ImageFormat::Gif,
            ));
        }
        if request.address.contains("diagram") {
            return Ok(diagram());
        }
        if request.address.contains("wide") {
            let image = image::DynamicImage::from(image::RgbImage::from_fn(900, 500, |x, y| {
                let shade =
                    u8::try_from((x.wrapping_mul(31) ^ y.wrapping_mul(17)) & 0xff).unwrap_or(0);
                image::Rgb([shade, shade / 2, 255 - shade])
            }));
            return Ok(encoded(&image, image::ImageFormat::Jpeg));
        }
        Ok(photograph())
    }
}

/// Answers pages from a table of addresses and every picture with a
/// photograph, and records what was asked for in order. An address not in
/// the table answers as a site does for a page it does not have.
struct Site {
    pages: Vec<(&'static str, String)>,
    asked: RefCell<Vec<String>>,
}

impl Site {
    fn serving(pages: Vec<(&'static str, String)>) -> Self {
        Self {
            pages,
            asked: RefCell::default(),
        }
    }
}

impl Fetch for Site {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        self.asked.borrow_mut().push(request.address.to_owned());
        let body = match request.kind {
            Kind::Picture => photograph(),
            Kind::Page => self
                .pages
                .iter()
                .find(|(address, _)| *address == request.address)
                .map(|(_, html)| html.clone().into_bytes())
                .ok_or("the site answered with an error")?,
        };
        Ok(Answer {
            body,
            address: request.address.to_owned(),
        })
    }
}

/// A book, opened up for checking.
struct Book {
    clipping: Clipping,
    /// The lines above the story: everything up to the rule under them.
    opening: String,
    /// The story and the closing line under it.
    body: String,
    package: String,
    members: BTreeMap<String, Vec<u8>>,
    asked: Vec<String>,
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn options() -> Options {
    Options {
        modified: Some("2026-11-08T12:00:00Z".to_owned()),
        ..Options::default()
    }
}

fn book_of(name: &str, page: &str) -> Book {
    book_with(name, page, &options())
}

fn book_with(name: &str, page: &str, options: &Options) -> Book {
    let pictures = Pictures::default();
    let clipping = clip(&fixture(name), page, &pictures, options)
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    // Member names come back lowercased, as the reader looks them up.
    let archive = Archive::open(&clipping.epub).expect("the book is a zip");
    let members: BTreeMap<String, Vec<u8>> = archive
        .names()
        .map(|member| {
            (
                member.to_owned(),
                archive.read(member).expect("every member reads"),
            )
        })
        .collect();
    let text = |member: &str| {
        String::from_utf8(members.get(member).cloned().unwrap_or_default()).expect("UTF-8")
    };
    // One file holds the book. The opening ends at its rule.
    let page = text("oebps/p1.xhtml");
    let (opening, body) = page
        .split_once("<hr/>")
        .unwrap_or_else(|| panic!("{name}: the opening has no rule under it"));
    assert!(
        !members.contains_key("oebps/p2.xhtml"),
        "{name}: the opening is a file of its own"
    );
    let book = Book {
        opening: opening.to_owned(),
        body: body.to_owned(),
        package: text("oebps/content.opf"),
        members,
        asked: pictures.asked.take(),
        clipping,
    };
    check_book(&book);
    book
}

/// What every book must be, whatever page it came from.
fn check_book(book: &Book) {
    for (member, bytes) in &book.members {
        let is_xml = Path::new(member).extension().is_some_and(|extension| {
            matches!(extension.to_str(), Some("xhtml" | "opf" | "ncx" | "xml"))
        });
        if is_xml {
            let text = std::str::from_utf8(bytes).expect("XML is UTF-8");
            assert_well_formed(member, text);
        }
    }
    // Every picture a page shows is in the book, and the book carries no
    // picture that nothing shows.
    let pages = format!("{}{}", book.opening, book.body);
    assert!(
        !book.opening.contains("Saved from") && book.body.contains("Saved from <a href=\""),
        "where the book was saved from is its closing line"
    );
    let shown: Vec<&str> = pages
        .split("<img src=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    for name in &shown {
        assert!(
            book.members.contains_key(&format!("oebps/{name}")),
            "{name} is shown but not in the book"
        );
    }
    let carried = book
        .members
        .keys()
        .filter(|member| member.starts_with("oebps/images/"))
        .count();
    assert_eq!(carried, shown.len(), "pictures carried and shown differ");
    assert_eq!(book.clipping.pictures, shown.len());
    for (member, bytes) in &book.members {
        if member.starts_with("oebps/images/") {
            let picture = image::load_from_memory(bytes).expect("every picture decodes");
            assert!(
                picture.width() <= 1072 && picture.height() <= 1448,
                "{member} fits the panel"
            );
            assert!(
                matches!(
                    image::guess_format(bytes),
                    Ok(image::ImageFormat::Jpeg | image::ImageFormat::Png)
                ),
                "{member} is a format the reader decodes"
            );
        }
    }
    // The book reads back in the reader's own parser.
    let document = kobo_doc::epub::parse(&book.clipping.epub).expect("the reader opens it");
    assert_eq!(
        document.title.as_deref(),
        Some(book.clipping.title.as_str())
    );
    assert!(book.package.contains("version=\"3.0\""));
    assert!(book.package.contains("dcterms:modified"));
}

/// A strict enough check that a document is well-formed XML: every element
/// closed in order, and no entity XML does not define.
fn assert_well_formed(member: &str, text: &str) {
    let mut open: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['<', '&']) {
        let (before, from) = rest.split_at(start);
        assert!(!before.contains('>'), "{member}: a stray > in text");
        if from.starts_with('&') {
            let end = from
                .find(';')
                .unwrap_or_else(|| panic!("{member}: an unended entity"));
            let entity = &from[1..end];
            assert!(
                matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos") || entity.starts_with('#'),
                "{member}: &{entity}; is not an XML entity"
            );
            rest = &from[end + 1..];
            continue;
        }
        let end = from
            .find('>')
            .unwrap_or_else(|| panic!("{member}: an unended tag"));
        let tag = &from[1..end];
        rest = &from[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let expected = open.pop().unwrap_or_default();
            assert_eq!(
                name.trim(),
                expected,
                "{member}: </{name}> closes <{expected}>"
            );
        } else if !tag.ends_with('/') {
            let name = tag.split_whitespace().next().unwrap_or_default();
            open.push(name.to_owned());
        }
    }
    assert!(open.is_empty(), "{member}: {open:?} never closed");
}

/// Asserts the words are in the page and not in the book.
fn assert_gone(page: &str, book: &Book, furniture: &[&str]) {
    let source = fixture(page);
    let all = format!("{}{}", book.opening, book.body);
    for words in furniture {
        assert!(source.contains(words), "{page} never said {words:?}");
        assert!(!all.contains(words), "{words:?} came through into the book");
    }
}

/// A page without the names its headings were given for the contents list.
fn unnamed(body: &str) -> String {
    let mut parts = body.split(" id=\"section-");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        plain.push_str(part.split_once('"').map_or("", |(_, rest)| rest));
    }
    plain
}

fn assert_kept(book: &Book, wanted: &[&str]) {
    let body = unnamed(&book.body);
    for words in wanted {
        assert!(body.contains(words), "{words:?} is missing from the book");
    }
}

/// The story alone: what stands between the opening's rule and the rule
/// over the closing line.
fn story_of(book: &Book) -> &str {
    book.body
        .split("<hr/>\n<p class=\"source\">")
        .next()
        .unwrap_or_default()
}

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

const NEWS: &str = "https://news.example.org/local/2026/03/harbour-wall";

#[test]
fn a_news_page_keeps_its_story_and_loses_every_piece_of_furniture() {
    let book = book_of("synthetic-news.html", NEWS);
    assert_gone(
        "synthetic-news.html",
        &book,
        &[
            "We use cookies",
            "Accept all",
            "Advertisement",
            "Subscribe from 1 pound a week",
            "Search the Gazette",
            "Share on X",
            "Share this story",
            "Copy link",
            "Read more:",
            "morning briefing",
            "Sign up",
            "Related stories",
            "Lifeboat crew honoured",
            "Comments (3)",
            "harbourwatcher",
            "Post comment",
            "Most read",
            "New ferry timetable",
            "Holiday cottages",
            "Privacy policy",
            "All rights reserved",
            ">Local<",
            ">Weather<",
        ],
    );
    assert_kept(
        &book,
        &[
            "The east wall of the harbour will be rebuilt",
            "<h2>What the work involves</h2>",
            "<li>Phase one: temporary sheet piling",
            "<blockquote><p>The fleet cannot move",
            "<caption>Funding for the east wall rebuild</caption>",
            "<th>Source</th>",
            "<td>8.0 million pounds</td>",
            "residents can comment on the design",
        ],
    );
}

#[test]
fn a_news_page_names_its_site_author_and_date_in_its_opening() {
    let book = book_of("synthetic-news.html", NEWS);
    assert!(book
        .opening
        .contains("<p class=\"site\"><small>The Harbour Gazette</small></p>"));
    assert!(book
        .opening
        .contains("<h1>Harbour wall to be rebuilt after winter storms</h1>"));
    assert!(book
        .opening
        .contains("<p class=\"byline\"><small>Mara Lindqvist \u{b7} 14 March 2026</small></p>"));
    assert!(book.body.contains(&format!("href=\"{NEWS}\"")));
    assert!(book.package.contains("<dc:language>en-GB</dc:language>"));
    assert!(book.package.contains("<dc:date>2026-03-14</dc:date>"));
    assert!(book
        .package
        .contains("<dc:creator>Mara Lindqvist</dc:creator>"));
    assert_eq!(
        book.clipping.file_name,
        "Harbour wall to be rebuilt after winter storms.epub"
    );
    // The headline is in the opening and nowhere in the story under it.
    assert!(!book
        .body
        .contains("Harbour wall to be rebuilt after winter storms"));
}

#[test]
fn a_news_page_figures_keep_their_captions_and_take_the_best_copy_of_each_picture() {
    let book = book_of("synthetic-news.html", NEWS);
    assert_eq!(count(&book.body, "<figure>"), 2, "{}", book.body);
    assert_kept(
        &book,
        &[
            "<figcaption>Waves broke over the east wall during the February storms. Photograph: Ines Varga</figcaption>",
            "<figcaption>The three phases of the rebuild, from the council's planning papers.</figcaption>",
            "alt=\"Waves breaking over the east harbour wall\"",
        ],
    );
    // The WebP at panel width, not the AVIF the reader cannot decode and not
    // the small fallback; the lazy diagram's real address, not its
    // placeholder; no tracking pixel and no author photo.
    assert_eq!(
        book.asked,
        [
            "https://cdn.example.org/img/harbour-wall-1600.webp",
            "https://news.example.org/images/2026/harbour-plan-diagram.png",
        ]
    );
    // A diagram stays sharp; a photograph is a JPEG.
    assert!(book.members.contains_key("oebps/images/1.jpg"));
    assert!(book.members.contains_key("oebps/images/2.png"));
    assert!(book.clipping.notes.is_empty(), "{:?}", book.clipping.notes);
}

#[test]
fn a_picture_that_cannot_be_fetched_leaves_neither_a_broken_reference_nor_its_caption() {
    let html = fixture("synthetic-news.html").replace("harbour-plan-diagram", "missing-plan");
    let pictures = Pictures::default();
    let clipping = clip(&html, NEWS, &pictures, &options()).expect("a book");
    let archive = Archive::open(&clipping.epub).expect("a zip");
    let body = String::from_utf8(archive.read("oebps/p1.xhtml").expect("a body")).expect("UTF-8");
    assert!(!body.contains("The three phases of the rebuild"), "{body}");
    assert!(body.contains("Waves broke over the east wall"));
    assert_eq!(clipping.pictures, 1);
    assert_eq!(
        clipping.notes,
        ["Left out 1 picture that could not be fetched or used."]
    );
}

#[test]
fn without_pictures_the_figures_go_and_the_text_stays() {
    let book = book_with(
        "synthetic-news.html",
        NEWS,
        &Options {
            pictures: false,
            ..options()
        },
    );
    assert!(book.asked.is_empty());
    assert!(!book.body.contains("<figure>"));
    assert!(!book.body.contains("<figcaption>"));
    assert_kept(&book, &["The east wall of the harbour will be rebuilt"]);
}

#[test]
fn a_book_over_its_size_limit_leaves_pictures_out_and_says_so() {
    let book = book_with(
        "synthetic-news.html",
        NEWS,
        &Options {
            max_book_bytes: 30 * 1024,
            ..options()
        },
    );
    assert!(book.clipping.epub.len() <= 30 * 1024);
    assert!(book.clipping.pictures < 2);
    assert!(
        book.clipping
            .notes
            .iter()
            .any(|note| note.starts_with("Left out")
                && note.ends_with("to keep the book under 30 KB.")),
        "{:?}",
        book.clipping.notes
    );
    assert_kept(&book, &["The east wall of the harbour will be rebuilt"]);
}

/// A page with no picture of its own that offers `preview` to link
/// previews, and the picture addresses a clip of it asked for.
fn asked_for_preview(preview: &str) -> (Vec<String>, String) {
    let paragraph = "<p>The east wall of the harbour will be rebuilt over two winters, the \
                     council said, after a survey found the footings washed out along a third \
                     of its length.</p>";
    let html = format!(
        "<html><head><title>The harbour wall</title>\
         <meta property=\"og:image\" content=\"{preview}\"></head><body><article>\
         <h1>The harbour wall</h1>{}</article></body></html>",
        paragraph.repeat(6)
    );
    let pictures = Pictures::default();
    let clipping = clip(
        &html,
        "https://news.example.org/harbour-wall",
        &pictures,
        &options(),
    )
    .expect("a book");
    let archive = Archive::open(&clipping.epub).expect("the book is a zip");
    let page = archive.read("oebps/p1.xhtml").expect("the page");
    (
        pictures.asked.take(),
        String::from_utf8(page).expect("text"),
    )
}

#[test]
fn a_wide_preview_picture_opens_a_story_that_kept_none_of_its_own() {
    let (asked, page) = asked_for_preview("https://news.example.org/img/wall-wide.jpg");
    assert_eq!(asked, ["https://news.example.org/img/wall-wide.jpg"]);
    assert!(page.contains("<hr/>\n<figure><img src=\"images/"), "{page}");
}

#[test]
fn a_card_drawn_for_link_previews_does_not_open_a_story() {
    for card in [
        "https://docs.example.org/_images/social_previews/summary_wide_5322.png",
        "https://example.org/static/wide-card.png",
        "https://example.org/open_graph_wide.png",
    ] {
        let (asked, page) = asked_for_preview(card);
        assert!(asked.is_empty(), "{card} was fetched");
        assert!(!page.contains("<img"), "{page}");
    }
}

#[test]
fn a_preview_picture_as_small_as_a_portrait_does_not_open_a_story() {
    let (asked, page) = asked_for_preview("https://news.example.org/img/11969842.jpg");
    assert_eq!(asked.len(), 1, "it has to be fetched to be measured");
    assert!(!page.contains("<img"), "{page}");
}

#[test]
fn the_lead_picture_counts_against_the_same_picture_budget_as_the_body() {
    // Both body pictures fail, so the page's preview picture is tried next,
    // but only while the clip's count and time allow it.
    let html = fixture("synthetic-magazine.html")
        .replace("lighthouse/tower-", "lighthouse/missing-tower-")
        .replace("lighthouse/logbook-", "lighthouse/missing-logbook-");
    let page = "https://www.longform.example.com/features/last-lighthouse-keepers";
    let asked = |options: &Options| {
        let pictures = Pictures::default();
        clip(&html, page, &pictures, options).expect("a book");
        pictures.asked.take()
    };
    let lead = "https://static.longform.example.com/2026/lighthouse/hero-1600.jpg";
    assert_eq!(asked(&options()).last().map(String::as_str), Some(lead));
    assert_eq!(asked(&options()).len(), 3);
    let two = Options {
        max_pictures: 2,
        ..options()
    };
    assert_eq!(asked(&two).len(), 2, "the lead would be a third picture");
    let no_time = Options {
        pictures_deadline: std::time::Duration::ZERO,
        ..options()
    };
    assert!(asked(&no_time).is_empty());
}

#[test]
fn a_fetched_page_that_redirected_resolves_its_pictures_against_where_it_landed() {
    let pictures = Pictures {
        page: Some((
            fixture("synthetic-blog.html").replace(
                "/images/logger-wiring-diagram.png",
                "logger-wiring-diagram.png",
            ),
            "https://slipway.example.net/posts/tide-logger/".to_owned(),
        )),
        ..Pictures::default()
    };
    let clipping =
        kobo_article::clip_address("https://slipway.example.net/go", &pictures, &options())
            .expect("a book");
    assert_eq!(clipping.pictures, 1);
    // The diagram is named relative to the page, so it is found beside the
    // page the link landed on, not beside the link.
    assert_eq!(
        pictures.asked.take(),
        ["https://slipway.example.net/posts/tide-logger/logger-wiring-diagram.png"]
    );
    let archive = Archive::open(&clipping.epub).expect("a zip");
    let title = String::from_utf8(archive.read("oebps/p1.xhtml").expect("a page")).expect("UTF-8");
    assert!(
        title.contains("Saved from <a href=\"https://slipway.example.net/posts/tide-logger/\">")
    );
}

const ABSTRACT_PAGE: &str = "https://arxiv.org/abs/2606.01234";
const PAPER_PAGE: &str = "https://arxiv.org/html/2606.01234";

/// An abstract page as an archive of papers serves one: the title, a
/// paragraph of abstract and the submission's particulars.
fn abstract_page() -> String {
    "<html><head><title>[2606.01234] Tide tables from a single pressure sensor</title></head>\
     <body><main><h1>Tide tables from a single pressure sensor</h1>\
     <blockquote><p>Abstract: We show that a year of readings from one sealed pressure sensor \
     on a harbour wall is enough to predict high water to within four minutes, and we give the \
     harmonic constants the prediction rests on together with the method used to find them \
     from readings that are missing every third night.</p></blockquote>\
     <p>Comments: 9 pages, 2 figures. Subjects: Geophysics.</p></main></body></html>"
        .to_owned()
}

/// The same paper in full, as the archive renders it for the web.
fn paper_page() -> String {
    let mut sections = String::new();
    for (number, heading) in ["Introduction", "Method", "Results", "Discussion"]
        .iter()
        .enumerate()
    {
        sections.push_str(&format!("<section><h2>{} {heading}</h2>", number + 1));
        for paragraph in 1..=4 {
            sections.push_str(&format!(
                "<p>{heading}, paragraph {paragraph}. The sensor was read every ten minutes \
                 for a year, and the readings were fitted to the eight largest tidal \
                 constituents by least squares, leaving out the nights on which the logger \
                 slept through its alarm.</p>"
            ));
        }
        sections.push_str("</section>");
    }
    format!(
        "<html><head><title>Tide tables from a single pressure sensor</title></head><body>\
         <article><h1>Tide tables from a single pressure sensor</h1>\
         <figure><img src=\"2606.01234v1/x1.png\" width=\"900\" height=\"500\" alt=\"Fit\">\
         <figcaption>Figure 1: Predicted and measured high water.</figcaption></figure>\
         {sections}</article></body></html>"
    )
}

#[test]
fn an_abstract_page_is_made_into_a_book_of_the_paper_where_the_paper_is_served_in_full() {
    let site = Site::serving(vec![
        (ABSTRACT_PAGE, abstract_page()),
        (PAPER_PAGE, paper_page()),
    ]);
    let clipping = kobo_article::clip_address(ABSTRACT_PAGE, &site, &options()).expect("the paper");
    // The paper is asked for first and the abstract page never: a figure is
    // found beside the paper, not beside the abstract.
    assert_eq!(
        site.asked.take(),
        [PAPER_PAGE, "https://arxiv.org/html/2606.01234v1/x1.png"]
    );
    let archive = Archive::open(&clipping.epub).expect("a zip");
    let body = String::from_utf8(archive.read("oebps/p1.xhtml").expect("a body")).expect("UTF-8");
    assert!(unnamed(&body).contains("<h2>4 Discussion</h2>"), "{body}");
    let book = kobo_doc::epub::parse(&clipping.epub).expect("a book");
    let lines: Vec<&str> = book
        .contents
        .iter()
        .map(|line| line.title.as_str())
        .collect();
    assert_eq!(lines[0], "Tide tables from a single pressure sensor");
    assert_eq!(
        lines[4], "4 Discussion",
        "its sections are in its contents: {lines:?}"
    );
    assert!(body.contains("Discussion, paragraph 4."));
    assert!(body.contains("<figcaption>Figure 1: Predicted and measured high water."));
    assert_eq!(clipping.title, "Tide tables from a single pressure sensor");
    assert!(clipping.notes.is_empty(), "{:?}", clipping.notes);
}

#[test]
fn an_abstract_page_whose_paper_is_not_served_in_full_is_clipped_as_it_is_with_a_note() {
    let site = Site::serving(vec![(ABSTRACT_PAGE, abstract_page())]);
    let clipping =
        kobo_article::clip_address(ABSTRACT_PAGE, &site, &options()).expect("the abstract");
    assert_eq!(site.asked.take(), [PAPER_PAGE, ABSTRACT_PAGE]);
    let archive = Archive::open(&clipping.epub).expect("a zip");
    let body = String::from_utf8(archive.read("oebps/p1.xhtml").expect("a body")).expect("UTF-8");
    assert!(body.contains("predict high water to within four minutes"));
    assert_eq!(
        clipping.notes,
        ["The paper's full text could not be made into a book, so this is its abstract page."]
    );
    // A rendering that answers but holds no paper is no better than none.
    let empty = Site::serving(vec![
        (ABSTRACT_PAGE, abstract_page()),
        (PAPER_PAGE, "<html><body></body></html>".to_owned()),
    ]);
    let clipping =
        kobo_article::clip_address(ABSTRACT_PAGE, &empty, &options()).expect("the abstract");
    assert_eq!(clipping.notes, [kobo_article::ABSTRACT_ONLY]);
}

#[test]
fn an_abstract_page_sent_from_a_browser_becomes_the_paper_too_and_is_its_own_fallback() {
    let site = Site::serving(vec![(PAPER_PAGE, paper_page())]);
    let clipping = kobo_article::clip_rendered(&abstract_page(), ABSTRACT_PAGE, &site, &options())
        .expect("the paper");
    assert!(clipping.notes.is_empty());
    assert!(
        clipping.epub.len() > 8 * 1024,
        "the paper, not the abstract"
    );
    // With no paper to be had, the page the browser sent is the book, and
    // the abstract is not fetched again.
    let nothing = Site::serving(Vec::new());
    let clipping =
        kobo_article::clip_rendered(&abstract_page(), ABSTRACT_PAGE, &nothing, &options())
            .expect("the abstract");
    assert_eq!(nothing.asked.take(), [PAPER_PAGE]);
    assert_eq!(clipping.notes, [kobo_article::ABSTRACT_ONLY]);
}

#[test]
fn a_page_that_is_not_an_abstract_page_is_fetched_once_and_carries_no_note() {
    let page = "https://slipway.example.net/posts/tide-logger/";
    let site = Site::serving(vec![(page, fixture("synthetic-blog.html"))]);
    let clipping = kobo_article::clip_address(page, &site, &options()).expect("a book");
    assert_eq!(site.asked.take()[0], page);
    assert!(clipping.notes.is_empty());
    assert_eq!(
        kobo_article::clip_address("https://slipway.example.net/gone", &site, &options())
            .map_err(|refusal| refusal.to_string()),
        Err("The page could not be fetched: the site answered with an error.".to_owned())
    );
}

#[test]
fn a_page_whose_text_alone_is_too_large_is_refused_with_its_size() {
    let refusal = clip(
        &fixture("synthetic-news.html"),
        NEWS,
        &Pictures::default(),
        &Options {
            max_book_bytes: 4 * 1024,
            ..options()
        },
    )
    .expect_err("a 4 KB book cannot hold the article");
    assert!(
        refusal
            .to_string()
            .starts_with("The article's text alone is"),
        "{refusal}"
    );
}

#[test]
fn a_blog_post_keeps_its_code_table_and_headings_without_sidebar_or_comments() {
    let page = "https://slipway.example.net/posts/tide-logger/";
    let book = book_of("synthetic-blog.html", page);
    assert_gone(
        "synthetic-blog.html",
        &book,
        &[
            "Skip to content",
            ">Projects<",
            "Share this post",
            "Post it",
            "Tagged:",
            "Previous: Fixing the boat trailer lights",
            "12 comments",
            "Lovely build",
            "Leave a comment",
            "I mend boats",
            "September 2025</a>",
            "Get new posts by email",
            "Powered by a static site generator",
            "6 min read",
        ],
    );
    assert_kept(
        &book,
        &[
            "<h2>How it works</h2>",
            "<h3>Parts</h3>",
            "<h2>The code</h2>",
            "<pre>// Ten readings, keep the middle one.\nfn median(mut readings: [u32; 10]) -&gt; u32 {\n    readings.sort_unstable();",
            "<code>(water - air) / 98</code>",
            "<th>Difference</th>",
            "<td>+11 cm</td>",
            "<blockquote><p>The table is right about everything",
            "<li>A sealed pressure sensor rated to two bar.</li>",
            "<figcaption>Figure 1. The sensor, the logger and the battery, wired on a scrap of stripboard.</figcaption>",
        ],
    );
    // The permalink markers beside each heading are not words of it.
    assert!(!book.body.contains(">#<") && !book.body.contains("#How it works"));
    assert!(book
        .opening
        .contains("<p class=\"byline\"><small>Sam Okafor \u{b7} 21 September 2025</small></p>"));
    // The inline drawing cannot be shown; the diagram beside it is.
    assert_eq!(
        book.asked,
        ["https://slipway.example.net/images/logger-wiring-diagram.png"]
    );
}

#[test]
fn a_magazine_feature_loses_its_paywall_prompt_pull_quote_and_recommendations() {
    let page = "https://www.longform.example.com/features/last-lighthouse-keepers";
    let book = book_of("synthetic-magazine.html", page);
    assert_gone(
        "synthetic-magazine.html",
        &book,
        &[
            "free articles left",
            "uses cookies",
            "Listen to this article",
            "The machine keeps the light. I keep the lighthouse.",
            "Enjoying this story?",
            "Recommended for you",
            "The islands that time forgot",
            "Related:",
            "Tweet",
            "writes about the coast",
            "Up next",
            "The ferryman",
            "Sea kayaking holidays",
            "June 2, 2026",
            ">Features<",
            ">Shop<",
        ],
    );
    assert_kept(
        &book,
        &[
            "Every Tuesday morning, whatever the weather, Elspeth Gray",
            "<h2>A log that was never closed</h2>",
            "<em>Light handed over</em>",
            "<li>Sign the log.</li>",
            "<figcaption>The tower at Skerry Point, last staffed in 1989.</figcaption>",
            "<figcaption>The watch room logbook, open at the week the light was automated.</figcaption>",
            "went back down the hundred and fourteen steps",
        ],
    );
    assert!(book
        .opening
        .contains("<p class=\"byline\"><small>Ruth Adeyemi \u{b7} 2 June 2026</small></p>"));
    // The smallest copy at least as wide as the panel, from all the sizes
    // the picture element and its fallback offer, and the logbook from
    // behind its lazy placeholder. The hidden beacon is never asked for.
    assert_eq!(
        book.asked,
        [
            "https://static.longform.example.com/2026/lighthouse/tower-1280.jpg",
            "https://static.longform.example.com/2026/lighthouse/logbook-1400.jpg",
        ]
    );
}

#[test]
fn a_metered_article_keeps_the_paragraphs_its_template_marks_paywall_and_loses_the_barrier() {
    let page = "https://www.quayreview.example.com/reportage/town-clock";
    let book = book_of("synthetic-metered.html", page);
    assert_gone(
        "synthetic-metered.html",
        &book,
        &[
            "free articles this month",
            "Subscribe for 4 pounds a month",
            "Keep reading with a subscription.",
            "Subscribe to The Quay Review",
            "every Friday",
            "sent before breakfast",
            "Sign me up",
            "listen to this story",
            ">Post<",
            "More reportage",
            "The last public weighbridge",
            "Printed quarterly",
        ],
    );
    assert_kept(
        &book,
        &[
            "The clock in the tower above the corn exchange",
            "She has wound it by hand every Monday and Thursday",
            "she has outlasted four council clerks",
            // Lines of dialogue far too short to be told from a label by
            // their length.
            "<p>&quot;And if you are ill?&quot;</p>",
            "<p>&quot;Then I am ill on a Tuesday.&quot;</p>",
            "<h2>Eleven days</h2>",
            "<li>1991: six days, thickened oil in the going train.</li>",
            "<figcaption>The movement, made in 1871, and the crank that turns it.</figcaption>",
            "<blockquote><p>A clock that is right is not noticed.",
            "The ledger records them in red.",
            "so that the buses are caught.",
        ],
    );
    // The opening paragraph, which the template leaves unmarked, the ten it
    // marks, and the one inside the quotation.
    assert_eq!(count(&book.body, "<p>"), 12, "{}", book.body);
    assert_eq!(
        book.asked,
        ["https://img.quayreview.example.com/2026/clock/movement-1200.jpg"]
    );
}

#[test]
fn a_wikipedia_article_keeps_its_sections_and_figures_without_the_wiki_around_it() {
    let page = "https://en.wikipedia.org/wiki/Common_kingfisher";
    let book = book_of("wikipedia-common-kingfisher.html", page);
    assert_gone(
        "wikipedia-common-kingfisher.html",
        &book,
        &[
            "Jump to content",
            "Main menu",
            "Create account",
            "Toggle the table of contents",
            "Donate",
            "What links here",
            "Cite this page",
        ],
    );
    assert_kept(
        &book,
        &[
            "<h2>Taxonomy</h2>",
            "<h2>Description</h2>",
            "<h3>Geographical variation</h3>",
            "<h2>Behaviour</h2>",
            "<h3>Breeding</h3>",
            "The common kingfisher was first described by",
            "<figcaption>Common kingfisher in flight over",
        ],
    );
    assert!(!book.body.contains(">edit<"), "edit links came through");
    assert!(book.clipping.pictures >= 5, "{}", book.clipping.pictures);
    // The tiny edit pencil next to the classification is an icon.
    assert!(book
        .asked
        .iter()
        .all(|address| !address.contains("OOjs_UI_icon")));
    assert!(book.opening.contains("<h1>Common kingfisher</h1>"));
}

#[test]
fn a_nasa_story_keeps_the_photograph_set_above_its_headline() {
    let page =
        "https://science.nasa.gov/missions/hubble/hubble-learns-galactic-history-from-stars/";
    let book = book_of("nasa-hubble-m30.html", page);
    assert_gone(
        "nasa-hubble-m30.html",
        &book,
        &[
            "Discover More Topics",
            "Keep Exploring",
            "Facebook",
            "Instagram",
        ],
    );
    assert_kept(
        &book,
        &[
            "This NASA/ESA Hubble Space Telescope image provides a lesson in galactic history.",
            "M30 is a <a href=\"https://science.nasa.gov/mission/hubble/science/universe-uncovered/hubble-star-clusters/\">globular cluster</a>",
            "Text credit: ESA/Hubble",
        ],
    );
    assert!(book
        .opening
        .contains("<p class=\"site\"><small>NASA Science</small></p>"));
    assert!(book.opening.contains(
        "<p class=\"byline\"><small>NASA Hubble Mission Team \u{b7} 5 November 2026</small></p>"
    ));
    // The photograph sits in the page's header, outside the block of text
    // extraction keeps; it is put back above the story, once.
    let story = story_of(&book);
    assert!(
        story
            .trim_start()
            .starts_with("<figure><img src=\"images/1.jpg\""),
        "{story}"
    );
    assert_eq!(count(&book.body, "<img"), 1);
    assert!(!book.opening.contains("<img"));
    assert!(book.package.contains("properties=\"cover-image\""));
}

#[test]
fn a_government_release_keeps_its_figures_and_loses_the_sign_up_and_feedback_boxes() {
    let page = "https://www.nist.gov/news-events/news/2026/10/new-chip-based-tape-measure-light-could-revolutionize-mobile-timekeeping";
    let book = book_of("nist-microcomb.html", page);
    assert_gone(
        "nist-microcomb.html",
        &book,
        &[
            "NIST in your inbox",
            "Enter Email Address",
            "Was this page helpful",
            "Webmaster",
        ],
    );
    assert_kept(
        &book,
        &[
            "Researchers at the National Institute of Standards and Technology (NIST)",
            "Close-up of a single chip that houses up to 300 tiny ring-shaped resonators",
        ],
    );
    assert_eq!(count(&book.body, "<figure>"), 2, "{}", book.body);
    assert_eq!(count(&book.body, "<figcaption>"), 2);
    // The site logo the page offers as its preview is not used: the
    // article has photographs of its own.
    assert!(!book.opening.contains("<img"));
}

#[test]
fn a_book_chapter_keeps_the_story_and_none_of_the_distributor_boilerplate() {
    let page = "https://www.gutenberg.org/cache/epub/1952/pg1952-images.html";
    let book = book_of("gutenberg-yellow-wallpaper.html", page);
    assert_gone(
        "gutenberg-yellow-wallpaper.html",
        &book,
        &[
            "START OF THE PROJECT GUTENBERG",
            "Project Gutenberg License",
            "Updated editions will replace",
            "Release date",
        ],
    );
    assert_kept(
        &book,
        &[
            "It is very seldom that mere ordinary people like John and myself secure ancestral halls",
            "<em>perhaps</em>",
            "Now why should that man have fainted?",
        ],
    );
    assert!(book.opening.contains("<h1>The Yellow Wallpaper</h1>"));
}

#[test]
fn the_same_page_makes_the_same_book() {
    let first = book_of(
        "synthetic-blog.html",
        "https://slipway.example.net/posts/tide-logger/",
    );
    let second = book_of(
        "synthetic-blog.html",
        "https://slipway.example.net/posts/tide-logger/",
    );
    assert_eq!(first.clipping.epub, second.clipping.epub);
}

#[test]
fn a_page_that_is_not_an_article_is_refused_in_a_sentence() {
    let refusal = clip(
        "<html><head><title>Sign in</title></head><body><nav><a href=\"/\">Home</a></nav><form><input name=\"user\"><button>Sign in</button></form></body></html>",
        "https://example.org/login",
        &Pictures::default(),
        &options(),
    )
    .expect_err("a sign-in form is not an article");
    assert!(refusal.to_string().starts_with("No article found."));
}

fn refused(html: &str, page: &str) -> String {
    clip(html, page, &Pictures::default(), &options())
        .expect_err("not an article")
        .to_string()
}

const NOT_AN_ARTICLE: &str = "No article found. Check that the link opens the article itself.";

#[test]
fn a_section_front_is_refused_rather_than_saved_as_whichever_teaser_scored_best() {
    // The page has a programme note in plain text among its headlines, which
    // is what the extractor settles on when there is no article to find.
    let front = fixture("synthetic-section-front.html");
    assert!(front.contains("An oceanographer explains why"));
    assert_eq!(
        refused(&front, "https://www.estuarypost.example.org/science"),
        NOT_AN_ARTICLE
    );
}

#[test]
fn an_archive_and_a_list_of_threads_are_refused_as_lists_of_links() {
    let rows = |row: &dyn Fn(usize) -> String| (1..=30).map(row).collect::<String>();
    let archive = format!(
        "<html><head><title>Archive | Slipway notes</title></head><body><main><h1>Archive</h1>\
         <ul>{}</ul></main></body></html>",
        rows(&|number| format!(
            "<li><a href=\"/posts/{number}\">Post number {number}, about the boat in the shed \
             and what was done to it that week</a> <span>{number} May 2026</span></li>"
        ))
    );
    assert_eq!(
        refused(&archive, "https://slipway.example.net/archive"),
        NOT_AN_ARTICLE
    );
    let threads = format!(
        "<html><head><title>Boatbuilding | The Yard Forum</title></head><body><table>{}</table>\
         </body></html>",
        rows(&|number| format!(
            "<tr><td>{number}.</td><td><a href=\"/t/{number}\">Thread {number}: has anyone \
             here steamed oak without a boiler?</a></td><td>{number} replies</td>\
             <td>by <a href=\"/u/{number}\">member{number}</a></td></tr>"
        ))
    );
    assert_eq!(
        refused(&threads, "https://forum.example.net/boatbuilding"),
        NOT_AN_ARTICLE
    );
}

#[test]
fn the_leftover_lines_of_a_page_that_fills_itself_in_with_scripts_are_not_a_book() {
    // The shell such a page arrives as: a banner of prompts in boxes named
    // for what they are, and two lines of the site's own under them.
    // Nothing here is a link and nothing is a form element, so only the
    // page around the two lines says they are not its story.
    let mut prompts = String::new();
    for number in 1..=6 {
        prompts.push_str(&format!(
            "<div class=\"newsletter-prompt\">Sign up for the weekly letter, number {number}, \
             and have the tide tables for the month ahead before anybody else does.</div>"
        ));
    }
    let shell = format!(
        "<html><head><title>Why the bar moved | Estuary Post</title></head><body>\
         <header>{prompts}<div class=\"about\"><h3>Follow the Post</h3>\
         <p><em>An independent paper, paid for by its readers.</em></p></div></header>\
         <div id=\"app\"></div><script src=\"/app.js\"></script></body></html>"
    );
    assert_eq!(
        refused(&shell, "https://www.estuarypost.example.org/science/bar"),
        NOT_AN_ARTICLE
    );
}

#[test]
fn a_notice_of_two_lines_on_a_bare_page_is_still_a_book() {
    let clipping = clip(
        "<html><head><title>Closed on Saturday</title></head><body><h1>Closed on Saturday</h1>\
         <p>The workshop is closed this Saturday. Normal hours again from the twelfth.</p>\
         </body></html>",
        "https://slipway.example.net/closed",
        &Pictures::default(),
        &options(),
    )
    .expect("a book");
    assert_eq!(clipping.title, "Closed on Saturday");
}

#[test]
fn a_short_post_is_a_book_even_when_the_links_around_it_outweigh_it() {
    // Two sentences, on a page whose menu, list of recent posts and small
    // print hold more than twice the post's letters, all of it link.
    let book = book_of(
        "synthetic-short-post.html",
        "https://slipway.example.net/posts/closed-saturday",
    );
    assert_eq!(
        story_of(&book).trim(),
        "<p>The workshop is closed this Saturday while the new slip rails go in. Collections \
         can wait until Monday, or ring the bell at the side door and somebody will come down.</p>\n\
         <p>Normal hours again from the twelfth.</p>"
    );
    assert_gone(
        "synthetic-short-post.html",
        &book,
        &["Recent posts", "Bedding a keel bolt", "Feed for new posts"],
    );
    assert!(book
        .opening
        .contains("<h1>Workshop closed this Saturday</h1>"));
}

#[test]
fn an_article_that_links_a_great_deal_is_still_an_article() {
    // A reading list: every item a link, each with a sentence of the
    // writer's own, which is more plain text than link.
    let mut items = String::new();
    for number in 1..=12 {
        items.push_str(&format!(
            "<p><a href=\"https://example.net/{number}\">Pilot book, volume {number}</a>. \
             Worth having for the chapter on bar harbours alone, though the tidal diagrams \
             are from the old survey and want checking against the new one.</p>"
        ));
    }
    let html = format!(
        "<html><head><title>A reading list for the estuary</title></head><body><article>\
         <h1>A reading list for the estuary</h1>{items}</article></body></html>"
    );
    let clipping = clip(
        &html,
        "https://slipway.example.net/reading",
        &Pictures::default(),
        &options(),
    )
    .expect("a book");
    assert_eq!(clipping.title, "A reading list for the estuary");
}

#[test]
fn a_saved_page_with_an_address_that_is_not_a_web_address_is_refused() {
    let refusal = clip(
        "<p>x</p>",
        "file:///tmp/page.html",
        &Pictures::default(),
        &options(),
    )
    .expect_err("not a web address");
    assert_eq!(
        refusal.to_string(),
        "Invalid article link \"file:///tmp/page.html\". Use a full address starting with http:// or https://."
    );
}

#[test]
fn a_pdf_or_a_picture_given_as_a_page_is_named_for_what_it_is() {
    assert_eq!(
        kobo_article::page_text(b"%PDF-1.7 ...").map_err(|refusal| refusal.to_string()),
        Err("The address points to a PDF, not a web page.".to_owned())
    );
    assert_eq!(
        kobo_article::page_text(&photograph()).map_err(|refusal| refusal.to_string()),
        Err("The address points to a picture, not a web page.".to_owned())
    );
    for declaration in [
        "<meta charset=windows-1252>",
        "<meta charset=\"windows-1252\">",
        "<meta charset='windows-1252'>",
        "<meta charset = 'ISO-8859-1' />",
        "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1252\">",
        "<meta http-equiv='Content-Type' content='text/html;charset=latin1'>",
    ] {
        let mut page = declaration.as_bytes().to_vec();
        page.extend_from_slice(b"<p>caf\xe9</p>");
        assert_eq!(
            kobo_article::page_text(&page).as_deref(),
            Ok(format!("{declaration}<p>caf\u{e9}</p>").as_str()),
            "{declaration}"
        );
    }
}

const STREAMED: &str = "https://harbour-notes.example.org/posts/last-winter";

#[test]
fn a_page_streamed_in_pieces_is_put_together_before_its_story_is_found() {
    // The page as a server that streams while it renders sends it: an invisible
    // stand-in up front, and the story after it in a hidden part that a line
    // of script would have moved into place.
    let book = book_of("synthetic-streamed.html", STREAMED);
    assert_kept(
        &book,
        &[
            "Every evening for forty years, Jory Pascoe has climbed",
            "the barque Endeavour struck the reef",
            "<h2>The last log</h2>",
            "a man is allowed one line of his own after forty years",
            "still turns on its bath of mercury",
        ],
    );
    assert!(
        book.opening
            .contains("<h1>The Lighthouse Keeper\u{2019}s Last Winter</h1>")
            || book
                .opening
                .contains("<h1>The Lighthouse Keeper's Last Winter</h1>"),
        "{}",
        book.opening
    );
    assert_gone(
        "synthetic-streamed.html",
        &book,
        &[
            "Loading comments",
            "My grandfather kept the light",
            "Recent posts",
            "requires javascript",
            "Rebuilding the slipway",
        ],
    );
    assert_ne!(story_of(&book).trim(), "<p>x</p>");
    // The name, the date and the reading time sit side by side with only
    // style between them; the writer is named as the metadata names her.
    assert!(
        book.opening.contains("Morwenna Tregarthen"),
        "{}",
        book.opening
    );
    assert!(!book.opening.contains("Tregarthen3rd"), "{}", book.opening);
    // The story's paragraphs run in the order the page wrote them.
    let first = book.body.find("Every evening").expect("first paragraph");
    let last = book.body.find("he has a winter").expect("last paragraph");
    assert!(first < last);
}

#[test]
fn a_story_left_out_of_sight_is_refused_rather_than_sent_as_its_stand_in() {
    // The same page with its story in a hidden part whose place cannot be
    // found: no book of the invisible `x`, but a refusal, which sends the
    // page to a browser where there is one.
    let html = fixture("synthetic-streamed.html").replace("id=\"S:0\"", "id=\"late\"");
    let refused = clip(&html, STREAMED, &Pictures::default(), &options())
        .map(|clipping| clipping.title)
        .expect_err("the stand-in is not the story");
    assert!(
        matches!(refused, kobo_article::Refusal::NotAnArticle),
        "{refused:?}"
    );
}
