//! `srcset`, `sizes` and the choice between a `picture`'s sources.

use crate::css::compute::pixels;
use crate::css::grammar::resolve_one;
use crate::css::media::{self, Screen};
use crate::css::value::{tokens, Calc, Cur, Env};
use kobo_dom::token::{Tok, Token};
use kobo_dom::{local_name, Dom, LocalName, NodeId, Text};

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    url: String,
    /// `2x`
    density: Option<f64>,
    /// `200w`
    width: Option<f64>,
}
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r')
}
fn parse(s: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c| is_space(c) || c == ',');
        if rest.is_empty() {
            return out;
        }
        let end = rest.find(is_space).unwrap_or(rest.len());
        let mut url = &rest[..end];
        rest = &rest[end..];
        let mut words = Vec::new();
        if url.ends_with(',') {
            url = url.trim_end_matches(',');
        } else {
            let mut word = String::new();
            let mut deep = false;
            let mut used = rest.len();
            for (i, c) in rest.char_indices() {
                match c {
                    ',' if !deep => {
                        used = i + 1;
                        break;
                    }
                    '(' => deep = true,
                    ')' => deep = false,
                    c if is_space(c) && !deep => {
                        if !word.is_empty() {
                            words.push(std::mem::take(&mut word));
                        }
                        continue;
                    }
                    _ => {}
                }
                word.push(c);
            }
            if !word.is_empty() {
                words.push(word);
            }
            rest = &rest[used..];
        }
        if let Some(c) = described(url, &words) {
            out.push(c);
        }
    }
}
fn described(url: &str, words: &[String]) -> Option<Candidate> {
    let mut c = Candidate {
        url: url.into(),
        density: None,
        width: None,
    };
    let mut height = false;
    for w in words {
        let kind = w.chars().last()?;
        let number = &w[..w.len() - kind.len_utf8()];
        let whole = || {
            let good = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
            good.then(|| number.parse::<f64>().ok()).flatten()
        };
        match kind {
            'w' if c.width.is_none() && c.density.is_none() => {
                c.width = Some(whole().filter(|&x| x > 0.0)?);
            }
            'x' if c.width.is_none() && c.density.is_none() && !height => {
                let x = crate::number::valid_real(&Text::from(number))?;
                c.density = Some(Some(x).filter(|&x| x >= 0.0)?);
            }
            'h' if !height && c.density.is_none() => {
                whole().filter(|&x| x > 0.0)?;
                height = true;
            }
            _ => return None,
        }
    }
    (!height || c.width.is_some()).then_some(c)
}

// ---- `sizes` and `media` ----

/// Whether a list of media queries fits this screen. An empty one always does.
pub fn media_fits(s: &str, room: &Screen) -> bool {
    media::matches(&media::parse(s), room, &|_| None)
}
/// Where the last thing of a list of tokens begins: a word, or a bracket with
/// what is in it.
fn last_thing(toks: &[Tok]) -> usize {
    let mut open = Vec::new();
    let mut from = 0;
    for (i, t) in toks.iter().enumerate() {
        if open.is_empty() {
            from = i;
        }
        if t.t.closer().is_some() {
            open.push(i);
        } else if matches!(t.t, Token::Close(_)) {
            open.pop();
        }
    }
    from
}
fn length(toks: &[Tok], env: &Env) -> Option<f64> {
    let mut cur = Cur::new(toks);
    if let Some(Token::Number(n)) = cur.peek() {
        return (toks.len() == 1 && n.value == 0.0).then_some(0.0);
    }
    let math = cur.function().is_some();
    // What divides by nothing is no length, however a style would round it.
    if let Some((c, _)) = Calc::read(&mut Cur::new(toks), None).filter(|_| math) {
        if matches!(c.resolve(env), Calc::Num(n, _) if n.is_nan() || n == f64::NEG_INFINITY) {
            return None;
        }
    }
    let text = resolve_one(&mut cur, env, None).filter(|_| cur.done())?;
    let x = pixels(&text)?;
    // Arithmetic that comes out below the range ends at its edge.
    if math {
        Some(x.max(0.0))
    } else {
        Some(x).filter(|&x| x >= 0.0)
    }
}
fn trimmed<'t, 'a>(mut toks: &'t [Tok<'a>]) -> &'t [Tok<'a>] {
    while toks.first().is_some_and(|t| t.t == Token::White) {
        toks = &toks[1..];
    }
    while toks.last().is_some_and(|t| t.t == Token::White) {
        toks = &toks[..toks.len() - 1];
    }
    toks
}
/// How wide the image will be shown, by the `sizes` attribute. `auto` is what
/// is known of that already, for an image that may ask.
fn source_size(sizes: &str, auto: Option<f64>, room: &Screen) -> f64 {
    let toks = tokens(sizes);
    let env = room.env();
    let mut open = 0;
    let parts = toks.split(|t| {
        match &t.t {
            Token::Close(_) if open > 0 => open -= 1,
            t if t.closer().is_some() => open += 1,
            _ => {}
        }
        open == 0 && t.t == Token::Comma
    });
    for part in parts {
        let part = trimmed(part);
        let cut = last_thing(part);
        let (query, size) = (trimmed(&part[..cut]), &part[cut..]);
        let size = match size {
            [t] if t.t.is_ident("auto") => auto,
            _ => length(size, &env),
        };
        let Some(x) = size else { continue };
        let holds = |q| media::matches(&[q], room, &|_| None);
        if query.is_empty() || media::condition_alone(query).is_some_and(holds) {
            return x;
        }
    }
    room.width
}

/// The address to load and the density it is made for.
pub type Chosen = (String, f64);

/// Of several files the one with just enough pixels, or one with more of them
/// that is there already, which costs nothing.
fn choose(
    mut all: Vec<Chosen>,
    room: &Screen,
    is_there: Option<&dyn Fn(&str) -> bool>,
) -> Option<Chosen> {
    // Of several for the same density only the first counts, even if another is
    // there already.
    let mut known = std::collections::HashSet::new();
    all.retain(|c| known.insert(c.1.to_bits()));
    let best = just_enough(&all, room)?;
    let Some(is_there) = is_there.filter(|_| all.len() > 1) else {
        return Some(best);
    };
    if best.1 < room.scale || is_there(&best.0) {
        return Some(best);
    }
    all.retain(|c| c.1 > best.1 && is_there(&c.0));
    Some(just_enough(&all, room).unwrap_or(best))
}
fn just_enough(all: &[Chosen], room: &Screen) -> Option<Chosen> {
    let mut best: Option<&Chosen> = None;
    for c in all {
        let better = match &best {
            None => true,
            // Just enough pixels, and if there are not enough then the most.
            Some(b) if b.1 < room.scale => c.1 > b.1,
            Some(b) => c.1 >= room.scale && c.1 < b.1,
        };
        if better {
            best = Some(c);
        }
    }
    best.cloned()
}
/// A kind of file without its settings.
fn kind_of(t: &str) -> String {
    let t = t.split(';').next().unwrap_or("").trim();
    t.to_ascii_lowercase()
}
/// The kind that takes the reader three times as long as a photo of the usual
/// kind. It is read, but only where a page has nothing else.
fn is_slow(t: &str) -> bool {
    kind_of(t) == "image/avif"
}
/// The same for one that has only its address to tell.
fn is_slow_name(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    let end = path.len().checked_sub(5).and_then(|at| path.get(at..));
    end.is_some_and(|end| end.eq_ignore_ascii_case(".avif"))
}
pub fn known_type(t: &str) -> bool {
    let t = kind_of(t);
    t.is_empty()
        || matches!(
            &*t,
            "image/png"
                | "image/jpeg"
                | "image/jpg"
                | "image/gif"
                | "image/webp"
                | "image/svg+xml"
                | "image/bmp"
                | "image/x-icon"
                | "image/vnd.microsoft.icon"
                | "image/apng"
        )
}
/// What an address holds itself is mostly a stand-in, until a script or a
/// source has the picture.
fn is_real(address: &str) -> bool {
    !address.trim_start().starts_with("data:")
}
/// What an `img` should show, looking at the sources of a `picture` first.
///
/// `drawn` is how wide it was drawn last, if anybody knows, and `is_there`
/// whether the file at an address, as it is written, has come already.
pub fn select(
    dom: &Dom,
    img: NodeId,
    drawn: Option<f64>,
    room: &Screen,
    is_there: &dyn Fn(&str) -> bool,
) -> Option<Chosen> {
    pick(dom, img, drawn, room, Some(is_there)).1
}
/// Whether an image chooses between files, so that it may choose another one
/// where there is more or less room.
pub fn chooses(dom: &Dom, img: NodeId) -> bool {
    let picture = local_name!("picture");
    dom.has_attr(img, &LocalName::from("srcset"))
        || dom.parent(img).is_some_and(|p| dom.is_html(p, &picture))
}
/// Whether an image may be asked how wide it is drawn: one that waits its turn,
/// and says so in the first of its `sizes`.
pub fn asks_for_its_width(dom: &Dom, img: NodeId) -> bool {
    let has = |name: &str, fits: fn(&str) -> bool| {
        let t = dom.attr(img, &LocalName::from(name));
        t.is_some_and(|t| fits(&t.to_str()))
    };
    has("loading", |t| t.eq_ignore_ascii_case("lazy"))
        && has("sizes", |t| {
            let first = t.split(',').next().unwrap_or("");
            first.eq_ignore_ascii_case("auto")
        })
}
/// The element whose `width` and `height` tell how large an image is: a source
/// that it shows, if that has one of them.
pub fn measured_by(dom: &Dom, img: NodeId, room: &Screen) -> NodeId {
    let n = pick(dom, img, None, room, None).0;
    let sized = [local_name!("width"), local_name!("height")];
    match sized.iter().any(|a| dom.has_attr(n, a)) {
        true => n,
        false => img,
    }
}
/// The picture that a link means which names several, and `href` with them.
pub fn of_link(set: &str, sizes: &str, href: &str, room: &Screen) -> Option<String> {
    let href = (!href.is_empty()).then(|| href.to_string());
    let all = candidates([set, sizes], href, None, room);
    choose(all, room, None).map(|c| c.0)
}
/// The files of a `srcset` and its `sizes`, each with how many of its pixels
/// go into one of the page's, and `src` with them where it counts.
fn candidates(
    [set, sizes]: [&str; 2],
    src: Option<String>,
    auto: Option<f64>,
    room: &Screen,
) -> Vec<Chosen> {
    let all = parse(set);
    let by_width = all.iter().any(|c| c.width.is_some());
    let one = |c: &Candidate| c.width.is_none() && c.density.unwrap_or(1.0) == 1.0;
    let has_plain = by_width || all.iter().any(one);
    let size = if by_width {
        source_size(sizes, auto, room)
    } else {
        1.0
    };
    let mut out: Vec<Chosen> = all
        .into_iter()
        .map(|c| {
            let d = match (c.width, c.density) {
                (Some(w), _) => w / size,
                (None, d) => d.unwrap_or(1.0),
            };
            (c.url, d)
        })
        .collect();
    if let Some(s) = src.filter(|s| !s.is_empty()) {
        // Where the others are of the slow kind, it is taken before them.
        let is_quick = !is_slow_name(&s) && is_real(&s);
        if !has_plain || is_quick && out.iter().all(|c| is_slow_name(&c.0)) {
            out.push((s, 1.0));
        }
    }
    if out.iter().any(|c| !is_slow_name(&c.0) && is_real(&c.0)) {
        out.retain(|c| !is_slow_name(&c.0));
    }
    out
}
/// The element that says what to show, and what that is.
fn pick(
    dom: &Dom,
    img: NodeId,
    drawn: Option<f64>,
    room: &Screen,
    is_there: Option<&dyn Fn(&str) -> bool>,
) -> (NodeId, Option<Chosen>) {
    let attr = |n: NodeId, name: &str| dom.attr(n, &LocalName::from(name)).map(Text::to_str);
    let asks = asks_for_its_width(dom, img);
    // An image that waits its turn may be asked for its own width. Before there
    // is one, the attribute says what it is going to be.
    let auto = drawn
        .or_else(|| crate::number::integer(dom.attr(img, &local_name!("width"))?))
        .filter(|&x| asks && x >= 0.0);
    let from = |n: NodeId, src: Option<String>| {
        let (set, sizes) = (attr(n, "srcset"), attr(n, "sizes"));
        // A source that says nothing of sizes leaves that to the image.
        let sizes = sizes.or_else(|| (asks && n != img).then(|| attr(img, "sizes")).flatten());
        let sets = [set, sizes].map(Option::unwrap_or_default);
        candidates([&sets[0], &sets[1]], src, auto, room)
    };
    let picture = local_name!("picture");
    let parent = dom.parent(img).filter(|&p| dom.is_html(p, &picture));
    let mut slow = None;
    if let Some(p) = parent {
        for c in dom.child_elements(p).take_while(|&c| c != img) {
            if !dom.is_html(c, &local_name!("source")) || attr(c, "srcset").is_none() {
                continue;
            }
            let all = from(c, None);
            if all.is_empty()
                || attr(c, "media").is_some_and(|m| !media_fits(&m, room))
                || attr(c, "type").is_some_and(|t| !known_type(&t) && !is_slow(&t))
            {
                continue;
            }
            let is_slow = match attr(c, "type").filter(|t| !t.trim().is_empty()) {
                Some(t) => is_slow(&t),
                None => all.iter().all(|c| is_slow_name(&c.0)),
            };
            if is_slow {
                slow.get_or_insert((c, all));
                continue;
            }
            return (c, choose(all, room, is_there));
        }
    }
    let src = dom.attr(img, &local_name!("src")).map(Text::to_str);
    let own = choose(from(img, src), room, is_there);
    let has_own = own.as_ref().is_some_and(|c| is_real(&c.0));
    if let Some((c, all)) = slow.filter(|_| !has_own) {
        return (c, choose(all, room, is_there));
    }
    (img, own)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Screen = Screen {
        whole: false,
        device: (600.0, 800.0),
        width: 600.0,
        height: 800.0,
        scale: 1.0,
        dark: false,
        scripts: true,
        grey: 0,
        desk: false,
        moves: false,
        glides: false,
        letters: crate::css::value::Letters::USUAL,
    };

    #[test]
    fn an_address_may_have_commas_inside_but_not_at_its_end() {
        let all = parse("a,b 1x, c 2x,d, e 3q, f 1x 2x");
        let names: Vec<_> = all.iter().map(|c| &*c.url).collect();
        assert_eq!(names, ["a,b", "c", "d"]);
    }

    #[test]
    fn a_size_counts_only_when_its_condition_holds() {
        for (s, x) in [
            ("(min-width: 700px) 10px, 50vw", 300.0),
            ("(max-width: 700px) calc(1px + 2 * 3px), 1px", 7.0),
            ("not (min-width: 700px) 1px", 1.0),
            ("(min-width: 1px) and (max-width: 2px) 5px, 6px", 6.0),
            ("(0px < width <= 600px) 9px", 9.0),
            ("50%, -1px, 3", 600.0),
            ("0", 0.0),
            ("all 1px", 600.0),
            ("(min-width: 1px) min(3px, 200vw", 3.0),
            ("auto, 5px", 5.0),
        ] {
            assert_eq!(source_size(s, None, &ROOM), x, "{s}");
        }
    }

    #[test]
    fn the_smallest_picture_with_enough_pixels_is_taken() {
        let all = || vec![("a".into(), 0.5), ("b".into(), 3.0), ("c".into(), 1.5)];
        assert_eq!(choose(all(), &ROOM, None).unwrap().0, "c");
        let fine = Screen { scale: 4.0, ..ROOM };
        assert_eq!(choose(all(), &fine, None).unwrap().0, "b");
    }

    #[test]
    fn a_larger_picture_that_is_there_already_is_taken_before_one_that_is_not() {
        let all = || vec![("a".into(), 1.0), ("b".into(), 2.0), ("c".into(), 3.0)];
        let chosen = |there: &str| {
            let is_there = |u: &str| there.contains(u);
            choose(all(), &ROOM, Some(&is_there)).unwrap().0
        };
        assert_eq!(chosen(""), "a");
        assert_eq!(chosen("bc"), "b");
        assert_eq!(chosen("abc"), "a");
        // Of two for the same density the second is never taken.
        let twice = vec![("a".into(), 1.0), ("b".into(), 2.0), ("c".into(), 2.0)];
        let is_there = |u: &str| u == "c";
        assert_eq!(choose(twice, &ROOM, Some(&is_there)).unwrap().0, "a");
        // One with too few pixels is no better for being there.
        let fine = Screen { scale: 2.0, ..ROOM };
        let is_there = |u: &str| u == "a";
        assert_eq!(choose(all(), &fine, Some(&is_there)).unwrap().0, "b");
    }

    #[test]
    fn arithmetic_that_divides_by_nothing_is_no_size() {
        assert_eq!(source_size("calc(0px / 0)", None, &ROOM), 600.0);
        assert_eq!(source_size("calc(-1px / 0)", None, &ROOM), 600.0);
        assert!(source_size("calc(1px / 0)", None, &ROOM) > 600.0);
        assert_eq!(source_size("calc(-1px)", None, &ROOM), 0.0);
    }
}
