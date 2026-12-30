//! Places around another box, told by words: `position-area`.
//!
//! That box and the one around it cut the page into nine parts. A word names
//! some of them along one axis, and which axis that is, and where it begins,
//! may hang on the way the text goes.

/// Which way a word goes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Axis {
    Across,
    Down,
    Block,
    Inline,
    /// Down the lines for the first of two words, and along them for the second.
    Either,
    /// `center` and `span-all`, which say the same along each.
    Any,
}
#[derive(Clone, Copy, PartialEq, Debug)]
struct Word {
    axis: Axis,
    /// By the text of the box itself and not by that of the one around it.
    own: bool,
    /// The part before the other box, beside it and after it: a bit for each.
    bits: u8,
    /// These are counted from the left or the top, whatever the text does.
    fixed: bool,
}
thread_local! {
    /// Whether a style ever named another place for a box that does not fit.
    static TRIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub fn hear_of_tries() {
    TRIES.with(|t| t.set(true));
}
pub fn has_tries() -> bool {
    TRIES.with(std::cell::Cell::get)
}
const ALL: u8 = 7;
const MIDDLE: u8 = 2;

/// Which way the text of a box goes: whether its lines stand upright, and
/// whether things begin at the right, and at the bottom.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Ways {
    pub upright: bool,
    pub far: [bool; 2],
}

/// The same parts counted from the other end.
pub fn mirrored(bits: u8) -> u8 {
    bits & 2 | bits << 2 & 4 | bits >> 2 & 1
}
fn word(w: &str) -> Option<Word> {
    let any = |bits| Word {
        axis: Axis::Any,
        own: false,
        bits,
        fixed: true,
    };
    match w {
        "center" => return Some(any(MIDDLE)),
        "span-all" => return Some(any(ALL)),
        _ => {}
    }
    let (span, side) = match w.strip_prefix("span-") {
        Some(s) => (MIDDLE, s),
        None => (0, w),
    };
    let (own, side) = match side.strip_prefix("self-") {
        Some(s) => (true, s),
        None => (false, side),
    };
    let (axis, bits, fixed) = match side {
        "left" => (Axis::Across, 1, true),
        "right" => (Axis::Across, 4, true),
        "top" => (Axis::Down, 1, true),
        "bottom" => (Axis::Down, 4, true),
        "x-start" => (Axis::Across, 1, false),
        "x-end" => (Axis::Across, 4, false),
        "y-start" => (Axis::Down, 1, false),
        "y-end" => (Axis::Down, 4, false),
        "block-start" => (Axis::Block, 1, false),
        "block-end" => (Axis::Block, 4, false),
        "inline-start" => (Axis::Inline, 1, false),
        "inline-end" => (Axis::Inline, 4, false),
        "start" => (Axis::Either, 1, false),
        "end" => (Axis::Either, 4, false),
        _ => return None,
    };
    let bits = bits | span;
    (!own || !fixed).then_some(Word {
        axis,
        own,
        bits,
        fixed,
    })
}

/// The words of an area as they are written: what is across or down the lines
/// comes first, and what goes without saying is left out. `None` for words that
/// do not go together.
pub fn canonical(words: &[&str]) -> Option<String> {
    let (v, w) = match *words {
        [w] => return word(w).map(|_| w.to_string()),
        [v, w] => (v, w),
        _ => return None,
    };
    let (a, b) = (word(v)?, word(w)?);
    let is_named = |x: Word| !matches!(x.axis, Axis::Any | Axis::Either);
    let turns = match (a.axis, b.axis) {
        (Axis::Any, Axis::Across | Axis::Block) | (Axis::Down | Axis::Inline, Axis::Any) => true,
        (Axis::Any, _) | (_, Axis::Any) | (Axis::Across, Axis::Down) => false,
        (Axis::Down, Axis::Across) => true,
        (Axis::Block, Axis::Inline) | (Axis::Either, Axis::Either) if a.own == b.own => false,
        (Axis::Inline, Axis::Block) if a.own == b.own => true,
        _ => return None,
    };
    Some(match turns {
        _ if v == w => v.to_string(),
        _ if w == "span-all" && is_named(a) => v.to_string(),
        _ if v == "span-all" && is_named(b) => w.to_string(),
        true => format!("{w} {v}"),
        false => format!("{v} {w}"),
    })
}
/// The same once it is worked out: of two words along the text the place says
/// which axis each is for.
pub fn computed(text: &str) -> String {
    let short = |w: &str| w.replace("block-", "").replace("inline-", "");
    let long = |w: &str, axis: &str| match w.rsplit_once("start") {
        Some((head, _)) => format!("{head}{axis}-start"),
        None => format!("{}{axis}-end", w.trim_end_matches("end")),
    };
    let is_either = |w: &str| word(w).is_some_and(|w| w.axis == Axis::Either);
    match text.split_once(' ') {
        Some((a, "span-all")) if is_either(a) => long(a, "block"),
        Some(("span-all", b)) if is_either(b) => long(b, "inline"),
        Some((a, b)) => match (short(a), short(b)) {
            (a, b) if a == b => a,
            (a, b) => format!("{a} {b}"),
        },
        None => text.to_string(),
    }
}
/// Which of the three parts are taken, across and down.
pub fn parts(text: &str, around: Ways, own: Ways) -> Option<[u8; 2]> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let (a, b) = match words[..] {
        [w] => match word(w)? {
            w if matches!(w.axis, Axis::Any | Axis::Either) => (w, w),
            w => (w, word("span-all")?),
        },
        [v, w] => (word(v)?, word(w)?),
        _ => return None,
    };
    let ways = |w: Word| if w.own { own } else { around };
    let place = |w: Word, is_first: bool| {
        Some(match w.axis {
            Axis::Across => 0,
            Axis::Down => 1,
            Axis::Block => usize::from(!ways(w).upright),
            Axis::Inline => usize::from(ways(w).upright),
            Axis::Either => usize::from(ways(w).upright != is_first),
            Axis::Any => return None,
        })
    };
    let (i, j) = match (place(a, true), place(b, false)) {
        (Some(i), Some(j)) => (i, j),
        (Some(i), None) => (i, 1 - i),
        (None, Some(j)) => (1 - j, j),
        // The first of two that name no axis is down the lines.
        (None, None) => {
            let i = usize::from(!around.upright);
            (i, 1 - i)
        }
    };
    let bits = |w: Word, i: usize| match !w.fixed && ways(w).far[i] {
        true => mirrored(w.bits),
        false => w.bits,
    };
    let mut out = [0; 2];
    out[i] = bits(a, i);
    out[j] = bits(b, j);
    (i != j).then_some(out)
}
/// Whether the words of a question mean these parts. `any` stands for whatever
/// it is along one axis, and so does nothing beside a word that names the other.
pub fn meets(question: &str, taken: [u8; 2], around: Ways, own: Ways) -> bool {
    let is_named = |w: Word| !matches!(w.axis, Axis::Any | Axis::Either);
    let whole = match question.contains(' ') || word(question).is_none_or(|w| !is_named(w)) {
        true => question.to_string(),
        false => format!("{question} any"),
    };
    let with = |any: &str| parts(&whole.replace("any", any), around, own);
    match (with("span-all"), with("center")) {
        // What hangs on the word put in is what was not asked for.
        (Some(a), Some(b)) => (0..2).all(|i| a[i] != b[i] || a[i] == taken[i]),
        _ => false,
    }
}
/// The words for parts across and down, counted from the left and the top.
pub fn text(parts: [u8; 2]) -> String {
    const ACROSS: [&str; 8] = [
        "",
        "left",
        "center",
        "span-left",
        "right",
        "",
        "span-right",
        "span-all",
    ];
    const DOWN: [&str; 8] = [
        "",
        "top",
        "center",
        "span-top",
        "bottom",
        "",
        "span-bottom",
        "span-all",
    ];
    let [a, b] = parts.map(|p| usize::from(p & ALL));
    format!("{} {}", ACROSS[a], DOWN[b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_is_written_with_what_is_across_first_and_no_more_than_it_takes() {
        let read = |t: &str| canonical(&t.split(' ').collect::<Vec<_>>());
        for (given, want) in [
            ("top left", "left top"),
            ("span-all left", "left"),
            ("center left", "left center"),
            ("left center", "left center"),
            ("top center", "center top"),
            ("inline-end block-start", "block-start inline-end"),
            ("center block-end", "block-end center"),
            ("center span-all", "center span-all"),
            ("start span-all", "start span-all"),
            ("start start", "start"),
            ("self-start span-self-end", "self-start span-self-end"),
        ] {
            assert_eq!(read(given).as_deref(), Some(want), "{given}");
        }
        for bad in [
            "left right",
            "left start",
            "start self-start",
            "block-start self-inline-end",
            "self-left",
            "span-center",
            "left top left",
            "none",
        ] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }
    #[test]
    fn two_words_along_the_text_are_told_by_their_places() {
        assert_eq!(computed("block-start inline-end"), "start end");
        assert_eq!(computed("self-block-end self-inline-end"), "self-end");
        assert_eq!(computed("span-start span-all"), "span-block-start");
        assert_eq!(computed("span-all self-end"), "self-inline-end");
        assert_eq!(computed("block-start"), "block-start");
        assert_eq!(computed("left span-top"), "left span-top");
    }
    #[test]
    fn a_question_about_an_area_may_leave_an_axis_open() {
        let usual = Ways::default();
        let asks = |q: &str, taken: [u8; 2]| meets(q, taken, usual, usual);
        assert!(asks("bottom", [7, 4]) && asks("bottom", [1, 4]) && !asks("bottom", [7, 6]));
        assert!(asks("bottom span-all", [7, 4]) && !asks("bottom span-all", [1, 4]));
        assert!(asks("any", [2, 6]) && asks("any span-bottom", [2, 6]));
        assert!(asks("span-end any", [7, 6]) && !asks("end any", [7, 6]));
        assert!(asks("center", [2, 2]) && !asks("center", [2, 6]));
    }
    #[test]
    fn an_area_turns_with_the_text_only_as_far_as_its_words_say_so() {
        let usual = Ways::default();
        let back = Ways {
            upright: false,
            far: [true, false],
        };
        let upright = Ways {
            upright: true,
            far: [true, false],
        };
        let read = |t: &str, around: Ways| parts(t, around, usual);
        assert_eq!(read("top", usual), Some([7, 1]));
        assert_eq!(read("right span-bottom", back), Some([4, 6]));
        assert_eq!(read("center", usual), Some([2, 2]));
        assert_eq!(read("start end", usual), Some([4, 1]));
        assert_eq!(read("start end", back), Some([1, 1]));
        assert_eq!(read("start end", upright), Some([4, 4]));
        assert_eq!(read("self-start self-end", upright), Some([4, 1]));
        assert_eq!(read("span-x-start", back), Some([6, 7]));
        assert_eq!(read("block-end span-inline-end", back), Some([3, 4]));
        assert_eq!(read("top bottom", usual), None);
        assert_eq!(text([4, 3]), "right span-top");
    }
}
