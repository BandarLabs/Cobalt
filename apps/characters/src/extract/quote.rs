//! Chooses the sentence of the book that says best who somebody is.

use super::chapters::Paragraph;
use super::people::{Form, Person};
use super::scan::{sign, title, Mention, Scan, Sentence};
use super::words::kind;
use super::Found;

/// The most of a sentence that is quoted. A longer one is cut where the book
/// itself has a comma or a stop.
const LONGEST: usize = 210;
const SHORTEST: usize = 45;
/// Good enough to say who somebody is.
const TELLING: i32 = 7;
/// The most ways of naming somebody that are listed.
const MOST_NAMES: usize = 6;

pub fn describe(
    scan: &Scan,
    paragraphs: &[Paragraph],
    forms: &[Form],
    person: &Person,
    last: usize,
) -> Option<Found> {
    let mut mentions: Vec<(&Mention, u16)> = Vec::with_capacity(person.count);
    // "Uncle John" of chapter 8 is not John Browdie, who walks in in the
    // next: a bare name used once or twice before its owner is anybody's.
    let place = |number: &u32| scan.mentions[*number as usize].sentence;
    let entry = person
        .forms
        .iter()
        .map(|form| &forms[*form])
        .filter(|form| form.title.is_some() || form.units.len() > 1)
        .filter_map(|form| form.mentions.first().map(place))
        .min();
    let strays = |form: &Form| {
        let Some(entry) = entry.filter(|_| form.title.is_none() && form.units.len() == 1) else {
            return 0;
        };
        let before = form
            .mentions
            .partition_point(|number| place(number) < entry);
        if before < 3 && form.mentions.len() > before {
            before
        } else {
            0
        }
    };
    let mut names: Vec<(usize, u16, String, usize)> = Vec::new();
    for form in &person.forms {
        let form = &forms[*form];
        let mut first = u16::MAX;
        for number in &form.mentions[strays(form)..] {
            let mention = &scan.mentions[*number as usize];
            // "In Bennet" is a place, whoever else has the name.
            if mention.signs & sign::PLACE != 0 && form.title.is_none() {
                continue;
            }
            let chapter = scan.sentences[mention.sentence as usize].chapter;
            first = first.min(chapter);
            mentions.push((mention, chapter));
        }
        if first == u16::MAX {
            continue;
        }
        let Some(text) = written(scan, paragraphs, form) else {
            continue;
        };
        names.push((form.mentions.len(), first, text, form.units.len()));
    }
    let mut seen = vec![0_u16; last];
    for (_, chapter) in &mentions {
        if let Some(count) = seen.get_mut(usize::from(*chapter).checked_sub(1)?) {
            *count = count.saturating_add(1);
        }
    }
    // The whole name leads if the book uses it more than in passing, and the
    // name it uses most leads if it does not.
    names.sort_by_key(|(count, _, text, units)| {
        let whole = *units > 1 && *count >= 2 && (*count >= 3 || *count * 20 >= person.count);
        // "Edmund Bertram" before "Mr. Edmund Bertram".
        let plain = text.split(' ').count() == *units;
        (!whole, whole && !plain, std::cmp::Reverse(*count))
    });
    let lead = names.first()?.0;
    let mut out: Vec<(u16, String)> = Vec::new();
    for (count, chapter, text, _) in names {
        let rare = count < 2 && lead > 8 && !out.is_empty();
        if !rare && out.len() < MOST_NAMES && !out.iter().any(|(_, held)| *held == text) {
            out.push((chapter, text));
        }
    }
    mentions.sort_by_key(|(mention, _)| (mention.sentence, mention.start));
    let mut quotes = quotes(scan, paragraphs, &mentions);
    // "R. M. Renfield" is where Renfield comes in, though the book never
    // calls him all of that again.
    let met = out.iter().map(|(chapter, _)| *chapter).min()?;
    if let Some((first, words)) = quotes.first().filter(|(first, _)| *first < met) {
        let said = out.iter_mut().find(|(_, name)| words.contains(&**name));
        if let Some((chapter, _)) = said {
            *chapter = *first;
        } else {
            quotes.retain(|(chapter, _)| *chapter >= met);
        }
    }
    let met = out.iter().map(|(chapter, _)| *chapter).min()?;
    seen.iter_mut()
        .take(usize::from(met).saturating_sub(1))
        .for_each(|count| *count = 0);
    if quotes.is_empty() {
        return None;
    }
    // Somebody no other sentence names is listed without one.
    quotes.retain(|(_, text)| !insults(text));
    Some(Found {
        names: out,
        quotes,
        seen,
    })
}

/// A name as the book prints it most often.
fn written(scan: &Scan, paragraphs: &[Paragraph], form: &Form) -> Option<String> {
    let mut tally: Vec<(String, usize)> = Vec::new();
    for number in form.mentions.iter().take(60) {
        let mention = &scan.mentions[*number as usize];
        let sentence = scan.sentences[mention.sentence as usize];
        let text = &paragraphs[sentence.paragraph as usize].text;
        let name = text.get(mention.start as usize..mention.end as usize)?;
        // Only where nothing was taken off its front.
        if mention.units().len() != form.units.len() {
            continue;
        }
        let name = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace('\u{2019}', "'");
        let name = match form.title {
            Some(number) if !name.contains(" of ") => {
                // The title as the book itself writes it, "M." or "Monsieur".
                let before = text[..mention.start as usize]
                    .split_whitespace()
                    .next_back();
                let printed = before
                    .unwrap_or_default()
                    .trim_start_matches(|letter: char| !letter.is_alphabetic());
                let mut letters = printed.chars();
                let first = letters.next().is_some_and(char::is_uppercase);
                let plain = printed == "M." || letters.next().is_some_and(char::is_lowercase);
                if first && plain {
                    format!("{printed} {name}")
                } else {
                    format!("{} {name}", titled(title(number).0))
                }
            }
            _ => name,
        };
        match tally.iter_mut().find(|(held, _)| *held == name) {
            Some((_, count)) => *count += 1,
            None => tally.push((name, 1)),
        }
    }
    // The first of the most used, as max_by_key takes the last.
    let most = tally.iter().map(|(_, count)| *count).max()?;
    tally
        .into_iter()
        .find(|(_, count)| *count == most)
        .map(|(name, _)| name)
}

/// A title as it is printed before a name.
fn titled(word: &str) -> String {
    match word {
        "mr" => "Mr.".to_owned(),
        "mrs" => "Mrs.".to_owned(),
        "doctor" => "Dr.".to_owned(),
        "reverend" => "Rev.".to_owned(),
        _ => {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
    }
}

/// What a sentence that only calls somebody, or heads a letter, is worth.
const EMPTY: i32 = -6;

struct Choice {
    score: i32,
    chapter: u16,
    text: String,
}

fn quotes(
    scan: &Scan,
    paragraphs: &[Paragraph],
    mentions: &[(&Mention, u16)],
) -> Vec<(u16, String)> {
    let Some(first) = mentions.first().map(|(_, chapter)| *chapter) else {
        return Vec::new();
    };
    let mut best: Option<Choice> = None;
    let mut later: Option<Choice> = None;
    for (index, (mention, chapter)) in mentions.iter().enumerate() {
        // A book has long told a reader who somebody is by their fortieth
        // mention, and what it says after that is news and not introduction.
        if *chapter > first && index > 40 {
            break;
        }
        let sentence = scan.sentences[mention.sentence as usize];
        let text = &paragraphs[sentence.paragraph as usize].text;
        let mut score = telling(scan, text, sentence, mention);
        score -= i32::try_from(index.min(12) / 4).unwrap_or(0);
        let slot = if *chapter == first {
            &mut best
        } else {
            &mut later
        };
        if slot.as_ref().is_some_and(|held| held.score >= score) {
            continue;
        }
        if let Some(text) = clause(text, sentence, mention) {
            *slot = Some(Choice {
                score,
                chapter: *chapter,
                text,
            });
        }
    }
    let mut out = Vec::new();
    let first = best.as_ref().map_or(i32::MIN, |best| best.score);
    let later = later.filter(|later| {
        first < TELLING && (later.score >= TELLING || first < 0 && later.score > first)
    });
    // "My dear Jack," is where he comes in, and says nothing of him.
    let best = best.filter(|_| first > EMPTY || later.is_none());
    out.extend(best.map(|choice| (choice.chapter, choice.text)));
    out.extend(later.map(|choice| (choice.chapter, choice.text)));
    out
}

/// Whether a sentence has a word in it that is only ever an insult to a
/// people. Old novels use them, and a list that has a dozen other sentences to
/// introduce somebody by need not.
fn insults(text: &str) -> bool {
    text.split(|letter: char| !letter.is_alphabetic())
        .map(str::to_lowercase)
        .any(|word| {
            word.starts_with("nigg") && !word.starts_with("niggar")
                || matches!(
                    word.trim_end_matches('s'),
                    "darky" | "darkey" | "darkie" | "sheeny" | "kike" | "coon"
                )
        })
}

/// How much a sentence says about the person it names.
fn telling(scan: &Scan, text: &str, sentence: Sentence, mention: &Mention) -> i32 {
    let start = sentence.start as usize;
    let end = (sentence.end as usize).min(text.len());
    let mut score = 0;
    if mention.start == u32::MAX {
        return -20;
    }
    let (Some(before), Some(after)) = (
        text.get(start..mention.start as usize),
        text.get(mention.end as usize..end),
    ) else {
        return -20;
    };
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|word| !word.is_empty())
            .take(60)
            .map(str::to_lowercase)
            .collect()
    };
    let kinds = |word: &str| -> u32 { scan.kinds(word) };
    let ahead = words(after);
    let behind = words(before);
    let next = ahead.first().map_or("", String::as_str);
    let then = ahead.get(1).map_or("", String::as_str);
    // "Mr. Collins, a tall heavy-looking young man", "Mrs. Long's nephew".
    if after.starts_with(',') {
        if matches!(
            next,
            "a" | "an" | "the" | "his" | "her" | "my" | "their" | "our" | "one" | "who" | "whose"
        ) {
            score += 4;
        } else if kinds(next) & (kind::KIN | kind::LOOKS) != 0 {
            score += 3;
        }
    }
    if matches!(next, "was" | "is")
        && matches!(
            then,
            "a" | "an" | "the" | "one" | "his" | "her" | "about" | "not" | "so"
        )
    {
        score += 4;
    }
    if next == "was" || next == "had" {
        score += 1;
    }
    if mention.signs & sign::NAMED != 0 {
        score += 4;
    }
    if mention.signs & sign::KIN != 0 {
        score += 3;
    }
    if mention.signs & sign::WHO != 0 {
        score += 2;
    }
    let near = ahead.iter().take(18).chain(behind.iter().rev().take(10));
    let told = near
        .filter(|word| kinds(word) & (kind::LOOKS | kind::KIN) != 0)
        .count();
    score += i32::try_from(told.min(4)).unwrap_or(0);
    if sentence.speech {
        score -= 1;
    }
    if text[start..end].contains('?') {
        score -= 2;
    }
    if end - start < SHORTEST {
        score -= 3;
    }
    // "Mr. Jarndyce," he went on.
    if after.starts_with([',', '!', '?']) && after[1..].starts_with(['"', '\u{201d}']) {
        score -= 4;
    }
    let whole = text[start..end].trim_end_matches(['"', '\u{201d}', ' ', '\n']);
    if behind.last().is_some_and(|word| word == "dear") && end - start < 2 * SHORTEST
        || !whole.ends_with(['.', '!', '?'])
        || matches!(
            behind.first().map(String::as_str),
            Some("letter" | "telegram")
        )
    {
        score += EMPTY;
    }
    if mention.title.is_some() {
        score += 1;
    }
    if insults(whole) {
        score -= 20;
    }
    score
}

/// The sentence, or as many of its clauses round the name as fit, exactly as
/// the book has them, with a mark where something is left out.
fn clause(text: &str, sentence: Sentence, mention: &Mention) -> Option<String> {
    if mention.start == u32::MAX {
        return None;
    }
    let start = sentence.start as usize;
    let end = (sentence.end as usize).min(text.len());
    let whole = text.get(start..end)?;
    let lead = whole.len() - whole.trim_start().len();
    let (mut start, end) = (start + lead, start + whole.trim_end().len());
    while text[start..end].starts_with(['\u{2014}', '-', ' ']) {
        start += text[start..].chars().next()?.len_utf8();
    }
    let name = (mention.start as usize, mention.end as usize);
    let (mut from, mut to) = (start, end);
    if to - from > LONGEST {
        // Where the sentence can be cut: after a comma or a stop.
        let mut cuts = vec![start];
        let slice = &text[start..end];
        for (at, letter) in slice.char_indices() {
            if matches!(letter, ',' | ';' | ':' | '\u{2014}') {
                let after = at + letter.len_utf8();
                let rest = &slice[after..];
                if rest.starts_with([' ', '\n', '"', '\u{201d}']) || letter == '\u{2014}' {
                    cuts.push(start + after);
                }
            }
        }
        cuts.push(end);
        let left = cuts.iter().rposition(|cut| *cut <= name.0)?;
        let right = cuts.iter().position(|cut| *cut >= name.1)?;
        let (mut left, mut right) = (left, right.max(left + 1));
        // What comes after a name says more of its owner than what is before.
        loop {
            let room = |left: usize, right: usize| cuts[right] - cuts[left] <= LONGEST;
            if right + 1 < cuts.len() && room(left, right + 1) {
                right += 1;
            } else if left > 0 && room(left - 1, right) {
                left -= 1;
            } else {
                break;
            }
        }
        from = cuts[left];
        to = cuts[right];
        if to - from > LONGEST {
            // One long clause with no stop in it is cut between two words.
            let space = |at: usize| text[at..].find([' ', '\n']).map(|ahead| at + ahead);
            if name.0 > from + LONGEST / 2 {
                from = space(floor(text, name.0 - LONGEST / 2))?.min(name.0);
            }
            let stop = floor(text, from + LONGEST);
            to = to.min(
                text[..stop]
                    .rfind([' ', '\n'])
                    .filter(|at| *at > name.1)
                    .unwrap_or(name.1),
            );
        }
    }
    let body = text
        .get(from..to)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let body = body.replace("--", "\u{2014}");
    let mut body = quoted(&body);
    if from > start {
        body.insert(0, '\u{2026}');
    }
    if to < end {
        let kept = body
            .trim_end_matches([',', ';', ':', '\u{2014}', ' '])
            .len();
        body.truncate(kept);
        body.push('\u{2026}');
    }
    (body.len() > 12).then_some(body)
}

fn floor(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The speech marks turned the right way, and closed where the cut left one
/// open.
fn quoted(text: &str) -> String {
    let text = text.trim_start_matches(['\u{201d}', ' ', ',']);
    let mut out = String::with_capacity(text.len() + 8);
    let mut open = false;
    let mut lost = false;
    for (at, letter) in text.char_indices() {
        let opens = match letter {
            '\u{201c}' => true,
            '\u{201d}' => false,
            '"' => {
                // An opening mark has a word after it and none before it.
                let before = text[..at].chars().next_back();
                let after = text[at + 1..].chars().next();
                before.is_none_or(|c| c.is_whitespace() || c == '\u{2014}' || c == '(')
                    && after.is_some_and(|c| !c.is_whitespace())
            }
            _ => {
                out.push(letter);
                continue;
            }
        };
        if !opens && !open {
            lost = true;
        }
        open = opens;
        out.push(if opens { '\u{201c}' } else { '\u{201d}' });
    }
    if lost {
        out.insert(0, '\u{201c}');
    }
    if open {
        out.push('\u{201d}');
    }
    out
}
