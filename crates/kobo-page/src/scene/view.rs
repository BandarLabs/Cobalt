//! The part of a drawing that an address means by what stands behind its `#`:
//! a `view` in it, a view that is written out in the address, or one of several
//! pictures of which the drawing's own styles show the one that is meant.
//!
//! The painter knows nothing of addresses, so the drawing is written anew.

/// Where the attributes of a tag stand: each with its name, the place of its
/// value and that of all of it. `from` is behind the name of the tag.
fn attributes(t: &str, from: usize) -> Vec<(&str, [usize; 2], [usize; 2])> {
    let b = t.as_bytes();
    let mut all = Vec::new();
    let mut i = from;
    loop {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let start = i;
        while b
            .get(i)
            .is_some_and(|c| !c.is_ascii_whitespace() && !b"=>/".contains(c))
        {
            i += 1;
        }
        let name = &t[start..i];
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if name.is_empty() || b.get(i) != Some(&b'=') {
            return all;
        }
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let Some(&quote) = b.get(i).filter(|c| b"\"'".contains(c)) else {
            return all;
        };
        let value = i + 1;
        let Some(n) = b[value..].iter().position(|&c| c == quote) else {
            return all;
        };
        i = value + n + 1;
        all.push((name, [value, value + n], [start, i]));
    }
}
/// The tags of a name, by where that name ends.
fn tags<'t>(t: &'t str, name: &'t str) -> impl Iterator<Item = usize> + 't {
    let all = t.match_indices('<').map(|m| m.0 + 1);
    all.filter_map(move |i| {
        let rest = t[i..].strip_prefix(name)?;
        let ends = rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/');
        ends.then_some(i + name.len())
    })
}
const FRAME: [&str; 2] = ["viewBox", "preserveAspectRatio"];

/// The drawing as it is seen through this part of an address. `None` when that
/// changes nothing.
pub fn through(svg: &str, part: &str) -> Option<String> {
    let part = crate::url::percent_decode(part.as_bytes());
    let part = String::from_utf8(part).ok().filter(|p| !p.is_empty())?;
    let mut frame: [Option<String>; 2] = [None, None];
    if let Some(all) = part.strip_prefix("svgView(") {
        for (f, name) in frame.iter_mut().zip(FRAME) {
            let value = all.split_once(name).and_then(|x| x.1.strip_prefix('('));
            let value = value.and_then(|v| v.split_once(')'));
            *f = value.map(|v| v.0.replace(',', " "));
        }
    } else {
        let is_it = |i: &usize| {
            let all = attributes(svg, *i);
            all.iter()
                .any(|a| a.0 == "id" && svg[a.1[0]..a.1[1]] == part)
        };
        if let Some(i) = tags(svg, "view").find(is_it) {
            for a in attributes(svg, i) {
                if let Some(at) = FRAME.iter().position(|f| *f == a.0) {
                    frame[at] = Some(svg[a.1[0]..a.1[1]].to_string());
                }
            }
        }
    }
    let is_plain = |v: &String| !v.contains(['"', '<', '&']);
    let mut frame = frame.map(|f| f.filter(is_plain));
    if frame.iter().all(Option::is_none) {
        // Names that would need another way of writing are left alone.
        let is_name = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
        let fits = part.chars().all(is_name) && part.starts_with(|c: char| !c.is_ascii_digit());
        let has = fits && svg.contains(":target");
        return has.then(|| svg.replace(":target", &format!("#{part}")));
    }
    let root = tags(svg, "svg").next()?;
    let mut out = svg[..root].to_string();
    let mut rest = root;
    for a in attributes(svg, root) {
        if let Some(at) = FRAME.iter().position(|f| *f == a.0) {
            if let Some(v) = frame[at].take() {
                out.push_str(&svg[rest..a.1[0]]);
                // What was there may stand in the other kind of quotes.
                out.push_str(&v.replace('\'', ""));
                rest = a.1[1];
            }
        }
    }
    let end = attributes(svg, root).last().map_or(root, |a| a.2[1]);
    out.push_str(&svg[rest..end]);
    for (name, v) in FRAME.iter().zip(frame) {
        if let Some(v) = v {
            out.push_str(&format!(" {name}=\"{v}\""));
        }
    }
    out.push_str(&svg[end..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::through;

    const TWO: &str = "<svg width='9' viewBox='0 0 9 9'><view id=\"b\" viewBox=\"4 0 4 4\"/>\
         <style>g{display:none}g:target{display:inline}</style><g id='a'/></svg>";

    #[test]
    fn an_address_may_mean_a_part_of_a_drawing() {
        let all = [
            ("b", "<svg width='9' viewBox='4 0 4 4'>"),
            (
                "svgView(viewBox(1,2,3,4))",
                "<svg width='9' viewBox='1 2 3 4'>",
            ),
            (
                "svgView(preserveAspectRatio(none))",
                "<svg width='9' viewBox='0 0 9 9' preserveAspectRatio=\"none\">",
            ),
        ];
        for (part, begins) in all {
            let seen = through(TWO, part).expect("another view");
            assert!(seen.starts_with(begins), "{seen}");
        }
        assert!(through(TWO, "a").is_some_and(|t| t.contains("g#a{display:inline}")));
        assert!(through("<svg><g id='a'/></svg>", "a").is_none());
        assert!(through(TWO, "").is_none());
    }
}
