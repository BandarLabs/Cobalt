//! Where words end in the languages that write them without spaces between:
//! Thai, Lao, Khmer and Burmese.
//!
//! No rule about single letters tells it, only a list of the words. Of all the
//! ways to take a text apart, the one with the fewest letters that belong to no
//! word is taken, then the one with the fewest words. To take the longest word
//! first and never look back is simpler, and wrong in every other sentence.

use crate::clusters;
use icu_collections::char16trie::{Char16TrieIterator, TrieResult};
use icu_provider::prelude::*;
use icu_segmenter::provider::{Baked, SegmenterDictionaryExtendedV1};

type List = DataPayload<SegmenterDictionaryExtendedV1>;

/// So much of a text without spaces is looked at in one go, in bytes. It takes
/// memory for each letter, and what is this far away does not count.
const LONGEST: usize = 3000;
/// What a letter costs that belongs to no word, where a word costs one.
const UNKNOWN: u32 = 16;

/// Letters of these languages. Their numbers and what ends their sentences are
/// as in all others.
pub fn is_unspaced(c: char) -> bool {
    matches!(u32::from(c),
        0xe01..=0xe3a | 0xe40..=0xe4e | 0xe81..=0xecf | 0xedc..=0xedf
        | 0x1000..=0x103f | 0x104c..=0x108f | 0x109a..=0x109f
        | 0x1780..=0x17d3 | 0x17d7 | 0x17dc..=0x17dd
        | 0xa9e0..=0xa9ef | 0xa9fa..=0xa9fe | 0xaa60..=0xaa7f)
}

/// The list with the words in the script of a letter, which is a part of the
/// program and takes no memory of its own.
fn list(c: char) -> Option<List> {
    let name = match u32::from(c) {
        0xe00..=0xe7f => "thaidict",
        0xe80..=0xeff => "laodict",
        0x1780..=0x17ff => "khmerdict",
        _ => "burmesedict",
    };
    let name = DataMarkerAttributes::try_from_str(name).ok()?;
    let mut request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes(name),
        ..Default::default()
    };
    request.metadata.attributes_prefix_match = true;
    let found: Result<DataResponse<SegmenterDictionaryExtendedV1>, _> = Baked.load(request);
    found.ok().map(|r| r.payload)
}
/// Whether two letters of Thai or Lao are said as one, though they are written
/// beside each other. A list does not know every name, and a line that begins
/// with the rest of a syllable looks broken.
fn is_one_syllable(before: Option<char>, after: Option<char>) -> bool {
    matches!(before, Some('\u{e40}'..='\u{e44}' | '\u{ec0}'..='\u{ec4}'))
        || matches!(
            after,
            Some(
                '\u{e2f}'
                    | '\u{e30}'
                    | '\u{e32}'
                    | '\u{e33}'
                    | '\u{e45}'
                    | '\u{e46}'
                    | '\u{eaf}'
                    | '\u{eb0}'
                    | '\u{eb2}'
                    | '\u{eb3}'
                    | '\u{ebd}'
                    | '\u{ec6}'
            )
        )
}
/// The way from one place in a text to its end that costs least.
#[derive(Clone, Copy, Default)]
struct Way {
    cost: u32,
    /// Where the first part of it ends, and whether that is a word.
    next: usize,
    is_word: bool,
}
/// Where the words end in a text in one script.
fn words_of(run: &str, out: &mut Vec<usize>, from: usize) {
    let list = run.chars().next().and_then(list);
    // Which places are between two signs: a line never ends within one.
    let mut edges = vec![0];
    while let Some(&last) = edges.last().filter(|&&e| e < run.len()) {
        edges.push(last + clusters::end(&run[last..]));
    }
    let mut ways = vec![Way::default(); run.len() + 1];
    let mut is_edge = vec![false; run.len() + 1];
    for &e in &edges {
        is_edge[e] = true;
    }
    for pair in edges.windows(2).rev() {
        let (at, next) = (pair[0], pair[1]);
        let mut best = Way {
            cost: ways[next].cost + UNKNOWN,
            next,
            is_word: false,
        };
        if let Some(list) = &list {
            let mut trie = Char16TrieIterator::new(&list.get().trie_data);
            for (i, c) in run[at..].char_indices() {
                let end = at + i + c.len_utf8();
                let (ends, goes_on) = match trie.next(c) {
                    TrieResult::NoMatch => break,
                    TrieResult::NoValue => (false, true),
                    TrieResult::Intermediate(_) => (true, true),
                    TrieResult::FinalValue(_) => (true, false),
                };
                // Of two that cost the same, the one with the longer first word.
                if ends && is_edge[end] && ways[end].cost < best.cost {
                    best = Way {
                        cost: ways[end].cost + 1,
                        next: end,
                        is_word: true,
                    };
                }
                if !goes_on {
                    break;
                }
            }
        }
        ways[at] = best;
    }
    let mut at = 0;
    while at < run.len() {
        let way = ways[at];
        at = way.next;
        // Letters that belong to no word stay together: it is a name.
        let is_name = !way.is_word && at < run.len() && !ways[at].is_word;
        let (before, after) = run.split_at(at);
        if !is_name && !is_one_syllable(before.chars().next_back(), after.chars().next()) {
            out.push(from + at);
        }
    }
}
/// The letters of these languages that a text begins with, and where in them a
/// line may end.
pub fn ends(text: &str) -> (usize, Vec<usize>) {
    let script = |c: char| match u32::from(c) {
        c @ 0..=0xeff => c >> 7,
        c => (c >> 8) & 0x17,
    };
    let (mut end, mut from) = (0, 0);
    let mut out = Vec::new();
    while end < LONGEST && text[end..].starts_with(is_unspaced) {
        let next = end + clusters::end(&text[end..]);
        let is_other = |a: Option<char>, b: Option<char>| a.map(script) != b.map(script);
        if is_other(text[from..].chars().next(), text[end..].chars().next()) {
            words_of(&text[from..end], &mut out, from);
            from = end;
        }
        end = next;
    }
    words_of(&text[from..end], &mut out, from);
    (end, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<&str> {
        let (long, ends) = ends(text);
        assert_eq!(long, text.len());
        let mut from = 0;
        let mut out = Vec::new();
        for e in ends {
            out.push(&text[from..e]);
            from = e;
        }
        out
    }
    #[test]
    fn words_are_found_where_no_space_is_between_them() {
        assert_eq!(words("สวัสดีครับ"), ["สวัสดี", "ครับ"]);
        assert_eq!(words("ภาษาไทย"), ["ภาษา", "ไทย"]);
        assert!(words("មនុស្សទាំងអស់កើតមក").len() > 1);
        assert!(words("လူတိုင်းသည်").len() > 1);
        assert!(words("ມະນຸດທຸກຄົນ").len() > 1);
    }
    #[test]
    fn the_way_with_the_fewest_words_wins_over_the_longest_first_one() {
        assert_eq!(words("อากาศดีมาก"), ["อากาศ", "ดี", "มาก"]);
        assert_eq!(words("ว่านายกรัฐมนตรี"), ["ว่า", "นายก", "รัฐมนตรี"]);
    }
    #[test]
    fn a_name_that_no_list_has_stays_in_one_piece() {
        let all = words("ฌฬฮฤ");
        assert_eq!(all.len(), 1);
    }
    #[test]
    fn a_text_without_an_end_is_looked_at_in_parts() {
        let long = "ภาษาไทย".repeat(2000);
        let (far, all) = ends(&long);
        assert!((LONGEST..LONGEST + 100).contains(&far));
        assert_eq!(all.last(), Some(&far));
        assert_eq!(ends("abc").0, 0);
    }
}
