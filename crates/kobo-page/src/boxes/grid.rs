//! The tracks, lines and areas of a grid, from the text of their styles.

use crate::css::value::{tokens, Cur};
use kobo_dom::token::Token;
use kobo_flow::style::*;
use kobo_flow::Len;

/// Lines and spans beyond this are drawn in: nobody can see that far, and a
/// page must not be able to ask for more memory than there is.
const FAR: f64 = 10_000.0;

type Read<'a> = &'a mut dyn FnMut(&str) -> Len;

fn ident(s: &str) -> Ident {
    Ident::from(s)
}
/// Splits a list of tracks into its words, functions and `[names]` whole.
fn words(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut deep, mut start) = (0, None);
    for (i, c) in t.char_indices() {
        match c {
            '(' | '[' => {
                if start.is_none() {
                    start = Some(i);
                }
                deep += 1;
            }
            ')' | ']' => deep -= 1,
            c if c.is_whitespace() && deep <= 0 => {
                if let Some(s) = start.take() {
                    out.push(&t[s..i]);
                }
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(i);
        }
    }
    out.extend(start.map(|s| &t[s..]));
    out
}
fn inside<'a>(w: &'a str, name: &str) -> Option<&'a str> {
    w.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}
fn track(w: &str, read: Read) -> Track {
    if let Some(a) = inside(w, "minmax") {
        let parts = crate::css::decl::commas(a);
        let first = parts.first().map_or("auto", |s| s.trim());
        let last = parts.get(1).map_or("auto", |s| s.trim());
        let least = match first.ends_with("fr") {
            true => Len::Auto,
            false => read(first),
        };
        return Track {
            least,
            most: track(last, read).most,
        };
    }
    if let Some(a) = inside(w, "fit-content") {
        return Track {
            least: Len::Auto,
            most: Most::Fit(read(a)),
        };
    }
    if let Some(n) = w.strip_suffix("fr").and_then(|n| n.parse::<f32>().ok()) {
        return Track {
            least: Len::Auto,
            most: Most::Part(n.clamp(0.0, 1e6)),
        };
    }
    let l = read(w);
    Track {
        least: l,
        most: Most::Is(l),
    }
}
fn names(w: &str) -> Option<Vec<Ident>> {
    let w = w.strip_prefix('[')?.strip_suffix(']')?;
    Some(w.split_whitespace().map(ident).collect())
}

/// `grid-template-columns` and `-rows`: the tracks, and the names of the lines
/// between them.
pub fn template(t: &str, read: Read) -> Template {
    let mut out = Template::default();
    if t == "none" {
        return out;
    }
    if let Some(t) = t.strip_prefix("subgrid") {
        follow(t, &mut out);
        return out;
    }
    let mut now = List::default();
    for w in words(t) {
        if now.tracks.len() as f64 >= FAR {
            break;
        }
        let Some(a) = inside(w, "repeat") else {
            put(&mut now, w, read);
            continue;
        };
        let (count, inner) = a.split_once(',').unwrap_or((a, ""));
        let mut list = List::default();
        for w in words(inner) {
            put(&mut list, w, read);
        }
        if list.tracks.is_empty() {
            continue;
        }
        match count.trim() {
            n @ ("auto-fill" | "auto-fit") => {
                out.before = std::mem::take(&mut now);
                out.again = Some(Again {
                    list,
                    fits: n == "auto-fit",
                });
            }
            n => {
                let most = FAR / list.tracks.len() as f64;
                let n = n.parse::<f64>().unwrap_or(1.0).min(most).max(1.0);
                for _ in 0..n as usize {
                    now.join(&list);
                }
            }
        }
    }
    match out.again {
        Some(_) => out.after = now,
        None => out.before = now,
    }
    out
}
/// A track, or names for the line that is the last one so far.
fn put(list: &mut List, w: &str, read: Read) {
    match names(w) {
        Some(n) => list
            .names
            .last_mut()
            .into_iter()
            .for_each(|l| l.extend(n.clone())),
        None => {
            list.tracks.push(track(w, read));
            list.names.push(Vec::new());
        }
    }
}
/// The names after `subgrid`, a list for each line.
fn follow(t: &str, out: &mut Template) {
    out.follows = true;
    let mut now: Vec<Vec<Ident>> = Vec::new();
    for w in words(t) {
        if let Some(n) = names(w) {
            now.push(n);
        } else if let Some(a) = inside(w, "repeat") {
            let (count, inner) = a.split_once(',').unwrap_or((a, ""));
            let each: Vec<Vec<Ident>> = words(inner).into_iter().filter_map(names).collect();
            if count.trim() == "auto-fill" {
                out.before.names = std::mem::take(&mut now);
                out.again = Some(Again {
                    list: List {
                        tracks: Vec::new(),
                        names: each,
                    },
                    fits: false,
                });
                continue;
            }
            let n = count.trim().parse::<f64>().unwrap_or(1.0).clamp(1.0, FAR);
            for _ in 0..n as usize {
                now.extend(each.iter().cloned());
            }
        }
        now.truncate(FAR as usize);
    }
    match out.again {
        Some(_) => out.after.names = now,
        None => out.before.names = now,
    }
}
/// `grid-auto-rows` and `-columns`.
pub fn list(t: &str, read: Read) -> Vec<Track> {
    if t == "auto" {
        return Vec::new();
    }
    words(t).into_iter().map(|w| track(w, read)).collect()
}
/// `grid-template-areas`. Cells without a name count too: where they are more
/// than those with one, an area that is called `.` says how many there are.
pub fn areas(t: &str) -> Vec<Area> {
    let mut out: Vec<Area> = Vec::new();
    let (mut row, mut wide) = (0, 0);
    for tok in tokens(t) {
        let Token::Str(s) = &tok.t else {
            continue;
        };
        for (i, name) in s.split_whitespace().enumerate() {
            if i as f64 >= FAR {
                break;
            }
            let i = i as u16;
            wide = wide.max(i + 1);
            if name.starts_with('.') {
                continue;
            }
            match out.iter_mut().find(|a| *a.name == *name) {
                Some(a) => {
                    a.rows[1] = a.rows[1].max(row + 1);
                    a.columns[1] = a.columns[1].max(i + 1);
                }
                None => out.push(Area {
                    name: ident(name),
                    rows: [row, row + 1],
                    columns: [i, i + 1],
                }),
            }
        }
        row += 1;
        if f64::from(row) >= FAR {
            break;
        }
    }
    let has = |f: fn(&Area) -> u16, n: u16| out.iter().any(|a| f(a) == n);
    if !has(|a| a.rows[1], row) || !has(|a| a.columns[1], wide) {
        out.push(Area {
            name: ident("."),
            rows: [0, row],
            columns: [0, wide],
        });
    }
    out
}
/// `grid-row-start` and its like.
pub fn place(t: &str) -> Spot {
    let toks = tokens(t);
    let mut cur = Cur::new(&toks);
    let (mut span, mut number, mut name) = (false, None, None);
    while let Some(t) = cur.next() {
        match t {
            Token::Number(n) => number = Some(n.value.clamp(-FAR, FAR)),
            Token::Ident(w) if w.eq_ignore_ascii_case("span") => span = true,
            Token::Ident(w) if w.eq_ignore_ascii_case("auto") => {}
            Token::Ident(w) => name = Some(ident(w)),
            _ => {}
        }
    }
    match (span, number, name) {
        (true, n, None) => Spot::Span(n.unwrap_or(1.0).max(1.0) as u16),
        (true, n, Some(w)) => Spot::SpanTo(w, n.unwrap_or(1.0).max(1.0) as u16),
        (false, n, Some(w)) => Spot::Named(w, n.map(|n| n as i32)),
        (false, Some(n), None) if n != 0.0 => Spot::Line(n as i32),
        _ => Spot::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Len {
        match t.strip_suffix("px").and_then(|n| n.parse().ok()) {
            Some(n) => Len::Px(n),
            None => Len::Auto,
        }
    }
    #[test]
    fn a_template_keeps_its_names_between_its_tracks() {
        let t = "[a] 10px repeat(2, 1fr [b]) [c d] minmax(10px, auto)";
        let t = template(t, &mut read);
        assert!(t.again.is_none() && t.after.tracks.is_empty());
        assert_eq!(t.before.tracks.len(), 4);
        let counts: Vec<usize> = t.before.names.iter().map(Vec::len).collect();
        assert_eq!(counts, [1, 0, 1, 3, 0]);
    }
    #[test]
    fn tracks_that_come_as_often_as_there_is_room_stand_between_the_others() {
        let t = template("[a] 10px repeat(auto-fit, [b] 20px) 1fr [c]", &mut read);
        let again = t.again.expect("some come again");
        assert!(again.fits);
        assert_eq!((again.list.tracks.len(), again.list.names.len()), (1, 2));
        assert_eq!((t.before.tracks.len(), t.after.tracks.len()), (1, 1));
        assert_eq!(t.after.names[1].len(), 1);
    }
    #[test]
    fn a_grid_within_a_grid_may_name_its_lines() {
        let t = template("subgrid [a] repeat(2, [b] [c d]) [e]", &mut read);
        assert!(t.follows);
        let counts: Vec<usize> = t.before.names.iter().map(Vec::len).collect();
        assert_eq!(counts, [1, 1, 2, 1, 2, 1]);
    }
    #[test]
    fn an_area_goes_from_its_first_cell_to_its_last() {
        let a = areas("\"a a .\" \"b b c\" \"b b c\"");
        assert_eq!(a.len(), 3);
        // Cells at the edge that have no name are there all the same.
        let a = areas("\"a .\"");
        assert_eq!((a.len(), a[1].columns), (2, [0, 2]));
        assert_eq!(a[1].rows, [1, 3]);
        assert_eq!(a[1].columns, [0, 2]);
    }
}
