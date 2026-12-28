//! Finding the article in a page, and what the page says about it.

use dom_query::{Document, NodeRef};
use dom_smoothie::{Config, Readability, ReadabilityError};

use crate::address;
use crate::matching::Matching;
use crate::Refusal;

/// The most elements a page may have before extraction is refused. A long
/// article with comments is some tens of thousands; past this the page is
/// an application, not something to read.
const MAX_ELEMENTS: usize = 200_000;

/// An article found in a page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Article {
    pub title: String,
    /// The standfirst: the sentence or two a page sets under its headline
    /// to say what the story is, when it marks one.
    pub dek: Option<String>,
    pub byline: Option<String>,
    pub site: Option<String>,
    /// `YYYY-MM-DD`, when the page gave a date that could be read.
    pub published: Option<String>,
    pub language: Option<String>,
    /// The picture the page offers to link previews, already resolved.
    pub lead_image: Option<String>,
    /// The article as HTML, still in the page's own markup.
    pub content: String,
    /// The figure that heads the article, as HTML, when extraction left it
    /// behind.
    pub lead_figure: Option<String>,
    /// The address the page says it lives at, when that is on the same site
    /// as the address it was read from.
    pub canonical: Option<String>,
    /// How much of the whole page's text is link text.
    pub page_text: PageText,
    /// The page's structured data says the story is behind a paywall.
    pub paywalled: bool,
}

/// A page's text weighed against its links, measured on the page as it
/// arrived, before extraction takes it apart.
///
/// An article page says most of what it says in plain text. A section
/// front, an archive or a list of threads says it in links, and the
/// extractor, finding no article, hands back whichever scrap of such a page
/// scored best. The scrap alone cannot be told from a short post; the page
/// around it can.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PageText {
    /// Letters of text in the page's body, ignoring whitespace.
    pub letters: usize,
    /// Those of them that sit inside links.
    pub linked: usize,
    /// Letters the page holds out of sight, outside links: in elements
    /// marked hidden, which a page shows only once its script has run.
    pub hidden: usize,
}

/// Elements left out of [`PageText`]: the site's own menus and small print,
/// which are links on every page of a site and say nothing about this one,
/// and elements whose text is not words on the page at all.
const NOT_PAGE_TEXT: [&str; 9] = [
    "nav", "footer", "aside", "script", "style", "noscript", "template", "svg", "select",
];

/// Measures [`PageText`]. Walked with a stack rather than by recursion,
/// since a page nests as deep as it likes.
fn page_text(document: &Document) -> PageText {
    let mut measured = PageText::default();
    let Some(body) = document.select("body").nodes().first().copied() else {
        return measured;
    };
    let mut pending = vec![(body, false, false)];
    while let Some((node, in_link, out_of_sight)) = pending.pop() {
        if node.is_text() {
            let letters = letters(&node);
            if out_of_sight {
                if !in_link {
                    measured.hidden += letters;
                }
            } else {
                measured.letters += letters;
                if in_link {
                    measured.linked += letters;
                }
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        let name = node.node_name().unwrap_or_default();
        if NOT_PAGE_TEXT.contains(&&*name) {
            continue;
        }
        let out_of_sight = out_of_sight
            || node.has_attr("hidden")
            || node.attr("aria-hidden").as_deref() == Some("true");
        let in_link = in_link || &*name == "a";
        pending.extend(
            node.children()
                .into_iter()
                .map(|child| (child, in_link, out_of_sight)),
        );
    }
    measured
}

/// Marks the figure found by [`find_lead_figure`], so that whether it
/// survived extraction can be seen afterwards.
const LEAD_MARK: &str = "data-cobalt-lead";

/// Finds the figure set above the story inside the page's article element.
///
/// News and magazine pages put the main photograph in the article's header,
/// next to the headline, where the extractor's scoring rarely reaches: it
/// picks the block of paragraphs and keeps what scores alongside it. Browsers
/// show that photograph when the page puts it in the paragraphs' block and
/// lose it otherwise. A book is better with it, so it is found here, before
/// extraction, and put back at the top of the story if extraction dropped it.
fn find_lead_figure(document: &Document) -> Option<String> {
    let container = document
        .select("article")
        .nodes()
        .first()
        .copied()
        .or_else(|| document.select("main").nodes().first().copied())?;
    // Collected first: marking the figure while the walk holds the tree
    // would borrow it twice.
    for node in container.descendants() {
        if !node.is_element() {
            continue;
        }
        match node.node_name().as_deref() {
            Some("p") if letters(&node) >= 100 => return None,
            Some("figure") => {
                let shows_picture = node
                    .descendants_it()
                    .any(|inner| inner.node_name().as_deref() == Some("img"));
                let in_furniture = node
                    .ancestors_it(None)
                    .take_while(|ancestor| ancestor.id != container.id)
                    .chain(std::iter::once(node))
                    .any(|element| crate::body::names_furniture(&element));
                if shows_picture && !in_furniture {
                    node.set_attr(LEAD_MARK, "1");
                    return Some(node.html().to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// What tells one picture from another however a page serves it: its
/// description, and the name of its file without the folders, sizes and
/// crops a picture service puts in front of it.
fn picture_marks(node: &NodeRef<'_>) -> Vec<String> {
    let mut marks = Vec::new();
    for image in std::iter::once(*node)
        .chain(node.descendants_it())
        .filter(|inner| inner.has_name("img"))
    {
        if let Some(alt) = image.attr("alt").map(|alt| comparable(&alt)) {
            if alt.len() >= 8 {
                marks.push(alt);
            }
        }
        let source = ["src", "data-src"]
            .iter()
            .find_map(|attribute| image.attr(attribute))
            .or_else(|| {
                image
                    .attr("srcset")
                    .and_then(|set| set.split_whitespace().next().map(Into::into))
            });
        if let Some(source) = source {
            let path = source.split(['?', '#']).next().unwrap_or_default();
            let file = path.rsplit('/').next().unwrap_or_default().to_lowercase();
            if file.len() >= 8 && file.contains('.') {
                marks.push(file);
            }
        }
    }
    marks
}

/// Whether the story already opens with the picture of the lead figure.
///
/// A page may set its main picture in the header and again at the top of
/// the story, served from two addresses, so the copy in the story is not
/// the marked figure and the figure was put back above it: a magazine
/// story opened with the same photograph twice, each with its credit. The
/// two are known for one picture by their description or their file's
/// name, looked for before the story's first paragraph.
fn opens_with_picture_of(content: &str, figure: &str) -> bool {
    let figure = Document::from(figure);
    let Some(figure_root) = figure.select("body").nodes().first().copied() else {
        return false;
    };
    let wanted = picture_marks(&figure_root);
    if wanted.is_empty() {
        return false;
    }
    let content = Document::from(content);
    let Some(root) = content.select("body").nodes().first().copied() else {
        return false;
    };
    for node in root.descendants_it() {
        if node.has_name("p") && letters(&node) >= 100 {
            return false;
        }
        if node.has_name("img")
            && picture_marks(&node)
                .iter()
                .any(|mark| wanted.contains(mark))
        {
            return true;
        }
    }
    false
}

/// Marks each block found by [`mark_story_parts`] with its group and its
/// place in the group, so that which of them survived extraction can be
/// read off the extractor's answer.
const PART_MARK: &str = "data-cobalt-part";

/// The fewest letters in a paragraph that count it as the story's prose: a
/// couple of lines of a column, longer than any label, credit or button.
const PART_PROSE_LETTERS: usize = 120;

/// One block of a story that a page has split into several.
struct StoryPart {
    group: usize,
    /// The block's mark, as an attribute selector.
    selector: String,
    /// The block as it stood before extraction.
    html: String,
    /// The opening words of its first paragraph, to see whether its text
    /// came through without its mark.
    opening: String,
}

/// The opening words of the first paragraph of the story a block holds
/// itself: a `p` among its own children, long enough to be prose and not
/// mostly a link.
fn prose_opening(node: &NodeRef<'_>) -> Option<String> {
    node.element_children().into_iter().find_map(|child| {
        if !child.has_name("p") {
            return None;
        }
        let total = letters(&child);
        let linked: usize = child
            .descendants_it()
            .filter(|inner| inner.has_name("a"))
            .map(|link| letters(&link))
            .sum();
        (total >= PART_PROSE_LETTERS && linked * 2 < total)
            .then(|| comparable(&child.text()).chars().take(80).collect())
    })
}

/// Whether a block sits in one of the page's own parts, by what an element
/// around it is or what it is called.
fn in_furniture(node: &NodeRef<'_>) -> bool {
    std::iter::once(*node)
        .chain(node.ancestors_it(None))
        .take_while(|element| !element.is_any_of("body, html"))
        .any(|element| {
            element.is_any_of("nav, aside, footer, form, header")
                || crate::body::names_furniture(&element)
        })
}

/// Finds the blocks a story is split into, and marks them.
///
/// A page laid out in rows sets a wide picture between two stretches of the
/// story by closing the story's column, giving the picture a row of its
/// own, and opening a new column after it. Each column is a box with the
/// same class as the others, and the extractor keeps only the box that
/// scores best: a magazine piece came out as its last two thirds, starting
/// at "Furthermore", because its first sixteen paragraphs sat in the box
/// before the picture. Boxes that hold paragraphs of prose themselves and
/// share a tag and a class are taken here for parts of one story, so that
/// they can be put back together afterwards. A box without a class is never
/// one, since every page has those, and nor is one inside a menu, a side
/// note or anything named as furniture.
fn mark_story_parts(document: &Document) -> Vec<StoryPart> {
    // Boxes by tag and class, each with the opening of its prose.
    type Group<'a> = ((String, String), Vec<(NodeRef<'a>, String)>);
    let mut groups: Vec<Group<'_>> = Vec::new();
    for node in document.select("div, section").nodes() {
        let class = node
            .attr("class")
            .map(|class| comparable(&class))
            .unwrap_or_default();
        if class.is_empty() {
            continue;
        }
        let Some(opening) = prose_opening(node) else {
            continue;
        };
        if in_furniture(node) {
            continue;
        }
        let key = (node.node_name().unwrap_or_default().to_string(), class);
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, members)) => members.push((*node, opening)),
            None => groups.push((key, vec![(*node, opening)])),
        }
    }
    let mut parts = Vec::new();
    for (group, (_, members)) in groups
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .enumerate()
    {
        for (place, (node, opening)) in members.into_iter().enumerate() {
            let mark = format!("{group}-{place}");
            node.set_attr(PART_MARK, &mark);
            parts.push(StoryPart {
                group,
                selector: format!("[{PART_MARK}=\"{mark}\"]"),
                html: node.html().to_string(),
                opening,
            });
        }
    }
    parts
}

/// Puts back the parts of a split story that extraction left out, each in
/// its place beside the parts it kept.
///
/// Only a group the extractor kept a part of is looked at, since that is the
/// story; a group it kept none of is some other run of boxes on the page. A
/// part whose words came through anyway, without its mark, is not added a
/// second time.
fn join_story_parts(content: &str, parts: &[StoryPart]) -> String {
    if parts.is_empty() || !content.contains(PART_MARK) {
        return content.to_owned();
    }
    let document = Document::from(content);
    let kept = |part: &StoryPart| document.select(&part.selector).nodes().first().copied();
    let groups: std::collections::BTreeSet<usize> = parts
        .iter()
        .filter(|part| kept(part).is_some())
        .map(|part| part.group)
        .collect();
    let text = comparable(&document.select("body").text());
    let mut joined = false;
    for group in groups {
        // A missing part goes after the last part before it that is there,
        // or, when none is, before the first part that is.
        let mut last: Option<NodeRef<'_>> = None;
        let mut waiting: Vec<&str> = Vec::new();
        for part in parts.iter().filter(|part| part.group == group) {
            if let Some(found) = kept(part) {
                for html in waiting.drain(..) {
                    found.before_html(html);
                }
                last = Some(found);
                continue;
            }
            if text.contains(&part.opening) {
                continue;
            }
            joined = true;
            match last {
                Some(before) => {
                    before.after_html(part.html.as_str());
                    last = before.next_element_sibling().or(Some(before));
                }
                None => waiting.push(&part.html),
            }
        }
    }
    if joined {
        document.html().to_string()
    } else {
        content.to_owned()
    }
}

/// Elements that stand as blocks of their own among a run of text, and so
/// end the paragraph before them without being part of one.
const STANDS_ALONE: &str = "p, div, table, ul, ol, dl, blockquote, pre, hr, figure, \
                            h1, h2, h3, h4, h5, h6, section, article, form";

/// Makes paragraphs of text that is parted only by pairs of line breaks.
///
/// A page written before paragraph markup was usual, or by a tool that
/// never learned it, runs its whole text inside one cell or one `font`
/// element and ends each paragraph with two `<br>`. The extractor has a
/// pass for this, and it goes wrong at the edges: a note's number set in an
/// element of its own was left standing between two paragraphs, the bracket
/// before a numbered note became a paragraph of one character, and a break
/// before an element rather than before text was dropped, running an
/// acknowledgement on from the last note. Doing it here, on the page as it
/// was written and before anything else has rearranged it, leaves the
/// extractor nothing to guess: every run between two double breaks becomes
/// a paragraph, whatever it starts with, and a single break is left as the
/// new line it is.
fn part_at_double_breaks(document: &Document) {
    let mut seen = std::collections::BTreeSet::new();
    let parents: Vec<NodeRef<'_>> = document
        .select("br")
        .nodes()
        .iter()
        .filter_map(NodeRef::parent)
        .filter(|parent| seen.insert(parent.id))
        .collect();
    for parent in parents {
        if parent.is_any_of("pre, pre *, textarea, script, style") {
            continue;
        }
        part_children_at_double_breaks(document, &parent);
    }
}

/// Whether a node is only the space between two things: blank text, or a
/// comment.
fn is_blank(node: &NodeRef<'_>) -> bool {
    node.is_comment() || (node.is_text() && node.text().trim().is_empty())
}

fn part_children_at_double_breaks(document: &Document, parent: &NodeRef<'_>) {
    let mut runs: Vec<Vec<NodeRef<'_>>> = Vec::new();
    let mut run: Vec<NodeRef<'_>> = Vec::new();
    // The breaks met since the last words, and the blanks between them.
    let mut held: Vec<NodeRef<'_>> = Vec::new();
    let mut breaks = 0;
    let mut doubles: Vec<NodeRef<'_>> = Vec::new();
    for child in parent.children() {
        if child.has_name("br") {
            breaks += 1;
            held.push(child);
            continue;
        }
        if breaks > 0 && is_blank(&child) {
            held.push(child);
            continue;
        }
        if breaks >= 2 {
            doubles.append(&mut held);
            runs.push(std::mem::take(&mut run));
        } else {
            run.append(&mut held);
        }
        breaks = 0;
        if child.is_element() && child.is_any_of(STANDS_ALONE) {
            runs.push(std::mem::take(&mut run));
        } else {
            run.push(child);
        }
    }
    if breaks >= 2 {
        doubles.append(&mut held);
    } else {
        run.append(&mut held);
    }
    runs.push(run);
    if doubles.is_empty() {
        return;
    }
    for held in doubles {
        held.remove_from_parent();
    }
    for run in runs {
        let Some(first) = run.iter().find(|node| !is_blank(node)) else {
            continue;
        };
        let paragraph = document.tree.new_element("p");
        first.insert_before(&paragraph);
        for node in &run {
            paragraph.append_child(node);
        }
    }
}

/// The most letters a box named for furniture may hold and be taken out
/// before extraction: a line or two.
const NAMED_NOTE_LETTERS: usize = 300;

/// Takes out the boxes a page names as a cookie or consent notice, whatever
/// their size.
///
/// A consent manager draws its box over the story while it waits for an
/// answer, and a page loaded in a browser is taken with the box still open.
/// Extraction rewrites the box as plain paragraphs and its name goes with
/// it, so a news site's story came out as its own lead picture followed by
/// three paragraphs about vendors and cookies. Its size says nothing: with
/// every vendor and purpose listed in hidden tabs, one notice held twenty
/// thousand letters. A box that holds the story's headline, its article or
/// its main element is left alone, for the site that names its whole page
/// after the banner it shows.
fn drop_cookie_notices(document: &Document) {
    for node in document.select("div, section, aside, dialog, form").nodes() {
        if !crate::body::names_a_cookie_notice(node) {
            continue;
        }
        if node
            .descendants_it()
            .any(|inner| inner.is_any_of("article, main, h1"))
        {
            continue;
        }
        node.remove_from_parent();
    }
}

/// Takes out the small boxes of words a page names as furniture.
///
/// The rebuild leaves these out by their names, and it never saw them. A
/// box that holds only a line of words is rewritten by the extractor as a
/// plain paragraph, and the class that said what it was goes with the box:
/// the note at the head of a reference article pointing at another article
/// of a similar name, and the line under the title saying which site this
/// is, both came out as the story's opening paragraphs. Only a box with no
/// blocks inside it and little in it is taken here, which no article is
/// written in; anything larger keeps its name and is judged afterwards.
fn drop_named_notes(document: &Document) {
    for node in document.select("div, section, aside").nodes() {
        if !crate::body::names_furniture(node) {
            continue;
        }
        let holds_blocks = node
            .element_children()
            .iter()
            .any(|child| child.is_any_of(STANDS_ALONE));
        let size = letters(node);
        if holds_blocks || size == 0 || size > NAMED_NOTE_LETTERS {
            continue;
        }
        node.remove_from_parent();
    }
}

/// The longest a box named as a caption may be and still be rewritten as
/// one: a few sentences and a credit.
const CAPTION_BOX_LETTERS: usize = 600;

/// Rewrites a box that is named as a picture's caption or credit, and holds
/// only a line, as the caption element.
///
/// The extractor rewrites a box holding only a line as a plain paragraph,
/// and the class that said it was a caption goes with the box. A feature's
/// caption and credit came out as two paragraphs of the story under their
/// picture that way, the caption said twice where the page had set it over
/// the picture as well. As a caption element the box is what its name
/// said, which the extractor leaves alone and the rebuild sets under its
/// picture.
fn name_captions(document: &Document) {
    for node in document.select("div, p").nodes() {
        if !crate::body::names_a_caption(node) || node.is_any_of("figure *, figcaption *") {
            continue;
        }
        let holds_blocks = node
            .descendants_it()
            .any(|inner| inner.is_element() && inner.is_any_of(STANDS_ALONE));
        let holds_picture = node
            .descendants_it()
            .any(|inner| inner.is_any_of("img, picture, video, iframe"));
        let size = letters(node);
        if holds_blocks || holds_picture || size == 0 || size > CAPTION_BOX_LETTERS {
            continue;
        }
        node.rename("figcaption");
        set_as_figure(node);
    }
}

/// Makes the box a caption sits in a figure, when the box holds only the
/// caption and the picture it captions.
///
/// The extractor clears a box whose words are mostly a link, and counts a
/// caption element as neither prose nor picture. A magazine set a map and a
/// child's drawing in such boxes, each captioned with a link to a related
/// story, and once the captions were named the boxes went, pictures and
/// all. A figure is the one box the extractor never clears that way, and a
/// box holding a picture and its caption is one.
fn set_as_figure(caption: &NodeRef<'_>) {
    let Some(parent) = caption.parent() else {
        return;
    };
    if !parent.is_any_of("div") || parent.is_any_of("figure *") {
        return;
    }
    let others: Vec<_> = parent
        .element_children()
        .into_iter()
        .filter(|child| child.id != caption.id)
        .collect();
    let picture_only = !others.is_empty()
        && others.iter().all(|child| {
            child.is_any_of("img, picture")
                || (child
                    .descendants_it()
                    .any(|inner| inner.is_any_of("img, picture"))
                    && letters(child) == 0
                    && !child
                        .descendants_it()
                        .any(|inner| inner.is_element() && inner.is_any_of(STANDS_ALONE)))
        });
    if picture_only {
        parent.rename("figure");
    }
}

/// Class names a page gives a heading set inside its story, written
/// without their hyphens: a chapter's number and name, a section's head, a
/// kicker over it.
const HEADING_NAMES: [&str; 13] = [
    "chapterhead",
    "chaptertitle",
    "sectionhead",
    "sectionheading",
    "sectiontitle",
    "subhead",
    "subheading",
    "subhed",
    "crosshead",
    "title",
    "subtitle",
    "kicker",
    "hed",
];

/// Words in a class that say a short line is about the story rather than
/// a part of it, which a heading's name beside them does not change.
const NOT_HEADING_WORDS: [&str; 7] = [
    "byline", "author", "date", "time", "credit", "caption", "meta",
];

/// The longest line, in letters, taken for a heading by its class: a dozen
/// short words.
const NAMED_HEADING_LETTERS: usize = 100;

/// How many boxes after a heading are looked through for the prose it
/// heads.
const HEADING_REACH: usize = 12;

/// Whether a line ends a sentence, or a clause, looking past the quotation
/// marks and brackets that close after the stop: “blockchain!” ends one. A
/// line broken off with a dash, a shout cut short, ends one too.
pub(crate) fn ends_a_sentence(line: &str) -> bool {
    line.trim_end()
        .trim_end_matches(['"', '\'', '\u{201d}', '\u{2019}', ')', ']', '\u{bb}'])
        .ends_with(['.', '!', '?', ',', ';', '\u{2026}', '\u{2014}', '\u{2013}'])
}

/// Whether a class names its element as a heading inside the story.
fn names_a_heading(node: &NodeRef<'_>) -> bool {
    node.attr("class").is_some_and(|class| {
        let words: Vec<String> = class
            .split_whitespace()
            .map(|name| {
                name.chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect::<String>()
                    .to_ascii_lowercase()
            })
            .collect();
        let about = class
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                NOT_HEADING_WORDS
                    .iter()
                    .any(|known| word.eq_ignore_ascii_case(known))
            });
        !about
            && words
                .iter()
                .any(|word| HEADING_NAMES.contains(&word.as_str()))
    })
}

/// Whether a paragraph is running prose, by its length.
fn is_prose(node: &NodeRef<'_>) -> bool {
    node.has_name("p") && letters(node) >= PART_PROSE_LETTERS
}

/// Rewrites a short box that is named as a heading, and stands between
/// paragraphs of the story, as a heading.
///
/// A long feature set the number and the name of each chapter in boxes
/// its style sheet made large, "1. Don't tell your mother" over "The Teen",
/// and the extractor rewrote each box as a plain paragraph, so the book ran
/// its chapters together with nothing to show where one began. A box is
/// taken for a heading only when its class says so, it holds a line of a
/// dozen words or fewer that does not end a sentence, prose comes before
/// it and soon after it, and it sits nowhere a page keeps its own parts or
/// a picture's. The first of two such boxes side by side is the heading and
/// the second the line under it, and a box holding nothing but them is
/// taken away so that it is not judged as an empty block.
fn name_headings(document: &Document) {
    let order: Vec<NodeRef<'_>> = document.select("p, div").nodes().to_vec();
    let mut seen_prose = false;
    let mut renamed: Vec<NodeRef<'_>> = Vec::new();
    for (at, node) in order.iter().enumerate() {
        if is_prose(node) {
            seen_prose = true;
            continue;
        }
        if !seen_prose || !names_a_heading(node) || crate::body::names_a_caption(node) {
            continue;
        }
        if node.is_any_of(
            "header *, nav *, aside *, footer *, figure *, figcaption *, form *, a *, li *, \
             h1 *, h2 *, h3 *, h4 *, h5 *, h6 *",
        ) {
            continue;
        }
        let holds_blocks = node
            .descendants_it()
            .any(|inner| inner.is_element() && inner.is_any_of(STANDS_ALONE));
        let holds_picture = node
            .descendants_it()
            .any(|inner| inner.is_any_of("img, picture, video, iframe, svg"));
        let text = node.text();
        let line = text.trim();
        let size = letters(node);
        let ends_a_sentence = ends_a_sentence(line);
        let linked: usize = node
            .descendants_it()
            .filter(|inner| inner.has_name("a"))
            .map(|link| letters(&link))
            .sum();
        if holds_blocks
            || holds_picture
            || size == 0
            || size > NAMED_HEADING_LETTERS
            || line.split_whitespace().count() > 12
            || ends_a_sentence
            || linked * 2 > size
        {
            continue;
        }
        let heads_prose = order
            .iter()
            .skip(at + 1)
            .take(HEADING_REACH)
            .any(|later| is_prose(later));
        if !heads_prose {
            continue;
        }
        let under = node
            .prev_element_sibling()
            .is_some_and(|before| renamed.iter().any(|done| done.id == before.id));
        node.rename(if under { "h3" } else { "h2" });
        renamed.push(*node);
    }
    for heading in &renamed {
        let Some(wrapper) = heading.parent() else {
            continue;
        };
        let only_headings = wrapper.has_name("div")
            && wrapper.children().iter().all(|child| {
                (child.is_text() && child.text().trim().is_empty())
                    || renamed.iter().any(|done| done.id == child.id)
            });
        if only_headings {
            heading.unwrap_node();
        }
    }
}

/// The address a style gives as an element's background picture.
fn background_address(style: &str) -> Option<&str> {
    let at = style.find("background-image")?;
    let rest = &style[at..];
    let open = rest.find("url(")? + 4;
    let close = rest[open..].find(')')? + open;
    let address = rest[open..close].trim().trim_matches(['"', '\'']).trim();
    (!address.is_empty() && !address.starts_with("data:")).then_some(address)
}

/// The fewest words a background picture's description has for the
/// picture to be one of the story's: a phrase, not a label.
const BACKGROUND_DESCRIPTION_WORDS: usize = 3;

/// Rewrites an element that shows a described picture as its background as
/// a figure holding that picture.
///
/// A long feature drew each chapter's photograph as the background of a
/// box, through its style, and described it in the box's title for screen
/// readers. The book saw no picture at all, only the words lettered over
/// it. A box whose style names a background picture and that describes it,
/// in a title, a label or as an image by its role, is the picture: the
/// description is the picture's own, and the words lettered over it stay
/// in the figure, where the caption set after it is matched against them.
/// A box with no description, or one of a word or two, is decoration.
fn picture_backgrounds(document: &Document) {
    for node in document.select("[style*=background-image]").nodes() {
        let Some(style) = node.attr("style") else {
            continue;
        };
        let Some(address) = background_address(&style) else {
            continue;
        };
        if node
            .is_any_of("img, picture, svg, figure, a, button, header *, nav *, footer *, aside *")
        {
            continue;
        }
        let described = node.attr("title").or_else(|| node.attr("aria-label"));
        let description = described.as_deref().map(str::trim).unwrap_or_default();
        let shown_as_image = node.attr("role").is_some_and(|role| role.trim() == "img");
        let words = description.split_whitespace().count();
        if words < BACKGROUND_DESCRIPTION_WORDS && !(shown_as_image && words > 0) {
            continue;
        }
        let holds_picture = node
            .descendants_it()
            .any(|inner| inner.is_any_of("img, picture"));
        if holds_picture {
            continue;
        }
        node.prepend_html(format!(
            r#"<img src="{}" alt="{}">"#,
            crate::body::escape(address),
            crate::body::escape(description)
        ));
        node.rename("figure");
        node.remove_attr("style");
    }
}

/// Puts the still a video shows before it plays in the video's place.
///
/// A book cannot play a video, and leaving it out whole left the words that
/// speak of it pointing at nothing. The still is the picture the page itself
/// shows there. A video that starts alone and goes round without sound is
/// decoration and names no still worth keeping.
fn keep_video_stills(document: &Document) {
    for video in document.select("video[poster]").nodes() {
        let still = video.attr("poster").unwrap_or_default();
        let still = still.trim();
        if still.is_empty() || still.starts_with("data:") || video.has_attr("loop") {
            continue;
        }
        let described = video.attr("aria-label").or_else(|| video.attr("title"));
        video.replace_with_html(format!(
            r#"<figure><img src="{}" alt="{}"></figure>"#,
            crate::body::escape(&still.replace(' ', "%20")),
            crate::body::escape(described.as_deref().unwrap_or("Video").trim())
        ));
    }
}

/// Raises the marks of footnotes that a page raises with its style sheet only.
///
/// Such a mark is a bare number in a link to a place further down, and without
/// the sheet it reads as part of the word before it. The number at the note
/// itself has no text before it and stays as it is.
fn raise_footnote_marks(document: &Document) {
    for link in document.select(r##"a[href*="#"]"##).nodes() {
        let mark = link.text();
        let mark = mark.trim().trim_matches(['[', ']']);
        let is_mark = !mark.is_empty()
            && mark.len() <= 3
            && (mark.bytes().all(|b| b.is_ascii_digit()) || matches!(mark, "*" | "†" | "‡"));
        let follows_text = link
            .prev_sibling()
            .is_some_and(|before| !before.text().trim().is_empty());
        let named = link.attr("class").is_some_and(|c| c.contains("footnote"))
            || link.attr("id").is_some_and(|id| id.contains("fn"));
        let is_raised = !link.element_children().is_empty()
            || link
                .parent()
                .is_some_and(|parent| parent.node_name().as_deref() == Some("sup"));
        if is_mark && follows_text && named && !is_raised {
            link.wrap_html("<sup></sup>");
        }
    }
}

/// Gives an `img` that names no source of its own the list its `picture`
/// offers.
///
/// A page that serves each picture in several sizes writes them on the
/// `source` elements and leaves the `img` between them bare. The extractor
/// judges an `img` by its own attributes, takes a bare one for a stand-in
/// that a script was going to fill, and removes it, and every picture of
/// such an article went with it. With the list copied onto the `img`, it is
/// kept, and the rebuild still reads every size the `picture` offers.
fn adopt_picture_sources(document: &Document) {
    for picture in document.select("picture").nodes() {
        let children = picture.children();
        let Some(image) = children
            .iter()
            .find(|child| child.node_name().as_deref() == Some("img"))
        else {
            continue;
        };
        let named = |attribute: &str| {
            image
                .attr(attribute)
                .is_some_and(|value| !value.trim().is_empty() && !value.starts_with("data:"))
        };
        if named("src") || crate::body::names_a_source(image) {
            continue;
        }
        let offered = children
            .iter()
            .filter(|child| child.node_name().as_deref() == Some("source"))
            .find_map(|source| source.attr("srcset").or_else(|| source.attr("data-srcset")));
        if let Some(offered) = offered {
            image.set_attr("srcset", &offered);
        }
    }
}

/// Words that, in what a page calls an element, name the standfirst.
const DEK_WORDS: [&str; 12] = [
    "standfirst",
    "dek",
    "deck",
    "subhead",
    "subheadline",
    "subtitle",
    "strapline",
    "teaser",
    "summary",
    "description",
    "excerpt",
    "tagline",
];

/// The fewest and the most letters a standfirst has. Shorter is a label;
/// longer is the story's opening paragraphs under a class that happens to
/// say "summary".
const DEK_LETTERS: (usize, usize) = (20, 400);

/// How many elements after the headline are looked at for a standfirst. It
/// sits directly under the headline, with at most a byline, a date and a
/// share bar between.
const DEK_REACH: usize = 120;

/// Whether what a page calls an element names a standfirst: its class, its
/// id, or one of the attributes templates label their parts with.
fn names_a_dek(node: &NodeRef<'_>) -> bool {
    node.attrs().iter().any(|attribute| {
        let name = &*attribute.name.local;
        let labels = matches!(name, "class" | "id" | "itemprop") || name.starts_with("data-");
        labels
            && attribute.value.len() <= 200
            && attribute
                .value
                .split(|c: char| !c.is_ascii_alphanumeric())
                .flat_map(humps)
                .any(|word| {
                    DEK_WORDS
                        .iter()
                        .any(|known| word.eq_ignore_ascii_case(known))
                })
    })
}

/// A word and the words it is made of when written with capitals for
/// spaces: `ContentHeaderDek` is itself and `Content`, `Header` and `Dek`.
///
/// Pages whose style sheets are written alongside their components name
/// each element after its component, run together that way and followed by
/// a code, so the standfirst of a magazine's essays was called
/// `SplitScreenContentHeaderDek-juwmcJ`. Read only as a whole word that
/// never says "dek", and the standfirst came out as the story's first
/// paragraph, with the date under it.
fn humps(word: &str) -> impl Iterator<Item = &str> {
    let mut starts: Vec<usize> = word
        .char_indices()
        .zip(word.chars().skip(1))
        .filter(|((_, before), after)| before.is_ascii_lowercase() && after.is_ascii_uppercase())
        .map(|((at, _), _)| at + 1)
        .collect();
    let whole = starts.is_empty();
    starts.insert(0, 0);
    starts.push(word.len());
    let parts: Vec<&str> = starts
        .windows(2)
        .map(|pair| &word[pair[0]..pair[1]])
        .collect();
    std::iter::once(word).chain(parts.into_iter().skip(usize::from(whole)))
}

/// The standfirst set under one first-level heading, if the page marks one.
fn dek_under(body: &NodeRef<'_>, headline: &NodeRef<'_>) -> Option<String> {
    let mut passed = false;
    let mut seen = 0;
    for node in body.descendants_it() {
        if !passed {
            passed = node.id == headline.id;
            continue;
        }
        if !node.is_element() {
            continue;
        }
        seen += 1;
        if seen > DEK_REACH {
            break;
        }
        let name = node.node_name().unwrap_or_default();
        if !matches!(
            &*name,
            "p" | "div" | "h2" | "h3" | "h4" | "span" | "section"
        ) {
            continue;
        }
        let letters = letters(&node);
        if !names_a_dek(&node) {
            // The story has started.
            if &*name == "p" && letters >= 100 {
                break;
            }
            continue;
        }
        let within = (DEK_LETTERS.0..=DEK_LETTERS.1).contains(&letters);
        let plain = !node.descendants_it().any(|inner| {
            inner.is_any_of("a, button, input, form, img, picture, svg, time, ul, ol, table")
        });
        // A cookie notice describes each kind of cookie in a box its
        // template calls a description, and a notice is often set at the
        // foot of the page under a heading of its own.
        let outside = !node.ancestors_it(None).any(|ancestor| {
            ancestor.is_any_of("nav, aside, footer, form, a, button")
                || crate::body::names_a_cookie_notice(&ancestor)
        }) && !crate::body::names_a_cookie_notice(&node);
        if within && plain && outside {
            return cleaned(Some(node.text().to_string()));
        }
    }
    None
}

/// The most first-level headings looked under for a standfirst. A page has
/// one, or one for the site and one for the story.
const MOST_HEADLINES: usize = 4;

/// Finds the standfirsts a page sets under its headlines, each with the
/// headline it stands under.
///
/// Only one the page marks as such, and only directly under a headline: the
/// description a page gives link previews is as often a line written for a
/// search engine as it is the standfirst, and every site has cards and
/// footers whose classes say "description" too. The search starts at a
/// first-level heading and ends at the story's first paragraph, which is as
/// far as a standfirst is ever set from its headline.
///
/// Read before extraction, which takes the page apart, and matched to the
/// title afterwards, since only extraction says which heading is the title.
fn find_deks(document: &Document) -> Vec<(String, String)> {
    let Some(body) = document.select("body").nodes().first().copied() else {
        return Vec::new();
    };
    document
        .select("h1")
        .nodes()
        .iter()
        .take(MOST_HEADLINES)
        .filter_map(|headline| {
            let dek = dek_under(&body, headline)?;
            Some((comparable(&headline.text()), dek))
        })
        .collect()
}

/// The standfirst that belongs to `title`: the one under the heading that
/// says the title, or the only one the page has.
fn dek_for(deks: &[(String, String)], title: &str) -> Option<String> {
    let title = comparable(title);
    let under_title = deks.iter().find(|(headline, _)| {
        !title.is_empty() && (headline == &title || headline.contains(&title))
    });
    let ((Some((_, dek)), _) | (None, [(_, dek)])) = (under_title, deks) else {
        return None;
    };
    (comparable(dek) != title).then(|| dek.clone())
}

/// The fewest words a printed headline has to have to stand in for the
/// title. A shorter one is as likely the site's name set as a heading.
const HEADLINE_WORDS: usize = 3;

/// What the page prints as its first headings, of the first two levels. A
/// manual sets the name of the work as its first-level heading on every
/// page and the page's own name as the second, so the second is looked at
/// too; [`headline_of`] takes neither unless the title repeats it.
fn find_headlines(document: &Document) -> Vec<String> {
    document
        .select("h1, h2")
        .nodes()
        .iter()
        .take(MOST_HEADLINES)
        .filter_map(|headline| cleaned(Some(headline.text().to_string())))
        .collect()
}

/// The headline the page prints, when the title it gives its window is
/// that headline with more tacked on after it.
///
/// A manual or a reference page titles its window with the page, then the
/// section, then the work it belongs to, and the site's name is not always
/// among them to be recognised and cut. The headline printed on the page is
/// what its writer called it, so when the title only repeats it and goes
/// on, the headline is the title.
///
/// The two are matched letter for letter, ignoring case, spaces and
/// punctuation, since a page punctuates its headline as it likes: a
/// magazine printed "Nora Ephron: On Maintenance" and titled the window
/// "Nora Ephron on Maintenance - Remembering Nora Ephron".
fn headline_of(headlines: &[String], title: &str) -> Option<String> {
    headlines
        .iter()
        .find(|headline| {
            headline.split_whitespace().count() >= HEADLINE_WORDS
                && rest_after(title, headline).is_some_and(|rest| {
                    // The headline's own closing mark, a question mark or a
                    // full stop, comes before the separator.
                    let rest = rest
                        .trim_start_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace());
                    SEPARATORS
                        .iter()
                        .any(|separator| rest.starts_with(separator))
                })
        })
        .cloned()
}

/// Marks between the steps of a window title written as the way to the page.
const STEPS: [&str; 3] = [" \u{bb} ", " \u{203a} ", " > "];

/// The last step of a window title that is written as the way to the page,
/// "Harbour Blog \u{bb} Archive \u{bb} Spring tides", when the page prints it as a
/// heading.
///
/// The end of a title is usually the site's name and is what the extractor
/// cuts off, which left every post of such a blog called "Harbour Blog \u{bb}
/// Archive". However short the name is, the page printing it settles that it
/// is the page's own, unless it is the site's, by the name the site gives
/// itself or by its address.
fn end_of_path(
    headlines: &[String],
    title: Option<&str>,
    site: Option<&str>,
    page: &str,
) -> Option<String> {
    let title = title?;
    let last = STEPS
        .iter()
        .find_map(|mark| title.rsplit_once(mark))
        .map(|(_, last)| comparable(last))?;
    let only_letters = |text: &str| -> String {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let host = only_letters(&address::host_of(page).unwrap_or_default());
    if site.is_some_and(|site| comparable(site) == last) || host.contains(&only_letters(&last)) {
        return None;
    }
    headlines
        .iter()
        .find(|headline| comparable(headline) == last)
        .cloned()
}

/// What `title` goes on with after the letters and digits of `printed`, in
/// order and ignoring case, when it starts with them.
fn rest_after<'a>(title: &'a str, printed: &str) -> Option<&'a str> {
    let mut wanted = printed
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .peekable();
    wanted.peek()?;
    for (at, c) in title.char_indices() {
        if !c.is_alphanumeric() {
            continue;
        }
        for lower in c.to_lowercase() {
            if wanted.next() != Some(lower) {
                return None;
            }
        }
        if wanted.peek().is_none() {
            return Some(&title[at + c.len_utf8()..]);
        }
    }
    None
}

/// Marks a page sets before its title in the window's title bar, where they
/// point at the headline: a guillemet, an arrow, a bullet, a bar.
const TITLE_MARKS: [char; 10] = [
    '\u{bb}', '\u{ab}', '\u{203a}', '\u{2039}', '\u{2022}', '\u{b7}', '|', '>', '\u{2192}',
    '\u{25b8}',
];

/// The title without the marks a page sets before it. A sports site titled
/// every story "» Sea of Crises", and the book's headline opened with the
/// mark.
fn without_marks(title: &str) -> String {
    let trimmed = title.trim_start_matches(|c: char| TITLE_MARKS.contains(&c) || c.is_whitespace());
    if trimmed.is_empty() {
        title.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Lowercased words with whitespace collapsed, for comparing two lines.
fn comparable(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn cleaned(value: Option<String>) -> Option<String> {
    let value = value?;
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    (!value.is_empty()).then_some(value)
}

/// The calendar date at the start of a timestamp, if it is one.
///
/// Pages write `2024-05-01`, `2024-05-01T09:30:00Z` and
/// `2024-05-01T09:30+02:00`. Anything that does not start with a real
/// date is left out rather than guessed at.
#[must_use]
pub fn date_of(value: &str) -> Option<String> {
    let value = value.trim();
    let date = value.get(..10)?;
    let bytes = date.as_bytes();
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && bytes[4] == b'-' && digits(5..7) && bytes[7] == b'-' && digits(8..10)) {
        return None;
    }
    let month: u32 = date[5..7].parse().ok()?;
    let day: u32 = date[8..10].parse().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then(|| date.to_owned())
}

/// What a page's `<title>` puts between the headline and the site's name.
const SEPARATORS: [&str; 7] = [
    " | ",
    " - ",
    " \u{2013} ",
    " \u{2014} ",
    " \u{b7} ",
    " :: ",
    " / ",
];

/// What a page says about itself outside the story, read before extraction
/// takes the page apart.
#[derive(Default)]
struct Labels {
    /// The name the page gives its site for link previews.
    site: Option<String>,
    /// The page's `<title>`, site name and all.
    title: Option<String>,
    /// Authors the page's structured data calls organisations.
    organisations: Vec<String>,
    /// The page's canonical link, as written.
    canonical: Option<String>,
    /// Who the page's metadata says wrote it, by name.
    authors: Vec<String>,
    /// The page's structured data says the story is not free to read.
    paywalled: bool,
}

/// The metadata pages name their writers in, each a plain name where it is
/// given at all. `article:author` is often a profile address instead, which
/// is passed over.
const AUTHOR_META: [&str; 7] = [
    r#"meta[name="author"]"#,
    r#"meta[name="citation_author"]"#,
    r#"meta[property="article:author"]"#,
    r#"meta[name="parsely-author"]"#,
    r#"meta[name="sailthru.author"]"#,
    r#"meta[name="dc.creator"]"#,
    r#"meta[name="DC.creator"]"#,
];

fn authors_in(document: &Document) -> Vec<String> {
    let mut authors: Vec<String> = Vec::new();
    for selector in AUTHOR_META {
        for node in document.select(selector).nodes() {
            let Some(name) = cleaned(node.attr("content").map(|value| value.to_string())) else {
                continue;
            };
            if address::is_web_address(&name)
                || authors
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            authors.push(name);
        }
    }
    authors
}

/// Where a byline read off the page runs its writer's name into the words
/// beside it, the names the metadata gives instead.
///
/// A page that sets the name, the date and the reading time side by side
/// with nothing but its style sheet between them reads, taken as text, as
/// one word: `hiblick4th Dec 20265 min read`. Its metadata says plainly
/// that the writer is `hiblick`. A byline whose names stand apart, `Jane
/// Doe, Science Correspondent`, is the page's own and is kept as it is.
fn with_names_apart(byline: Option<String>, authors: &[String]) -> Option<String> {
    let byline = byline?;
    let lower = byline.to_lowercase();
    let runs_on = authors.iter().any(|name| {
        let name = name.to_lowercase();
        lower.match_indices(&name).any(|(at, found)| {
            let before = lower[..at].chars().next_back();
            let after = lower[at + found.len()..].chars().next();
            before.is_some_and(char::is_alphanumeric) || after.is_some_and(char::is_alphanumeric)
        })
    });
    if runs_on {
        Some(authors.join(", "))
    } else {
        Some(byline)
    }
}

fn labels(document: &Document) -> Labels {
    let site = document
        .select(r#"meta[property="og:site_name"]"#)
        .attr("content")
        .map(|value| value.to_string());
    let title = document
        .select("title")
        .nodes()
        .first()
        .map(|node| node.text().to_string());
    let mut organisations = Vec::new();
    let mut paywalled = false;
    for script in document
        .select(r#"script[type="application/ld+json"]"#)
        .nodes()
    {
        if let Ok(value) = kobo_json::parse(&script.text()) {
            organisations_in(&value, &mut organisations, 0);
            paywalled |= says_not_free(&value, 0);
        }
    }
    let canonical = document
        .select(r#"link[rel="canonical"]"#)
        .attr("href")
        .map(|value| value.trim().to_owned());
    Labels {
        site: cleaned(site),
        title: cleaned(title),
        organisations,
        authors: authors_in(document),
        canonical,
        paywalled,
    }
}

/// Whether a block of structured data says the story is not free to read:
/// `isAccessibleForFree` set false on the article, or on the part of the
/// page it names with `hasPart`, in a block, a list of them, or a graph.
///
/// This is how a publication tells search engines which pages sit behind
/// its paywall, so it is the page's own word on the matter. It is only
/// ever weighed together with how much of the story arrived, since some
/// sites set it on every page and still serve every word.
fn says_not_free(value: &kobo_json::Value, depth: u8) -> bool {
    if depth > 4 {
        return false;
    }
    if let Some(items) = value.as_array() {
        return items
            .iter()
            .take(32)
            .any(|item| says_not_free(item, depth + 1));
    }
    let flag = value.get("isAccessibleForFree").is_some_and(|flag| {
        flag.as_bool() == Some(false)
            || flag
                .as_str()
                .is_some_and(|said| said.trim().eq_ignore_ascii_case("false"))
    });
    flag || ["@graph", "hasPart"]
        .iter()
        .filter_map(|key| value.get(key))
        .any(|inner| says_not_free(inner, depth + 1))
}

/// The address a page says it lives at.
///
/// A wiki serves the same article at every name that redirects to it, each
/// under its own address, and one clipped under three names arrived as three
/// copies. The canonical link names the one page they all are. It is taken
/// only on the site the page was read from, or one of its own subdomains, so
/// a page cannot pass itself off as another site's.
fn canonical_of(written: Option<&str>, page: &str) -> Option<String> {
    let canonical = address::resolve(page, written?)?;
    if !address::is_web_address(&canonical) {
        return None;
    }
    let (read, named) = (address::host_of(page)?, address::host_of(&canonical)?);
    let within = |inner: &str, outer: &str| inner == outer || inner.ends_with(&format!(".{outer}"));
    (within(&read, &named) || within(&named, &read)).then_some(canonical)
}

/// Collects the names of authors typed as organisations, from a block of
/// structured data, a list of them, or a graph of several.
fn organisations_in(value: &kobo_json::Value, names: &mut Vec<String>, depth: u8) {
    if depth > 4 || names.len() > 16 {
        return;
    }
    if let Some(items) = value.as_array() {
        for item in items.iter().take(32) {
            organisations_in(item, names, depth + 1);
        }
        return;
    }
    if let Some(graph) = value.get("@graph") {
        organisations_in(graph, names, depth + 1);
    }
    let Some(author) = value.get("author") else {
        return;
    };
    let authors = author
        .as_array()
        .map_or_else(|| vec![author], |all| all.iter().collect());
    for author in authors.into_iter().take(16) {
        let organisation =
            author.get("@type").and_then(kobo_json::Value::as_str) == Some("Organization");
        if let Some(name) = author.get("name").and_then(kobo_json::Value::as_str) {
            if organisation {
                names.push(name.trim().to_owned());
            }
        }
    }
}

/// The name to show for the site.
///
/// Structured data names the company that publishes a page, which is not
/// always what its readers call it: a wiki's page said "Wikimedia
/// Foundation, Inc." where a reader looks for "Wikipedia". The name a page
/// gives link previews comes first. Then the name its `<title>` ends with,
/// but only when the page's own address carries that name, so that a
/// headline with a dash in it is not taken for a site. Then whatever the
/// extractor found.
fn site_of(labels: &Labels, page: &str, found: Option<String>) -> Option<String> {
    if let Some(site) = &labels.site {
        return Some(site.clone());
    }
    let host: String = address::host_of(page)
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let titled = labels.title.as_deref().and_then(|title| {
        SEPARATORS
            .iter()
            .filter_map(|separator| title.rsplit_once(separator))
            .map(|(_, named)| named.trim())
            .find(|named| {
                let letters: String = named
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect();
                letters.len() >= 3 && host.contains(&letters)
            })
    });
    titled.map(str::to_owned).or_else(|| cleaned(found))
}

/// The date to show: when the page was published, unless it has been
/// rewritten since.
///
/// A wiki page gives the day it was first written as its publication date,
/// and a page started in 2001 and edited last week is not a 2001 page. News
/// is corrected within days, so an update more than a year after publication
/// marks a page that is kept up rather than one that was published once.
fn date_shown(published: Option<&str>, modified: Option<&str>) -> Option<String> {
    let published = published.and_then(date_of);
    let modified = modified.and_then(date_of);
    let months = |date: &str| -> Option<u32> {
        Some(date[..4].parse::<u32>().ok()? * 12 + date[5..7].parse::<u32>().ok()?)
    };
    match (published, modified) {
        (Some(published), Some(modified))
            if months(&modified)
                .zip(months(&published))
                .is_some_and(|(later, first)| later > first + 12) =>
        {
            Some(modified)
        }
        (Some(published), _) => Some(published),
        (None, modified) => modified,
    }
}

/// The title without the site's name tacked onto either end of it, as a
/// page's `<title>` usually has it. The line above the headline names the site already.
#[must_use]
pub fn without_site(title: &str, site: Option<&str>) -> String {
    let Some(site) = site.map(str::trim).filter(|site| !site.is_empty()) else {
        return title.to_owned();
    };
    // Compared lowercased, but cut where the separator sits in the title as
    // written: lowercasing can change how many bytes a letter takes, so an
    // offset found in the lowercased title would cut this one mid-letter.
    let same = |part: &str| part.trim().to_lowercase() == site.to_lowercase();
    for separator in SEPARATORS {
        if let Some((headline, named)) = title.rsplit_once(separator) {
            if same(named) && !headline.trim().is_empty() {
                return headline.trim().to_owned();
            }
        }
        if let Some((named, headline)) = title.split_once(separator) {
            if same(named) && !headline.trim().is_empty() {
                return headline.trim().to_owned();
            }
        }
    }
    title.to_owned()
}

/// A language tag, if the page's looks like one.
fn language_of(value: Option<String>) -> Option<String> {
    let value = value?;
    let value = value.trim().replace('_', "-");
    let valid = !value.is_empty()
        && value.len() <= 35
        && value.split('-').all(|part| {
            !part.is_empty() && part.len() <= 8 && part.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    valid.then_some(value)
}

/// Words a page sets before the writer's name or the date, which are all
/// that is left of a credit when the name was in an element of its own.
const CREDIT_LABELS: [&str; 8] = [
    "by",
    "posted",
    "on",
    "written",
    "published",
    "author",
    "words",
    "from",
];

/// Bylines taken from metadata are sometimes a profile address, and one
/// read off the page is sometimes only the label that stood before the
/// name, or a line of contact details: none of them is who wrote it.
/// The writer's name as it is printed under the headline: a line of its own
/// that says "by" and a name.
///
/// The extractor goes by what a page calls the line, and one that calls it
/// nothing lost its writer. A poem came out with no poet.
fn printed_byline(document: &Document) -> Option<String> {
    let heading = document.select("h1").nodes().first().copied()?;
    let body = document.select("body").nodes().first().copied()?;
    let mut after = 0;
    for node in body
        .descendants_it()
        .skip_while(|node| node.id != heading.id)
        .skip(1)
        .filter(|node| !node.ancestors_it(None).any(|outer| outer.id == heading.id))
    {
        if node.is_text() {
            after += letters(&node);
            if after > 200 {
                return None;
            }
        } else if node.is_any_of("p, div, span, address, h2, h3, h4") {
            let text = node.text();
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some(name) = line.get(..3).filter(|by| by.eq_ignore_ascii_case("by ")) {
                return a_name(&line[name.len()..]);
            }
        }
    }
    None
}

/// A line that is a person's name and nothing else, in the letters a name is
/// written in: a page often prints one all in capitals.
fn a_name(line: &str) -> Option<String> {
    let words: Vec<&str> = line.split(' ').collect();
    let small = [
        "de", "la", "van", "von", "der", "den", "and", "da", "di", "al", "bin", "of",
    ];
    let is_name = (2..=6).contains(&words.len())
        && words.iter().all(|word| {
            small.contains(word)
                || (word.starts_with(char::is_uppercase)
                    && word
                        .chars()
                        .all(|c| c.is_alphabetic() || ".'’-,".contains(c)))
        });
    if !is_name {
        return None;
    }
    if line.chars().any(char::is_lowercase) {
        return Some(line.to_owned());
    }
    let mut starts = true;
    Some(
        line.chars()
            .flat_map(|c| {
                let written = if starts {
                    c.to_string()
                } else {
                    c.to_lowercase().to_string()
                };
                starts = !c.is_alphabetic();
                written.chars().collect::<Vec<_>>()
            })
            .collect(),
    )
}

fn byline_of(value: Option<String>) -> Option<String> {
    let value = cleaned(value)?;
    if address::is_web_address(&value) || value.len() > 200 || value.contains('@') {
        return None;
    }
    let only_labels = value.split_whitespace().all(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        word.is_empty()
            || CREDIT_LABELS
                .iter()
                .any(|label| word.eq_ignore_ascii_case(label))
    });
    (!only_labels).then_some(value)
}

fn letters(node: &NodeRef<'_>) -> usize {
    node.text().chars().filter(|c| !c.is_whitespace()).count()
}

/// Lifts headings out of the small wrappers pages put them in.
///
/// Wikis and documentation sites set each heading in a `div` beside an
/// "edit" or permalink link. To the extractor that wrapper is a short block
/// that is mostly link, which is what navigation looks like, so it removed
/// the wrapper and every section heading of the article went with it. With
/// the wrapper gone the heading is judged as a heading.
fn lift_headings(document: &Document) {
    for heading in document.select("h1, h2, h3, h4, h5, h6").nodes() {
        let Some(wrapper) = heading.parent() else {
            continue;
        };
        if !matches!(wrapper.node_name().as_deref(), Some("div" | "span")) {
            continue;
        }
        let blocks = wrapper
            .element_children()
            .iter()
            .filter(|child| {
                child.is_any_of(
                    "h1, h2, h3, h4, h5, h6, p, img, picture, figure, ul, ol, table, div",
                )
            })
            .count();
        // Only the heading itself, and at most a word or two beside it.
        if blocks != 1 || letters(&wrapper) > letters(heading) + 16 {
            continue;
        }
        wrapper.replace_with(heading);
    }
}

/// Takes the word "authority" out of the names a page gives its parts.
///
/// The extractor finds a byline by looking for a part named `author`. A wiki
/// closes every article with a box of catalogue numbers named
/// `authority-control`, and on a page with no metadata the box's title,
/// "Authority control databases", went under the headline as its writer.
fn tell_authorities_from_authors(document: &Document) {
    for name in ["class", "id", "rel"] {
        for node in document.select(&format!("[{name}*=\"uthority\"]")).nodes() {
            if let Some(value) = node.attr(name) {
                node.set_attr(name, &value.replace("uthority", ""));
            }
        }
    }
}

/// Takes the word "header" out of the names a page gives its headings.
///
/// The extractor leaves out what a page names a header, which is where the
/// site's name and its menus are. A host of newsletters calls every heading
/// `header-anchor-post`, and a long essay lost the name of each of its
/// parts. An element that is a heading already is one, whatever it is
/// called. A link to one follows it to its new name.
fn tell_headings_from_headers(document: &Document) {
    let without = |value: &str| {
        let value = value.replace("header", "heading");
        value
            .replace("Header", "Heading")
            .replace("HEADER", "HEADING")
    };
    let mut moved: Vec<(String, String)> = Vec::new();
    for heading in document.select("h1, h2, h3, h4, h5, h6").nodes() {
        for name in ["class", "id"] {
            let Some(before) = heading.attr(name) else {
                continue;
            };
            let after = without(&before);
            if *before != *after {
                heading.set_attr(name, &after);
                if name == "id" {
                    moved.push((format!("#{before}"), format!("#{after}")));
                }
            }
        }
    }
    if moved.is_empty() {
        return;
    }
    for link in document.select("a[href*=\"#\"]").nodes() {
        let Some(href) = link.attr("href") else {
            continue;
        };
        let follows = moved
            .iter()
            .find_map(|(before, after)| Some((href.strip_suffix(before.as_str())?, after)));
        if let Some((page, after)) = follows {
            link.set_attr("href", &format!("{page}{after}"));
        }
    }
}

/// Finds the article in `html`, which came from `page`.
///
/// # Errors
///
/// [`Refusal::NotAnArticle`] when no block of readable text is found, and
/// [`Refusal::TooComplex`] for a page past [`MAX_ELEMENTS`].
pub fn extract(html: &str, page: &str) -> Result<Article, Refusal> {
    let config = Config {
        max_elements_to_parse: MAX_ELEMENTS,
        // Kept so that the furniture a page sets inside the story can still
        // be recognised by name afterwards; nothing of them is written out.
        keep_classes: true,
        ..Config::default()
    };
    let document = Document::from(html);
    // First, so that everything after it, the measure of the page included,
    // reads the page as a browser shows it.
    crate::streamed::assemble(&document);
    let labels = labels(&document);
    let page_text = page_text(&document);
    tell_authorities_from_authors(&document);
    tell_headings_from_headers(&document);
    lift_headings(&document);
    part_at_double_breaks(&document);
    adopt_picture_sources(&document);
    keep_video_stills(&document);
    raise_footnote_marks(&document);
    let deks = find_deks(&document);
    let headlines = find_headlines(&document);
    drop_named_notes(&document);
    drop_cookie_notices(&document);
    picture_backgrounds(&document);
    name_captions(&document);
    name_headings(&document);
    let story_parts = mark_story_parts(&document);
    let lead_figure = find_lead_figure(&document);
    let recipe = crate::recipe::find(&document);
    let printed_byline = printed_byline(&document);
    let mut readability = Readability::with_document(document, Some(page), Some(config))
        .map_err(|error| refusal(&error))?;
    let article = readability.parse().map_err(|error| refusal(&error))?;
    if article.text_content.trim().is_empty() {
        return Err(Refusal::NotAnArticle);
    }
    let content = join_story_parts(&article.content, &story_parts);
    let content = crate::recipe::put_back(&content, &recipe);
    let lead_image = article
        .image
        .as_deref()
        .and_then(|image| address::resolve(page, image));
    let site = site_of(&labels, page, article.site_name);
    // An organisation credited as the author is the publisher again, or a
    // wiki's "Contributors to" line: neither is a byline.
    let byline = with_names_apart(byline_of(article.byline), &labels.authors).filter(|byline| {
        !labels
            .organisations
            .iter()
            .any(|name| name.eq_ignore_ascii_case(byline))
    });
    let byline = byline.or(printed_byline);
    let title = without_marks(&cleaned(Some(article.title)).unwrap_or_default());
    let title = without_site(&title, site.as_deref());
    // A title that names its writer after the headline names them where
    // the byline does.
    let title = without_site(&title, byline.as_deref());
    let title = end_of_path(&headlines, labels.title.as_deref(), site.as_deref(), page)
        .or_else(|| headline_of(&headlines, &title))
        .unwrap_or(title);
    Ok(Article {
        dek: dek_for(&deks, &title),
        title,
        byline,
        site,
        published: date_shown(
            article.published_time.as_deref(),
            article.modified_time.as_deref(),
        ),
        language: language_of(article.lang),
        lead_image,
        lead_figure: lead_figure.filter(|figure| {
            !content.contains(LEAD_MARK) && !opens_with_picture_of(&content, figure)
        }),
        content,
        canonical: canonical_of(labels.canonical.as_deref(), page),
        page_text,
        paywalled: labels.paywalled,
    })
}

fn refusal(error: &ReadabilityError) -> Refusal {
    match error {
        ReadabilityError::TooManyElements(found, limit) => Refusal::TooComplex {
            elements: *found,
            limit: *limit,
        },
        ReadabilityError::BadDocumentURL => Refusal::BadAddress(String::new()),
        ReadabilityError::GrabFailed => Refusal::NotAnArticle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byline_that_runs_its_name_into_the_date_takes_the_name_from_metadata() {
        let authors = vec!["hiblick".to_owned()];
        assert_eq!(
            with_names_apart(Some("hiblick4th Dec 20265 min read9".to_owned()), &authors)
                .as_deref(),
            Some("hiblick")
        );
        assert_eq!(
            with_names_apart(Some("Mxhiblick".to_owned()), &authors).as_deref(),
            Some("hiblick")
        );
    }

    #[test]
    fn a_byline_whose_names_stand_apart_is_kept_as_the_page_wrote_it() {
        let authors = vec!["Jane Doe".to_owned()];
        for byline in [
            "Jane Doe, Science Correspondent",
            "By Jane Doe",
            "jane doe",
            "Someone Else",
        ] {
            assert_eq!(
                with_names_apart(Some(byline.to_owned()), &authors).as_deref(),
                Some(byline)
            );
        }
        assert_eq!(
            with_names_apart(Some("Jane Doe".to_owned()), &[]).as_deref(),
            Some("Jane Doe")
        );
        assert_eq!(with_names_apart(None, &authors), None);
    }

    #[test]
    fn authors_are_read_from_metadata_once_each_and_never_as_an_address() {
        let document = Document::from(
            r#"<html><head><meta name="author" content="Jane Doe">
            <meta name="citation_author" content="jane doe">
            <meta property="article:author" content="https://example.org/people/jane">
            <meta name="parsely-author" content="Ann Lee"></head><body></body></html>"#,
        );
        assert_eq!(authors_in(&document), vec!["Jane Doe", "Ann Lee"]);
    }

    #[test]
    fn a_date_is_read_from_the_start_of_a_timestamp() {
        assert_eq!(
            date_of("2026-11-05T12:56:21Z").as_deref(),
            Some("2026-11-05")
        );
        assert_eq!(
            date_of("2026-10-16T08:00-04:00").as_deref(),
            Some("2026-10-16")
        );
        assert_eq!(date_of(" 2024-02-29 ").as_deref(), Some("2024-02-29"));
    }

    #[test]
    fn a_date_that_is_not_one_is_left_out() {
        assert_eq!(date_of("Nov 5, 2026"), None);
        assert_eq!(date_of("2026-13-01"), None);
        assert_eq!(date_of("2026"), None);
        assert_eq!(date_of(""), None);
    }

    #[test]
    fn the_site_name_is_taken_off_either_end_of_the_title() {
        let site = Some("NASA");
        assert_eq!(
            without_site("NASA Awards Moon Base Projects - NASA", site),
            "NASA Awards Moon Base Projects"
        );
        assert_eq!(
            without_site("Gazette | Harbour wall", Some("Gazette")),
            "Harbour wall"
        );
        assert_eq!(without_site("NASA", site), "NASA");
        assert_eq!(without_site("Moon - Base", None), "Moon - Base");
        // Letters whose lowercase takes a different number of bytes.
        assert_eq!(without_site("\u{e9} - \u{130}", Some("\u{130}")), "\u{e9}");
        assert_eq!(without_site("\u{130} - \u{e9}", Some("\u{130}")), "\u{e9}");
        assert_eq!(
            without_site("\u{130}stanbul | NASA", Some("nasa")),
            "\u{130}stanbul"
        );
    }

    /// The head of a wiki page as it is served: no preview name, the
    /// publisher's company in the structured data, and the date the page was
    /// started.
    fn wiki_page() -> String {
        let paragraph = "<p>Electronic paper is a display that reflects light like paper \
                         rather than giving it out, and holds an image without power.</p>";
        format!(
            r#"<html><head><title>Electronic paper - Wikipedia</title>
            <script type="application/ld+json">{{"@context":"https:\/\/schema.org","@type":"Article",
            "author":{{"@type":"Organization","name":"Contributors to Wikimedia projects"}},
            "publisher":{{"@type":"Organization","name":"Wikimedia Foundation, Inc."}},
            "datePublished":"2001-02-25T10:02:09Z","dateModified":"2026-11-01T17:32:41Z"}}</script>
            </head><body><main><h1>Electronic paper</h1>{paragraph}{paragraph}{paragraph}{paragraph}</main></body></html>"#
        )
    }

    #[test]
    fn a_wiki_page_is_named_for_the_wiki_and_dated_by_its_last_edit() {
        let article = extract(
            &wiki_page(),
            "https://en.wikipedia.org/wiki/Electronic_paper",
        )
        .expect("an article");
        assert_eq!(article.site.as_deref(), Some("Wikipedia"));
        assert_eq!(article.title, "Electronic paper");
        assert_eq!(article.byline, None);
        assert_eq!(article.published.as_deref(), Some("2026-11-01"));
    }

    #[test]
    fn a_page_is_known_by_its_canonical_address_only_on_its_own_site() {
        let page = "https://en.wikipedia.org/wiki/Electrophoretic_display";
        assert_eq!(
            canonical_of(Some("https://en.wikipedia.org/wiki/Electronic_paper"), page).as_deref(),
            Some("https://en.wikipedia.org/wiki/Electronic_paper")
        );
        assert_eq!(
            canonical_of(Some("/wiki/Electronic_paper"), page).as_deref(),
            Some("https://en.wikipedia.org/wiki/Electronic_paper")
        );
        assert_eq!(
            canonical_of(Some("https://example.org/wiki/Electronic_paper"), page),
            None
        );
        assert_eq!(canonical_of(Some("javascript:void(0)"), page), None);
        assert_eq!(canonical_of(None, page), None);
    }

    #[test]
    fn a_title_ending_in_words_the_address_does_not_carry_is_not_a_site() {
        let labels = Labels {
            title: Some("Rain - and then sun".into()),
            ..Labels::default()
        };
        assert_eq!(
            site_of(
                &labels,
                "https://example.org/weather",
                Some("Example Press".into())
            )
            .as_deref(),
            Some("Example Press")
        );
        let labels = Labels {
            site: Some("The Gazette".into()),
            title: Some("Harbour wall | Gazette".into()),
            ..Labels::default()
        };
        assert_eq!(
            site_of(&labels, "https://gazette.example/a", None).as_deref(),
            Some("The Gazette")
        );
    }

    #[test]
    fn a_correction_days_later_keeps_the_publication_date() {
        assert_eq!(
            date_shown(
                Some("2026-10-16T08:00-04:00"),
                Some("2026-10-27T09:22-04:00")
            )
            .as_deref(),
            Some("2026-10-16")
        );
        assert_eq!(
            date_shown(Some("2025-01-10"), Some("2026-01-31")).as_deref(),
            Some("2025-01-10")
        );
        assert_eq!(
            date_shown(Some("2025-01-10"), Some("2026-02-01")).as_deref(),
            Some("2026-02-01")
        );
        assert_eq!(
            date_shown(None, Some("2026-02-01")).as_deref(),
            Some("2026-02-01")
        );
        assert_eq!(date_shown(None, None), None);
    }

    #[test]
    fn a_language_tag_is_kept_only_when_it_looks_like_one() {
        assert_eq!(language_of(Some("en_US".into())).as_deref(), Some("en-US"));
        assert_eq!(language_of(Some("<script>".into())), None);
        assert_eq!(language_of(Some(String::new())), None);
    }

    #[test]
    fn a_box_of_catalogue_numbers_is_not_the_writer() {
        let story =
            "The kingfisher sits by the water and waits for a fish to come near. ".repeat(6);
        let page = format!(
            r#"<html><head><title>Kingfisher</title></head><body><article><h1>Kingfisher</h1>
            <p>{story}</p><p>{story}</p><p>{story}</p>
            <div class="authority-control"><a id="Authority_control">Authority control databases</a>
            </div></article></body></html>"#
        );
        let article = extract(&page, "https://example.org/kingfisher").expect("an article");
        assert_eq!(article.byline, None);
    }

    #[test]
    fn a_byline_that_is_an_address_is_not_a_name() {
        assert_eq!(byline_of(Some("https://example.org/me".into())), None);
        assert_eq!(
            byline_of(Some("  Jane   Doe ".into())).as_deref(),
            Some("Jane Doe")
        );
    }

    #[test]
    fn a_heading_set_beside_an_edit_link_is_kept_as_a_heading() {
        let paragraph = "<p>The tide comes in twice a day, pulled by the moon and, to a lesser \
                         degree, by the sun, and the harbour fills and empties with it.</p>";
        let html = format!(
            "<html><body><article><h1>Tides</h1>{paragraph}{paragraph}\
             <div class=\"section-heading\"><h2>Spring tides</h2><span>[<a href=\"/edit\">edit</a>]</span></div>\
             {paragraph}{paragraph}{paragraph}</article></body></html>"
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert!(
            article.content.contains("Spring tides"),
            "{}",
            article.content
        );
    }

    #[test]
    fn a_pages_links_are_weighed_against_its_text_outside_its_menus_and_hidden_parts() {
        let document = Document::from(
            r#"<html><head><title>Not text</title><style>p { color: red }</style></head><body>
            <nav><a href="/">Home</a> <a href="/news">News</a></nav>
            <div class="menu"><a href="/a">abcd</a></div>
            <p>efgh <a href="/b"><strong>ij</strong></a> kl</p>
            <p hidden>mnop <a href="/c">qrst</a></p>
            <script>var uvwx = 1;</script>
            <footer><a href="/terms">Terms</a></footer>
            </body></html>"#,
        );
        assert_eq!(
            page_text(&document),
            PageText {
                letters: 12,
                linked: 6,
                // The hidden paragraph's own words, not its link.
                hidden: 4,
            }
        );
    }

    /// A long enough run of sentences that the extractor takes the page it
    /// is on for an article.
    const SENTENCES: &str = "The tide comes in twice a day, pulled by the moon and, to a lesser \
                             degree, by the sun, and the harbour fills and empties with it.";

    #[test]
    fn text_parted_by_pairs_of_line_breaks_becomes_paragraphs() {
        let html = format!(
            "<html><body><table><tr><td><font face=\"verdana\">First. {SENTENCES}<br><br>\
             Second. {SENTENCES}<br>\n<br>Third, with one<br>line break inside. {SENTENCES}<br><br>\
             [<a name=\"f1n\"><font color=\"#000000\">1</font></a>] A note. {SENTENCES}<br><br>\
             <b>Thanks</b> to the harbour master. {SENTENCES}</font></td></tr></table></body></html>"
        );
        let document = Document::from(html.as_str());
        part_at_double_breaks(&document);
        let paragraphs: Vec<String> = document
            .select("font > p")
            .nodes()
            .iter()
            .map(|paragraph| paragraph.text().to_string())
            .collect();
        let starts: Vec<&str> = paragraphs
            .iter()
            .map(|text| text.split('.').next().unwrap_or_default())
            .collect();
        assert_eq!(
            starts,
            [
                "First",
                "Second",
                "Third, with oneline break inside",
                "[1] A note",
                "Thanks to the harbour master"
            ]
        );
        assert_eq!(
            document.select("font > p br").length(),
            1,
            "a single break is a new line, and the pairs are gone"
        );
        assert_eq!(document.select("font > br").length(), 0);
    }

    #[test]
    fn line_breaks_in_code_and_single_breaks_are_left_alone() {
        let html =
            "<html><body><pre>one<br><br>two</pre><p>An address<br>on two lines</p></body></html>";
        let document = Document::from(html);
        part_at_double_breaks(&document);
        assert_eq!(document.select("pre br").length(), 2);
        assert_eq!(document.select("pre p").length(), 0);
        assert_eq!(document.select("p br").length(), 1);
        assert_eq!(document.select("p p").length(), 0);
    }

    #[test]
    fn a_block_between_two_runs_of_text_ends_one_paragraph_and_starts_the_next() {
        let html = "<html><body><div>Before the list.<br><br>Still before.<ul><li>An item</li></ul>After the list.</div></body></html>";
        let document = Document::from(html);
        part_at_double_breaks(&document);
        let paragraphs: Vec<String> = document
            .select("div > p")
            .nodes()
            .iter()
            .map(|paragraph| paragraph.text().to_string())
            .collect();
        assert_eq!(
            paragraphs,
            ["Before the list.", "Still before.", "After the list."]
        );
        assert_eq!(document.select("div > ul").length(), 1);
    }

    #[test]
    fn a_video_leaves_the_still_it_shows_before_it_plays() {
        let html = r#"<html><body><video poster="/a still.png?at=Dec 26" title="A harbour at dawn"><a href="/film.mp4">Film</a></video><video poster="/sea.jpg" autoplay muted loop></video><video src="/bare.mp4"></video></body></html>"#;
        let document = Document::from(html);
        keep_video_stills(&document);
        let images = document.select("figure > img");
        let images = images.nodes();
        assert_eq!(images.len(), 1);
        assert_eq!(
            images[0].attr("src").as_deref(),
            Some("/a%20still.png?at=Dec%2026")
        );
        assert_eq!(images[0].attr("alt").as_deref(), Some("A harbour at dawn"));
        assert_eq!(document.select("video").length(), 2);
    }

    #[test]
    fn a_footnote_mark_is_raised_and_the_number_at_its_note_is_not() {
        let html = r##"<html><body><p id="a">Carbon<a class="footnote-anchor" href="#footnote-1">1</a>. It <a id="fnref2" href="#fn2">[2]</a> and <sup><a class="footnote" href="#n3">3</a></sup> in <a href="#1984">19</a>.</p><div><a class="footnote-number" href="#footnote-anchor-1">1</a><p>A note.</p></div></body></html>"##;
        let document = Document::from(html);
        raise_footnote_marks(&document);
        let raised: Vec<String> = document
            .select("sup")
            .nodes()
            .iter()
            .map(|mark| mark.text().to_string())
            .collect();
        assert_eq!(raised, ["1", "[2]", "3"]);
        assert_eq!(
            document.select("#a").text().as_ref(),
            "Carbon1. It [2] and 3 in 19."
        );
    }

    #[test]
    fn a_bare_picture_is_given_the_sizes_its_sources_offer() {
        let html = r#"<html><body><picture><source srcset="/wide.webp 640w, /wider.webp 1400w" type="image/webp"><source srcset="/wide.jpg 640w"><img alt="A harbour" width="700" height="400"></picture><picture><source srcset="/other.jpg 640w"><img src="/own.jpg"></picture></body></html>"#;
        let document = Document::from(html);
        adopt_picture_sources(&document);
        let images = document.select("img");
        let images = images.nodes();
        assert_eq!(
            images[0].attr("srcset").as_deref(),
            Some("/wide.webp 640w, /wider.webp 1400w")
        );
        assert_eq!(images[1].attr("srcset"), None, "it names its own source");
    }

    #[test]
    fn a_standfirst_marked_under_the_headline_is_found() {
        let html = format!(
            r#"<html><head><title>Tides</title></head><body><header><h1>Tides</h1>
            <p class="article__standfirst">What the moon does to a harbour twice a day.</p>
            <div class="byline">By Jane Doe</div></header>
            <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article>
            <aside><p class="card-description">A line under some other story, far from the headline.</p></aside></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert_eq!(
            article.dek.as_deref(),
            Some("What the moon does to a harbour twice a day.")
        );
    }

    #[test]
    fn a_description_that_is_not_under_the_headline_is_not_a_standfirst() {
        let html = format!(
            r#"<html><head><title>Tides</title><meta name="description" content="Tide tables, harbour news and more from the coast."></head><body><h1>Tides</h1>
            <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article>
            <footer><p class="site-description">Tide tables, harbour news and more from the coast.</p></footer></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert_eq!(article.dek, None);
    }

    #[test]
    fn a_cookie_notice_under_a_heading_of_its_own_is_not_a_standfirst() {
        let html = format!(
            r#"<html><head><title>Tides</title></head><body><h1>Tides</h1>
            <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article>
            <div class="popup"><h1>Letters from the harbour</h1></div>
            <div id="consent-cookiebanner-container"><div class="consent-description" id="desc-functional">
            The storage of or access to data is strictly needed to give the service the reader asked for.</div></div></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert_eq!(article.dek, None);
    }

    #[test]
    fn a_consent_box_left_open_over_the_story_is_taken_out_before_extraction() {
        let html = format!(
            r#"<html><head><title>Tides</title></head><body><h1>Tides</h1>
            <article><p>{SENTENCES}</p><p>{SENTENCES}</p></article>
            <div class="modal-overlay"><div id="site-consent-content"><div role="heading">Manage privacy preferences</div>
            <p class="modal-description">We and our vendors use cookies and similar methods to store and access information on a device and process personal data for advertising, measurement, audience research and services development.</p></div></div></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert!(!article.content.contains("vendors"), "{}", article.content);
        assert!(!article.content.contains("privacy preferences"));
    }

    #[test]
    fn a_standfirst_with_a_link_or_a_label_for_a_standfirst_is_passed_over() {
        let html = format!(
            r#"<html><head><title>Tides</title></head><body><h1>Tides</h1>
            <p class="summary">Updated</p>
            <p class="summary">Read <a href="/more">more about the harbour</a> in our guide to the coast.</p>
            <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert_eq!(article.dek, None);
    }

    #[test]
    fn a_small_box_named_as_furniture_is_taken_out_before_its_name_is_lost() {
        let html = format!(
            r#"<html><head><title>Tides</title></head><body><h1>Tides</h1>
            <div id="tagline" class="noprint">From the harbour almanac, the free tide table</div>
            <article><div role="note" class="hatnote">For the film, see <a href="/film">Tides (film)</a>.</div>
            <p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        let article = extract(&html, "https://example.org/tides").expect("an article");
        assert!(
            !article.content.contains("For the film"),
            "{}",
            article.content
        );
        assert!(!article.content.contains("almanac"), "{}", article.content);
    }

    #[test]
    fn a_named_box_with_paragraphs_in_it_is_left_for_the_rebuild_to_judge() {
        let html = format!(
            r#"<html><body><div class="sidebar"><p>{SENTENCES}</p></div><div class="share">Share this</div><div class="story">Kept.</div></body></html>"#
        );
        let document = Document::from(html.as_str());
        drop_named_notes(&document);
        assert_eq!(document.select("div.sidebar").length(), 1);
        assert_eq!(document.select("div.share").length(), 0);
        assert_eq!(document.select("div.story").length(), 1);
    }

    #[test]
    fn a_window_title_written_as_the_way_to_the_page_ends_in_the_pages_name() {
        let title = |title: &str, headline: &str| {
            let page = format!(
                "<html><head><title>{title}</title></head><body><h1>{headline}</h1>\
                 <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"
            );
            extract(&page, "https://harbour.example.org/spring-tides")
                .expect("an article")
                .title
        };
        assert_eq!(
            title(
                "Harbour Blog \u{bb} Archive \u{bb} Spring Tides",
                "Spring tides"
            ),
            "Spring tides"
        );
        assert_ne!(
            title("What the moon does to a harbour \u{bb} Harbour", "Harbour"),
            "Harbour",
            "the site's own name printed over the page is not the page's"
        );
    }

    #[test]
    fn a_heading_a_page_calls_a_header_stays_in_the_story() {
        let page = format!(
            "<html><head><title>What was mended</title></head><body><main>\
             <h1 class=\"gb-header\">What was mended</h1>\
             <p>See <a href=\"#header-2\">the south pier</a>. {SENTENCES}</p>\
             <h2 class=\"gb-header alignment\">North pier</h2><p>{SENTENCES}</p>\
             <h2 class=\"gb-Header\" id=\"header-2\">South pier</h2><p>{SENTENCES}</p></main></body></html>"
        );
        let content = extract(&page, "https://example.org/mended")
            .expect("an article")
            .content;
        assert!(content.contains("North pier"), "{content}");
        assert!(content.contains("South pier"), "{content}");
        assert!(content.contains("#heading-2\"") && content.contains("id=\"heading-2\""));
    }

    #[test]
    fn the_headline_a_page_prints_is_its_title_when_the_window_title_only_adds_to_it() {
        let page = |title: &str, headline: &str| {
            format!(
                "<html><head><title>{title}</title></head><body><h1>{headline}</h1>\
                 <article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"
            )
        };
        let title = |title: &str, headline: &str| {
            extract(&page(title, headline), "https://docs.example.org/tides")
                .expect("an article")
                .title
        };
        assert_eq!(
            title("What is a tide? - The Harbour Book", "What is a tide?"),
            "What is a tide?"
        );
        assert_eq!(
            title("Reading a tide table - Charts | HB", "Reading a tide table"),
            "Reading a tide table"
        );
        assert!(
            title("Tides - a field guide to the coast", "Tides").contains("field guide"),
            "a heading of a word or two may be the site's name"
        );
        // The work's name over every page, and the page's own under it.
        let manual = "<html><head><title>What is a tide? - The Harbour Book</title></head><body>\
                      <h1>The Harbour Book</h1><main><h2>What Is a Tide?</h2>"
            .to_owned()
            + &format!(
                "<p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></main></body></html>"
            );
        assert_eq!(
            extract(&manual, "https://docs.example.org/tides")
                .expect("an article")
                .title,
            "What Is a Tide?"
        );
    }

    #[test]
    fn a_byline_that_is_only_a_label_or_a_line_of_contact_details_is_not_a_name() {
        assert_eq!(byline_of(Some("by".into())), None);
        assert_eq!(byline_of(Some("Posted on".into())), None);
        assert_eq!(
            byline_of(Some(
                "Affiliation: The Harbour Email: jane@example.org".into()
            )),
            None
        );
        assert_eq!(
            byline_of(Some("By Jane Doe".into())).as_deref(),
            Some("By Jane Doe")
        );
    }

    #[test]
    fn a_page_with_nothing_to_read_is_refused() {
        let html =
            "<html><head><title>Login</title></head><body><form><input></form></body></html>";
        assert_eq!(
            extract(html, "https://example.org/login"),
            Err(Refusal::NotAnArticle)
        );
    }

    /// A political magazine's story as a browser renders it, trimmed: its
    /// first stretch in one column, a picture in a row of its own, and the
    /// rest in a second column of the same class, which scores higher.
    #[test]
    fn the_columns_a_story_is_split_into_around_a_picture_are_joined_in_order() {
        let column = |paragraphs: &str| {
            format!(r#"<div class="mx-auto w-full max-w-[630px] text-left">{paragraphs}</div>"#)
        };
        let first = format!(
            r#"<p class="is-first-paragraph">Opening paragraph. {SENTENCES}</p><p>Second paragraph. {SENTENCES}</p>"#
        );
        let rest = (1..=6).fold(String::new(), |mut rest, number| {
            rest.push_str(&format!(
                "<p>Later paragraph {number}. {SENTENCES} {SENTENCES}</p>"
            ));
            rest
        });
        let html = format!(
            r#"<html><head><title>The Endgame</title></head><body><main>
            <div class="grid"><div class="rail"><a href="/latest">Latest news</a></div>{}<div class="rail"><a href="/most-read">Most read</a></div></div>
            <div class="grid"><figure><img src="/photo.jpg" width="1200" height="800"><figcaption>A rally.</figcaption></figure></div>
            <div class="grid"><div class="rail"><a href="/latest">Latest news</a></div>{}<div class="rail"><a href="/most-read">Most read</a></div></div>
            <aside><div class="card">{}</div><div class="card">{}</div></aside>
            </main></body></html>"#,
            column(&first),
            column(&rest),
            format_args!("<p>Elsewhere one. {SENTENCES}</p>"),
            format_args!("<p>Elsewhere two. {SENTENCES}</p>"),
        );
        let content = extract(&html, "https://example.org/news/endgame")
            .expect("an article")
            .content;
        let opening = content
            .find("Opening paragraph.")
            .expect("the opening is kept");
        let second = content
            .find("Second paragraph.")
            .expect("the second paragraph is kept");
        let later = content
            .find("Later paragraph 1.")
            .expect("the later column is kept");
        assert!(opening < second && second < later, "{content}");
        assert_eq!(content.matches("Opening paragraph.").count(), 1);
        // Boxes of one class in a side note are never parts of the story.
        assert!(!content.contains("data-cobalt-part=\"1-"), "{content}");
        assert!(content.matches("Elsewhere one.").count() <= 1, "{content}");
    }

    /// The not-free flag is read from an article's structured data, set on
    /// the article or on the part of the page it names, and never from a
    /// flag that says the page is free.
    #[test]
    fn a_page_says_it_is_behind_a_paywall_in_its_structured_data() {
        let flagged = |data: &str| {
            let html = format!(
                r#"<html><head><title>Glitter</title><script type="application/ld+json">{data}</script></head>
                <body><article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
            );
            extract(&html, "https://example.org/glitter")
                .expect("an article")
                .paywalled
        };
        assert!(flagged(
            r#"{"@type":"NewsArticle","isAccessibleForFree":false}"#
        ));
        assert!(flagged(
            r#"{"@type":"NewsArticle","hasPart":{"@type":"WebPageElement","isAccessibleForFree":false,"cssSelector":".meteredContent"}}"#
        ));
        assert!(flagged(
            r#"{"@graph":[{"@type":"WebSite"},{"@type":"Article","isAccessibleForFree":"False"}]}"#
        ));
        assert!(!flagged(
            r#"{"@type":"NewsArticle","isAccessibleForFree":true}"#
        ));
        assert!(!flagged(r#"{"@type":"NewsArticle"}"#));
    }

    /// A caption box the extractor would rewrite as a plain paragraph, its
    /// class and all, comes through as a caption.
    #[test]
    fn a_box_named_as_a_caption_comes_through_extraction_as_a_caption() {
        let html = format!(
            r#"<html><head><title>The Egg</title></head><body><article>
            <p>{SENTENCES}</p><p>{SENTENCES}</p>
            <div class="captionWrapper"><div class="caption">The teen and her mother.</div><div class="credit">Photographer: Jane Doe</div></div>
            <p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        let content = extract(&html, "https://example.org/egg")
            .expect("an article")
            .content;
        assert!(
            content.contains("<figcaption class=\"caption\">The teen and her mother.</figcaption>"),
            "{content}"
        );
        assert!(
            content.contains(">Photographer: Jane Doe</figcaption>"),
            "{content}"
        );
    }

    /// A magazine boxed a map with a caption that only pointed at a related
    /// story, and the extractor cleared the box once the caption was named.
    #[test]
    fn a_picture_boxed_with_a_caption_linking_elsewhere_stays_in_the_story() {
        let html = format!(
            r#"<html><head><title>The Prison</title></head><body><article>
            <p>{SENTENCES}</p><p>{SENTENCES}</p>
            <div class="inline"><p><img src="https://example.org/map.png" alt="Facilities"></p><div class="caption"><a href="https://example.org/numbers"><strong>Related: The company, by the numbers</strong></a></div></div>
            <p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        let content = extract(&html, "https://example.org/prison")
            .expect("an article")
            .content;
        assert!(content.contains("map.png"), "{content}");
    }

    /// A magazine sets its main photograph in the header and again, served
    /// from another address, at the top of the story.
    #[test]
    fn the_lead_figure_is_not_put_back_over_a_story_that_opens_with_the_same_picture() {
        let html = format!(
            r#"<html><head><title>War on Science</title></head><body><article>
            <header><h1>War on Science</h1><figure><img alt="ffwaronscience2f" src="https://media.example.org/photos/593/3:2/w_2560/ff_waronscience2_f.jpg"><div class="caption">Andrew Zuckerman</div></figure></header>
            <div class="body"><figure><img alt="ffwaronscience2f" src="https://media.example.org/photos/5ae/master/w_1600/ff_waronscience2_f.jpg"><div class="caption">Andrew Zuckerman</div></figure>
            <p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></div></article></body></html>"#
        );
        let article = extract(&html, "https://example.org/war-on-science").expect("an article");
        assert!(
            article.content.contains("photos/5ae/"),
            "{}",
            article.content
        );
        assert_eq!(article.lead_figure, None);
        // A story that opens with a different picture still gets the lead.
        let other = html.replace("ffwaronscience2f\" src=\"https://media.example.org/photos/5ae/master/w_1600/ff_waronscience2_f.jpg", "a harbour\" src=\"https://media.example.org/photos/5ae/master/w_1600/harbour_view.jpg");
        assert!(extract(&other, "https://example.org/war-on-science")
            .expect("an article")
            .lead_figure
            .is_some());
    }

    #[test]
    fn a_standfirst_named_in_a_run_together_component_class_is_found() {
        let html = format!(
            r#"<html><head><title>Is Abortion Sacred?</title></head><body><header>
            <h1 class="BaseText-fEwdHD SplitScreenContentHeaderHed-fzFWyi">Is Abortion Sacred?</h1>
            <div class="BaseText-fEwdHD SplitScreenContentHeaderDek-juwmcJ">Abortion is often talked about as a grave act.</div>
            </header><article><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        assert_eq!(
            extract(&html, "https://example.org/sacred")
                .expect("an article")
                .dek
                .as_deref(),
            Some("Abortion is often talked about as a grave act.")
        );
        assert_eq!(
            humps("ContentHeaderDek").collect::<Vec<_>>(),
            ["ContentHeaderDek", "Content", "Header", "Dek"]
        );
        assert_eq!(humps("dek").collect::<Vec<_>>(), ["dek"]);
    }

    #[test]
    fn marks_before_the_title_and_the_writer_named_after_it_are_left_out() {
        let page = |title: &str, author: &str| {
            format!(
                r#"<html><head><title>{title}</title><meta name="author" content="{author}"></head><body>
                <article><p class="byline">By {author}</p><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
            )
        };
        let title = |title: &str, author: &str| {
            extract(&page(title, author), "https://example.org/features/story")
                .expect("an article")
                .title
        };
        assert_eq!(
            title(" &raquo; Sea of Crises", "Brian Phillips"),
            "Sea of Crises"
        );
        assert_eq!(
            title("In the Maze | Dayna Tortorici", "Dayna Tortorici"),
            "In the Maze"
        );
        assert_eq!(title("A | B", "Someone Else"), "A | B");
    }

    #[test]
    fn a_printed_headline_stands_for_the_title_whatever_its_punctuation() {
        let headlines = vec!["Nora Ephron: On Maintenance".to_owned()];
        assert_eq!(
            headline_of(
                &headlines,
                "Nora Ephron on Maintenance - Remembering Nora Ephron"
            )
            .as_deref(),
            Some("Nora Ephron: On Maintenance")
        );
        assert_eq!(
            headline_of(&headlines, "Nora Ephron on Maintenance Tips"),
            None,
            "the title has to go on after a separator"
        );
    }

    /// A long feature's chapter head, trimmed: the number and the name in
    /// two boxes its style sheet sets large, between paragraphs.
    #[test]
    fn a_short_box_named_as_a_heading_between_paragraphs_becomes_a_heading() {
        let html = format!(
            r#"<html><head><title>The Egg Trade</title></head><body><article>
            <p>{SENTENCES} {SENTENCES}</p><p>{SENTENCES} {SENTENCES}</p>
            <div class="chapterhead"><div class="subtitle">1. <br> Don't tell your mother</div> <div class="title">The Teen</div></div>
            <p>{SENTENCES} {SENTENCES}</p><p>{SENTENCES} {SENTENCES}</p>
            <div class="kicker">This line ends a sentence.</div>
            <div class="author-title">Jane Doe</div>
            <p>{SENTENCES} {SENTENCES}</p><p>{SENTENCES} {SENTENCES}</p></article></body></html>"#
        );
        let content = extract(&html, "https://example.org/egg-trade")
            .expect("an article")
            .content;
        assert!(
            content.contains("<h2 class=\"subtitle\">1. <br> Don't tell your mother</h2>"),
            "{content}"
        );
        assert!(
            content.contains("<h3 class=\"title\">The Teen</h3>"),
            "{content}"
        );
        assert!(
            !content.contains("chapterhead"),
            "the box around them is gone: {content}"
        );
        assert!(!content.contains("<h2 class=\"kicker\""), "{content}");
        assert!(!content.contains("<h2 class=\"author-title\""), "{content}");
    }

    #[test]
    fn a_box_showing_a_described_picture_as_its_background_becomes_a_figure() {
        let html = format!(
            r#"<html><head><title>The Egg Trade</title></head><body><article>
            <p>{SENTENCES}</p>
            <div class="backgroundFixedPic" style="background-image:url(https://example.org/photos/teen.jpg)" title="A seated young woman looks through a window."><div class="fullwidthBlurb">A teenage girl in Varanasi, India.</div></div>
            <div class="cir" style="background-image: url('img/eggs/egg1.png');"></div>
            <p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"#
        );
        let content = extract(&html, "https://example.org/egg-trade")
            .expect("an article")
            .content;
        assert!(
            content.contains(r#"<img src="https://example.org/photos/teen.jpg" alt="A seated young woman looks through a window.">"#),
            "{content}"
        );
        assert!(
            content.contains("<figure class=\"backgroundFixedPic\""),
            "{content}"
        );
        assert!(
            !content.contains("egg1.png\""),
            "an undescribed background is decoration: {content}"
        );
        assert_eq!(
            background_address("color: red; background-image: url(\"/a b.jpg\")"),
            Some("/a b.jpg")
        );
        assert_eq!(
            background_address("background-image:url(data:image/png;base64,AAAA)"),
            None
        );
    }

    // The extractor asks whether an embed is a video by looking at the bytes
    // just before a video site's name. With a letter of several bytes there,
    // that look landed inside the letter and stopped the whole application,
    // so a page with a caption like these could not be exported at all.
    #[test]
    fn a_video_site_named_just_after_a_non_latin_letter_does_not_stop_extraction() {
        for embed in [
            r#"<iframe src="https://example.com/x" title="Видео youtube.com"></iframe>"#,
            r#"<embed src="https://example.com/x" alt="日本語 archive.org">"#,
            r#"<object data="https://example.com/x"><p>ab本www.youtube.com</p></object>"#,
        ] {
            let html = format!(
                r"<html><head><title>Tides</title></head><body><h1>Tides</h1>
                <article><p>{SENTENCES}</p><div>{embed}<p>{SENTENCES}</p></div>
                <p>{SENTENCES}</p><p>{SENTENCES}</p></article></body></html>"
            );
            let article = extract(&html, "https://example.org/tides").expect("an article");
            assert!(article.content.contains("moon"), "{embed}");
        }
    }

    // An encyclopedia sets each part in a box and links many of its words. The
    // extractor took such a box for a menu when it had few commas, and none in
    // Arabic ever had one it counted.
    #[test]
    fn a_paragraph_full_of_links_is_still_part_of_the_story() {
        let link = |words: &str| format!("<a href=\"/wiki/x\">{words}</a>");
        let linked = format!(
            "The heron is a {} of the family {} found by {} and {} across most of {}. \
             It stands for an hour at a time at the edge of the water, waiting for something \
             to come within its reach.",
            link("long-legged bird"),
            link("Ardeidae"),
            link("rivers"),
            link("estuaries"),
            link("the northern hemisphere"),
        );
        let menu = format!(
            "<div id=\"m2\">{} {}</div>",
            link("Herons of the world"),
            link("Birds of the river")
        );
        let html = format!(
            "<html><head><title>Heron</title></head><body><main><h1>Heron</h1>\
             <div id=\"m1\"><p>{linked}</p></div><p>{SENTENCES}</p><p>{SENTENCES}</p>\
             <p>{SENTENCES}</p>{menu}</main></body></html>"
        );
        let article = extract(&html, "https://example.org/heron").expect("an article");
        assert!(article.content.contains("of the family"));
        assert!(!article.content.contains("Herons of the world"));
    }

    #[test]
    fn a_name_printed_under_the_headline_is_the_writers_whatever_the_page_calls_it() {
        let by = |line: &str| {
            let html = format!(
                "<html><head><title>The Tide</title></head><body><article><h1>The Tide</h1>\
                 <div>{line}</div><p>{SENTENCES}</p><p>{SENTENCES}</p><p>{SENTENCES}</p>\
                 </article></body></html>"
            );
            extract(&html, "https://example.org/tide")
                .expect("an article")
                .byline
        };
        assert_eq!(by("BY <a>ROSE O'NEIL</a>").as_deref(), Some("Rose O'Neil"));
        assert_eq!(by("By Ana de la Mar").as_deref(), Some("Ana de la Mar"));
        assert_eq!(by("By the time the tide turned, we had gone."), None);
        assert_eq!(by("By 1910 it was over"), None);
    }
}
