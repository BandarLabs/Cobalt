//! Choosing a paragraph's line ends all at once.
//!
//! Filling each line as full as it will go and moving on is quick, and it is
//! what every other paragraph on the panel still gets. Its trouble shows in
//! justified prose: a long word that does not quite fit goes whole to the
//! next line, and the line it left is stretched across the column with gaps a
//! letter wide. Nothing later in the paragraph can help it, because the line
//! was settled before the rest was looked at.
//!
//! Weighing every place the paragraph could break, and keeping the set of
//! breaks whose lines are the most evenly filled taken together, lets an
//! early line give up a word so that a later one is not left gaping. Where
//! the paragraph asks for hyphenation, a long word may also be broken inside
//! itself, at the places the language's patterns allow, which is the other
//! half of how a printed page keeps its spacing even.

use super::{
    fallback_line_breaks, hyphenate, measure_rich_range, measure_text_in, skip_soft_whitespace,
    strands_a_fragment, trim_line_separator, with_typesetter, BreakOpportunity, Face, FontSize,
    Hyphenation, RichTextSpan,
};

/// How near its column's edge a line has to come, in pixels, before it is
/// measured whole rather than added up from its pieces.
///
/// Every piece of a paragraph is measured once, to the pixel, and a line's
/// width is the sum of its pieces. Each piece rounds on its own and the
/// kerning between pieces is left out, so a line of a dozen pieces can be
/// off by several pixels. Far from the edge that does not matter; near it,
/// a line thought to fit that does not, or thought not to fit that does,
/// would change how many lines the paragraph takes, so there the line is
/// measured as it will be drawn.
const NEAR_THE_EDGE: i32 = 24;

/// What every line costs, far above any spacing a line can have.
///
/// The fewest lines come first and even spacing second. A reader paginates a
/// book by filling lines one at a time, and sends a page's share of a
/// paragraph to be set again here; set with a line more than was counted, the
/// last line of the page would fall off its foot. Filling one at a time takes
/// the fewest lines there can be, so a paragraph set here never takes more,
/// and hyphenation can only take fewer.
const LINE: u64 = 1 << 40;

/// What a broken word costs, against a line whose gaps grow by a whole word
/// space each: a hyphen is taken only when it saves a clearly looser line.
const HYPHEN: u64 = 400;

/// What a second broken word in a row costs on top. A column of hyphens down
/// the right edge is the one thing hyphenation is known for getting wrong.
const HYPHENS_IN_A_ROW: u64 = 3_000;

/// What a line with no space to stretch costs when it falls short of the
/// edge: it cannot be justified at all and stays ragged in a justified page.
const RIGID: u64 = 1_000_000;

/// One place a line could end.
#[derive(Clone, Copy, Debug)]
struct Break {
    /// Where the line's last letter ends.
    end: usize,
    /// Where the next line starts.
    next: usize,
    /// Whether ending here breaks a word and draws a hyphen.
    hyphen: bool,
}

/// The paragraph's lines, chosen together, as byte ranges into `text` from
/// byte `from` on.
///
/// `None` when the paragraph cannot be set this way, such as a word wider
/// than its column or a line that measures wider whole than in pieces; the
/// caller then fills lines one at a time, which always gives an answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn ranges(
    text: &str,
    from: usize,
    widths: &dyn Fn(usize) -> i32,
    face: Face,
    spans: &[RichTextSpan],
    line_height: i32,
    language: Option<Hyphenation>,
    continues: bool,
) -> Option<Vec<(usize, usize)>> {
    if text.is_empty() || from >= text.len() || !text.is_char_boundary(from) {
        return Some(Vec::new());
    }
    let mut opportunities = with_typesetter(face, |typesetter| typesetter.line_breaks(text))
        .unwrap_or_else(|| fallback_line_breaks(text));
    opportunities.retain(|&(end, opportunity)| {
        end > from && (opportunity == BreakOpportunity::Mandatory || !strands_a_fragment(text, end))
    });
    let measure = |start: usize, end: usize| {
        measure_rich_range(
            text,
            start,
            end,
            FontSize::Body,
            face,
            spans,
            &[],
            line_height,
        )
    };
    let hyphen_width = measure_text_in("-", FontSize::Body, face).0;
    let space_width = measure_text_in(" ", FontSize::Body, face).0.max(1);

    let mut lines = Vec::new();
    let mut start = from;
    while start < text.len() {
        // The text's own line ends are kept: each stretch between two of them
        // is a paragraph of its own as far as breaking goes, and its last
        // line is a last line.
        let (stretch_end, visible_end) = opportunities
            .iter()
            .find(|&&(end, opportunity)| end > start && opportunity == BreakOpportunity::Mandatory)
            .map_or((text.len(), text.len()), |&(end, _)| {
                (end, trim_line_separator(text, start, end))
            });
        let mut breaks: Vec<Break> = opportunities
            .iter()
            .filter(|&&(end, opportunity)| {
                end > start && end < stretch_end && opportunity == BreakOpportunity::Allowed
            })
            .map(|&(end, _)| Break {
                end: start + text[start..end].trim_end().len(),
                next: skip_soft_whitespace(text, end),
                hyphen: text[..end].ends_with('\u{ad}'),
            })
            .collect();
        if let Some(language) = language {
            breaks.extend(word_breaks(text, start, visible_end, language));
        }
        breaks.sort_by_key(|point| (point.next, point.end));
        breaks.dedup_by_key(|point| point.next);
        breaks.retain(|point| point.end > start && point.next < stretch_end);
        breaks.push(Break {
            end: visible_end.max(start),
            next: stretch_end,
            hyphen: false,
        });
        let chosen = choose(
            text,
            start,
            &breaks,
            &|line| widths(lines.len() + line),
            &measure,
            hyphen_width,
            space_width,
            continues && stretch_end == text.len() && visible_end == stretch_end,
        )?;
        lines.extend(chosen);
        start = stretch_end;
    }
    // Measured whole, every chosen line has to fit. One that does not is a
    // line whose pieces added up to far less than it measures, and the
    // paragraph is better filled line by line than drawn past its margin.
    for (index, &(line_start, line_end)) in lines.iter().enumerate() {
        let hyphen = if hyphenated_at(text, line_end, language) {
            hyphen_width
        } else {
            0
        };
        if measure(line_start, line_end).saturating_add(hyphen) > widths(index).max(1) {
            return None;
        }
    }
    Some(lines)
}

/// Picks the breaks for one stretch of text that has no line end of its own
/// inside it, the last of `breaks` being its end.
///
/// The cheapest way to reach each break is worked out from the cheapest ways
/// to reach the ones before it, so the paragraph is weighed once rather than
/// every combination of breaks being tried.
#[allow(clippy::too_many_arguments)]
fn choose(
    text: &str,
    start: usize,
    breaks: &[Break],
    widths: &dyn Fn(usize) -> i32,
    measure: &dyn Fn(usize, usize) -> i32,
    hyphen_width: i32,
    space_width: i32,
    continues: bool,
) -> Option<Vec<(usize, usize)>> {
    // The width from the stretch's start to every place a line can start or
    // end, measured a piece at a time.
    let mut points: Vec<usize> = std::iter::once(start)
        .chain(breaks.iter().flat_map(|point| [point.end, point.next]))
        .collect();
    points.sort_unstable();
    points.dedup();
    let mut reach = Vec::with_capacity(points.len());
    // The spaces before each point as well, so a line's gaps are a
    // subtraction and not a walk over its letters for every line considered.
    let mut spaces = Vec::with_capacity(points.len());
    let mut counted = 0_u64;
    let mut total = 0_i32;
    let mut previous = start;
    for &point in &points {
        if point > previous {
            total = total.saturating_add(measure(previous, point));
            counted += text[previous..point].matches(' ').count() as u64;
            previous = point;
        }
        reach.push(total);
        spaces.push(counted);
    }
    let up_to = |offset: usize| {
        points
            .binary_search(&offset)
            .map_or((i32::MAX, 0), |index| (reach[index], spaces[index]))
    };
    // What every line starting after a break starts from, and what every
    // line ending at one ends at.
    let starts: Vec<(i32, u64)> = std::iter::once(start)
        .chain(breaks.iter().map(|point| point.next))
        .map(up_to)
        .collect();
    let ends: Vec<(i32, u64)> = breaks.iter().map(|point| up_to(point.end)).collect();
    let widest = (0..8).map(widths).max().unwrap_or(1);
    // Places between two letters of a script that has no spaces, before each
    // break. A line of Chinese or Thai has nothing to stretch, and as all such
    // lines cost the same, one that ended half way was as good as a full one.
    let mut between = Vec::with_capacity(breaks.len() + 1);
    between.push(0_u64);
    for point in breaks {
        let letter = text[..point.end].chars().next_back();
        let is_between = point.end == point.next
            && !point.hyphen
            && letter.is_some_and(|letter| {
                matches!(letter, '\u{e00}'..='\u{109f}' | '\u{1780}'..='\u{17ff}'
                    | '\u{3040}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}')
            });
        between.push(between[between.len() - 1] + u64::from(is_between));
    }

    // Node 0 is the stretch's start; node k is the place after breaks[k - 1].
    let count = breaks.len();
    let mut cost: Vec<Option<u64>> = vec![None; count + 1];
    let mut before = vec![0_usize; count + 1];
    let mut line_of = vec![0_usize; count + 1];
    cost[0] = Some(0);
    for to in 1..=count {
        let end = breaks[to - 1];
        let last = to == count && !continues;
        for from in (0..to).rev() {
            let line_start = if from == 0 {
                start
            } else {
                breaks[from - 1].next
            };
            let hyphen = if end.hyphen { hyphen_width } else { 0 };
            let estimate = ends[to - 1]
                .0
                .saturating_sub(starts[from].0)
                .saturating_add(hyphen);
            if estimate > widest.saturating_add(NEAR_THE_EDGE) {
                break;
            }
            let Some(so_far) = cost[from] else {
                continue;
            };
            // A line costs something however well it is filled, so a way here
            // already cheaper than that cannot be bettered through this one.
            if cost[to].is_some_and(|best| so_far.saturating_add(LINE) >= best) {
                continue;
            }
            let room = widths(line_of[from]).max(1);
            if end.end <= line_start || estimate > room.saturating_add(NEAR_THE_EDGE) {
                continue;
            }
            let natural = if estimate >= room.saturating_sub(NEAR_THE_EDGE) {
                measure(line_start, end.end).saturating_add(hyphen)
            } else {
                estimate
            };
            if natural > room {
                continue;
            }
            let spare = room.saturating_sub(natural);
            let mut line_cost = LINE.saturating_add(if last {
                0
            } else {
                let letters = between[to - 1].saturating_sub(between[from]);
                looseness(
                    ends[to - 1].1 - starts[from].1 + letters,
                    spare,
                    space_width,
                )
            });
            if end.hyphen {
                line_cost = line_cost.saturating_add(HYPHEN);
                if from > 0 && breaks[from - 1].hyphen {
                    line_cost = line_cost.saturating_add(HYPHENS_IN_A_ROW);
                }
            }
            let total = so_far.saturating_add(line_cost);
            if cost[to].is_none_or(|best| total < best) {
                cost[to] = Some(total);
                before[to] = from;
                line_of[to] = line_of[from] + 1;
            }
        }
    }
    cost[count]?;
    let mut chosen = Vec::new();
    let mut at = count;
    while at > 0 {
        let from = before[at];
        let line_start = if from == 0 {
            start
        } else {
            breaks[from - 1].next
        };
        chosen.push((line_start, breaks[at - 1].end));
        at = from;
    }
    chosen.reverse();
    Some(chosen)
}

/// What a line `spare` pixels short of its column costs: how far each of its
/// word spaces has to grow, in thousandths of a space, cubed, so one very
/// loose line costs more than several slightly loose ones.
fn looseness(gaps: u64, spare: i32, space_width: i32) -> u64 {
    let spare = u64::try_from(spare.max(0)).unwrap_or(0);
    if spare == 0 {
        return 0;
    }
    if gaps == 0 {
        return RIGID;
    }
    let word_space = u64::try_from(space_width).unwrap_or(1).max(1);
    let stretch = (spare.saturating_mul(1_000) / gaps.saturating_mul(word_space)).min(10_000);
    stretch.saturating_mul(stretch).saturating_mul(stretch) / 1_000_000
}

/// The places inside the words of `text[start..end]` where a line may end
/// with a hyphen.
///
/// Only runs of letters are asked about. A word joined to digits, an
/// abbreviation set in capitals, or anything already carrying punctuation of
/// its own is left whole, because a hyphen in "MP3s" or "NASA" reads as a
/// mistake rather than a break.
fn word_breaks(
    text: &str,
    start: usize,
    end: usize,
    language: Hyphenation,
) -> impl Iterator<Item = Break> + '_ {
    let stretch = text.get(start..end).unwrap_or_default();
    let mut words = Vec::new();
    let mut word_start = None;
    let mut previous = None;
    for (offset, character) in stretch.char_indices().chain([(stretch.len(), ' ')]) {
        if character.is_alphabetic() {
            if word_start.is_none() && !previous.is_some_and(char::is_alphanumeric) {
                word_start = Some(offset);
            }
        } else if let Some(begun) = word_start.take() {
            if !character.is_alphanumeric() {
                words.push((begun, offset));
            }
        }
        previous = Some(character);
    }
    words.into_iter().flat_map(move |(from, to)| {
        let word = &stretch[from..to];
        let shouting = word.chars().all(char::is_uppercase);
        let points = if shouting {
            Vec::new()
        } else {
            hyphenate::breaks(word, language)
        };
        points.into_iter().map(move |point| {
            let at = start + from + point;
            Break {
                end: at,
                next: at,
                hyphen: true,
            }
        })
    })
}

/// Whether a line ending at `end` broke a word there by hyphenation, so that
/// it is drawn with a hyphen after its last letter.
pub(super) fn hyphenated_at(text: &str, end: usize, language: Option<Hyphenation>) -> bool {
    let (Some(head), Some(tail)) = (text.get(..end), text.get(end..)) else {
        return false;
    };
    if head.ends_with('\u{ad}') {
        return !tail.is_empty();
    }
    let Some(language) = language else {
        return false;
    };
    if !head.chars().next_back().is_some_and(char::is_alphabetic)
        || !tail.chars().next().is_some_and(char::is_alphabetic)
    {
        return false;
    }
    let from = head
        .char_indices()
        .rev()
        .take_while(|(_, character)| character.is_alphabetic())
        .last()
        .map_or(end, |(offset, _)| offset);
    let to = end
        + tail
            .char_indices()
            .find(|(_, character)| !character.is_alphabetic())
            .map_or(tail.len(), |(offset, _)| offset);
    hyphenate::breaks(&text[from..to], language).contains(&(end - from))
}

#[test]
fn discretionary_hyphen_needs_no_dictionary_and_only_marks_a_break() {
    let word = "ex\u{ad}ample";
    assert!(hyphenated_at(word, "ex\u{ad}".len(), None));
    assert!(!hyphenated_at(word, 2, None));
    assert!(!hyphenated_at(word, word.len(), None));
}
