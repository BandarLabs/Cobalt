//! The headings of acts and scenes, in words, figures and Roman numerals.

use super::MARKS;
/// The heading of an act or a scene.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Heading {
    pub(super) act: Option<u32>,
    pub(super) scene: Option<u32>,
    /// "Prologue", where a part of the play has a name and no number.
    pub(super) named: &'static str,
    /// What follows the number, which is where the scene is laid.
    pub(super) place: String,
}

pub(super) const NUMBERS: [[&str; 5]; 16] = [
    ["first", "one", "primus", "prima", "i"],
    ["second", "two", "secundus", "secunda", "ii"],
    ["third", "three", "tertius", "tertia", "iii"],
    ["fourth", "four", "quartus", "quarta", "iv"],
    ["fifth", "five", "quintus", "quinta", "v"],
    ["sixth", "six", "sextus", "sexta", "vi"],
    ["seventh", "seven", "septimus", "septima", "vii"],
    ["eighth", "eight", "octavus", "octava", "viii"],
    ["ninth", "nine", "nonus", "nona", "ix"],
    ["tenth", "ten", "decimus", "decima", "x"],
    ["eleventh", "eleven", "", "undecima", "xi"],
    ["twelfth", "twelve", "", "duodecima", "xii"],
    ["thirteenth", "thirteen", "", "", "xiii"],
    ["fourteenth", "fourteen", "", "", "xiv"],
    ["fifteenth", "fifteen", "", "", "xv"],
    ["sixteenth", "sixteen", "", "", "xvi"],
];

pub(super) fn number(word: &str) -> Option<u32> {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    if let Ok(number) = word.parse::<u32>() {
        return (1..=60).contains(&number).then_some(number);
    }
    if word.is_empty() {
        return None;
    }
    let known = NUMBERS.iter().position(|names| names.contains(&word));
    known
        .and_then(|at| u32::try_from(at + 1).ok())
        .or_else(|| roman(word))
}

pub(super) fn roman(word: &str) -> Option<u32> {
    let mut total = 0;
    let mut last = 0;
    for letter in word.chars().rev() {
        let value = match letter {
            'i' => 1,
            'v' => 5,
            'x' => 10,
            'l' => 50,
            _ => return None,
        };
        if value < last {
            total -= value;
        } else {
            total += value;
            last = value;
        }
    }
    (1..=60).contains(&total).then_some(total)
}

pub(super) fn numeral(number: u32) -> String {
    let mut left = number;
    let mut out = String::new();
    for (value, letters) in [
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while left >= value {
            out.push_str(letters);
            left -= value;
        }
    }
    out
}

/// Whether a line is the heading of an act or a scene, and which.
pub(super) fn heading(line: &str) -> Option<Heading> {
    if line.len() > 200 {
        return None;
    }
    let bare = line.trim_matches(|c: char| MARKS.contains(&c) || matches!(c, ' ' | '[' | ']'));
    let lower = bare.to_lowercase();
    // Nearly every line is somebody's words, and is told by its first.
    let opening = lower.split([' ', '.', ',', ':', '-', '—']).next()?;
    let numbered = number(opening).is_some() && opening.chars().count() > 3;
    if !matches!(
        opening,
        "act"
            | "actus"
            | "scene"
            | "scena"
            | "scaena"
            | "scæna"
            | "sc"
            | "the"
            | "prologue"
            | "epilogue"
            | "induction"
            | "prologus"
            | "epilogus"
            | "end"
    ) && !numbered
    {
        return None;
    }
    let mut words = Words::new(&lower);
    let mut heading = Heading::default();
    let loud = !bare
        .split([' ', '.', ',', ':', '-', '—'])
        .next()
        .unwrap_or_default()
        .chars()
        .any(char::is_lowercase);
    let few = lower.split_whitespace().count() <= 4;
    if words.next_is(&["the"]) {
        words.take();
    }
    if words.next_is(&["prologue", "epilogue", "induction", "prologus", "epilogus"]) {
        let whole = lower.trim_end_matches(['.', ':']);
        if whole.contains(' ') && !whole.starts_with("the ") {
            return None;
        }
        heading.named = match words.take() {
            "epilogue" | "epilogus" => "Epilogue",
            "induction" => "Induction",
            _ => "Prologue",
        };
        return Some(heading);
    }
    // "ACT THE FIRST", "ACT I", "FIRST ACT", "ACTUS PRIMUS".
    let mut parts = 0;
    for _ in 0..2 {
        let is_act = |word: &str| matches!(word, "act" | "actus");
        let is_scene = |word: &str| matches!(word, "scene" | "scena" | "scaena" | "scæna" | "sc");
        let before = words.clone();
        let one = words.take();
        let two = words.take();
        let found = if is_act(one) || is_scene(one) {
            let two = if two == "the" { words.take() } else { two };
            number(two).map(|number| (is_act(one), number, words.clone()))
        } else if is_act(two) || is_scene(two) {
            number(one).map(|number| (is_act(two), number, words.clone()))
        } else {
            None
        };
        let Some((act, value, after)) = found else {
            words = before;
            break;
        };
        words = after;
        parts += 1;
        if act {
            heading.act = Some(value);
        } else {
            heading.scene = Some(value);
            break;
        }
    }
    if parts == 0 {
        return None;
    }
    let rest = &bare[bare.len() - words.rest.len()..];
    let punctuated = rest.is_empty() || rest.starts_with(['.', ':', ',', '-', '—', ';', '(', '[']);
    // "Act one thing and mean another" is a line of somebody's speech.
    if !(loud || few && punctuated) {
        return None;
    }
    let place = rest.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ':' | ',' | '-' | '—' | ' ' | ';' | '_' | '(' | ')' | '[' | ']'
        )
    });
    place.clone_into(&mut heading.place);
    Some(heading)
}

/// The words of a line in small letters, one at a time.
#[derive(Clone)]
pub(super) struct Words<'a> {
    rest: &'a str,
}

impl<'a> Words<'a> {
    pub(super) fn new(rest: &'a str) -> Self {
        Self { rest }
    }

    pub(super) fn take(&mut self) -> &'a str {
        let rest = self
            .rest
            .trim_start_matches([' ', '.', ',', ':', '-', '—', ';', '_']);
        let end = rest
            .find([' ', '.', ',', ':', '-', '—', ';', '_', '(', '['])
            .unwrap_or(rest.len());
        let (word, left) = rest.split_at(end);
        self.rest = left;
        word
    }

    pub(super) fn next_is(&self, wanted: &[&str]) -> bool {
        wanted.contains(&self.clone().take())
    }
}
