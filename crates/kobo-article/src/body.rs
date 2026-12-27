//! The article's body, rewritten as the small XHTML a book holds.
//!
//! Reader-mode extraction finds the article and throws away most of the page
//! around it, but what it hands back is still the page's own markup: classes,
//! styles, wrappers nested twelve deep, lazy pictures that name their real
//! source in a data attribute, and the odd share bar or "Advertisement" label
//! that sat inside the story itself. A book page must be well-formed XML and
//! should hold nothing a reader would not want to see.
//!
//! So the extracted HTML is walked once and rebuilt from a short list of
//! elements a book needs (headings, paragraphs, lists, quotes, code, tables,
//! figures and their captions, and the inline emphasis inside them). Anything
//! else is either unwrapped, keeping its text, or left out with its text. The
//! rebuilt tree is plain data, so the pictures can be fetched afterwards and
//! the ones that failed taken out before anything is written: a picture that
//! could not be fetched leaves no broken reference and no orphaned caption.

use std::cell::Cell;
use std::fmt::Write as _;

use dom_query::NodeRef;
use kobo_doc::epub::Section;

use crate::address;
use crate::matching::Matching;

/// Elements whose content is never part of the article.
const DROPPED: [&str; 31] = [
    "script", "style", "noscript", "template", "iframe", "object", "embed", "video", "audio",
    "canvas", "svg", "form", "input", "button", "select", "textarea", "nav", "aside", "footer",
    "dialog", "menu", "map", "area", "link", "meta", "head", "title", "source", "track", "label",
    "fieldset",
];

/// The dropped elements that hold words a reader saw on the page: menus,
/// side notes, forms and their labels. The rest of [`DROPPED`] is scripts,
/// styles and embedded media, whose text was never the page's prose. Kept
/// apart so that a book can say how much of the page went with them.
const DROPPED_WORDS: [&str; 9] = [
    "nav", "aside", "footer", "form", "fieldset", "label", "button", "dialog", "menu",
];

/// Words that, as a whole word of an element's class or id, usually name
/// furniture: the share bars, sign-up boxes, advertisements and lists of
/// other stories that a page sets inside the article as well as around it.
///
/// Matched as whole words, so `ad` catches `ad-slot` but not `header` or
/// `download`. Not applied inside code, where a highlighter's `comment`
/// class is part of the listing.
///
/// A word is where the judgement starts, not the judgement. The same words
/// are hung on the story itself: a metered magazine marks every paragraph
/// it may one day withhold `paywall`, and a manual with a chapter called
/// "Sharing" gives that chapter the id `sharing`. So what a word may take
/// out depends on what the element is and holds, which [`Walk::furniture`]
/// decides.
const FURNITURE_WORDS: [&str; 39] = [
    "ad",
    "ads",
    "advert",
    "advertisement",
    "adslot",
    "dfp",
    "sponsor",
    "sponsored",
    "promo",
    "share",
    "sharing",
    "sharebar",
    "social",
    "newsletter",
    "subscribe",
    "subscription",
    "signup",
    "paywall",
    "related",
    "recommended",
    "recirculation",
    "outbrain",
    "taboola",
    "consent",
    "gdpr",
    "comments",
    "comment",
    "popup",
    "modal",
    "editsection",
    "noprint",
    "hatnote",
    "navbox",
    "ambox",
    "toc",
    "breadcrumb",
    "breadcrumbs",
    "sidebar",
    "bio",
];

/// Class spellings of what a page keeps out of sight or out of a reading
/// aloud: a label written for screen readers, which the page never showed,
/// and the parts a read-aloud tool is told to skip, which are the controls
/// and hints around the story. Matched as text, since the spellings are
/// hyphenated and a word-by-word match would take `only` for one.
const UNREAD_MARKS: [&str; 8] = [
    "sr-only",
    "visually-hidden",
    "visuallyhidden",
    "screen-reader",
    "screenreader",
    "a11y-hidden",
    "speechify-ignore",
    "accessibilitylabel",
];

/// ARIA roles that say an element is one of the page's own parts or
/// controls rather than something to read, as `nav`, `aside`, `footer`,
/// `form` and `dialog` say by being what they are.
const FURNITURE_ROLES: [&str; 14] = [
    "navigation",
    "complementary",
    "banner",
    "contentinfo",
    "search",
    "form",
    "dialog",
    "alertdialog",
    "menu",
    "menubar",
    "toolbar",
    "tablist",
    "tooltip",
    "status",
];

/// The most letters a box built around a control may hold and still be
/// taken for furniture: a line or two saying what the control is for.
const CONTROL_BOX_LETTERS: usize = 240;

/// Class and id spellings of a cookie notice. Matched as text rather than as
/// words, because a recipe is entitled to a class called `cookie-recipe`.
///
/// The `consent-` names are a consent manager's box, which some sites draw
/// over the story while they wait for an answer; it asks about cookies
/// without saying the word in its name. `tcf-banner` is the banner of the
/// advertising industry's consent framework, drawn beside that box.
const COOKIE_NOTICES: [&str; 11] = [
    "cookie-banner",
    "cookie-notice",
    "cookie-consent",
    "cookiebanner",
    "cookie_notice",
    "consent-content",
    "consent-banner",
    "consent-modal",
    "consent-dialog",
    "consent-overlay",
    "tcf-banner",
];

/// Whole lines a page puts between paragraphs that say nothing about the
/// story. Compared lowercased, without trailing punctuation.
const FURNITURE_LINES: [&str; 37] = [
    "keep screen awake",
    "cook mode",
    "jump to recipe",
    "advertisement",
    "advertisements",
    "ad",
    "sponsored",
    "sponsored content",
    "story continues below advertisement",
    "article continues below advertisement",
    "article continues below",
    "continue reading below",
    "skip advertisement",
    "scroll to continue with content",
    "share this article",
    "share this story",
    "share",
    "listen to this article",
    "copy link",
    "press enter or click to view image in full size",
    "click to enlarge",
    "click on slides to enlarge",
    "click to expand",
    "tap to enlarge",
    "enlarge this image",
    "view image in fullscreen",
    "toggle caption",
    "hide caption",
    "image unavailable",
    "loading",
    "subscriber only",
    "subscribers only",
    "skip past newsletter promotion",
    "after newsletter promotion",
    "skip to content",
    "skip to main content",
    "read more",
];

/// Phrases in which a publication asks its own reader to pay or sign up.
/// Prose may mention subscribing, but "subscribe to our" or "sign up for it
/// here" is the publication speaking, wherever it falls in a short line.
///
/// The same goes for what it says of its own shop links, and of the terms
/// that come with leaving an address.
const PITCHES: [&str; 10] = [
    "we may earn a commission",
    "we may earn an affiliate commission",
    "may earn a commission. see our",
    "by submitting your information",
    "you agree to our terms",
    "subscribe to our",
    "please subscribe",
    "sign up for our",
    "sign up for it here",
    "support our work",
];

/// Openings of a sentence in which a publication asks the same. Only as the
/// start of a sentence: a story may tell of someone urged to "subscribe now"
/// and mean it as part of what happened.
const PITCH_OPENINGS: [&str; 4] = [
    "subscribe now",
    "sign up for the free",
    "sign up here",
    "this article appears in the",
];

/// The longest line, in bytes, that is looked at for a pitch: two or three
/// sentences. Past this a line is prose that happens to use the words.
const PITCH_BYTES: usize = 320;

/// Marks a writer sets alone on a line, three or more together, to part two
/// sections of a piece.
const ORNAMENTS: [char; 13] = [
    '*', '-', '\u{2013}', '\u{2014}', '\u{2022}', '\u{b7}', '~', '_', '\u{2042}', '#', '\u{25c6}',
    '\u{2766}', '\u{a7}',
];

/// Words that, in what a page calls an element, say it holds the writer's
/// name and portrait rather than part of the story.
const CREDIT_WORDS: [&str; 9] = [
    "byline",
    "author",
    "authors",
    "contributor",
    "contributors",
    "avatar",
    "profile",
    "bio",
    "gravatar",
];

/// The most letters a block named for the writer may hold and still be
/// taken for a credit. A name, a role and a sentence about them; an article
/// wrapper whose class mentions its author holds the article.
const CREDIT_LETTERS: usize = 300;

/// Words in a picture's class that say it is not an illustration.
const NOT_A_PICTURE_CLASSES: [&str; 8] = [
    "icon", "avatar", "logo", "gravatar", "headshot", "userpic", "badge", "sprite",
];

/// How the description of a portrait set beside a name ends.
const PORTRAIT_ALTS: [&str; 4] = [
    "avatar",
    "profile image",
    "profile picture",
    "profile photo",
];

/// Words in a picture's file name that say it is what a page draws where a
/// picture will be, or between two things, rather than a picture: the grey
/// box shown while the real one loads, and the clear image used as a gap.
const STAND_INS: [&str; 9] = [
    "placeholder",
    "spacer",
    "blank.",
    "transparent.",
    "1x1",
    "pixel.",
    "loading.",
    "spinner",
    "empty.",
];

/// The largest side, in pixels, a picture with no description may be
/// declared at and still be taken for an ornament: a drop capital, a
/// flourish between sections, a mark at the end of a piece.
const ORNAMENT_SIDE: u32 = 150;

/// How many times wider than tall a picture no taller than
/// [`LETTERING_HEIGHT`] and with no description is declared, at least, to
/// be a strip of lettering or a rule.
const STRIP_RATIO: u32 = 5;

/// Whether a picture the page describes as nothing is declared as an
/// ornament: small on both sides, or a low strip.
///
/// A magazine drew the first letter of its story as a picture before the
/// paragraph that also starts with it, and set a strip of lettered words
/// over the byline; both came out in the book, the capital filling half a
/// page. A picture of the story is described, or drawn larger than this,
/// or both; an ornament is neither, and the page says so by giving it no
/// words.
fn is_an_ornament(width: Option<u32>, height: Option<u32>) -> bool {
    let (Some(width), Some(height)) = (width, height) else {
        return false;
    };
    (width <= ORNAMENT_SIDE && height <= ORNAMENT_SIDE)
        || (height <= LETTERING_HEIGHT && width >= height.saturating_mul(STRIP_RATIO))
}

/// A declared side under this is a rule, a strip of lettering or a gap, not
/// an illustration, whatever the other side measures.
const STRIP_SIDE: u32 = 24;

/// The tallest a picture whose description only repeats the title may be
/// declared and still be taken for the title drawn as lettering.
const LETTERING_HEIGHT: u32 = 60;

/// Attributes, besides the class and the id, that a page names an element's
/// purpose in.
const PURPOSE_ATTRIBUTES: [&str; 5] = ["class", "id", "itemprop", "data-testid", "data-component"];

/// The most letters a paragraph may hold, apart from a control, for the
/// control to be standing alone in it rather than sitting in a sentence.
const BESIDE_A_CONTROL: usize = 20;

/// The longest a line beside a picture may be and still be its caption or
/// its credit rather than prose that happens to sit in the same box.
const CAPTION_LETTERS: usize = 600;

/// The most letters a cell of a table of facts holds. Past this a cell is
/// a column of a page that was laid out with a table.
const LAYOUT_CELL_LETTERS: usize = 1500;

/// How a line asking the reader to keep in touch starts, and what it then
/// has to mention to be one. Both are needed: a story may well tell its
/// reader to subscribe to something.
const KEEP_IN_TOUCH_STARTS: [&str; 12] = [
    "sign up for",
    "sign up to",
    "subscribe to",
    "subscribe for",
    "subscribe now",
    "follow us",
    "follow me on",
    "follow topics",
    "join our",
    "get our",
    "get the latest",
    "like us on",
];
const KEEP_IN_TOUCH_MENTIONS: [&str; 12] = [
    "newsletter",
    "inbox",
    "email",
    "e-mail",
    "updates",
    "mailing list",
    "rss",
    "twitter",
    "facebook",
    "instagram",
    "youtube",
    "whatsapp",
];

/// How often one picture may appear in an article before it is taken for a
/// stand-in or an ornament. A page shows an illustration once, perhaps
/// twice; the grey box it draws while pictures load, or the flourish
/// between its sections, is the same file every time.
const MOST_REPEATS: usize = 2;

/// The widest a page may say it draws a picture, as a share of the window
/// in hundredths, and still be drawing a portrait or an icon rather than
/// an illustration.
const ICON_WINDOW_SHARE: u32 = 15;

/// How a line pointing at another story starts. Such a line is left out only
/// when it is mostly link, so a sentence that starts "Related: the tide" and
/// goes on in prose is kept. A link to the story read aloud points away
/// from the book the same way, and so does a link to the next page of a
/// piece served in pages, which the book has already joined.
const ELSEWHERE_PREFIXES: [&str; 11] = [
    "read more",
    "read also",
    "also read",
    "related",
    "see also:",
    "recommended",
    "more:",
    "don't miss",
    "most read",
    "listen to this",
    "next:",
];

/// Attributes a lazy page writes its real picture into.
const LAZY_SOURCES: [&str; 9] = [
    "data-src",
    "data-lazy-src",
    "data-original",
    "data-original-src",
    "data-hi-res-src",
    "data-full-src",
    "data-lazy",
    "data-url",
    "data-image",
];

/// Attributes a page writes a list of picture sizes into.
const SOURCE_SETS: [&str; 3] = ["srcset", "data-srcset", "data-lazy-srcset"];

/// The picture width worth asking for: the reference panel's.
const WANTED_WIDTH: u32 = 1072;

/// Pictures declared this small are icons, avatars or spacers.
const ICON_SIDE: u32 = 48;

/// How deep the walk follows nested elements. A real article is a dozen
/// deep; past this, the text is kept and its structure is not.
const MAX_DEPTH: usize = 160;

/// How many paragraphs of running prose a furniture word has to be found on
/// before the page is taken to mean something else by it. One paragraph
/// called `newsletter` is a sign-up line that happens to be a paragraph;
/// several paragraphs of prose called `paywall` are the article.
const PROSE_PARAGRAPHS: usize = 3;

/// The fewest letters in a paragraph counted as running prose: about two
/// lines of a column. A label, a credit or a call to subscribe is shorter.
const PROSE_LETTERS: usize = 120;

/// How far an element's class and id are believed.
///
/// A name is a guess about what a box is for. The article is first rebuilt
/// believing the names; if that would throw away most of what the extractor
/// found, the guess is wrong about this page, and it is rebuilt with the
/// names ignored, leaving only the rules that go by what an element is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Names {
    Trusted,
    Ignored,
    /// There is no page around the words to be cleared away: they are a
    /// document somebody wrote, and every line in it is theirs. A heading
    /// with another under it is a title over its authors and not what is
    /// left of a list, and a line said twice was meant twice.
    Own,
}

/// One node of the rebuilt body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
    /// The picture at this index of [`Body::pictures`].
    Picture(usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Element {
    pub name: &'static str,
    pub attributes: Vec<(&'static str, String)>,
    pub children: Vec<Node>,
}

impl Element {
    fn new(name: &'static str, children: Vec<Node>) -> Self {
        Self {
            name,
            attributes: Vec::new(),
            children,
        }
    }
}

/// A picture the body refers to, before it has been fetched.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Picture {
    pub address: String,
    pub alt: String,
    /// The picture stands above the first words of the story, so it shares
    /// the first page with the opening and is kept short enough to.
    pub opening: bool,
}

/// The rebuilt body.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Body {
    pub nodes: Vec<Node>,
    pub pictures: Vec<Picture>,
    /// Letters left out because a class or an id named them furniture.
    pub left_to_names: usize,
    /// Letters left out because they sat in a menu, a side note or a form.
    pub left_to_kind: usize,
    /// The date the article printed above its first paragraph, as written,
    /// for a page that says when it was published nowhere else.
    pub dateline: Option<String>,
    /// The writer the article named above its first paragraph, likewise.
    pub credit: Option<String>,
}

struct Walk<'a> {
    page: &'a str,
    title: String,
    /// Letters in the whole article, so that a wrapper whose class happens
    /// to name furniture is not mistaken for some when it holds the story.
    letters: usize,
    pictures: Vec<Picture>,
    /// Inside `pre` or `code`, where whitespace is the content and class
    /// names belong to a highlighter.
    code: usize,
    names: Names,
    /// Furniture words this page hangs on its own running prose, which
    /// therefore say nothing about the paragraphs, headings and lists that
    /// carry them here.
    prose_words: Vec<&'static str>,
    /// Letters left out so far, by what took them. Counted where an element
    /// is dropped, which the walk does through a shared reference.
    left_to_names: Cell<usize>,
    left_to_kind: Cell<usize>,
    /// The `img` elements that became pictures of the book.
    shown: Vec<dom_query::NodeId>,
    /// Whether formulas keep their markup, for a reader that typesets it.
    formulas: bool,
}

/// Rebuilds the article at `root` for a book.
///
/// `page` is the address the page came from, which relative sources are
/// resolved against. `title`, `byline` and `dek` are what the opening will
/// say, so that a heading, a credit line or a standfirst that only repeats
/// them is not printed twice. `names` says whether classes and ids are
/// believed, and `formulas` whether a formula keeps its markup or becomes
/// the line of text it says.
#[must_use]
pub fn rebuild(
    root: &NodeRef<'_>,
    page: &str,
    title: &str,
    byline: Option<&str>,
    dek: Option<&str>,
    names: Names,
    formulas: bool,
) -> Body {
    let mut walk = Walk {
        page,
        title: comparable(title),
        letters: letters(root),
        pictures: Vec::new(),
        code: 0,
        names,
        prose_words: words_on_prose(root),
        left_to_names: Cell::new(0),
        left_to_kind: Cell::new(0),
        shown: Vec::new(),
        formulas,
    };
    let mut nodes = walk.flow(&root.children(), 0);
    place_captions(&mut nodes);
    let mut body = Body {
        nodes,
        pictures: walk.pictures,
        left_to_names: walk.left_to_names.get(),
        left_to_kind: walk.left_to_kind.get(),
        dateline: None,
        credit: None,
    };
    drop_repeated_pictures(&mut body.nodes, body.pictures.len());
    tidy(&mut body.nodes, names);
    caption_lone_pictures(&mut body.nodes, &body.pictures);
    if names == Names::Own {
        lift_bold_headings(&mut body.nodes);
        mark_opening_pictures(&body.nodes, &mut body.pictures);
        return body;
    }
    drop_pull_quotes(&mut body.nodes);
    drop_repeated_lines(&mut body.nodes);
    drop_furniture_figures(&mut body.nodes);
    unwrap_layout_quotes(&mut body.nodes);
    let header = drop_header_lines(&mut body.nodes, byline, dek);
    body.dateline = header.dateline;
    body.credit = header.credit;
    lift_bold_headings(&mut body.nodes);
    plain_lead(&mut body.nodes);
    mark_opening_pictures(&body.nodes, &mut body.pictures);
    body
}

/// The fewest words a pull quote has. A line shorter than this repeated in
/// the paragraph beside it is as likely an echo the writer meant.
const PULL_QUOTE_WORDS: usize = 6;

/// The longest a pull quote is, in letters: a sentence or two.
const PULL_QUOTE_LETTERS: usize = 300;

/// The fewest words a pull quote set apart as a heading or a figure has: a
/// sentence, which a section's heading of a few words naming a phrase of
/// the story is not.
const SET_APART_QUOTE_WORDS: usize = 10;

/// The longest a pull quote set apart as a heading or a figure is, in
/// letters: such a box may hold a longer passage.
const SET_APART_QUOTE_LETTERS: usize = 600;

/// How many blocks either side of a pull quote are looked through for the
/// paragraph it was lifted from.
const PULL_QUOTE_REACH: usize = 2;

/// A block's words, lowercased, without punctuation, each with a space on
/// either side, so that one can be looked for inside another.
fn spoken_words(nodes: &[Node]) -> String {
    let mut text = String::new();
    plain_text(nodes, &mut text);
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    format!(" {} ", words.join(" "))
}

/// Leaves out a pull quote: a sentence of the story printed large beside
/// the paragraph it comes from.
///
/// A page sets the pull quote in a floated box of its own, which once the
/// page's style is gone is a paragraph saying a sentence that the next
/// paragraph then says again, word for word. A short block whose words all
/// stand, in order, in a longer paragraph a block or two away is that
/// sentence a second time.
///
/// A page may instead set the quote as a heading, or as a figure with no
/// picture, and float it wherever it fits, pages away from its paragraph:
/// an essay's quotes came out as headings of thirty words. A heading or a
/// figure of words alone that says a sentence of the story's paragraphs,
/// wherever they are, is that quote. A paragraph is only ever compared
/// with its neighbours, since a writer may repeat a line on purpose.
fn drop_pull_quotes(nodes: &mut Vec<Node>) {
    let said: Vec<Option<String>> = nodes
        .iter()
        .map(|node| match node {
            Node::Element(element) if matches!(element.name, "p" | "blockquote") => {
                Some(spoken_words(&element.children))
            }
            _ if is_set_apart(node) => match node {
                Node::Element(element) => Some(spoken_words(&element.children)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let mut lifted = vec![false; nodes.len()];
    for (at, quote) in said.iter().enumerate() {
        let Some(quote) = quote else {
            continue;
        };
        let apart = is_set_apart(&nodes[at]);
        let words = quote.split_whitespace().count();
        let letters = quote.chars().filter(|c| !c.is_whitespace()).count();
        let longest = if apart {
            SET_APART_QUOTE_LETTERS
        } else {
            PULL_QUOTE_LETTERS
        };
        let fewest = if apart {
            SET_APART_QUOTE_WORDS
        } else {
            PULL_QUOTE_WORDS
        };
        if words < fewest || letters > longest {
            continue;
        }
        let near = if apart {
            0..said.len()
        } else {
            at.saturating_sub(PULL_QUOTE_REACH)..(at + PULL_QUOTE_REACH + 1).min(said.len())
        };
        lifted[at] = near
            .filter(|other| *other != at && !lifted[*other] && !is_set_apart(&nodes[*other]))
            .any(|other| {
                said[other].as_ref().is_some_and(|story| {
                    story.len() > quote.len()
                        && (story.contains(quote.as_str())
                            || (apart && abridged_from(quote, story)))
                })
            });
    }
    let mut index = 0;
    nodes.retain(|_| {
        index += 1;
        !lifted[index - 1]
    });
}

/// Whether a quote says a passage of the story with words left out: all its
/// words, in order, within a stretch of the story no more than twice its
/// length. A magazine shortens the sentence it sets apart, "But education
/// can produce illusory confidence" from "But education, even when done
/// skillfully, can produce illusory confidence".
fn abridged_from(quote: &str, story: &str) -> bool {
    let quote: Vec<&str> = quote.split_whitespace().collect();
    let story: Vec<&str> = story.split_whitespace().collect();
    let Some(first) = quote.first() else {
        return false;
    };
    let reach = quote.len() * 2;
    story.iter().enumerate().any(|(start, word)| {
        if word != first {
            return false;
        }
        let mut wanted = quote.iter().skip(1).peekable();
        for said in story.iter().skip(start + 1).take(reach - 1) {
            if wanted.peek() == Some(&said) {
                wanted.next();
            }
        }
        wanted.peek().is_none()
    })
}

/// Whether a block is set apart from the story's paragraphs: a heading, or
/// a figure holding words and no picture.
fn is_set_apart(node: &Node) -> bool {
    matches!(node, Node::Element(element)
        if (is_heading(element.name) && element.name != "h1")
            || (element.name == "figure" && !has_picture(&element.children)))
}

/// The most words a line under a lone picture may have and be its caption.
const LONE_CAPTION_WORDS: usize = 40;

/// The picture a block holds and nothing else, inside however many inline
/// wrappers.
fn lone_picture(nodes: &[Node]) -> Option<usize> {
    let worded: Vec<&Node> = nodes
        .iter()
        .filter(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()))
        .collect();
    match worded.as_slice() {
        [Node::Picture(index)] => Some(*index),
        [Node::Element(inner)]
            if matches!(inner.name, "strong" | "b" | "em" | "i" | "span" | "a") =>
        {
            lone_picture(&inner.children)
        }
        _ => None,
    }
}

/// What a block says inside the bold it is wholly set in, if it is.
fn inside_bold(nodes: &[Node]) -> Option<&[Node]> {
    let worded: Vec<&Node> = nodes
        .iter()
        .filter(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()))
        .collect();
    match worded.as_slice() {
        [Node::Element(inner)] if matches!(inner.name, "strong" | "b") => {
            Some(inside_bold(&inner.children).unwrap_or(&inner.children))
        }
        _ => None,
    }
}

/// Makes a figure of a paragraph holding only a picture and the line after
/// it that says the picture's description.
///
/// A magazine's investigation set each photograph in a paragraph of its
/// own and the caption, in bold, in the paragraph after it, with the same
/// words as the photograph's description. In the book the caption read as
/// a line of the story, or once its bold was taken for a heading, as a
/// heading. A line that says what the picture before it was described as
/// is its caption.
fn caption_lone_pictures(nodes: &mut Vec<Node>, pictures: &[Picture]) {
    let mut placed: Vec<Node> = Vec::with_capacity(nodes.len());
    let mut rest = std::mem::take(nodes).into_iter().peekable();
    while let Some(node) = rest.next() {
        let picture = match &node {
            Node::Element(element) if element.name == "p" => lone_picture(&element.children),
            _ => None,
        };
        let caption = picture.and_then(|index| match rest.peek() {
            Some(Node::Element(next)) if next.name == "p" => {
                let mut line = String::new();
                plain_text(&next.children, &mut line);
                let alt = pictures
                    .get(index)
                    .map_or("", |picture| picture.alt.as_str());
                let describes = !line_key(alt).is_empty() && line_key(&line) == line_key(alt);
                (describes && line.split_whitespace().count() <= LONE_CAPTION_WORDS).then(|| {
                    inside_bold(&next.children)
                        .map_or_else(|| next.children.clone(), <[Node]>::to_vec)
                })
            }
            _ => None,
        });
        match (picture, caption) {
            (Some(index), Some(line)) => {
                rest.next();
                placed.push(Node::Element(Element::new(
                    "figure",
                    vec![
                        Node::Picture(index),
                        Node::Element(Element::new("figcaption", line)),
                    ],
                )));
            }
            _ => placed.push(node),
        }
    }
    *nodes = placed;
}

/// How many times a short line has to stand in the body to be the page's
/// own furniture rather than the story's.
const REPEATED_LINE_TIMES: usize = 3;

/// The most words a line said again and again may have to be furniture.
const REPEATED_LINE_WORDS: usize = 15;

/// Says once a short line a page sets again and again.
///
/// A magazine's piece spread over six pages ended each with "From the
/// October 2005 issue", and the book joined the pages and said it six
/// times. A line of a few words standing three times or more is said where
/// it first stands. A line said twice may be a refrain, and is kept.
fn drop_repeated_lines(nodes: &mut Vec<Node>) {
    let said: Vec<Option<String>> = nodes
        .iter()
        .map(|node| match node {
            Node::Element(element) if element.name == "p" => {
                let words = spoken_words(&element.children);
                let count = words.split_whitespace().count();
                (PULL_QUOTE_WORDS..=REPEATED_LINE_WORDS)
                    .contains(&count)
                    .then_some(words)
            }
            _ => None,
        })
        .collect();
    let mut seen: Vec<&String> = Vec::new();
    let mut keep = vec![true; nodes.len()];
    for (at, line) in said.iter().enumerate() {
        let Some(line) = line else {
            continue;
        };
        let times = said.iter().flatten().filter(|other| *other == line).count();
        if times >= REPEATED_LINE_TIMES {
            keep[at] = !seen.contains(&line);
            seen.push(line);
        }
    }
    let mut index = 0;
    nodes.retain(|_| {
        index += 1;
        keep[index - 1]
    });
}

/// Leaves out a figure that holds no picture and only a line of the page's
/// furniture: a newsletter's promotion set in a figure's box.
fn drop_furniture_figures(nodes: &mut Vec<Node>) {
    nodes.retain(|node| match node {
        Node::Element(element) if element.name == "figure" && !has_picture(&element.children) => {
            let mut line = String::new();
            plain_text(&element.children, &mut line);
            let key = line_key(&line);
            !(FURNITURE_LINES.contains(&key.as_str())
                || (line.len() <= PITCH_BYTES && is_a_pitch(&key)))
        }
        _ => true,
    });
}

/// How many paragraphs of prose a quotation has to hold to be the page's
/// indentation rather than a quotation.
const LAYOUT_QUOTE_PARAGRAPHS: usize = 3;

/// Takes the story out of a quotation that holds most of it.
///
/// Pages written before style sheets indented their text by setting it in
/// a quotation, often one inside another, and a newspaper's archive of
/// first chapters came out as a book of one long quotation, set in the
/// reader's quotation style from the first word to the last. A quotation
/// that holds more than half of the body's words and several paragraphs of
/// prose is that indentation, and its paragraphs are the story's own.
fn unwrap_layout_quotes(nodes: &mut Vec<Node>) {
    loop {
        let total = letters_kept(nodes).max(1);
        let at = nodes.iter().position(|node| match node {
            Node::Element(element) if element.name == "blockquote" => {
                prose_in_quote(&element.children) >= LAYOUT_QUOTE_PARAGRAPHS
                    && letters_kept(&element.children) * 2 > total
            }
            _ => false,
        });
        let Some(at) = at else {
            return;
        };
        if let Node::Element(quote) = nodes.remove(at) {
            for (offset, child) in quote.children.into_iter().enumerate() {
                nodes.insert(at + offset, child);
            }
        }
    }
}

/// The paragraphs of prose in a quotation, and in the quotations inside it.
fn prose_in_quote(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Element(inner) if inner.name == "blockquote" => prose_in_quote(&inner.children),
            Node::Element(inner) if inner.name == "p" => {
                usize::from(letters_kept(&inner.children) >= PROSE_LETTERS)
            }
            _ => 0,
        })
        .sum()
}

/// The most words a paragraph set wholly in bold may have to be taken for
/// a heading.
const BOLD_HEADING_WORDS: usize = 12;

/// The fewest letters of the paragraph after a bold line for the line to
/// head it.
const HEADED_LETTERS: usize = 60;

/// Makes a heading of a short paragraph set wholly in bold that heads the
/// paragraph after it.
///
/// Many pages mark a section's heading only by setting a paragraph in
/// bold, and the book kept it as one more paragraph: a long history's
/// sections, "Like a Club Between the Eyes" among them, ran on without a
/// break. A paragraph wholly in bold of a dozen words or fewer, that does
/// not end a sentence, is not a link and is followed by a paragraph of the
/// story, is a heading. A byline set in bold is not, and neither is a bold
/// line with nothing after it.
fn lift_bold_headings(nodes: &mut [Node]) {
    for at in 0..nodes.len() {
        let heads = matches!(nodes.get(at + 1), Some(Node::Element(next))
            if next.name == "p" && inside_bold(&next.children).is_none()
                && letters_kept(&next.children) >= HEADED_LETTERS);
        let Node::Element(element) = &mut nodes[at] else {
            continue;
        };
        if element.name != "p" || !heads {
            continue;
        }
        let Some(inner) = inside_bold(&element.children) else {
            continue;
        };
        let mut said = String::new();
        plain_text(inner, &mut said);
        let line = said.trim();
        let a_link = inner
            .iter()
            .any(|node| matches!(node, Node::Element(anchor) if anchor.name == "a"));
        let signed = line.to_lowercase().starts_with("by ");
        let ends_a_sentence = crate::extract::ends_a_sentence(line) || line.ends_with(':');
        let words = line.split_whitespace().count();
        if a_link
            || signed
            || ends_a_sentence
            || words == 0
            || words > BOLD_HEADING_WORDS
            || !line.chars().any(char::is_alphabetic)
        {
            continue;
        }
        let inner = inner.to_vec();
        *element = Element::new("h3", inner);
    }
}

/// The most words a bold opening may have and be the story's lead-in.
const LEAD_IN_WORDS: usize = 10;

/// Sets in plain type the bold words a story's first paragraph opens with.
///
/// A magazine opens its story with the first words in small capitals or
/// another style of lead-in, and the page writes them as bold. In the book
/// the first paragraph opened with a bold phrase that read as a label: "Here
/// is what I know". The bold opening of the first paragraph is set plain;
/// bold anywhere else is the writer's and is kept.
fn plain_lead(nodes: &mut [Node]) {
    let Some(Node::Element(first)) = nodes.iter_mut().find(|node| {
        matches!(node, Node::Element(element) if element.name == "p" && has_content(&element.children))
    }) else {
        return;
    };
    let opening = first
        .children
        .iter()
        .position(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()));
    let Some(opening) = opening else {
        return;
    };
    let lead = match &first.children[opening] {
        Node::Element(bold) if matches!(bold.name, "strong" | "b") => {
            let mut said = String::new();
            plain_text(&bold.children, &mut said);
            let words = said.split_whitespace().count();
            (words > 0 && words <= LEAD_IN_WORDS).then(|| bold.children.clone())
        }
        _ => None,
    };
    let rest_says = first.children[opening + 1..].iter().any(|node| match node {
        Node::Text(text) => !text.trim().is_empty(),
        Node::Element(element) => has_content(&element.children),
        Node::Picture(_) => false,
    });
    if let (Some(lead), true) = (lead, rest_says) {
        first.children.splice(opening..=opening, lead);
        join_text(&mut first.children);
    }
}

/// Marks the pictures the story opens with: those in its first block, when
/// that block is a picture or a figure rather than words.
fn mark_opening_pictures(nodes: &[Node], pictures: &mut [Picture]) {
    let first = match nodes.first() {
        Some(Node::Picture(_)) => &nodes[..1],
        Some(Node::Element(figure)) if figure.name == "figure" => figure.children.as_slice(),
        _ => return,
    };
    let mut shown = vec![0; pictures.len()];
    count_pictures(first, &mut shown);
    for (picture, count) in pictures.iter_mut().zip(shown) {
        picture.opening = count > 0;
    }
}

/// How often each picture is shown.
fn count_pictures(nodes: &[Node], shown: &mut [usize]) {
    for node in nodes {
        match node {
            Node::Picture(index) => {
                if let Some(count) = shown.get_mut(*index) {
                    *count += 1;
                }
            }
            Node::Element(element) => count_pictures(&element.children, shown),
            Node::Text(_) => {}
        }
    }
}

fn without_pictures(nodes: &mut Vec<Node>, repeated: &[bool]) {
    nodes.retain(|node| match node {
        Node::Picture(index) => !repeated.get(*index).copied().unwrap_or(false),
        _ => true,
    });
    for node in nodes {
        if let Node::Element(element) = node {
            without_pictures(&mut element.children, repeated);
        }
    }
}

/// Takes out a picture the article shows more often than [`MOST_REPEATS`]:
/// a stand-in or an ornament, which no rule about names would recognise on
/// a page that calls it something else.
fn drop_repeated_pictures(nodes: &mut Vec<Node>, pictures: usize) {
    let mut shown = vec![0; pictures];
    count_pictures(nodes, &mut shown);
    let repeated: Vec<bool> = shown.iter().map(|count| *count > MOST_REPEATS).collect();
    if repeated.contains(&true) {
        without_pictures(nodes, &repeated);
    }
}

/// The text of nodes, for judging a line.
pub(crate) fn plain_text(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Element(element) => plain_text(&element.children, out),
            Node::Picture(_) => {}
        }
    }
}

/// Whether nodes are nothing but links, and the whitespace between them.
fn all_link(nodes: &[Node]) -> bool {
    let mut any = false;
    for node in nodes {
        match node {
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Element(element) if element.name == "a" => any = true,
            Node::Element(element) if matches!(element.name, "strong" | "em") => {
                if !all_link(&element.children) {
                    return false;
                }
                any = true;
            }
            _ => return false,
        }
    }
    any
}

const MONTH_WORDS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Whether a short date line names the day `date`, written `YYYY-MM-DD`:
/// its year, its month by name or number, and its day.
fn names_the_day(text: &str, date: &str) -> bool {
    let (Some(year), Some(month), Some(day)) = (
        date.get(..4),
        date.get(5..7).and_then(|month| month.parse::<usize>().ok()),
        date.get(8..10).and_then(|day| day.parse::<u32>().ok()),
    ) else {
        return false;
    };
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let numbers: Vec<u32> = words.iter().filter_map(|word| word.parse().ok()).collect();
    let named_month = MONTH_WORDS
        .get(month.wrapping_sub(1))
        .is_some_and(|name| words.iter().any(|word| word.starts_with(name)));
    let numbered_month = u32::try_from(month).is_ok_and(|month| numbers.contains(&month));
    words.contains(&year)
        && numbers.contains(&day)
        && (named_month || numbered_month)
        && is_date_line(text)
}

/// The most blocks of the body looked through for a date line that only
/// repeats the opening's date.
const DATE_REACH: usize = 12;

/// Leaves out a line near the top of the story that gives only the date the
/// opening already prints.
///
/// The header lines are looked at only until the story starts, and a page
/// that opens with a few sentences of introduction sets its date after them:
/// a long feature printed "December 12, 2024" as a paragraph of its own
/// under the introduction, right under the opening that said the same. Only
/// a line naming that very day, before the story's first picture or
/// heading, is taken: a diary's dated entries further down are its own.
pub fn drop_repeated_date(nodes: &mut Vec<Node>, published: &str) {
    let found = nodes.iter().take(DATE_REACH).position(|node| match node {
        Node::Element(element) if element.name == "p" => {
            let mut text = String::new();
            plain_text(&element.children, &mut text);
            text.trim().len() <= 60 && names_the_day(text.trim(), published)
        }
        _ => false,
    });
    let before_pictures = nodes.iter().take(found.unwrap_or(0)).all(|node| {
        !matches!(node, Node::Picture(_))
            && rank(node).is_none()
            && !matches!(node, Node::Element(element) if element.name == "figure")
    });
    if let (Some(at), true) = (found, before_pictures) {
        nodes.remove(at);
    }
}

/// Whether a short line is a date: a year, and a month by name or number.
fn is_date_line(text: &str) -> bool {
    let lower = text.to_lowercase();
    let has_year = lower
        .split(|c: char| !c.is_ascii_digit())
        .any(|digits| digits.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")));
    let has_month = lower
        .split(|c: char| !c.is_alphabetic())
        .any(|word| word.len() >= 3 && MONTH_WORDS.iter().any(|month| word.starts_with(month)))
        || lower.as_bytes().windows(3).any(|window| {
            window[0].is_ascii_digit()
                && matches!(window[1], b'-' | b'/' | b'.')
                && window[2].is_ascii_digit()
        });
    has_year && has_month && text.split_whitespace().count() <= 8
}

/// What the article printed above its first paragraph and the opening may
/// want to say, when the page's own description of itself left it out.
#[derive(Debug, Default)]
struct Header {
    dateline: Option<String>,
    credit: Option<String>,
}

/// How a line that tells the reader about the writer goes on after the
/// writer's name.
const BIO_VERBS: [&str; 8] = [
    "is", "was", "writes", "covers", "reports", "has", "edits", "leads",
];

/// The longest line about the writer taken for one: a sentence or two.
const BIO_LETTERS: usize = 320;

/// Whether a short line is how long the article takes to read.
fn is_reading_time(key: &str) -> bool {
    let mut words = key.split(' ');
    let counted = words
        .next()
        .is_some_and(|count| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()));
    let unit = words
        .next()
        .is_some_and(|unit| matches!(unit, "min" | "mins" | "minute" | "minutes"));
    let rest: Vec<&str> = words.collect();
    counted && unit && matches!(rest.as_slice(), [] | ["read"] | ["to", "read"])
}

/// How a line crediting the art that opens a story starts.
const ART_CREDITS: [&str; 8] = [
    "illustration by",
    "illustrations by",
    "photograph by",
    "photographs by",
    "photography by",
    "photo by",
    "photos by",
    "art by",
];

/// Whether a header paragraph is a stack of credits, one to a line: the
/// writer's name and who made the art over the story.
///
/// A magazine sets "By Alana Massey" and "Illustration by Ana Benaroya" in
/// one paragraph parted by a line break, under its title art. Weighed as one
/// line it is too long to be a byline and was printed as the story's first
/// paragraph. Each line is weighed on its own here, and the paragraph goes
/// only when every line is a credit and one of them names the writer.
fn credit_lines(children: &[Node], byline: Option<&str>) -> bool {
    let mut lines = vec![String::new()];
    for child in children {
        match child {
            Node::Element(element) if element.name == "br" => lines.push(String::new()),
            other => {
                if let Some(line) = lines.last_mut() {
                    plain_text(std::slice::from_ref(other), line);
                }
            }
        }
    }
    let lines: Vec<String> = lines
        .iter()
        .map(|line| comparable(line))
        .filter(|line| !line.is_empty())
        .collect();
    let names_writer = |line: &str| {
        line.split_whitespace().count() <= 6
            && match byline {
                Some(byline) => line == byline || line.strip_prefix("by ") == Some(byline),
                None => line.starts_with("by ") && !line.contains(['.', ':', '?']),
            }
    };
    let credits_art = |line: &str| {
        line.split_whitespace().count() <= 8
            && ART_CREDITS.iter().any(|start| line.starts_with(start))
    };
    lines.len() > 1
        && lines.iter().any(|line| names_writer(line))
        && lines
            .iter()
            .all(|line| names_writer(line) || credits_art(line))
}

/// Leaves out the article's own header lines that the opening already says:
/// a credit naming the author and the line about them under it, a dateline,
/// the standfirst, and a section label above the headline that is only a
/// link. Only the lines before the story starts are looked at, so the same
/// words later in the article are kept.
///
/// A dateline or a credit left out here is handed back, because on a page
/// that describes itself nowhere else these lines are the only place the
/// date and the writer are given.
fn drop_header_lines(nodes: &mut Vec<Node>, byline: Option<&str>, dek: Option<&str>) -> Header {
    let byline = byline.map(comparable).filter(|byline| !byline.is_empty());
    let dek = dek.map(comparable).filter(|dek| !dek.is_empty());
    let mut header = Header::default();
    let mut credited = false;
    let mut index = 0;
    while index < nodes.len() {
        let Node::Element(element) = &nodes[index] else {
            index += 1;
            continue;
        };
        // A lead photograph may sit above the header lines.
        if element.name == "figure" {
            index += 1;
            continue;
        }
        let mut text = String::new();
        plain_text(&element.children, &mut text);
        let key = comparable(&text);
        // The standfirst, set again as a heading or a paragraph.
        if (element.name == "p" || is_heading(element.name)) && dek.as_deref() == Some(key.as_str())
        {
            nodes.remove(index);
            continue;
        }
        if element.name != "p" {
            break;
        }
        // The line about the writer: their name and what they do, or what
        // they do alone, starting in lower case because the name above it
        // was the start of the sentence.
        let after_name = byline
            .as_deref()
            .and_then(|byline| key.strip_prefix(byline))
            .and_then(|rest| rest.trim_start().split(' ').next())
            .is_some_and(|verb| BIO_VERBS.contains(&verb));
        let after_credit = credited && text.trim_start().starts_with(char::is_lowercase);
        if key.len() <= BIO_LETTERS && (after_name || after_credit) {
            nodes.remove(index);
            continue;
        }
        // The story has started.
        if key.len() > 120 {
            break;
        }
        let names_writer = byline
            .as_deref()
            .is_some_and(|byline| key.contains(byline) && key.len() <= byline.len() + 24);
        let signed = byline.is_none()
            && key.starts_with("by ")
            && key.split(' ').count() <= 6
            && !key.contains(['.', ':', '?']);
        let label = key.len() <= 40 && all_link(&element.children);
        let dated = key.len() <= 60 && is_date_line(&key);
        if signed && header.credit.is_none() {
            let name: String = collapse_whitespace(text.trim()).chars().skip(3).collect();
            header.credit = Some(name.trim().to_owned());
        }
        if dated && header.dateline.is_none() {
            header.dateline = Some(collapse_whitespace(text.trim()));
        }
        let credits = credit_lines(&element.children, byline.as_deref());
        if names_writer || signed || label || dated || credits || is_reading_time(&key) {
            credited |= names_writer || signed;
            nodes.remove(index);
        } else {
            index += 1;
        }
    }
    header
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Elements that start a block of their own.
fn is_block(name: &str) -> bool {
    is_heading(name)
        || matches!(
            name,
            "p" | "ul"
                | "ol"
                | "li"
                | "dl"
                | "dt"
                | "dd"
                | "blockquote"
                | "pre"
                | "figure"
                | "figcaption"
                | "table"
                | "caption"
                | "thead"
                | "tbody"
                | "tfoot"
                | "tr"
                | "th"
                | "td"
                | "hr"
                | "div"
                | "section"
                | "article"
                | "main"
                | "header"
                | "details"
                | "summary"
                | "center"
                | "address"
                | "hgroup"
        )
}

/// Lowercased words of text with whitespace collapsed, for comparing.
pub(crate) fn comparable(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(character);
            space = false;
        }
    }
    out
}

fn words_of(value: &str) -> impl Iterator<Item = String> + '_ {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
}

/// The furniture words in a class or an id.
fn furniture_words(value: &str) -> impl Iterator<Item = &'static str> + '_ {
    words_of(value).filter_map(|word| FURNITURE_WORDS.iter().copied().find(|known| *known == word))
}

fn is_cookie_notice(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    COOKIE_NOTICES.iter().any(|notice| lower.contains(notice))
}

/// Whether the element's class or id names a cookie notice.
pub(crate) fn names_a_cookie_notice(node: &NodeRef<'_>) -> bool {
    [node.attr("class"), node.attr("id")]
        .iter()
        .flatten()
        .any(|value| is_cookie_notice(value))
}

/// Whether the element's class or id names furniture. Only what the name
/// says: whether the element is furniture is [`Walk::furniture`]'s to judge.
pub(crate) fn names_furniture(node: &NodeRef<'_>) -> bool {
    [node.attr("class"), node.attr("id")]
        .iter()
        .flatten()
        .any(|value| furniture_words(value).next().is_some() || is_cookie_notice(value))
}

/// Elements an article is written in, as against the boxes a page is laid
/// out with. A class on one of these says how the page treats the words
/// more often than what the words are.
fn is_written_in(name: &str) -> bool {
    name == "p"
        || is_heading(name)
        || matches!(
            name,
            "blockquote"
                | "ul"
                | "ol"
                | "li"
                | "dl"
                | "dt"
                | "dd"
                | "figure"
                | "figcaption"
                | "pre"
                | "table"
        )
}

/// Letters of an element's text that sit inside links.
fn linked_letters(node: &NodeRef<'_>) -> usize {
    node.descendants_it()
        .filter(|inner| inner.node_name().as_deref() == Some("a"))
        .map(|link| letters(&link))
        .sum()
}

/// Whether a paragraph reads as the story rather than as a label or a line
/// pointing somewhere else: long enough to be a couple of sentences, and
/// mostly not link.
fn is_running_prose(node: &NodeRef<'_>) -> bool {
    let all = letters(node);
    all >= PROSE_LETTERS && linked_letters(node) * 4 <= all
}

/// The furniture words this article hangs on its own prose.
///
/// Found before the walk, because the first paragraph so marked has to be
/// kept as surely as the fortieth.
fn words_on_prose(root: &NodeRef<'_>) -> Vec<&'static str> {
    let mut counted: Vec<(&'static str, usize)> = Vec::new();
    for node in root.descendants_it() {
        if node.node_name().as_deref() != Some("p") {
            continue;
        }
        let Some(class) = node.attr("class") else {
            continue;
        };
        let mut words: Vec<&'static str> = furniture_words(&class).collect();
        if words.is_empty() || !is_running_prose(&node) {
            continue;
        }
        words.sort_unstable();
        words.dedup();
        for word in words {
            match counted.iter_mut().find(|(known, _)| *known == word) {
                Some((_, paragraphs)) => *paragraphs += 1,
                None => counted.push((word, 1)),
            }
        }
    }
    counted
        .into_iter()
        .filter(|(_, paragraphs)| *paragraphs >= PROSE_PARAGRAPHS)
        .map(|(word, _)| word)
        .collect()
}

/// The letters and digits of text, lowercased, for comparing an id with the
/// heading it was made from whatever the generator did with the rest.
fn squashed(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Whether an id only spells the element's own heading.
///
/// Site generators give every heading, or the section around it, an id made
/// from its title so that it can be linked to. A chapter called "Comments"
/// in a style guide then has the id `comments`, which names nothing but the
/// chapter. The heading's number in front and a counter the generator added
/// behind are allowed for.
fn is_own_anchor(node: &NodeRef<'_>, name: &str, id: &str) -> bool {
    let heading = if is_heading(name) {
        Some(*node)
    } else if matches!(name, "section" | "div" | "article") {
        node.element_children()
            .into_iter()
            .next()
            .filter(|first| first.node_name().as_deref().is_some_and(is_heading))
    } else {
        None
    };
    let Some(heading) = heading else {
        return false;
    };
    let spelled = squashed(id);
    let said = squashed(&heading.text());
    if spelled.is_empty() {
        return false;
    }
    let digit = |c: char| c.is_ascii_digit();
    let (bare_spelled, bare_said) = (
        spelled.trim_end_matches(digit),
        said.trim_start_matches(digit),
    );
    spelled == said || (!bare_spelled.is_empty() && bare_spelled == bare_said)
}

/// Letters in an element's text, ignoring whitespace.
fn letters(node: &NodeRef<'_>) -> usize {
    node.text().chars().filter(|c| !c.is_whitespace()).count()
}

/// The text of a line with trailing punctuation removed, for matching
/// against the furniture lines.
fn line_key(text: &str) -> String {
    comparable(text)
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c == '…')
        .to_owned()
}

/// The fewest words a preformatted block has to hold to be taken for prose
/// set as plain text rather than for code or a poem: a book, or a chapter.
const PROSE_PRE_WORDS: usize = 1000;

/// The most of a block's letters and marks that may be the brackets and
/// operators code is written with, in thousandths, for it to be prose.
const PROSE_PRE_CODE_MARKS: usize = 5;

/// The paragraphs of a preformatted block that is prose rather than code.
///
/// A library's "full text" page sets a whole book in one preformatted block,
/// wrapped at the width of the scan with its paragraphs parted by blank
/// lines. Kept as it was, the book read as a grey box of fixed-width type
/// with every line broken where the scan broke it. A block that long with
/// almost none of the marks code is written with is read as paragraphs
/// instead; a listing, or a poem set in its own lines, is far shorter or
/// full of those marks and is kept as it is.
fn prose_paragraphs(text: &str) -> Option<Vec<String>> {
    if text.split_whitespace().count() < PROSE_PRE_WORDS {
        return None;
    }
    let marks = text.chars().filter(|c| !c.is_whitespace()).count().max(1);
    let code = text
        .chars()
        .filter(|c| {
            matches!(
                c,
                '{' | '}' | '[' | ']' | ';' | '=' | '<' | '>' | '|' | '\\' | '$'
            )
        })
        .count();
    if code * 1000 > marks * PROSE_PRE_CODE_MARKS {
        return None;
    }
    let mut paragraphs = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(
                    current
                        .join(" ")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(
            current
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let paragraphs = reflowed(paragraphs);
    (paragraphs.len() > 1).then_some(paragraphs)
}

/// The longest line, in digits, taken for a page's number when it stands
/// alone between paragraphs.
const PAGE_NUMBER_DIGITS: usize = 4;

/// Paragraphs of text parted by blank lines, put back together where a
/// blank line fell inside a sentence.
///
/// A scanned book's text keeps the scan's page breaks as blank lines, often
/// with the page's number on a line of its own, so a sentence ran "until
/// it drowns. A few" in one paragraph and "insects, such as water-beetles"
/// in the next, with "199" between. A line of nothing but a page's number
/// is left out, and a paragraph that stops without ending its sentence is
/// joined to the next when that one starts with a small letter, as no new
/// paragraph does.
pub(crate) fn reflowed(paragraphs: Vec<String>) -> Vec<String> {
    let mut joined: Vec<String> = Vec::with_capacity(paragraphs.len());
    for paragraph in paragraphs {
        let line = paragraph.trim();
        let page_number = !line.is_empty()
            && line.len() <= PAGE_NUMBER_DIGITS
            && line.chars().all(|c| c.is_ascii_digit());
        if page_number {
            continue;
        }
        let goes_on = joined.last().is_some_and(|before| {
            before
                .chars()
                .last()
                .is_some_and(|last| last.is_alphanumeric() || matches!(last, ',' | ';' | '-'))
        }) && line.chars().next().is_some_and(char::is_lowercase);
        match joined.last_mut() {
            Some(before) if goes_on => {
                before.push(' ');
                before.push_str(line);
            }
            _ => joined.push(paragraph),
        }
    }
    joined
}

/// Whether a short line, lowercased, is a publication asking its reader to
/// pay or sign up: by [`PITCHES`] anywhere, or by [`PITCH_OPENINGS`] at the
/// start of one of its sentences.
fn is_a_pitch(key: &str) -> bool {
    PITCHES.iter().any(|pitch| key.contains(pitch))
        || key
            .split(['.', '!', '?'])
            .map(str::trim_start)
            .any(|sentence| {
                PITCH_OPENINGS
                    .iter()
                    .any(|opening| sentence.starts_with(opening))
            })
}

/// The button that asks a search engine to show more of a publication, which
/// each words in its own way: "Add as a preferred source on Google".
const PREFERRED: &str = "preferred source";

/// The longest such a button is, with what it says of opening a new tab.
const PREFERRED_BYTES: usize = 90;

/// Whether a line on the screen is the site speaking around its story: an
/// advertisement, a label or a pitch. Told by its words alone, for a line
/// that is not known by the element it stands in.
pub(crate) fn is_said_by_the_site(text: &str) -> bool {
    let key = line_key(text);
    let label = FURNITURE_LINES.contains(&key.as_str()) || is_reading_time(&key);
    label
        || key.starts_with("sponsored by")
        || (text.len() <= PITCH_BYTES && is_a_pitch(&key))
        || (text.len() <= PREFERRED_BYTES && key.contains(PREFERRED))
}

/// Whether a block is a single line of text: not a caption, which carries
/// the picture's credit beside whatever else the page put in it, and not a
/// box of several lines, where a note that the story is an excerpt from a
/// book can sit beside the pitch and would go with it.
fn is_one_line(node: &NodeRef<'_>) -> bool {
    !node.is_any_of("figcaption, figure")
        && !node.ancestors_it(None).any(|outer| outer.is_any_of("figcaption, figure"))
        && !node.descendants().iter().any(|inner| {
            inner.is_any_of("p, div, li, ul, ol, figure, figcaption, section, blockquote, h1, h2, h3, h4, h5, h6")
        })
}

/// Whether a block is a line pointing at other stories, or a label.
fn is_furniture_line(node: &NodeRef<'_>) -> bool {
    let text = node.text();
    // Labels and pointers are a line or two; anything longer is prose.
    if text.len() > 400 {
        return false;
    }
    let key = line_key(&text);
    if key.is_empty() {
        return false;
    }
    if FURNITURE_LINES.contains(&key.as_str()) || is_reading_time(&key) {
        return true;
    }
    let asks = (text.len() <= PITCH_BYTES && is_a_pitch(&key))
        || (text.len() <= PREFERRED_BYTES && key.contains(PREFERRED));
    let owns = ["copyright \u{a9}", "copyright (c)", "\u{a9}"]
        .iter()
        .any(|start| key.starts_with(start))
        && key.contains("all rights reserved");
    if (asks || owns) && is_one_line(node) {
        return true;
    }
    if text.len() <= 240
        && KEEP_IN_TOUCH_STARTS
            .iter()
            .any(|start| key.starts_with(start))
        && KEEP_IN_TOUCH_MENTIONS
            .iter()
            .any(|mention| key.contains(mention))
    {
        return true;
    }
    if ELSEWHERE_PREFIXES
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        let linked: usize = node
            .descendants()
            .iter()
            .filter(|child| child.node_name().as_deref() == Some("a"))
            .map(|link| link.text().chars().count())
            .sum();
        let total = text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let linked_letters = linked.min(total);
        return linked_letters * 2 >= total;
    }
    false
}

fn number(value: Option<&str>) -> Option<u32> {
    let value = value?;
    let digits: String = value
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Splits a `srcset` into addresses and the width each stands for.
///
/// A width descriptor (`800w`) is taken at its word; a density descriptor
/// (`2x`) is turned into a width using the width the page drew the picture
/// at, or a typical column width when it did not say.
fn source_set(value: &str, drawn_width: Option<u32>) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        // An address runs to whitespace; a comma right after it ends the
        // candidate. Commas inside an address are part of it.
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let mut address = &rest[..end];
        rest = rest[end..].trim_start();
        let mut descriptor = "";
        if let Some(stripped) = address.strip_suffix(',') {
            address = stripped;
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            descriptor = rest[..end].trim();
            rest = &rest[end..];
        }
        rest = rest.trim_start_matches(',').trim_start();
        if address.is_empty() {
            continue;
        }
        let base = drawn_width.unwrap_or(600);
        let width = if let Some(width) = descriptor.strip_suffix('w') {
            width.trim().parse().unwrap_or(base)
        } else if let Some(density) = descriptor.strip_suffix('x') {
            let density: f32 = density.trim().parse().unwrap_or(1.0);
            // A density is a small positive number; anything else is noise.
            let density = density.clamp(0.25, 4.0);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "a clamped density times a picture width is a small positive number"
            )]
            let width = (base as f32 * density) as u32;
            width
        } else {
            base
        };
        out.push((address.to_owned(), width));
    }
    out
}

/// Every source the page offers for an `img`, with the width each stands for,
/// and apart from them those that are taken only when there are no others.
/// Earlier entries win ties, so a lazy page's real source beats the
/// placeholder in `src`.
fn sources(
    image: &NodeRef<'_>,
    picture: Option<&NodeRef<'_>>,
    width: Option<u32>,
) -> [Vec<(String, u32)>; 2] {
    let mut candidates: Vec<(String, u32)> = Vec::new();
    let mut slow: Vec<(String, u32)> = Vec::new();
    if let Some(picture) = picture {
        for source in picture.children() {
            if source.node_name().as_deref() != Some("source") {
                continue;
            }
            let kind = source.attr("type");
            let kind = kind.map(|kind| kind.trim().to_ascii_lowercase());
            let into = match kind.as_deref() {
                None
                | Some("image/jpeg" | "image/jpg" | "image/png" | "image/webp" | "image/gif") => {
                    &mut candidates
                }
                Some("image/avif") => &mut slow,
                Some(_) => continue,
            };
            for set in SOURCE_SETS {
                if let Some(value) = source.attr(set) {
                    into.extend(source_set(&value, width));
                }
            }
        }
    }
    for lazy in LAZY_SOURCES {
        if let Some(value) = image.attr(lazy) {
            candidates.push((value.trim().to_owned(), width.unwrap_or(1)));
        }
    }
    for set in SOURCE_SETS {
        if let Some(value) = image.attr(set) {
            candidates.extend(source_set(&value, width));
        }
    }
    if let Some(value) = image.attr("src") {
        candidates.push((value.trim().to_owned(), width.unwrap_or(1)));
    }
    [candidates, slow]
}

/// Whether an address names the format that takes a reader longest, so that any
/// other one is taken before it.
fn slow_format(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("avif"))
}

/// Whether an address names a format the pipeline cannot decode.
fn unreadable_format(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["svg", "svgz"]
                .iter()
                .any(|unreadable| extension.eq_ignore_ascii_case(unreadable))
        })
}

/// Whether an address is a known tracker rather than a picture.
fn is_tracker(address: &str) -> bool {
    const TRACKERS: [&str; 10] = [
        "/pixel",
        "pixel.",
        "/beacon",
        "/tracking",
        "/track/",
        "1x1.",
        "spacer.gif",
        "blank.gif",
        "facebook.com/tr",
        "doubleclick.net",
    ];
    let lower = address.to_ascii_lowercase();
    TRACKERS.iter().any(|tracker| lower.contains(tracker))
}

/// Whether an image names its picture somewhere other than `src`, as a
/// page that loads pictures late does.
pub(crate) fn names_a_source(image: &NodeRef<'_>) -> bool {
    LAZY_SOURCES.iter().chain(SOURCE_SETS.iter()).any(|name| {
        image
            .attr(name)
            .is_some_and(|value| !value.trim().is_empty())
    })
}

/// Whether an address names a stand-in rather than a picture, going by its
/// file name alone so that a folder called `placeholder` condemns nothing.
fn is_stand_in(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    STAND_INS.iter().any(|word| file.contains(word))
}

/// Whether an address names the site's own mark, going by a whole word of
/// its file name. A page sets its mark in the story to head a box asking
/// for a subscription, and it came out as the first picture of the book,
/// as large as a photograph. Asked only of a picture with nothing said
/// about it: a story about a mark describes the one it shows.
fn is_a_mark(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    file.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| matches!(word, "logo" | "logos" | "wordmark" | "favicon"))
}

/// Whether an address is no picture of the story's, whatever is at it: a
/// format the reader cannot draw, a counter, a stand-in for a picture that
/// a script would have fetched, or the site's mark with nothing said of it.
fn is_no_picture(address: &str, alt: &str) -> bool {
    unreadable_format(address)
        || is_tracker(address)
        || is_stand_in(address)
        || (alt.trim().is_empty() && is_a_mark(address))
}

/// Whether the page says it draws an image small: every width its `sizes`
/// lists is a sliver of the window or a few pixels. An illustration is told
/// to fill most of a column; a portrait beside a name is told to take a
/// twelfth of the window.
fn is_drawn_small(image: &NodeRef<'_>) -> bool {
    let Some(sizes) = image.attr("sizes") else {
        return false;
    };
    let mut any = false;
    for entry in sizes.split(',') {
        let Some(length) = entry.split_whitespace().last() else {
            continue;
        };
        let small = if let Some(share) = length.strip_suffix("vw") {
            share
                .parse::<f64>()
                .is_ok_and(|share| share <= f64::from(ICON_WINDOW_SHARE))
        } else if let Some(pixels) = length.strip_suffix("px") {
            pixels
                .parse::<f64>()
                .is_ok_and(|pixels| pixels < f64::from(ICON_SIDE))
        } else {
            false
        };
        if !small {
            return false;
        }
        any = true;
    }
    any
}

/// Whether any element under `node` is one of `names`.
fn holds(node: &NodeRef<'_>, names: &[&str]) -> bool {
    node.descendants_it().any(|inner| {
        inner
            .node_name()
            .is_some_and(|name| names.contains(&&*name))
    })
}

/// Whether an element that is not itself a block has blocks inside it.
///
/// Old pages wrap a whole essay in a `font` or a `span`, and a page built
/// from nested boxes may be handed over with paragraphs inside a paragraph.
/// Read as a line, such a wrapper runs every paragraph in it together.
fn holds_blocks(node: &NodeRef<'_>) -> bool {
    node.descendants_it().any(|inner| {
        inner.node_name().is_some_and(|name| {
            is_heading(&name)
                || matches!(
                    &*name,
                    "p" | "div"
                        | "ul"
                        | "ol"
                        | "dl"
                        | "table"
                        | "pre"
                        | "blockquote"
                        | "figure"
                        | "figcaption"
                        | "hr"
                        | "section"
                        | "article"
                )
        })
    })
}

/// The `code` element a block holds and nothing else, when it is a listing
/// rather than a word of code in a sentence.
///
/// Not every page sets a listing in `pre`. Some write it as a `code`
/// element in a figure or a box of its own and keep its lines with a style
/// rule, which does not come along, and read as a line of prose the whole
/// listing ran together on one line. A figure that holds only code is a
/// listing however short; in a paragraph or a plain box it has to run over
/// more than one line to be told from a sentence that is all code.
fn lone_listing<'a>(node: &NodeRef<'a>, name: &str) -> Option<NodeRef<'a>> {
    if !matches!(name, "figure" | "div" | "p") {
        return None;
    }
    let mut found = None;
    for child in node.children() {
        if child.node_name().as_deref() == Some("code") {
            if found.is_some() {
                return None;
            }
            found = Some(child);
        } else if child.text().chars().any(char::is_alphanumeric)
            || (child.is_element() && holds(&child, &["img", "pre"]))
        {
            // Anything said beside the code makes the block more than a
            // listing. A mark with no letter or figure in it does not: the
            // glyph of an icon face that labels the listing's language is
            // a character on the page and says nothing.
            return None;
        }
    }
    found.filter(|code| {
        let text = code.text();
        let text = text.trim();
        !text.is_empty() && (name == "figure" || text.contains('\n'))
    })
}

/// Whether an element is marked as something to press.
fn is_pressed(node: &NodeRef<'_>) -> bool {
    node.attr("role")
        .is_some_and(|role| role.trim().eq_ignore_ascii_case("button"))
}

/// Whether an element is a control: a thing to press or fill in, not to
/// read. A tick box is left out of this, since a list of tasks is written
/// with them and is still a list.
fn is_control(node: &NodeRef<'_>, name: &str) -> bool {
    match name {
        "button" | "select" | "textarea" | "form" => true,
        "input" => !node.attr("type").is_some_and(|kind| {
            matches!(
                kind.trim().to_ascii_lowercase().as_str(),
                "checkbox" | "radio" | "hidden"
            )
        }),
        _ => is_pressed(node) && !holds(node, &["img", "picture"]),
    }
}

/// Whether a control has its paragraph or list item to itself, as against
/// sitting in a sentence: a word that opens a note when pressed is still a
/// word of the sentence.
///
/// Only the words set loose beside it count. A box that holds a paragraph
/// and, after it, a button holds no sentence the button is a word of.
fn stands_alone(control: &NodeRef<'_>) -> bool {
    let own = letters(control);
    let mut parent = control.parent();
    while let Some(node) = parent {
        if node.node_name().is_some_and(|name| is_block(&name)) {
            let loose: usize = node
                .children_it(false)
                .filter(|child| !child.node_name().is_some_and(|name| is_block(&name)))
                .map(|child| letters(&child))
                .sum();
            return loose < own + BESIDE_A_CONTROL;
        }
        parent = node.parent();
    }
    true
}

/// Whether an element has its line to itself: nothing but marks set loose
/// beside it in the block around it.
fn has_its_line(node: &NodeRef<'_>) -> bool {
    let own = letters(node);
    let mut parent = node.parent();
    while let Some(outer) = parent {
        if outer.node_name().is_some_and(|name| is_block(&name)) {
            let loose: usize = outer
                .children_it(false)
                .filter(|child| !child.node_name().is_some_and(|name| is_block(&name)))
                .map(|child| child.text().chars().filter(|c| c.is_alphanumeric()).count())
                .sum();
            let words: usize = node.text().chars().filter(|c| c.is_alphanumeric()).count();
            return loose <= words && own > 0;
        }
        parent = outer.parent();
    }
    true
}

/// Whether a box is built around a control: a button with the line or two
/// that says what it is for, as a page sets under a story to ask the reader
/// to follow its writer. Nothing in such a box is the story's, and nothing
/// in its name need say so.
fn is_control_box(node: &NodeRef<'_>, name: &str) -> bool {
    if !matches!(name, "div" | "section" | "ul" | "ol" | "li" | "header") {
        return false;
    }
    let pressed = node.descendants_it().any(|inner| {
        inner
            .node_name()
            .is_some_and(|inner_name| is_control(&inner, &inner_name))
            && stands_alone(&inner)
    });
    pressed
        && letters(node) <= CONTROL_BOX_LETTERS
        && !holds(
            node,
            &[
                "img",
                "picture",
                "pre",
                "table",
                "figure",
                "blockquote",
                "video",
                "iframe",
            ],
        )
}

/// Whether what a page calls a block says it holds the writer's name, and
/// the block is small enough to hold nothing else.
fn is_credit_block(node: &NodeRef<'_>, name: &str) -> bool {
    is_block(name)
        && PURPOSE_ATTRIBUTES.iter().any(|attribute| {
            node.attr(attribute).is_some_and(|value| {
                words_of(&value).any(|word| CREDIT_WORDS.contains(&word.as_str()))
            })
        })
        && letters(node) <= CREDIT_LETTERS
}

/// Whether a page keeps an element out of sight, or out of a reading aloud.
fn is_unread(node: &NodeRef<'_>) -> bool {
    if node.has_attr("hidden") || node.attr("aria-hidden").as_deref() == Some("true") {
        return true;
    }
    if node.attr("class").is_some_and(|class| {
        let class = class.to_ascii_lowercase();
        UNREAD_MARKS.iter().any(|mark| class.contains(mark))
    }) {
        return true;
    }
    node.attr("style").is_some_and(|style| {
        let style: String = style
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        style.contains("display:none") || style.contains("visibility:hidden")
    })
}

/// Whether a class says the element is the line under a picture, or the
/// credit set beside it.
pub(crate) fn names_a_caption(node: &NodeRef<'_>) -> bool {
    node.attr("class").is_some_and(|class| {
        words_of(&class).any(|word| {
            matches!(
                word.as_str(),
                "caption" | "figcaption" | "thumbcaption" | "credit"
            )
        })
    })
}

/// A caption met away from its picture, waiting for [`place_captions`] to
/// set it under the picture it follows. Never written out as it is.
fn loose_caption(line: Vec<Node>) -> Node {
    Node::Element(Element::new("figcaption", line))
}

/// Whether a node is a caption still waiting to be placed.
fn is_loose_caption(node: &Node) -> bool {
    matches!(node, Node::Element(element) if element.name == "figcaption")
}

/// Sets each caption the walk met away from a picture under the picture
/// before it, in every run of blocks outside a figure.
///
/// A page that lays out its opening in a grid gives the picture one cell
/// and its caption the next, and the walk, rebuilding one cell at a time,
/// never saw the two side by side: a magazine's caption came out as a line
/// of body text under its illustration, which the reader set as a centred
/// line at the top of the next page. Once the cells are flattened the
/// caption follows its picture directly, and is put in the figure there.
///
/// A caption that only says again the line before it is said once: a page
/// that letters the caption over a picture drawn by its style sheet, which
/// no book can show, sets the same words again under it. A credit that
/// runs on from a caption left out that way goes with it. A caption with
/// no picture before it and nothing to repeat is an ordinary line.
///
/// A page may also wrap the caption cell in a figure of its own, holding
/// the caption and no picture. That figure is only the caption's box, so
/// the caption inside is placed as if the box were not there; left in it,
/// a magazine's illustration credit was a figure with nothing to show and
/// was lost. A caption from such a box with no picture before it is the
/// caption of a picture the page draws some other way, a video or an
/// animation, and goes with that picture as the box did.
fn place_captions(nodes: &mut Vec<Node>) {
    let mut placed: Vec<Node> = Vec::with_capacity(nodes.len());
    let mut dropped = false;
    // Each node, and whether it came out of a caption's own box.
    let unboxed: Vec<(Node, bool)> = nodes
        .drain(..)
        .flat_map(|node| match node {
            Node::Element(figure) if is_a_caption_box(&figure) => figure
                .children
                .into_iter()
                .map(|child| (child, true))
                .collect(),
            node => vec![(node, false)],
        })
        .collect();
    for (node, boxed) in unboxed {
        if !is_loose_caption(&node) {
            dropped = false;
            let mut node = node;
            if let Node::Element(element) = &mut node {
                if element.name != "figure" {
                    place_captions(&mut element.children);
                }
            }
            placed.push(node);
            continue;
        }
        let Node::Element(caption) = node else {
            continue;
        };
        let line = caption.children;
        if !has_content(&line) {
            continue;
        }
        if dropped || repeats_the_line_before(&placed, &line) {
            dropped = true;
            continue;
        }
        if !caption_joins(&mut placed, &line) && !boxed {
            push_paragraph(line, &mut placed);
        }
    }
    *nodes = placed;
}

/// Whether a figure holds captions and nothing else.
fn is_a_caption_box(figure: &Element) -> bool {
    figure.name == "figure"
        && figure.children.iter().any(is_loose_caption)
        && figure.children.iter().all(|child| {
            is_loose_caption(child) || matches!(child, Node::Text(text) if text.trim().is_empty())
        })
}

/// Whether a line says the same words as the paragraph just before it.
fn repeats_the_line_before(placed: &[Node], line: &[Node]) -> bool {
    matches!(placed.last(), Some(Node::Element(before))
        if before.name == "p" && same_words(&before.children, line))
}

/// The pictures among nodes, however deep, in order.
fn pictures_in(nodes: Vec<Node>, out: &mut Vec<Node>) {
    for node in nodes {
        match node {
            Node::Picture(_) => out.push(node),
            Node::Element(element) => pictures_in(element.children, out),
            Node::Text(_) => {}
        }
    }
}

/// Sets a line under the picture that was just written, as its caption,
/// and answers whether there was one to set it under.
fn caption_joins(out: &mut Vec<Node>, line: &[Node]) -> bool {
    let caption = || Node::Element(Element::new("figcaption", line.to_vec()));
    match out.last_mut() {
        Some(Node::Picture(_)) => {
            let picture = out.pop().into_iter().collect::<Vec<_>>();
            let mut figure = Element::new("figure", picture);
            figure.children.push(caption());
            out.push(Node::Element(figure));
            true
        }
        Some(Node::Element(figure))
            if figure.name == "figure"
                && figure
                    .children
                    .iter()
                    .any(|child| matches!(child, Node::Picture(_)))
                && !figure.children.iter().any(
                    |child| matches!(child, Node::Element(inner) if inner.name == "figcaption"),
                ) =>
        {
            figure.children.push(caption());
            true
        }
        // The same caption a second time: a page that sets it once for a
        // narrow window and once for a wide one says it once to a reader.
        // Different words are the credit, set in a block of its own after
        // the caption, and run on after it.
        Some(Node::Element(figure))
            if figure.name == "figure"
                && figure
                    .children
                    .iter()
                    .any(|child| matches!(child, Node::Picture(_))) =>
        {
            for child in &mut figure.children {
                if let Node::Element(said) = child {
                    if said.name == "figcaption" {
                        if !says_already(&said.children, line) {
                            said.children.push(Node::Text(" ".to_owned()));
                            said.children.extend(line.iter().cloned());
                        }
                        return true;
                    }
                }
            }
            false
        }
        _ => false,
    }
}

/// Whether a caption already says the words of a credit set after it: a
/// photo agency named inside the caption's brackets and again on its own,
/// "(Copyright: Thinkstock) Thinkstock", is named once.
fn says_already(caption: &[Node], credit: &[Node]) -> bool {
    let words = |nodes: &[Node]| {
        let mut text = String::new();
        plain_text(nodes, &mut text);
        let words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        format!(" {} ", words.join(" "))
    };
    let credit = words(credit);
    credit.trim() != "" && words(caption).contains(&credit)
}

/// Whether two runs of inline content say the same words.
fn same_words(one: &[Node], other: &[Node]) -> bool {
    let said = |nodes: &[Node]| {
        let mut text = String::new();
        plain_text(nodes, &mut text);
        comparable(&text)
    };
    let one = said(one);
    !one.is_empty() && one == said(other)
}

/// Sorts what a figure holds into its pictures and the words beside them,
/// and answers whether it held nothing else. A figure may as well frame a
/// listing, a table or a quotation, and those are left as they were found.
fn sort_figure(nodes: Vec<Node>, pictures: &mut Vec<Node>, words: &mut Vec<Node>) -> bool {
    for node in nodes {
        match node {
            Node::Picture(_) => pictures.push(node),
            Node::Text(_) => words.push(node),
            Node::Element(element) => match element.name {
                "br" => words.push(Node::Text(" ".to_owned())),
                "p" | "figcaption" => {
                    words.push(Node::Text(" ".to_owned()));
                    if !sort_figure(element.children, pictures, words) {
                        return false;
                    }
                    words.push(Node::Text(" ".to_owned()));
                }
                "a" | "em" | "strong" | "small" | "code" | "sup" | "sub" => {
                    if has_picture(&element.children) {
                        if !sort_figure(element.children, pictures, words) {
                            return false;
                        }
                    } else {
                        words.push(Node::Element(element));
                    }
                }
                _ => return false,
            },
        }
    }
    true
}

/// A figure with its pictures first and one caption under them.
///
/// Pages set the photographer's credit, and often the caption itself, as
/// loose words beside the picture rather than in a `figcaption`. Left where
/// they were they came out as a paragraph of body text above or below the
/// picture, reading as part of the story. They are the caption when the
/// figure has none, and run on after it as the credit when it has.
fn arranged_figure(mut content: Vec<Node>, caption: Vec<Node>) -> Node {
    // A figure whose picture and caption were found in boxes inside it has
    // already been made, and is not wrapped in a second one.
    content.retain(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()));
    // A line the figure says twice, once for a narrow window and once for
    // a wide one, is said once. The first saying may already be the caption
    // of a figure made of a box inside this one.
    let mut lines: Vec<Vec<Node>> = vec![caption.clone()];
    for node in &content {
        if let Node::Element(inner) = node {
            if inner.name == "figure" {
                lines.extend(inner.children.iter().filter_map(|child| match child {
                    Node::Element(said) if said.name == "figcaption" => Some(said.children.clone()),
                    _ => None,
                }));
            }
        }
    }
    content.retain(|node| match node {
        Node::Element(line) if matches!(line.name, "p" | "figcaption") => {
            if lines.iter().any(|said| same_words(said, &line.children)) {
                false
            } else {
                lines.push(line.children.clone());
                true
            }
        }
        _ => true,
    });
    if !has_content(&caption) && content.len() == 1 {
        if let Some(Node::Element(inner)) = content.first() {
            if inner.name == "figure" {
                return content.remove(0);
            }
        }
    }
    let mut pictures = Vec::new();
    let mut words = Vec::new();
    let plain = sort_figure(content.clone(), &mut pictures, &mut words);
    let mut said = String::new();
    plain_text(&words, &mut said);
    if !plain || pictures.is_empty() || said.len() > CAPTION_LETTERS {
        let mut children = content;
        if has_content(&caption) {
            children.push(Node::Element(Element::new("figcaption", caption)));
        }
        return Node::Element(Element::new("figure", children));
    }
    let mut line = caption;
    if has_content(&words) && !says_already(&line, &words) {
        if has_content(&line) {
            line.push(Node::Text(" ".to_owned()));
            line.push(Node::Element(Element::new("small", words)));
        } else {
            line = words;
        }
    }
    let mut children = pictures;
    if has_content(&line) {
        children.push(Node::Element(Element::new("figcaption", line)));
    }
    Node::Element(Element::new("figure", children))
}

impl Walk<'_> {
    /// Block context: inline runs are gathered into paragraphs.
    fn flow(&mut self, children: &[NodeRef<'_>], depth: usize) -> Vec<Node> {
        self.blocks(children, depth, true)
    }

    /// Block context that leaves inline runs as they are, for list items,
    /// table cells and captions, which hold either.
    fn mixed(&mut self, children: &[NodeRef<'_>], depth: usize) -> Vec<Node> {
        self.blocks(children, depth, false)
    }

    fn blocks(&mut self, children: &[NodeRef<'_>], depth: usize, wrap: bool) -> Vec<Node> {
        let mut out = Vec::new();
        let mut run: Vec<Node> = Vec::new();
        for child in children {
            if child.is_text() {
                run.push(self.text(child));
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let name = child
                .node_name()
                .map(|name| name.to_string())
                .unwrap_or_default();
            if self.dropped(child, &name) {
                continue;
            }
            if is_block(&name) {
                flush(&mut run, &mut out, wrap);
                self.block(child, &name, depth + 1, &mut out);
            } else if depth < MAX_DEPTH
                && !matches!(name.as_str(), "img" | "picture" | "code" | "math")
                && !is_pressed(child)
                && holds_blocks(child)
            {
                // A wrapper that is not a block but holds some: its content
                // without it, so that the paragraphs inside stay paragraphs.
                flush(&mut run, &mut out, wrap);
                out.extend(self.blocks(&child.children(), depth + 1, wrap));
            } else {
                run.extend(self.inline(child, &name, depth + 1));
            }
        }
        flush(&mut run, &mut out, wrap);
        out
    }

    /// Whether a block is a line the page says around its story. Nobody's
    /// own document has any.
    fn is_said_around(&self, node: &NodeRef<'_>) -> bool {
        self.names != Names::Own && is_furniture_line(node)
    }

    fn dropped(&self, node: &NodeRef<'_>, name: &str) -> bool {
        if DROPPED.contains(&name) {
            if DROPPED_WORDS.contains(&name) {
                self.left_to_kind
                    .set(self.left_to_kind.get() + letters(node));
            }
            return true;
        }
        // Not counted as lost: what a page hides, the reader never saw.
        if is_unread(node) {
            return true;
        }
        if self.code > 0 {
            return false;
        }
        if self.is_a_part_of_the_page(node, name) {
            self.left_to_kind
                .set(self.left_to_kind.get() + letters(node));
            return true;
        }
        if self.furniture(node, name)
            || (self.names == Names::Trusted && is_credit_block(node, name))
        {
            self.left_to_names
                .set(self.left_to_names.get() + letters(node));
            return true;
        }
        false
    }

    /// Whether an element is one of the page's own working parts by what it
    /// is, whatever it is called: it carries the role of a menu or a side
    /// note, it is a control with a line to itself, or it is a box built
    /// around one. A wrapper that holds most of the article is the story
    /// whatever role it was given.
    fn is_a_part_of_the_page(&self, node: &NodeRef<'_>, name: &str) -> bool {
        if letters(node) * 2 > self.letters {
            return false;
        }
        let role = node.attr("role").is_some_and(|role| {
            FURNITURE_ROLES.contains(&role.trim().to_ascii_lowercase().as_str())
        });
        role || (is_control(node, name) && stands_alone(node)) || is_control_box(node, name)
    }

    /// Whether an element whose class or id names furniture is furniture.
    ///
    /// The name alone used to decide, and a magazine that marks each of its
    /// forty body paragraphs `paywall` came out as a book of one paragraph
    /// and some captions. So the name is weighed against the element:
    ///
    /// - a wrapper that holds most of the article is the story, whatever it
    ///   is called;
    /// - an id that only spells the element's own heading is an anchor, and
    ///   the section under it is judged part by part;
    /// - a word this page hangs on its own running prose says nothing about
    ///   the paragraphs, headings, lists and figures that carry it, though
    ///   on a `div` it still names a box: the same page that writes its
    ///   story in `p class="paywall"` puts its subscribe prompt in
    ///   `div class="paywall-barrier"`.
    fn furniture(&self, node: &NodeRef<'_>, name: &str) -> bool {
        if self.names != Names::Trusted {
            return false;
        }
        let class = node.attr("class");
        let id = node.attr("id").filter(|id| !is_own_anchor(node, name, id));
        let mut named = false;
        let mut only_prose_words = true;
        for value in [class.as_deref(), id.as_deref()].into_iter().flatten() {
            if is_cookie_notice(value) {
                named = true;
                only_prose_words = false;
            }
            for word in furniture_words(value) {
                named = true;
                only_prose_words &= self.prose_words.contains(&word);
            }
        }
        if !named || letters(node) * 2 > self.letters {
            return false;
        }
        !(only_prose_words && is_written_in(name))
    }

    fn text(&self, node: &NodeRef<'_>) -> Node {
        let text = node.text();
        if self.code > 0 {
            Node::Text(text.to_string())
        } else {
            Node::Text(collapse_whitespace(&text))
        }
    }

    /// Sets a block that is one thing whatever element holds it, and says
    /// whether it did: a picture that opens larger when pressed, which is
    /// the picture without the words that say how to press it, and a
    /// listing written without the element a listing is written in.
    fn set_apart(
        &mut self,
        node: &NodeRef<'_>,
        name: &str,
        children: &[NodeRef<'_>],
        depth: usize,
        out: &mut Vec<Node>,
    ) -> bool {
        if is_pressed(node) {
            pictures_in(self.mixed(children, depth), out);
            return true;
        }
        let Some(code) = lone_listing(node, name) else {
            return false;
        };
        self.code += 1;
        let text = preformatted(&code);
        self.code -= 1;
        out.push(Node::Element(Element::new("pre", vec![Node::Text(text)])));
        true
    }

    /// A preformatted block: kept as it is, or read as paragraphs when it is
    /// prose set as plain text ([`prose_paragraphs`]).
    fn preformatted_block(&mut self, node: &NodeRef<'_>, out: &mut Vec<Node>) {
        self.code += 1;
        let text = preformatted(node);
        self.code -= 1;
        if let Some(paragraphs) = prose_paragraphs(&text) {
            for paragraph in paragraphs {
                out.push(Node::Element(Element::new(
                    "p",
                    vec![Node::Text(paragraph)],
                )));
            }
        } else if !text.trim().is_empty() {
            out.push(Node::Element(Element::new("pre", vec![Node::Text(text)])));
        }
    }

    fn block(&mut self, node: &NodeRef<'_>, name: &str, depth: usize, out: &mut Vec<Node>) {
        if depth > MAX_DEPTH {
            out.push(Node::Element(Element::new(
                "p",
                vec![Node::Text(collapse_whitespace(&node.text()))],
            )));
            return;
        }
        let children = node.children();
        if self.set_apart(node, name, &children, depth, out) {
            return;
        }
        match name {
            "p" | "summary" | "address" => {
                if self.is_said_around(node) {
                    return;
                }
                if holds_blocks(node) {
                    out.extend(self.flow(&children, depth));
                    return;
                }
                if self.is_caption(node) {
                    if !self.captions_a_picture_left_out(node) {
                        out.push(loose_caption(self.caption_line(&children, depth)));
                    }
                    return;
                }
                let inline = self.phrasing(&children, depth);
                push_paragraph(inline, out);
            }
            heading if is_heading(heading) => {
                if comparable(&node.text()) == self.title || self.is_said_around(node) {
                    return;
                }
                // The headline is the one first-level heading.
                let name = match heading {
                    "h1" | "h2" => "h2",
                    "h3" => "h3",
                    "h4" => "h4",
                    "h5" => "h5",
                    _ => "h6",
                };
                out.push(Node::Element(Element::new(
                    name,
                    self.phrasing(&children, depth),
                )));
            }
            "ul" | "ol" => {
                if !self.is_said_around(node) {
                    out.push(self.list(node, name == "ol", depth));
                }
            }
            "li" => {
                // An item outside a list: keep it as a list of one.
                let content = self.mixed(&children, depth);
                out.push(Node::Element(Element::new(
                    "ul",
                    vec![Node::Element(Element::new("li", content))],
                )));
            }
            "dl" => out.push(Node::Element(self.definitions(node, depth))),
            "dt" | "dd" => {
                let inline = self.phrasing(&children, depth);
                push_paragraph(inline, out);
            }
            "blockquote" => {
                let content = self.flow(&children, depth);
                out.push(Node::Element(Element::new("blockquote", content)));
            }
            "pre" => self.preformatted_block(node, out),
            "figure" => out.extend(self.figure(node, depth)),
            "figcaption" | "caption" => {
                // Met outside a figure or table: the caption of the picture
                // it follows, or an ordinary line, once it is placed.
                if !self.captions_a_picture_left_out(node) {
                    out.push(loose_caption(self.caption_line(&children, depth)));
                }
            }
            "table" => self.table(node, depth, out),
            "thead" | "tbody" | "tfoot" | "tr" | "th" | "td" => {
                // Table parts outside a table: keep their text.
                out.extend(self.flow(&children, depth));
            }
            "hr" => out.push(Node::Element(Element::new("hr", Vec::new()))),
            _ => {
                // div, section, article and the other wrappers: their content
                // without them, unless the whole wrapper is a furniture line.
                if self.is_said_around(node) {
                    return;
                }
                if self.is_caption(node) && !holds_blocks(node) && !holds(node, &["img"]) {
                    if !self.captions_a_picture_left_out(node) {
                        out.push(loose_caption(self.caption_line(&children, depth)));
                    }
                    return;
                }
                out.extend(self.flow(&children, depth));
            }
        }
    }

    /// Whether a caption stands beside a picture that the book leaves out.
    ///
    /// The picture nearest before the caption, among the boxes before it
    /// and before each of the few boxes around it, is the one it captions.
    /// When the book leaves that picture out, as a stand-in, an icon or an
    /// ornament, the caption describes nothing the reader will see: the
    /// credit under the grey box a column showed in place of its picture,
    /// "Media Platforms Design Team", came out as the story's first line.
    fn captions_a_picture_left_out(&self, caption: &NodeRef<'_>) -> bool {
        let mut node = *caption;
        for _ in 0..3 {
            let mut before = node.prev_element_sibling();
            while let Some(sibling) = before {
                let image = std::iter::once(sibling)
                    .chain(sibling.descendants_it())
                    .filter(|inner| inner.has_name("img"))
                    .last();
                if let Some(image) = image {
                    return !self.shown.contains(&image.id);
                }
                before = sibling.prev_element_sibling();
            }
            match node.parent() {
                Some(parent) if !parent.is_any_of("body, article, main") => node = parent,
                _ => break,
            }
        }
        false
    }

    /// A caption's words, with a space between the parts a page sets side
    /// by side.
    ///
    /// A page writes the caption and the credit as two elements next to
    /// each other and parts them with its style sheet, which does not come
    /// along, so read as one line they ran together: "a neighborhood of
    /// food fanatics.Illustration by Leo Espinosa". A space goes between two
    /// neighbouring elements of the caption wherever neither brings one and
    /// the second starts a word. A caption whose parts sit in a single
    /// wrapper is read inside the wrapper.
    fn caption_line(&mut self, children: &[NodeRef<'_>], depth: usize) -> Vec<Node> {
        let mut children = children.to_vec();
        loop {
            let worded: Vec<&NodeRef<'_>> = children
                .iter()
                .filter(|child| !(child.is_text() && child.text().trim().is_empty()))
                .collect();
            match worded.as_slice() {
                [only]
                    if only.is_element() && only.is_any_of("span, div, p") && !is_unread(only) =>
                {
                    children = only.children();
                }
                _ => break,
            }
        }
        let mut line: Vec<Node> = Vec::new();
        let mut after_element = false;
        for child in &children {
            let part = self.phrasing(std::slice::from_ref(child), depth);
            let mut said = String::new();
            plain_text(&part, &mut said);
            if said.is_empty() {
                continue;
            }
            let mut before = String::new();
            plain_text(&line, &mut before);
            let runs_on = before
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_whitespace())
                && said.chars().next().is_some_and(char::is_alphanumeric);
            if child.is_element() && after_element && runs_on {
                line.push(Node::Text(" ".to_owned()));
            }
            after_element = child.is_element();
            line.extend(part);
        }
        line
    }

    /// Whether a block is named as a caption on a page whose names are
    /// believed, and is short enough to be one.
    ///
    /// A block may also be made of nothing but parts named as the caption
    /// and the credit: the extractor rewrites a caption's box as a plain
    /// paragraph and drops the box's class, and the names are left only on
    /// the two lines inside it.
    fn is_caption(&self, node: &NodeRef<'_>) -> bool {
        let made_of_captions = || {
            let mut parts = node
                .children()
                .into_iter()
                .filter(|child| !(child.is_text() && child.text().trim().is_empty()))
                .peekable();
            parts.peek().is_some() && parts.all(|part| part.is_element() && names_a_caption(&part))
        };
        self.names == Names::Trusted
            && node.text().len() <= CAPTION_LETTERS
            && (names_a_caption(node) || made_of_captions())
    }

    fn list(&mut self, node: &NodeRef<'_>, ordered: bool, depth: usize) -> Node {
        let mut items = Vec::new();
        for child in node.children() {
            let child_name = child
                .node_name()
                .map(|name| name.to_string())
                .unwrap_or_default();
            if child.is_element() && self.dropped(&child, &child_name) {
                continue;
            }
            let content = if child_name == "li" {
                self.mixed(&child.children(), depth + 1)
            } else if child.is_element() || child.is_text() {
                self.mixed(std::slice::from_ref(&child), depth + 1)
            } else {
                continue;
            };
            if has_content(&content) {
                items.push(Node::Element(Element::new("li", content)));
            }
        }
        let mut list = Element::new(if ordered { "ol" } else { "ul" }, items);
        if ordered {
            if let Some(start) = number(node.attr("start").as_deref()) {
                list.attributes.push(("start", start.to_string()));
            }
        }
        Node::Element(list)
    }

    fn definitions(&mut self, node: &NodeRef<'_>, depth: usize) -> Element {
        if depth > MAX_DEPTH {
            let text = Node::Text(collapse_whitespace(&node.text()));
            return Element::new("dl", vec![Node::Element(Element::new("dd", vec![text]))]);
        }
        let mut terms = Vec::new();
        for child in node.children() {
            match child.node_name().as_deref() {
                Some("dt") => terms.push(Node::Element(Element::new(
                    "dt",
                    self.phrasing(&child.children(), depth + 1),
                ))),
                Some("dd") => terms.push(Node::Element(Element::new(
                    "dd",
                    self.mixed(&child.children(), depth + 1),
                ))),
                // A term may be grouped with its definitions in a div.
                Some("div") => terms.extend(self.definitions(&child, depth + 1).children),
                _ => {}
            }
        }
        Element::new("dl", terms)
    }

    fn figure(&mut self, node: &NodeRef<'_>, depth: usize) -> Option<Node> {
        let mut content = Vec::new();
        let mut caption = Vec::new();
        for child in node.children() {
            if child.node_name().as_deref() == Some("figcaption") {
                // One line of caption, with a credit set in its own block
                // run on after it rather than broken out as a paragraph.
                let text = self.caption_line(&child.children(), depth + 1);
                if has_content(&text) && !same_words(&caption, &text) {
                    if !caption.is_empty() {
                        caption.push(Node::Text(" ".to_owned()));
                    }
                    caption.extend(text);
                }
            } else {
                content.extend(self.mixed(std::slice::from_ref(&child), depth + 1));
            }
        }
        // A figure left holding one link and nothing else stood where the
        // page loads a map or a chart, and the link is its stand-in. Set
        // as a line of its own it reads as a caption with no picture.
        if !has_picture(&content) && !has_content(&caption) && all_link(&content) {
            return None;
        }
        Some(arranged_figure(content, caption))
    }

    /// Sets the pictures a box of facts opens with above it, and answers how
    /// many of its rows that took.
    ///
    /// The box at the side of an encyclopedia's article starts with the
    /// article's name again and then its pictures, each in a row across the
    /// whole of it. In a cell a picture is as small as the cell is and its
    /// caption is one more line of the table.
    fn opening_of_a_box(
        &mut self,
        rows: &[NodeRef<'_>],
        depth: usize,
        out: &mut Vec<Node>,
    ) -> usize {
        let mut taken = 0;
        let mut pictures = 0;
        for row in rows {
            let cells = cells(row);
            let [cell] = cells.as_slice() else { break };
            if holds(cell, &["img", "picture"]) && letters(cell) < CAPTION_LETTERS {
                out.extend(self.mixed(&cell.children(), depth + 2));
                pictures += 1;
            } else if taken > 0 || squashed(&cell.text()) != squashed(&self.title) {
                break;
            }
            taken += 1;
        }
        // The name alone says what the table is of.
        if pictures == 0 {
            0
        } else {
            taken
        }
    }

    fn table(&mut self, node: &NodeRef<'_>, depth: usize, out: &mut Vec<Node>) {
        let mut caption = None;
        let mut rows: Vec<NodeRef<'_>> = Vec::new();
        for child in node.children() {
            match child.node_name().as_deref() {
                Some("caption") => caption = Some(child),
                Some("tr") => rows.push(child),
                Some("thead" | "tbody" | "tfoot") => {
                    rows.extend(
                        child
                            .children()
                            .into_iter()
                            .filter(|row| row.node_name().as_deref() == Some("tr")),
                    );
                }
                _ => {}
            }
        }
        // A table of one column with no header is a page using a table for
        // layout; its cells are the text, read in order. So is one with a
        // single row, which sets things side by side rather than under
        // headings, and one with a cell that holds a heading, another table
        // or pages of text: a page built in the cells of a table keeps its
        // story in one and its side column in the next, and read as a table
        // the whole story was one cell of one row.
        let plain = |cell: &NodeRef<'_>| cell.node_name().as_deref() == Some("td");
        let layout = rows.iter().all(|row| {
            let cells = cells(row);
            cells.len() <= 1 && cells.iter().all(plain)
        }) || (rows.len() == 1 && cells(&rows[0]).iter().all(plain))
            || rows.iter().any(|row| {
                cells(row).iter().any(|cell| {
                    letters(cell) > LAYOUT_CELL_LETTERS
                        || holds(cell, &["h1", "h2", "h3", "h4", "h5", "h6", "table"])
                })
            });
        if layout {
            for row in &rows {
                for cell in cells(row) {
                    out.extend(self.flow(&cell.children(), depth + 1));
                }
            }
            return;
        }
        let lifted = self.opening_of_a_box(&rows, depth, out);
        let rows = &rows[lifted..];
        let mut body = Vec::new();
        if let Some(caption) = caption {
            let text = self.phrasing(&caption.children(), depth + 1);
            if has_content(&text) {
                body.push(Node::Element(Element::new("caption", text)));
            }
        }
        let mut table_rows = Vec::new();
        for row in rows {
            let mut row_cells = Vec::new();
            for cell in cells(row) {
                let header = cell.node_name().as_deref() == Some("th");
                let mut element = Element::new(
                    if header { "th" } else { "td" },
                    self.mixed(&cell.children(), depth + 2),
                );
                for span in ["colspan", "rowspan"] {
                    if let Some(count) =
                        number(cell.attr(span).as_deref()).filter(|count| *count > 1)
                    {
                        element.attributes.push((span, count.min(64).to_string()));
                    }
                }
                row_cells.push(Node::Element(element));
            }
            if !row_cells.is_empty() {
                table_rows.push(Node::Element(Element::new("tr", row_cells)));
            }
        }
        if table_rows.is_empty() {
            return;
        }
        body.push(Node::Element(Element::new("tbody", table_rows)));
        out.push(Node::Element(Element::new("table", body)));
    }

    /// Inline context.
    fn phrasing(&mut self, children: &[NodeRef<'_>], depth: usize) -> Vec<Node> {
        if depth > MAX_DEPTH {
            let text: String = children
                .iter()
                .map(|child| child.text().to_string())
                .collect();
            return vec![Node::Text(collapse_whitespace(&text))];
        }
        let mut out = Vec::new();
        for child in children {
            if child.is_text() {
                out.push(self.text(child));
            } else if child.is_element() {
                let name = child
                    .node_name()
                    .map(|name| name.to_string())
                    .unwrap_or_default();
                if self.dropped(child, &name) {
                    continue;
                }
                if is_block(&name) {
                    // A block inside a line, which browsers allow: keep its
                    // words, set apart from the ones around them.
                    out.push(Node::Text(" ".to_owned()));
                    out.extend(self.phrasing(&child.children(), depth + 1));
                    out.push(Node::Text(" ".to_owned()));
                } else {
                    out.extend(self.inline(child, &name, depth + 1));
                }
            }
        }
        out
    }

    fn inline(&mut self, node: &NodeRef<'_>, name: &str, depth: usize) -> Vec<Node> {
        if depth > MAX_DEPTH {
            return vec![Node::Text(collapse_whitespace(&node.text()))];
        }
        let children = node.children();
        if is_pressed(node) && holds(node, &["img", "picture"]) {
            let mut pictures = Vec::new();
            pictures_in(self.phrasing(&children, depth), &mut pictures);
            return pictures;
        }
        let wrap = |name: &'static str, children: Vec<Node>| {
            if has_content(&children) {
                vec![Node::Element(Element::new(name, children))]
            } else {
                children
            }
        };
        match name {
            "img" => self.picture(node, None).into_iter().collect(),
            "picture" => {
                let image = children
                    .iter()
                    .find(|child| child.node_name().as_deref() == Some("img"));
                match image {
                    Some(image) => self.picture(image, Some(node)).into_iter().collect(),
                    None => Vec::new(),
                }
            }
            "br" => vec![Node::Element(Element::new("br", Vec::new()))],
            "a" => {
                // A permalink marker beside a heading (#, ¶ or §) points at
                // the heading itself and says nothing.
                let in_page = node
                    .attr("href")
                    .is_some_and(|href| href.trim().starts_with('#'));
                let marker = in_page
                    && node.text().chars().all(|c| {
                        c.is_whitespace() || matches!(c, '#' | '\u{b6}' | '\u{a7}' | '\u{1f517}')
                    });
                // A link that says what a furniture line says, within the
                // page or on a line of its own, is that furniture: "Skip to
                // main content" was the only text on a page that filled
                // itself in with scripts, and went out as its book.
                if marker || ((in_page || has_its_line(node)) && self.is_said_around(node)) {
                    return Vec::new();
                }
                let inner = self.phrasing(&children, depth);
                let target = node
                    .attr("href")
                    .and_then(|href| {
                        let href = href.trim();
                        // A link within the page points at an anchor this
                        // book does not keep.
                        (!href.starts_with('#')).then(|| address::resolve(self.page, href))
                    })
                    .flatten();
                let only_pictures = inner.iter().all(|child| match child {
                    Node::Picture(_) => true,
                    Node::Text(text) => text.trim().is_empty(),
                    Node::Element(_) => false,
                });
                match target {
                    // A picture that links to a larger copy of itself is the
                    // picture; there is nothing to follow on a reader.
                    Some(target) if !only_pictures => {
                        let mut link = Element::new("a", inner);
                        link.attributes.push(("href", target));
                        vec![Node::Element(link)]
                    }
                    _ => inner,
                }
            }
            "em" | "i" | "dfn" | "var" => {
                let inner = self.phrasing(&children, depth);
                wrap("em", inner)
            }
            "strong" | "b" => {
                let inner = self.phrasing(&children, depth);
                wrap("strong", inner)
            }
            "code" | "kbd" | "samp" | "tt" => {
                self.code += 1;
                let inner = vec![Node::Text(node.text().to_string())];
                self.code -= 1;
                wrap("code", inner)
            }
            "sup" | "sub" | "small" => {
                let inner = self.phrasing(&children, depth);
                let name = match name {
                    "sup" => "sup",
                    "sub" => "sub",
                    _ => "small",
                };
                wrap(name, inner)
            }
            "q" => {
                let mut inner = vec![Node::Text("\u{201c}".to_owned())];
                inner.extend(self.phrasing(&children, depth));
                inner.push(Node::Text("\u{201d}".to_owned()));
                inner
            }
            "math" => vec![formula(node, &children, self.formulas)],
            _ => self.phrasing(&children, depth),
        }
    }

    /// The picture an `img` stands for, if it is one worth fetching.
    fn picture(&mut self, image: &NodeRef<'_>, picture: Option<&NodeRef<'_>>) -> Option<Node> {
        let width = number(image.attr("width").as_deref());
        let height = number(image.attr("height").as_deref());
        let alt = image
            .attr("alt")
            .map(|alt| collapse_whitespace(alt.trim()))
            .unwrap_or_default();
        let classes = image
            .attr("class")
            .map(|class| class.to_ascii_lowercase())
            .unwrap_or_default();
        // An emoji drawn as a picture is a character; keep the character.
        if words_of(&classes).any(|word| word == "emoji" || word == "smiley") {
            return (!alt.is_empty()).then_some(Node::Text(alt));
        }
        if words_of(&classes).any(|word| NOT_A_PICTURE_CLASSES.contains(&word.as_str())) {
            return None;
        }
        let described = alt.to_lowercase();
        if PORTRAIT_ALTS.iter().any(|end| described.ends_with(end)) || is_drawn_small(image) {
            return None;
        }
        if width.is_some_and(|width| width < STRIP_SIDE)
            || height.is_some_and(|height| height < STRIP_SIDE)
        {
            return None;
        }
        // The headline drawn as a picture of lettering, which the opening
        // sets in type.
        if height.is_some_and(|height| height <= LETTERING_HEIGHT) && comparable(&alt) == self.title
        {
            return None;
        }
        let declared: Vec<u32> = [width, height].into_iter().flatten().collect();
        if !declared.is_empty() && declared.iter().all(|side| *side < ICON_SIDE) {
            return None;
        }
        if alt.is_empty() && is_an_ornament(width, height) {
            return None;
        }

        let [candidates, slow] = sources(image, picture, width);
        let usable = |all: Vec<(String, u32)>| -> Vec<(String, u32)> {
            all.into_iter()
                .filter_map(|(source, width)| {
                    address::resolve(self.page, &source).map(|address| (address, width))
                })
                .filter(|(address, _)| !is_no_picture(address, &alt))
                .collect()
        };
        let mut resolved = usable(candidates);
        if resolved.iter().any(|(address, _)| !slow_format(address)) {
            resolved.retain(|(address, _)| !slow_format(address));
        } else {
            resolved.extend(usable(slow));
        }
        let large_enough = resolved
            .iter()
            .filter(|(_, width)| *width >= WANTED_WIDTH)
            .min_by_key(|(_, width)| *width);
        let chosen = large_enough.or_else(|| {
            // The widest, keeping the first of equals.
            resolved.iter().rev().max_by_key(|(_, width)| *width)
        })?;
        let address = chosen.0.clone();
        let known = self
            .pictures
            .iter()
            .position(|known| known.address == address);
        let index = known.unwrap_or_else(|| {
            self.pictures.push(Picture {
                address,
                alt,
                opening: false,
            });
            self.pictures.len() - 1
        });
        self.shown.push(image.id);
        Some(Node::Picture(index))
    }
}

/// A table row's cells.
fn cells<'a>(row: &NodeRef<'a>) -> Vec<NodeRef<'a>> {
    row.children()
        .into_iter()
        .filter(|cell| matches!(cell.node_name().as_deref(), Some("td" | "th")))
        .collect()
}

/// Collects a `pre` block's text, keeping its line breaks.
///
/// Walked with a stack rather than by recursion, since a listing's markup is
/// only as shallow as the page chose to make it. The edges are trimmed once,
/// for the whole block: trimming each highlighted span would join the lines
/// that a span happened to end.
fn preformatted(node: &NodeRef<'_>) -> String {
    let mut out = String::new();
    let mut pending: Vec<NodeRef<'_>> = node.children().into_iter().rev().collect();
    while let Some(next) = pending.pop() {
        if next.is_text() {
            out.push_str(&next.text());
        } else if next.node_name().as_deref() == Some("br") {
            out.push('\n');
        } else if next.is_element() {
            pending.extend(next.children().into_iter().rev());
        }
    }
    out.trim_matches('\n').to_owned()
}

/// Ends an inline run, as a paragraph in block context.
fn flush(run: &mut Vec<Node>, out: &mut Vec<Node>, wrap: bool) {
    if run.is_empty() {
        return;
    }
    let inline = std::mem::take(run);
    if wrap {
        push_paragraph(inline, out);
    } else if has_content(&inline) {
        out.extend(inline);
    }
}

/// Parts a line wherever it breaks twice in a row.
///
/// Two line breaks are how a page without paragraph markup ends a
/// paragraph, and how a poem ends a verse. One break is a new line in the
/// same paragraph and is left alone.
fn split_at_breaks(inline: Vec<Node>) -> Vec<Vec<Node>> {
    let mut parts = vec![Vec::new()];
    let mut held: Vec<Node> = Vec::new();
    let mut breaks = 0;
    for node in inline {
        let is_break = matches!(&node, Node::Element(element) if element.name == "br");
        let is_space = matches!(&node, Node::Text(text) if text.trim().is_empty());
        if is_break {
            breaks += 1;
            held.push(node);
            continue;
        }
        if is_space && breaks > 0 {
            held.push(node);
            continue;
        }
        if breaks >= 2 {
            held.clear();
            parts.push(Vec::new());
        }
        breaks = 0;
        if let Some(part) = parts.last_mut() {
            part.append(&mut held);
            part.push(node);
        }
    }
    parts
}

/// Adds the paragraphs a line makes once it is parted at its double breaks.
fn push_paragraph(inline: Vec<Node>, out: &mut Vec<Node>) {
    for part in split_at_breaks(inline) {
        push_one_paragraph(part, out);
    }
}

/// Adds a paragraph, or the pictures alone when a paragraph held nothing
/// else, so a picture is never set inside an empty line. A line of nothing
/// but ornaments is a break between sections when there are three or more
/// of them and nothing at all when there are fewer.
fn push_one_paragraph(inline: Vec<Node>, out: &mut Vec<Node>) {
    if !has_content(&inline) {
        return;
    }
    if !has_picture(&inline) {
        let mut text = String::new();
        plain_text(&inline, &mut text);
        let mut marks = text.chars().filter(|c| !c.is_whitespace());
        if marks.clone().all(|mark| ORNAMENTS.contains(&mark)) {
            if marks.nth(2).is_some() {
                out.push(Node::Element(Element::new("hr", Vec::new())));
            }
            return;
        }
    }
    let only_pictures = inline.iter().all(|node| match node {
        Node::Picture(_) => true,
        Node::Text(text) => text.trim().is_empty(),
        Node::Element(element) => element.name == "br",
    });
    if only_pictures {
        out.extend(
            inline
                .into_iter()
                .filter(|node| matches!(node, Node::Picture(_))),
        );
    } else {
        out.push(Node::Element(Element::new("p", inline)));
    }
}

/// Whether nodes hold any words or pictures.
fn has_content(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Text(text) => !text.trim().is_empty(),
        Node::Picture(_) => true,
        Node::Element(element) => element.name == "hr" || has_content(&element.children),
    })
}

/// Removes what the rebuild left empty and trims the edges of each block.
fn tidy(nodes: &mut Vec<Node>, names: Names) {
    join_text(nodes);
    for node in nodes.iter_mut() {
        if let Node::Text(text) = node {
            if let Some(spaced) = spaced_sentences(text) {
                *text = spaced;
            }
        }
    }
    for node in nodes.iter_mut() {
        if let Node::Element(element) = node {
            if !matches!(element.name, "pre" | "code") {
                tidy(&mut element.children, names);
            }
            if matches!(
                element.name,
                "p" | "li"
                    | "dt"
                    | "dd"
                    | "td"
                    | "th"
                    | "figcaption"
                    | "caption"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
            ) {
                trim_edges(&mut element.children);
            }
        }
    }
    nodes.retain(|node| match node {
        Node::Text(_) | Node::Picture(_) => true,
        Node::Element(element) => {
            matches!(element.name, "br" | "hr" | "td" | "th") || has_content(&element.children)
        }
    });
    if names != Names::Own {
        drop_empty_sections(nodes);
    }
}

/// The rank of a heading, 2 for `h2` through 6, or none.
fn rank(node: &Node) -> Option<u8> {
    match node {
        Node::Element(element) if is_heading(element.name) => element.name[1..].parse().ok(),
        _ => None,
    }
}

/// Removes a heading with nothing under it: one followed directly by a
/// heading of the same or a higher rank, or by the end of the article. That
/// is what is left of a "Related stories" or "Comments" section once the
/// list under it has been taken out.
fn drop_empty_sections(nodes: &mut Vec<Node>) {
    let mut index = nodes.len();
    while index > 0 {
        index -= 1;
        let Some(level) = rank(&nodes[index]) else {
            continue;
        };
        let next = nodes[index + 1..]
            .iter()
            .find(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()));
        let empty = match next {
            None => true,
            Some(next) => rank(next).is_some_and(|next| next <= level),
        };
        if empty {
            nodes.remove(index);
        }
    }
}

/// Text with a space put back between two sentences that run together.
///
/// A page typed by hand, or a text file joined from its lines, may leave
/// out the space after a full stop: "two dozen amyls.All this had been
/// rounded up". Where a word of three or more small letters ends a sentence
/// and the next sentence starts with a capital and a small letter, with no
/// space between, the space is put back. Addresses, abbreviations and names
/// such as "U.S.A" or "example.com" never have that shape.
fn spaced_sentences(text: &str) -> Option<String> {
    let characters: Vec<char> = text.chars().collect();
    let mut at_breaks = Vec::new();
    for at in 3..characters.len().saturating_sub(2) {
        let ends = matches!(characters[at], '.' | '!' | '?');
        let before = characters[at - 3..at].iter().all(char::is_ascii_lowercase);
        let after =
            characters[at + 1].is_ascii_uppercase() && characters[at + 2].is_ascii_lowercase();
        if !(ends && before && after) {
            continue;
        }
        let word_start = characters[..at]
            .iter()
            .rposition(|c| c.is_whitespace())
            .map_or(0, |space| space + 1);
        let word = &characters[word_start..at];
        let looks_like_address = word
            .iter()
            .any(|c| matches!(c, '.' | '/' | '@' | ':' | '_'));
        if !looks_like_address {
            at_breaks.push(at + 1);
        }
    }
    if at_breaks.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len() + at_breaks.len());
    for (at, character) in characters.iter().enumerate() {
        if at_breaks.contains(&at) {
            out.push(' ');
        }
        out.push(*character);
    }
    Some(out)
}

/// Joins neighbouring runs of text and collapses the spaces where they met,
/// so a block flattened into a line leaves one space behind, not three.
fn join_text(nodes: &mut Vec<Node>) {
    let mut joined: Vec<Node> = Vec::with_capacity(nodes.len());
    for node in nodes.drain(..) {
        match (joined.last_mut(), node) {
            (Some(Node::Text(before)), Node::Text(text)) => {
                if before.ends_with(' ') {
                    before.push_str(text.trim_start_matches(' '));
                } else {
                    before.push_str(&text);
                }
            }
            (_, node) => joined.push(node),
        }
    }
    *nodes = joined;
}

fn trim_edges(children: &mut Vec<Node>) {
    while matches!(children.first(), Some(Node::Text(text)) if text.trim().is_empty())
        || matches!(children.first(), Some(Node::Element(element)) if element.name == "br")
    {
        children.remove(0);
    }
    while matches!(children.last(), Some(Node::Text(text)) if text.trim().is_empty())
        || matches!(children.last(), Some(Node::Element(element)) if element.name == "br")
    {
        children.pop();
    }
    if let Some(Node::Text(text)) = children.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Node::Text(text)) = children.last_mut() {
        *text = text.trim_end().to_owned();
    }
}

/// Takes out the pictures that could not be used, and any figure or link
/// left holding nothing but a caption.
///
/// `usable` answers, for each picture index, the name it was stored under.
pub fn settle(nodes: &mut Vec<Node>, usable: &[Option<String>]) {
    for node in nodes.iter_mut() {
        if let Node::Element(element) = node {
            settle(&mut element.children, usable);
        }
    }
    nodes.retain(|node| match node {
        Node::Picture(index) => usable.get(*index).is_some_and(Option::is_some),
        Node::Text(_) => true,
        Node::Element(element) => match element.name {
            "br" | "hr" | "td" | "th" => true,
            "figure" => element.children.iter().any(|child| match child {
                Node::Element(inner) => inner.name != "figcaption" && has_content(&inner.children),
                Node::Picture(_) => true,
                Node::Text(text) => !text.trim().is_empty(),
            }),
            _ => has_content(&element.children),
        },
    });
}

/// Letters of text the rebuilt body holds, ignoring whitespace, for weighing
/// what was kept against what was left out.
#[must_use]
pub fn letters_kept(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(text) => text.chars().filter(|c| !c.is_whitespace()).count(),
            Node::Element(element) => letters_kept(&element.children),
            Node::Picture(_) => 0,
        })
        .sum()
}

/// Letters of the rebuilt body's text that sit inside links.
#[must_use]
pub fn letters_linked(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Element(element) if element.name == "a" => letters_kept(&element.children),
            Node::Element(element) => letters_linked(&element.children),
            Node::Text(_) | Node::Picture(_) => 0,
        })
        .sum()
}

/// Whether the body still holds a picture.
#[must_use]
pub fn has_picture(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Picture(_) => true,
        Node::Element(element) => has_picture(&element.children),
        Node::Text(_) => false,
    })
}

/// Escapes text for XHTML content or a double-quoted attribute, dropping
/// the control characters XML has no spelling for.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(character),
            control if control < ' ' || control == '\u{7f}' => {}
            '\u{fffe}' | '\u{ffff}' => {}
            other => out.push(other),
        }
    }
    out
}

/// The attribute a formula's markup is kept under between being read and
/// being written. It never reaches the book: the markup is written inside the
/// element, and the words the element holds until then are for counting its
/// letters by, like any other text's.
const FORMULA: &str = "markup";

/// The parts a formula is built of. Anything else in one is a page's own
/// addition, such as the source it was made from, and only what is inside it
/// is kept.
const FORMULA_PARTS: [&str; 23] = [
    "mrow",
    "mi",
    "mn",
    "mo",
    "mtext",
    "ms",
    "mspace",
    "mfrac",
    "msqrt",
    "mroot",
    "msub",
    "msup",
    "msubsup",
    "munder",
    "mover",
    "munderover",
    "mtable",
    "mtr",
    "mtd",
    "mstyle",
    "mpadded",
    "menclose",
    "mphantom",
];

/// A formula: its markup when that is wanted and there is any, and otherwise
/// the line of words it says.
fn formula(node: &NodeRef<'_>, children: &[NodeRef<'_>], markup_wanted: bool) -> Node {
    // A formula's written form, where the page gave one.
    let written = node.attr("alttext").map(|alt| alt.to_string());
    let text = written.clone().unwrap_or_else(|| node.text().to_string());
    let words = Node::Text(collapse_whitespace(&text));
    let mut markup = String::new();
    if markup_wanted {
        formula_markup(children, 0, &mut markup);
    }
    if markup.is_empty() {
        return words;
    }
    let mut formula = Element::new("math", vec![words]);
    if node.attr("display").is_some_and(|shown| &*shown == "block") {
        formula.attributes.push(("display", "block".to_owned()));
    }
    if let Some(written) = written {
        formula.attributes.push(("alttext", written));
    }
    formula.attributes.push((FORMULA, markup));
    Node::Element(formula)
}

/// Writes a formula's own markup, without attributes: what a formula says is
/// all in what is inside what.
fn formula_markup(children: &[NodeRef<'_>], depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in children {
        if child.is_text() {
            out.push_str(&escape(child.text().trim()));
            continue;
        }
        let name = child
            .node_name()
            .map(|name| name.to_string())
            .unwrap_or_default();
        if name.starts_with("annotation") {
            continue;
        }
        let known = FORMULA_PARTS.contains(&name.as_str());
        if known {
            let _ = write!(out, "<{name}>");
        }
        // Words keep the spaces between them and the formula.
        if matches!(name.as_str(), "mtext" | "ms") {
            out.push_str(&escape(&child.text()));
        } else {
            formula_markup(&child.children(), depth + 1, out);
        }
        if known {
            let _ = write!(out, "</{name}>");
        }
    }
}

/// Writes nodes as XHTML. `names` gives each picture's file name, and
/// `pictures` its description.
pub fn render(nodes: &[Node], names: &[Option<String>], pictures: &[Picture], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(&escape(text)),
            Node::Picture(index) => {
                if let Some(Some(name)) = names.get(*index) {
                    let alt = pictures
                        .get(*index)
                        .map_or("", |picture| picture.alt.as_str());
                    let _ = write!(
                        out,
                        "<img src=\"{}\" alt=\"{}\"/>",
                        escape(name),
                        escape(alt)
                    );
                }
            }
            Node::Element(element) => {
                let _ = write!(out, "<{}", element.name);
                let mut formula = None;
                for (name, value) in &element.attributes {
                    if *name == FORMULA {
                        formula = Some(value);
                    } else {
                        let _ = write!(out, " {name}=\"{}\"", escape(value));
                    }
                }
                if let Some(markup) = formula {
                    let _ = write!(
                        out,
                        " xmlns=\"http://www.w3.org/1998/Math/MathML\">{markup}</math>"
                    );
                    continue;
                }
                if matches!(element.name, "br" | "hr") {
                    out.push_str("/>");
                    if element.name == "hr" {
                        out.push('\n');
                    }
                    continue;
                }
                out.push('>');
                render(&element.children, names, pictures, out);
                let _ = write!(out, "</{}>", element.name);
                if is_block(element.name) {
                    out.push('\n');
                }
            }
        }
    }
}

/// The most headings one article has in its contents list. Past this it is a
/// reference work, and a list of all of them would take as long to look
/// through as the pages.
const MOST_SECTIONS: usize = 96;

/// Names the headings of an article, and lists them for its contents.
///
/// Sites use whatever level of heading has the size they want, so how deep one
/// is set is counted from the levels this article uses. Two of them are
/// listed: under those a page of a small screen would be all indent.
pub fn sections(nodes: &mut [Node], title: &str) -> Vec<Section> {
    fn gather<'a>(nodes: &'a mut [Node], found: &mut Vec<(&'a mut Element, String)>) {
        for node in nodes {
            let Node::Element(element) = node else {
                continue;
            };
            if is_heading(element.name) {
                let mut text = String::new();
                plain_text(&element.children, &mut text);
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty() {
                    found.push((element, text));
                }
            } else if !matches!(
                element.name,
                "blockquote" | "table" | "ul" | "ol" | "figure"
            ) {
                gather(&mut element.children, found);
            }
        }
    }
    let mut found = Vec::new();
    gather(nodes, &mut found);
    let title = squashed(title);
    found.retain(|(_, text)| squashed(text) != title);
    let mut levels: Vec<&str> = found.iter().map(|(element, _)| element.name).collect();
    levels.sort_unstable();
    levels.dedup();
    found.retain(|(element, _)| levels.iter().take(2).any(|level| *level == element.name));
    found.truncate(MOST_SECTIONS);
    let top = levels.first().copied().unwrap_or_default();
    found
        .into_iter()
        .enumerate()
        .map(|(index, (element, text))| {
            let named = element.attributes.iter().find(|(name, _)| *name == "id");
            let id = if let Some((_, id)) = named {
                id.clone()
            } else {
                let id = format!("section-{}", index + 1);
                element.attributes.push(("id", id.clone()));
                id
            };
            Section {
                id,
                title: text.chars().take(120).collect(),
                depth: if element.name == top { 1 } else { 2 },
            }
        })
        .collect()
}

/// Writes the body, setting a picture that stands alone between blocks in a
/// figure of its own.
pub fn render_body(body: &Body, names: &[Option<String>], out: &mut String) {
    for node in &body.nodes {
        if let Node::Picture(_) = node {
            out.push_str("<figure>");
            render(std::slice::from_ref(node), names, &body.pictures, out);
            out.push_str("</figure>\n");
        } else {
            render(std::slice::from_ref(node), names, &body.pictures, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.org/news/story.html";

    fn rebuilt(html: &str) -> Body {
        let document = dom_query::Document::from(html);
        let root = document.select("body");
        let root = *root.nodes().first().expect("a body");
        rebuild(
            &root,
            PAGE,
            "The Story",
            Some("Jane Doe"),
            Some("What the tide left behind."),
            Names::Trusted,
            false,
        )
    }

    fn written(html: &str) -> String {
        written_from(&rebuilt(html))
    }

    fn written_ignoring_names(html: &str) -> String {
        let document = dom_query::Document::from(html);
        let root = document.select("body");
        let root = *root.nodes().first().expect("a body");
        written_from(&rebuild(
            &root,
            PAGE,
            "The Story",
            None,
            None,
            Names::Ignored,
            false,
        ))
    }

    /// A formula is only as good as what sets it. A reader that typesets one
    /// is given its markup and nothing of the page's round it, and any other
    /// gets the line it says.
    #[test]
    fn a_formula_keeps_its_markup_only_for_a_reader_that_typesets_it() {
        let html = "<body><p>We take <math display=\"inline\" class=\"x\"><semantics><mrow>\
             <mi id=\"a\">x</mi> <mo>&lt;</mo> <mfrac><mn>1</mn><mn>2</mn></mfrac></mrow>\
             <annotation encoding=\"application/x-tex\">x&lt;\\frac12</annotation></semantics>\
             </math> as given.</p><math display=\"block\" alttext=\"y=1\"><mi>y</mi>\
             <mo>=</mo><mn>1</mn></math></body>";
        let document = dom_query::Document::from(html);
        let bodies = document.select("body");
        let root = bodies.nodes().first().expect("a body");
        let set = |formulas| {
            let body = rebuild(root, PAGE, "", None, None, Names::Ignored, formulas);
            written_from(&body)
        };
        let open = "xmlns=\"http://www.w3.org/1998/Math/MathML\">";
        let typeset = set(true);
        assert!(
            typeset.contains(&format!(
                "<p>We take <math {open}<mrow><mi>x</mi><mo>&lt;</mo>\
                 <mfrac><mn>1</mn><mn>2</mn></mfrac></mrow></math> as given.</p>"
            )),
            "{typeset}"
        );
        assert!(
            typeset.contains(&format!(
                "<math display=\"block\" alttext=\"y=1\" {open}<mi>y</mi>"
            )),
            "{typeset}"
        );
        let words = set(false);
        assert!(!words.contains("<math") && words.contains("y=1"), "{words}");
    }

    fn written_from(body: &Body) -> String {
        let names: Vec<Option<String>> = (0..body.pictures.len())
            .map(|index| Some(format!("images/{index}.jpg")))
            .collect();
        let mut out = String::new();
        render_body(body, &names, &mut out);
        out
    }

    /// A paragraph long enough to be taken for the story.
    const PROSE: &str = "The tide comes in twice a day, pulled by the moon and, to a lesser \
                         degree, by the sun, and the harbour fills and empties with it, which is \
                         why the boats sit on the mud for half of every afternoon in spring.";

    #[test]
    fn a_word_hung_on_the_storys_own_paragraphs_keeps_them_and_still_takes_out_a_box() {
        let out = written(&format!(
            r#"<body>
            <p>First paragraph, free to all.</p>
            <p class="paywall">One. {PROSE}</p>
            <div class="paywall-barrier"><p>Keep reading with a subscription.</p><a href="/subscribe">Subscribe</a></div>
            <p class="paywall">Two. {PROSE}</p>
            <p class="body paywall">"No," she said.</p>
            <h2 class="paywall">Neaps</h2>
            <ul class="paywall"><li>Springs at new and full moon.</li></ul>
            <p class="paywall">Three. {PROSE}</p>
            </body>"#
        ));
        assert_eq!(
            out,
            format!(
                "<p>First paragraph, free to all.</p>\n<p>One. {PROSE}</p>\n<p>Two. {PROSE}</p>\n\
                 <p>&quot;No,&quot; she said.</p>\n<h2>Neaps</h2>\n\
                 <ul><li>Springs at new and full moon.</li>\n</ul>\n<p>Three. {PROSE}</p>\n"
            )
        );
    }

    #[test]
    fn a_furniture_word_on_one_or_two_paragraphs_still_names_furniture_however_long_they_run() {
        let out = written(&format!(
            r#"<body>
            <p>{PROSE}</p>
            <p class="newsletter-pitch">Enjoying this? Our weekly letter carries one long story about the coast and three short ones, with tide tables for the month ahead and a note from the harbour office, sent every Friday before breakfast to anyone who asks for it.</p>
            <p>{PROSE}</p>
            <p class="newsletter-pitch">It is free, and it is written by the people who write the stories you have been reading here, and you can stop it whenever you like by answering any one of them with the single word stop.</p>
            <p>{PROSE}</p>
            <p class="sponsored">Paid for by the harbour board.</p>
            </body>"#
        ));
        assert_eq!(out, format!("<p>{PROSE}</p>\n").repeat(3));
    }

    #[test]
    fn paragraphs_that_are_mostly_link_do_not_make_a_word_the_storys() {
        let item = r#"<p class="related">Related: <a href="/a">a much longer headline about the harbour wall, the winter storms, the council vote and what the fishing fleet made of all three when it was asked</a></p>"#;
        let out = written(&format!(
            "<body><p>{PROSE}</p>{item}{item}{item}<p>{PROSE}</p><p>{PROSE}</p></body>"
        ));
        assert_eq!(out, format!("<p>{PROSE}</p>\n").repeat(3));
    }

    #[test]
    fn a_chapter_whose_id_only_spells_its_own_heading_is_kept_and_judged_by_its_parts() {
        let out = written(&format!(
            r##"<body>
            <p>{PROSE}</p>
            <section id="sharing"><h2>Sharing<a class="headerlink" href="#sharing">¶</a></h2><p>Two boats may share a mooring.</p><div class="share-bar"><a href="/x">Share on X</a></div></section>
            <div id="recommended-reading" class="section level2"><h2>2. Recommended reading</h2><p>The pilot book, every year.</p></div>
            <h2 id="comments-1">Comments</h2><p>The log has a column for them.</p>
            <section id="comments"><h2>Comments (2)</h2><p>About time.</p></section>
            <section class="sharing"><h2>Sharing</h2><p>Tell a friend.</p></section>
            <p>{PROSE}</p><p>{PROSE}</p>
            </body>"##
        ));
        assert_eq!(
            out,
            format!(
                "<p>{PROSE}</p>\n<h2>Sharing</h2>\n<p>Two boats may share a mooring.</p>\n\
                 <h2>2. Recommended reading</h2>\n<p>The pilot book, every year.</p>\n\
                 <h2>Comments</h2>\n<p>The log has a column for them.</p>\n\
                 <p>{PROSE}</p>\n<p>{PROSE}</p>\n"
            )
        );
    }

    #[test]
    fn with_names_ignored_only_what_an_element_is_takes_it_out() {
        let html = r#"<body><p>Kept.</p><div class="comment"><p>Also kept.</p></div><aside>Pull quote</aside><form><button>Sign up</button></form><p>Advertisement</p></body>"#;
        assert_eq!(written(html), "<p>Kept.</p>\n");
        assert_eq!(
            written_ignoring_names(html),
            "<p>Kept.</p>\n<p>Also kept.</p>\n"
        );
    }

    #[test]
    fn classes_styles_and_wrappers_are_dropped_and_the_words_kept() {
        let out = written(
            r#"<body><div class="wrap" style="color:red"><section><p class="lede">One <span class="x">two</span>.</p></section></div></body>"#,
        );
        assert_eq!(out, "<p>One two.</p>\n");
    }

    #[test]
    fn loose_text_between_blocks_becomes_a_paragraph() {
        let out = written("<body><div>Loose words<h2>Head</h2>more</div></body>");
        assert_eq!(out, "<p>Loose words</p>\n<h2>Head</h2>\n<p>more</p>\n");
    }

    #[test]
    fn a_heading_that_repeats_the_title_is_left_to_the_title_page() {
        let out = written("<body><h1>The  story</h1><h1>Part one</h1><p>Text.</p></body>");
        assert_eq!(out, "<h2>Part one</h2>\n<p>Text.</p>\n");
    }

    #[test]
    fn a_lazy_picture_is_given_its_real_source_rather_than_its_placeholder() {
        let body = rebuilt(
            r#"<body><p><img src="data:image/gif;base64,R0lGOD" data-src="/real.jpg" width="800" height="600"></p></body>"#,
        );
        assert_eq!(body.pictures[0].address, "https://example.org/real.jpg");
    }

    #[test]
    fn the_smallest_srcset_entry_as_wide_as_the_panel_is_chosen() {
        let body = rebuilt(
            r#"<body><img src="a-300.jpg" srcset="a-600.jpg 600w, a-1200.jpg 1200w, a-2400.jpg 2400w" width="300" height="200"></body>"#,
        );
        assert_eq!(
            body.pictures[0].address,
            "https://example.org/news/a-1200.jpg"
        );
    }

    #[test]
    fn a_density_srcset_takes_the_sharpest_copy_when_none_is_wide_enough() {
        let body = rebuilt(
            r#"<body><img src="t-250.jpg" srcset="t-500.jpg 2x" width="250" height="250"></body>"#,
        );
        assert_eq!(
            body.pictures[0].address,
            "https://example.org/news/t-500.jpg"
        );
    }

    #[test]
    fn a_picture_element_offers_its_sources_and_skips_formats_the_reader_cannot_use() {
        let body = rebuilt(
            r#"<body><picture><source type="image/avif" srcset="p.avif 1600w"><source type="image/webp" srcset="p.webp 1600w"><img src="p.jpg" width="400" height="300"></picture></body>"#,
        );
        assert_eq!(body.pictures[0].address, "https://example.org/news/p.webp");
    }

    #[test]
    fn a_format_the_reader_is_slow_with_is_taken_only_where_there_is_no_other() {
        for (sources, wanted) in [
            (
                r#"<source type="image/avif" srcset="p.avif 1600w"><img src="p.jpg" width="400" height="300">"#,
                "p.jpg",
            ),
            (
                r#"<source type="image/avif" srcset="p.avif 1600w"><img alt="A pier" width="400" height="300">"#,
                "p.avif",
            ),
            (
                r#"<img src="p.avif" srcset="small.jpg 300w, large.avif 1600w" width="400" height="300">"#,
                "small.jpg",
            ),
            (r#"<img src="p.avif" width="400" height="300">"#, "p.avif"),
        ] {
            let body = rebuilt(&format!("<body><picture>{sources}</picture></body>"));
            let wanted = format!("https://example.org/news/{wanted}");
            assert_eq!(body.pictures[0].address, wanted, "{sources}");
        }
    }

    #[test]
    fn tracking_pixels_icons_and_emoji_are_not_pictures() {
        let body = rebuilt(
            r#"<body><p>Hi <img class="emoji" alt="🙂" src="/e.png"> there<img src="/t.gif" width="1" height="1"><img src="/edit.png" width="15" height="15"><img src="https://px.example/pixel.gif?id=1"><img class="author-avatar" src="/me.jpg"></p></body>"#,
        );
        assert!(body.pictures.is_empty(), "{:?}", body.pictures);
        let mut out = String::new();
        render_body(&body, &[], &mut out);
        assert_eq!(out, "<p>Hi 🙂 there</p>\n");
    }

    #[test]
    fn a_figure_keeps_its_picture_and_caption_together() {
        let out = written(
            r#"<body><figure class="story-image"><a href="/big.jpg"><img src="/fig.jpg" alt="A tide chart" width="900" height="600"></a><figcaption>High water, <em>twice</em> a day.</figcaption></figure></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"A tide chart\"/><figcaption>High water, <em>twice</em> a day.</figcaption>\n</figure>\n"
        );
    }

    #[test]
    fn a_figure_whose_picture_failed_leaves_no_orphaned_caption() {
        let mut body = rebuilt(
            r#"<body><p>Before.</p><figure><img src="/fig.jpg" width="900" height="600"><figcaption>Caption.</figcaption></figure><p>After.</p></body>"#,
        );
        settle(&mut body.nodes, &[None]);
        let mut out = String::new();
        render_body(&body, &[None], &mut out);
        assert_eq!(out, "<p>Before.</p>\n<p>After.</p>\n");
    }

    #[test]
    fn furniture_inside_the_article_is_left_out() {
        let out = written(
            r#"<body>
            <p>First paragraph.</p>
            <div class="share-bar"><a href="/tw">Share on X</a></div>
            <p>Advertisement</p>
            <div class="ad-slot">Buy things</div>
            <aside>Pull quote</aside>
            <p><strong>Read more:</strong> <a href="/other">Another story about tides entirely</a></p>
            <div class="newsletter-signup"><p>Sign up for our newsletter</p></div>
            <ul class="related-links"><li><a href="/1">One</a></li></ul>
            <p>Related: the tide was higher than forecast on Tuesday, as the harbour master noted.</p>
            </body>"#,
        );
        assert_eq!(
            out,
            "<p>First paragraph.</p>\n<p>Related: the tide was higher than forecast on Tuesday, as the harbour master noted.</p>\n"
        );
    }

    #[test]
    fn what_a_site_says_of_its_shop_links_goes_and_a_story_about_commission_stays() {
        let out = written(
            "<body><p>An agent may earn a commission on every boat sold in the harbour.</p>\
             <p>If you buy something from a link, Tide Weekly may earn a commission. See our \
             <a href=\"/ethics\">ethics statement</a>.</p>\
             <p>By submitting your information you agree to the Terms and Conditions.</p></body>",
        );
        assert_eq!(
            out,
            "<p>An agent may earn a commission on every boat sold in the harbour.</p>\n"
        );
    }

    #[test]
    fn the_line_that_says_who_owns_the_page_goes_and_a_story_about_copyright_stays() {
        let out = written(
            "<body><p>Copyright law gave the author all rights reserved to him in 1910.</p>\
             <p>Copyright \u{a9} 2026 Tide Weekly. All rights reserved. See our \
             <a href=\"/terms\">terms of use</a>.</p></body>",
        );
        assert_eq!(
            out,
            "<p>Copyright law gave the author all rights reserved to him in 1910.</p>\n"
        );
    }

    #[test]
    fn the_button_that_prefers_a_publication_goes_and_a_sentence_about_one_stays() {
        let out = written(
            "<body><p>First paragraph.</p>\
             <div>9 <a href=\"/p\">Add as Preferred Source<span>(opens in a new tab)</span></a></div>\
             <p>Add Tide Weekly as a preferred source on Google</p>\
             <p>The river was the preferred source of water for the town, which had three wells \
             of its own and a spring besides.</p></body>",
        );
        assert_eq!(
            out,
            "<p>First paragraph.</p>\n<p>The river was the preferred source of water for the \
             town, which had three wells of its own and a spring besides.</p>\n"
        );
    }

    #[test]
    fn code_keeps_its_whitespace_and_its_highlighter_classes_do_not_hide_it() {
        let out = written(
            "<body><pre><code class=\"highlight\"><span class=\"highlight-comment\">// note</span>\nfn main() {\n    go();\n}</code></pre><p>Use <code>go()</code> &amp; <kbd>Enter</kbd>.</p></body>",
        );
        assert_eq!(
            out,
            "<pre>// note\nfn main() {\n    go();\n}</pre>\n<p>Use <code>go()</code> &amp; <code>Enter</code>.</p>\n"
        );
    }

    #[test]
    fn a_data_table_keeps_its_rows_and_a_layout_table_is_unwrapped() {
        let out = written(
            r#"<body><table><caption>Tides</caption><thead><tr><th>Day</th><th>High</th></tr></thead><tbody><tr><td>Mon</td><td colspan="2">06:10</td></tr></tbody></table><table><tr><td><p>Just text.</p></td></tr></table></body>"#,
        );
        assert_eq!(
            out,
            "<table><caption>Tides</caption>\n<tbody><tr><th>Day</th>\n<th>High</th>\n</tr>\n<tr><td>Mon</td>\n<td colspan=\"2\">06:10</td>\n</tr>\n</tbody>\n</table>\n<p>Just text.</p>\n"
        );
    }

    #[test]
    fn lists_and_quotes_keep_their_shape() {
        let out = written(
            r#"<body><ol start="3"><li>Three</li><li>Four<ul><li>Inner</li></ul></li></ol><blockquote>Said <q>so</q>.</blockquote></body>"#,
        );
        assert_eq!(
            out,
            "<ol start=\"3\"><li>Three</li>\n<li>Four<ul><li>Inner</li>\n</ul>\n</li>\n</ol>\n<blockquote><p>Said \u{201c}so\u{201d}.</p>\n</blockquote>\n"
        );
    }

    #[test]
    fn links_keep_their_full_address_and_links_within_the_page_are_unwrapped() {
        let out = written(
            r##"<body><p>See <a href="../other.html">this</a> and note <a href="#cite-1">[1]</a>.</p></body>"##,
        );
        assert_eq!(
            out,
            "<p>See <a href=\"https://example.org/other.html\">this</a> and note [1].</p>\n"
        );
    }

    #[test]
    fn a_heading_left_with_nothing_under_it_is_removed() {
        let out = written(
            r#"<body><h2>Tides</h2><h3>Spring</h3><p>Text.</p><h2>Related stories</h2><ul class="related"><li><a href="/a">A</a></li></ul><h2>Neaps</h2><p>More.</p><h2>Comments</h2></body>"#,
        );
        assert_eq!(
            out,
            "<h2>Tides</h2>\n<h3>Spring</h3>\n<p>Text.</p>\n<h2>Neaps</h2>\n<p>More.</p>\n"
        );
    }

    #[test]
    fn header_lines_the_title_page_already_says_are_left_out() {
        let out = written(
            r#"<body><p><a href="/news">News</a></p><p>The short version, in one line.</p><p>By <a href="/jane">Jane Doe</a></p><p>June 2, 2026</p><p>The story starts here and runs on for long enough that nobody could take it for a credit or a date line at the top of a page.</p><p>By Jane Doe</p></body>"#,
        );
        assert_eq!(
            out,
            "<p>The short version, in one line.</p>\n<p>The story starts here and runs on for long enough that nobody could take it for a credit or a date line at the top of a page.</p>\n<p>By Jane Doe</p>\n"
        );
    }

    /// Runs `check` on a thread with a small stack, so recursion that grows
    /// with the page's nesting fails here rather than on a long page.
    fn on_small_stack(check: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(check)
            .expect("a thread")
            .join()
            .expect("no stack overflow");
    }

    #[test]
    fn markup_nested_thousands_deep_keeps_its_words_without_exhausting_the_stack() {
        on_small_stack(|| {
            let deep = 5_000;
            let nest = |open: &str, close: &str| {
                format!("{}words{}", open.repeat(deep), close.repeat(deep))
            };
            let html = format!(
                "<body><pre>{}</pre><h2>{}</h2><dl>{}</dl></body>",
                nest("<span>", "</span>"),
                nest("<div>", "</div>"),
                nest("<div>", "</div>"),
            );
            let out = written(&html);
            assert_eq!(out.matches("words").count(), 3, "{out}");
        });
    }

    #[test]
    fn a_code_line_ending_inside_a_highlighted_span_keeps_its_line_break() {
        let out = written("<body><pre><span>first\n</span><span>second</span></pre></body>");
        assert_eq!(out, "<pre>first\nsecond</pre>\n");
    }

    #[test]
    fn hidden_elements_and_scripts_are_left_out() {
        let out = written(
            r#"<body><p>Kept.</p><p hidden>Hidden.</p><span aria-hidden="true">x</span><script>alert(1)</script><noscript>Enable JS</noscript></body>"#,
        );
        assert_eq!(out, "<p>Kept.</p>\n");
    }

    #[test]
    fn markup_characters_in_text_are_escaped() {
        let out = written("<body><p>a &lt; b &amp;&amp; c &gt; \"d\"</p></body>");
        assert_eq!(out, "<p>a &lt; b &amp;&amp; c &gt; &quot;d&quot;</p>\n");
    }

    #[test]
    fn a_wrapper_that_holds_paragraphs_is_read_through_rather_than_run_together() {
        let out = written(
            "<body><span><p>One.</p><p>Two.</p></span><font><div>Three.</div><ul><li>Four</li></ul></font></body>",
        );
        assert_eq!(
            out,
            "<p>One.</p>\n<p>Two.</p>\n<p>Three.</p>\n<ul><li>Four</li>\n</ul>\n"
        );
    }

    #[test]
    fn the_headings_of_an_article_are_named_and_listed_by_the_levels_it_uses() {
        let mut body = rebuilt(&format!(
            "<body><h3>Springs</h3><p>{PROSE}</p><h5>At the <em>full</em> moon</h5><p>{PROSE}</p>\
             <h6>Too deep</h6><p>{PROSE}</p><blockquote><h3>Quoted</h3><p>{PROSE}</p></blockquote>\
             <h3>Neaps</h3><p>{PROSE}</p></body>"
        ));
        let sections = sections(&mut body.nodes, "The Story");
        let lines: Vec<(&str, u8)> = sections
            .iter()
            .map(|section| (section.title.as_str(), section.depth))
            .collect();
        assert_eq!(
            lines,
            [("Springs", 1), ("At the full moon", 2), ("Neaps", 1)]
        );
        let written = written_from(&body);
        for section in &sections {
            assert_eq!(
                written.matches(&format!("id=\"{}\"", section.id)).count(),
                1,
                "{} is a place in the page",
                section.title
            );
        }
    }

    #[test]
    fn two_line_breaks_in_a_row_end_a_paragraph() {
        let out = written("<body><p>One.<br><br>Two.<br>Still two.<br> <br><br>Three.</p></body>");
        assert_eq!(
            out,
            "<p>One.</p>\n<p>Two.<br/>Still two.</p>\n<p>Three.</p>\n"
        );
    }

    #[test]
    fn a_line_of_ornaments_becomes_a_rule_and_a_stray_dash_is_left_out() {
        let out = written(
            "<body><p>Before.</p><p>* * *</p><p>Between.</p><p>--</p><p>After.</p><p>\u{2014}</p><p>End.</p></body>",
        );
        assert_eq!(
            out,
            "<p>Before.</p>\n<hr/>\n<p>Between.</p>\n<p>After.</p>\n<p>End.</p>\n"
        );
    }

    #[test]
    fn a_reading_time_and_a_hint_for_enlarging_a_picture_are_not_the_story() {
        let out = written(
            "<body><p>9 min read</p><p>Press enter or click to view image in full size</p><p>Kept.</p><p>12 minutes</p><p>It was a 9 min read, she said.</p></body>",
        );
        assert_eq!(out, "<p>Kept.</p>\n<p>It was a 9 min read, she said.</p>\n");
    }

    #[test]
    fn what_a_page_keeps_out_of_sight_is_left_out_and_a_class_that_only_resembles_the_mark_is_kept()
    {
        let out = written(
            r#"<body><p>Kept.</p><span class="sr-only">Opens in a new window</span><p style="display: none">Gone.</p><div class="visually-hidden"><p>Image caption,</p></div><p class="only-child">Stays.</p><div style="visibility:hidden"><p>Gone too.</p></div></body>"#,
        );
        assert_eq!(out, "<p>Kept.</p>\n<p>Stays.</p>\n");
    }

    #[test]
    fn a_box_built_around_a_button_is_left_out_and_a_button_among_the_story_is_not_a_box() {
        let body = rebuilt(&format!(
            r"<body><p>{PROSE}</p><div><p>Follow topics and authors from this story to see more like this in your personalised feed.</p><button>Follow</button></div><div><button>Play</button><p>{PROSE}</p><p>{PROSE}</p></div><p><button>Share</button></p></body>"
        ));
        let out = written_from(&body);
        assert!(!out.contains("Follow topics"), "{out}");
        assert_eq!(out.matches("The tide comes in").count(), 3, "{out}");
        assert_eq!(out.matches("<p>").count(), 3, "{out}");
        assert!(body.left_to_kind > 0);
    }

    #[test]
    fn a_small_block_named_for_the_writer_is_left_out_and_a_long_one_is_the_story() {
        let body = rebuilt(&format!(
            r#"<body><p>{PROSE}</p><div class="author-bio"><img src="/jane.jpg" width="300" height="300"><p>Jane Doe is a reporter who covers the coast.</p></div><div class="author-notes"><p>{PROSE}</p><p>{PROSE}</p></div><p>{PROSE}</p></body>"#
        ));
        let out = written_from(&body);
        assert!(!out.contains("reporter"), "{out}");
        assert!(body.pictures.is_empty(), "the portrait went with the block");
        assert_eq!(out.matches("The tide comes in").count(), 4, "{out}");
    }

    #[test]
    fn a_picture_that_is_pressed_to_enlarge_keeps_the_picture_and_drops_the_hint() {
        let out = written(
            r#"<body><p>Before.</p><div role="button" tabindex="0"><img src="/harbour.jpg" width="800" height="500" alt="The harbour"><span>Press to zoom</span></div><p>After.</p></body>"#,
        );
        assert_eq!(
            out,
            "<p>Before.</p>\n<figure><img src=\"images/0.jpg\" alt=\"The harbour\"/></figure>\n<p>After.</p>\n"
        );
    }

    #[test]
    fn a_figure_is_set_picture_first_with_loose_words_as_its_caption_or_credit() {
        let out = written(
            r#"<body><figure><span>Agency Pictures</span><img src="/harbour.jpg" width="800" height="500" alt="The harbour"><figcaption>Boats on the mud.</figcaption></figure><figure><img src="/boat.jpg" width="800" height="500" alt="A boat"><span>Agency Pictures</span></figure><figure><div><img src="/a.jpg" width="800" height="500"><img src="/b.jpg" width="800" height="500"></div><figcaption>Two views.</figcaption></figure></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"The harbour\"/><figcaption>Boats on the mud. <small>Agency Pictures</small></figcaption>\n</figure>\n\
             <figure><img src=\"images/1.jpg\" alt=\"A boat\"/><figcaption>Agency Pictures</figcaption>\n</figure>\n\
             <figure><img src=\"images/2.jpg\" alt=\"\"/><img src=\"images/3.jpg\" alt=\"\"/><figcaption>Two views.</figcaption>\n</figure>\n"
        );
    }

    #[test]
    fn a_line_marked_as_a_caption_joins_the_picture_before_it() {
        let out = written(
            r#"<body><p>Before.</p><img src="/harbour.jpg" width="800" height="500" alt="The harbour"><p class="caption-text">Boats on the mud.</p><p>After.</p><div><img src="/boat.jpg" width="800" height="500" alt="A boat"></div><div class="image-caption">A boat.</div></body>"#,
        );
        assert_eq!(
            out,
            "<p>Before.</p>\n\
             <figure><img src=\"images/0.jpg\" alt=\"The harbour\"/><figcaption>Boats on the mud.</figcaption>\n</figure>\n\
             <p>After.</p>\n\
             <figure><img src=\"images/1.jpg\" alt=\"A boat\"/><figcaption>A boat.</figcaption>\n</figure>\n"
        );
    }

    #[test]
    fn a_caption_with_no_picture_before_it_is_an_ordinary_line() {
        let out = written(
            r#"<body><p>Before.</p><p class="caption">A caption with nothing to caption.</p><figcaption>Stray.</figcaption></body>"#,
        );
        assert_eq!(
            out,
            "<p>Before.</p>\n<p>A caption with nothing to caption.</p>\n<p>Stray.</p>\n"
        );
    }

    #[test]
    fn stand_ins_portraits_strips_and_lettering_are_not_pictures() {
        let body = rebuilt(
            r#"<body><p>Before.</p>
            <img src="/static/grey-placeholder.png" width="800" height="500">
            <img src="/img/spacer.gif" width="800" height="500">
            <img class="author-avatar" src="/img/jane.jpg" width="800" height="500">
            <img alt="Jane Doe profile image" src="/img/jane2.jpg" width="800" height="500">
            <img src="/img/tiny.jpg" sizes="40px" srcset="/img/tiny.jpg 96w">
            <img src="/img/small.jpg" sizes="(max-width: 600px) 10vw, 8vw">
            <img src="/img/rule.png" width="900" height="12">
            <img src="/img/title.png" alt="The Story" width="600" height="50">
            <img src="/img/estuary-post-logo-sm.png" width="512" height="512" alt="">
            <img src="/img/board-logo.png" width="512" height="512" alt="The harbour board's new mark">
            <img src="/img/real.jpg" width="800" height="500">
            <img src="/img/wide.jpg" sizes="100vw"></body>"#,
        );
        let kept: Vec<&str> = body
            .pictures
            .iter()
            .map(|picture| picture.address.as_str())
            .collect();
        assert_eq!(
            kept,
            [
                "https://example.org/img/board-logo.png",
                "https://example.org/img/real.jpg",
                "https://example.org/img/wide.jpg"
            ]
        );
    }

    #[test]
    fn a_picture_shown_three_times_is_an_ornament_and_one_shown_twice_is_kept() {
        let out = written(
            r#"<body><p>One.</p><img src="/flourish.png" width="300" height="80"><p>Two.</p><img src="/flourish.png" width="300" height="80"><p>Three.</p><img src="/flourish.png" width="300" height="80"><p>Four.</p><img src="/twice.png" width="300" height="80"><img src="/twice.png" width="300" height="80"></body>"#,
        );
        assert_eq!(
            out,
            "<p>One.</p>\n<p>Two.</p>\n<p>Three.</p>\n<p>Four.</p>\n\
             <figure><img src=\"images/1.jpg\" alt=\"\"/></figure>\n<figure><img src=\"images/1.jpg\" alt=\"\"/></figure>\n"
        );
    }

    #[test]
    fn the_standfirst_the_line_about_the_writer_and_the_reading_time_are_left_to_the_opening() {
        let body = rebuilt(&format!(
            r"<body><p>What the tide left behind.</p><p>By Jane Doe</p><p>Jane Doe is a reporter who covers the coast for the paper.</p><p>June 2, 2026</p><p>4 min read</p><p>{PROSE}</p><p>Jane Doe is a reporter who covers the coast for the paper.</p></body>"
        ));
        assert_eq!(
            written_from(&body),
            format!(
                "<p>{PROSE}</p>\n<p>Jane Doe is a reporter who covers the coast for the paper.</p>\n"
            ),
            "the same line after the story has started is the story's"
        );
        assert_eq!(body.dateline.as_deref(), Some("June 2, 2026"));
    }

    #[test]
    fn a_role_set_under_the_writers_name_goes_with_the_name() {
        let out = written(&format!(
            r"<body><p>By Jane Doe</p><p>science correspondent, the coast</p><p>{PROSE}</p></body>"
        ));
        assert_eq!(out, format!("<p>{PROSE}</p>\n"));
    }

    #[test]
    fn a_page_that_names_its_writer_and_date_only_above_the_story_hands_them_back() {
        let html = format!(r"<body><p>By Jane Doe</p><p>July 2023</p><p>{PROSE}</p></body>");
        let document = dom_query::Document::from(html.as_str());
        let root = document.select("body");
        let root = *root.nodes().first().expect("a body");
        let body = rebuild(&root, PAGE, "The Story", None, None, Names::Trusted, false);
        assert_eq!(body.credit.as_deref(), Some("Jane Doe"));
        assert_eq!(body.dateline.as_deref(), Some("July 2023"));
        assert_eq!(written_from(&body), format!("<p>{PROSE}</p>\n"));
    }

    #[test]
    fn a_line_asking_the_reader_to_keep_in_touch_is_left_out_and_a_sentence_about_subscribing_is_kept(
    ) {
        let out = written(&format!(
            r"<body><p>{PROSE}</p><p>Sign up for our newsletter to get stories like this in your inbox.</p><p>Follow us on Twitter and Facebook.</p><p>Subscribe to the tide tables if you sail, the harbour master said.</p><p>{PROSE}</p></body>"
        ));
        assert_eq!(
            out,
            format!(
                "<p>{PROSE}</p>\n<p>Subscribe to the tide tables if you sail, the harbour master said.</p>\n<p>{PROSE}</p>\n"
            )
        );
    }

    #[test]
    fn a_book_set_in_one_preformatted_block_is_read_as_paragraphs_and_code_is_kept() {
        let wrapped = "The tide comes in twice a day,  pulled by the moon\nand the sun, and the harbour fills with it.\n\n".repeat(60);
        let out = written(&format!("<body><pre>{wrapped}</pre></body>"));
        assert!(!out.contains("<pre>"), "{}", &out[..200]);
        assert_eq!(
            out.matches("<p>The tide comes in twice a day, pulled by the moon and the sun, and the harbour fills with it.</p>").count(),
            60
        );
        let listing = "fn tide(hour: u32) -> u32 { hour % 12 }\n\n".repeat(120);
        let out = written(&format!("<body><p>{PROSE}</p><pre>{listing}</pre></body>"));
        assert!(out.contains("<pre>"));
    }

    #[test]
    fn a_publication_asking_its_reader_to_pay_or_sign_up_is_left_out_and_prose_about_it_is_kept() {
        let out = written(&format!(
            r"<body><p>{PROSE}</p><p>This article appears in the May issue. Subscribe now.</p><p>If you like this article, please subscribe or leave a tip below.</p><p>Get your news from somewhere else. Sign up for the free Harbour Daily.</p><p>This article was featured in a newsletter in which our editors recommend one story a day. Sign up for it here.</p><p>Subscriber Only</p><p>skip past newsletter promotion</p><p>after newsletter promotion</p><p>The harbour master stopped short of telling anyone to subscribe now, though the tide tables sold out by noon.</p><figure><img src='/harbour.jpg' width='800' height='500'><figcaption><p>This article appears in the June issue. Subscribe now. Photograph: Jane Doe</p></figcaption></figure><div><p>This story is taken from the book Tides.</p><p>This article appears in the June issue. Subscribe now.</p></div><p>{PROSE}</p></body>"
        ));
        assert_eq!(
            out,
            format!(
                "<p>{PROSE}</p>\n<p>The harbour master stopped short of telling anyone to subscribe now, though the tide tables sold out by noon.</p>\n<figure><img src=\"images/0.jpg\" alt=\"\"/><figcaption>This article appears in the June issue. Subscribe now. Photograph: Jane Doe</figcaption>\n</figure>\n<p>This story is taken from the book Tides.</p>\n<p>{PROSE}</p>\n"
            )
        );
    }

    #[test]
    fn a_consent_box_drawn_over_the_story_is_left_out() {
        let out = written(&format!(
            r#"<body><p>{PROSE}</p><div class="modal-overlay"><div id="site-consent-content"><div role="heading">Manage privacy preferences</div><p>We and our vendors use cookies to store and access information on a device.</p></div></div><p>{PROSE}</p></body>"#
        ));
        assert_eq!(out, format!("<p>{PROSE}</p>\n").repeat(2));
    }

    #[test]
    fn a_note_pointing_elsewhere_and_a_box_of_related_pages_are_left_out_of_a_reference_article() {
        let out = written(&format!(
            r#"<body><div class="hatnote navigation-not-searchable">For other uses, see Tide (disambiguation).</div><p>{PROSE}</p><div class="navbox"><p>Related pages</p></div><p>{PROSE}</p><table class="ambox"><tr><td>This article needs more sources.</td></tr></table><p>{PROSE}</p></body>"#
        ));
        assert_eq!(out, format!("<p>{PROSE}</p>\n").repeat(3));
    }

    #[test]
    fn only_the_pictures_a_story_opens_with_are_marked_as_its_opening() {
        let opens = rebuilt(&format!(
            r#"<body><figure><img src="/lead.jpg" width="800" height="500"><figcaption>The harbour.</figcaption></figure><p>{PROSE}</p><img src="/later.jpg" width="800" height="500"></body>"#
        ));
        let marks: Vec<bool> = opens
            .pictures
            .iter()
            .map(|picture| picture.opening)
            .collect();
        assert_eq!(marks, [true, false]);

        let words_first = rebuilt(&format!(
            r#"<body><p>{PROSE}</p><img src="/later.jpg" width="800" height="500"></body>"#
        ));
        assert!(!words_first.pictures[0].opening);
    }
    #[test]
    fn a_table_that_lays_out_a_page_is_read_as_the_page_and_a_table_of_facts_is_kept() {
        let out = written(&format!(
            r"<body><table><tr><td><h2>Tides</h2><p>{PROSE}</p><table><tr><th>Port</th><th>Range</th></tr><tr><td>North</td><td>4 m</td></tr><tr><td>South</td><td>2 m</td></tr></table><p>{PROSE}</p></td><td><p>Other pages</p></td></tr></table></body>"
        ));
        assert!(out.starts_with("<h2>Tides</h2>\n<p>The tide"), "{out}");
        assert_eq!(out.matches("<table>").count(), 1, "{out}");
        assert!(out.contains("<th>Port</th>\n<th>Range</th>"), "{out}");
        assert!(out.contains("<td>South</td>\n<td>2 m</td>"), "{out}");
        assert!(out.ends_with("<p>Other pages</p>\n"), "{out}");
    }

    #[test]
    fn a_single_row_of_cells_sets_things_side_by_side_and_is_read_in_order() {
        let out = written("<body><table><tr><td>Left.</td><td>Right.</td></tr></table></body>");
        assert_eq!(out, "<p>Left.</p>\n<p>Right.</p>\n");
    }
    #[test]
    fn a_caption_a_page_sets_twice_is_said_once() {
        let out = written(
            r#"<body><figure><div><img src="/harbour.jpg" width="800" height="500" alt="The harbour"></div><div class="narrow"><figcaption>Boats on the mud.</figcaption></div><div class="wide"><figcaption>Boats on the mud.</figcaption></div></figure><figure><img src="/boat.jpg" width="800" height="500" alt="A boat"><figcaption>A boat.</figcaption><figcaption>A boat.</figcaption></figure></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"The harbour\"/><figcaption>Boats on the mud.</figcaption>\n</figure>\n\
             <figure><img src=\"images/1.jpg\" alt=\"A boat\"/><figcaption>A boat.</figcaption>\n</figure>\n"
        );
    }

    #[test]
    fn a_caption_said_inside_the_box_that_holds_the_picture_and_again_beside_it_is_said_once() {
        // The first saying sits in the box with the picture, behind the
        // control that shows it on a narrow window; the second beside the
        // box, with the credit run on after it in both.
        let out = written(
            r#"<body><figure><div><img src="/harbour.jpg" width="800" height="500" alt="The harbour"><span><div><figcaption><span>Boats on the mud.</span> Photograph: A Photographer</figcaption></div></span></div><span><figcaption><span>Boats on the mud.</span> Photograph: A Photographer</figcaption></span></figure></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"The harbour\"/><figcaption>Boats on the mud. Photograph: A Photographer</figcaption>\n</figure>\n"
        );
    }

    #[test]
    fn a_figure_left_holding_only_a_link_is_the_stand_in_for_an_embed_and_is_left_out() {
        let out = written(
            r#"<body><p>Before.</p><figure><div></div><a href="https://example.org/map">Map of the harbour</a></figure><p>After.</p><figure><blockquote><p>A quotation set as a figure is kept.</p></blockquote></figure></body>"#,
        );
        assert_eq!(
            out,
            "<p>Before.</p>\n<p>After.</p>\n<figure><blockquote><p>A quotation set as a figure is kept.</p>\n</blockquote>\n</figure>\n"
        );
    }

    #[test]
    fn code_set_alone_in_a_figure_or_over_several_lines_in_a_box_is_a_listing() {
        let out = written(
            "<body><figure class=\"code-block\"><span title=\"Rust\">\u{e68b}</span><code><b>let</b> x;\nx = 42;</code></figure>\
             <figure><code>let y = 1;</code></figure>\
             <div><code>first line\nsecond line</code></div>\
             <p><code>cargo build</code></p>\
             <p>Run <code>cargo build</code> first.</p></body>",
        );
        assert_eq!(
            out,
            "<pre>let x;\nx = 42;</pre>\n<pre>let y = 1;</pre>\n<pre>first line\nsecond line</pre>\n\
             <p><code>cargo build</code></p>\n<p>Run <code>cargo build</code> first.</p>\n"
        );
    }

    /// The caption and the credit a page sets side by side, as a news site
    /// writes them with a label for screen readers between, and as a
    /// magazine writes them in two named parts of one line.
    #[test]
    fn a_caption_and_its_credit_set_side_by_side_are_parted_by_a_space() {
        let out = written(
            r#"<body><figure><img src="/glitter.jpg" width="800" height="500" alt=""><figcaption><span>Ah, the shimmer of polyethylene terephthalate.</span><span><span class="iqSOia_accessibilityLabel">Credit...</span><span>Chris Maggio</span></span></figcaption></figure></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"\"/><figcaption>Ah, the shimmer of polyethylene terephthalate. Chris Maggio</figcaption>\n</figure>\n"
        );
        let out = written(
            r#"<body><img src="/bread.jpg" width="800" height="500" alt=""><p><span class="caption__text">A neighborhood of food fanatics.</span><span class="caption__credit">Illustration by Leo Espinosa</span></p></body>"#,
        );
        assert!(
            out.contains("<figcaption>A neighborhood of food fanatics. Illustration by Leo Espinosa</figcaption>"),
            "{out}"
        );
        // Words that run on into a closing mark are left as they are.
        let out = written(
            r#"<body><figure><img src="/a.jpg" width="800" height="500" alt=""><figcaption><em>The Harbour</em>, 1920.</figcaption></figure></body>"#,
        );
        assert!(
            out.contains("<figcaption><em>The Harbour</em>, 1920.</figcaption>"),
            "{out}"
        );
    }

    #[test]
    fn the_pictures_a_box_of_facts_opens_with_stand_above_it_with_their_captions() {
        let figure = |name: &str, words: &str| {
            format!(
                "<tr><td><figure><img src=\"/{name}.jpg\" width=\"250\" height=\"250\">\
                 <figcaption>{words}</figcaption></figure></td></tr>"
            )
        };
        let facts = "<tr><td>Order</td><td>Coraciiformes</td></tr>\
                     <tr><td>Family</td><td>Alcedinidae</td></tr>";
        let out = written(&format!(
            "<body><p>{PROSE}</p><table><tr><td>The Story</td></tr>{}{}{facts}</table><p>{PROSE}</p></body>",
            figure("male", "Male, England"),
            figure("female", "Female, Hungary"),
        ));
        let at = |words: &str| {
            out.find(words)
                .unwrap_or_else(|| panic!("{words} in {out}"))
        };
        assert!(at("<figcaption>Male, England") < at("<figcaption>Female, Hungary"));
        assert!(at("<figcaption>Female, Hungary") < at("<table>"));
        assert!(at("<table>") < at("Coraciiformes"));
        assert!(
            !out.contains("The Story"),
            "its name is over the page: {out}"
        );
        // With no picture the first row says what the table is of.
        let out = written(&format!(
            "<body><p>{PROSE}</p><table><tr><td>The Story</td></tr>{facts}</table></body>"
        ));
        assert!(out.contains("The Story"), "{out}");
    }

    /// A magazine lays out its opening in a grid: the picture in one cell
    /// and its caption in the next.
    #[test]
    fn a_caption_in_the_cell_after_its_picture_joins_the_picture() {
        let out = written(
            r#"<body><header><div class="grid"><div class="cell"><span><picture><img src="/bread.jpg" width="800" height="500" alt="bakery"></picture></span></div></div>
            <div class="grid"><div class="cell"><div class="caption">The bread united a neighborhood.</div></div></div></header>
            <p>In Lyon, bakers take one day off a week.</p></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"bakery\"/><figcaption>The bread united a neighborhood.</figcaption>\n</figure>\n\
             <p>In Lyon, bakers take one day off a week.</p>\n"
        );
        // The caption cell may be a figure of its own, with no picture.
        let out = written(
            r#"<body><div class="lead"><figure><picture><img src="/roe.jpg" width="800" height="500" alt="chains"></picture></figure></div>
            <div class="lead"><figure class="LeadCaptionCredit"><div class="caption"><span class="caption__credit">Illustration by Chloe Cushman</span></div></figure></div>
            <p>In the weeks since the draft leaked.</p></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"chains\"/><figcaption>Illustration by Chloe Cushman</figcaption>\n</figure>\n\
             <p>In the weeks since the draft leaked.</p>\n"
        );
        // A caption box with no picture before it goes with the picture the
        // page drew some other way.
        let out = written(
            r#"<body><p>Before.</p><figure class="video"><figcaption>Photo by Jane Doe via Wire</figcaption></figure><p>After.</p></body>"#,
        );
        assert_eq!(out, "<p>Before.</p>\n<p>After.</p>\n");
    }

    /// A feature letters its caption over a picture drawn by its style
    /// sheet, then sets the caption and the credit again under it.
    #[test]
    fn a_caption_said_again_under_a_picture_the_book_cannot_show_is_said_once() {
        let out = written(
            r#"<body><div class="backgroundFixedPic"><div class="blurb">A teenage girl in Varanasi, India.</div></div>
            <figcaption>A teenage girl in Varanasi, India.</figcaption><figcaption>Photographer: Jane Doe</figcaption>
            <p>She wakes early.</p>
            <img src="/mother.jpg" width="800" height="500" alt=""><figcaption>The teen and her mother.</figcaption><figcaption>Photographer: Jane Doe</figcaption></body>"#,
        );
        assert_eq!(
            out,
            "<p>A teenage girl in Varanasi, India.</p>\n<p>She wakes early.</p>\n\
             <figure><img src=\"images/0.jpg\" alt=\"\"/><figcaption>The teen and her mother. Photographer: Jane Doe</figcaption>\n</figure>\n"
        );
    }

    /// A column shows a grey box in place of its picture and credits it.
    #[test]
    fn the_caption_of_a_picture_the_book_leaves_out_goes_with_it() {
        let out = written(
            r#"<body><div><div><img src="https://example.org/images/legacy-image-placeholder.png" width="980" height="551"><div><figcaption><span>Media Platforms Design Team</span></figcaption></div></div></div>
            <p>Here is what I know about it: nothing.</p></body>"#,
        );
        assert_eq!(out, "<p>Here is what I know about it: nothing.</p>\n");
    }

    #[test]
    fn a_credit_the_caption_already_names_is_not_said_again() {
        let out = written(
            r#"<body><figure><img src="/music.jpg" width="800" height="500" alt=""><span>Thinkstock</span><figcaption>(Copyright: Thinkstock)</figcaption></figure></body>"#,
        );
        assert!(
            out.contains("<figcaption>(Copyright: Thinkstock)</figcaption>"),
            "{out}"
        );
    }

    #[test]
    fn a_link_on_a_line_of_its_own_that_points_at_the_story_read_aloud_or_past_the_page_is_left_out(
    ) {
        let out = written(
            r##"<body><a href="#main-content">Skip to main content</a><div><p>The human egg is a precious resource.</p><a href="https://audio.example.org/show">Listen to this story here</a><div class="authors">by Jane Doe</div></div>
            <p>Read on, or <a href="/share">share</a> it.</p></body>"##,
        );
        assert!(
            !out.contains("Skip to main content") && !out.contains("Listen to this"),
            "{out}"
        );
        assert!(
            out.contains(">share</a> it."),
            "a word linked in a sentence stays: {out}"
        );
    }

    #[test]
    fn a_line_near_the_top_that_only_gives_the_opening_date_is_left_out() {
        let mut body = rebuilt(
            r#"<body><p>A single cell.</p><p>The human egg is a precious resource, exchanged in markets open, gray or black, and we follow it across the world from a clinic in India.</p>
            <p>December 12, 2024</p><img src="/egg.jpg" width="800" height="500"><p>December 12, 2024</p></body>"#,
        );
        drop_repeated_date(&mut body.nodes, "2024-12-12");
        let out = written_from(&body);
        assert_eq!(out.matches("December 12, 2024").count(), 1, "{out}");
        assert!(
            out.ends_with("</figure>\n<p>December 12, 2024</p>\n"),
            "{out}"
        );
        let mut other = rebuilt(
            "<body><p>The human egg is a precious resource, exchanged in markets open, gray or black, and we follow it across the world from a clinic in India to Greece.</p><p>December 11, 2024</p></body>",
        );
        drop_repeated_date(&mut other.nodes, "2024-12-12");
        assert!(written_from(&other).contains("December 11, 2024"));
    }

    /// A magazine's opening: the standfirst again as a heading, a strip of
    /// lettering, the writer and the illustrator in one paragraph, and the
    /// first letter of the story drawn as a picture.
    #[test]
    fn title_art_a_repeated_standfirst_stacked_credits_and_a_drawn_capital_are_left_out() {
        let out = written(
            r#"<body><h2>What the tide left behind.</h2>
            <figure><img alt="" width="350" height="54" src="/art/getting-it.jpeg"></figure>
            <p><strong>By Jane Doe</strong><br><em>Illustration by Ann Lee</em></p>
            <figure><img alt="" width="132" height="139" src="/art/t.png"></figure>
            <p>The Great Chill Massacre of 2014 was not premeditated.</p>
            <figure><img alt="" width="350" height="1210" src="/art/chill.jpeg"></figure></body>"#,
        );
        assert_eq!(
            out,
            "<p>The Great Chill Massacre of 2014 was not premeditated.</p>\n\
             <figure><img src=\"images/0.jpg\" alt=\"\"/></figure>\n"
        );
    }

    #[test]
    fn a_described_small_picture_is_still_a_picture() {
        let body = rebuilt(
            r#"<body><p>Before.</p><img alt="A map of the harbour" width="140" height="120" src="/map.png"><p>After.</p></body>"#,
        );
        assert_eq!(body.pictures.len(), 1);
    }

    #[test]
    fn a_pull_quote_beside_the_paragraph_it_was_lifted_from_is_left_out() {
        let out = written(
            r#"<body><p>The city has so many spare parts from so many civilizations.</p>
            <div class="floated-snippet"><q>Istanbul suffers from its own unkillable, unplanned, and unpredictable success. </q></div>
            <p>If it weren't hard enough, Istanbul suffers from its own unkillable, unplanned, and unpredictable success. Despite being located on a fault line, it grows.</p>
            <p>No, it grows.</p></body>"#,
        );
        assert!(!out.contains("\u{201c}Istanbul"), "{out}");
        assert_eq!(out.matches("unkillable").count(), 1, "{out}");
        assert!(
            out.contains("<p>No, it grows.</p>"),
            "a short echo stays: {out}"
        );
    }

    /// A picture with its caption lettered over it, and the caption and the
    /// credit set again in a wrapper of their own after it.
    #[test]
    fn a_caption_wrapper_after_a_figure_becomes_its_caption_and_the_lettering_over_it_goes() {
        let out = written(
            r#"<body><figure class="backgroundFixedPic"><img src="/teen.jpg" alt="A seated young woman."><p>A teenage girl in Varanasi, India. <span>She was lured into selling her eggs.</span></p></figure>
            <div class="fullWidthCaptionWrapper"><figcaption class="caption">A teenage girl in Varanasi, India. <span>She was lured into selling her eggs.</span></figcaption> <figcaption class="credit">Photographer: Jane Doe</figcaption></div>
            <p>She wakes early.</p></body>"#,
        );
        assert_eq!(
            out,
            "<figure><img src=\"images/0.jpg\" alt=\"A seated young woman.\"/><figcaption>A teenage girl in Varanasi, India. She was lured into selling her eggs. Photographer: Jane Doe</figcaption>\n</figure>\n\
             <p>She wakes early.</p>\n"
        );
    }

    #[test]
    fn a_short_paragraph_wholly_in_bold_that_heads_the_next_becomes_a_heading() {
        let out = written(&format!(
            "<body><p>{PROSE}</p><p><b>Like a Club Between the Eyes</b></p><p>{PROSE}</p>\
             <p><strong>This one ends a sentence.</strong></p><p>{PROSE}</p>\
             <p><b><a href=\"/next\">Next page of the story</a></b></p><p>{PROSE}</p>\
             <p><b>A bold line with little after it</b></p><p>Short.</p></body>"
        ));
        assert!(
            out.contains("<h3>Like a Club Between the Eyes</h3>"),
            "{out}"
        );
        assert!(
            out.contains("<p><strong>This one ends a sentence.</strong></p>"),
            "{out}"
        );
        assert!(!out.contains("<h3><a"), "a link is not a heading: {out}");
        let quoted = written(&format!(
            "<body><p>{PROSE}</p><p><b>\u{201c}blockchain!\u{201d}</b></p><p>{PROSE}</p>\
             <p><b>ooooaaaahhhh\u{2014}</b></p><p>{PROSE}</p></body>"
        ));
        assert!(
            !quoted.contains("<h3>"),
            "a quotation that ends a sentence is no heading: {quoted}"
        );
        assert!(
            out.contains("<p><strong>A bold line with little after it</strong></p>"),
            "{out}"
        );
    }

    /// A magazine's investigation: each photograph in a bold paragraph of
    /// its own, its caption in bold in the next, saying its description.
    #[test]
    fn a_line_that_says_the_description_of_the_lone_picture_before_it_is_its_caption() {
        let out = written(&format!(
            "<body><p>{PROSE}</p><p><strong><img src=\"/tier.jpg\" width=\"800\" height=\"500\" alt=\"Inmates wait while their tier is searched.\"></strong></p>\
             <p><strong>Inmates wait while their tier is searched. </strong></p><p>{PROSE}</p>\
             <p><img src=\"/road.jpg\" width=\"800\" height=\"500\" alt=\"A road.\"></p><p>{PROSE}</p></body>"
        ));
        assert!(
            out.contains("<figure><img src=\"images/0.jpg\" alt=\"Inmates wait while their tier is searched.\"/><figcaption>Inmates wait while their tier is searched."),
            "{out}"
        );
        assert_eq!(
            out.matches("Inmates wait while their tier is searched.")
                .count(),
            2,
            "{out}"
        );
        assert!(
            out.contains(&format!("<p>{PROSE}</p>\n<p>{PROSE}</p>"))
                || out.matches(PROSE).count() == 3
        );
    }

    #[test]
    fn the_bold_words_a_story_opens_with_are_set_plain_and_bold_elsewhere_is_kept() {
        let out = written(
            "<body><p><strong>Here is what I know</strong> about Harry Potter: nothing.</p>\
             <p>Later a <strong>bold</strong> word stays.</p></body>",
        );
        assert_eq!(
            out,
            "<p>Here is what I know about Harry Potter: nothing.</p>\n<p>Later a <strong>bold</strong> word stays.</p>\n"
        );
    }

    #[test]
    fn a_heading_that_says_a_passage_of_the_story_with_words_left_out_is_a_pull_quote() {
        let out = written(&format!(
            "<body><p>{PROSE}</p><h3>But education can produce illusory confidence in all of us</h3>\
             <p>{PROSE}</p><p>{PROSE}</p><h3>Motivated reasoning</h3><p>{PROSE}</p>\
             <p>But education, even when done skillfully, can produce illusory confidence in all of us, as studies of drivers show.</p>\
             <figure><p>The harbour fills and empties with it, which is why the boats sit on the mud.</p></figure></body>"
        ));
        assert!(!out.contains("<h3>But education"), "{out}");
        assert!(out.contains("<h3>Motivated reasoning</h3>"), "{out}");
        let named = written(&format!(
            "<body><p>{PROSE}</p><h3>The Six Sins of the Meritocracy</h3><p>These are the six sins of the meritocracy, as the critics count them.</p></body>"
        ));
        assert!(
            named.contains("<h3>The Six Sins of the Meritocracy</h3>"),
            "a heading naming a phrase stays: {named}"
        );
        assert!(
            !out.contains("<figure>"),
            "a figure of words lifted from the story goes too: {out}"
        );
        assert!(abridged_from(" a b c d ", " x a y b z c d w "));
        assert!(!abridged_from(" a b c d ", " a x x x x x x x x b c d "));
    }

    #[test]
    fn a_short_line_said_three_times_is_said_once_and_furniture_in_a_figure_goes() {
        let line = "<p>From the October 2005 issue of the magazine</p>";
        let out = written(&format!(
            "<body><p>{PROSE}</p>{line}<p>{PROSE}</p>{line}<p>{PROSE}</p>{line}\
             <figure><p>skip past newsletter promotion</p></figure><p>Read More</p><p>{PROSE}</p></body>"
        ));
        assert_eq!(
            out.matches("From the October 2005 issue").count(),
            1,
            "{out}"
        );
        assert!(
            !out.contains("newsletter") && !out.contains("Read More"),
            "{out}"
        );
        let twice = written(&format!(
            "<body><p>{PROSE}</p>{line}<p>{PROSE}</p>{line}</body>"
        ));
        assert_eq!(
            twice.matches("From the October 2005 issue").count(),
            2,
            "a refrain said twice stays"
        );
    }

    /// A newspaper archive's first chapter, indented by setting the whole
    /// of it in a quotation.
    #[test]
    fn a_quotation_holding_most_of_the_story_is_the_page_indenting_it() {
        let out = written(&format!(
            "<body><blockquote><blockquote><p><b>CHAPTER ONE</b></p><p>{PROSE}</p><p>{PROSE}</p><p>{PROSE}</p></blockquote></blockquote></body>"
        ));
        assert!(!out.contains("<blockquote>"), "{out}");
        let quoted = written(&format!(
            "<body><p>{PROSE}</p><blockquote><p>A short quotation.</p></blockquote><p>{PROSE}</p></body>"
        ));
        assert!(
            quoted.contains("<blockquote><p>A short quotation.</p>"),
            "{quoted}"
        );
    }

    #[test]
    fn two_sentences_run_together_get_their_space_back() {
        assert_eq!(
            spaced_sentences("two dozen amyls.All this had been").as_deref(),
            Some("two dozen amyls. All this had been")
        );
        assert_eq!(
            spaced_sentences("handle this situation?One toke").as_deref(),
            Some("handle this situation? One toke")
        );
        assert_eq!(
            spaced_sentences("see example.com/Path and the U.S.A today"),
            None
        );
        assert_eq!(spaced_sentences("node.js.Then"), None);
    }

    #[test]
    fn a_page_break_inside_a_sentence_is_mended_and_its_number_left_out() {
        let paragraphs = [
            "until it drowns. A few",
            "199",
            "insects, such as water-beetles, contrive.",
            "A new paragraph.",
        ];
        assert_eq!(
            reflowed(paragraphs.iter().map(|line| (*line).to_owned()).collect()),
            [
                "until it drowns. A few insects, such as water-beetles, contrive.",
                "A new paragraph."
            ]
        );
    }
}
