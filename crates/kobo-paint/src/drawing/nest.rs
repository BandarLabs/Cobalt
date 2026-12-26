//! How deep the things in a drawing are inside each other.
//!
//! The library that paints drawings calls itself for whatever is inside of
//! something else, and for what an element is cut, masked or filled with. A
//! small file can have ten thousand of these in a row, or a ring of three that
//! has no end, and the program would be over when its stack is.

use super::{find, name_before, tag_end};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// Elements inside each other. What is deeper is left out. The deepest there
/// may be needs half a megabyte of the stack, and what asks for a drawing may
/// have used as much.
const DEEP: usize = 80;
/// The same when every way from one element to another counts too. A drawing
/// that has more is not painted.
const STEPS: usize = 100;
/// Elements, counting those that are used again each time.
const ALL: usize = 100_000;
/// The same with whatever they are cut, masked and filled with, which is
/// painted again for each of them.
const WORK: usize = 500_000;

/// How something is meant by an element.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// It is put in its place.
    Again,
    /// It is for this element alone.
    Own,
    /// For it and for all in it that have none of their own: the filling, the
    /// line and the marks on it.
    Down(usize),
}
struct Way<'a> {
    /// What to take out to be without it. None if a style sheet has it.
    at: Option<Range<usize>>,
    name: Cow<'a, str>,
    kind: Kind,
}
#[derive(Default)]
struct Element<'a> {
    parent: usize,
    name: &'a str,
    id: Cow<'a, str>,
    class: Cow<'a, str>,
    ways: Vec<Way<'a>>,
    /// Who says how it is filled, how its line is, and which marks are on it,
    /// and who was the last that a style sheet has a way for.
    from: [usize; 4],
}

/// The same drawing with nothing in it that is too deep, and without the ways
/// that lead back to where they began. `None` when that is not enough.
pub fn shallow(svg: &str) -> Option<Cow<'_, str>> {
    // A name for a piece of text could stand for more elements, or for more
    // such names. Real files have addresses in there.
    for (at, _) in svg.match_indices("<!ENTITY") {
        let own = &svg[at..tag_end(svg.as_bytes(), at)];
        if own[1..].contains(['<', '&', '%']) {
            return None;
        }
    }
    let (mut gone, mut elements, styles) = scan(svg)?;
    let styles = styles.into_iter().map(|r| plain(&svg[r]));
    let styles = styles.collect::<Option<Vec<_>>>()?;
    let styles: Vec<String> = styles.iter().map(|s| without_notes(s)).collect();
    let styled = styled(&styles);
    for i in 0..elements.len() {
        let names = by_style(&elements[i], &styled);
        let ways = names.into_iter().map(|name| Way {
            at: None,
            name: name.into(),
            kind: Kind::Down(3),
        });
        let ways: Vec<_> = ways.collect();
        elements[i].ways.extend(ways);
        let above = elements.get(elements[i].parent).map(|e| e.from);
        let e = &mut elements[i];
        for (k, from) in e.from.iter_mut().enumerate() {
            let has = *from == i || e.ways.iter().any(|w| w.kind == Kind::Down(k));
            *from = if has {
                i
            } else {
                above.map_or(usize::MAX, |a| a[k])
            };
        }
    }
    // Of several with one name it may be the first or the last that is meant.
    let mut ids: HashMap<&str, [usize; 2]> = HashMap::new();
    for (i, e) in elements
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.id.is_empty())
    {
        ids.entry(e.id.trim()).or_insert([i; 2])[1] = i;
    }
    gone.extend(rings(&elements, &ids)?);
    gone.sort_by_key(|r| r.start);
    if gone.is_empty() {
        return Some(svg.into());
    }
    let mut out = String::with_capacity(svg.len());
    let mut kept = 0;
    for r in gone {
        // One may be in another that is gone as a whole.
        if r.start >= kept {
            out.push_str(&svg[kept..r.start]);
            kept = r.end;
        }
    }
    out.push_str(&svg[kept..]);
    Some(out.into())
}

/// What is too deep, all other elements, and where the style sheets are.
type Scan<'a> = (Vec<Range<usize>>, Vec<Element<'a>>, Vec<Range<usize>>);
fn scan(svg: &str) -> Option<Scan<'_>> {
    let b = svg.as_bytes();
    let (mut gone, mut elements, mut styles) = (Vec::new(), Vec::new(), Vec::new());
    let mut open: Vec<usize> = Vec::new();
    // Those that are open in what is left out, and where that began.
    let (mut hidden, mut from) = (0usize, 0);
    let mut i = 0;
    while let Some(at) = b[i..].iter().position(|c| *c == b'<') {
        let start = i + at;
        i = start + 1;
        let rest = &b[i..];
        let skipped = [
            (&b"!--"[..], &b"-->"[..]),
            (b"![CDATA[", b"]]>"),
            (b"?", b"?>"),
        ];
        if let Some((_, end)) = skipped.iter().find(|s| rest.starts_with(s.0)) {
            i += find(rest, end);
            continue;
        }
        let end = tag_end(b, i);
        let tag = &svg[i..end];
        i = end;
        if tag.starts_with('!') {
            continue;
        }
        if tag.starts_with('/') {
            if hidden == 0 {
                open.pop();
            } else {
                hidden -= 1;
                if hidden == 0 {
                    gone.push(from..(end + 1).min(b.len()));
                }
            }
            continue;
        }
        let is_whole = tag.ends_with('/');
        if hidden > 0 || open.len() == DEEP {
            if hidden == 0 {
                from = start;
            }
            hidden += usize::from(!is_whole);
            if hidden == 0 {
                gone.push(from..(end + 1).min(b.len()));
            }
            continue;
        }
        let mut element = element(svg, start + 1..end)?;
        element.parent = open.last().copied().unwrap_or(usize::MAX);
        for from in &mut element.from {
            // Its own number, which is known only here.
            *from = if *from == 0 {
                elements.len()
            } else {
                usize::MAX
            };
        }
        if element.name == "style" && !is_whole {
            styles.push(end..end + find(&b[end..], b"</"));
        }
        if !is_whole {
            open.push(elements.len());
        }
        elements.push(element);
    }
    if hidden > 0 {
        gone.push(from..b.len());
    }
    Some((gone, elements, styles))
}
/// What a tag says. In `from` is a zero for what it says itself.
fn element(svg: &str, at: Range<usize>) -> Option<Element<'_>> {
    let tag = &svg[at.clone()];
    let end = tag.find(|c: char| c.is_ascii_whitespace() || c == '/');
    let name = &tag[..end.unwrap_or(tag.len())];
    let mut e = Element {
        name: name.rsplit(':').next().unwrap_or(name),
        from: [usize::MAX; 4],
        ..Element::default()
    };
    let mut i = 0;
    while let Some(q) = tag[i..].find(['"', '\'']) {
        let quote = &tag[i + q..=i + q];
        let from = i + q + 1;
        let to = tag[from..].find(quote).map_or(tag.len(), |n| from + n);
        let own = &tag[from..to];
        let place = from + at.start..to + at.start;
        let name = name_before(&tag[..i + q]);
        i = (to + 1).min(tag.len());
        // Names of names, which may stand for something else in here only.
        if name.starts_with("xmlns") {
            continue;
        }
        let value = plain(own)?;
        // Where a part of the value is in the file is known if they are the
        // same. All of it goes if not.
        let is_same = matches!(value, Cow::Borrowed(_));
        match name {
            "id" => e.id = value,
            "class" => e.class = value,
            "href" | "xlink:href" => {
                if value.trim_start().starts_with('#') {
                    let kind = if e.name == "use" {
                        Kind::Again
                    } else {
                        Kind::Own
                    };
                    e.ways.push(Way {
                        at: Some(place),
                        name: name_of(&value).to_string().into(),
                        kind,
                    });
                }
            }
            "style" => {
                let whole = without_notes(&value);
                let is_same = is_same && whole.len() == own.len();
                let mut at = 0;
                for part in whole.split(';') {
                    let (name, value) = part.split_once(':').unwrap_or((part, ""));
                    let kind = kind_of(name.trim(), &mut e.from);
                    let from = at + part.len() - value.len();
                    named(value, |r| {
                        let own = place.start + from + r.start..place.start + from + r.end;
                        e.ways.push(Way {
                            at: Some(if is_same { own } else { place.clone() }),
                            name: name_of(&value[r]).to_string().into(),
                            kind,
                        });
                    });
                    at += part.len() + 1;
                }
            }
            _ => {
                let kind = kind_of(name, &mut e.from);
                named(&value, |r| {
                    let own = place.start + r.start..place.start + r.end;
                    e.ways.push(Way {
                        at: Some(if is_same { own } else { place.clone() }),
                        name: name_of(&value[r]).to_string().into(),
                        kind,
                    });
                });
            }
        }
    }
    Some(e)
}
fn kind_of(name: &str, from: &mut [usize; 4]) -> Kind {
    let k = match name {
        "fill" => 0,
        "stroke" => 1,
        _ if name.starts_with("marker") => 2,
        _ => return Kind::Own,
    };
    from[k] = 0;
    Kind::Down(k)
}
/// A text without the numbers and names that stand for letters. `None` if it
/// has one that only the file knows, as it could be anything.
fn plain(text: &str) -> Option<Cow<'_, str>> {
    if !text.contains('&') {
        return Some(text.into());
    }
    let mut parts = text.split('&');
    let mut out = parts.next()?.to_string();
    for part in parts {
        let (name, rest) = part.split_once(';')?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = name.strip_prefix('#')?;
                let number = match number.strip_prefix('x') {
                    Some(n) => u32::from_str_radix(n, 16),
                    None => number.parse(),
                };
                char::from_u32(number.ok()?)?
            }
        });
        out.push_str(rest);
    }
    Some(out.into())
}
/// Styles without what is written for people.
fn without_notes(css: &str) -> String {
    let mut parts = css.split("/*");
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        out.push_str(part.split_once("*/").map_or("", |p| p.1));
    }
    out
}
/// Where the names are that stand in a `url()`.
fn named(all: &str, mut f: impl FnMut(Range<usize>)) {
    let mut at = 0;
    while let Some(i) = all[at..].find("url(") {
        at += i + 4;
        let end = all[at..].find(')').map_or(all.len(), |i| at + i);
        if all[at..end].contains('#') {
            f(at..end);
        }
        at = end;
    }
}
fn name_of(way: &str) -> &str {
    let name = way.trim().trim_matches(['"', '\'']).trim();
    name.trim_start_matches('#')
}

/// The names that style sheets give to elements, by the last part of their
/// selectors: a class, an id, or the name of the element.
fn styled(styles: &[String]) -> HashMap<&str, Vec<&str>> {
    let mut found: HashMap<&str, Vec<&str>> = HashMap::new();
    for rule in styles.iter().flat_map(|s| s.split('}')) {
        let Some((to, body)) = rule.rsplit_once('{') else {
            continue;
        };
        let mut names = Vec::new();
        named(body, |r| names.push(name_of(&body[r])));
        if names.is_empty() {
            continue;
        }
        for one in to.split(',') {
            let last = one.split([' ', '>', '+', '~', '\n', '\t', '\r', '\x0c']);
            let last = last.filter(|s| !s.is_empty()).last().unwrap_or("");
            // The last class of several is enough to find them all.
            let from = last.rfind(['.', '#']).unwrap_or(0);
            let end = last[from..].find(':').map_or(last.len(), |i| from + i);
            // One that is not understood may mean any element.
            let is_plain = from < end && !one.contains(['[', '(', '|', '\\']);
            let key = if is_plain { &last[from..end] } else { "*" };
            found.entry(key).or_default().extend(&names);
        }
    }
    found
}
fn by_style<'a>(e: &Element, styled: &HashMap<&'a str, Vec<&'a str>>) -> Vec<&'a str> {
    if styled.is_empty() {
        return Vec::new();
    }
    let classes = e.class.split_ascii_whitespace().map(|c| format!(".{c}"));
    let keys = classes.chain([format!("#{}", e.id), e.name.to_string(), "*".into()]);
    let mut names: Vec<_> = keys
        .filter_map(|k| styled.get(&k[..]))
        .flatten()
        .copied()
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// What the way to another element is on, while all of them are gone through.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Not,
    Now,
    Done(Sum),
}
#[derive(Clone, Copy, PartialEq)]
struct Sum {
    steps: usize,
    all: usize,
    work: usize,
}
const ONE: Sum = Sum {
    steps: 0,
    all: 1,
    work: 1,
};
/// The ways that close a ring.
fn rings(elements: &[Element], ids: &HashMap<&str, [usize; 2]>) -> Option<Vec<Range<usize>>> {
    let count = elements.len();
    // The elements are in the order of the file, so what is inside of one
    // comes right after it.
    let mut ends: Vec<usize> = (1..=count).collect();
    for i in (0..count).rev() {
        if let Some(e) = ends.get(elements[i].parent).copied() {
            ends[elements[i].parent] = e.max(ends[i]);
        }
    }
    // Where each one leads: to those inside of it, and to those it names.
    let ways = |i: usize| {
        let e = &elements[i];
        let mut to = Vec::new();
        let mut add = |w: &Way| {
            let [first, last] = ids.get(w.name.trim()).copied().unwrap_or([count; 2]);
            for n in [first, last].into_iter().filter(|n| *n < count) {
                let again = w.kind == Kind::Again;
                to.push((n, w.at.clone(), again));
                if first == last {
                    break;
                }
            }
        };
        e.ways.iter().for_each(&mut add);
        // What is painted has the filling of whatever it is in, and that may
        // be a picture it is a part of itself.
        let is_shape = ends[i] == i + 1 || matches!(e.name, "text" | "tspan" | "textPath");
        for (k, from) in e.from.iter().enumerate() {
            let above = elements.get(*from).filter(|_| is_shape && *from != i);
            let own = above.into_iter().flat_map(|e| &e.ways);
            own.filter(|w| w.kind == Kind::Down(k)).for_each(&mut add);
        }
        let mut child = i + 1;
        while child < ends[i] {
            to.push((child, None, true));
            child = ends[child];
        }
        to
    };
    let mut gone = Vec::new();
    let mut seen = vec![Seen::Not; count];
    for first in 0..count {
        if seen[first] != Seen::Not {
            continue;
        }
        seen[first] = Seen::Now;
        let mut path = vec![(first, ways(first), ONE)];
        while let Some((i, to, sum)) = path.last_mut() {
            let Some((next, way, again)) = to.pop() else {
                sum.steps += 1;
                seen[*i] = Seen::Done(*sum);
                path.pop();
                continue;
            };
            match seen[next] {
                Seen::Done(own) => {
                    sum.steps = sum.steps.max(own.steps);
                    sum.all += if again { own.all } else { 0 };
                    sum.work += own.work;
                    if sum.steps > STEPS || sum.all > ALL || sum.work > WORK {
                        return None;
                    }
                }
                // One that a style sheet names can not be left out alone.
                Seen::Now => gone.push(way?),
                Seen::Not => {
                    to.push((next, way, again));
                    seen[next] = Seen::Now;
                    path.push((next, ways(next), ONE));
                    if path.len() > STEPS {
                        return None;
                    }
                }
            }
        }
    }
    Some(gone)
}

#[cfg(test)]
mod tests {
    use super::{shallow, DEEP};

    fn around(n: usize, name: &str, inside: &str) -> String {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        format!("<svg>{}{inside}{}</svg>", open.repeat(n), close.repeat(n))
    }
    #[test]
    fn what_is_too_deep_is_left_out_and_the_rest_stays() {
        let deep = around(9000, "g", "<path d='M0 0h9'/>") + "<b/>";
        let left = shallow(&deep).unwrap();
        assert_eq!(left, format!("{}<b/>", around(DEEP - 1, "g", "")));
        let some = around(60, "g", "<path d='M0 0h9'/>");
        assert_eq!(shallow(&some).unwrap(), some);
        // One that never ends is cut where it gets too deep.
        let open = "<g>".repeat(9000);
        assert_eq!(shallow(&open).unwrap(), "<g>".repeat(DEEP));
    }
    #[test]
    fn a_way_that_leads_back_to_where_it_began_is_left_out() {
        for (from, to) in [
            (
                "<clipPath id='a'><g clip-path='url(#b)'/></clipPath>\
                 <mask id='b' mask='url(#c)'/><pattern id='c'><i fill='url(#a)'/></pattern>",
                "<clipPath id='a'><g clip-path='url(#b)'/></clipPath>\
                 <mask id='b' mask='url(#c)'/><pattern id='c'><i fill='url()'/></pattern>",
            ),
            (
                "<g id='a'><use xlink:href='#a'/></g>",
                "<g id='a'><use xlink:href=''/></g>",
            ),
            (
                "<mask id='a' style='x:y; mask : url(&quot;#b&quot;);'/>\
                 <mask id='b' style='x:y; mask : url(\"#a\"); z:0'/>",
                "<mask id='a' style='x:y; mask : url(&quot;#b&quot;);'/>\
                 <mask id='b' style='x:y; mask : url(); z:0'/>",
            ),
            (
                "<g id='&#97;' mask='&#x75;rl(#a)'/>",
                "<g id='&#97;' mask=''/>",
            ),
            (
                "<filter id='a'><feImage href='#b'/></filter><g id='b' filter='url(#a)'/>",
                "<filter id='a'><feImage href='#b'/></filter><g id='b' filter='url()'/>",
            ),
            (
                "<linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/>",
                "<linearGradient id='a' href='#b'/><linearGradient id='b' href=''/>",
            ),
            // The last of two with one name is meant.
            (
                "<mask id='a'/><mask id='a'><g mask='url(#a)'/></mask>",
                "<mask id='a'/><mask id='a'><g mask='url()'/></mask>",
            ),
            // The path has the filling of what it is in.
            (
                "<g fill='url(#a)'><pattern id='a'><path/></pattern></g>",
                "<g fill='url()'><pattern id='a'><path/></pattern></g>",
            ),
        ] {
            assert_eq!(shallow(from).unwrap(), to);
        }
        let own = "<g fill='url(#a)'><pattern id='a'><path fill='red'/></pattern><b/></g>";
        assert_eq!(shallow(own).unwrap(), own);
    }
    #[test]
    fn a_style_sheet_that_makes_a_ring_leaves_nothing() {
        let by_style = "<style>@media all{.x, g .y/* */{clip-path:url(#a)}}</style>\
                        <clipPath id='a'><p class='y'/></clipPath>";
        assert_eq!(shallow(by_style), None);
        let by_style = by_style.replace("'y'", "'z'");
        assert_eq!(shallow(&by_style).unwrap(), by_style);
    }
    #[test]
    fn a_drawing_of_a_few_letters_does_not_become_a_million_elements() {
        let mut svg = String::from("<svg><g id='a0'><p/><p/></g>");
        for i in 1..40 {
            let to = i - 1;
            svg += &format!("<g id='a{i}'><use href='#a{to}'/><use href='#a{to}'/></g>");
        }
        assert_eq!(shallow(&svg), None);
        let mut svg = String::new();
        for i in 1..40 {
            let to = i - 1;
            svg +=
                &format!("<mask id='a{i}'><g mask='url(#a{to})'/><g mask='url(#a{to})'/></mask>");
        }
        assert_eq!(shallow(&svg), None);
        let mut svg = String::from("<svg>");
        for i in 0..9000 {
            svg += &format!("<mask id='a{i}' mask='url(#a{})'/>", i + 1);
        }
        assert_eq!(shallow(&svg), None);
        assert_eq!(
            shallow("<!DOCTYPE x [<!ENTITY a '<g><g>'>]><svg>&a;</svg>"),
            None
        );
        assert_eq!(
            shallow("<!DOCTYPE x [<!ENTITY a 'b'>]><svg><g id='&a;'/></svg>"),
            None
        );
        let usual = "<!DOCTYPE x [<!ENTITY a 'http://a/b'>]><svg xmlns='&a;'><g/></svg>";
        assert_eq!(shallow(usual).unwrap(), usual);
        // Many that use the same one are what drawings are made of.
        let many = format!(
            "<g id='a'/>{}",
            "<use href='#a' fill='url(#a)'/>".repeat(20_000)
        );
        assert_eq!(shallow(&many).unwrap(), many);
    }
}
