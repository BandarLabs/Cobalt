//! Finding the article inside a web page.
//!
//! A page fetched from a link on Hacker News is a web page before it is an
//! article. Ahead of the words sit a menu, a cookie notice, a search form and
//! a row of share buttons; behind them sit related stories, a newsletter
//! sign-up and a footer of legal links. Read wholesale, a typical news page
//! came out as seven pages of furniture in thirty-two before the first
//! sentence the owner had come for.
//!
//! Browsers solve this with a reader mode that scores every block on the page.
//! This is the small version of that idea, chosen because the markup already
//! says most of it: a page written in the last decade wraps its story in
//! `<article>` or `<main>`, and the furniture in `<nav>`, `<aside>`, `<footer>`
//! and `<form>`. So the cut is the marked region that holds the most
//! paragraphs, with the furniture inside it taken out. A page that marks
//! nothing is kept whole, with its furniture taken out, because furniture is
//! worse than the article but nothing is worse than both.

use crate::{attribute, element_name, skip_element};

/// Elements that are never the article, wherever they sit.
const FURNITURE: [&str; 10] = [
    "nav", "aside", "footer", "form", "button", "noscript", "dialog", "select", "template",
    "iframe",
];

/// Roles a page gives its furniture when it uses plain `div`s for everything.
///
/// A link dressed as a button is still a button: "New issue" or "Sign up" is
/// something to press in a browser, and in a reader it is a stray line.
const FURNITURE_ROLES: [&str; 11] = [
    "navigation",
    "complementary",
    "contentinfo",
    "banner",
    "search",
    "dialog",
    "button",
    "menu",
    "menubar",
    "toolbar",
    "tablist",
];

/// Words in a class or id that only ever name furniture.
///
/// Deliberately few. A page's class names are its own business and most say
/// nothing about meaning, but these three are spelled the same way on almost
/// every site that has them, and each one, left in, put a line of links or a
/// sign-up form at the top of the first page. "cookie" is not among them,
/// because a recipe is entitled to a class called `cookie-recipe`.
///
/// A "sticky header" is the title and status a page pins to the top of the
/// window as it scrolls, so it is the article's first lines said a second
/// time.
const FURNITURE_NAMES: [&str; 4] = ["breadcrumb", "newsletter", "skip-link", "sticky-header"];

/// Words in a class that hide an element from the eye and leave it for a
/// screen reader.
///
/// Pages label their regions this way for listeners ("Repository
/// navigation", "Reacted by" and forty names), and a reader that shows them
/// prints the labels of things that are no longer there. Compared with the
/// hyphens taken out, because each design system spells them its own way.
const UNSEEN_NAMES: [&str; 3] = ["sronly", "visuallyhidden", "screenreader"];

/// Words in a class that name the labels a page hangs around an article: its
/// menus, and the tags and categories it files the article under.
///
/// Matched as whole words of the class, split at spaces, hyphens and
/// underscores, so `nav` is found in `site-nav` and not in `canvas`. A name
/// alone still settles nothing. Pages also write these words on the element
/// that wraps everything, `nav-open` on a whole page being the usual one, so
/// a block named this way is taken out only when it holds no prose of its
/// own. See [`settle`].
///
/// Read from the class and never the id. An id is as often an anchor made
/// from a heading's words, and a chapter called "Navigation" or "Tags" would
/// lose its heading for being named after itself.
const SIGNPOST_NAMES: [&str; 6] = [
    "nav",
    "navbar",
    "navigation",
    "tags",
    "categories",
    "taxonomies",
];

/// The word in a class that names the discussion under an article.
///
/// Apart from [`SIGNPOST_NAMES`] because a discussion is prose, often more of
/// it than the article has, so what it holds cannot be what tells it from an
/// article. Where it stands does that. See [`settle`].
const DISCUSSION_NAME: &str = "comments";

/// The word in a link's address that makes a closing line an invitation to
/// subscribe. See [`is_sign_up`].
const SIGN_UP_ADDRESS: &str = "newsletter";

/// Elements that are complete in their opening tag and never have a closing
/// one.
///
/// They have to be known by name, because pages mostly write them without the
/// closing slash. A slider written `<input hidden>` was taken for the start of
/// a hidden block, its closing tag was looked for and never found, and the cut
/// ran from there to the end of the page: a page of 465 words opened as 63.
const VOID: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// The fewest links a list needs before it is read as a menu.
const MENU_LINKS: usize = 3;

/// The most words a link in a menu carries.
///
/// "Archive", "Today's picture" and "About us" are menu entries. A list whose
/// links read like titles of things, "How the tide tables were first
/// printed", is a reading list, and that is the article's.
const MENU_LINK_WORDS: usize = 4;

/// The fewest words in a paragraph above the headline that make it the
/// article's own.
///
/// A standfirst or an opening sentence placed above the title is prose. What
/// else sits above a headline on a page is a label, a date, a button or a line
/// of category links, all of them shorter than this.
const PROSE_WORDS: usize = 12;

/// The most marked regions weighed against each other.
///
/// An index page can carry a hundred teaser `<article>`s. Weighing each is a
/// walk over the page's tags, and the first few dozen are where the story is
/// on any page that has one.
const MAX_CANDIDATES: usize = 48;

/// What a tag's attributes say about it, apart from its name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Plain,
    /// Marked as the page's main content by its role or its microdata.
    Main,
    /// Marked as furniture by its role or by being hidden.
    Furniture,
    /// Named in its class as a menu or a row of tags. Only until [`settle`]
    /// has weighed the name against what the block holds.
    Signpost,
    /// Named in its class as the discussion under the article. Only until
    /// [`settle`] has looked at where it stands.
    Discussion,
}

struct Tag {
    start: usize,
    end: usize,
    name: String,
    closing: bool,
    self_closing: bool,
    mark: Mark,
}

/// The article in `html`, with the page around it and the furniture inside it
/// taken away.
///
/// The page's own style sheets are carried along ahead of the cut, because
/// the reader honours the parts of them that hide things, and a cut that lost
/// them would show every element the page had meant to keep out of sight.
#[must_use]
pub fn main_content(html: &str) -> String {
    let (mut tags, styles) = scan(html);
    let Settled {
        first_prose,
        discussions,
    } = settle(html, &mut tags);
    let (from, to, whole) = match best_region(&tags, &discussions) {
        Some((first, last)) => (first, last, false),
        None => (0, tags.len(), true),
    };
    let end = if whole {
        html.len()
    } else {
        tags.get(to).map_or(html.len(), |tag| tag.end)
    };
    let last = if whole {
        tags.len()
    } else {
        to.saturating_add(1).min(tags.len())
    };
    // The headline, when what sits above it is not prose, is where the
    // article starts. A page's own title bar, a status label and a row of
    // category links all live there, inside the region the page marked.
    let headline = headline(html, &tags, from, last);
    let title = (from..last)
        .find(|&index| !tags[index].closing && tags[index].name == "h1")
        .map(|open| {
            let close = closing_of(&tags, open).map_or(last, |close| close.min(last));
            plain(&text_between(html, &tags, open, close))
        })
        .filter(|title| !title.is_empty());
    let from = headline.unwrap_or(from);
    let start = match headline {
        Some(index) => tags[index].start,
        None if whole => 0,
        None => tags[from].start,
    };
    let mut out = String::with_capacity(end - start + 256);
    for (style_start, style_end) in &styles {
        if *style_end <= start || *style_start >= end {
            out.push_str(&html[*style_start..*style_end]);
        }
    }
    let mut cursor = start;
    let mut index = from;
    while index < last {
        let tag = &tags[index];
        if tag.start < cursor {
            index += 1;
            continue;
        }
        let strip = !tag.closing
            && (tag.mark == Mark::Furniture
                || FURNITURE.contains(&tag.name.as_str())
                || (whole && tag.name == "header")
                || is_menu(
                    html,
                    &tags,
                    index,
                    first_prose.is_some_and(|prose| prose < index),
                )
                || is_sign_up(html, &tags, index, last));
        if strip {
            out.push_str(&html[cursor..tag.start]);
            let close = if tag.self_closing {
                index
            } else {
                closing_of(&tags, index).unwrap_or(last.saturating_sub(1))
            };
            cursor = tags.get(close).map_or(end, |tag| tag.end).min(end);
            index = close + 1;
            continue;
        }
        if !tag.closing && tag.name == "img" {
            let markup = &html[tag.start..tag.end];
            let rewritten = fitted_image(markup).or_else(|| lazy_image(markup));
            let rewritten = if says_again(html, &tags, index, title.as_deref()) {
                Some(undescribed(rewritten.as_deref().unwrap_or(markup)))
            } else {
                rewritten
            };
            if let Some(rewritten) = rewritten {
                out.push_str(&html[cursor..tag.start]);
                out.push_str(&rewritten);
                cursor = tag.end;
            }
        }
        index += 1;
    }
    if cursor < end {
        out.push_str(&html[cursor..end]);
    }
    out
}

/// The online reader and offline saver must agree on which objects
/// represent static figures. Never fetch a generic embedded document.
#[must_use]
pub fn picture_source<'a>(name: &str, inside: &'a str) -> Option<&'a str> {
    match name {
        "img" => attribute(inside, "src"),
        "object" if attribute(inside, "type")?.eq_ignore_ascii_case("image/svg+xml") => {
            attribute(inside, "data")
        }
        _ => None,
    }
}

/// The address of every picture the markup shows, in the order it shows them,
/// spelled the way the reader will ask for them.
///
/// A scan of the tags rather than a parse of the document, because this is
/// asked when an article is being put away for later and the parse is paid
/// again when it is read. The reader takes the `src` of an `<img>` with its
/// entities decoded, and so does this.
#[must_use]
pub fn picture_sources(html: &str) -> Vec<String> {
    let (tags, _) = scan(html);
    tags.iter()
        .filter(|tag| !tag.closing && matches!(tag.name.as_str(), "img" | "object"))
        .filter_map(|tag| {
            let inside = &html[tag.start + 1..tag.end - 1];
            picture_source(&tag.name, inside)
                .filter(|source| !source.is_empty())
                .map(crate::decode_entities)
        })
        .collect()
}

/// Every tag in the page, and where its style sheets are.
///
/// The insides of scripts and style sheets are stepped over rather than read
/// as markup: a script that builds `"<article>"` in a string is not an
/// article, and a scanner that thought so would cut the page at the wrong
/// place.
fn scan(html: &str) -> (Vec<Tag>, Vec<(usize, usize)>) {
    let mut tags = Vec::new();
    let mut styles = Vec::new();
    let mut at = 0;
    while let Some(offset) = html[at..].find('<') {
        let start = at + offset;
        let tail = &html[start..];
        if let Some(rest) = tail.strip_prefix("<!--") {
            at = rest
                .find("-->")
                .map_or(html.len(), |close| start + 4 + close + 3);
            continue;
        }
        if let Some(rest) = tail.strip_prefix("<![CDATA[") {
            at = rest
                .find("]]>")
                .map_or(html.len(), |close| start + 9 + close + 3);
            continue;
        }
        let Some(close) = tail.find('>') else {
            break;
        };
        let inside = &tail[1..close];
        let end = start + close + 1;
        let name = element_name(inside);
        let closing = inside.starts_with('/');
        if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            at = end;
            continue;
        }
        if !closing && (name == "script" || name == "style") {
            let after = skip_element(&html[end..], &name);
            let after_at = html.len() - after.len();
            if name == "style" {
                styles.push((start, after_at));
            }
            at = after_at;
            continue;
        }
        let role = attribute(inside, "role").map(str::to_ascii_lowercase);
        let main = role.as_deref() == Some("main")
            || attribute(inside, "itemprop").is_some_and(|prop| prop == "articleBody");
        // A region the page itself calls its article is not furniture for a
        // word in its class. A large newsletter platform classes every post
        // `newsletter-post`, and with that word taken at face value each of
        // its articles was cut to nothing while the comments under it stayed.
        let region = main || name == "article" || name == "main";
        let class = attribute(inside, "class").map(str::to_ascii_lowercase);
        let furniture = role
            .as_deref()
            .is_some_and(|role| FURNITURE_ROLES.contains(&role))
            || attribute(inside, "aria-hidden").is_some_and(|value| value == "true")
            || (!region
                && class
                    .as_deref()
                    .is_some_and(|value| FURNITURE_NAMES.iter().any(|word| value.contains(word))))
            || (!region
                && attribute(inside, "id").is_some_and(|value| {
                    let value = value.to_ascii_lowercase();
                    FURNITURE_NAMES.iter().any(|word| value.contains(word))
                }))
            || has_bare_attribute(inside, "hidden")
            || attribute(inside, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("button"))
            || class.as_deref().is_some_and(|value| {
                let value = value.replace(['-', '_'], "");
                UNSEEN_NAMES.iter().any(|word| value.contains(word))
            });
        // The elements a whole page hangs from are never a block beside the
        // article, whatever state a script has written into their class.
        let named = !region && name != "html" && name != "body";
        let mark = if furniture {
            Mark::Furniture
        } else if main {
            Mark::Main
        } else if named && !closing {
            named_as(class.as_deref().unwrap_or_default())
        } else {
            Mark::Plain
        };
        tags.push(Tag {
            start,
            end,
            self_closing: inside.ends_with('/') || VOID.contains(&name.as_str()),
            name,
            closing,
            mark,
        });
        at = end;
    }
    (tags, styles)
}

/// The first top-level heading between `from` and `last`, when nothing above
/// it is prose.
///
/// Only an `<h1>`, because a page has one title and many section headings,
/// and starting at a section heading would lose the story's opening.
fn headline(html: &str, tags: &[Tag], from: usize, last: usize) -> Option<usize> {
    let title = (from..last).find(|&index| !tags[index].closing && tags[index].name == "h1")?;
    // Nothing to read above it means nothing to take away, and the cut keeps
    // the region's own opening tag.
    if words_between(html, tags, from, title) == 0 && !has_picture(tags, from, title) {
        return None;
    }
    let prose_above = (from..title)
        .filter(|&index| !tags[index].closing && tags[index].name == "p")
        .any(|open| {
            let close = closing_of(tags, open).map_or(title, |close| close.min(title));
            words_between(html, tags, open, close) >= PROSE_WORDS
        });
    (!prose_above).then_some(title)
}

/// Whether the element opening at `open` is a menu: at least [`MENU_LINKS`]
/// short links and nothing else to read.
///
/// Pages that do not mark their menus with `<nav>` still write them the same
/// way, as a list or a row of links of a word or two each. Read in order they
/// are a column of "Archive", "Search", "About" above the article, or a row of
/// tags with no spaces between them. A word or two ahead of the first link is
/// the row's own label ("Labels", "Tags") and goes with it. A paragraph is
/// never a menu, because a sentence may well be mostly links.
///
/// `after_prose` says the article has begun above this element. There, a
/// label set as a heading over even one short link is a signpost to another
/// page, "Related topics" over a single topic, and is read as a menu however
/// few links it has. Above the prose the same shape is the article's own
/// short title over its author's name, so there the count still decides.
fn is_menu(html: &str, tags: &[Tag], open: usize, after_prose: bool) -> bool {
    let tag = &tags[open];
    if tag.closing
        || tag.self_closing
        || !matches!(tag.name.as_str(), "ul" | "ol" | "div" | "span" | "section")
    {
        return false;
    }
    let name = tag.name.as_str();
    let mut depth = 1_usize;
    let mut links = 0;
    let mut label_words = 0;
    let mut in_heading = false;
    let mut headed = true;
    let mut index = open;
    loop {
        let tag = &tags[index];
        if matches!(tag.name.as_str(), "h2" | "h3" | "h4" | "h5" | "h6") {
            in_heading = !tag.closing;
        }
        if index > open && tag.name == name && !tag.self_closing {
            if tag.closing {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            } else {
                depth += 1;
            }
        }
        if !tag.closing && tag.name == "img" {
            // A row of linked pictures is a gallery, not a menu.
            return false;
        }
        if !tag.closing && tag.mark == Mark::Furniture && !tag.self_closing {
            // A tooltip or a hidden label is taken out on its own, so its
            // words do not count against the row it sits in.
            let Some(close) = closing_of(tags, index) else {
                return false;
            };
            index = close + 1;
            if index >= tags.len() {
                break;
            }
            continue;
        }
        if !tag.closing && tag.name == "a" {
            let Some(close) = closing_of(tags, index) else {
                return false;
            };
            let words = words_between(html, tags, index, close);
            if words == 0 || words > MENU_LINK_WORDS || has_picture(tags, index, close) {
                return false;
            }
            links += 1;
            index = close;
        } else {
            let text_end = tags.get(index + 1).map_or(html.len(), |next| next.start);
            let text = &html[tag.end..text_end.max(tag.end)];
            if text.chars().any(char::is_alphanumeric) {
                // Text outside every link is something to read, unless it is
                // a short label ahead of the first one.
                label_words += text.split_whitespace().count();
                headed &= in_heading;
                if links > 0 || label_words > 2 {
                    return false;
                }
            }
        }
        index += 1;
        if index >= tags.len() {
            break;
        }
    }
    links >= MENU_LINKS || (after_prose && links > 0 && label_words > 0 && headed)
}

/// What a class says a block is, before its contents have been looked at.
fn named_as(class: &str) -> Mark {
    let mut mark = Mark::Plain;
    for word in class.split(|c: char| c.is_whitespace() || c == '-' || c == '_') {
        if word == DISCUSSION_NAME {
            return Mark::Discussion;
        }
        if SIGNPOST_NAMES.contains(&word) {
            mark = Mark::Signpost;
        }
    }
    mark
}

/// What [`settle`] found out about the page on its way through it.
struct Settled {
    /// The first paragraph of prose on the page, which is where its article
    /// has begun at the latest.
    first_prose: Option<usize>,
    /// The first and last tag of each discussion that was taken for one.
    discussions: Vec<(usize, usize)>,
}

/// Decides which of the blocks a page names as menus, tags or comments are
/// furniture, and marks them so.
///
/// A name is a claim, and the same words are written on wrappers that hold
/// the whole page: `nav-open` while a menu is showing, `has-comments` on a
/// post that has some. Believing every name would cut such a page to nothing,
/// and nothing is the one result worse than furniture. So each claim is
/// checked against something a wrapper cannot also be.
///
/// A menu or a row of tags holds links and labels and no prose, so a block
/// named as one is furniture when the words in it outside any link come to
/// less than a sentence. A block named as comments that is that small is a
/// link to the discussion or a count of it, and goes the same way.
///
/// A discussion with replies in it is prose, so it is known by where it
/// stands instead: under the article, which means after the page's first
/// paragraph of prose, and never around the page's title. A wrapper named for
/// its comments stands above that paragraph or holds that title.
fn settle(html: &str, tags: &mut [Tag]) -> Settled {
    let small: Vec<usize> = (0..tags.len())
        .filter(|&open| {
            let tag = &tags[open];
            matches!(tag.mark, Mark::Signpost | Mark::Discussion)
                && !tag.self_closing
                && closing_of(tags, open)
                    .is_some_and(|close| loose_words(html, tags, open, close) < PROSE_WORDS)
        })
        .collect();
    for open in small {
        tags[open].mark = Mark::Furniture;
    }
    let first_prose = prose_from(html, tags, 0, tags.len());
    let mut discussions = Vec::new();
    for open in 0..tags.len() {
        match tags[open].mark {
            Mark::Discussion => {}
            Mark::Signpost => {
                tags[open].mark = Mark::Plain;
                continue;
            }
            _ => continue,
        }
        let close = closing_of(tags, open).filter(|&close| {
            !tags[open].self_closing
                && first_prose.is_some_and(|prose| prose < open)
                && !tags[open..close]
                    .iter()
                    .any(|tag| !tag.closing && tag.name == "h1")
        });
        if let Some(close) = close {
            tags[open].mark = Mark::Furniture;
            discussions.push((open, close));
        } else {
            tags[open].mark = Mark::Plain;
        }
    }
    Settled {
        first_prose,
        discussions,
    }
}

/// The number of words between two tags that are not inside a link, counted
/// no further than is needed to call them prose.
///
/// The words of a link are what a menu is made of, so they say nothing about
/// whether a block is one. What stands outside every link is either a label
/// or something to read.
fn loose_words(html: &str, tags: &[Tag], from: usize, to: usize) -> usize {
    let to = to.min(tags.len());
    let mut words = 0;
    let mut index = from;
    while index < to && words < PROSE_WORDS {
        let tag = &tags[index];
        let passed_over = index > from
            && !tag.closing
            && !tag.self_closing
            && (tag.name == "a" || tag.mark == Mark::Furniture);
        if passed_over {
            index = closing_of(tags, index).map_or(to, |close| close.max(index + 1));
            continue;
        }
        let text_end = tags.get(index + 1).map_or(html.len(), |next| next.start);
        words += html[tag.end..text_end.max(tag.end)]
            .split_whitespace()
            .count();
        index += 1;
    }
    words
}

/// The first paragraph of prose between two tags that is not inside
/// furniture.
fn prose_from(html: &str, tags: &[Tag], from: usize, to: usize) -> Option<usize> {
    let to = to.min(tags.len());
    let mut index = from;
    while index < to {
        let tag = &tags[index];
        if !tag.closing && !tag.self_closing {
            if tag.mark == Mark::Furniture || FURNITURE.contains(&tag.name.as_str()) {
                index = closing_of(tags, index).map_or(to, |close| close + 1);
                continue;
            }
            if tag.name == "p"
                && words_between(html, tags, index, paragraph_end(tags, index, to)) >= PROSE_WORDS
            {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

/// Where the paragraph opening at `open` stops: at its closing tag, or at the
/// next paragraph when it was never closed, which pages written by hand
/// leave out as often as not.
fn paragraph_end(tags: &[Tag], open: usize, to: usize) -> usize {
    (open + 1..to.min(tags.len()))
        .find(|&index| tags[index].name == "p")
        .unwrap_or(to)
}

/// Whether the paragraph opening at `open` is an invitation to subscribe that
/// closes the article.
///
/// News pages end their stories with a line that begins "Sign up for our
/// newsletter" and is written as one more paragraph of the story, with
/// nothing in its markup to tell it apart. Three things together do: it
/// opens with a link whose address names a newsletter, most of its words are
/// links, and no prose follows it. A sentence in the middle of an article
/// that cites a newsletter fails the last of these and is kept.
fn is_sign_up(html: &str, tags: &[Tag], open: usize, last: usize) -> bool {
    let tag = &tags[open];
    if tag.closing || tag.name != "p" {
        return false;
    }
    let invites = tags.get(open + 1).is_some_and(|link| {
        !link.closing
            && link.name == "a"
            && html[tag.end..link.start].trim().is_empty()
            && attribute(&html[link.start + 1..link.end - 1], "href")
                .is_some_and(|address| address.to_ascii_lowercase().contains(SIGN_UP_ADDRESS))
    });
    if !invites {
        return false;
    }
    let end = paragraph_end(tags, open, last);
    let mut linked = 0;
    let mut index = open + 1;
    while index < end {
        if !tags[index].closing && tags[index].name == "a" {
            let close = closing_of(tags, index).map_or(end, |close| close.min(end));
            linked += words_between(html, tags, index, close);
            index = close.max(index + 1);
        } else {
            index += 1;
        }
    }
    linked * 2 > words_between(html, tags, open, end) && prose_from(html, tags, end, last).is_none()
}

/// Whether the picture at `index` is described in words the page has already
/// written: its headline, or the text directly beside the picture.
///
/// A description stands in for a picture until the picture arrives, and for
/// good when it cannot be drawn. A lead picture described by the article's
/// title, or an author's portrait described by the name printed next to it,
/// then says the same line twice running at the top of the first page.
fn says_again(html: &str, tags: &[Tag], index: usize, title: Option<&str>) -> bool {
    let tag = &tags[index];
    let Some(described) = attribute(&html[tag.start + 1..tag.end - 1], "alt")
        .map(plain)
        .filter(|described| !described.is_empty())
    else {
        return false;
    };
    let before = index
        .checked_sub(1)
        .map_or("", |previous| &html[tags[previous].end..tag.start]);
    let after = tags
        .get(index + 1)
        .map_or("", |next| &html[tag.end..next.start.max(tag.end)]);
    title == Some(described.as_str()) || plain(before) == described || plain(after) == described
}

/// A picture's tag written again with nothing said about what it shows.
///
/// A tag that names no picture is left out altogether, because without a
/// description there is nothing left of it to show.
fn undescribed(markup: &str) -> String {
    markup
        .strip_prefix('<')
        .and_then(|markup| markup.strip_suffix('>'))
        .and_then(|inside| attribute(inside, "src"))
        .filter(|source| !source.is_empty())
        .map_or_else(String::new, |source| {
            format!("<img src=\"{}\" alt=\"\">", source.replace('"', "&quot;"))
        })
}

/// Text reduced to its letters and digits in lower case, with one space
/// between words, so that the same words compare equal however they were
/// spaced, cased and punctuated.
fn plain(text: &str) -> String {
    crate::decode_entities(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text between two tags, with the tags themselves left out.
fn text_between(html: &str, tags: &[Tag], from: usize, to: usize) -> String {
    let mut text = String::new();
    for index in from..to.min(tags.len()) {
        let run_end = tags.get(index + 1).map_or(html.len(), |next| next.start);
        text.push_str(&html[tags[index].end..run_end.max(tags[index].end)]);
        text.push(' ');
    }
    text
}

/// Whether a picture sits between two tags.
fn has_picture(tags: &[Tag], from: usize, to: usize) -> bool {
    tags[from..to.min(tags.len())]
        .iter()
        .any(|tag| !tag.closing && tag.name == "img")
}

/// The number of words of text between two tags that a reader would see.
///
/// The words of a hidden label inside a link do not make it a long link.
fn words_between(html: &str, tags: &[Tag], from: usize, to: usize) -> usize {
    let to = to.min(tags.len());
    let mut words = 0;
    let mut index = from;
    while index < to {
        let tag = &tags[index];
        if index > from && !tag.closing && !tag.self_closing && tag.mark == Mark::Furniture {
            index = closing_of(tags, index).map_or(to, |close| close.max(index + 1));
            continue;
        }
        let text_end = tags.get(index + 1).map_or(html.len(), |next| next.start);
        words += html[tag.end..text_end.max(tag.end)]
            .split_whitespace()
            .count();
        index += 1;
    }
    words
}

/// Whether a tag carries an attribute written with no value, such as
/// `hidden`.
fn has_bare_attribute(inside: &str, wanted: &str) -> bool {
    inside
        .split(|c: char| c.is_whitespace() || c == '/')
        .skip(1)
        .any(|word| word.eq_ignore_ascii_case(wanted))
}

/// The tag that closes the one at `open`, counting nested ones of its name.
fn closing_of(tags: &[Tag], open: usize) -> Option<usize> {
    let name = tags[open].name.as_str();
    let mut depth = 0_usize;
    for (index, tag) in tags.iter().enumerate().skip(open) {
        if tag.name != name || tag.self_closing {
            continue;
        }
        if tag.closing {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        } else {
            depth += 1;
        }
    }
    None
}

/// The first and last tag of the marked region holding the most paragraphs.
///
/// Paragraphs are counted rather than characters because counting them is a
/// tag comparison, and the regions that win on characters and lose on
/// paragraphs are a page's comments and its legal small print.
///
/// When one region sits inside another and holds nearly all of its
/// paragraphs, the inner one is the article and the outer one is the article
/// plus whatever the page hung around it, so the inner one wins.
///
/// The paragraphs of a discussion are not counted for anybody, and a reply
/// marked as an `<article>` of its own is not weighed at all. A post with
/// forty replies under it has more of their paragraphs than its own, and
/// counted, they made the region holding both the winner: an article of 750
/// words opened as 2054, most of them other people's.
fn best_region(tags: &[Tag], discussions: &[(usize, usize)]) -> Option<(usize, usize)> {
    let mut discussed = vec![false; tags.len()];
    for (open, close) in discussions {
        discussed[*open..=*close].fill(true);
    }
    let mut paragraphs = Vec::with_capacity(tags.len() + 1);
    let mut count = 0_usize;
    paragraphs.push(0);
    for (tag, discussed) in tags.iter().zip(&discussed) {
        if !tag.closing && tag.name == "p" && !discussed {
            count += 1;
        }
        paragraphs.push(count);
    }
    let candidates: Vec<(usize, usize, usize)> = tags
        .iter()
        .enumerate()
        .filter(|(open, tag)| {
            !tag.closing
                && !discussed[*open]
                && (tag.name == "article" || tag.name == "main" || tag.mark == Mark::Main)
        })
        .take(MAX_CANDIDATES)
        .map(|(open, _)| {
            // A region whose closing tag never arrived runs to the end of
            // what did, which is past the last tag.
            let close = closing_of(tags, open).unwrap_or(tags.len());
            (
                open,
                close,
                paragraphs[(close + 1).min(tags.len())] - paragraphs[open],
            )
        })
        .collect();
    let mut best = *candidates.iter().max_by(|a, b| {
        a.2.cmp(&b.2)
            // Equal counts favour the earlier region, which is the story
            // rather than the teaser for the next one.
            .then(b.0.cmp(&a.0))
    })?;
    if best.2 == 0 {
        return None;
    }
    loop {
        let inner = candidates
            .iter()
            .filter(|(open, close, score)| {
                *open > best.0 && *close <= best.1 && score * 4 >= best.2 * 3
            })
            .min_by_key(|(open, close, _)| close - open)
            .copied();
        match inner {
            Some(inner) => best = inner,
            None => return Some((best.0, best.1)),
        }
    }
}

/// An image that names its picture only in a lazy-loading attribute, written
/// so the reader can find it.
///
/// Pages that load pictures as they scroll into view put a blank placeholder
/// in `src` and the real address in `data-src`. Nothing on this device scrolls,
/// so without this every such picture was the placeholder.
fn lazy_image(tag: &str) -> Option<String> {
    let inside = tag.strip_prefix('<')?.strip_suffix('>')?;
    let source = attribute(inside, "src").unwrap_or_default();
    if !source.is_empty() && !source.starts_with("data:") {
        return None;
    }
    let real = ["data-src", "data-lazy-src", "data-original"]
        .iter()
        .find_map(|name| attribute(inside, name))
        .filter(|real| !real.is_empty() && !real.starts_with("data:"))?;
    let alt = attribute(inside, "alt").unwrap_or_default();
    Some(format!(
        "<img src=\"{}\" alt=\"{}\">",
        real.replace('"', "&quot;"),
        alt.replace('"', "&quot;")
    ))
}

/// The widest picture worth asking a site for, in pixels.
///
/// A picture in an article is fitted to eighty millimetres of panel, which is
/// 945 pixels at the 300 pixels to the inch of the sharpest Kobo. Anything
/// wider is thrown away in the fitting, after it has been carried over the
/// radio and counted against the ceiling on one picture.
const PICTURE_WIDTH: u32 = 1024;

/// An image offered at several widths, written to ask for the one this
/// device can use.
///
/// A page names one picture in `src` and its other sizes in `srcset`, and the
/// one in `src` is often the largest: NASA's lead photographs are 1440 pixels
/// and 600 kilobytes there, over the ceiling on one picture, and were left out
/// while a 1024 pixel copy a little over half the size was on offer beside
/// them. The widest copy no wider than [`PICTURE_WIDTH`] is taken, or the
/// narrowest if every copy is wider. A `src` whose width is not known is left
/// alone: nothing says a smaller copy is smaller than it.
fn fitted_image(tag: &str) -> Option<String> {
    let inside = tag.strip_prefix('<')?.strip_suffix('>')?;
    let offered = attribute(inside, "srcset")
        .or_else(|| attribute(inside, "data-srcset"))
        .map(srcset_widths)?;
    let (chosen, width) = offered
        .iter()
        .filter(|(_, width)| *width <= PICTURE_WIDTH)
        .max_by_key(|(_, width)| *width)
        .or_else(|| offered.iter().min_by_key(|(_, width)| *width))?;
    let source = ["src", "data-src", "data-lazy-src", "data-original"]
        .iter()
        .find_map(|name| attribute(inside, name))
        .filter(|source| !source.is_empty() && !source.starts_with("data:"));
    if let Some(source) = source {
        let known = offered
            .iter()
            .find(|(url, _)| *url == source)
            .map(|(_, width)| *width)
            .or_else(|| attribute(inside, "width").and_then(|width| width.parse().ok()));
        if known.is_none_or(|known| known <= *width) {
            return None;
        }
    }
    let alt = attribute(inside, "alt").unwrap_or_default();
    Some(format!(
        "<img src=\"{}\" alt=\"{}\">",
        chosen.replace('"', "&quot;"),
        alt.replace('"', "&quot;")
    ))
}

/// The copies a `srcset` offers with their widths in pixels. Copies given
/// by density rather than width say nothing about their size and are left
/// out.
///
/// A candidate's address runs to the next whitespace, as the HTML standard
/// reads it, and only then do commas separate candidates: an image service's
/// address such as `.../c_scale,w_1024/photo.jpg` carries commas of its own,
/// and splitting the whole attribute on them asked for half an address.
fn srcset_widths(set: &str) -> Vec<(&str, u32)> {
    let mut offered = Vec::new();
    let mut rest = set;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return offered;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (address, after) = rest.split_at(end);
        // An address that ends in a comma has no descriptors, and that comma
        // ends the candidate.
        if address.ends_with(',') {
            rest = after;
            continue;
        }
        let descriptors_end = after.find(',').unwrap_or(after.len());
        let (descriptors, after) = after.split_at(descriptors_end);
        rest = after;
        let width = descriptors
            .split_whitespace()
            .find_map(|descriptor| descriptor.strip_suffix('w')?.parse().ok());
        if let Some(width) = width {
            offered.push((address, width));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_offered_at_several_widths_is_asked_for_at_one_the_panel_can_use() {
        let lead = "<article><h1>Pecans</h1><p>The fields around Albany.</p>\
            <img width=\"1440\" height=\"1199\" src=\"https://a.test/p.jpg?w=1440&amp;h=1199\" \
            alt=\"Fields\" srcset=\"https://a.test/p.jpg?w=1440&amp;h=1199 1440w, \
            https://a.test/p.jpg?w=150&amp;h=150 150w, https://a.test/p.jpg?w=768&amp;h=1199 768w, \
            https://a.test/p.jpg?w=1024&amp;h=853 1024w\"></article>";
        let cut = main_content(lead);
        assert_eq!(
            picture_sources(&cut),
            ["https://a.test/p.jpg?w=1024&h=853"],
            "{cut}"
        );
        assert!(cut.contains("alt=\"Fields\""), "{cut}");

        // Only srcset names the picture: one copy is still asked for.
        let only = "<article><p>Delta.</p><img alt=\"Delta\" \
            srcset=\"https://a.test/d.jpg?w=50 50w, https://a.test/d.jpg?w=600 600w, \
            https://a.test/d.jpg?w=2048 2048w\"></article>";
        assert_eq!(
            picture_sources(&main_content(only)),
            ["https://a.test/d.jpg?w=600"]
        );

        // A picture already narrow enough, or of no known width, is left be.
        for kept in [
            "<img src=\"https://a.test/s.jpg\" srcset=\"https://a.test/s.jpg 300w, https://a.test/l.jpg 900w\">",
            "<img src=\"https://a.test/u.jpg\" srcset=\"https://a.test/m.jpg 900w\">",
            "<img src=\"https://a.test/x.jpg\" srcset=\"https://a.test/x2.jpg 2x\">",
        ] {
            let page = format!("<article><p>Words.</p>{kept}</article>");
            let source = attribute(&kept[1..kept.len() - 1], "src").unwrap_or_default();
            assert_eq!(picture_sources(&main_content(&page)), [source], "{kept}");
        }
    }

    #[test]
    fn an_address_with_commas_in_it_is_read_whole() {
        assert_eq!(
            srcset_widths(
                "https://img.test/c_scale,w_480/p.jpg 480w, \
                 https://img.test/c_scale,w_1024/p.jpg 1024w,https://img.test/x.jpg 2x, \
                 https://img.test/bare.jpg, https://img.test/c_fill,w_2000/p.jpg 2000w"
            ),
            [
                ("https://img.test/c_scale,w_480/p.jpg", 480),
                ("https://img.test/c_scale,w_1024/p.jpg", 1024),
                ("https://img.test/c_fill,w_2000/p.jpg", 2000),
            ]
        );
        let page = "<article><p>Words.</p><img width=\"2000\" \
            src=\"https://img.test/c_fill,w_2000/p.jpg\" srcset=\"\
            https://img.test/c_scale,w_1024/p.jpg 1024w, https://img.test/c_fill,w_2000/p.jpg 2000w\">\
            </article>";
        assert_eq!(
            picture_sources(&main_content(page)),
            ["https://img.test/c_scale,w_1024/p.jpg"]
        );
    }

    #[test]
    fn the_article_is_kept_and_the_menus_and_footer_around_it_are_not() {
        let page = "<html><body><nav><a href=/>Home</a><a href=/news>News</a></nav>\
            <header><h1>Site name</h1></header>\
            <article><h1>The story</h1><p>First.</p><p>Second.</p></article>\
            <footer><p>Copyright</p><p>Privacy</p><p>Terms</p></footer></body></html>";
        let cut = main_content(page);
        assert!(cut.contains("The story"));
        assert!(cut.contains("Second."));
        assert!(!cut.contains("Home"));
        assert!(!cut.contains("Site name"));
        assert!(!cut.contains("Copyright"));
    }

    #[test]
    fn an_article_classed_as_a_newsletter_post_is_still_the_article() {
        let page = "<body><div role=\"main\">\
            <article class=\"typography newsletter-post post\"><h1>The issue</h1>\
            <div class=\"available-content\"><p>First.</p><p>Second.</p><p>Third.</p></div>\
            <div class=\"newsletter-signup\"><p>Get the next one by email.</p></div></article>\
            <div class=\"comments\"><p>A reply.</p></div></div></body>";
        let cut = main_content(page);
        assert!(cut.contains("The issue"));
        assert!(cut.contains("Third."));
        assert!(!cut.contains("Get the next one"), "the sign-up was kept");
        assert!(!cut.contains("A reply."), "the comments were kept");
    }

    #[test]
    fn share_buttons_and_forms_inside_the_article_are_taken_out() {
        let page = "<article><p>Words.</p><button>Share</button>\
            <form><label>Email</label><input></form><aside><p>Related</p></aside>\
            <p>More words.</p></article>";
        let cut = main_content(page);
        assert!(cut.contains("Words."));
        assert!(cut.contains("More words."));
        assert!(!cut.contains("Share"));
        assert!(!cut.contains("Email"));
        assert!(!cut.contains("Related"));
    }

    #[test]
    fn the_region_with_the_story_beats_a_teaser_for_the_next_one() {
        let page = "<article><p>Teaser.</p></article>\
            <main><article><h1>Story</h1><p>One.</p><p>Two.</p><p>Three.</p></article>\
            <section><p>A comment.</p></section></main>";
        let cut = main_content(page);
        assert!(cut.starts_with("<article><h1>Story"));
        assert!(!cut.contains("Teaser."));
        assert!(!cut.contains("A comment."));
    }

    #[test]
    fn a_page_that_marks_nothing_is_kept_whole_without_its_furniture() {
        let page = "<body><header>Masthead</header><div><p>Only words.</p></div>\
            <div role=\"navigation\">Links</div><footer>Legal</footer></body>";
        let cut = main_content(page);
        assert!(cut.contains("Only words."));
        assert!(!cut.contains("Masthead"));
        assert!(!cut.contains("Links"));
        assert!(!cut.contains("Legal"));
    }

    #[test]
    fn a_main_region_marked_only_by_its_role_is_found() {
        let page = "<div class=menu><p>Menu</p></div>\
            <div role=\"main\"><div><p>Inside.</p></div><p>Also inside.</p></div>\
            <div><p>After.</p></div>";
        let cut = main_content(page);
        assert!(cut.contains("Inside."));
        assert!(cut.contains("Also inside."));
        assert!(!cut.contains("After."));
        assert!(!cut.contains("Menu"));
    }

    #[test]
    fn markup_written_inside_a_script_is_not_mistaken_for_the_article() {
        let page = "<script>var a = '<article><p>Fake</p></article>';</script>\
            <article><p>Real.</p></article>";
        let cut = main_content(page);
        assert!(cut.contains("Real."));
        assert!(!cut.contains("Fake"));
    }

    #[test]
    fn a_page_cut_off_before_its_closing_tag_keeps_what_arrived() {
        let cut = main_content("<nav>Menu</nav><article><p>Half of a sto");
        assert!(cut.contains("Half of a sto"));
        assert!(!cut.contains("Menu"));
    }

    #[test]
    fn the_page_style_sheets_travel_with_the_cut() {
        let page = "<head><style>.hide{display:none}</style></head>\
            <body><article><p class=hide>Hidden.</p><p>Shown.</p></article></body>";
        let cut = main_content(page);
        assert!(cut.starts_with("<style>.hide{display:none}</style><article>"));
    }

    #[test]
    fn a_lazily_loaded_picture_is_given_its_real_address() {
        let page = "<article><p>Look.</p>\
            <img src=\"data:image/gif;base64,R0l\" data-src=\"/a.png\" alt=\"A chart\"></article>";
        let cut = main_content(page);
        assert!(cut.contains("<img src=\"/a.png\" alt=\"A chart\">"));
    }

    #[test]
    fn pictures_are_named_the_way_the_reader_will_ask_for_them() {
        let html = "<p>A</p><img src=\"a.png?w=1&amp;h=2\"><IMG SRC='b.png'><img alt=x>";
        assert_eq!(picture_sources(html), vec!["a.png?w=1&h=2", "b.png"]);
    }

    #[test]
    fn a_trail_of_breadcrumbs_above_the_headline_is_left_out() {
        let page = "<main><div class=\"Breadcrumbs-module__bar\"><ul><li>Docs</li>\
            <li>Release Notes</li></ul></div><h1>Version 2</h1><p>What changed.</p></main>";
        let cut = main_content(page);
        assert!(cut.contains("Version 2"));
        assert!(!cut.contains("Release Notes"));
    }

    #[test]
    fn hidden_elements_are_left_out() {
        let page = "<article><p>Seen.</p><div hidden><p>Unseen.</p></div>\
            <span aria-hidden=\"true\">Icon</span></article>";
        let cut = main_content(page);
        assert!(cut.contains("Seen."));
        assert!(!cut.contains("Unseen."));
        assert!(!cut.contains("Icon"));
    }
    #[test]
    fn a_code_host_issue_page_opens_at_its_title_without_its_buttons_or_hidden_labels() {
        // Cut down from an issue page on a code host as it is served to a
        // reader that runs no scripts: a visually hidden heading and a
        // repository menu above the title, a "New issue" link dressed as a
        // button beside it, a row of label links with tooltips between them,
        // and a sticky copy of the title for when the page scrolls.
        let page = "<html><body><main>\
            <h2 class=\"prc-src-InternalVisuallyHidden-2YaI6\">Repository navigation</h2>\
            <ul><li><a href=/code>Code</a></li><li><a href=/issues>Issues</a></li>\
            <li><a href=/pulls>Pull requests</a></li></ul>\
            <div role=region><h1><bdi>Privacy violation in User-Agent header</bdi>\
            <span> #107757</span></h1>\
            <a data-component=Button type=button href=/login><span>New issue</span></a></div>\
            <div class=\"issueMetadata\"><div>Labels</div><div>\
            <a href=/l/1><span>area:security</span></a>\
            <span role=tooltip aria-hidden=true>Security issues</span>\
            <a href=/l/2><span>bug</span><span class=sr-only>Something isn't working</span></a>\
            <a href=/l/3><span>platform:macos</span></a></div></div>\
            <div id=\"issue-viewer-sticky-header\"><a href=#top>Privacy violation in User-Agent \
            header</a><span>#107757</span></div>\
            <h2 class=sr-only>Description</h2>\
            <p>I receive dozens of scam emails a day since my address went out in a header.</p>\
            <p>Steps to reproduce follow.</p></main></body></html>";
        let cut = main_content(page);
        assert!(cut.starts_with("<h1>"), "{cut}");
        assert!(cut.contains("dozens of scam emails"));
        for chrome in [
            "Repository navigation",
            "Pull requests",
            "New issue",
            "area:security",
            "Labels",
            "Something isn't working",
            "Description",
            "#top",
        ] {
            assert!(!cut.contains(chrome), "{chrome} was kept in {cut}");
        }
    }

    #[test]
    fn a_menu_written_as_a_plain_list_of_short_links_is_left_out() {
        // A feed that carries a whole page: its section menu is a list of
        // one-word links with no `<nav>` around it.
        let page = "<div class=\"secondary-menu\"><ul>\
            <li><a href=/today>Today\u{2019}s picture</a></li><li><a href=/archive>Archive</a></li>\
            <li><a href=/submit>Submissions</a></li><li><a href=/search>Search</a></li></ul></div>\
            <h2>A farewell to a telescope</h2><p>After twenty-two years of service it came home.</p>";
        let cut = main_content(page);
        assert!(cut.contains("A farewell to a telescope"));
        assert!(cut.contains("twenty-two years"));
        assert!(!cut.contains("Archive"));
        assert!(!cut.contains("Submissions"));
    }

    #[test]
    fn a_reading_list_of_long_link_titles_and_a_sentence_full_of_links_are_kept() {
        let page = "<article><p>The fleet, <a href=/a>the tugs</a>, <a href=/b>the ferries</a> and \
            <a href=/c>the dredgers</a> all came out.</p><h2>Further reading</h2><ul>\
            <li><a href=/1>How the tide tables were first printed in the port</a></li>\
            <li><a href=/2>A history of the harbour master\u{2019}s office and its keepers</a></li>\
            <li><a href=/3>The pilot boats of the estuary from sail to diesel</a></li></ul></article>";
        let cut = main_content(page);
        assert!(cut.contains("the dredgers"));
        assert!(cut.contains("tide tables"));
        assert!(cut.contains("pilot boats"));
    }

    #[test]
    fn a_row_of_linked_pictures_is_a_gallery_and_is_kept() {
        let page = "<article><p>Photographs from the walk.</p><div>\
            <a href=/1><img src=1.jpg alt=Pier></a><a href=/2><img src=2.jpg alt=Dunes></a>\
            <a href=/3><img src=3.jpg alt=Lighthouse></a></div></article>";
        let cut = main_content(page);
        assert!(cut.contains("1.jpg"));
        assert!(cut.contains("3.jpg"));
    }

    #[test]
    fn prose_above_the_headline_keeps_the_article_from_starting_at_it() {
        let page = "<main><p>This is the opening of a column that puts its first paragraph \
            above its own title, as some do.</p><h1>The title</h1><p>The rest.</p></main>";
        let cut = main_content(page);
        assert!(cut.contains("opening of a column"));
        assert!(cut.contains("The title"));
    }

    #[test]
    fn a_hidden_control_with_no_closing_tag_does_not_take_the_rest_of_the_article_with_it() {
        let page = "<main><h1>Two drafts</h1><p>Drag the slider to compare them.</p>\
            <input type=\"range\" id=\"split\" hidden>\
            <p>The first draft spends the screen on a headline.</p>\
            <hr aria-hidden=\"true\"><p>The second one shows the whole queue.</p></main>";
        let cut = main_content(page);
        assert!(cut.contains("Drag the slider"), "{cut}");
        assert!(cut.contains("spends the screen"), "{cut}");
        assert!(cut.contains("the whole queue"), "{cut}");
        assert!(!cut.contains("<input"), "{cut}");
    }

    #[test]
    fn a_menu_named_in_its_class_is_left_out_though_its_links_read_like_sentences() {
        // A mailing list archive written by hand: no `<nav>`, no `<article>`,
        // and a product menu whose entries each carry a line of description.
        let page = "<body><table><tr><td><div class=\"nav\"><ul>\
            <li><a href=\"/\">Products</a><ul>\
            <li><a href=\"/kiln/\">Kiln &nbsp; <i>a firing schedule planner for potters</i></a>\
            <li><a href=\"/glaze/\">Glaze &nbsp; <i>recipes worked out by weight and by \
            volume</i></a></ul><li><a href=\"/lists/\">Mailing lists</a></ul></div></table>\
            <pre>From: a potter\nThe new kiln held its temperature for nine hours.</pre></body>";
        let cut = main_content(page);
        assert!(cut.contains("held its temperature"), "{cut}");
        for chrome in ["Products", "firing schedule", "by volume", "Mailing lists"] {
            assert!(!cut.contains(chrome), "{chrome} was kept in {cut}");
        }
    }

    #[test]
    fn a_wrapper_named_for_the_state_of_its_menu_is_not_taken_for_the_menu() {
        let page = "<body class=\"nav-open\"><div id=page class=\"site nav-closed\">\
            <pre>The whole of a letter, set as it was typed, which runs to more than a \
            dozen words and has no paragraph tags anywhere in it.</pre></div></body>";
        let cut = main_content(page);
        assert!(cut.contains("set as it was typed"), "{cut}");
    }

    #[test]
    fn the_discussion_under_an_article_is_left_out_though_it_is_longer_than_the_article() {
        let reply = "<li><article class=\"comment-body\"><p>A reply.</p><p>It goes on.</p>\
            <p>And on.</p><a href=#respond>Reply</a></article></li>";
        let page = format!(
            "<main><article><p>The post begins with a sentence long enough to be read as the \
             prose it is.</p><p>It ends here.</p></article>\
             <div id=\"comments\" class=\"comments-area\"><h2>Four thoughts on this</h2>\
             <ol class=\"comment-list\">{reply}{reply}{reply}{reply}</ol>\
             <div id=respond><h3>Leave a Reply</h3></div></div></main>"
        );
        let cut = main_content(&page);
        assert!(cut.starts_with("<article><p>The post begins"), "{cut}");
        assert!(cut.contains("It ends here."), "{cut}");
        for chrome in ["Four thoughts", "A reply.", "And on.", "Leave a Reply"] {
            assert!(!cut.contains(chrome), "{chrome} was kept in {cut}");
        }
    }

    #[test]
    fn a_reply_marked_as_an_article_of_its_own_is_never_taken_for_the_article() {
        let page = "<body><article><h1>A short post</h1><p>The post is one paragraph of \
            prose, and it is what the reader came to this page for.</p></article>\
            <section class=\"comments\"><article><p>The first reply has a great deal to say \
            about it.</p><p>More.</p><p>More still.</p><p>And a last word.</p></article>\
            </section></body>";
        let cut = main_content(page);
        assert!(cut.contains("what the reader came"), "{cut}");
        assert!(!cut.contains("More still."), "{cut}");
    }

    #[test]
    fn a_wrapper_named_for_having_comments_is_not_taken_for_the_discussion() {
        // Above the first paragraph, and again around the title after one.
        let above = "<body><div class=\"post has-comments\"><h2>A post</h2><p>The post is a \
            paragraph of prose that runs well past a dozen words in all.</p></div></body>";
        assert!(main_content(above).contains("paragraph of prose"));
        let around = "<body><p>A standfirst for the whole site, which is itself a sentence of \
            more than a dozen words.</p><div class=\"post has-comments\"><h1>A post</h1>\
            <p>The post is a paragraph of prose that runs well past a dozen words.</p></div>\
            </body>";
        assert!(main_content(around).contains("paragraph of prose"));
    }

    #[test]
    fn a_chapter_about_comments_is_not_the_discussion() {
        // An anchor made from a heading's words is an id, and says what the
        // chapter is about rather than what the block is.
        let page = "<article><h1>Style</h1><p>Names are chosen for the reader who comes to \
            the code a year later and has forgotten all of it.</p>\
            <section id=\"comments\"><h2 id=\"tags\">Comments</h2><p>A comment says why the \
            line is there, because the line already says what it does.</p></section></article>";
        let cut = main_content(page);
        assert!(cut.contains("Comments</h2>"), "{cut}");
        assert!(cut.contains("says why the line is there"), "{cut}");
    }

    #[test]
    fn tags_and_a_link_to_the_comments_beside_the_byline_are_left_out() {
        let page = "<article><h1>Firing the kiln</h1><div class=\"meta\">\
            <span class=\"author\">A. Potter</span> <time>2 December</time>\
            <h3 class=\"page-taxonomies-title\">Categories</h3>\
            <ul class=\"page-taxonomies\"><li>stoneware</li><li>glazes</li></ul>\
            <ul class=\"tags unstyled\"><li><a href=/t/psa>Studio-Announcements</a></li></ul>\
            <a class=\"comments\" href=\"#post-comments\">Comments</a></div>\
            <p>The kiln had sat in its crate since the spring.</p></article>";
        let cut = main_content(page);
        assert!(cut.contains("A. Potter"), "{cut}");
        assert!(cut.contains("2 December"), "{cut}");
        assert!(cut.contains("since the spring"), "{cut}");
        for chrome in [
            "Categories",
            "stoneware",
            "glazes",
            "Studio-Announcements",
            "Comments",
        ] {
            assert!(!cut.contains(chrome), "{chrome} was kept in {cut}");
        }
    }

    #[test]
    fn a_picture_described_by_the_headline_or_by_the_name_beside_it_is_not_described_again() {
        let page = "<article><h1>Firing the kiln: a first attempt</h1>\
            <a href=/potter><img class=avatar src=/p.png alt=\"A. Potter\"> A. Potter</a>\
            <img src=/lead.jpg alt=\"Firing the Kiln &ndash; a first attempt\">\
            <img alt=\"Firing the kiln: a first attempt\">\
            <p>The kiln had sat in its crate since the spring.</p>\
            <img src=/shelf.jpg alt=\"Three bowls on the top shelf\"></article>";
        let cut = main_content(page);
        assert_eq!(cut.matches("A. Potter").count(), 1, "{cut}");
        assert_eq!(cut.matches("a first attempt").count(), 1, "{cut}");
        assert_eq!(
            picture_sources(&cut),
            ["/p.png", "/lead.jpg", "/shelf.jpg"],
            "{cut}"
        );
        assert!(
            cut.contains("alt=\"Three bowls on the top shelf\""),
            "{cut}"
        );
    }

    #[test]
    fn a_heading_over_one_topic_link_after_the_article_is_left_out() {
        let page = "<article><h1>Firing the kiln</h1><p>The kiln had sat in its crate since \
            the spring, and nobody had dared to plug it in.</p>\
            <div><div><h2>Related topics</h2></div><ul><li><a href=/t/kilns>Kilns</a></li></ul>\
            </div></article>";
        let cut = main_content(page);
        assert!(cut.contains("dared to plug it in"), "{cut}");
        assert!(!cut.contains("Related topics"), "{cut}");
        assert!(!cut.contains("Kilns"), "{cut}");
    }

    #[test]
    fn a_short_title_over_its_author_above_the_article_is_kept() {
        let page = "<article><div><h2>Kiln notes</h2><a href=/potter>A. Potter</a></div>\
            <p>The kiln had sat in its crate since the spring, and nobody had dared to plug \
            it in.</p></article>";
        let cut = main_content(page);
        assert!(cut.contains("Kiln notes"), "{cut}");
        assert!(cut.contains("A. Potter"), "{cut}");
    }

    #[test]
    fn an_invitation_to_subscribe_that_closes_the_article_is_left_out() {
        let page = "<article><p>The kiln had sat in its crate since the spring, and nobody had \
            dared to plug it in.</p><p><a href=\"/newsletters/studio\">Sign up for our Studio \
            Notes newsletter</a> to hear about each firing. <a href=/abroad>Outside the \
            country? Sign up here</a>.</p><div><h2>Related topics</h2>\
            <a href=/t/kilns>Kilns</a></div></article>";
        let cut = main_content(page);
        assert!(cut.contains("dared to plug it in"), "{cut}");
        assert!(!cut.contains("Sign up"), "{cut}");
    }

    #[test]
    fn a_sentence_that_cites_a_newsletter_in_the_middle_of_an_article_is_kept() {
        let page = "<article><p><a href=\"/newsletter/12\">Issue twelve of the newsletter</a> \
            said so.</p><p>The kiln had sat in its crate since the spring, and nobody had \
            dared to plug it in.</p></article>";
        let cut = main_content(page);
        assert!(cut.contains("Issue twelve"), "{cut}");
    }

    #[test]
    fn a_date_and_a_line_of_category_links_above_the_headline_are_left_out() {
        let page = "<article><p>5 November \u{b7} <a href=/t/mac>macos</a> \
            <a href=/t/diy>diy</a></p><h1>Reborn</h1><p>It boots.</p></article>";
        let cut = main_content(page);
        assert!(cut.starts_with("<h1>Reborn"), "{cut}");
    }
}
