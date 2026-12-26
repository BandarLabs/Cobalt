//! How a printed play names its speakers, and who is speaking in a line of it.

use super::heading;
use std::collections::{BTreeMap, BTreeSet};

/// The longest name that is taken for one.
pub(super) const MAX_NAME: usize = 40;

/// How a file names its speakers.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Style {
    /// `HAMLET.` alone on a line.
    Alone,
    /// `HAMLET. Words` or `HAMLET [aside]: Words`.
    Capitals,
    /// `_Ham._ Words` or `=Hamlet.= Words`.
    Marked,
    /// `Ham. Words`, with nothing to set the name apart.
    Plain,
    /// `Hamlet: Words`.
    Colon,
    /// `_Hamlet._` or `Hamlet:` alone on a line, in small letters.
    Apart,
}

/// A speaker found at the head of a line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Head {
    pub(super) name: String,
    /// The direction between the name and the words.
    pub(super) aside: String,
    pub(super) words: String,
    /// The lines of the file it takes up. A direction after the name may run
    /// on over several.
    pub(super) lines: usize,
}

/// How this file names its speakers, and who they are.
pub(super) struct Speakers {
    pub(super) style: Style,
    /// Everybody who speaks more than once.
    pub(super) regular: BTreeSet<String>,
}

impl Speakers {
    pub(super) fn find(lines: &[&str]) -> Option<Self> {
        let mut best: Option<(usize, Self)> = None;
        for style in [
            Style::Alone,
            Style::Capitals,
            Style::Marked,
            Style::Plain,
            Style::Colon,
            Style::Apart,
        ] {
            let mut names: BTreeMap<String, usize> = BTreeMap::new();
            for at in 0..lines.len() {
                if let Some(head) = head(lines, at, style) {
                    *names.entry(head.name).or_default() += 1;
                }
            }
            // A plain word and a stop is how any sentence of one word reads,
            // so there it takes more to be a name.
            let least = if matches!(style, Style::Plain | Style::Colon | Style::Apart) {
                4
            } else {
                2
            };
            names.retain(|_, count| *count >= least);
            let mut found: usize = names.values().sum();
            if style == Style::Plain {
                found = found * 2 / 3;
            }
            if found >= 6 && best.as_ref().is_none_or(|(most, _)| found > *most) {
                let regular = names.into_keys().collect();
                best = Some((found, Self { style, regular }));
            }
        }
        best.map(|(_, speakers)| speakers)
    }

    pub(super) fn at(&self, lines: &[&str], at: usize) -> Option<Head> {
        if at > 0 && breaks_off(lines[at - 1]) {
            return None;
        }
        let found = head(lines, at, self.style).filter(|head| match self.style {
            Style::Plain | Style::Colon | Style::Apart => self.regular.contains(&head.name),
            _ => true,
        });
        // A file that sets names on lines of their own puts one in front of
        // the words now and then, and the other way about.
        let other = match self.style {
            Style::Alone => Some(Style::Capitals),
            Style::Capitals | Style::Marked => Some(Style::Alone),
            Style::Plain | Style::Colon | Style::Apart => None,
        };
        found
            .or_else(|| {
                let other = head(lines, at, other?)?;
                self.regular.contains(&other.name).then_some(other)
            })
            .or_else(|| self.known(lines, at))
    }

    /// A paragraph that opens with the name of somebody who speaks all through
    /// the play, however this once it is set: `DE Levis. Then I think`.
    pub(super) fn known(&self, lines: &[&str], at: usize) -> Option<Head> {
        let line = lines[at].trim();
        let is_first = at == 0 || lines[at - 1].trim().is_empty();
        // The first name of an act may be in italic where the rest are in
        // capitals: `_Orestes_` on a line of its own.
        if is_first && self.style == Style::Alone && line.starts_with(MARKS) {
            let name = tidy(line.trim_matches(MARKS).trim_end_matches('.'));
            if self.regular.contains(&name) {
                return Some(found(&name, "", ""));
            }
        }
        if !is_first || !line.starts_with(|c: char| c.is_uppercase() || MARKS.contains(&c)) {
            return None;
        }
        let end = line
            .find(['.', ':', '[', '('])
            .filter(|end| *end <= MAX_NAME)?;
        let name = tidy(line[..end].trim().trim_matches(MARKS));
        if !self.regular.contains(&name) {
            return None;
        }
        let (whole, used) = if line[end..].starts_with(['[', '(']) {
            with_bracket(lines, at, line, end)?
        } else {
            (line.to_owned(), 1)
        };
        let (aside, words) = after_name(&whole[end..])?;
        if words.is_empty() && aside.is_empty() {
            return None;
        }
        Some(Head {
            lines: used,
            ..found(&name, aside, words)
        })
    }
}

/// Marks an edition puts round a name: italic, bold, spaced or underlined.
pub(super) const MARKS: [char; 4] = ['_', '=', '+', '*'];

/// The speaker a line opens a speech for.
pub(super) fn head(lines: &[&str], at: usize, style: Style) -> Option<Head> {
    let line = lines[at].trim();
    if line.is_empty() || heading(line).is_some() {
        return None;
    }
    if let Some(head) = headed_by(lines, at, line, style) {
        return Some(head);
    }
    // "AUGUSTUS [putting aside his paper and" goes on to the bracket's end.
    let open = line.find(['[', '(']).filter(|open| *open <= MAX_NAME + 4)?;
    if open == 0 {
        return None;
    }
    let (whole, used) = with_bracket(lines, at, line, open)?;
    let mut head = headed_by(lines, at + used - 1, &whole, style)?;
    head.lines = used;
    Some(head)
}

/// A line joined with the ones after it up to the end of the bracket that
/// opens in it at `open`, and how many lines that is.
pub(super) fn with_bracket(
    lines: &[&str],
    at: usize,
    line: &str,
    open: usize,
) -> Option<(String, usize)> {
    let close = if line[open..].starts_with('[') {
        ']'
    } else {
        ')'
    };
    let mut whole = line.to_owned();
    if line[open..].contains(close) {
        return Some((whole, 1));
    }
    for (more, next) in lines[at + 1..].iter().take(12).enumerate() {
        let next = next.trim();
        if next.is_empty() {
            return None;
        }
        whole.push(' ');
        whole.push_str(next);
        if next.contains(close) {
            return Some((whole, more + 2));
        }
    }
    None
}

pub(super) fn headed_by(lines: &[&str], at: usize, line: &str, style: Style) -> Option<Head> {
    match style {
        Style::Alone => alone(lines, at, line),
        Style::Capitals => capitals(line),
        Style::Marked => marked(line),
        Style::Plain => plain(line),
        Style::Apart => apart(lines, at, line),
        Style::Colon => {
            let (name, words) = line.split_once(':')?;
            // "Dina (without looking up): But are there not" and "Dina: But".
            let (name, aside) = if name.ends_with([')', ']']) {
                name.split_at(name.find(['(', '['])?)
            } else {
                (name, "")
            };
            let name = name.trim().trim_matches(MARKS);
            let few = name.split_whitespace().count() <= 4;
            let is_somebody = is_name(name) && starts_high(name) && !is_word_of_the_stage(name);
            (few && is_somebody && !words.trim().is_empty())
                .then(|| found(name, inside(aside), words))
        }
    }
}

pub(super) fn found(name: &str, aside: &str, words: &str) -> Head {
    Head {
        name: tidy(name),
        aside: aside.to_owned(),
        words: words.trim_start().to_owned(),
        lines: 1,
    }
}

pub(super) fn alone(lines: &[&str], at: usize, line: &str) -> Option<Head> {
    let (name, aside) = match line.find(['(', '[']) {
        Some(from) if from > 0 && line.trim_end_matches(['_', '.', ':']).ends_with([')', ']']) => {
            line.split_at(from)
        }
        Some(_) => return None,
        None => (line, ""),
    };
    let name = name.trim().trim_matches(MARKS);
    let name = name.trim_end_matches(['.', ':', ',']).trim_matches(MARKS);
    if !is_name(name) || !is_capitals(without_courtesy(name)) || is_word_of_the_stage(name) {
        return None;
    }
    // Somebody has to say something. The words are under the name, or after
    // one empty line in the files that leave one everywhere.
    let next = lines[at + 1..]
        .iter()
        .take(2)
        .find(|line| !line.trim().is_empty())?;
    if heading(next.trim()).is_some() {
        return None;
    }
    Some(found(name, inside(aside), ""))
}

pub(super) fn apart(lines: &[&str], at: usize, line: &str) -> Option<Head> {
    let italic = line
        .strip_prefix('_')
        .and_then(|rest| rest.trim_end_matches('.').strip_suffix('_'));
    let name = match italic {
        Some(name) => name.trim_end_matches(['.', ':']),
        None => line.strip_suffix(':')?,
    };
    let few = name.split_whitespace().count() <= 4;
    if !few || !is_name(name) || !starts_high(name) || is_word_of_the_stage(name) {
        return None;
    }
    let is_said = lines[at + 1..]
        .iter()
        .take(2)
        .any(|line| !line.trim().is_empty());
    is_said.then(|| found(name, "", ""))
}

pub(super) fn capitals(line: &str) -> Option<Head> {
    let line = line.trim_start_matches(MARKS);
    // "Miss EYNSFORD HILL [going to him] How do you do?"
    let bare = without_courtesy(line);
    if bare.len() < line.len() && starts_capitals(bare) {
        let mut head = capitals(bare)?;
        head.name = format!("{}{}", &line[..line.len() - bare.len()], head.name);
        return Some(head);
    }
    // The name goes on for as long as the letters are capitals.
    let mut end = 0;
    for (offset, character) in line.char_indices() {
        // "MARTHY--Coal" has a dash after the name and not a double name.
        if line[offset..].starts_with("--") {
            break;
        }
        let goes_on = character.is_uppercase()
            || character.is_ascii_digit()
            || character == 'c' && is_mac(&line[..offset], &line[offset + 1..])
            || matches!(character, ' ' | '.' | '\'' | '’' | '-' | '&' | ',')
            || line[..offset].ends_with(|c: char| c.is_ascii_digit()) && character.is_alphabetic()
            || line[offset..].starts_with("and ") && line[..offset].ends_with(' ')
            || (line[..offset].ends_with(" a") || line[..offset].ends_with(" an"))
                && line[offset - 1..].contains("nd ")
                && matches!(character, 'n' | 'd');
        if !goes_on {
            break;
        }
        end = offset + character.len_utf8();
    }
    let run = &line[..end];
    // "MRS. ALVING. Yes." has a stop inside the name, and "HAMLET. O God."
    // has a capital after it.
    let stop = name_end(run, line)?;
    let name = &line[..stop];
    let rest = &line[stop..];
    let name_only = name.trim().trim_end_matches(['.', ',', '-']);
    if !is_name(name_only) || !is_capitals(name_only) || is_word_of_the_stage(name_only) {
        return None;
    }
    let (aside, words) = after_name(rest)?;
    // "WILLIAM WHITE _is standing by the window_" is told of him.
    let runs_on = !name.ends_with(['.', ':', ',', '-'])
        && !rest
            .trim_start()
            .starts_with(['.', ':', ',', '-', '\u{2014}', '[', '('])
        && words
            .trim_start_matches(MARKS)
            .starts_with(char::is_lowercase);
    (!runs_on && (!words.is_empty() || !aside.is_empty())).then(|| found(name_only, aside, words))
}

/// Where the name ends in a run of capitals at the head of a line.
pub(super) fn name_end(run: &str, line: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = run[from..].find('.').map(|at| from + at) {
        let word = run[..at].rsplit(' ').next().unwrap_or_default();
        let rest = &run[at + 1..];
        let is_title = is_courtesy(word);
        // "MRS. I never" is somebody with a short name and a short word.
        let next_word = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphabetic())
            .count();
        let is_initial = next_word == 1 && rest.trim_start().chars().nth(1) == Some('.');
        // "C.-C. Oh" is a man known by two letters.
        if rest.starts_with('-') && word.chars().count() == 1 && run[at + 1..].contains('.') {
            from = at + 1;
            continue;
        }
        let goes_on = rest
            .trim_start()
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
            && (is_title && (next_word >= 2 || is_initial)
                || word.chars().filter(|c| c.is_alphabetic()).count() == 1
                    && !rest.trim_start().starts_with("I "));
        // "1ST. OFFICER." and "K. EDWARD." go on past their first stop.
        let is_marked = run[at + 1..].contains(['.', ':']);
        if goes_on && (is_marked || is_title && next_word >= 2) {
            from = at + 1;
            continue;
        }
        return Some(at);
    }
    // No stop in the capitals: the name runs up to a colon, a bracket or a
    // dash, and anything else is a sentence that starts in capitals.
    let end = run.trim_end_matches([' ', '-', ',']).len();
    let rest = line[end..].trim_start_matches([',', ' ']);
    let marked = rest.starts_with([':', '[', '(', '—', '_', '=']) || rest.starts_with("--");
    marked.then_some(end)
}

/// The direction and the words after a name: `. Words`, ` [aside]. Words`,
/// `, aside. Words`, `_ (aside)._ Words`.
pub(super) fn after_name(rest: &str) -> Option<(&str, &str)> {
    let skip = |text| str::trim_start_matches(text, ['.', ':', ',', ' ', '_', '=', '+', '*']);
    let after = skip(rest);
    if after.is_empty() {
        return Some(("", ""));
    }
    if !after.starts_with(['[', '(']) {
        let after = after
            .strip_prefix("--")
            .or_else(|| after.strip_prefix('—'))
            .unwrap_or(after);
        // Italic that opens the words belongs to them and not to the name.
        let cut = rest.len() - after.len();
        let opens = rest[..cut].ends_with('_') && after.matches('_').count() % 2 == 1;
        return Some(("", if opens { &rest[cut - 1..] } else { after }));
    }
    let close = if after.starts_with('[') { ']' } else { ')' };
    let end = after.find(close)?;
    // A direction that ends in a stop stays where it was printed.
    let words = skip(&after[end + 1..]);
    let cut = after.len() - words.len();
    let opens = after[..cut].ends_with('_')
        && !after[..cut].ends_with("._")
        && words.matches('_').count() % 2 == 1;
    let words = if opens { &after[cut - 1..] } else { words };
    Some((after[1..end].trim_matches(['_', ' ']), words))
}

pub(super) fn marked(line: &str) -> Option<Head> {
    let mark = line.chars().next().filter(|c| MARKS.contains(c))?;
    let inside_from = 1;
    let end = inside_from + line[inside_from..].find(mark)?;
    let printed = &line[inside_from..end];
    let rest = &line[end + 1..];
    // "_Delia: (At the door.)_" has the direction inside the marks.
    let halves = [": (", ". (", ": [", ". ["]
        .iter()
        .find_map(|join| printed.split_once(join));
    if let Some((name, aside)) = halves {
        let is_whole = aside.trim_end().ends_with([')', ']', '.']) && !rest.trim().is_empty();
        if is_whole && is_name(name) && starts_high(name) && !is_word_of_the_stage(name) {
            let aside = aside.trim_end().trim_end_matches([')', ']', '.']);
            return Some(found(name, aside, rest));
        }
    }
    let stopped = printed.ends_with(['.', ':'])
        || rest.starts_with(['.', ':', ',', '[', '('])
        || rest.starts_with(" [")
        || rest.starts_with(" (");
    let name = printed.trim().trim_end_matches(['.', ':', ',']);
    let few = name.split_whitespace().count() <= 5;
    if !stopped || !is_name(name) || !few || !starts_high(name) || is_word_of_the_stage(name) {
        return None;
    }
    let (aside, words) = after_name(rest)?;
    (!words.is_empty() || !aside.is_empty()).then(|| found(name, aside, words))
}

pub(super) fn plain(line: &str) -> Option<Head> {
    let mut from = 0;
    let end = loop {
        let at = from + line[from..].find(['.', '(', '['])?;
        if at > MAX_NAME {
            return None;
        }
        // "Ham. (aside). Words" and "Hamlet (aside). Words".
        if !line[at..].starts_with('.') {
            break at;
        }
        // "K. Hen. So" and "1 Cit. Speak": a stop after one letter, or before
        // another short word that has its own. "Mrs. Page (within)" has none.
        let word = line[..at].rsplit(' ').next().unwrap_or_default();
        let rest = line[at + 1..].trim_start();
        let next = rest.split(' ').next().unwrap_or_default();
        let is_title = is_courtesy(&word.to_uppercase());
        let is_short = word.chars().count() == 1 || is_title;
        let is_named = is_title && rest.contains(['.', '(', '[']) && next.chars().count() > 2;
        if is_short && starts_high(next) && (next.ends_with('.') || is_named) {
            from = at + 1;
            continue;
        }
        break at;
    };
    let name = line[..end].trim();
    let few = name.split_whitespace().count() <= 3;
    let each = name
        .split_whitespace()
        .all(|word| starts_high(word) || word.chars().all(|c| c.is_ascii_digit()) || word == "and");
    if !few || !each || !is_name(name) || is_word_of_the_stage(name) {
        return None;
    }
    let (aside, words) = after_name(&line[end..])?;
    (!words.is_empty()).then(|| found(name, aside, words))
}

pub(super) fn inside(aside: &str) -> &str {
    aside
        .trim()
        .trim_matches(['_', '.', ' '])
        .trim_matches(['(', ')', '[', ']'])
        .trim_matches(['_', '.', ' '])
}

/// "Mrs. MALAPROP" is a name in capitals, though its first word is not.
pub(super) fn without_courtesy(name: &str) -> &str {
    name.split_once(' ')
        .filter(|(word, _)| {
            matches!(
                word.trim_end_matches('.'),
                "Mrs" | "Mr" | "Miss" | "Sir" | "Lady" | "Lord" | "Dr"
            )
        })
        .map_or(name, |(_, rest)| rest)
}

pub(super) fn is_courtesy(word: &str) -> bool {
    matches!(
        word.trim_start_matches(MARKS),
        "MR" | "MRS"
            | "MS"
            | "DR"
            | "REV"
            | "ST"
            | "SIR"
            | "CAPT"
            | "COL"
            | "GEN"
            | "MME"
            | "MLLE"
            | "1ST"
            | "2ND"
            | "3RD"
            | "4TH"
            | "MAJ"
            | "SERGT"
            | "LT"
            | "PROF"
            | "HON"
    )
}

/// Whether a line stops in the middle of a sentence, so that a name at the
/// head of the next one belongs to it: "followed by the COUNTY ATTORNEY and".
pub(super) fn breaks_off(line: &str) -> bool {
    let line = line.trim().trim_end_matches(MARKS);
    let mut words = line.rsplit([' ', '_']);
    let last = words.next().unwrap_or_default();
    // "The first wrote up in his shop IF GOD GAVE THE / HAND, LET NOT MAN": a
    // motto in capitals that goes on over the end of the line.
    let is_loud = |word: &str| word.len() > 1 && word.chars().all(char::is_uppercase);
    let runs_on = is_loud(last) && words.next().is_some_and(is_loud) && words.next().is_some();
    if runs_on && line.contains(char::is_lowercase) {
        return true;
    }
    matches!(
        last,
        "and" | "the" | "of" | "to" | "with" | "by" | "from" | "a" | "an" | "The" | "as"
    ) && line.contains(' ')
}

/// Words that open a direction, or name a part of the book, and are printed
/// like a name.
pub(super) fn is_word_of_the_stage(name: &str) -> bool {
    let lower = name.to_lowercase();
    let first = lower.split([' ', ',', '.']).next().unwrap_or_default();
    matches!(
        first,
        "enter"
            | "exit"
            | "exeunt"
            | "re-enter"
            | "reenter"
            | "curtain"
            | "finis"
            | "manet"
            | "manent"
            | "act"
            | "scene"
            | "scena"
            | "scaena"
            | "end"
            | "note"
            | "notes"
            | "footnotes"
            | "footnote"
            | "flourish"
            | "alarum"
            | "sennet"
            | "tableau"
            | "contents"
            | "synopsis"
            | "costume"
            | "costumes"
            | "music"
            | "dramatis"
            | "persons"
            | "characters"
            | "introduction"
            | "preface"
            | "etc"
            | "vol"
            | "copyright"
            | "transcriber"
            | "translated"
            | "by"
            | "renewed"
    ) || lower.starts_with("here rests")
        // A year, as in "48 B. C."
        || first.parse::<u32>().is_ok_and(|number| number > 12) || lower.starts_with("the end")
        || lower.starts_with("the curtain")
        || lower.starts_with("the scene")
        || lower.starts_with("time")
        || lower.starts_with("the persons")
        || lower.chars().filter(|c| c.is_alphabetic()).count() < 2 && lower.parse::<u32>().is_err()
}

pub(super) fn is_name(name: &str) -> bool {
    (2..=MAX_NAME).contains(&name.chars().count())
        && name.chars().any(char::is_alphabetic)
        // "HAMLET'S sword" opens a sentence and not a speech.
        && !name.ends_with("'s")
        && !name.ends_with("’s")
        && name.chars().all(|character| {
            character.is_alphanumeric()
                || matches!(character, ' ' | '.' | '\'' | '’' | '-' | '&' | '#' | ',')
        })
}

/// The small letter of `McCOMAS`.
pub(super) fn is_mac(before: &str, after: &str) -> bool {
    before.ends_with('M')
        && !before[..before.len() - 1].ends_with(char::is_alphabetic)
        && starts_capitals(after)
}

pub(super) fn starts_capitals(text: &str) -> bool {
    text.chars().take(2).all(char::is_uppercase)
}

pub(super) fn is_capitals(name: &str) -> bool {
    let bare = name.replace(" and ", " ");
    let bare = if bare.contains("Mc") {
        bare.replace("Mc", "MC")
    } else {
        bare
    };
    let mut after_digit = false;
    for character in bare.chars() {
        // The letters of "1st" are small in a name in capitals.
        if character.is_lowercase() && !after_digit {
            return false;
        }
        after_digit = character.is_ascii_digit() || after_digit && character.is_alphabetic();
    }
    true
}

pub(super) fn starts_high(name: &str) -> bool {
    name.trim_start_matches(MARKS)
        .chars()
        .next()
        .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
}

/// `FIRST CLOWN` as a playbill sets it: First Clown.
pub fn tidy(name: &str) -> String {
    let name = name.trim().trim_end_matches(['.', ':', ',']);
    let name = name.replace('\'', "’").replace(MARKS, "");
    let capitals = is_capitals(&name);
    let mut words: Vec<String> = Vec::new();
    for word in name.split_whitespace() {
        if matches!(word, "AND" | "&") {
            words.push("and".to_owned());
        } else if capitals
            && matches!(word, "OF" | "THE" | "DE" | "LA" | "IN" | "TO")
            && !words.is_empty()
        {
            words.push(word.to_lowercase());
        } else if capitals {
            words.push(raised(word));
        } else {
            words.push(word.to_owned());
        }
    }
    // "Rosencrantz, Guildenstern" and "First, Second and Third" are people
    // who speak together.
    if words.len() == 1 && words[0] == "and" {
        return "And".to_owned();
    }
    if words.len() > 1 {
        let number = match words[0].trim_end_matches('.').to_lowercase().as_str() {
            "1" | "1st" => "First",
            "2" | "2d" | "2nd" => "Second",
            "3" | "3d" | "3rd" => "Third",
            "4" | "4th" => "Fourth",
            "5" | "5th" => "Fifth",
            "6" | "6th" => "Sixth",
            _ => "",
        };
        if !number.is_empty() {
            number.clone_into(&mut words[0]);
        }
    }
    words
        .join(" ")
        .replace(", and ", " and ")
        .replace(", ", " and ")
}

/// A word in capitals with only the capitals a name keeps.
pub(super) fn raised(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut high = true;
    for (at, character) in word.char_indices() {
        if high || at > 0 && word[..at].ends_with('’') && word[..at].chars().count() == 2 {
            out.push(character);
        } else {
            out.extend(character.to_lowercase());
        }
        high = matches!(character, '-' | '.');
    }
    if let Some(rest) = out.strip_prefix("Mc") {
        let mut letters = rest.chars();
        if let Some(first) = letters.next() {
            return format!("Mc{}{}", first.to_uppercase(), letters.as_str());
        }
    }
    out
}
