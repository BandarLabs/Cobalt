//! Decides whether an SVG drawing is safe to hand to the painter.
//!
//! The painter follows a drawing by calling itself: once for every element
//! inside another, and once more for every clip path, mask, filter, pattern,
//! marker or reused group an element points at. A few hundred bytes in which
//! three masks point at each other therefore send it round until the stack
//! runs out, and running out of stack ends the whole app. Nothing can catch
//! that afterwards, so the drawing has to be refused before it gets there.
//!
//! Web pages, books and flashcard decks all bring drawings from strangers,
//! and [`parse`] is the one door they come in by. It follows the same
//! references the painter would, but keeps its place in a list on the heap,
//! so no drawing can do to the check what it would have done to the painter.
//!
//! The check errs towards refusing. A drawing that could only loop under a
//! style another rule overrides is refused with the rest, because a missing
//! picture is a small loss and a closed app is not.

use roxmltree::{Document, Node, ParsingOptions};
use simplecss::{DeclarationTokenizer, StyleSheet};
use std::collections::HashMap;

/// The most elements that may stand inside one another.
///
/// Drawing programs rarely reach twenty. The XML parser calls itself for each
/// level too, so this one is counted in the text, before anything is parsed.
const MAX_NESTING: usize = 64;

/// The most steps from the root to the furthest thing it leads to, where a
/// step goes into an element or across a reference.
///
/// A chain that never closes into a ring is as deadly as a ring when it is
/// long enough. Measured in a debug build on a 2 MB stack, the smallest any of
/// this runs on, the painter spends at most 9 KB on a step, so a drawing at
/// the limit leaves about half of the stack unused.
const MAX_CLIMB: usize = 128;

/// The most `+` signs in one style selector. Matching `a + b + c` calls itself
/// once per sign, and siblings are not bounded by the nesting.
const MAX_SIBLINGS: usize = 64;

/// Why a drawing was turned away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// It is not well-formed XML, or has more nodes than the caller allows.
    Malformed,
    /// Its elements or references lead too far down to follow safely.
    TooDeep,
    /// Following its references leads back to where they started.
    Ring,
}

/// Parses a drawing, and returns it only if the painter can follow it to the
/// end.
///
/// Document types are not accepted. An entity could otherwise bring in
/// elements that the count of the nesting never saw.
///
/// # Errors
///
/// Returns the reason the drawing must not be painted.
pub fn parse(text: &str, nodes_limit: u32) -> Result<Document<'_>, Refusal> {
    if nesting_exceeds(text, MAX_NESTING) {
        return Err(Refusal::TooDeep);
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit,
    };
    let document = Document::parse_with_options(text, options).map_err(|_| Refusal::Malformed)?;
    Graph::of(&document)?.follow()?;
    Ok(document)
}

/// Counts open tags without parsing them. Text the scan cannot make sense of
/// ends it, since the parser stops at the same place with an error.
fn nesting_exceeds(text: &str, limit: usize) -> bool {
    let mut rest = text;
    let mut depth = 0_usize;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let skipped = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter()
            .find(|(open, _)| rest.starts_with(open));
        if let Some((open, close)) = skipped {
            let Some(end) = rest[open.len()..].find(close) else {
                return false;
            };
            rest = &rest[open.len() + end + close.len()..];
            continue;
        }
        let Some(end) = tag_end(rest) else {
            return false;
        };
        let tag = &rest[..end];
        rest = &rest[end..];
        if tag.starts_with("</") {
            depth = depth.saturating_sub(1);
        } else if !tag.ends_with("/>") {
            depth += 1;
            if depth > limit {
                return true;
            }
        }
    }
    false
}

/// A `>` inside a quoted attribute does not close the tag.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in tag.bytes().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == b'>' => return Some(at + 1),
            None | Some(_) => {}
        }
    }
    None
}

/// The properties that make the painter leave one element for another.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Property {
    Fill,
    Stroke,
    MarkerStart,
    MarkerMid,
    MarkerEnd,
    ClipPath,
    Mask,
    Filter,
}

impl Property {
    /// Children take these from their parents without being told to. They
    /// come first in the enum, so that they also index [`Style::nearest`].
    const INHERITED: [Self; 5] = [
        Self::Fill,
        Self::Stroke,
        Self::MarkerStart,
        Self::MarkerMid,
        Self::MarkerEnd,
    ];
    const OWN: [Self; 3] = [Self::ClipPath, Self::Mask, Self::Filter];

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "fill" => Self::Fill,
            "stroke" => Self::Stroke,
            "marker-start" => Self::MarkerStart,
            "marker-mid" => Self::MarkerMid,
            "marker-end" => Self::MarkerEnd,
            "clip-path" => Self::ClipPath,
            "mask" => Self::Mask,
            "filter" => Self::Filter,
            _ => return None,
        })
    }

    const fn is_marker(self) -> bool {
        matches!(self, Self::MarkerStart | Self::MarkerMid | Self::MarkerEnd)
    }
}

/// What one element says about the properties above, from its attributes, its
/// `style` and every rule that matches it.
///
/// All of them are kept rather than the one that wins. Working out the winner
/// here would mean agreeing with the painter in every corner of the cascade,
/// and a disagreement would let a ring through.
#[derive(Default)]
struct Style<'a> {
    values: Vec<(Property, &'a str)>,
    /// For each inherited property, the closest element at or above this one
    /// that sets it.
    nearest: [Option<usize>; Property::INHERITED.len()],
    parent: Option<usize>,
}

/// One step the painter can take from a place in the drawing.
#[derive(Clone, Copy)]
enum Step {
    /// Into a child, or into the group a `use` stands for. What is painted
    /// there still takes its colours from the element it was entered from.
    Into(usize),
    /// Across to a clip path, mask, filter, pattern or marker.
    Across(usize),
    /// Across, but from any depth inside this element: a reused group takes
    /// the pattern set on its `use` wherever in the group it paints.
    FromWithin(usize),
}

/// Every element, followed by one entry for each id that is referred to.
///
/// Files do repeat ids, and the painter's choice between two elements with the
/// same one depends on what it skipped on the way. An entry that leads to all
/// of them covers either choice without a step for every pairing.
struct Graph {
    steps: Vec<Vec<Step>>,
    elements: usize,
}

impl Graph {
    fn of(document: &Document<'_>) -> Result<Self, Refusal> {
        let elements = document
            .descendants()
            .last()
            .map_or(0, |last| last.id().get_usize() + 1);
        let mut graph = Self {
            steps: vec![Vec::new(); elements],
            elements,
        };
        let mut ids = Ids::of(document);
        let styles = styles(document, elements)?;
        for node in document.descendants().filter(Node::is_element) {
            let at = node.id().get_usize();
            for child in node.children().filter(Node::is_element) {
                graph.steps[at].push(Step::Into(child.id().get_usize()));
            }
            graph.follow_links(node, &mut ids);
            if !styles.is_empty() {
                graph.follow_style(node, &styles, &mut ids);
            }
        }
        graph.steps.append(&mut ids.steps);
        Ok(graph)
    }

    /// `href` is followed only where it leads the painter somewhere. On a link
    /// it is an address, and on `textPath` only the outline is read.
    fn follow_links(&mut self, node: Node<'_, '_>, ids: &mut Ids<'_>) {
        let name = node.tag_name().name();
        if !matches!(
            name,
            "use" | "linearGradient" | "radialGradient" | "pattern" | "filter" | "feImage"
        ) {
            return;
        }
        for value in attributes(node, "href") {
            let Some(id) = value.trim().strip_prefix('#') else {
                continue;
            };
            let Some(target) = ids.any(id.split(' ').next().unwrap_or(id)) else {
                continue;
            };
            self.steps[node.id().get_usize()].push(if name == "use" {
                Step::Into(target)
            } else {
                Step::Across(target)
            });
        }
    }

    fn follow_style(&mut self, node: Node<'_, '_>, styles: &[Style<'_>], ids: &mut Ids<'_>) {
        let at = node.id().get_usize();
        let name = node.tag_name().name();
        let reuses = name == "use";
        let paints = matches!(
            name,
            "rect"
                | "circle"
                | "ellipse"
                | "line"
                | "polyline"
                | "polygon"
                | "path"
                | "text"
                | "tspan"
                | "tref"
                | "textPath"
                | "a"
                | "use"
        );
        let mut follow = |property: Property, value: &str| {
            for id in references(value) {
                if property.is_marker() && ids.only_reached_through(node, id) {
                    continue;
                }
                let Some(target) = ids.server(id) else {
                    continue;
                };
                self.steps[at].push(if reuses {
                    Step::FromWithin(target)
                } else {
                    Step::Across(target)
                });
            }
        };
        for property in Property::OWN {
            let mut from = Some(at);
            while let Some(element) = from {
                from = values(styles, element, property, &mut follow)
                    .then_some(styles[element].parent)
                    .flatten();
            }
        }
        if !paints {
            return;
        }
        for property in Property::INHERITED {
            let mut from = styles[at].nearest[property as usize];
            while let Some(element) = from {
                from = values(styles, element, property, &mut follow)
                    .then_some(styles[element].parent)
                    .flatten()
                    .and_then(|parent| styles[parent].nearest[property as usize]);
            }
        }
    }

    /// Walks every step the painter could take and measures the furthest it
    /// gets. An element that is met again while it is still being followed is
    /// a ring.
    fn follow(&self) -> Result<(), Refusal> {
        #[derive(Clone, Copy, Eq, PartialEq)]
        enum Visit {
            New,
            Open,
            Done,
        }
        let mut visits = vec![Visit::New; self.steps.len()];
        // How far down an element's own contents go, and how far the painter
        // gets from it once references are followed too.
        let mut inside = vec![0_usize; self.steps.len()];
        let mut climb = vec![0_usize; self.steps.len()];
        let mut open = Vec::new();
        for start in 0..self.steps.len() {
            if visits[start] != Visit::New {
                continue;
            }
            visits[start] = Visit::Open;
            open.push((start, 0));
            while let Some((at, next)) = open.last_mut() {
                let at = *at;
                if let Some(step) = self.steps[at].get(*next) {
                    *next += 1;
                    let (Step::Into(to) | Step::Across(to) | Step::FromWithin(to)) = *step;
                    if visits[to] == Visit::Open {
                        return Err(Refusal::Ring);
                    }
                    if visits[to] == Visit::New {
                        visits[to] = Visit::Open;
                        open.push((to, 0));
                    }
                    continue;
                }
                // The entry for an id is not a place the painter stops at.
                let own = usize::from(at < self.elements);
                let steps = &self.steps[at];
                inside[at] = own
                    + steps
                        .iter()
                        .map(|step| match *step {
                            Step::Into(to) => inside[to],
                            Step::Across(_) | Step::FromWithin(_) => 0,
                        })
                        .max()
                        .unwrap_or(0);
                climb[at] = steps
                    .iter()
                    .map(|step| match *step {
                        Step::Into(to) | Step::Across(to) => own + climb[to],
                        Step::FromWithin(to) => inside[at] + climb[to],
                    })
                    .max()
                    .unwrap_or(0)
                    .max(inside[at]);
                if climb[at] > MAX_CLIMB {
                    return Err(Refusal::TooDeep);
                }
                visits[at] = Visit::Done;
                open.pop();
            }
        }
        Ok(())
    }
}

/// Hands over what an element says about a property. Returns whether it leaves
/// the answer to the elements above it.
fn values<'a>(
    styles: &[Style<'a>],
    element: usize,
    property: Property,
    follow: &mut impl FnMut(Property, &'a str),
) -> bool {
    let mut inherits = false;
    for (_, value) in styles[element]
        .values
        .iter()
        .filter(|(named, _)| *named == property)
    {
        inherits |= value.trim() == "inherit";
        follow(property, value);
    }
    inherits
}

/// Finds graph entries by id, adding one the first time an id is asked for.
struct Ids<'a> {
    elements: HashMap<&'a str, Vec<(usize, bool)>>,
    entries: HashMap<(&'a str, bool), usize>,
    steps: Vec<Vec<Step>>,
    first: usize,
}

impl<'a> Ids<'a> {
    fn of(document: &'a Document<'_>) -> Self {
        let mut elements = HashMap::<_, Vec<_>>::new();
        let mut first = 0;
        for node in document.descendants() {
            let at = node.id().get_usize();
            first = at + 1;
            let server = matches!(
                node.tag_name().name(),
                "clipPath"
                    | "mask"
                    | "filter"
                    | "marker"
                    | "pattern"
                    | "linearGradient"
                    | "radialGradient"
            );
            for id in attributes(node, "id") {
                elements.entry(id).or_default().push((at, server));
            }
        }
        Self {
            elements,
            entries: HashMap::new(),
            steps: Vec::new(),
            first,
        }
    }

    /// What `href` can lead to.
    fn any(&mut self, id: &str) -> Option<usize> {
        self.entry(id, false)
    }

    /// What `url()` can lead to. A shape that shares its id with the gradient
    /// it is filled with does not refer to itself.
    fn server(&mut self, id: &str) -> Option<usize> {
        self.entry(id, true)
    }

    /// Whether an element is only ever painted as part of the marker it asks
    /// for.
    ///
    /// One rule that puts arrowheads on every path, with the arrowhead itself
    /// a path, is common, and harmless: the painter leaves out a marker inside
    /// itself. It is no longer that simple once something on the way down to
    /// the element has an id, because then it can be reused from elsewhere.
    fn only_reached_through(&self, node: Node<'_, '_>, id: &str) -> bool {
        let marker = node.ancestors().find(|above| {
            above.tag_name().name() == "marker" || attributes(*above, "id").next().is_some()
        });
        let Some(marker) = marker.filter(|marker| marker.tag_name().name() == "marker") else {
            return false;
        };
        let at = marker.id().get_usize();
        self.elements.get(id).is_some_and(|elements| {
            let mut servers = elements.iter().filter(|(_, server)| *server);
            servers.next().is_some_and(|(first, _)| *first == at) && servers.next().is_none()
        })
    }

    fn entry(&mut self, id: &str, servers: bool) -> Option<usize> {
        let (&id, elements) = self.elements.get_key_value(id)?;
        if let Some(&entry) = self.entries.get(&(id, servers)) {
            return Some(entry);
        }
        let entry = self.first + self.steps.len();
        self.steps.push(
            elements
                .iter()
                .filter(|(_, server)| *server || !servers)
                .map(|(at, _)| Step::Into(*at))
                .collect(),
        );
        self.entries.insert((id, servers), entry);
        Some(entry)
    }
}

/// Reads the styles of every element, or none at all when the drawing never
/// says `url(`. Most drawings do not, and are spared the matching of rules.
fn styles<'a>(document: &'a Document<'_>, elements: usize) -> Result<Vec<Style<'a>>, Refusal> {
    let sheets = || {
        document
            .descendants()
            .filter(|node| node.has_tag_name("style"))
            .filter(|node| matches!(node.attribute("type"), None | Some("text/css")))
            .filter_map(|node| node.text())
    };
    if !sheets().any(|sheet| sheet.contains("url"))
        && !document
            .descendants()
            .flat_map(|node| node.attributes())
            .any(|attribute| attribute.value().contains("url"))
    {
        return Ok(Vec::new());
    }
    let mut sheet = StyleSheet::new();
    for text in sheets() {
        if text
            .split(['{', '}', ','])
            .any(|part| part.matches('+').count() > MAX_SIBLINGS)
        {
            return Err(Refusal::TooDeep);
        }
        sheet.parse_more(text);
    }
    sheet.rules.retain(|rule| {
        rule.declarations
            .iter()
            .any(|declared| declared.name == "marker" || Property::named(declared.name).is_some())
    });
    let mut styles = Vec::new();
    styles.resize_with(elements, Style::default);
    for node in document.descendants().filter(Node::is_element) {
        let mut values = Vec::new();
        for (name, value) in painted_attributes(node) {
            if let Some(property) = Property::named(name) {
                values.push((property, value));
            }
        }
        let mut declare = |declared: &simplecss::Declaration<'a>| {
            if declared.name == "marker" {
                values.extend(
                    Property::INHERITED
                        .into_iter()
                        .filter(|property| property.is_marker())
                        .map(|property| (property, declared.value)),
                );
            } else if let Some(property) = Property::named(declared.name) {
                values.push((property, declared.value));
            }
        };
        for rule in &sheet.rules {
            if rule.selector.matches(&Element(node)) {
                rule.declarations.iter().for_each(&mut declare);
            }
        }
        if let Some(value) = node.attribute("style") {
            DeclarationTokenizer::from(value).for_each(|declared| declare(&declared));
        }
        let at = node.id().get_usize();
        let parent = node.parent_element().map(|parent| parent.id().get_usize());
        let mut nearest = parent.map_or_else(Default::default, |parent| styles[parent].nearest);
        for (property, _) in &values {
            if let Some(slot) = nearest.get_mut(*property as usize) {
                *slot = Some(at);
            }
        }
        styles[at] = Style {
            values,
            nearest,
            parent,
        };
    }
    Ok(styles)
}

/// The attributes the painter reads, by local name. It takes `href` and `id`
/// with and without the usual prefixes, and skips what a drawing program adds
/// for itself. Counting those too would let `other:fill` hide the pattern an
/// element inherits.
fn painted_attributes<'a>(node: Node<'a, '_>) -> impl Iterator<Item = (&'a str, &'a str)> {
    node.attributes()
        .filter(|attribute| {
            matches!(
                attribute.namespace(),
                None | Some(
                    "http://www.w3.org/2000/svg"
                        | "http://www.w3.org/1999/xlink"
                        | "http://www.w3.org/XML/1998/namespace"
                )
            )
        })
        .map(|attribute| (attribute.name(), attribute.value()))
}

fn attributes<'a>(node: Node<'a, '_>, name: &'a str) -> impl Iterator<Item = &'a str> {
    painted_attributes(node)
        .filter(move |(named, _)| *named == name)
        .map(|(_, value)| value)
}

/// The ids in every `url(#id)` of a value. A filter may name several, and a
/// fill may be followed by the colour to fall back on.
fn references(value: &str) -> impl Iterator<Item = &str> {
    const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];
    value.match_indices("url").filter_map(|(at, url)| {
        let rest = value[at + url.len()..].trim_start_matches(SPACES);
        let rest = rest.strip_prefix('(')?.trim_start_matches(SPACES);
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
        let rest = quote
            .and_then(|quote| rest.strip_prefix(quote))
            .unwrap_or(rest);
        let rest = rest.trim_start_matches(SPACES).strip_prefix('#')?;
        match quote {
            Some(quote) => rest.split(quote).next().map(str::trim_end),
            None => rest.split([' ', ')']).next(),
        }
    })
}

/// Lets style rules be matched the way the painter matches them.
struct Element<'a, 'input>(Node<'a, 'input>);

impl simplecss::Element for Element<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Element)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Element)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        self.0
            .attribute(name)
            .is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        class == simplecss::PseudoClass::FirstChild && self.prev_sibling_element().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn drawing(contents: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 9 9">{contents}</svg>"#
        )
    }

    fn refusal(contents: &str) -> Option<Refusal> {
        parse(&drawing(contents), u32::MAX).err()
    }

    #[test]
    fn rings_of_any_kind_and_length_are_refused() {
        for file in [
            include_str!("../drawings/three-masks.svg"),
            include_str!("../drawings/three-clip-paths.svg"),
            include_str!("../drawings/pattern-in-its-own-fill.svg"),
            include_str!("../drawings/clip-path-and-mask.svg"),
            include_str!("../drawings/clip-path-mask-and-pattern.svg"),
        ] {
            assert_eq!(parse(file, u32::MAX).err(), Some(Refusal::Ring), "{file}");
        }
        for contents in [
            r#"<mask id="a"><rect mask="url(#a)"/></mask>"#,
            r#"<mask id="a" mask="url(#a)"/>"#,
            r##"<filter id="f"><feImage href="#r"/></filter><rect id="r" filter="blur(2) url(#f)"/>"##,
            r#"<pattern id="a"><rect fill="url(#b) red"/></pattern><pattern id="b"><rect stroke="url('#a')"/></pattern>"#,
            r##"<pattern id="a" href="#b"/><pattern id="b" xlink:href="#a"/>"##,
            r##"<linearGradient id="a" href="#b"/><radialGradient id="b" href="#c"/><linearGradient id="c" href="#b"/>"##,
            r#"<marker id="a"><path marker-end="url(#b)"/></marker><marker id="b"><path marker-mid="url(#a)"/></marker>"#,
            r##"<g id="a"><use href="#b"/></g><g id="b"><use xlink:href="#a"/></g>"##,
            r##"<use id="a" href="#a"/>"##,
            r##"<g id="a"><mask id="m"><use href="#a"/></mask><rect mask="url(#m)"/></g>"##,
        ] {
            assert_eq!(refusal(contents), Some(Refusal::Ring), "{contents}");
        }
    }

    #[test]
    fn a_long_ring_is_found_without_climbing_the_stack() {
        let mut ring = String::new();
        for at in 0..50_000 {
            let next = (at + 1) % 50_000;
            write!(ring, r#"<mask id="{at}" mask="url(#{next})"/>"#).unwrap();
        }
        // Ten times the elements a card may hold, on a quarter of the
        // smallest stack.
        let result = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || refusal(&ring))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(result, Some(Refusal::Ring));
    }

    #[test]
    fn a_ring_written_in_a_style_is_refused() {
        for contents in [
            r#"<mask id="a"><rect style="mask:url(#a)"/></mask>"#,
            r##"<style>.m{mask:url("#a")}</style><mask id="a"><rect class="m"/></mask>"##,
            r#"<style type="text/css">mask > rect{fill:red;mask:url(#a)!important}</style><mask id="a"><rect/></mask>"#,
            r#"<style>g path{marker:url(#b)}</style><marker id="a"><path marker-end="url(#b)"/></marker><marker id="b"><g><path marker-start="url(#a)"/></g></marker>"#,
            r#"<pattern id="curly"><rect style="fill: url( '#curly' ) none"/></pattern>"#,
        ] {
            assert_eq!(refusal(contents), Some(Refusal::Ring), "{contents}");
        }
    }

    #[test]
    fn a_ring_closed_by_an_inherited_colour_is_refused() {
        for contents in [
            r#"<g stroke="url(#p)"><g><pattern id="p"><g><circle/></g></pattern></g></g>"#,
            r#"<style>.up{fill:url(#p)}</style><g class="up"><pattern id="p"><text>a</text></pattern></g>"#,
            r#"<g fill="url(#p)"><g fill="red"><g fill="inherit"/></g><pattern id="p" fill="inherit"><rect fill="inherit"/></pattern></g>"#,
            // The group takes its fill from the place it is reused in.
            r##"<g id="r"><rect/></g><pattern id="p"><g fill="url(#p)"><use href="#r"/></g></pattern>"##,
            r##"<mask id="m" mask="url(#n)"><rect mask="inherit"/></mask><mask id="n"><use href="#u"/></mask><rect id="u" mask="url(#m)"/>"##,
            // What another program wrote for itself does not set the fill.
            r#"<g fill="url(#p)"><pattern id="p"><rect x:fill="red" xmlns:x="urn:x"/></pattern></g>"#,
            r#"<style type="text/other">rect{fill:red}</style><g fill="url(#p)"><pattern id="p"><rect/></pattern></g>"#,
        ] {
            assert_eq!(refusal(contents), Some(Refusal::Ring), "{contents}");
        }
    }

    #[test]
    fn ordinary_references_are_allowed() {
        for contents in [
            // As drawing programs export them: the clip path stands inside
            // the group it clips, and its shape has a class of its own.
            r#"<style>.a{fill:none}.b{clip-path:url(#c)}.d{fill:url(#g)}</style><g class="b"><defs><clipPath id="c"><rect class="a"/></clipPath><linearGradient id="g"><stop/></linearGradient></defs><path class="d"/></g>"#,
            r#"<g fill="url(#g)"><linearGradient id="g"><stop/></linearGradient><rect/></g>"#,
            r#"<g fill="url(#p)"><pattern id="p"><rect fill="red"/><path style="fill:none"/></pattern><rect/></g>"#,
            r##"<linearGradient id="a" href="#b"/><linearGradient id="b"><stop/></linearGradient><rect fill="url(#a)" stroke="url(#b)"/>"##,
            r##"<a id="top" href="#top"><text id="t">up<textPath href="#t">x</textPath></text></a>"##,
            // Two elements that share an id are not one element.
            r#"<linearGradient id="a"/><rect id="a" fill="url(#a)"/>"#,
            r##"<g id="glyph"><path/></g><use href="#glyph"/><use href="#glyph"/><use href="#missing"/>"##,
            r#"<rect fill="url(#missing)" mask="none" filter="blur(2)"/>"#,
        ] {
            assert_eq!(refusal(contents), None, "{contents}");
        }
    }

    #[test]
    fn an_arrowhead_that_matches_the_rule_for_arrows_is_allowed() {
        let arrow = |id: &str| {
            format!(
                r#"<style>path{{marker-end:url(#m)}}</style><marker id="m"><path{id} d="M0 0L9 9"/></marker><path d="M0 0L5 5"/>"#
            )
        };
        assert_eq!(refusal(&arrow("")), None);
        // With an id it can be reused from outside the marker, and then the
        // marker is not simply left out.
        assert_eq!(refusal(&arrow(r#" id="p""#)), Some(Refusal::Ring));
    }

    #[test]
    fn nesting_is_limited_before_the_text_is_parsed() {
        let nested = |depth: usize| {
            format!(
                "{}<rect/>{}",
                r#"<g a="/>">"#.repeat(depth),
                "</g>".repeat(depth)
            )
        };
        // The root is the first level.
        assert_eq!(refusal(&nested(MAX_NESTING - 1)), None);
        assert_eq!(refusal(&nested(MAX_NESTING)), Some(Refusal::TooDeep));
        assert_eq!(refusal(&nested(200_000)), Some(Refusal::TooDeep));
        assert_eq!(refusal(&"<g>".repeat(200_000)), Some(Refusal::TooDeep));
        // Tags that are not tags do not count, and neither do siblings.
        assert_eq!(refusal(&format!("<!--{}-->", "<g>".repeat(90))), None);
        assert_eq!(refusal(&"<g></g><g/>".repeat(90)), None);
        let text = format!("<text><![CDATA[{}]]></text>", "<g>".repeat(90));
        assert_eq!(refusal(&text), None);
    }

    #[test]
    fn a_chain_that_never_closes_is_limited_too() {
        let chain = |length: usize| {
            let mut all = String::new();
            for at in 0..length {
                let next = at + 1;
                write!(all, r#"<mask id="{at}" mask="url(#{next})"/>"#).unwrap();
            }
            all
        };
        assert_eq!(refusal(&chain(100)), None);
        assert_eq!(refusal(&chain(200)), Some(Refusal::TooDeep));
    }

    #[test]
    fn a_colour_carried_deep_into_a_reused_group_counts_every_level() {
        // The rectangles sit fifty levels down and take their pattern from
        // the `use`, so the painter is fifty levels further along each time.
        let deep = format!("{}<rect/>{}", "<g>".repeat(50), "</g>".repeat(50));
        let mut all = format!(r#"<g id="deep">{deep}</g>"#);
        for at in 0..9 {
            let next = at + 1;
            write!(
                all,
                r##"<pattern id="{at}"><use href="#deep" fill="url(#{next})"/></pattern>"##
            )
            .unwrap();
        }
        assert_eq!(refusal(&all), Some(Refusal::TooDeep));
    }

    #[test]
    fn a_selector_that_counts_thousands_of_siblings_is_refused() {
        let selector = vec!["rect"; 9000].join("+");
        let contents = format!(
            "<style>{selector}{{fill:url(#a)}}</style>{}",
            "<rect/>".repeat(9000)
        );
        assert_eq!(refusal(&contents), Some(Refusal::TooDeep));
    }

    #[test]
    fn broken_and_oversized_files_are_refused() {
        assert_eq!(refusal("<g>"), Some(Refusal::Malformed));
        assert_eq!(refusal(r#"<g a="<b"#), Some(Refusal::Malformed));
        assert_eq!(
            parse("<!DOCTYPE svg><svg/>", u32::MAX).err(),
            Some(Refusal::Malformed)
        );
        assert_eq!(parse("<svg><g/></svg>", 2).err(), Some(Refusal::Malformed));
    }
}
