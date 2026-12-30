//! Reading a feed, whichever of the three dialects it happens to be written in.
//!
//! A subscription list is not a list of things you chose the format of. RSS
//! 2.0, Atom and JSON Feed are all in wide use, publishing systems disagree
//! about which of them they emit, and a reader that supports one of the three
//! is a reader that fails on two thirds of what people paste into it. So all
//! three are read here, into one shape.
//!
//! # Why this is not a general XML parser
//!
//! Because a general XML parser would be a liability. Feeds are documents
//! written by strangers and served by machines nobody here controls, and the
//! interesting inputs are the malformed ones: a `<` with no `>`, a character
//! section that never closes, an element nested four hundred deep, a namespace
//! prefix chosen to collide with a name this module reads. A parser that
//! models XML faithfully has to have an answer for all of it.
//!
//! The scanning itself — walking a flat run of elements and text, treating
//! everything else as text to be skipped, stopping rather than guessing at
//! the first malformed shape — now lives in [`kobo_xml`], because an OPDS
//! catalog reader needs exactly that same defensive walk over the same kind
//! of adversarial input. What stays here is the part that is genuinely about
//! feeds: which dozen or so element names mean anything, in [`field`].
//!
//! # Why namespace prefixes are matched whole
//!
//! The obvious shortcut is to strip the prefix and match the local name, so
//! that `content:encoded` matches `content`. It is also a bug: `media:content`
//! is a common extension whose payload is an image, and under that rule a
//! photograph becomes the article body. Names are matched entire, and the only
//! two prefixed names that mean anything are named explicitly.

use kobo_html::to_text;
use kobo_xml::{scan, Event};

/// The most items one feed contributes.
///
/// A feed's own idea of how much history to serve runs from ten items to
/// several hundred, and the difference is not useful on a device that shows
/// six rows at a time. This is deep enough that nobody reaches the end in a
/// sitting and shallow enough that a publisher who serves a year of archive
/// does not become the whole of this application's memory.
pub const MAX_ITEMS: usize = 50;

/// The longest title kept, in characters.
///
/// Titles are drawn clamped to two lines, so anything past this cannot be
/// seen. Cutting it here rather than at the layout means a stored subscription
/// does not carry a kilobyte of somebody's essay-as-headline.
const MAX_TITLE: usize = 300;

/// One entry in a feed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Item {
    pub title: String,
    /// Where the full article lives, if the feed says.
    pub link: String,
    /// The publication date, as the feed wrote it.
    pub stamp: String,
    pub author: String,
    /// The body, already converted from whatever markup it arrived in.
    pub body: String,
    /// Publisher markup for the shared reader; empty for plain-text-only content.
    pub html: String,
}

impl Item {
    /// True when there is nothing here worth a row.
    fn is_empty(&self) -> bool {
        self.title.trim().is_empty() && self.body.trim().is_empty() && self.link.trim().is_empty()
    }

    /// The date in a form that fits the end of a row, or nothing.
    ///
    /// Said the way a person would, against the reader's clock: "Today,
    /// 07:25", "Yesterday", "6 Nov". Feeds carry RFC 822 in RSS and RFC 3339
    /// in Atom, both with a long tail of near-misses; a stamp that is
    /// neither, but still starts with a day and a month, is given as those.
    #[must_use]
    pub fn short_date(&self, now: Option<kobo_sdk::clock::Snapshot>) -> String {
        if let Some(said) = self
            .moment()
            .zip(now)
            .and_then(|(moment, now)| kobo_sdk::when::spoken(moment, now))
        {
            return said;
        }
        self.identity_date().trim_start_matches('0').to_owned()
    }

    /// The day and month as the stamp writes them, "05 Jul", or nothing.
    ///
    /// Never shown. Article identities were hashed over a byline holding
    /// this, so it stays exactly as earlier versions wrote it: changing it
    /// would mark every saved article unread and lose every reading place.
    #[must_use]
    pub fn identity_date(&self) -> String {
        let stamp = self.stamp.trim();
        if let Some(head) = stamp.get(..10) {
            let bytes = head.as_bytes();
            if bytes[4] == b'-' && bytes[7] == b'-' {
                if let (Some(month), Some(day)) = (head.get(5..7), head.get(8..10)) {
                    let month = month_name(month);
                    if !month.is_empty() {
                        return format!("{day} {month}");
                    }
                }
            }
        }
        let mut fields = stamp.split_whitespace();
        let first = fields.next().unwrap_or_default();
        let (day, month) = if first.ends_with(',') {
            (fields.next(), fields.next())
        } else {
            (Some(first), fields.next())
        };
        match (day, month) {
            (Some(day), Some(month))
                if !day.is_empty()
                    && day.len() <= 2
                    && day.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                format!("{day} {month}")
            }
            _ => String::new(),
        }
    }

    /// When the item was published, in milliseconds since 1970, if its
    /// stamp is one of the two shapes feeds use.
    #[must_use]
    pub fn moment(&self) -> Option<u64> {
        let stamp = self.stamp.trim();
        kobo_sdk::when::stamp_millis(stamp).or_else(|| rfc822_millis(stamp))
    }
}

/// An RSS date such as "Fri, 06 Nov 2026 07:25:00 GMT", in milliseconds
/// since 1970. Rewritten as the ISO form and read by the SDK, so the two
/// shapes share one calendar.
fn rfc822_millis(stamp: &str) -> Option<u64> {
    let mut fields: Vec<&str> = stamp.split_whitespace().collect();
    if fields.first().is_some_and(|first| first.ends_with(',')) {
        fields.remove(0);
    }
    let [day, month, year, time, rest @ ..] = fields.as_slice() else {
        return None;
    };
    let day: u8 = day.parse().ok()?;
    let month = month.get(..3)?;
    let month = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(month))?
        + 1;
    let year: u16 = match year.parse::<u16>().ok()? {
        short @ 0..=49 => 2000 + short,
        short @ 50..=99 => 1900 + short,
        full => full,
    };
    let time = if time.len() == 5 {
        format!("{time}:00")
    } else {
        (*time).to_owned()
    };
    let offset = match rest.first().copied().unwrap_or("GMT") {
        "GMT" | "UT" | "UTC" | "Z" => "+0000",
        "EDT" => "-0400",
        "EST" | "CDT" => "-0500",
        "CST" | "MDT" => "-0600",
        "MST" | "PDT" => "-0700",
        "PST" => "-0800",
        zone if zone.starts_with(['+', '-']) => zone,
        _ => return None,
    };
    kobo_sdk::when::stamp_millis(&format!("{year:04}-{month:02}-{day:02}T{time}{offset}"))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A numeric month as the three letters a row shows.
fn month_name(month: &str) -> &'static str {
    match month {
        "01" => "Jan",
        "02" => "Feb",
        "03" => "Mar",
        "04" => "Apr",
        "05" => "May",
        "06" => "Jun",
        "07" => "Jul",
        "08" => "Aug",
        "09" => "Sep",
        "10" => "Oct",
        "11" => "Nov",
        "12" => "Dec",
        _ => "",
    }
}

/// A feed, whatever it was written in.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Feed {
    pub title: String,
    /// The site the feed belongs to, as opposed to the feed's own address.
    pub site: String,
    pub items: Vec<Item>,
}

/// Reads a feed from whatever came back over the wire.
///
/// Returns nothing when the bytes are not a feed at all, which is a different
/// answer from a feed with no items, a publisher between posts is not an
/// error, and the screen says so differently.
#[must_use]
pub fn parse(bytes: &[u8]) -> Option<Feed> {
    let text = String::from_utf8_lossy(bytes);
    let body = text.trim_start_matches(['\u{feff}', ' ', '\n', '\r', '\t']);
    let feed = if body.starts_with('{') {
        json_feed(body)?
    } else {
        let mut root = None;
        let mut decoded = Vec::new();
        scan(body, &mut decoded, |event| {
            if root.is_none() {
                if let Event::Open { name, .. } = event {
                    root = Some(name);
                }
            }
        });
        if !root.is_some_and(|name| {
            ["rss", "feed", "rdf:RDF"]
                .iter()
                .any(|allowed| name.eq_ignore_ascii_case(allowed))
        }) {
            return None;
        }
        xml_feed(body)
    };
    if feed.items.is_empty() && feed.title.is_empty() {
        return None;
    }
    Some(feed)
}

/// A feed cut down to `limit` bytes, at the end of the last item that fits.
///
/// A newsletter that carries its last twenty issues whole is a megabyte or
/// two, and what is kept of a feed has a ceiling whatever its publisher
/// sends. Feeds are written newest first, so the items before the cut are
/// the recent ones, and cutting between items rather than at the byte means
/// the last one kept is a whole article instead of half of one presented as
/// if it were finished.
///
/// Before cutting, the dead weight of the markup is dropped: attribute values
/// nothing on this reader reads ([`lighten`]). One newsletter was measured at
/// nine megabytes for twenty issues, and five sixths of that was a blob of
/// presenter metadata repeated on every picture. Without this a single issue
/// of such a feed was larger than the whole ceiling, and the cut fell inside
/// the first item, which then arrived too mangled to read.
///
/// Nothing comes back for a JSON feed past the limit. Half a JSON document
/// is not a JSON document, and there is no prefix of one to recover.
///
/// `truncated` says the bytes are the opening of a longer document, cut by
/// the transport rather than ended by the publisher. Such a cut can land
/// inside the last item, and an item that parses with its title and nothing
/// else reads as an article it is not; a truncated feed always stops at its
/// last whole item.
#[must_use]
pub fn within(mut bytes: Vec<u8>, limit: usize, truncated: bool) -> Option<Vec<u8>> {
    if !truncated && bytes.len() <= limit {
        return Some(bytes);
    }
    if bytes.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let length = lighten(&mut bytes);
    bytes.truncate(length);
    if bytes.len() <= limit && !truncated {
        bytes.shrink_to_fit();
        return Some(bytes);
    }
    let kept = &bytes[..limit.min(bytes.len())];
    let end = [b"</item>".as_slice(), b"</entry>".as_slice()]
        .iter()
        .filter_map(|close| {
            kept.windows(close.len())
                .rposition(|window| window == *close)
                .map(|at| at + close.len())
        })
        .max();
    match end {
        Some(end) => {
            bytes.truncate(end);
            bytes.shrink_to_fit();
            Some(bytes)
        }
        // Not one whole item fits. When the document was cut there is
        // nothing whole to keep, and the fragment would name an article it
        // does not carry; when the whole document arrived, what arrived of
        // the first still names it, which is more than refusing the feed
        // would give.
        None if truncated => None,
        None => {
            bytes.truncate(limit);
            bytes.shrink_to_fit();
            Some(bytes)
        }
    }
}

/// Drops the attribute values nothing here reads, in place.
///
/// `data-*` attributes carry a publisher's private notes about every element.
/// One newsletter hangs a json blob of image metadata on each picture under
/// `data-attrs`, and `srcset` lists other sizes of a picture whose `src` is
/// the one used. Both survive untouched in the article on the web; here they
/// are bytes on a reader that cannot spend them. Text is never touched: the
/// scan only ever runs inside a tag, where quotes are framing rather than
/// prose.
fn lighten(bytes: &mut [u8]) -> usize {
    let mut read = 0;
    let mut write = 0;
    let mut in_tag = false;
    while read < bytes.len() {
        let byte = bytes[read];
        if !in_tag {
            if let Some(comment) = bytes[read..].strip_prefix(b"<!--") {
                let length = comment
                    .windows(3)
                    .position(|window| window == b"-->")
                    .map_or(bytes.len() - read, |end| end + 7);
                bytes.copy_within(read..read + length, write);
                read += length;
                write += length;
            } else {
                in_tag = byte == b'<' && bytes.get(read + 1).is_some_and(u8::is_ascii_alphabetic);
                bytes[write] = byte;
                write += 1;
                read += 1;
            }
            continue;
        }
        if byte == b'>' {
            in_tag = false;
            bytes[write] = byte;
            write += 1;
            read += 1;
            continue;
        }
        if !byte.is_ascii_whitespace() {
            bytes[write] = byte;
            write += 1;
            read += 1;
            continue;
        }
        let name_start = bytes.len() - bytes[read..].trim_ascii_start().len();
        let mut name_end = name_start;
        while bytes.get(name_end).is_some_and(|byte| {
            !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'/' | b'>' | b'"' | b'\'' | b'<')
        }) {
            name_end += 1;
        }
        let after_name = bytes[name_end..].trim_ascii_start();
        if name_end > name_start && after_name.first() == Some(&b'=') {
            // Read the value even on retained attributes. Whitespace, `>`,
            // and names resembling attributes can all be inside the quotes.
            let value = after_name[1..].trim_ascii_start();
            let (value_len, closed) = match value {
                [quote @ (b'"' | b'\''), rest @ ..] => {
                    match rest.iter().position(|byte| byte == quote) {
                        Some(end) => (end + 2, true),
                        // The quote never closes, so the rest of the document is
                        // inside the value. Keep the bytes: dropping them would
                        // take the articles after the cut with them.
                        None => (value.len(), false),
                    }
                }
                _ => (
                    value
                        .iter()
                        .position(|byte| byte.is_ascii_whitespace() || *byte == b'>')
                        .unwrap_or(value.len()),
                    true,
                ),
            };
            let end = bytes.len() - value.len() + value_len;
            let name = &bytes[name_start..name_end];
            let discard = closed
                && (name.eq_ignore_ascii_case(b"srcset")
                    || name
                        .get(..5)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data-")));
            if !discard {
                bytes.copy_within(read..end, write);
                write += end - read;
            }
            read = end;
        } else {
            bytes.copy_within(read..name_end, write);
            write += name_end - read;
            read = name_end;
        }
    }
    write
}

/// Which of the names this module reads an element is, if any.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Field {
    Item,
    Title,
    Link,
    /// A body, with how complete a body of that name tends to be. A feed that
    /// carries both a summary and the full text keeps the full text, whichever
    /// order the two arrive in.
    Body(u8),
    Stamp,
    Author,
    Name,
    None,
}

/// Matches an element name entire, prefix included.
fn field(name: &str) -> Field {
    if name.eq_ignore_ascii_case("content:encoded") {
        return Field::Body(3);
    }
    if name.eq_ignore_ascii_case("dc:creator") {
        return Field::Author;
    }
    // Anything else carrying a prefix belongs to an extension this does not
    // read. `media:content` is the one that matters: it is an image, and
    // without this line it would become the article.
    if name.contains(':') {
        return Field::None;
    }
    if name.eq_ignore_ascii_case("item") || name.eq_ignore_ascii_case("entry") {
        return Field::Item;
    }
    if name.eq_ignore_ascii_case("title") {
        return Field::Title;
    }
    if name.eq_ignore_ascii_case("link") {
        return Field::Link;
    }
    if name.eq_ignore_ascii_case("content") || name.eq_ignore_ascii_case("description") {
        return Field::Body(2);
    }
    if name.eq_ignore_ascii_case("summary") || name.eq_ignore_ascii_case("subtitle") {
        return Field::Body(1);
    }
    if name.eq_ignore_ascii_case("pubdate")
        || name.eq_ignore_ascii_case("published")
        || name.eq_ignore_ascii_case("updated")
        || name.eq_ignore_ascii_case("date")
    {
        return Field::Stamp;
    }
    if name.eq_ignore_ascii_case("author") {
        return Field::Author;
    }
    if name.eq_ignore_ascii_case("name") {
        return Field::Name;
    }
    Field::None
}

/// Elements after which a line break belongs, when one appears inside a body.
///
/// Only reached by Atom's `type="xhtml"`, where the markup is real elements
/// rather than escaped text, and so is taken apart by the scanner before
/// [`to_text`] ever sees it. Without this a five-paragraph post arrives as one
/// paragraph.
const BREAKS_LINE: [&str; 11] = [
    "p",
    "br",
    "div",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
];

/// Reads one attribute out of the raw attribute text.
fn attribute<'a>(attributes: &'a str, want: &str) -> Option<&'a str> {
    let mut rest = attributes;
    while let Some(equals) = rest.find('=') {
        let name = rest[..equals].trim();
        let tail = rest[equals + 1..].trim_start();
        let quote = tail.chars().next()?;
        if quote != '"' && quote != '\'' {
            rest = &rest[equals + 1..];
            continue;
        }
        let tail = &tail[1..];
        let end = tail.find(quote)?;
        if name.eq_ignore_ascii_case(want) {
            return Some(&tail[..end]);
        }
        rest = &tail[end + 1..];
    }
    None
}

#[allow(clippy::too_many_lines)]
fn xml_feed(input: &str) -> Feed {
    let mut decoded: Vec<String> = Vec::new();
    let mut steps: Vec<Event<'_>> = Vec::new();
    // Collected first so that the decoded text outlives the walk: the scanner
    // hands back an index into that scratch rather than borrowing it.
    scan(input, &mut decoded, |event| steps.push(event));

    let mut feed = Feed::default();
    let mut stack: Vec<&str> = Vec::new();
    let mut buffer = String::new();
    let mut item = Item::default();
    let mut in_item = false;
    let mut body_rank = 0u8;
    let mut body_capture: Option<(usize, u8, String, bool)> = None;

    for event in steps {
        match event {
            Event::Open { name, attributes } => {
                if let Some((_, _, html, _)) = &mut body_capture {
                    html.push('<');
                    html.push_str(name);
                    if !attributes.is_empty() {
                        html.push(' ');
                        html.push_str(attributes);
                    }
                    html.push('>');
                    stack.push(name);
                    continue;
                }
                let field = field(name);
                if let Field::Body(rank) = field {
                    if in_item {
                        let plain = name.eq_ignore_ascii_case("content")
                            && attribute(attributes, "type")
                                .unwrap_or("text")
                                .eq_ignore_ascii_case("text");
                        body_capture = Some((stack.len() + 1, rank, String::new(), plain));
                        stack.push(name);
                        continue;
                    }
                }
                match field {
                    Field::Item => {
                        in_item = true;
                        item = Item::default();
                        body_rank = 0;
                        buffer.clear();
                    }
                    // Not a name this module reads, so it is either inline
                    // markup inside a body or noise; either way the text
                    // gathered so far must survive it.
                    Field::None => {}
                    _ => buffer.clear(),
                }
                // Atom puts the address in an attribute and leaves the element
                // empty, so it has to be read here rather than at the close.
                if field == Field::Link {
                    if let Some(href) = attribute(attributes, "href") {
                        let relation = attribute(attributes, "rel").unwrap_or("alternate");
                        if relation.eq_ignore_ascii_case("alternate") {
                            if in_item {
                                if item.link.is_empty() {
                                    href.clone_into(&mut item.link);
                                }
                            } else if feed.site.is_empty() {
                                href.clone_into(&mut feed.site);
                            }
                        }
                    }
                }
                stack.push(name);
            }
            Event::Text(text) => {
                if let Some((depth, _, html, _)) = &mut body_capture {
                    if stack.len() > *depth {
                        html.push_str(&escape_html(text));
                    } else {
                        html.push_str(text);
                    }
                } else {
                    buffer.push_str(text);
                }
            }
            Event::Owned(index) => {
                if let Some(text) = decoded.get(index) {
                    if let Some((depth, _, html, _)) = &mut body_capture {
                        if stack.len() > *depth {
                            html.push_str(&escape_html(text));
                        } else {
                            html.push_str(text);
                        }
                    } else {
                        buffer.push_str(text);
                    }
                }
            }
            Event::Close { name } => {
                if let Some((depth, _, html, _)) = &mut body_capture {
                    if stack.len() > *depth {
                        html.push_str("</");
                        html.push_str(name);
                        html.push('>');
                    } else if let Some((_, rank, html, plain)) = body_capture.take() {
                        if rank >= body_rank && !html.trim().is_empty() {
                            body_rank = rank;
                            if plain {
                                item.body = html;
                                item.html.clear();
                            } else {
                                item.body = to_text(&html);
                                item.html = html;
                            }
                        }
                    }
                    stack.pop();
                    continue;
                }
                let parent = stack
                    .len()
                    .checked_sub(2)
                    .and_then(|index| stack.get(index))
                    .copied()
                    .unwrap_or_default();
                let value = buffer.trim().to_owned();
                match field(name) {
                    Field::Item => {
                        if !item.is_empty() && feed.items.len() < MAX_ITEMS {
                            feed.items.push(std::mem::take(&mut item));
                        }
                        in_item = false;
                        buffer.clear();
                    }
                    Field::Title => {
                        if !value.is_empty() {
                            if in_item {
                                item.title = clamp(&value, MAX_TITLE);
                            } else if feed.title.is_empty() {
                                feed.title = clamp(&value, MAX_TITLE);
                            }
                        }
                        buffer.clear();
                    }
                    Field::Link => {
                        if !value.is_empty() {
                            if in_item {
                                if item.link.is_empty() {
                                    item.link = value;
                                }
                            } else if feed.site.is_empty() {
                                feed.site = value;
                            }
                        }
                        buffer.clear();
                    }
                    Field::Body(rank) => {
                        if in_item && rank >= body_rank && !value.is_empty() {
                            body_rank = rank;
                            item.body = value;
                        }
                        buffer.clear();
                    }
                    Field::Stamp => {
                        if in_item && item.stamp.is_empty() {
                            item.stamp = value;
                        }
                        buffer.clear();
                    }
                    Field::Author => {
                        if in_item && !value.is_empty() {
                            item.author = clamp(&value, MAX_TITLE);
                        }
                        buffer.clear();
                    }
                    // Atom nests the author's name one deeper.
                    Field::Name => {
                        if in_item
                            && item.author.is_empty()
                            && !value.is_empty()
                            && parent.eq_ignore_ascii_case("author")
                        {
                            item.author = clamp(&value, MAX_TITLE);
                        }
                        buffer.clear();
                    }
                    Field::None => {
                        if BREAKS_LINE.iter().any(|tag| name.eq_ignore_ascii_case(tag)) {
                            buffer.push_str("\n\n");
                        }
                    }
                }
                stack.pop();
            }
        }
    }

    // A document truncated mid-item still described that item, so it is kept.
    if !item.is_empty() && feed.items.len() < MAX_ITEMS {
        feed.items.push(item);
    }
    feed
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn json_feed(input: &str) -> Option<Feed> {
    let value = kobo_json::parse(input).ok()?;
    let mut feed = Feed {
        title: value
            .get("title")
            .and_then(kobo_json::Value::as_str)
            .map(|title| clamp(title, MAX_TITLE))
            .unwrap_or_default(),
        site: value
            .get("home_page_url")
            .and_then(kobo_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        items: Vec::new(),
    };
    for entry in value
        .get("items")
        .and_then(kobo_json::Value::as_array)
        .unwrap_or_default()
        .iter()
        .take(MAX_ITEMS)
    {
        let text = entry.get("content_text").and_then(kobo_json::Value::as_str);
        let html = entry.get("content_html").and_then(kobo_json::Value::as_str);
        let item = Item {
            title: entry
                .get("title")
                .and_then(kobo_json::Value::as_str)
                .map(|title| clamp(title, MAX_TITLE))
                .unwrap_or_default(),
            link: entry
                .get("url")
                .and_then(kobo_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            stamp: entry
                .get("date_published")
                .and_then(kobo_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            author: json_author(entry),
            // Plain text is preferred where the publisher supplied it, because
            // it is what they meant the words to be, rather than what a
            // converter made of their markup.
            body: text.map_or_else(|| to_text(html.unwrap_or_default()), str::to_owned),
            html: html.unwrap_or_default().to_owned(),
        };
        if !item.is_empty() {
            feed.items.push(item);
        }
    }
    Some(feed)
}

/// The author, from either the current spec or the one it replaced.
fn json_author(entry: &kobo_json::Value) -> String {
    entry
        .get("authors")
        .and_then(kobo_json::Value::as_array)
        .and_then(<[kobo_json::Value]>::first)
        .or_else(|| entry.get("author"))
        .and_then(|author| author.get("name"))
        .and_then(kobo_json::Value::as_str)
        .map(|name| clamp(name, MAX_TITLE))
        .unwrap_or_default()
}

/// Cuts to a character count, never inside a character.
fn clamp(text: &str, characters: usize) -> String {
    match text.char_indices().nth(characters) {
        Some((index, _)) => text[..index].trim_end().to_owned(),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{attribute, parse, within, Feed, Item, MAX_ITEMS};
    use kobo_xml::decode_entities;
    use std::fmt::Write as _;

    fn read(source: &str) -> Feed {
        parse(source.as_bytes()).expect("a feed")
    }

    #[test]
    fn an_rss_channel_yields_its_items() {
        let feed = read(
            r#"<?xml version="1.0"?>
            <rss version="2.0"><channel>
              <title>Ars Technica</title>
              <link>https://arstechnica.com/</link>
              <item>
                <title>A headline</title>
                <link>https://example.com/one</link>
                <pubDate>Fri, 05 Jul 2019 16:00:30 +0000</pubDate>
                <description>&lt;p&gt;Some body text.&lt;/p&gt;</description>
              </item>
            </channel></rss>"#,
        );
        assert_eq!(feed.title, "Ars Technica");
        assert_eq!(feed.site, "https://arstechnica.com/");
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].title, "A headline");
        assert_eq!(feed.items[0].link, "https://example.com/one");
        assert_eq!(feed.items[0].body, "Some body text.");
        assert_eq!(feed.items[0].short_date(None), "5 Jul");
        assert_eq!(feed.items[0].identity_date(), "05 Jul");
    }

    #[test]
    fn an_atom_feed_reads_its_addresses_out_of_attributes() {
        let feed = read(
            r#"<feed xmlns="http://www.w3.org/2005/Atom">
              <title>A journal</title>
              <link rel="self" href="https://example.com/feed.xml"/>
              <link rel="alternate" href="https://example.com/"/>
              <entry>
                <title>An entry</title>
                <link href="https://example.com/entry"/>
                <published>2019-07-05T16:00:30Z</published>
                <author><name>A Writer</name></author>
                <summary>Short.</summary>
              </entry>
            </feed>"#,
        );
        assert_eq!(feed.title, "A journal");
        assert_eq!(feed.site, "https://example.com/");
        assert_eq!(feed.items[0].link, "https://example.com/entry");
        assert_eq!(feed.items[0].author, "A Writer");
        assert_eq!(feed.items[0].short_date(None), "5 Jul");
        assert_eq!(feed.items[0].identity_date(), "05 Jul");
    }

    #[test]
    fn an_articles_date_is_said_against_the_readers_clock_in_either_feed_shape() {
        // 7 November 2026, 09:30 UTC.
        let now = Some(kobo_sdk::clock::Snapshot {
            unix_millis: kobo_sdk::when::stamp_millis("2026-11-07T09:30:00Z").unwrap(),
            monotonic_millis: 0,
            utc_offset_minutes: 0,
        });
        let dated = |stamp: &str| Item {
            stamp: stamp.to_owned(),
            ..Item::default()
        };
        assert_eq!(
            dated("Sat, 07 Nov 2026 07:25:00 GMT").short_date(now),
            "Today, 07:25"
        );
        assert_eq!(
            dated("Fri, 06 Nov 2026 22:00:00 -0500").short_date(now),
            "Today, 03:00"
        );
        assert_eq!(
            dated("Thu, 05 Nov 2026 12:00:00 EST").short_date(now),
            "5 Nov"
        );
        assert_eq!(dated("2026-11-06T08:00:00Z").short_date(now), "Yesterday");
        assert_eq!(
            dated("Mon, 03 Nov 2025 12:00 +0000").short_date(now),
            "3 Nov 2025"
        );
        // A stamp with a day and a month but nothing else readable.
        assert_eq!(dated("06 Nov sometime").short_date(now), "6 Nov");
    }

    #[test]
    fn a_self_link_is_not_mistaken_for_the_site() {
        let feed = read(
            r#"<feed><title>T</title>
               <link rel="self" href="https://example.com/feed.xml"/>
               <entry><title>E</title></entry></feed>"#,
        );
        assert!(feed.site.is_empty(), "{:?}", feed.site);
    }

    #[test]
    fn rss_encoded_html_retains_images_and_captions() {
        let feed = read(
            r#"<rss><channel><item><title>Photo essay</title><content:encoded><![CDATA[<figure><img src="/photo.jpg" alt="A mountain"/><figcaption>Morning light</figcaption></figure><p>Story.</p>]]></content:encoded></item></channel></rss>"#,
        );
        let item = &feed.items[0];
        assert!(item.html.contains(r#"src="/photo.jpg""#));
        assert!(item.html.contains("Morning light"));
        assert!(item.body.contains("Story."));
    }

    #[test]
    fn atom_xhtml_preserves_images_without_treating_nested_titles_as_entry_titles() {
        let feed = read(
            r#"<feed><entry><title>Entry title</title><content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><figure><img src="photo.png" alt="A &amp; B"/><figcaption>Caption</figcaption></figure><p>A &lt; B &amp; C</p><svg><title>Figure title</title></svg></div></content></entry></feed>"#,
        );
        let item = &feed.items[0];
        assert_eq!(item.title, "Entry title");
        assert!(item.html.contains(r#"src="photo.png""#));
        assert!(item.html.contains("A &lt; B &amp; C"));
        assert!(item.body.contains("A < B & C"));
    }

    #[test]
    fn plain_atom_text_is_not_interpreted_as_html() {
        let feed = read(
            r#"<feed><entry><title>T</title><content type="text">Use &lt;img&gt; literally.</content></entry></feed>"#,
        );
        assert_eq!(feed.items[0].body, "Use <img> literally.");
        assert!(feed.items[0].html.is_empty());
    }

    #[test]
    fn a_json_feed_reads_the_same_way() {
        let feed = read(
            r#"{"version":"https://jsonfeed.org/version/1","title":"JSON Feed",
                "home_page_url":"https://jsonfeed.org/",
                "items":[{"id":"1","url":"https://jsonfeed.org/one","title":"First",
                          "date_published":"2019-07-05T16:00:30Z",
                          "authors":[{"name":"A Writer"}],
                          "content_html":"<p>Hello</p>"}]}"#,
        );
        assert_eq!(feed.title, "JSON Feed");
        assert_eq!(feed.items[0].title, "First");
        assert_eq!(feed.items[0].body, "Hello");
        assert_eq!(feed.items[0].html, "<p>Hello</p>");
        assert_eq!(feed.items[0].author, "A Writer");
    }

    #[test]
    fn the_full_text_wins_over_the_summary_whichever_order_they_arrive_in() {
        let first = read(
            "<rss><channel><item><title>T</title>\
             <description>Short.</description>\
             <content:encoded>The whole article.</content:encoded>\
             </item></channel></rss>",
        );
        let second = read(
            "<rss><channel><item><title>T</title>\
             <content:encoded>The whole article.</content:encoded>\
             <description>Short.</description>\
             </item></channel></rss>",
        );
        assert_eq!(first.items[0].body, "The whole article.");
        assert_eq!(second.items[0].body, "The whole article.");
    }

    #[test]
    fn a_media_extension_never_becomes_the_article() {
        let feed = read(
            "<rss><channel><item><title>T</title>\
             <media:content url=\"https://example.com/a.jpg\">an image caption</media:content>\
             <description>The real body.</description>\
             </item></channel></rss>",
        );
        assert_eq!(feed.items[0].body, "The real body.");
    }

    #[test]
    fn a_character_section_is_not_decoded_twice() {
        let feed = read(
            "<rss><channel><item><title>T</title>\
             <description><![CDATA[<p>A &amp; B</p>]]></description>\
             </item></channel></rss>",
        );
        assert_eq!(feed.items[0].body, "A & B");
    }

    #[test]
    fn escaped_markup_is_unescaped_once_and_then_stripped() {
        let feed = read(
            "<rss><channel><item><title>T</title>\
             <description>&lt;a href=\"x\"&gt;linked&lt;/a&gt; &amp;amp; more</description>\
             </item></channel></rss>",
        );
        assert_eq!(feed.items[0].body, "linked & more");
    }

    #[test]
    fn real_xhtml_content_keeps_its_paragraphs() {
        let feed = read(
            "<feed><title>T</title><entry><title>E</title>\
             <content type=\"xhtml\"><p>One.</p><p>Two.</p></content>\
             </entry></feed>",
        );
        let body = &feed.items[0].body;
        assert!(body.contains("One."), "{body:?}");
        assert!(body.contains("Two."), "{body:?}");
        assert!(body.contains('\n'), "paragraphs ran together: {body:?}");
    }

    #[test]
    fn a_truncated_document_keeps_what_it_managed_to_say() {
        let feed = read(
            "<rss><channel><title>T</title>\
             <item><title>Complete</title><description>One.</description></item>\
             <item><title>Cut off</title><description>Tw",
        );
        assert_eq!(feed.title, "T");
        assert_eq!(feed.items.len(), 2);
        assert_eq!(feed.items[1].title, "Cut off");
    }

    #[test]
    fn nothing_that_is_not_a_feed_parses_as_one() {
        assert!(parse(b"").is_none());
        assert!(parse(b"not markup at all").is_none());
        assert!(
            parse(b"<html><head><title>A website</title></head><body>News</body></html>").is_none()
        );
        assert!(parse(b"<html><body><h1>A web page</h1></body></html>").is_none());
        assert!(parse(b"{\"unrelated\":true}").is_none());
        assert!(parse(b"{ this is not json").is_none());
    }

    #[test]
    fn every_malformed_shape_has_a_boring_outcome() {
        for source in [
            "<rss><channel><item><title>T",
            "<<<<<<",
            "<rss>&",
            "<rss>&#;",
            "<rss>&#xZZ;",
            "<![CDATA[unclosed",
            "<!-- unclosed",
            "<rss><item><description><![CDATA[<p>]]></description></item></rss>",
            "<rss><item><link href=></item></rss>",
            "<rss><item><link href='unterminated></item></rss>",
            "<>",
            "</>",
        ] {
            let _ = parse(source.as_bytes());
        }
    }

    #[test]
    fn text_that_is_not_ascii_survives_being_cut_at_a_boundary() {
        let long = "é".repeat(400);
        let feed = read(&format!(
            "<rss><channel><item><title>{long}</title></item></channel></rss>"
        ));
        assert_eq!(feed.items[0].title.chars().count(), 300);
    }

    #[test]
    fn a_document_nested_past_all_reason_stops_rather_than_growing() {
        let source = "<a>".repeat(10_000);
        let _ = parse(source.as_bytes());
    }

    #[test]
    fn a_publisher_with_a_year_of_archive_does_not_become_the_whole_application() {
        let mut source = String::from("<rss><channel><title>T</title>");
        for index in 0..500 {
            source.push_str("<item><title>Item ");
            source.push_str(&index.to_string());
            source.push_str("</title></item>");
        }
        source.push_str("</channel></rss>");
        assert_eq!(read(&source).items.len(), MAX_ITEMS);
    }

    #[test]
    fn an_attribute_is_read_whichever_quote_it_used() {
        assert_eq!(attribute(" href='x' rel=\"y\"", "href"), Some("x"));
        assert_eq!(attribute(" href='x' rel=\"y\"", "rel"), Some("y"));
        assert_eq!(attribute(" href='x'", "missing"), None);
        assert_eq!(attribute("", "href"), None);
    }

    #[test]
    fn only_the_five_entities_xml_defines_are_decoded_here() {
        assert_eq!(decode_entities("a &amp; b"), "a & b");
        assert_eq!(decode_entities("&lt;p&gt;"), "<p>");
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
        // Left for the HTML converter, which knows the full set.
        assert_eq!(decode_entities("&nbsp;"), "&nbsp;");
        assert_eq!(decode_entities("bare & ampersand"), "bare & ampersand");
    }

    #[test]
    fn an_item_with_nothing_in_it_is_not_a_row() {
        assert!(Item::default().is_empty());
        let feed = parse(b"<rss><channel><title>T</title><item></item></channel></rss>");
        assert_eq!(feed.expect("a feed").items.len(), 0);
    }

    #[test]
    fn an_entry_that_is_only_a_picture_still_reads_as_something() {
        // The shape a comic feed sends: one escaped <img> in the summary and
        // no prose at all. Stripping the tag left the article blank, which on
        // the panel is indistinguishable from a download that failed.
        let atom = br#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>A comic</title>
<link href="https://example.com/" rel="alternate"></link>
<entry><title>Forth</title>
<link href="https://example.com/1/" rel="alternate"></link>
<updated>2026-07-27T00:00:00Z</updated>
<summary type="html">&lt;img src="https://example.com/1.png" alt="NOTATION POLISH REVERSE" /&gt;</summary>
</entry></feed>"#;
        let feed = parse(atom).expect("an Atom feed");
        assert_eq!(feed.title, "A comic");
        let item = &feed.items[0];
        assert_eq!(item.title, "Forth");
        assert_eq!(item.body, "[NOTATION POLISH REVERSE]");
    }

    #[test]
    fn a_decorative_image_does_not_become_an_empty_pair_of_brackets() {
        let atom = br#"<feed xmlns="http://www.w3.org/2005/Atom"><title>T</title>
<entry><title>E</title><link href="https://example.com/1/" rel="alternate"></link>
<summary type="html">&lt;img src="px.gif" alt="" /&gt;Real words.</summary>
</entry></feed>"#;
        let feed = parse(atom).expect("an Atom feed");
        assert_eq!(feed.items[0].body, "Real words.");
    }

    #[test]
    fn a_feed_cut_off_mid_flight_keeps_every_item_that_arrived_whole() {
        // This is what the fetch budget's comment promises, so it is measured
        // rather than assumed: a body that stops in the middle of an item
        // keeps the items before it, and keeps them intact.
        let mut xml = String::from("<rss><channel><title>Long</title>");
        for number in 0..20 {
            let _ = write!(
                xml,
                "<item><title>Item {number}</title>\
                 <link>https://example.com/{number}</link>\
                 <description>Body of item {number}.</description></item>"
            );
        }
        xml.push_str("</channel></rss>");
        let whole = parse(xml.as_bytes()).expect("the whole feed");
        assert_eq!(whole.items.len(), 20);

        let cut = parse(&xml.as_bytes()[..xml.len() / 2]).expect("a cut feed still reads");
        assert!(
            (1..20).contains(&cut.items.len()),
            "expected some but not all, got {}",
            cut.items.len()
        );
        assert_eq!(cut.title, "Long", "the channel title survives the cut");
        for (index, item) in cut.items.iter().enumerate() {
            assert_eq!(item.title, format!("Item {index}"));
            assert_eq!(item.body, format!("Body of item {index}."));
            assert_eq!(item.link, format!("https://example.com/{index}"));
        }
    }

    #[test]
    fn half_a_json_feed_is_not_a_feed_at_all() {
        // The other half of the same promise, and the reason a cut answer is
        // reported as too large rather than as not a feed: there is no prefix
        // of a JSON document to recover, so nothing can be kept.
        let mut items = String::new();
        for number in 0..20 {
            if number > 0 {
                items.push(',');
            }
            let _ = write!(
                items,
                r#"{{"title":"Item {number}","url":"https://example.com/{number}","content_text":"Body {number}."}}"#
            );
        }
        let json = format!(
            r#"{{"version":"https://jsonfeed.org/version/1","title":"Long","items":[{items}]}}"#
        );
        assert_eq!(
            parse(json.as_bytes()).expect("the whole feed").items.len(),
            20
        );
        assert!(parse(&json.as_bytes()[..json.len() / 2]).is_none());
    }
    #[test]
    fn a_feed_past_the_limit_is_cut_after_the_last_item_that_fits() {
        let item = |number: usize| {
            format!(
                "<item><title>Issue {number}</title><description>{}</description></item>",
                "Words of the issue. ".repeat(40)
            )
        };
        let feed = format!(
            "<rss><channel><title>The Tide Letter</title>{}{}{}</channel></rss>",
            item(3),
            item(2),
            item(1)
        );
        // Room for the first two and part of the third.
        let limit = feed.find("Issue 1").unwrap() + 200;
        let cut = within(feed.clone().into_bytes(), limit, false).expect("an XML feed is cut");
        assert!(cut.len() <= limit);
        assert!(cut.ends_with(b"</item>"));
        let parsed = parse(&cut).expect("the cut feed is still a feed");
        let titles: Vec<_> = parsed
            .items
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        assert_eq!(titles, ["Issue 3", "Issue 2"]);
        assert_eq!(parsed.title, "The Tide Letter");
        // A feed that fits is handed back as it came.
        assert_eq!(
            within(feed.clone().into_bytes(), feed.len(), false),
            Some(feed.into_bytes())
        );
    }

    #[test]
    fn an_atom_feed_is_cut_at_its_entries_and_a_json_feed_is_not_cut_at_all() {
        let entry = "<entry><title>One</title><content>Body of the entry.</content></entry>";
        let atom = format!("<feed><title>A Journal</title>{entry}{entry}{entry}</feed>");
        let cut = within(atom.clone().into_bytes(), atom.len() - 10, false).unwrap();
        assert!(cut.ends_with(b"</entry>"));
        assert_eq!(parse(&cut).unwrap().items.len(), 2);
        let json = br#"  {"version":"https://jsonfeed.org/version/1.1","title":"J","items":[]}"#;
        assert_eq!(within(json.to_vec(), json.len() - 1, false), None);
    }

    #[test]
    fn a_first_item_longer_than_the_limit_still_gives_its_name() {
        let feed = format!(
            "<rss><channel><title>Long</title><item><title>The only issue</title>\
             <description>{}</description></item></channel></rss>",
            "Words. ".repeat(400)
        );
        let cut = within(feed.into_bytes(), 600, false).unwrap();
        assert_eq!(cut.len(), 600);
        assert_eq!(parse(&cut).unwrap().items[0].title, "The only issue");
    }

    #[test]
    fn the_dead_weight_of_an_item_is_dropped_before_the_cut_rather_than_after_it() {
        // One picture in every issue carries a json blob of presenter metadata
        // under `data-attrs`, and together those blobs were five sixths of a
        // nine megabyte feed. A cut that ran before the lightening
        // fell inside the first item, and the reader was handed a mangled
        // fragment instead of an article.
        let feed_with_picture = |picture: &str| {
            let issue = format!("<item><title>Issue</title><content:encoded><![CDATA[{picture}]]></content:encoded></item>");
            format!(
                "<rss><channel><title>Heavy</title>{}</channel></rss>",
                issue.repeat(3)
            )
        };
        let picture = format!(
            r#"<img src="/photo.jpg" data-attrs="{}" data-testid="x" srcset="/photo.jpg 2x"/>"#,
            "{&quot;huge&quot;:1}".repeat(64)
        );
        let feed = feed_with_picture(&picture);
        let expected = feed_with_picture(r#"<img src="/photo.jpg"/>"#);
        let limit = expected.len();
        let cut = within(feed.into_bytes(), limit, false).expect("a feed of three heavy issues");
        assert_eq!(cut, expected.as_bytes());
        let parsed = parse(&cut).expect("the cut still parses");
        assert_eq!(parsed.items.len(), 3);
    }

    #[test]
    fn lightening_preserves_text_comments_and_retained_attribute_values() {
        let keeps =
            r#"<img src="/p.jpg" alt = "A data-label='example' > B" title='Try srcset="x" here'"#;
        let prose = r#"<p>Write <code>&lt;img data-attrs="x"&gt;</code> in prose.</p><!-- <img data-attrs="comment"> -->"#;
        let feed = format!(
            r#"<rss><channel><item><title>T</title><content:encoded><![CDATA[<p>A picture: {keeps} data-attrs = "blob" SRCSET='/p.jpg 2x'></p>{prose}]]></content:encoded></item></channel></rss>"#
        );
        // A limit one byte short of the feed, so the lightening runs.
        let cut = within(feed.as_bytes().to_vec(), feed.len() - 1, false).unwrap();
        let parsed = parse(&cut).unwrap();
        assert_eq!(
            parsed.items[0].html,
            format!("<p>A picture: {keeps}></p>{prose}")
        );
    }

    #[test]
    fn a_dropped_attribute_whose_quote_never_closes_keeps_what_follows_it() {
        // A cut inside a value of an attribute that would be dropped leaves
        // the quote unterminated, and everything after it inside the value
        // with it. Dropping to the end would take the articles after the cut
        // with them, so the bytes stay.
        let feed: &[u8] = br#"<rss><channel><item><title>T</title><content:encoded><![CDATA[<img src="/p.jpg" data-attrs="no end in sight><p>after the open value</p>]]></content:encoded></item></channel></rss>"#;
        let cut = within(feed.to_vec(), feed.len() - 1, false).unwrap();
        let parsed = parse(&cut).expect("the kept bytes still parse");
        assert!(parsed.items[0].html.contains("after the open value"));
    }

    #[test]
    fn a_cut_that_lands_inside_an_item_stops_at_the_last_whole_one() {
        // The transport hands back an opening, and its last item can be the
        // beginning of one only. An item that parses with its title and
        // nothing else would read as an article it is not.
        let issue = |words: usize| {
            format!(
                "<item><title>Issue</title><content:encoded><![CDATA[<p>{}</p>]]></content:encoded></item>",
                "Words. ".repeat(words)
            )
        };
        let feed = format!(
            "<rss><channel><title>Cut</title>{}{}</channel></rss>",
            issue(40),
            issue(40)
        );
        let first = feed.find("<item>").unwrap();
        let second = feed[first + 1..].find("<item>").unwrap() + first + 1;
        // Lightened well under the limit, but cut in the middle of the
        // second item: what arrives is only the opening of the document.
        let cut = &feed[..second + issue(40).len() / 2];
        assert!(cut.len() < 1024);
        let kept =
            within(cut.as_bytes().to_vec(), 1024, true).expect("a cut feed with one whole item");
        assert!(kept.ends_with(b"</item>"));
        assert_eq!(parse(&kept).unwrap().items.len(), 1);
        // The same bytes, had the publisher ended them, are handed back as
        // they came.
        assert_eq!(
            within(cut.as_bytes().to_vec(), 1024, false).as_deref(),
            Some(cut.as_bytes())
        );
        // And a cut that leaves no whole item at all is nothing, not an
        // article that is only a name.
        let before_any_item = &feed[..first + 10];
        assert_eq!(
            within(before_any_item.as_bytes().to_vec(), 1024, true),
            None
        );
    }
}
