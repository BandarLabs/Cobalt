//! From the parsed tree to the document model.
//!
//! One pass over the tree in document order. Block elements end the paragraph
//! being gathered and start their own; inline elements nest inside it. What
//! the model has no word for is either dropped with its contents (scripts,
//! frames, plugins, anything hidden) or unwrapped so its text is kept.

use html5ever::{local_name, ns};

use crate::css::Styles;
use crate::dom::{Data, Handle, Node, DOCUMENT};
use crate::source_text::collapse_keep_edges;
use crate::{
    Block, Field, Form, ImageRef, Inline, Limits, Link, Method, OptionValue, Table, Url, UrlError,
    Warning,
};

/// Dropped with everything inside them.
const DROPPED: &[&str] = &[
    "script", "style", "template", "iframe", "frame", "frameset", "object", "embed", "applet",
    "canvas", "video", "audio", "source", "track", "svg", "math", "map", "select", "button",
    "textarea", "datalist", "noembed", "noframes", "dialog", "head", "link", "meta",
];

/// On a button or dialog of a page whose scripts run on the reader. Without
/// them a button outside a form does nothing, and is better left out.
pub const LIVE_ATTRIBUTE: &str = "data-kobo-live";

/// The name a page gave a control. A page whose scripts run has its controls
/// numbered in front of their names, as `kobo-17-email`.
fn own_name(name: &str) -> &str {
    let Some((number, own)) = name
        .strip_prefix("kobo-")
        .map(|rest| rest.split_once('-').unwrap_or((rest, "")))
    else {
        return name;
    };
    if number.parse::<u32>().is_ok() {
        own
    } else {
        name
    }
}

/// End the paragraph being gathered and hold their own content.
const CONTAINERS: &[&str] = &[
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "figure",
    "figcaption",
    "dl",
    "dt",
    "dd",
    "center",
    "address",
    "details",
    "summary",
    "fieldset",
    "legend",
    "hgroup",
    "body",
    "html",
    "li",
    "caption",
    "noscript",
    "search",
    "menu",
];

#[expect(clippy::type_complexity)]
struct Converter<'a> {
    nodes: &'a [Node],
    colours: Option<Vec<Option<([u8; 3], Option<[u8; 3]>)>>>,
    font_treatments: Option<Vec<Option<(bool, bool)>>>,
    styles: Styles,
    base: Url,
    limits: &'a Limits,
    links: Vec<Link>,
    blocks_made: usize,
    images: usize,
    local_bytes: usize,
    svg_styles: Option<String>,
    active_removed: usize,
    unsupported_links: usize,
    warnings: Vec<Warning>,
    pending_anchor: Option<String>,
    title: Option<String>,
    icon: Option<Url>,
    main: Main,
    /// Where the first "skip to content" link points, for a page without
    /// `<main>`.
    skip_target: Option<String>,
    /// Inside a form the model carries as a [`Form`]: its labels and buttons
    /// are part of that form, not prose to repeat beside it.
    in_form: bool,
    forms: usize,
    /// Inside the `<main>` element that `main` found.
    in_main: bool,
    /// How many site-furniture elements (navigation, sidebars, page
    /// header and footer) enclose the current node.
    chrome: usize,
    /// How many list items or quotes enclose the current node: blocks made
    /// inside one are not top-level.
    nested: usize,
    /// Where each top-level block came from, for the reader view.
    marks: Vec<Mark>,
}

/// Where one top-level block came from.
struct Mark {
    in_main: bool,
    chrome: bool,
}

/// Finding where the main content starts.
#[derive(PartialEq)]
enum Main {
    Looking,
    /// Inside `<main>`, waiting for its first heading or paragraph.
    Entered,
    Found(String),
}

/// Paragraph content being gathered at one block level.
#[derive(Default)]
struct Gather {
    inlines: Vec<Inline>,
    /// Images met inside the paragraph, placed after it.
    images: Vec<ImageRef>,
}

pub fn convert(
    nodes: &[Node],
    url: &Url,
    limits: &Limits,
    warnings: Vec<Warning>,
    styles: Styles,
) -> crate::Document {
    convert_with_colours(nodes, url, limits, warnings, styles, None, None)
}

pub(crate) fn convert_coloured(
    nodes: &[Node],
    url: &Url,
    limits: &Limits,
    warnings: Vec<Warning>,
    styles: Styles,
) -> crate::Document {
    let (tree, sources) = crate::style_tree::StyleTree::from_dom_with_sources(nodes, &[], None);
    let mut colours = vec![None; nodes.len()];
    let mut font_treatments = vec![None; nodes.len()];
    // Retain safely computed colour from the supported CSS subset even when
    // unrelated paint/layout properties are unsupported. A truncated walk has
    // no complete mapping and falls back to uncoloured semantic text.
    if !tree.truncated {
        let rgb = |n: u32| {
            let [_, r, g, b] = n.to_be_bytes();
            [r, g, b]
        };
        let mut backgrounds = Vec::with_capacity(tree.nodes.len());
        for (styled, source) in tree.nodes.iter().zip(sources) {
            let background = styled.style.background_color.map(rgb).or_else(|| {
                styled
                    .parent
                    .and_then(|p| backgrounds.get(p).copied().flatten())
            });
            backgrounds.push(background);
            if let Some(handle) = source {
                colours[handle] = Some((rgb(styled.style.color), background));
                font_treatments[handle] = Some((
                    styled.style.font_weight >= 600,
                    styled.style.font_style != crate::computed_style::FontStyle::Normal,
                ));
            }
        }
    }
    convert_with_colours(
        nodes,
        url,
        limits,
        warnings,
        styles,
        Some(colours),
        (!tree.truncated).then_some(font_treatments),
    )
}

#[expect(clippy::type_complexity)]
fn convert_with_colours(
    nodes: &[Node],
    url: &Url,
    limits: &Limits,
    warnings: Vec<Warning>,
    styles: Styles,
    colours: Option<Vec<Option<([u8; 3], Option<[u8; 3]>)>>>,
    font_treatments: Option<Vec<Option<(bool, bool)>>>,
) -> crate::Document {
    let mut converter = Converter {
        nodes,
        colours,
        font_treatments,
        styles,
        base: url.clone(),
        limits,
        links: Vec::new(),
        blocks_made: 0,
        images: 0,
        local_bytes: 0,
        svg_styles: None,
        active_removed: 0,
        unsupported_links: 0,
        warnings,
        pending_anchor: None,
        in_form: false,
        forms: 0,
        title: None,
        icon: None,
        main: Main::Looking,
        skip_target: None,
        in_main: false,
        chrome: 0,
        nested: 0,
        marks: Vec::new(),
    };
    converter.read_head(DOCUMENT, 0);
    converter.read_base();
    let mut blocks = Vec::new();
    let mut gather = Gather::default();
    converter.blocks_in(DOCUMENT, 0, &mut blocks, &mut gather);
    converter.flush(&mut blocks, &mut gather);
    if converter.active_removed > 0 {
        converter
            .warnings
            .push(Warning::ActiveContentRemoved(converter.active_removed));
    }
    if converter.unsupported_links > 0 {
        converter
            .warnings
            .push(Warning::UnsupportedLinks(converter.unsupported_links));
    }
    // Some blogs have neither <main> nor a skip link. Only skip a prefix
    // when the document title identifies a heading followed by real prose.
    let headline = article_start(&blocks, converter.title.as_deref());
    if converter.main == Main::Looking && converter.skip_target.is_none() {
        if let Some(start) = headline {
            if let Block::Heading { anchor, .. } = &mut blocks[start] {
                converter.main = Main::Found(
                    anchor
                        .get_or_insert_with(|| crate::MAIN_ANCHOR.to_owned())
                        .clone(),
                );
                // The matched headline may itself be nested in a header.
                converter.marks[start].chrome = false;
                for mark in converter.marks.iter_mut().skip(start) {
                    mark.in_main = true;
                }
            }
        }
    }
    let mut reader = reader_blocks(&converter.marks, &blocks, converter.skip_target.as_deref());
    // A news headline can be just outside <main> in a separate header.
    if let Some(before) = reader.first().and_then(|i| i.checked_sub(1)) {
        if matches!(&blocks[before], Block::Heading { level: 1, content, .. }
            if !content.iter().any(|part| matches!(part, Inline::Link { .. })))
            && before > 0
        {
            reader.insert(0, before);
        }
    }
    trim_reader_prefix(&blocks, &mut reader, headline);
    converter.warnings.sort();
    converter.warnings.dedup();
    crate::Document {
        icon: converter.icon,
        title: converter.title,
        base: Some(converter.base),
        blocks,
        links: converter.links,
        warnings: converter.warnings,
        parse_errors: 0,
        source_facts: None,
        main: match converter.main {
            Main::Found(anchor) => Some(anchor),
            _ => converter.skip_target,
        },
        reader,
    }
}

fn trim_reader_prefix(blocks: &[Block], reader: &mut Vec<usize>, headline: Option<usize>) {
    // <main> can begin with a second copy of the navigation, a list
    // of sponsors, or a repository file table. Within it, prefer a
    // title-matched story over that furniture. Leave any prose before
    // the heading in place, and keep all blocks in the full-page view.
    if let (Some(&first), Some(start)) = (reader.first(), headline) {
        if start > first && reader.contains(&start) {
            let prefix = &blocks[first..start];
            let mut text = String::new();
            if (prefix.len() >= 4
                || prefix
                    .iter()
                    .any(|b| matches!(b, Block::List { .. } | Block::Table(_))))
                && !prefix.iter().any(|b| {
                    let Block::Paragraph { content, .. } = b else {
                        return false;
                    };
                    text.clear();
                    flatten(content, &mut text);
                    !content.iter().any(|p| matches!(p, Inline::Link { .. }))
                        && text.chars().count() > 160
                })
            {
                reader.retain(|&index| index >= start);
            }
        }
    }
}

fn article_start(blocks: &[Block], title: Option<&str>) -> Option<usize> {
    let title = title?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let mut text = String::new();
    for (i, block) in blocks.iter().enumerate().take(320).skip(2) {
        let Block::Heading {
            level: 1 | 2,
            content,
            ..
        } = block
        else {
            continue;
        };
        text.clear();
        flatten(content, &mut text);
        let heading = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let heading = heading.to_lowercase();
        if heading.chars().count() < 8 {
            continue;
        }
        // A publisher may shorten an updated headline in the title tag.
        let exact = title.contains(&heading);
        let prefix = heading
            .split_once(':')
            .is_some_and(|(lead, _)| lead.chars().count() >= 14 && title.starts_with(lead));
        if !exact && !prefix {
            continue;
        }
        if exact
            && heading.chars().count() >= 30
            && blocks[..i]
                .iter()
                .rev()
                .take(4)
                .any(|b| matches!(b, Block::List { .. }))
        {
            return Some(i);
        }
        if blocks[i + 1..].iter().take(16).any(|block| {
            let Block::Paragraph { content, .. } = block else {
                return false;
            };
            text.clear();
            flatten(content, &mut text);
            text.chars().take(80).count() == 80
        }) {
            return Some(i);
        }
    }
    None
}

/// The top-level blocks that make up the page's own content: those in
/// `<main>` when it has one, else everything from the "skip to content"
/// target on. Site furniture is left out either way. Empty when the page
/// gives no sign of where its content is.
fn reader_blocks(marks: &[Mark], blocks: &[Block], skip_target: Option<&str>) -> Vec<usize> {
    let start = if marks.iter().any(|mark| mark.in_main) {
        None
    } else {
        let Some(target) = skip_target else {
            return Vec::new();
        };
        let found = blocks.iter().position(|block| {
            matches!(block,
                Block::Heading { anchor: Some(a), .. } | Block::Paragraph { anchor: Some(a), .. }
                    if a == target)
        });
        let Some(found) = found else {
            return Vec::new();
        };
        Some(found)
    };
    marks
        .iter()
        .enumerate()
        .filter(|(index, mark)| !mark.chrome && start.map_or(mark.in_main, |start| *index >= start))
        .map(|(index, _)| index)
        .collect()
}

impl Converter<'_> {
    fn push_source_text(&self, inlines: &mut Vec<Inline>, text: &str, handle: Handle) {
        let formatted = inline_tex(text);
        let text = formatted.as_deref().unwrap_or(text);
        let Some(Some((foreground, background))) = self
            .colours
            .as_ref()
            .and_then(|colours| colours.get(handle))
        else {
            push_text(inlines, text);
            return;
        };
        let mut text = collapse_keep_edges(text);
        if text.is_empty() {
            return;
        }
        let (strong, emphasis) = self
            .font_treatments
            .as_ref()
            .and_then(|items| items.get(handle))
            .copied()
            .flatten()
            .unwrap_or_default();
        if text.starts_with(' ') && inline_tail_space(inlines) {
            text.remove(0);
        }
        if !strong && !emphasis {
            if let Some(Inline::ColouredText {
                text: previous,
                foreground: fg,
                background: bg,
                code: false,
            }) = inlines.last_mut()
            {
                if fg == foreground && bg == background {
                    previous.push_str(&text);
                    return;
                }
            }
        }
        if text.is_empty() {
            return;
        }
        let mut run = Inline::ColouredText {
            text,
            foreground: *foreground,
            background: *background,
            code: false,
        };
        if emphasis {
            run = Inline::Emphasis(vec![run]);
        }
        if strong {
            run = Inline::Strong(vec![run]);
        }
        inlines.push(run);
    }

    fn tag(&self, handle: Handle) -> Option<&str> {
        match &self.nodes[handle].data {
            Data::Element { name, .. } if name.ns == ns!(html) => Some(&name.local),
            Data::Element { name, .. }
                if name.ns == ns!(svg) && name.local == local_name!("svg") =>
            {
                Some("svg")
            }
            Data::Element { name, .. }
                if name.ns == ns!(mathml) && name.local == local_name!("math") =>
            {
                Some("math")
            }
            _ => None,
        }
    }

    fn attr(&self, handle: Handle, wanted: &str) -> Option<&str> {
        match &self.nodes[handle].data {
            Data::Element { attrs, .. } => attrs
                .iter()
                .find(|(name, _)| &**name == wanted)
                .map(|(_, value)| value.as_str()),
            _ => None,
        }
    }

    /// Takes the page's base address from the first `<base>` with an `href`,
    /// wherever it is: in the head, or in the body where a careless page put
    /// it. A later one does not count, and if the first cannot be used the
    /// page's own address stays.
    fn read_base(&mut self) {
        let mut stack = vec![DOCUMENT];
        while let Some(handle) = stack.pop() {
            if self.tag(handle) == Some("base") {
                if let Some(href) = self.attr(handle, "href") {
                    if let Ok(base) = self.base.join(href) {
                        self.base = base;
                    }
                    return;
                }
            }
            stack.extend(self.nodes[handle].children.iter().rev());
        }
    }

    /// Reads `<title>` wherever the parser put it.
    fn read_head(&mut self, handle: Handle, depth: usize) {
        if depth > 8 {
            return;
        }
        for &child in &self.nodes[handle].children {
            match self.tag(child) {
                Some("title") if self.title.is_none() => {
                    let text = collapse(&self.text_of(child));
                    if !text.is_empty() {
                        self.title = Some(text);
                    }
                }
                Some("link")
                    if self.icon.is_none()
                        && self
                            .attr(child, "rel")
                            .is_some_and(|rel| rel.eq_ignore_ascii_case("image_src")) =>
                {
                    self.icon = self
                        .attr(child, "href")
                        .and_then(|s| self.base.join(s).ok());
                }
                Some("head" | "html") => self.read_head(child, depth + 1),
                _ => {}
            }
        }
    }

    /// Whether an `<a href>` is somewhere inside, a few levels down at most.
    fn has_link(&self, handle: Handle, depth: usize) -> bool {
        depth < 8
            && self.nodes[handle].children.iter().any(|&child| {
                (self.tag(child) == Some("a") && self.attr(child, "href").is_some())
                    || self.has_link(child, depth + 1)
            })
    }

    fn dropped(&self, handle: Handle, tag: &str) -> bool {
        DROPPED.contains(&tag)
            && !(matches!(tag, "button" | "dialog") && self.attr(handle, LIVE_ATTRIBUTE).is_some())
    }

    fn hidden(&self, handle: Handle) -> bool {
        if self.attr(handle, "hidden").is_some() || self.attr(handle, "aria-hidden") == Some("true")
        {
            return true;
        }
        // Bing hides the empty query's clear button and alternate sign-in
        // label in its external stylesheet, which Reader does not fetch.
        if self.base.host() == "www.bing.com"
            && self.base.path() == "/"
            && self.attr(handle, "class").is_some_and(|classes| {
                classes
                    .split_ascii_whitespace()
                    .any(|class| matches!(class, "hidden" | "b_hide"))
            })
        {
            return true;
        }
        self.styles.hidden(self.nodes, handle)
            || self.attr(handle, "style").is_some_and(|style| {
                let compact: String = style
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .to_ascii_lowercase();
                compact.contains("visibility:hidden")
            })
    }

    /// All text under a node, without structure. Iterative, so depth is free.
    fn text_of(&self, handle: Handle) -> String {
        let mut out = String::new();
        let mut stack = vec![handle];
        while let Some(node) = stack.pop() {
            match &self.nodes[node].data {
                Data::Text(text) => out.push_str(text),
                Data::Element { .. } => {
                    if self.tag(node).is_some_and(|tag| self.dropped(node, tag)) {
                        continue;
                    }
                    if self.tag(node) == Some("br") {
                        out.push('\n');
                    }
                    stack.extend(self.nodes[node].children.iter().rev());
                }
                _ => {}
            }
        }
        out
    }

    // A syntax highlighter can put its line numbers in a separate
    // table cell. Reflowing that gutter as code produces pages of digits.
    // Require consecutive numbers and the adjacent source block. A
    // numeric listing on its own is content.
    fn is_code_gutter(&self, handle: Handle, text: &str) -> bool {
        let Some(cell) = self.nodes[handle]
            .parent
            .filter(|&p| self.tag(p) == Some("td"))
        else {
            return false;
        };
        let Some(row) = self.nodes[cell].parent else {
            return false;
        };
        let mut cells = self.nodes[row]
            .children
            .iter()
            .copied()
            .filter(|&n| self.tag(n) == Some("td"));
        if cells.next() != Some(cell) {
            return false;
        }
        let Some(next) = cells.next() else {
            return false;
        };
        if cells.next().is_some()
            || !self.nodes[next]
                .children
                .iter()
                .any(|&c| self.tag(c) == Some("pre"))
        {
            return false;
        }
        let mut lines = text.lines().map(str::trim).filter(|s| !s.is_empty());
        let Some(first) = lines.next().and_then(|n| n.parse::<usize>().ok()) else {
            return false;
        };
        let mut count = 1;
        for line in lines {
            if first
                .checked_add(count)
                .is_none_or(|n| Some(n) != line.parse::<usize>().ok())
            {
                return false;
            }
            count += 1;
        }
        count >= 3
            && self.nodes[handle]
                .children
                .iter()
                .any(|&c| self.tag(c) == Some("code"))
    }

    fn preformatted_runs(&self, handle: Handle) -> Vec<Inline> {
        // Raw whitespace is source text, never passed through HTML collapse.
        // Keep treatment metadata beside each source slice until edge trimming
        // is complete, then wrap it in the semantic inline representation.
        let mut runs = Vec::new();
        let mut stack = vec![handle];
        while let Some(node) = stack.pop() {
            match &self.nodes[node].data {
                Data::Text(text) => {
                    let colour = self
                        .colours
                        .as_ref()
                        .and_then(|items| items.get(node))
                        .copied()
                        .flatten();
                    let treatment = self
                        .font_treatments
                        .as_ref()
                        .and_then(|items| items.get(node))
                        .copied()
                        .flatten()
                        .unwrap_or_default();
                    runs.push((text.clone(), colour, treatment));
                }
                Data::Element { .. } => {
                    if self.hidden(node)
                        || self.tag(node).is_some_and(|tag| self.dropped(node, tag))
                    {
                        continue;
                    }
                    if self.tag(node) == Some("br") {
                        runs.push(("\n".into(), None, (false, false)));
                    }
                    stack.extend(self.nodes[node].children.iter().rev());
                }
                _ => {}
            }
        }
        let raw: String = runs.iter().map(|(text, _, _)| text.as_str()).collect();
        let start = usize::from(raw.starts_with('\n'));
        let end = raw.trim_end().len().max(start);
        let mut offset = 0;
        runs.into_iter()
            .filter_map(|(text, colour, (strong, emphasis))| {
                let from = start.max(offset);
                let to = end.min(offset + text.len());
                let at = offset;
                offset += text.len();
                if from >= to {
                    return None;
                }
                let text = text[from - at..to - at].to_owned();
                let mut run = match colour {
                    Some((foreground, background)) => Inline::ColouredText {
                        text,
                        foreground,
                        background,
                        code: true,
                    },
                    None => Inline::Text(text),
                };
                if emphasis {
                    run = Inline::Emphasis(vec![run]);
                }
                if strong {
                    run = Inline::Strong(vec![run]);
                }
                Some(run)
            })
            .collect()
    }

    fn remember_anchor(&mut self, handle: Handle) {
        // Nested wrappers can each have an id. Keep the destination of a
        // skip link until there is visible content to attach it to.
        if self.pending_anchor.is_some() && self.pending_anchor == self.skip_target {
            return;
        }
        if let Some(anchor) = self.attr(handle, "id") {
            self.pending_anchor = Some(anchor.to_owned());
        }
    }

    fn take_anchor(&mut self, handle: Handle) -> Option<String> {
        self.attr(handle, "id")
            .or_else(|| self.attr(handle, "name"))
            .map(str::to_owned)
            .or_else(|| self.pending_anchor.take())
    }

    fn push_block(&mut self, blocks: &mut Vec<Block>, mut block: Block) {
        if self.blocks_made >= self.limits.max_blocks {
            self.warnings.push(Warning::TooManyBlocks);
            return;
        }
        if self.main == Main::Entered && self.in_main && self.chrome == 0 {
            if let Block::Heading { anchor, .. } | Block::Paragraph { anchor, .. } = &mut block {
                let name = anchor.get_or_insert_with(|| crate::MAIN_ANCHOR.to_owned());
                self.main = Main::Found(name.clone());
            }
        }
        if let Block::Paragraph {
            content,
            anchor: None,
        } = &block
        {
            if let [Inline::Text(text)] = content.as_slice() {
                if let Some(formula) = displayed(text) {
                    if let Some(image) = self.formula(formula, formula) {
                        block = Block::Image(image);
                    }
                }
            }
        }
        self.blocks_made += 1;
        if self.nested == 0 {
            self.marks.push(Mark {
                in_main: self.in_main,
                chrome: self.chrome > 0,
            });
        }
        blocks.push(block);
    }

    /// Ends the paragraph being gathered.
    fn flush(&mut self, blocks: &mut Vec<Block>, gather: &mut Gather) {
        let content = trim_inlines(std::mem::take(&mut gather.inlines));
        if !content.is_empty() {
            let anchor = self.pending_anchor.take();
            self.push_block(blocks, Block::Paragraph { content, anchor });
        }
        for image in std::mem::take(&mut gather.images) {
            self.push_block(blocks, Block::Image(image));
        }
    }

    /// Reads the children of a block-level node.
    fn blocks_in(
        &mut self,
        handle: Handle,
        depth: usize,
        blocks: &mut Vec<Block>,
        gather: &mut Gather,
    ) {
        for index in 0..self.nodes[handle].children.len() {
            let child = self.nodes[handle].children[index];
            self.block(child, depth + 1, blocks, gather);
        }
    }

    /// One match over every block element the model knows, kept whole so
    /// the mapping from tag to block reads in one place.
    fn block(
        &mut self,
        handle: Handle,
        depth: usize,
        blocks: &mut Vec<Block>,
        gather: &mut Gather,
    ) {
        let role = self.attr(handle, "role").unwrap_or("");
        let tag = self.tag(handle).unwrap_or("");
        let enters_main = self.main == Main::Looking && (tag == "main" || role == "main");
        // A header or footer inside the content is the article's own, often
        // holding its title; outside it, it is the site's.
        let chrome = matches!(tag, "nav" | "aside")
            || self.is_language_list(handle)
            || matches!(role, "navigation" | "complementary")
            || (!self.in_main
                && !enters_main
                && (matches!(tag, "header" | "footer")
                    || matches!(role, "banner" | "contentinfo")));
        if chrome {
            self.chrome += 1;
        }
        if enters_main {
            self.in_main = true;
        }
        self.block_content(handle, depth, blocks, gather);
        if enters_main {
            self.flush(blocks, gather);
            self.in_main = false;
        }
        if chrome {
            self.flush(blocks, gather);
            self.chrome -= 1;
        }
    }

    /// A list of the same page in other languages: every item a single
    /// link marked with the language it leads to.
    fn is_language_list(&self, handle: Handle) -> bool {
        if !matches!(self.tag(handle), Some("ul" | "ol")) {
            return false;
        }
        let mut items = 0;
        for &child in &self.nodes[handle].children {
            if matches!(self.nodes[child].data, Data::Text(_)) {
                continue;
            }
            let links = self.links_under(child);
            if self.tag(child) != Some("li")
                || links.len() != 1
                || self.attr(links[0], "lang").is_none()
            {
                return false;
            }
            items += 1;
        }
        items >= 3
    }

    /// Every link below a node, in document order. This looks at the page
    /// before `max_depth` has cut anything off, so it must not call itself.
    fn links_under(&self, handle: Handle) -> Vec<Handle> {
        let mut links = Vec::new();
        let mut stack: Vec<Handle> = self.nodes[handle].children.iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            if self.tag(node) == Some("a") {
                links.push(node);
            }
            stack.extend(self.nodes[node].children.iter().rev());
        }
        links
    }

    // Simple symbols use the text face. Keep structured expressions at the
    // original byte position, reserving separate blocks for display math.
    fn paragraph_text(
        &mut self,
        handle: Handle,
        text: &str,
        mut blocks: Option<&mut Vec<Block>>,
        gather: &mut Gather,
    ) {
        let mut rest = text;
        if text.len() <= 16384 {
            let mut scan = 0;
            while let Some(at) = rest[scan..].find(['$', '\\']) {
                let start = scan + at;
                let (open, close) = if rest[start..].starts_with(r"\[") {
                    (r"\[", r"\]")
                } else if rest[start..].starts_with("$$") && !rest[..start].ends_with('\\') {
                    ("$$", "$$")
                } else if rest[start..].starts_with(r"\(") {
                    (r"\(", r"\)")
                } else if rest[start..].starts_with('$') && !rest[..start].ends_with('\\') {
                    ("$", "$")
                } else {
                    scan = start + 1;
                    continue;
                };
                let after = &rest[start + open.len()..];
                let Some((inner, tail)) = after.split_once(close) else {
                    break;
                };
                scan = rest.len() - tail.len();
                let display = matches!(open, "$$" | r"\[");
                let inner = inner.trim();
                if inner.len() > 380
                    || inner.is_empty()
                    || inner.contains('$')
                    || !(display
                        || inner.contains(r"\frac{")
                        || inner.contains(r"\sqrt{")
                        || (inner.contains("^{") && inner.matches('^').count() > 1))
                {
                    continue;
                }
                if !display {
                    let Some(image) = self.formula(inner, inner) else {
                        break;
                    };
                    self.push_source_text(&mut gather.inlines, &rest[..start], handle);
                    if let Some(crate::LocalPicture::Formula(tex)) = image.local {
                        gather.inlines.push(Inline::Formula {
                            tex,
                            text: image.alt,
                        });
                    }
                    rest = tail;
                    scan = 0;
                    continue;
                }
                let punct = tail
                    .chars()
                    .next()
                    .filter(|c| matches!(c, '.' | ',' | ';' | ':'));
                let source = punct.map_or_else(|| inner.to_owned(), |c| format!("{inner}{c}"));
                let Some(image) = self.formula(&source, &source) else {
                    break;
                };
                self.push_source_text(&mut gather.inlines, &rest[..start], handle);
                if let Some(blocks) = blocks.as_deref_mut() {
                    self.flush(blocks, gather);
                    self.push_block(blocks, Block::Image(image));
                } else {
                    gather.images.push(image);
                }
                rest = &tail[usize::from(punct.is_some())..];
                scan = 0;
            }
        }
        self.push_source_text(&mut gather.inlines, rest, handle);
    }

    #[allow(clippy::too_many_lines)]
    fn block_content(
        &mut self,
        handle: Handle,
        depth: usize,
        blocks: &mut Vec<Block>,
        gather: &mut Gather,
    ) {
        if let Data::Text(text) = &self.nodes[handle].data {
            self.paragraph_text(handle, text, Some(blocks), gather);
            return;
        }
        let Some(tag) = self.tag(handle) else { return };
        let tag = tag.to_owned();
        if matches!(tag.as_str(), "svg" | "math") {
            if !self.hidden(handle) && self.attr(handle, "aria-hidden") != Some("true") {
                self.foreign_image(handle, &tag, gather, Some(blocks));
            }
            return;
        }
        if self.dropped(handle, &tag) {
            if matches!(
                tag.as_str(),
                "script" | "iframe" | "object" | "embed" | "applet" | "frame"
            ) {
                self.active_removed += 1;
            }
            return;
        }
        if self.hidden(handle) {
            return;
        }
        if depth > self.limits.max_depth {
            self.warnings.push(Warning::TooDeep);
            push_text(&mut gather.inlines, &self.text_of(handle));
            return;
        }
        if self.main == Main::Looking
            && (tag == "main" || self.attr(handle, "role") == Some("main"))
        {
            self.flush(blocks, gather);
            self.main = Main::Entered;
        }
        match tag.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(blocks, gather);
                let level = tag.as_bytes()[1] - b'0';
                let mut inner = Gather::default();
                self.inlines_in(handle, depth, &mut inner);
                let content = trim_inlines(inner.inlines);
                let anchor = self.take_anchor(handle);
                if !content.is_empty() {
                    self.push_block(
                        blocks,
                        Block::Heading {
                            level,
                            content,
                            anchor,
                        },
                    );
                }
                for image in inner.images {
                    self.push_block(blocks, Block::Image(image));
                }
            }
            "p" => {
                self.flush(blocks, gather);
                self.remember_anchor(handle);
                self.blocks_in(handle, depth, blocks, gather);
                self.flush(blocks, gather);
            }
            "ul" | "ol" => {
                self.flush(blocks, gather);
                let ordered = tag == "ol";
                let start = self
                    .attr(handle, "start")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(1);
                let mut items = Vec::new();
                self.nested += 1;
                for index in 0..self.nodes[handle].children.len() {
                    let child = self.nodes[handle].children[index];
                    if matches!(self.nodes[child].data, Data::Text(_)) || self.hidden(child) {
                        continue;
                    }
                    let mut item = Vec::new();
                    let mut inner = Gather::default();
                    if self.tag(child) == Some("li") {
                        self.blocks_in(child, depth + 1, &mut item, &mut inner);
                    } else {
                        self.block(child, depth + 1, &mut item, &mut inner);
                    }
                    self.flush(&mut item, &mut inner);
                    if !item.is_empty() {
                        items.push(item);
                    }
                }
                self.nested -= 1;
                if !items.is_empty() {
                    self.push_block(
                        blocks,
                        Block::List {
                            ordered,
                            start,
                            items,
                        },
                    );
                }
            }
            "blockquote" => {
                self.flush(blocks, gather);
                let mut inner = Vec::new();
                let mut inner_gather = Gather::default();
                self.nested += 1;
                self.blocks_in(handle, depth, &mut inner, &mut inner_gather);
                self.flush(&mut inner, &mut inner_gather);
                self.nested -= 1;
                if !inner.is_empty() {
                    self.push_block(blocks, Block::Quote(inner));
                }
            }
            "pre" | "listing" | "xmp" | "plaintext" => {
                self.flush(blocks, gather);
                let text = self.text_of(handle);
                let text = text
                    .strip_prefix('\n')
                    .unwrap_or(&text)
                    .trim_end()
                    .to_owned();
                if !text.is_empty() && !self.is_code_gutter(handle, &text) {
                    if self.colours.is_some() {
                        self.push_block(
                            blocks,
                            Block::ColouredPreformatted(self.preformatted_runs(handle)),
                        );
                    } else {
                        self.push_block(blocks, Block::Preformatted(text));
                    }
                }
            }
            "hr" => {
                self.flush(blocks, gather);
                self.push_block(blocks, Block::Rule);
            }
            "img" => {
                if let Some(image) = self.image(handle, None) {
                    self.gather_image(handle, image, gather, Some(blocks));
                } else if let Some(alt) = self.attr(handle, "alt") {
                    push_text(&mut gather.inlines, alt);
                }
            }
            "table" => {
                self.flush(blocks, gather);
                if self.is_data_table(handle) {
                    let table = self.table(handle, depth);
                    if !table.rows.is_empty() {
                        self.push_block(blocks, Block::Table(table));
                    }
                } else {
                    self.layout_table(handle, depth, blocks, gather);
                }
            }
            "form" => {
                self.flush(blocks, gather);
                let form = self.form(handle);
                let outer = self.in_form;
                self.in_form = outer || form.is_some();
                self.blocks_in(handle, depth, blocks, gather);
                self.in_form = outer;
                self.flush(blocks, gather);
                if let Some(form) = form {
                    if self.forms < self.limits.max_forms {
                        self.forms += 1;
                        self.push_block(blocks, Block::Form(form));
                    }
                }
            }
            "br" => gather.inlines.push(Inline::LineBreak),
            // Web components often wrap an entire article, table or form.
            // Walking them as inlines flattens all their descendants into one
            // paragraph. Transparent wrappers must still visit block children.
            tag if tag.contains('-') => self.blocks_in(handle, depth, blocks, gather),
            tag if CONTAINERS.contains(&tag) => {
                self.flush(blocks, gather);
                self.remember_anchor(handle);
                self.blocks_in(handle, depth, blocks, gather);
                self.flush(blocks, gather);
            }
            _ => self.inline(handle, depth, gather),
        }
    }

    fn inlines_in(&mut self, handle: Handle, depth: usize, gather: &mut Gather) {
        for index in 0..self.nodes[handle].children.len() {
            let child = self.nodes[handle].children[index];
            match &self.nodes[child].data {
                Data::Text(text) => self.paragraph_text(child, text, None, gather),
                Data::Element { .. } => self.inline(child, depth + 1, gather),
                _ => {}
            }
        }
    }

    /// One inline element. Block elements met here are unwrapped.
    fn inline(&mut self, handle: Handle, depth: usize, gather: &mut Gather) {
        let Some(tag) = self.tag(handle) else { return };
        let tag = tag.to_owned();
        if matches!(tag.as_str(), "svg" | "math") {
            if !self.hidden(handle) && self.attr(handle, "aria-hidden") != Some("true") {
                self.foreign_image(handle, &tag, gather, None);
            }
            return;
        }
        if self.dropped(handle, &tag) {
            if matches!(
                tag.as_str(),
                "script" | "iframe" | "object" | "embed" | "applet" | "frame"
            ) {
                self.active_removed += 1;
            }
            return;
        }
        if self.hidden(handle) {
            return;
        }
        if depth > self.limits.max_depth {
            self.warnings.push(Warning::TooDeep);
            push_text(&mut gather.inlines, &self.text_of(handle));
            return;
        }
        // Reader removes the line boxes separating metadata from its
        // value. Keep the boundary while preserving emphasis and links.
        let block_label = matches!(tag.as_str(), "small" | "strong" | "b" | "span" | "time")
            && self.styles.is_block(self.nodes, handle);
        if block_label && !gather.inlines.is_empty() && !inline_tail_space(&gather.inlines) {
            push_text(&mut gather.inlines, " ");
        }
        match tag.as_str() {
            "em" | "i" | "cite" | "dfn" | "var" | "strong" | "b"
                if self.font_treatments.is_some() =>
            {
                self.inlines_in(handle, depth, gather);
            }
            "em" | "i" | "cite" | "dfn" | "var" => {
                let inner = self.nested(handle, depth, gather);
                if !inner.is_empty() {
                    gather.inlines.push(Inline::Emphasis(inner));
                }
            }
            "strong" | "b" => {
                let inner = self.nested(handle, depth, gather);
                if !inner.is_empty() {
                    gather.inlines.push(Inline::Strong(inner));
                }
            }
            "code" | "kbd" | "samp" | "tt" if self.has_link(handle, 0) => {
                // Code with links in it, as API docs write `Option<Box<T>>`:
                // the links are kept and the words stay code.
                let inner = self.nested(handle, depth, gather);
                gather.inlines.extend(as_code(inner));
            }
            "code" | "kbd" | "samp" | "tt" if self.colours.is_some() => {
                let inner = self.nested(handle, depth, gather);
                gather.inlines.extend(as_code(trim_inlines(inner)));
            }
            "code" | "kbd" | "samp" | "tt" => {
                let text = collapse_keep_edges(&self.text_of(handle));
                if !text.trim().is_empty() {
                    gather.inlines.push(Inline::Code(text.trim().to_owned()));
                }
            }
            "br" => gather.inlines.push(Inline::LineBreak),
            "img" => {
                let link = None;
                if let Some(image) = self.image(handle, link) {
                    self.gather_image(handle, image, gather, None);
                } else if let Some(alt) = self.attr(handle, "alt") {
                    push_text(&mut gather.inlines, alt);
                }
            }
            "a" => self.link(handle, depth, gather),
            "label" | "input" if self.in_form => {}
            "input" => {
                if let Some(value) = self.attr(handle, "value") {
                    if matches!(self.attr(handle, "type"), Some("submit" | "button")) {
                        push_text(&mut gather.inlines, value);
                    }
                }
            }
            "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"
            | "section" => {
                push_text(&mut gather.inlines, " ");
                self.inlines_in(handle, depth, gather);
                push_text(&mut gather.inlines, " ");
            }
            "td" | "th" => {
                self.inlines_in(handle, depth, gather);
                push_text(&mut gather.inlines, " ");
            }
            "span" | "time" => self.inline_label(handle, depth, gather),
            _ => self.inlines_in(handle, depth, gather),
        }
        if block_label && !inline_tail_space(&gather.inlines) {
            push_text(&mut gather.inlines, " ");
        }
    }

    // When Reader flattens a short row of fields, keep the separation
    // between its date, label, description and value. Never walk an
    // unbounded sibling list or split ordinary inline word fragments.
    fn metadata_boundary(&self, handle: Handle) -> bool {
        let Some(parent) = self.nodes[handle].parent else {
            return false;
        };
        let fields = &self.nodes[parent].children;
        if !(2..=12).contains(&fields.len())
            || fields.first() == Some(&handle)
            || !matches!(self.tag(parent), Some("div" | "span"))
            || !fields.iter().all(|&field| self.tag(field).is_some())
        {
            return false;
        }
        if self.tag(parent) == Some("div")
            && fields.len() == 2
            && self.tag(fields[0]) == Some("strong")
        {
            return true;
        }
        fields.iter().any(|&field| {
            self.tag(field) == Some("time")
                || self.attr(field, "role") == Some("status")
                || self.attr(field, "class").is_some_and(|classes| {
                    classes.split_ascii_whitespace().any(|c| {
                        matches!(
                            c.rsplit(['-', '_']).next(),
                            Some("status" | "meta" | "metadata")
                        )
                    })
                })
        })
    }

    // Preserve metadata spacing when a page relies on utility classes.
    fn inline_label(&mut self, handle: Handle, depth: usize, gather: &mut Gather) {
        let classes = self.attr(handle, "class").unwrap_or("");
        let margin = classes
            .split_ascii_whitespace()
            .any(|c| c.starts_with("mr-") && c != "mr-0");
        let gap = self.nodes[handle]
            .parent
            .and_then(|p| self.attr(p, "class"))
            .is_some_and(|s| {
                s.split_ascii_whitespace()
                    .any(|c| c.starts_with("gap-") && !c.ends_with("-0"))
            });
        let chip = classes.split_ascii_whitespace().any(|c| {
            c == "chip" || c.ends_with("_chip") || c.ends_with("-chip") || c == "inline-flex"
        });
        // A standalone badge often relies on CSS padding to separate it
        // from a heading or a link. Reader removes that visual boundary.
        let badge = classes
            .split_ascii_whitespace()
            .any(|c| c == "badge" || c.ends_with("_badge") || c.ends_with("-badge"));
        let description = self.metadata_boundary(handle);
        if (gap || chip || badge || description)
            && !gather.inlines.is_empty()
            && !inline_tail_space(&gather.inlines)
        {
            push_text(&mut gather.inlines, " ");
        }
        self.inlines_in(handle, depth, gather);
        if margin || (badge && !inline_tail_space(&gather.inlines))
            || gather.inlines.last().is_some_and(|i| {
                matches!(i, Inline::Text(t) | Inline::ColouredText { text: t, .. } if t.ends_with(':'))
            })
        {
            push_text(&mut gather.inlines, " ");
        }
    }

    /// Children of an inline element, as their own list.
    fn nested(&mut self, handle: Handle, depth: usize, gather: &mut Gather) -> Vec<Inline> {
        let mut inner = Gather::default();
        self.inlines_in(handle, depth, &mut inner);
        gather.images.extend(inner.images);
        inner.inlines
    }

    fn link(&mut self, handle: Handle, depth: usize, gather: &mut Gather) {
        if let Some(anchor) = self
            .attr(handle, "id")
            .or_else(|| self.attr(handle, "name"))
        {
            if self.attr(handle, "href").is_none() && self.pending_anchor.is_none() {
                self.pending_anchor = Some(anchor.to_owned());
            }
        }
        let Some(href) = self.attr(handle, "href").map(str::to_owned) else {
            self.inlines_in(handle, depth, gather);
            return;
        };
        let target = self.base.join(&href);
        let mut inner = Gather::default();
        self.inlines_in(handle, depth, &mut inner);
        let label = trim_inlines(inner.inlines);
        match target {
            Ok(target) if self.links.len() < self.limits.max_links => {
                let index = self.links.len();
                let mut text = String::new();
                flatten(&label, &mut text);
                let mut text = collapse(&text);
                if text.is_empty() {
                    text = inner
                        .images
                        .first()
                        .map(|image| image.alt.clone())
                        .unwrap_or_default();
                }
                if self.skip_target.is_none() {
                    if let Some(fragment) = href.trim().strip_prefix('#') {
                        if is_skip_link(&text) && !fragment.is_empty() {
                            self.skip_target = Some(fragment.to_owned());
                        }
                    }
                }
                let button = self.nodes[handle].parent.is_some_and(|around| {
                    self.tag(around) == Some("button")
                        && self.attr(around, LIVE_ATTRIBUTE).is_some()
                });
                self.links.push(Link {
                    target,
                    text,
                    button,
                });
                for mut image in inner.images {
                    image.link = Some(index);
                    gather.images.push(image);
                }
                if !label.is_empty() {
                    gather.inlines.push(Inline::Link { index, label });
                }
            }
            Ok(_) => {
                self.warnings.push(Warning::TooManyLinks);
                gather.images.extend(inner.images);
                if !label.is_empty() {
                    gather.inlines.push(Inline::Inert(label));
                }
            }
            Err(error) => {
                if error == UrlError::UnsupportedScheme {
                    self.unsupported_links += 1;
                }
                gather.images.extend(inner.images);
                if !label.is_empty() {
                    gather.inlines.push(Inline::Inert(label));
                }
            }
        }
    }

    fn local_image(
        &mut self,
        local: crate::LocalPicture,
        alt: &str,
        size: (u32, u32),
        bytes: usize,
    ) -> Option<ImageRef> {
        if self.images >= self.limits.max_images
            || self.local_bytes.saturating_add(bytes) > 256 * 1024
        {
            return None;
        }
        self.local_bytes += bytes;
        self.images += 1;
        Some(ImageRef {
            src: self.base.clone(),
            local: Some(local),
            alt: alt.chars().take(512).collect(),
            width: Some(size.0),
            height: Some(size.1),
            link: None,
        })
    }

    fn formula(&mut self, tex: &str, alt: &str) -> Option<ImageRef> {
        let tex = tex.trim();
        if tex.is_empty() || tex.len() > 512 {
            return None;
        }
        let height = if tex.contains("frac") || tex.contains("sum") || tex.contains("int_") {
            148
        } else {
            78
        };
        self.local_image(
            crate::LocalPicture::Formula(tex.into()),
            alt,
            (880, height),
            tex.len(),
        )
    }

    fn gather_image(
        &mut self,
        handle: Handle,
        image: ImageRef,
        gather: &mut Gather,
        blocks: Option<&mut Vec<Block>>,
    ) {
        let Some(crate::LocalPicture::Formula(tex)) = &image.local else {
            gather.images.push(image);
            return;
        };
        let display = self.styles.is_block(self.nodes, handle)
            || self.attr(handle, "display") == Some("block")
            || self.attr(handle, "class").is_some_and(|classes| {
                classes
                    .split_ascii_whitespace()
                    .any(|c| c == "mwe-math-fallback-image-display")
            })
            || tex
                .trim_start_matches('{')
                .trim_start()
                .starts_with(r"\displaystyle");
        if display {
            if let Some(blocks) = blocks {
                self.flush(blocks, gather);
                self.push_block(blocks, Block::Image(image));
            } else {
                gather.images.push(image);
            }
        } else if let Some(simple) = simple_math(tex) {
            push_text(&mut gather.inlines, &simple);
        } else {
            let text = if image.alt.trim().is_empty() {
                tex.to_string()
            } else {
                image.alt
            };
            gather.inlines.push(Inline::Formula {
                tex: tex.clone(),
                text,
            });
        }
    }

    fn foreign_image(
        &mut self,
        handle: Handle,
        tag: &str,
        gather: &mut Gather,
        blocks: Option<&mut Vec<Block>>,
    ) {
        if tag != "math"
            && (self.images >= self.limits.max_images || self.local_bytes >= 256 * 1024)
        {
            return;
        }
        if tag == "svg" && (self.chrome > 0 || self.attr(handle, "role") == Some("presentation")) {
            return;
        }
        let mut xml = String::new();
        let mut left = 1024;
        if serialize(&mut xml, self.nodes, handle, 0, &mut left).is_none() {
            return;
        }
        if tag == "math" {
            let (text, tex) = kobo_html::math::with_presentation(&xml);
            if let Some(image) = tex.as_deref().and_then(|t| self.formula(t, &text)) {
                self.gather_image(handle, image, gather, blocks);
            } else {
                push_text(&mut gather.inlines, &text);
            }
            return;
        }
        let dimension = |s: &str| s.trim_end_matches("px").parse::<u32>().ok();
        let size = self
            .attr(handle, "width")
            .and_then(dimension)
            .zip(self.attr(handle, "height").and_then(dimension))
            .or_else(|| {
                let mut v = self
                    .attr(handle, "viewBox")
                    .or_else(|| self.attr(handle, "viewbox"))?
                    .split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|s| !s.is_empty())
                    .skip(2);
                Some((dimension(v.next()?)?, dimension(v.next()?)?))
            });
        let Some((w, h)) = size else { return };
        if w < 64 || h < 40 || w > 16384 || h > 16384 {
            return;
        }
        let alt = self.attr(handle, "aria-label").unwrap_or("").to_owned();
        // Inline SVG inherits selectors from styles in the containing page.
        // Collect a bounded rule prefix once, only on pages with diagrams.
        if self.svg_styles.is_none() {
            let mut css = String::new();
            for node in self.nodes {
                if let Data::Element { name, .. } = &node.data {
                    if name.local == local_name!("style") && name.ns == ns!(html) {
                        for &c in &node.children {
                            if let Data::Text(t) = &self.nodes[c].data {
                                if css.len() + t.len() <= 96 * 1024 {
                                    css.push_str(t);
                                }
                            }
                        }
                    }
                }
            }
            self.svg_styles = Some(css);
        }
        if let Some(css) = &self.svg_styles {
            include_rules(&mut xml, css);
        }
        let asset = svg_asset(&mut xml, &self.base);
        if let Some(parent) = self.nodes[handle].parent {
            if let Data::Element { attrs, .. } = &self.nodes[parent].data {
                // Keep the immediate HTML context for descendant selectors
                // such as [data-mode="dark"] .chart .label. The standalone
                // drawing otherwise loses the author's selected state.
                let mut scope = String::new();
                for (key, value) in attrs.iter().take(32) {
                    let key = &**key;
                    if (key == "class" || key.starts_with("data-"))
                        && key.len() <= 64
                        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        && value.len() <= 256
                        && !value.contains(['"', '<', '&'])
                    {
                        scope.push_str(&format!(r#" {key}="{value}""#));
                    }
                }
                if !scope.is_empty() && xml.contains("<style") {
                    xml = format!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><g{scope}>{xml}</g></svg>"#
                    );
                }
            }
        }
        let bytes = xml.len();
        if bytes > 65536 {
            return;
        }
        if let Some(image) = self.local_image(
            crate::LocalPicture::Svg(xml.into(), asset),
            &alt,
            (w, h.max(48)),
            bytes,
        ) {
            gather.images.push(image);
        }
    }

    fn image(&mut self, handle: Handle, link: Option<usize>) -> Option<ImageRef> {
        // Decorative CSS sprites (such as a whole strip of switch states)
        // have no standalone content in Reader. Preserve links and captions.
        if link.is_none()
            && self
                .attr(handle, "alt")
                .is_none_or(|alt| alt.trim().is_empty())
            && self.attr(handle, "role").is_some_and(|role| {
                role.eq_ignore_ascii_case("presentation") || role.eq_ignore_ascii_case("none")
            })
        {
            return None;
        }
        // A lazy-loading placeholder can precede the actual no-script image.
        if self.attr(handle, "class").is_some_and(|classes| {
            classes
                .split_ascii_whitespace()
                .any(|class| matches!(class, "hide-when-no-script" | "hide-no-js" | "requires-js"))
        }) {
            return None;
        }
        if self.attr(handle, "class").is_some_and(|s| {
            s.split_ascii_whitespace().any(|c| {
                matches!(
                    c,
                    "latex"
                        | "tex"
                        | "math"
                        | "mwe-math-fallback-image-inline"
                        | "mwe-math-fallback-image-display"
                )
            })
        }) {
            let alt = self.attr(handle, "alt").unwrap_or("").trim().to_owned();
            if let Some(mut formula) = self.formula(&alt, &alt) {
                formula.link = link;
                return Some(formula);
            }
        }
        let src = self
            .attr(handle, "src")
            .filter(|s| !s.trim().is_empty() && !s.trim_start().starts_with("data:"))
            .or_else(|| self.attr(handle, "data-src"))?;
        let src = self.base.join(src).ok()?;
        // Prefer a bounded, same-origin variant of responsive photographs.
        // Leave density lists and data URLs to the ordinary src fallback.
        let responsive = self
            .attr(handle, "srcset")
            .and_then(|list| self.base.responsive_image(&src, list, 1280));
        let dimension = |value: Option<&str>| {
            value.and_then(|v| v.trim().trim_end_matches("px").parse::<u32>().ok())
        };
        let width = dimension(self.attr(handle, "width"));
        let height = dimension(self.attr(handle, "height"));
        // Tracking pixels and spacers are not pictures.
        if width.is_some_and(|w| w <= 2) || height.is_some_and(|h| h <= 2) {
            return None;
        }
        if self.images >= self.limits.max_images {
            self.warnings.push(Warning::TooManyImages);
            return None;
        }
        // Reserve a landscape box for unsized responsive images. The
        // decoder fits the actual aspect ratio inside it without stretching.
        let (src, width, height) = match responsive {
            Some((w, url)) if width.is_none() && height.is_none() => {
                (url, Some(w), Some(w * 9 / 16))
            }
            Some((_, url)) => (url, width, height),
            None => (src, width, height),
        };
        self.images += 1;
        Some(ImageRef {
            local: None,
            src,
            alt: collapse(self.attr(handle, "alt").unwrap_or("")),
            width,
            height,
            link,
        })
    }

    fn rows(&self, handle: Handle, out: &mut Vec<Handle>, depth: usize) {
        if depth > 3 {
            return;
        }
        for &child in &self.nodes[handle].children {
            match self.tag(child) {
                Some("tr") if !self.hidden(child) => out.push(child),
                Some("thead" | "tbody" | "tfoot") if !self.hidden(child) => {
                    self.rows(child, out, depth + 1);
                }
                _ => {}
            }
        }
    }

    fn cells(&self, row: Handle) -> Vec<Handle> {
        self.nodes[row]
            .children
            .iter()
            .copied()
            .filter(|&c| matches!(self.tag(c), Some("td" | "th")) && !self.hidden(c))
            .collect()
    }

    /// A table holding data rather than page layout: it says so with header
    /// cells or a caption, and has no table inside it.
    fn is_data_table(&self, handle: Handle) -> bool {
        let mut stack = vec![handle];
        let mut header = false;
        let mut first = true;
        while let Some(node) = stack.pop() {
            match self.tag(node) {
                Some("table") if !first => return false,
                Some("th" | "caption" | "thead") => header = true,
                _ => {}
            }
            first = false;
            stack.extend(self.nodes[node].children.iter().copied());
        }
        header
    }

    fn table(&mut self, handle: Handle, depth: usize) -> Table {
        let mut row_handles = Vec::new();
        self.rows(handle, &mut row_handles, 0);
        let caption = self.nodes[handle]
            .children
            .iter()
            .find(|&&c| self.tag(c) == Some("caption"))
            .map(|&c| collapse(&self.text_of(c)))
            .filter(|c| !c.is_empty());
        let mut clipped = false;
        if row_handles.len() > self.limits.max_table_rows {
            row_handles.truncate(self.limits.max_table_rows);
            clipped = true;
        }
        let header = row_handles
            .first()
            .is_some_and(|&row| self.cells(row).iter().all(|&c| self.tag(c) == Some("th")));
        let mut rows = Vec::new();
        for row in row_handles {
            let mut cells = self.cells(row);
            if cells.len() > self.limits.max_table_columns {
                cells.truncate(self.limits.max_table_columns);
                clipped = true;
            }
            let mut out = Vec::new();
            let mut cells = cells.into_iter().peekable();
            while let Some(cell) = cells.next() {
                if out.len() == self.limits.max_table_columns {
                    clipped = true;
                    break;
                }
                let mut gather = Gather::default();
                self.inlines_in(cell, depth + 2, &mut gather);
                out.push(trim_inlines(gather.inlines));
                if cells.peek().is_none() {
                    break;
                }
                // Keep following columns aligned when a label spans cells.
                // Reserve the covered slots without duplicating text or links.
                let extra = self
                    .attr(cell, "colspan")
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .unwrap_or(1)
                    .saturating_sub(1);
                let room = self.limits.max_table_columns - out.len();
                clipped |= extra > room;
                out.resize_with(out.len() + extra.min(room), Vec::new);
            }
            if out.iter().any(|cell| !cell.is_empty()) {
                rows.push(out);
            }
        }
        if clipped {
            self.warnings.push(Warning::TableClipped);
        }
        Table {
            caption,
            rows,
            header,
            clipped,
        }
    }

    /// A table used to lay a page out: its cells are read in order as if
    /// they were sections.
    fn layout_table(
        &mut self,
        handle: Handle,
        depth: usize,
        blocks: &mut Vec<Block>,
        gather: &mut Gather,
    ) {
        let mut rows = Vec::new();
        self.rows(handle, &mut rows, 0);
        for row in rows {
            if self.hidden(row) {
                continue;
            }
            for cell in self.cells(row) {
                if self.hidden(cell) {
                    continue;
                }
                self.blocks_in(cell, depth + 2, blocks, gather);
                // Cells in one row read as one line, as they are seen.
                push_text(&mut gather.inlines, " ");
            }
            self.flush(blocks, gather);
        }
    }

    fn checkbox_image(&mut self, form: Handle, input: Handle) -> Option<ImageRef> {
        // The semantic pass skips label contents to avoid duplicating their text.
        // Associate a picture with its control before that pass, never with a
        // neighbouring field or with the page's ordinary image sequence.
        let id = self.attr(input, "id");
        let mut stack = vec![form];
        while let Some(node) = stack.pop() {
            if self.hidden(node) || self.tag(node).is_some_and(|tag| self.dropped(node, tag)) {
                continue;
            }
            if self.tag(node) == Some("label")
                && self.attr(node, "for").map_or_else(
                    || self.contains(node, input),
                    |target| !target.is_empty() && Some(target) == id,
                )
            {
                let mut children = vec![node];
                while let Some(child) = children.pop() {
                    if self.hidden(child)
                        || self.tag(child).is_some_and(|tag| self.dropped(child, tag))
                    {
                        continue;
                    }
                    if self.tag(child) == Some("img") {
                        return self.image(child, None);
                    }
                    children.extend(self.nodes[child].children.iter().rev().copied());
                }
            }
            stack.extend(self.nodes[node].children.iter().rev().copied());
        }
        None
    }

    /// The words of the `<label>` that names an input: one pointing at its
    /// `id` anywhere in the form, or one wrapped around it.
    fn label_for(&self, form: Handle, input: Handle) -> Option<String> {
        let id = self.attr(input, "id");
        let mut stack = vec![form];
        while let Some(node) = stack.pop() {
            if self.tag(node) == Some("label") {
                let names = id.is_some() && self.attr(node, "for") == id;
                let wraps = self.contains(node, input);
                if names || wraps {
                    let text = collapse_keep_edges(&self.text_of(node));
                    let text = text.trim();
                    if !text.is_empty() {
                        return Some(text.to_owned());
                    }
                }
            }
            stack.extend(self.nodes[node].children.iter().rev().copied());
        }
        None
    }

    fn contains(&self, ancestor: Handle, node: Handle) -> bool {
        let mut stack = vec![ancestor];
        while let Some(at) = stack.pop() {
            if at == node {
                return true;
            }
            stack.extend(self.nodes[at].children.iter().copied());
        }
        false
    }

    fn field_label_colour(
        &self,
        form: Handle,
        field: Handle,
    ) -> Option<([u8; 3], Option<[u8; 3]>)> {
        let source = if self.attr(field, "aria-label").is_some() {
            Some(field)
        } else {
            let id = self.attr(field, "id");
            let mut stack = vec![form];
            let mut found = None;
            while let Some(node) = stack.pop() {
                if self.tag(node) == Some("label")
                    && ((id.is_some() && self.attr(node, "for") == id)
                        || self.contains(node, field))
                    && !self.text_of(node).trim().is_empty()
                {
                    found = Some(node);
                    break;
                }
                stack.extend(self.nodes[node].children.iter().rev().copied());
            }
            found.or_else(|| {
                (self.attr(field, "placeholder").is_some() || self.attr(field, "title").is_some())
                    .then_some(field)
            })
        }?;
        self.colours.as_ref()?.get(source).copied().flatten()
    }

    fn field_label(&self, form: Handle, field: Handle, fallback: &str) -> String {
        let written = self.label_for(form, field);
        self.attr(field, "aria-label")
            .or(written.as_deref())
            .or_else(|| self.attr(field, "placeholder"))
            .or_else(|| self.attr(field, "title"))
            .unwrap_or_else(|| own_name(fallback))
            .to_owned()
    }

    fn option_text(&self, handle: Handle) -> String {
        let mut out = String::new();
        let mut stack = vec![handle];
        while let Some(node) = stack.pop() {
            match &self.nodes[node].data {
                Data::Text(text) => out.push_str(text),
                _ => stack.extend(self.nodes[node].children.iter().rev().copied()),
            }
        }
        out
    }

    fn select_field(&self, form: Handle, node: Handle) -> Option<Field> {
        if self.attr(node, "multiple").is_some() {
            return None;
        }
        let name = self.attr(node, "name")?.to_owned();
        if name.len() > 128 {
            return None;
        }
        let label = self.field_label(form, node, &name);
        let mut options = Vec::new();
        let mut chosen = None;
        let mut nodes = vec![node];
        while let Some(option) = nodes.pop() {
            if self.tag(option) == Some("optgroup") && self.attr(option, "disabled").is_some() {
                continue;
            }
            if self.tag(option) == Some("option") {
                if self.attr(option, "disabled").is_none() && options.len() < 32 {
                    let text = collapse_keep_edges(&self.option_text(option));
                    let label = text.trim().to_owned();
                    let value = self
                        .attr(option, "value")
                        .map_or_else(|| label.clone(), str::to_owned);
                    if label.len() > 512 || value.len() > 512 {
                        continue;
                    }
                    if self.attr(option, "selected").is_some() {
                        chosen = Some(options.len());
                    }
                    options.push(OptionValue { value, label });
                }
            } else {
                nodes.extend(self.nodes[option].children.iter().rev().copied());
            }
        }
        if options.is_empty() {
            return None;
        }
        Some(Field::Select {
            name,
            label,
            options,
            chosen: Some(chosen.unwrap_or(0)),
            radio: false,
        })
    }

    fn radio_field(
        &self,
        form: Handle,
        node: Handle,
        name: String,
        value: String,
        fields: &mut Vec<Field>,
    ) {
        let label = self.field_label(form, node, &name);
        let value = if value.is_empty() {
            "on".to_owned()
        } else {
            value
        };
        if let Some(Field::Select {
            options, chosen, ..
        }) = fields
            .iter_mut()
            .find(|f| matches!(f, Field::Select { name: n, radio: true, .. } if n == &name))
        {
            if options.len() < 32 {
                if self.attr(node, "checked").is_some() {
                    *chosen = Some(options.len());
                }
                options.push(OptionValue { value, label });
            }
        } else {
            let checked = self.attr(node, "checked").is_some();
            fields.push(Field::Select {
                label: name.clone(),
                name,
                options: vec![OptionValue { value, label }],
                chosen: checked.then_some(0),
                radio: true,
            });
        }
    }

    #[expect(clippy::too_many_lines)]
    fn form(&mut self, handle: Handle) -> Option<Form> {
        let action = self.attr(handle, "action").unwrap_or("");
        let action = if action.trim().is_empty() {
            self.base.without_fragment()
        } else {
            self.base.join(action).ok()?
        };
        let method = if self
            .attr(handle, "method")
            .is_some_and(|m| m.eq_ignore_ascii_case("post"))
        {
            Method::Post
        } else {
            Method::Get
        };
        let mut fields = Vec::new();
        let mut field_colours = Vec::new();
        let mut stack = vec![handle];
        while let Some(node) = stack.pop() {
            if fields.len() >= 64 {
                break;
            }
            // A disabled fieldset excludes its controls, except those in
            // its first direct legend child. Do not visit later legends or
            // nested fieldsets outside that exception.
            if self.tag(node) == Some("fieldset") && self.attr(node, "disabled").is_some() {
                if let Some(legend) = self.nodes[node]
                    .children
                    .iter()
                    .copied()
                    .find(|&child| self.tag(child) == Some("legend"))
                {
                    stack.push(legend);
                }
                continue;
            }
            if (matches!(
                self.tag(node),
                Some("input" | "select" | "button" | "textarea")
            ) && self.attr(node, "disabled").is_some())
                || (node != handle && self.tag(node) == Some("form"))
            {
                continue;
            }
            if self.tag(node) == Some("textarea") {
                if let Some(name) = self.attr(node, "name").filter(|name| name.len() <= 128) {
                    let value: String = self.nodes[node]
                        .children
                        .iter()
                        .map(|&child| self.text_of(child))
                        .collect();
                    if value.chars().count() <= 512 {
                        fields.push(Field::TextArea {
                            name: name.to_owned(),
                            value,
                            label: self.field_label(handle, node, name),
                            readonly: self.attr(node, "readonly").is_some(),
                            maxlength: self.attr(node, "maxlength").and_then(|s| {
                                let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
                                let s = s.strip_prefix('+').unwrap_or(s);
                                let digits = s
                                    .chars()
                                    .take_while(char::is_ascii_digit)
                                    .collect::<String>();
                                digits.parse::<usize>().ok()
                            }),
                        });
                        field_colours.push(self.field_label_colour(handle, node));
                    }
                }
                continue;
            }
            if self.tag(node) == Some("select") {
                if let Some(field) = self.select_field(handle, node) {
                    fields.push(field);
                    field_colours.push(self.field_label_colour(handle, node));
                }
                continue;
            }
            if matches!(self.tag(node), Some("input" | "button")) {
                let button = self.tag(node) == Some("button");
                let kind = self
                    .attr(node, "type")
                    .unwrap_or(if button { "submit" } else { "text" })
                    .to_ascii_lowercase();
                if button && kind != "submit" {
                    continue;
                }
                if kind == "submit"
                    && (["formaction", "formmethod", "formenctype"]
                        .iter()
                        .any(|k| self.attr(node, k).is_some())
                        || self
                            .attr(node, "form")
                            .is_some_and(|owner| self.attr(handle, "id") != Some(owner)))
                {
                    // Do not send a different request from the button's declared action.
                    return None;
                }
                let name = self.attr(node, "name").map(str::to_owned);
                let value = self.attr(node, "value").unwrap_or("").to_owned();
                // Opaque form tokens can be longer than editable text.
                let limit = if kind == "hidden" { 4096 } else { 512 };
                if name.as_ref().is_some_and(|n| n.len() > 128) || value.len() > limit {
                    if method == Method::Post {
                        return None;
                    }
                    continue;
                }
                let before = fields.len();
                match (kind.as_str(), name) {
                    ("text" | "search" | "email" | "url" | "tel" | "number", Some(name)) => {
                        let label = self.field_label(handle, node, &name);
                        fields.push(Field::Text {
                            name,
                            value,
                            label,
                            search: kind == "search",
                            readonly: self.attr(node, "readonly").is_some(),
                            maxlength: (kind != "number")
                                .then(|| {
                                    self.attr(node, "maxlength").and_then(|s| {
                                        let s =
                                            s.trim_start_matches(|c: char| c.is_ascii_whitespace());
                                        let s = s.strip_prefix('+').unwrap_or(s);
                                        let digits = s
                                            .chars()
                                            .take_while(char::is_ascii_digit)
                                            .collect::<String>();
                                        digits.parse::<usize>().ok()
                                    })
                                })
                                .flatten(),
                        });
                    }
                    ("hidden", Some(name)) => fields.push(Field::Hidden { name, value }),
                    ("checkbox", Some(name)) => {
                        let image = self.checkbox_image(handle, node).map(Box::new);
                        let fallback = image.as_ref().map_or_else(
                            || name.clone(),
                            |im| {
                                if im.alt.trim().is_empty() {
                                    let index = 1 + fields
                                        .iter()
                                        .filter(|f| matches!(f, Field::Checkbox { .. }))
                                        .count();
                                    format!("Image {index}")
                                } else {
                                    im.alt.clone()
                                }
                            },
                        );
                        fields.push(Field::Checkbox {
                            image,
                            label: self.field_label(handle, node, &fallback),
                            name,
                            value: if value.is_empty() {
                                "on".to_owned()
                            } else {
                                value
                            },
                            checked: self.attr(node, "checked").is_some(),
                        });
                    }
                    ("radio", Some(name)) => {
                        self.radio_field(handle, node, name, value, &mut fields);
                    }
                    ("submit", name) => fields.push(Field::Submit {
                        name,
                        // A fallback caption is presentation only. An empty
                        // named button must still serialize as name=.
                        value,
                    }),
                    _ => {}
                }
                if fields.len() > before {
                    let colour = if kind == "radio" || kind == "hidden" {
                        None
                    } else if kind == "submit" {
                        self.attr(node, "value")
                            .filter(|s| !s.is_empty())
                            .and_then(|_| self.colours.as_ref()?.get(node).copied().flatten())
                    } else {
                        self.field_label_colour(handle, node)
                    };
                    field_colours.push(colour);
                }
            }
            stack.extend(self.nodes[node].children.iter().rev().copied());
        }
        let has_control = fields.iter().any(|f| {
            matches!(
                f,
                Field::Text { .. }
                    | Field::TextArea { .. }
                    | Field::Select { .. }
                    | Field::Checkbox { .. }
            )
        });
        if self.colours.is_none() {
            field_colours.clear();
        }
        has_control.then_some(Form {
            action,
            method,
            fields,
            field_colours,
            urlencoded: self.attr(handle, "enctype").is_none_or(|type_| {
                type_.eq_ignore_ascii_case("application/x-www-form-urlencoded")
            }),
        })
    }
}

/// A collapsed space may belong to a styled or linked source leaf.
/// Look through semantic wrappers without changing their ranges or identity.
fn inline_tail_space(inlines: &[Inline]) -> bool {
    inlines.last().is_some_and(|inline| match inline {
        Inline::Formula { text, .. }
        | Inline::Text(text)
        | Inline::Code(text)
        | Inline::ColouredText { text, .. } => text.ends_with(' '),
        Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Inert(inner) => {
            inline_tail_space(inner)
        }
        Inline::Link { label, .. } => inline_tail_space(label),
        Inline::LineBreak => false,
    })
}

/// Appends text with HTML whitespace collapsed to single spaces.
// Resolve a single same-origin raster asset. Only permit local use of that
// image, never an expanding chain of group references.
fn svg_asset(xml: &mut String, base: &Url) -> Option<Url> {
    if !xml.contains("<image") && !xml.contains("<use") {
        return None;
    }
    let mut first = None;
    let mut id = None;
    let mut clean = String::new();
    let mut refs = 0;
    for (n, part) in xml.split('<').enumerate() {
        if n == 0 {
            continue;
        }
        let tag = part.split_once('>').map_or(part, |(t, _)| t);
        let attr = |key: &str| tag.split_once(key)?.1.split_once('"').map(|(v, _)| v);
        if tag.starts_with("image ") {
            if first.is_some() {
                continue;
            }
            let url = attr(" href=\"").and_then(|v| base.join(&v.replace("&amp;", "&")).ok());
            let Some(url) = url.filter(|url| {
                url.origin() == base.origin() && url.to_string().starts_with("https://")
            }) else {
                continue;
            };
            id = attr(" id=\"").map(str::to_owned);
            first = Some(url);
        } else if tag.starts_with("use ") {
            if refs >= 4
                || id.is_none()
                || attr(" href=\"").and_then(|s| s.strip_prefix('#')) != id.as_deref()
            {
                continue;
            }
            refs += 1;
        } else if matches!(tag, "/image" | "/use") {
            continue;
        }
        clean.push('<');
        if tag.starts_with("image ") || tag.starts_with("use ") {
            clean.push_str(tag);
            clean.push_str("/>");
        } else {
            clean.push_str(part);
        }
    }
    *xml = clean;
    first
}

fn include_rules(xml: &mut String, css: &str) {
    let Some((tag, _)) = xml.split_once('>') else {
        return;
    };
    let classes = tag
        .split_once(" class=\"")
        .and_then(|(_, s)| s.split_once('"'))
        .map_or("", |(s, _)| s);
    let mut rules = String::new();
    let mut tokens = classes
        .split_ascii_whitespace()
        .take(6)
        .map(|c| format!(".{c}"))
        .collect::<Vec<_>>();
    tokens.push("svg".to_owned());
    // Layout has already decided whether to include the root. Only
    // transfer painting rules for the contents into the standalone SVG.
    for part in xml.split(" class=\"").skip(1).take(128) {
        if let Some((names, _)) = part.split_once('"') {
            for name in names.split_ascii_whitespace().take(4) {
                if tokens.len() < 96 {
                    tokens.push(format!(".{name}"));
                }
            }
        }
    }
    for block in css.split('}').take(1600) {
        let Some((sel, body)) = block.rsplit_once('{') else {
            continue;
        };
        if !tokens.iter().any(|s| sel.contains(s))
            || sel.contains(['<', '>', '@'])
            || body.contains(['<', '>', '@'])
            || body.contains("url(")
        {
            continue;
        }
        if rules.len() + block.len() > 16 * 1024 {
            break;
        }
        if sel.split_ascii_whitespace().count() == 1
            && body.contains("display:none")
            && (sel.trim() == "svg"
                || classes
                    .split_ascii_whitespace()
                    .any(|c| sel.trim().strip_prefix('.') == Some(c)))
        {
            continue;
        }
        rules.push_str(sel);
        rules.push('{');
        for decl in body.split(';') {
            if let Some((key, v)) = decl.split_once(':') {
                if v.trim().starts_with("var(") {
                    // A missing theme colour must not obscure labels with
                    // an opaque black background on a monochrome panel.
                    let name = v
                        .trim()
                        .trim_start_matches("var(")
                        .trim_end_matches(')')
                        .trim();
                    let val = css
                        .split_once(&format!("{name}:"))
                        .and_then(|(_, v)| v.split([';', '}']).next())
                        .map(str::trim)
                        .filter(|s| {
                            s.starts_with('#')
                                && s.len() <= 9
                                && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
                        });
                    rules.push_str(key);
                    rules.push(':');
                    rules.push_str(val.unwrap_or(
                        if key.trim() == "fill"
                            && (name.contains("surface")
                                || name.contains("background")
                                || name == "--bg"
                                || name.ends_with("-bg"))
                        {
                            "white"
                        } else {
                            "#303030"
                        },
                    ));
                    rules.push(';');
                    continue;
                }
            }
            rules.push_str(decl);
            rules.push(';');
        }
        rules.push('}');
    }
    if !rules.is_empty() {
        xml.insert_str(
            tag.len() + 1,
            &format!("<style>{}</style>", rules.replace('&', "&amp;")),
        );
    }
}

fn math_symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "pi" => "π",
        "phi" => "φ",
        "varphi" => "ϕ",
        "theta" => "θ",
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "lambda" => "λ",
        "sigma" => "σ",
        "infty" => "∞",
        "cdot" => "·",
        "pm" => "±",
        "times" => "×",
        "dots" | "ldots" => "…",
        "approx" => "≈",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "equiv" => "≡",
        "ln" => "ln",
        "sin" => "sin",
        "cos" => "cos",
        "log" => "log",
        "exp" => "exp",
        "bmod" | "mod" => "mod",
        "to" => "→",
        _ => return None,
    })
}

// Keep short symbols in the sentence they belong to. A display equation
// takes the typesetting path instead, including fractions and limits.
fn simple_math(tex: &str) -> Option<String> {
    if tex.len() > 96 || tex.contains("displaystyle") {
        return None;
    }
    let mut output = String::new();
    let mut chars = tex.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut name = String::new();
                while chars.peek().is_some_and(char::is_ascii_alphabetic) {
                    name.push(chars.next()?);
                }
                output.push_str(math_symbol(&name)?);
            }
            '_' | '^' => {
                // A nested power cannot use flat Unicode superscripts
                // without changing the meaning. Keep its grouping visible.
                if c == '^' && chars.peek() == Some(&'{') {
                    let mut rest = chars.clone();
                    rest.next();
                    let mut level = 1;
                    let mut inner = String::new();
                    while level > 0 {
                        let next = rest.next()?;
                        match next {
                            '{' => level += 1,
                            '}' => level -= 1,
                            _ => {}
                        }
                        if level != 0 {
                            inner.push(next);
                        }
                    }
                    if inner.contains('^') {
                        output.push_str("^(");
                        output.push_str(&simple_math(&inner)?);
                        output.push(')');
                        chars = rest;
                        continue;
                    }
                }
                let grouped = chars.peek() == Some(&'{');
                if grouped {
                    chars.next();
                }
                loop {
                    let ch = chars.next()?;
                    if grouped && ch == '}' {
                        break;
                    }
                    let digits = if c == '_' {
                        "₀₁₂₃₄₅₆₇₈₉"
                    } else {
                        "⁰¹²³⁴⁵⁶⁷⁸⁹"
                    };
                    output.push(match (c, ch) {
                        ('_', 'i') => 'ᵢ',
                        ('_', 'n') => 'ₙ',
                        ('_', '+') => '₊',
                        ('_', '-') => '₋',
                        ('_', 'k') => 'ₖ',
                        ('^', 'k') => 'ᵏ',
                        ('^', '+') => '⁺',
                        ('^', '-') => '⁻',
                        ('^', 'x') => 'ˣ',
                        ('^', 'e') => 'ᵉ',
                        ('^', 'n') => 'ⁿ',
                        ('^', 'i') => 'ⁱ',
                        _ => digits
                            .chars()
                            .nth(usize::try_from(ch.to_digit(10)?).ok()?)?,
                    });
                    if !grouped {
                        break;
                    }
                }
            }
            '{' | '}' | '$' => return None,
            _ => output.push(c),
        }
    }
    Some(output)
}

fn inline_tex(input: &str) -> Option<String> {
    if input.contains("$$")
        || input.len() > 16384
        || !(input.contains('$') || input.contains(r"\("))
    {
        return None;
    }
    let mut rest = input;
    let mut out = String::new();
    while let Some(at) = rest.find(['$', '\\']) {
        let prefix = &rest[..at];
        let (start, end) = if rest[at..].starts_with(r"\(") {
            (r"\(", r"\)")
        } else if rest[at..].starts_with('$') && !prefix.ends_with('\\') {
            ("$", "$")
        } else {
            out.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
            continue;
        };
        out.push_str(prefix);
        let after = &rest[at + start.len()..];
        let Some((inner, tail)) = after.split_once(end) else {
            out.push_str(&rest[at..]);
            rest = "";
            break;
        };
        // Accept padded markup like $ \phi$ or $b = 0.18 $, but do not
        // consume the gap between two currency amounts.
        let term = inner.trim();
        if term.is_empty()
            || (term != inner && start == "$" && !term.contains(['\\', '=', '^', '_']))
            || (start == "$"
                && (term.starts_with(|c: char| c.is_ascii_digit()) && inner.contains(' ')
                    || inner
                        .split_whitespace()
                        .any(|w| w.len() > 3 && w.chars().all(char::is_alphabetic))))
        {
            out.push_str(start);
            rest = after;
            continue;
        }
        if let Some(text) = simple_math(term) {
            out.push_str(&text);
        } else {
            out.push_str(start);
            out.push_str(inner);
            out.push_str(end);
        }
        rest = tail;
    }
    out.push_str(rest);
    (out != input).then_some(out)
}

fn displayed(s: &str) -> Option<&str> {
    let s = s.trim();
    s.strip_prefix("$$")
        .and_then(|t| t.strip_suffix("$$"))
        .or_else(|| s.strip_prefix(r"\[").and_then(|t| t.strip_suffix(r"\]")))
}

// Serialize the bounded HTML5 tree, never the original untrusted byte range.
// Only static drawing nodes are admitted. No scripts, file references,
// foreign HTML, animations, external stylesheets or recursive use elements.
fn serialize(
    out: &mut String,
    nodes: &[Node],
    handle: Handle,
    depth: usize,
    left: &mut usize,
) -> Option<()> {
    if depth > 32 || out.len() > 64 * 1024 || *left == 0 {
        return None;
    }
    *left -= 1;
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    };
    match &nodes[handle].data {
        Data::Text(s) => {
            if s.len() > 8192 {
                return None;
            }
            out.push_str(&esc(s));
        }
        Data::Element { name, attrs, .. } => {
            let tag = &*name.local;
            if name.ns == ns!(svg) {
                if !matches!(
                    tag,
                    "svg"
                        | "g"
                        | "rect"
                        | "line"
                        | "circle"
                        | "path"
                        | "ellipse"
                        | "polygon"
                        | "polyline"
                        | "text"
                        | "tspan"
                        | "title"
                        | "desc"
                        | "defs"
                        | "linearGradient"
                        | "radialGradient"
                        | "stop"
                        | "clipPath"
                        | "style"
                        | "marker"
                        | "image"
                        | "use"
                ) {
                    return Some(());
                }
            } else if name.ns != ns!(mathml) {
                return Some(());
            }
            out.push('<');
            out.push_str(tag);
            if depth == 0 && tag == "svg" {
                out.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
            }
            for (key, value) in attrs {
                let k = &**key;
                if k == "href"
                    && (tag == "image" || (tag == "use" && value.starts_with('#')))
                    && value.len() <= 2048
                {
                    out.push_str(" href=\"");
                    out.push_str(&esc(value));
                    out.push('"');
                }
                if k.starts_with("on")
                    || matches!(k, "xmlns" | "href" | "src" | "filter" | "mask")
                    || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    continue;
                }
                if value.len() > 32768 {
                    return None;
                }
                out.push(' ');
                out.push_str(k);
                out.push_str("=\"");
                out.push_str(&esc(value));
                out.push('"');
            }
            out.push('>');
            for &child in &nodes[handle].children {
                serialize(out, nodes, child, depth + 1, left)?;
            }
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
        }
        _ => {}
    }
    (out.len() <= 64 * 1024).then_some(())
}

fn push_text(inlines: &mut Vec<Inline>, text: &str) {
    let collapsed = collapse_keep_edges(text);
    if collapsed.is_empty() {
        return;
    }
    if let Some(Inline::Text(existing)) = inlines.last_mut() {
        if existing.ends_with(' ') && collapsed.starts_with(' ') {
            existing.push_str(&collapsed[1..]);
        } else {
            existing.push_str(&collapsed);
        }
    } else {
        inlines.push(Inline::Text(collapsed));
    }
}

/// Collapsed and trimmed.
fn collapse(text: &str) -> String {
    collapse_keep_edges(text).trim().to_owned()
}

/// Drops leading and trailing whitespace and line breaks from a run.
fn trim_inlines(mut inlines: Vec<Inline>) -> Vec<Inline> {
    while matches!(inlines.first(), Some(Inline::LineBreak)) {
        inlines.remove(0);
    }
    while matches!(inlines.last(), Some(Inline::LineBreak)) {
        inlines.pop();
    }
    if let Some(Inline::Text(text) | Inline::ColouredText { text, .. }) = inlines.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Inline::Text(text) | Inline::ColouredText { text, .. }) = inlines.last_mut() {
        *text = text.trim_end().to_owned();
    }
    inlines.retain(|inline| !matches!(inline, Inline::Text(text) | Inline::ColouredText{text,..} if text.is_empty()));
    inlines
}

/// Flattens inlines to plain text.
pub fn flatten(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Formula { text, .. }
            | Inline::Text(text)
            | Inline::Code(text)
            | Inline::ColouredText { text, .. } => {
                out.push_str(text);
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Inert(inner) => {
                flatten(inner, out);
            }
            Inline::Link { label, .. } => flatten(label, out),
            Inline::LineBreak => out.push('\n'),
        }
    }
}

pub fn visible_text(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match block {
            Block::Heading { content, .. }
            | Block::Paragraph { content, .. }
            | Block::ColouredPreformatted(content) => {
                flatten(content, out);
                out.push('\n');
            }
            Block::List { items, .. } => {
                for item in items {
                    visible_text(item, out);
                }
            }
            Block::Quote(inner) => visible_text(inner, out),
            Block::Preformatted(text) => {
                out.push_str(text);
                out.push('\n');
            }
            Block::Table(table) => {
                for row in &table.rows {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|cell| {
                            let mut text = String::new();
                            flatten(cell, &mut text);
                            text
                        })
                        .collect();
                    out.push_str(&cells.join(" | "));
                    out.push('\n');
                }
            }
            Block::Image(image) => {
                if !image.alt.is_empty() {
                    out.push_str(&format!("[{}]\n", image.alt));
                }
            }
            Block::Form(_) | Block::Rule => {}
        }
    }
}

/// Turns the words in `inlines` into code, links and all.
fn as_code(inlines: Vec<Inline>) -> Vec<Inline> {
    inlines
        .into_iter()
        .map(|inline| match inline {
            Inline::Text(text) if text.trim().is_empty() => Inline::Text(text),
            Inline::Text(text) => Inline::Code(text),
            Inline::ColouredText {
                text,
                foreground,
                background,
                ..
            } => Inline::ColouredText {
                text,
                foreground,
                background,
                code: true,
            },
            Inline::Link { index, label } => Inline::Link {
                index,
                label: as_code(label),
            },
            Inline::Inert(label) => Inline::Inert(as_code(label)),
            Inline::Emphasis(inner) => Inline::Emphasis(as_code(inner)),
            Inline::Strong(inner) => Inline::Strong(as_code(inner)),
            other => other,
        })
        .collect()
}

/// "Skip to main content", "Jump to content" and the like.
fn is_skip_link(text: &str) -> bool {
    let text = text.to_lowercase();
    (text.contains("skip") || text.contains("jump"))
        && (text.contains("content") || text.contains("main"))
}

#[cfg(test)]
mod local_math_tests {
    use super::inline_tex;

    #[test]
    fn inline_symbols_keep_their_grouping_and_leave_prices_alone() {
        assert_eq!(
            inline_tex(r"Given $x_{i+1}$ and $2^k$, use $\phi$.").as_deref(),
            Some("Given xᵢ₊₁ and 2ᵏ, use φ.")
        );
        assert_eq!(inline_tex(r"mod $2^{2^i}$").as_deref(), Some("mod 2^(2ⁱ)"));
        assert_eq!(
            inline_tex(r"where $ \phi$ and $b = 0.18 $.").as_deref(),
            Some("where φ and b = 0.18.")
        );
        assert!(inline_tex("Between $5 and $20.").is_none());
        assert!(inline_tex("Save $5 on each $20 purchase.").is_none());
        assert!(inline_tex(r"$$\frac{x}{y}$$").is_none());
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;
    #[test]
    fn reader_separates_badges_without_splitting_inline_words() {
        let url = Url::parse("https://example.org/").unwrap();
        let doc = crate::parse_styled_document(
            br#"<style>.metric small { display:block }</style>
                <h2><span class="entry__badge">Security</span><a href="/news">Release</a></h2>
                <p>pre<span>fix</span></p>
                <div><strong>Service</strong><span>Healthy</span></div>
                <div><span class="job-status">Ready</span><span>12 ms</span></div>
                <div><span role="status">Waiting</span><span>3 s</span></div>
                <div><time>May 1</time><span><span>Complete</span><span class="task-meta">Batch</span></span><span>2 min</span></div>
                <div><span>fire</span><span>fly</span></div>
                <div class="metric"><small>Count</small><strong>123</strong></div>
                <div><span class="meta-chip">Red</span><span class="inline-flex">Blue</span></div>"#,
            &url, &Limits::DEFAULT,
        );
        let mut text = String::new();
        visible_text(&doc.blocks, &mut text);
        assert!(text.contains("Security Release"), "{text:?}");
        assert!(text.contains("prefix"));
        for pair in [
            "Service Healthy",
            "Ready 12 ms",
            "Waiting 3 s",
            "firefly",
            "May 1 Complete Batch 2 min",
            "Count 123",
            "Red Blue",
        ] {
            assert!(text.contains(pair), "{text:?}");
        }
        assert_eq!(doc.links.len(), 1);
    }
}
