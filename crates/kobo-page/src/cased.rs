//! `text-transform`: the letters of a page as they are shown.
//!
//! Lines and copied text go by the same rules. What is laid out has to keep
//! every letter in its place, so there a letter whose other form is longer or
//! shorter is left as it is, and only copied text has the longer form.

use crate::boxes::look::Case;
use crate::page::page;
use kobo_dom::select::States;
use kobo_dom::{local_name, ns, Data, NodeId};
use kobo_js::Vm;
use std::borrow::Cow;

/// The languages whose letters change in a way of their own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tongue {
    #[default]
    Other,
    /// `ij` is one letter at the beginning of a word.
    Dutch,
    /// Capitals have no accents.
    Greek,
    /// There is an `i` with a dot and one without.
    Turkish,
}
impl Tongue {
    pub fn of(tag: &str) -> Tongue {
        let mut parts = tag.trim().split('-');
        let first = parts.next().unwrap_or_default();
        let is = |t: &str| first.eq_ignore_ascii_case(t);
        // Written in other letters than usual it has none of those that change.
        let script = parts.find(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_alphabetic()));
        let usual = if is("el") { "Grek" } else { "Latn" };
        if script.is_some_and(|s| !s.eq_ignore_ascii_case(usual)) {
            return Tongue::Other;
        }
        match () {
            () if is("nl") => Tongue::Dutch,
            () if is("el") => Tongue::Greek,
            () if is("tr") || is("az") => Tongue::Turkish,
            () => Tongue::Other,
        }
    }
}
/// What becomes of the letters of a text.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    pub case: Case,
    /// Small kana become as large as the others.
    pub kana: bool,
    pub tongue: Tongue,
    /// The text goes on within a word that began before it.
    pub inside: bool,
    /// Every letter keeps its place.
    pub keeps: bool,
}

/// How many nodes are looked at to find what is written before a text.
const MOST_BEFORE: usize = 64;
/// So many letters before a text tell whether it goes on within a word.
const TAIL: usize = 8;

/// The language a text of this element is written in, as far as letters go.
pub fn tongue(vm: &mut Vm, n: NodeId) -> Tongue {
    let p = page(vm);
    let dom = &p.dom;
    let own = |n: NodeId| {
        dom.attr_ns(n, &ns!(xml), &local_name!("lang"))
            .or_else(|| dom.attr(n, &local_name!("lang")))
            .map(|t| Tongue::of(&t.to_str()))
    };
    let mut way = std::iter::once(n).chain(dom.ancestors(n));
    way.find_map(own)
        .or_else(|| Some(Tongue::of(&p.language(dom, n)?.to_str())))
        .unwrap_or_default()
}
/// What becomes of the words that a control shows, which are no text of the
/// page.
pub fn of_control(vm: &mut Vm, n: NodeId) -> Change {
    let said = crate::css::value(vm, n, "text-transform");
    Change {
        case: Case::read(&said),
        kana: said.contains("full-size-kana"),
        tongue: tongue(vm, n),
        inside: false,
        keeps: true,
    }
}

/// Whether a text goes on within a word that began before it on the same line.
pub fn goes_on(vm: &mut Vm, n: NodeId) -> bool {
    let mut at = n;
    let mut down = false;
    for _ in 0..MOST_BEFORE {
        let dom = &page(vm).dom;
        // `at` is what was read already, or what is to be read now.
        if !down {
            if let Some(before) = dom.prev(at) {
                at = before;
            } else {
                let Some(up) = dom.parent_element(at) else {
                    return false;
                };
                if runs(vm, up) != Runs::On {
                    return false;
                }
                at = up;
                continue;
            }
        }
        down = false;
        let dom = &page(vm).dom;
        match &dom.node(at).data {
            Data::Text(t) | Data::CData(t) if !t.is_empty() => {
                return ends_inside(&t.slice(t.len().saturating_sub(TAIL), t.len()).to_str());
            }
            Data::Element(e) => {
                let stands = e.name.ns == ns!(html)
                    && matches!(
                        &*e.name.local,
                        "br" | "img" | "input" | "video" | "canvas" | "iframe" | "object"
                    );
                match runs(vm, at) {
                    Runs::Out => {}
                    Runs::On if stands => return false,
                    Runs::On => {
                        if let Some(last) = page(vm).dom.node(at).last {
                            (at, down) = (last, true);
                        }
                    }
                    Runs::Apart => return false,
                }
            }
            _ => {}
        }
    }
    false
}
#[derive(PartialEq)]
enum Runs {
    /// Its text goes on along the line around it.
    On,
    /// It takes no part in that line.
    Out,
    /// It ends the word before it.
    Apart,
}
fn runs(vm: &mut Vm, n: NodeId) -> Runs {
    let display = crate::css::value(vm, n, "display");
    let is_out = &*display == "none"
        || matches!(&*crate::css::value(vm, n, "position"), "absolute" | "fixed")
        || &*crate::css::value(vm, n, "float") != "none";
    match &*display {
        _ if is_out => Runs::Out,
        "inline" | "contents" => Runs::On,
        _ => Runs::Apart,
    }
}
/// Whether a word is still open after a text.
pub fn ends_inside(t: &str) -> bool {
    t.chars().fold(false, stays)
}
/// Whether a word goes on after this letter.
fn stays(inside: bool, c: char) -> bool {
    c.is_alphanumeric()
        || inside
            && matches!(
                c,
                '\'' | '\u{2019}'
                    | '.'
                    | '_'
                    | '\u{b7}'
                    | '\u{ad}'
                    | '\u{200c}'
                    | '\u{200d}'
                    | '\u{2060}'
                    | '\u{300}'..='\u{36f}'
            )
}

impl Change {
    pub fn of(self, t: &str) -> Cow<'_, str> {
        let same = matches!(self.case, Case::AsIs | Case::Name);
        if same && !self.kana {
            return t.into();
        }
        let mut out = String::with_capacity(t.len());
        let mut inside = self.inside;
        let mut last = None;
        let mut all = t.chars().peekable();
        while let Some(c) = all.next() {
            let c = match self.kana {
                true => Some(full(c))
                    .filter(|f| self.fits(f.len_utf8(), c))
                    .unwrap_or(c),
                false => c,
            };
            let next = all.peek().copied();
            let from = out.len();
            match self.case {
                Case::Upper => self.upper(&mut out, c, last, next),
                Case::Lower => self.lower(&mut out, c, last, next),
                Case::Words if !inside && c.is_alphanumeric() => {
                    self.title(&mut out, c);
                    let is_pair = self.tongue == Tongue::Dutch && matches!(c, 'i' | 'I');
                    if is_pair && all.next_if(|j| matches!(j, 'j' | 'J')).is_some() {
                        out.push('J');
                        inside = true;
                        last = Some('j');
                        continue;
                    }
                }
                Case::Hidden => out.push_str(&hidden(c)),
                _ => out.push(c),
            }
            if !self.fits(out.len() - from, c) {
                out.truncate(from);
                out.push(c);
            }
            inside = stays(inside, c);
            last = Some(c);
        }
        out.into()
    }
    fn fits(self, long: usize, c: char) -> bool {
        !self.keeps || long == c.len_utf8()
    }
    fn upper(self, out: &mut String, c: char, last: Option<char>, next: Option<char>) {
        match self.tongue {
            Tongue::Turkish if c == 'i' => out.push('\u{130}'),
            Tongue::Greek => match greek(c, last, next) {
                Some(Some(g)) => out.push(g),
                // Nothing is drawn for this one, and it is as long.
                Some(None) if self.keeps => out.push('\u{34f}'),
                Some(None) => {}
                None => out.extend(c.to_uppercase()),
            },
            _ => out.extend(c.to_uppercase()),
        }
    }
    fn lower(self, out: &mut String, c: char, last: Option<char>, next: Option<char>) {
        let is_letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        match (self.tongue, c) {
            (Tongue::Turkish, 'I') => out.push('\u{131}'),
            (Tongue::Turkish, '\u{130}') => out.push('i'),
            // It has another form at the end of a word.
            (_, '\u{3a3}') if is_letter(last) && !is_letter(next) => out.push('\u{3c2}'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    fn title(self, out: &mut String, c: char) {
        match c {
            'i' if self.tongue == Tongue::Turkish => out.push('\u{130}'),
            // Georgian has capitals only for words that are all capitals.
            '\u{10d0}'..='\u{10ff}' => out.push(c),
            // One sign for two letters, of which only the first is large.
            '\u{1c4}'..='\u{1c6}' => out.push('\u{1c5}'),
            '\u{1c7}'..='\u{1c9}' => out.push('\u{1c8}'),
            '\u{1ca}'..='\u{1cc}' => out.push('\u{1cb}'),
            '\u{1f1}'..='\u{1f3}' => out.push('\u{1f2}'),
            _ => {
                let mut large = c.to_uppercase();
                let Some(first) = large.next() else { return };
                out.push(first);
                match first.is_uppercase() {
                    true => out.extend(large.flat_map(char::to_lowercase)),
                    false => out.extend(large),
                }
            }
        }
    }
}
/// The sign that stands for a letter nobody is to read, as long as that is.
fn hidden(c: char) -> String {
    match (c.is_whitespace(), c.len_utf8()) {
        (true, _) => c.to_string(),
        (_, 2) => "\u{b7}".into(),
        (_, 3) => "\u{2022}".into(),
        (_, n) => "*".repeat(n),
    }
}
/// A Greek letter as a capital among capitals, where it has no accent.
/// `Some(None)` for an accent that is a sign of its own and goes away, and
/// `None` for what changes as in any language.
fn greek(c: char, last: Option<char>, next: Option<char>) -> Option<Option<char>> {
    let is_letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
    // Two vowels that are read apart by the accent on the first of them are
    // told apart by dots once that is gone.
    let was_accented = last.is_some_and(|l| {
        matches!(
            l,
            '\u{301}'
                | '\u{386}'
                | '\u{388}'..='\u{38a}'
                | '\u{38c}'
                | '\u{38e}'
                | '\u{38f}'
                | '\u{3ac}'..='\u{3af}'
                | '\u{3cc}'..='\u{3ce}'
        )
    });
    Some(Some(match c {
        // This one alone is the word for "or", and keeps it.
        '\u{389}' | '\u{3ae}' if !is_letter(last) && !is_letter(next) => '\u{389}',
        '\u{386}' | '\u{3ac}' => '\u{391}',
        '\u{388}' | '\u{3ad}' => '\u{395}',
        '\u{389}' | '\u{3ae}' => '\u{397}',
        '\u{38a}' | '\u{3af}' => '\u{399}',
        '\u{38c}' | '\u{3cc}' => '\u{39f}',
        '\u{38e}' | '\u{3cd}' => '\u{3a5}',
        '\u{38f}' | '\u{3ce}' => '\u{3a9}',
        '\u{390}' | '\u{3ca}' => '\u{3aa}',
        '\u{3b0}' | '\u{3cb}' => '\u{3ab}',
        '\u{3b9}' if was_accented => '\u{3aa}',
        '\u{3c5}' if was_accented => '\u{3ab}',
        '\u{344}' => '\u{308}',
        '\u{300}' | '\u{301}' | '\u{313}' | '\u{314}' | '\u{342}' => return Some(None),
        _ => return None,
    }))
}
/// The usual kana for a small one.
fn full(c: char) -> char {
    let after = |by: u32| char::from_u32(u32::from(c) + by).unwrap_or(c);
    match c {
        '\u{3041}' | '\u{3043}' | '\u{3045}' | '\u{3047}' | '\u{3049}' | '\u{3063}'
        | '\u{3083}' | '\u{3085}' | '\u{3087}' | '\u{308e}' | '\u{30a1}' | '\u{30a3}'
        | '\u{30a5}' | '\u{30a7}' | '\u{30a9}' | '\u{30c3}' | '\u{30e3}' | '\u{30e5}'
        | '\u{30e7}' | '\u{30ee}' => after(1),
        '\u{3095}' => '\u{304b}',
        '\u{3096}' => '\u{3051}',
        '\u{30f5}' => '\u{30ab}',
        '\u{30f6}' => '\u{30b1}',
        '\u{31f0}' => '\u{30af}',
        '\u{31f1}' => '\u{30b7}',
        '\u{31f2}' => '\u{30b9}',
        '\u{31f3}' => '\u{30c8}',
        '\u{31f4}' => '\u{30cc}',
        '\u{31f5}' => '\u{30cf}',
        '\u{31f6}' => '\u{30d2}',
        '\u{31f7}' => '\u{30d5}',
        '\u{31f8}' => '\u{30d8}',
        '\u{31f9}' => '\u{30db}',
        '\u{31fa}' => '\u{30e0}',
        '\u{31fb}' => '\u{30e9}',
        '\u{31fc}' => '\u{30ea}',
        '\u{31fd}' => '\u{30eb}',
        '\u{31fe}' => '\u{30ec}',
        '\u{31ff}' => '\u{30ed}',
        '\u{ff67}'..='\u{ff6b}' => after(10),
        '\u{ff6c}'..='\u{ff6e}' => after(40),
        '\u{ff6f}' => '\u{ff82}',
        '\u{1b132}' => '\u{3053}',
        '\u{1b150}' => '\u{3090}',
        '\u{1b151}' => '\u{3091}',
        '\u{1b152}' => '\u{3092}',
        '\u{1b155}' => '\u{30b3}',
        '\u{1b164}' => '\u{30f0}',
        '\u{1b165}' => '\u{30f1}',
        '\u{1b166}' => '\u{30f2}',
        '\u{1b167}' => '\u{30f3}',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(case: Case, tag: &str) -> Change {
        Change {
            case,
            kana: false,
            tongue: Tongue::of(tag),
            inside: false,
            keeps: true,
        }
    }
    #[test]
    fn a_word_has_one_capital_whatever_joins_its_parts() {
        let of = |t: &str, tag: &str| change(Case::Words, tag).of(t).into_owned();
        assert_eq!(
            of("foo_bar foo-bar john's un\u{b7}e", "fr"),
            "Foo_bar Foo-Bar John's Un\u{b7}e"
        );
        assert_eq!(of("ijsland bij", "NL"), "IJsland Bij");
        assert_eq!(of("ijsland", "en"), "Ijsland");
        assert_eq!(of("\u{10d0}\u{10d1}", "ka"), "\u{10d0}\u{10d1}");
        let within = Change {
            inside: true,
            ..change(Case::Words, "")
        };
        assert_eq!(within.of("ass over"), "ass Over");
        assert!(ends_inside("a\u{b7}") && !ends_inside("a "));
    }
    #[test]
    fn greek_capitals_have_no_accents_and_all_letters_keep_their_place() {
        let of = |t: &str| {
            let out = change(Case::Upper, "el").of(t).into_owned();
            assert_eq!(out.len(), t.len(), "{t}");
            out
        };
        assert_eq!(
            of("\u{3b1}\u{3cd}\u{3c1}\u{3b9}\u{3bf}"),
            "\u{391}\u{3a5}\u{3a1}\u{399}\u{39f}"
        );
        assert_eq!(
            of("\u{3c1}\u{3ac}\u{3b9}\u{3b4}"),
            "\u{3a1}\u{391}\u{3aa}\u{394}"
        );
        assert_eq!(of("\u{3ae} \u{3ae}\u{3c3}"), "\u{389} \u{397}\u{3a3}");
        let copied = Change {
            keeps: false,
            ..change(Case::Upper, "el")
        };
        assert_eq!(copied.of("\u{3bf}\u{301}"), "\u{39f}");
    }
    #[test]
    fn a_letter_with_a_longer_form_has_it_only_where_places_do_not_count() {
        let shown = change(Case::Upper, "tr");
        assert_eq!(shown.of("i"), "i");
        assert_eq!(
            Change {
                keeps: false,
                ..shown
            }
            .of("i"),
            "\u{130}"
        );
    }
    #[test]
    fn small_kana_become_large_beside_any_other_change() {
        let c = Change {
            kana: true,
            ..change(Case::Upper, "ja")
        };
        assert_eq!(
            c.of("a\u{3041}\u{31f7}\u{ff6f}"),
            "A\u{3042}\u{30d5}\u{ff82}"
        );
    }
}
