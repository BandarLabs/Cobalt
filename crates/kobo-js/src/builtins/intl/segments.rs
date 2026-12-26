//! `Intl.Segmenter`: text in the characters, words and sentences a reader
//! sees.
//!
//! The rules are the simple part of the Unicode ones. Languages that write
//! words without spaces would need a dictionary: Chinese, Japanese and Thai
//! come out one character at a time.

use super::{
    alloc, instance, proto_for_new, read_locales, resolve_among, strict_options, Reach, Report,
};
use crate::atom::sym;
use crate::data::{HostData, Kind};
use crate::value::{Res, Str, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

pub struct Segmenter {
    locale: String,
    granularity: &'static str,
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "Segmenter", |i| i.intl_segmenter_proto)?;
    let requested = read_locales(vm, c.arg(vm, 0))?;
    let options = strict_options(vm, c.arg(vm, 1))?;
    options.matcher(vm)?;
    let sizes = ["grapheme", "word", "sentence"];
    let granularity = options.choice(vm, "granularity", &sizes, "grapheme")?;
    let locale = resolve_among(vm, &requested, &[], Reach::Known).locale;
    Ok(alloc(
        vm,
        proto,
        Rc::new(Segmenter {
            locale,
            granularity,
        }),
    ))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Segmenter>(vm, c, "Segmenter.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "granularity", f.granularity);
    Ok(out.done())
}

// ---- The result of `segment` ----

/// A text and how to cut it; for an iterator also how far it has come.
struct Cuts {
    text: Str,
    granularity: &'static str,
    at: usize,
    iterates: bool,
}
impl HostData for Cuts {
    #[inline(never)]
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    #[inline(never)]
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    #[inline(never)]
    fn trace(&self, m: &mut crate::heap::Marker) {
        m.value(self.text.into());
    }
}

pub fn define_results(vm: &mut Vm) {
    let segments = vm.new_object();
    vm.def_fn(segments, "containing", 1, containing);
    vm.def_symbol_fn(segments, sym::ITERATOR, "[Symbol.iterator]", 0, iterator);
    vm.intr.intl_segments_proto = segments;
    let iterator = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    vm.def_fn(iterator, "next", 0, next);
    vm.def_tag(iterator, "Segmenter String Iterator");
    vm.intr.intl_segment_iterator_proto = iterator;
}

pub fn segment(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Segmenter>(vm, c, "Segmenter.prototype.segment")?;
    let text = vm.to_string(c.arg(vm, 0))?;
    vm.root(text.into());
    vm.heap.flatten(text);
    Ok(cuts(vm, text, f.granularity, false))
}
#[inline(never)]
fn cuts(vm: &mut Vm, text: Str, granularity: &'static str, iterates: bool) -> Value {
    let proto = if iterates {
        vm.intr.intl_segment_iterator_proto
    } else {
        vm.intr.intl_segments_proto
    };
    let cuts = Cuts {
        text,
        granularity,
        at: 0,
        iterates,
    };
    vm.new_with(proto, Kind::host(cuts)).into()
}
#[inline(never)]
fn read(vm: &mut Vm, c: &Call, iterates: bool, method: &str) -> Res<(Str, &'static str, usize)> {
    if let Some(cuts) = vm.host_data::<Cuts>(c.this) {
        if cuts.iterates == iterates {
            return Ok((cuts.text, cuts.granularity, cuts.at));
        }
    }
    let shown = vm.show(c.this);
    Err(vm.type_error(&format!("{method} was called on {shown}")))
}

fn iterator(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (text, granularity, _) = read(vm, c, false, "The iterator method of segments")?;
    Ok(cuts(vm, text, granularity, true))
}
#[inline(never)]
fn next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (text, granularity, from) = read(vm, c, true, "next")?;
    if from >= vm.heap.str_len(text) {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    let to = end(vm, text, granularity, from);
    if let Some(cuts) = vm.host_data_mut::<Cuts>(c.this) {
        cuts.at = to;
    }
    let value = describe(vm, text, granularity, from, to);
    Ok(vm.iter_result(value, false))
}

/// `%Segments.prototype%.containing`
fn containing(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (text, granularity, _) = read(vm, c, false, "containing")?;
    let at = vm.to_integer(c.arg(vm, 0))?;
    let len = vm.heap.str_len(text);
    if at < 0.0 || at >= len as f64 {
        return Ok(Value::UNDEFINED);
    }
    let at = at as usize;
    let mut from = 0;
    loop {
        let to = end(vm, text, granularity, from);
        if at < to {
            return Ok(describe(vm, text, granularity, from, to));
        }
        vm.tick_by(to - from)?;
        from = to;
    }
}

#[inline(never)]
fn describe(vm: &mut Vm, text: Str, granularity: &str, from: usize, to: usize) -> Value {
    let word = vm
        .heap
        .view(text)
        .slice(from, to)
        .to_string_lossy()
        .chars()
        .any(is_letter);
    let piece = vm.heap.raw_substring(text, from, to);
    let piece = vm.root(piece.into());
    let mut out = Report::new(vm);
    out.value(vm, "segment", piece);
    out.number(vm, "index", from);
    out.value(vm, "input", text.into());
    if granularity == "word" {
        out.value(vm, "isWordLike", word.into());
    }
    out.done()
}

/// Letters a piece may have at most.
const LONGEST: usize = 1 << 18;
/// Where the piece that starts at `from` ends.
#[inline(never)]
fn end(vm: &mut Vm, text: Str, granularity: &str, from: usize) -> usize {
    let view = vm.heap.view(text);
    let rest = Rest {
        next: &|i| {
            // Nobody reads a sentence as long as a book, and a text without
            // an end to its sentences is not looked through at every place.
            (i < view.len().min(from + LONGEST)).then(|| {
                let (code, size) = view.code_point(i);
                (char::from_u32(code).unwrap_or('\u{FFFD}'), i + size)
            })
        },
    };
    match granularity {
        "word" => rest.word(from),
        "sentence" => rest.sentence(from),
        _ => rest.character(from),
    }
}

/// A text seen through one question: which character stands at a place, and
/// where the one after it starts.
struct Rest<'a> {
    next: &'a dyn Fn(usize) -> Option<(char, usize)>,
}

#[inline(never)]
fn is_mark(c: char) -> bool {
    unicode_normalization::char::is_combining_mark(c)
        || matches!(c, '\u{200C}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0020}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}' | '\u{0E33}' | '\u{0EB3}')
}
#[inline(never)]
fn is_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
        )
}
#[inline(never)]
fn is_flag(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}
#[inline(never)]
fn is_picture(c: char) -> bool {
    matches!(c, '\u{1F000}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' | '\u{2190}'..='\u{21FF}'
        | '\u{2300}'..='\u{23FF}' | '\u{2B00}'..='\u{2BFF}' | '©' | '®' | '\u{203C}' | '\u{2122}')
        && !is_flag(c)
        && !is_mark(c)
}
/// Written without spaces between words.
#[inline(never)]
fn stands_alone(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{309F}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}' | '\u{0E00}'..='\u{0EFF}'
        | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}')
}
#[inline(never)]
fn is_letter(c: char) -> bool {
    c.is_alphanumeric()
}

/// The place of a Korean letter in its syllable: first, middle or last. A
/// whole syllable counts by how it ends.
#[inline(never)]
fn hangul(c: char) -> u8 {
    match c {
        '\u{1100}'..='\u{115F}' | '\u{A960}'..='\u{A97C}' => 1,
        '\u{1160}'..='\u{11A7}' | '\u{D7B0}'..='\u{D7C6}' => 2,
        '\u{11A8}'..='\u{11FF}' | '\u{D7CB}'..='\u{D7FB}' => 3,
        '\u{AC00}'..='\u{D7A3}' if (c as u32 - 0xAC00) % 28 == 0 => 4,
        '\u{AC00}'..='\u{D7A3}' => 5,
        _ => 0,
    }
}

impl Rest<'_> {
    /// One character as a reader counts them.
    #[inline(never)]
    fn character(&self, from: usize) -> usize {
        let Some((first, mut at)) = (self.next)(from) else {
            return from;
        };
        if first == '\r' {
            return match (self.next)(at) {
                Some(('\n', to)) => to,
                _ => at,
            };
        }
        if is_control(first) {
            return at;
        }
        let mut before = first;
        let mut joined = false;
        let mut flags = u32::from(is_flag(first));
        let picture = is_picture(first);
        while let Some((c, to)) = (self.next)(at) {
            let holds = match (hangul(before), hangul(c)) {
                (1, 1 | 2 | 4 | 5) | (2 | 4, 2 | 3) | (3 | 5, 3) => true,
                _ => {
                    c == '\u{200D}'
                        || is_mark(c)
                        || joined && picture && is_picture(c)
                        || flags == 1 && is_flag(c)
                }
            };
            if !holds {
                break;
            }
            flags += u32::from(is_flag(c));
            joined = c == '\u{200D}';
            if !is_mark(c) {
                before = c;
            }
            at = to;
        }
        at
    }

    #[inline(never)]
    fn word(&self, from: usize) -> usize {
        let Some((first, _)) = (self.next)(from) else {
            return from;
        };
        let mut at = self.character(from);
        if first == ' ' || first == '\u{3000}' || first == '\u{2009}' {
            while let Some((c, to)) = (self.next)(at) {
                if c != first {
                    break;
                }
                at = to;
            }
            return at;
        }
        if !(is_letter(first) || first == '_') || stands_alone(first) {
            return at;
        }
        let mut before = first;
        while let Some((c, to)) = (self.next)(at) {
            if (is_letter(c) || c == '_') && !stands_alone(c) {
                before = c;
                at = self.character(at);
                continue;
            }
            // `can't`, `e.g`, `3.14` and `1,000` are one word each, when
            // something of the same kind follows.
            let Some((after, _)) = (self.next)(to) else {
                break;
            };
            let letters = before.is_alphabetic()
                && after.is_alphabetic()
                && !stands_alone(after)
                && matches!(c, '\'' | '’' | '.' | '·' | ':' | '\u{2024}');
            let digits = before.is_numeric()
                && after.is_numeric()
                && matches!(c, '.' | ',' | ';' | '\'' | '’');
            if !letters && !digits {
                break;
            }
            at = to;
        }
        at
    }

    fn sentence(&self, from: usize) -> usize {
        let mut at = from;
        while let Some((c, to)) = (self.next)(at) {
            at = to;
            if matches!(c, '\n' | '\u{85}' | '\u{2028}' | '\u{2029}') {
                return at;
            }
            if !matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？' | '।') {
                continue;
            }
            let sure = !matches!(c, '.' | '…');
            // Closing marks and spaces belong to the sentence before.
            let mut spaces = false;
            while let Some((c, to)) = (self.next)(at) {
                let closes = matches!(
                    c,
                    '.' | '!' | '?' | '"' | '\'' | ')' | ']' | '”' | '’' | '»' | '」' | '』'
                );
                if c.is_whitespace() && c != '\n' {
                    spaces = true;
                } else if spaces || !closes {
                    break;
                }
                at = to;
            }
            match (self.next)(at) {
                None => return at,
                Some((c, _)) if sure || spaces && !c.is_lowercase() => return at,
                _ => {}
            }
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut<'a>(text: &'a str, how: impl Fn(&Rest<'_>, usize) -> usize) -> Vec<&'a str> {
        let next = |i: usize| text.get(i..)?.chars().next().map(|c| (c, i + c.len_utf8()));
        let rest = Rest { next: &next };
        let mut out = Vec::new();
        let mut from = 0;
        while from < text.len() {
            let to = how(&rest, from);
            out.push(&text[from..to]);
            from = to;
        }
        out
    }

    #[test]
    fn a_character_keeps_its_marks_and_joins() {
        assert_eq!(
            cut("e\u{301}a\r\nb", |r, i| r.character(i)),
            ["e\u{301}", "a", "\r\n", "b"]
        );
        assert_eq!(cut("👨‍👩‍👧👍🏽x", |r, i| r.character(i)), ["👨‍👩‍👧", "👍🏽", "x"]);
        assert_eq!(cut("🇩🇪🇫🇷", |r, i| r.character(i)), ["🇩🇪", "🇫🇷"]);
        assert_eq!(cut("각가", |r, i| r.character(i)), ["각", "가"]);
    }

    #[test]
    fn words_keep_their_apostrophes_and_points() {
        let words = cut("I can't pay 1,000.50, ok?", |r, i| r.word(i));
        assert_eq!(
            words,
            ["I", " ", "can't", " ", "pay", " ", "1,000.50", ",", " ", "ok", "?"]
        );
        assert_eq!(cut("漢字です", |r, i| r.word(i)).len(), 4);
    }

    #[test]
    fn sentences_end_before_a_capital() {
        let text = "Mr. Who? It is 3.5 e.g. now. Yes!";
        assert_eq!(
            cut(text, |r, i| r.sentence(i)),
            ["Mr. ", "Who? ", "It is 3.5 e.g. now. ", "Yes!"]
        );
    }
}
