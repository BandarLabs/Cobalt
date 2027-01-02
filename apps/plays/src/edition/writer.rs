//! Writes a play in the app's own form, once its speakers are known: what is
//! said, what is a direction, and what is verse.

use super::{
    depth, heading, is_capitals, numeral, raised, Edition, Reading, Speakers, Style, MARKS,
};
use std::fmt::Write as _;

pub(super) struct Writer<'a> {
    pub(super) reading: Reading,
    pub(super) same: &'a [(&'a str, &'a str)],
    /// Whether the play has verse in it, and whether it is mostly verse.
    pub(super) has_verse: bool,
    /// The letters of the title, which many books print again over the play.
    title: String,
    has_spoken: bool,
    pub(super) act: Option<u32>,
}

impl<'a> Writer<'a> {
    pub(super) fn new(edition: &Edition<'a>, lines: &[&str]) -> Self {
        let mut text = String::new();
        let _ = writeln!(
            text,
            "#title\t{}\n#author\t{}",
            edition.title, edition.author
        );
        if !edition.translator.is_empty() {
            let _ = writeln!(text, "#translator\t{}", edition.translator);
        }
        for (name, about) in edition.persons {
            if !about.is_empty() {
                let _ = writeln!(text, "#part\t{name}\t{about}");
            }
        }
        Self {
            reading: Reading {
                text,
                ..Reading::default()
            },
            same: edition.same,
            has_verse: verse_share(lines) >= 25,
            title: letters(edition.title),
            has_spoken: false,
            act: None,
        }
    }

    pub(super) fn line(&mut self, mark: &str, words: &str) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        self.reading.text.push_str(mark);
        // Words that open with one of the marks this form uses are set after
        // a thin space, which is not taken for one.
        if mark.is_empty() && words.starts_with(['#', '=', '>', '@']) {
            self.reading.text.push('\u{200a}');
        }
        self.reading.text.push_str(words);
        self.reading.text.push('\n');
    }

    pub(super) fn play(&mut self, lines: &[&str], speakers: &Speakers) {
        // A book may begin its first act under the title, without a heading.
        let first = lines.iter().find_map(|line| heading(line.trim())?.act);
        if first == Some(2) {
            self.line("= ", "Act I");
        }
        let mut speaking = false;
        // Set between a name on its own line and its words.
        let mut waiting = false;
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at].trim();
            if line.is_empty()
                || line
                    .chars()
                    .all(|c| matches!(c, '*' | ' ' | '-' | '_' | '.'))
            {
                at += 1;
                continue;
            }
            if let Some(after) = persons_end(lines, at) {
                at = after;
                continue;
            }
            // The title again, before anybody has spoken. Later on it may be a
            // name on a line of its own.
            let is_title = letters(line) == self.title && is_capitals(line)
                || line.starts_with("A PLAY BY")
                || line.starts_with("A COMEDY BY");
            if is_title && !self.has_spoken && speakers.at(lines, at).is_none() {
                at += 1;
                continue;
            }
            let end = (at..lines.len())
                .find(|next| lines[*next].trim().is_empty())
                .unwrap_or(lines.len());
            if let Some(found) = self.headed(lines, at, end, speakers) {
                at = found;
                (speaking, waiting) = (false, false);
                continue;
            }
            if let Some(head) = speakers.at(lines, at) {
                let name = self.kept(&head.name);
                if !name.is_empty() {
                    let under = at + head.lines;
                    let until = speech_end(lines, under, end, speakers);
                    self.line("@", &name);
                    self.has_spoken = true;
                    let mut spoken: Vec<&str> = Vec::new();
                    let aside = if head.aside.is_empty() {
                        String::new()
                    } else {
                        format!("[{}]", head.aside)
                    };
                    let first = format!("{aside} {}", head.words);
                    if !first.trim().is_empty() {
                        spoken.push(first.trim());
                    }
                    spoken.extend(lines[under..until].iter().map(|line| line.trim()));
                    waiting = spoken.is_empty()
                        || head.words.is_empty() && spoken.len() == 1 && !aside.is_empty();
                    self.said(&spoken, !head.words.is_empty());
                    speaking = true;
                    at = until;
                    continue;
                }
            }
            let until = speech_end(lines, at + 1, end, speakers);
            let block: Vec<&str> = lines[at..until].iter().map(|line| line.trim()).collect();
            at = until;
            if waiting && !is_direction(&block) {
                self.said(&block, false);
                waiting = false;
                continue;
            }
            if is_direction(&block) || speaking && !is_verse(&block, false) && is_told(&block) {
                let words = block.join(" ");
                self.direction(&words);
                continue;
            }
            if !is_verse(&block, false) && self.act.is_some() | speaking {
                self.reading.loose += block.iter().map(|line| line.len()).sum::<usize>();
            }
            if speaking {
                self.reading.text.push_str("@\n");
                self.said(&block, false);
            } else {
                // Before anybody speaks in a scene the words say what is to be
                // seen, whether or not they are marked as a direction.
                self.direction(&block.join(" "));
            }
        }
    }

    /// The name to keep for one the edition prints. Of people who speak
    /// together each has a name of its own: `Arch. and Aim.`
    fn kept(&self, name: &str) -> String {
        let find = |name: &str| self.same.iter().find(|(from, _)| *from == name);
        if let Some((_, to)) = find(name) {
            return (*to).to_owned();
        }
        if !name.contains(" and ") {
            return name.to_owned();
        }
        let each: Vec<&str> = name
            .split(" and ")
            .map(|one| {
                let bare = one.trim_end_matches('.');
                find(one).or_else(|| find(bare)).map_or(one, |(_, to)| *to)
            })
            .filter(|one| !one.is_empty())
            .collect();
        each.join(" and ")
    }

    /// Writes the heading at `at`, if there is one, and says what comes after.
    pub(super) fn headed(
        &mut self,
        lines: &[&str],
        at: usize,
        end: usize,
        speakers: &Speakers,
    ) -> Option<usize> {
        let line = lines[at].trim();
        let heading = heading(line)?;
        if !heading.named.is_empty() {
            // "PROLOGUE." with words right under it is somebody speaking.
            if end > at + 1 && speakers.style == Style::Alone {
                return None;
            }
            self.line("= ", heading.named);
            return Some(at + 1);
        }
        // Where the scene is laid may run on over the lines under it.
        let mut place = heading.place.clone();
        let mut next = at + 1;
        while next < end
            && speakers.at(lines, next).is_none()
            && self::heading(lines[next].trim()).is_none()
            && next < at + 6
        {
            place.push(' ');
            place.push_str(lines[next].trim());
            next += 1;
        }
        let place = marks(place.trim_matches(|c: char| {
            matches!(
                c,
                '.' | ':' | ',' | '-' | '—' | ' ' | ';' | '_' | '(' | ')' | '[' | ']' | '='
            )
        }))
        .replace('_', "");
        let place = if is_capitals(&place) {
            place.split(' ').map(raised).collect::<Vec<_>>().join(" ")
        } else {
            place
        };
        if let Some(act) = heading.act {
            // Some editions print the act again over each of its scenes.
            if self.act != Some(act) {
                self.line("= ", &format!("Act {}", numeral(act)));
            }
            self.act = Some(act);
        }
        if let Some(scene) = heading.scene {
            let label = format!("Scene {}", numeral(scene));
            if place.is_empty() {
                self.line("== ", &label);
            } else if place.chars().count() > 90 {
                // A place this long is a description of the stage.
                self.line("== ", &label);
                self.line("> ", &place);
            } else {
                self.line("== ", &format!("{label}. {place}."));
            }
        } else if !place.is_empty() {
            self.line("> ", &place);
        }
        Some(next)
    }

    pub(super) fn direction(&mut self, words: &str) {
        let words = marks(words).replace('_', "");
        let words = words
            .trim_start_matches(['(', '[', ' '])
            .trim_end_matches([')', ']', ' ']);
        if matches!(words.trim_end_matches(['.', ':']), "SCENE" | "Scene") {
            return;
        }
        self.line("> ", &closed(words));
    }

    /// One speech, or a part of one: prose joined into a paragraph, verse line
    /// by line.
    pub(super) fn said(&mut self, lines: &[&str], run_in: bool) {
        let lines: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            return;
        }
        let verse = if self.has_verse {
            is_verse(&lines, run_in)
        } else {
            lines.len() >= 4 && is_verse(&lines, run_in)
        };
        if verse {
            let joined = without_breaks_in_brackets(&lines);
            for line in leaning(joined.split('\n')) {
                self.line("", &closed(&marks(&line)));
            }
        } else {
            self.line("", &closed(&marks(&lines.join(" "))));
        }
    }
}

/// The line after the last one of a speech that starts before `from`.
pub(super) fn speech_end(lines: &[&str], from: usize, to: usize, speakers: &Speakers) -> usize {
    (from..to)
        .find(|at| {
            let line = lines[*at];
            speakers.at(lines, *at).is_some()
                || heading(line.trim()).is_some_and(|heading| heading.named.is_empty())
                || is_entrance(line)
                || is_entrance(lines[*at - 1])
        })
        .unwrap_or(to)
}

/// A line that brings somebody on or takes them off, set apart from the
/// speech it is printed among.
pub(super) fn is_entrance(line: &str) -> bool {
    let indent = line.len() - line.trim_start().len();
    let bare = line.trim().trim_start_matches(['_', '[', '(']);
    let word = bare.split([' ', '.', ',', '_']).next().unwrap_or_default();
    matches!(
        word,
        "Enter"
            | "Exit"
            | "Exeunt"
            | "Re-enter"
            | "ENTER"
            | "EXIT"
            | "EXEUNT"
            | "RE-ENTER"
            | "Manet"
    ) && (indent >= 6
        || line.trim_start().starts_with(['_', '['])
        || bare.ends_with('.') && bare.len() < 40)
}

/// A paragraph that is a direction by the marks round it or by its first word.
pub(super) fn is_direction(block: &[&str]) -> bool {
    let first = block.first().copied().unwrap_or_default();
    let last = block.last().copied().unwrap_or_default();
    if is_entrance(first) {
        return true;
    }
    let first = first.trim_start_matches(['_', '=']);
    let last = last.trim_end_matches(['_', '.', '=']);
    if first.starts_with(['(', '[']) {
        // The bracket a direction ends with was often left out.
        let whole = block.join(" ");
        return last.ends_with([')', ']']) || !whole.contains([')', ']']);
    }
    let whole = block.join(" ");
    let italic = whole.starts_with('_')
        && whole.trim_end_matches(['.', ')', ']']).ends_with('_')
        && whole.matches('_').count() == 2;
    let lower = first.to_lowercase();
    let word = lower
        .split([' ', '.', ',', ':', '-', '—'])
        .next()
        .unwrap_or_default();
    italic
        || matches!(
            word,
            "curtain"
                | "tableau"
                | "scene"
                | "flourish"
                | "alarum"
                | "alarums"
                | "sennet"
                | "exeunt"
        )
        || lower.starts_with("the curtain")
        || lower.starts_with("the scene")
}

/// A paragraph of prose without a mark that speaks of nobody as `I` or `you`
/// and says what somebody does. Many editions set their directions so.
pub(super) fn is_told(block: &[&str]) -> bool {
    let whole = block.join(" ");
    let mut told = false;
    for word in whole.split(|c: char| !c.is_alphabetic() && c != '\'' && c != '’') {
        match word.split(['\'', '’']).next().unwrap_or_default() {
            "I" | "me" | "my" | "My" | "you" | "You" | "your" | "Your" | "we" | "We" | "us"
            | "our" | "Our" | "thou" | "Thou" | "thee" | "thy" | "Thy" | "ye" | "mine"
            | "yours" => return false,
            "He" | "She" | "They" | "The" | "he" | "she" | "they" | "his" | "her" | "their"
            | "him" | "them" | "the" => told = true,
            word => told |= word.chars().count() > 2 && is_capitals(word),
        }
    }
    told && !whole.contains(['?', '"', '“'])
}

/// The share, in hundredths, of longer paragraphs whose every line opens with
/// a capital.
pub(super) fn verse_share(lines: &[&str]) -> usize {
    let (mut verse, mut all) = (0, 0);
    for block in lines.split(|line| line.trim().is_empty()) {
        if block.len() < 4 {
            continue;
        }
        let block: Vec<&str> = block.iter().map(|line| line.trim()).collect();
        all += 1;
        verse += usize::from(is_verse(&block[1..], false));
    }
    if all == 0 {
        0
    } else {
        verse * 100 / all
    }
}

/// Each line of verse opens as a line does. A second line of wrapped prose
/// nearly always opens with a small letter.
pub(super) fn is_verse(lines: &[&str], run_in: bool) -> bool {
    let longest = if run_in { 78 } else { 68 };
    lines.len() > 1
        && lines[..lines.len() - 1]
            .iter()
            .all(|line| line.chars().count() <= longest)
        && lines[1..].iter().all(|line| {
            let open = line.trim_start_matches(['_', '(', '‘', '“', '"', '\'', '—', '-', ' ', '[']);
            open.starts_with(|c: char| !c.is_lowercase())
        })
}

/// A direction may run over the end of a line of verse. Its lines are joined
/// so that each bracket opens and closes on one.
pub(super) fn without_breaks_in_brackets(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut open = 0;
    for line in lines {
        if !out.is_empty() {
            out.push(if open > 0 { ' ' } else { '\n' });
        }
        out.push_str(line);
        open = depth(open, line);
        // One that is never closed ends with its line.
        if open > 0 && !lines.iter().any(|line| line.contains(']')) {
            open = 0;
        }
    }
    out
}

/// Closes a run of italic at the end of each line and opens it on the next.
pub(super) fn leaning<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut inside = false;
    lines
        .map(|line| {
            let mut line = if inside {
                format!("_{line}")
            } else {
                line.to_owned()
            };
            inside = line.matches('_').count() % 2 == 1;
            if inside {
                line.push('_');
            }
            line
        })
        .collect()
}

/// Gives a bracket or a run of italic its missing end, or takes away the one
/// that has no beginning.
pub(super) fn closed(words: &str) -> String {
    let mut out = String::with_capacity(words.len() + 1);
    let mut open = 0_usize;
    for character in words.chars() {
        match character {
            '[' => open += 1,
            ']' if open == 0 => continue,
            ']' => open -= 1,
            _ => {}
        }
        out.push(character);
    }
    for _ in 0..open {
        out.push(']');
    }
    if out.matches('_').count() % 2 == 1 {
        if let Some(at) = out.rfind('_') {
            out.remove(at);
        }
    }
    out
}

/// The dashes, dots and quotation marks of print, where a file has those of a
/// typewriter. No word is changed.
pub fn marks(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut bracket = 0_usize;
    let letters: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < letters.len() {
        let character = letters[at];
        let before = out.chars().next_back();
        let opening = before
            .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '—' | '[' | '_' | '“' | '‘'));
        match character {
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '-' if letters.get(at + 1) == Some(&'-') => {
                while letters.get(at + 1) == Some(&'-') {
                    at += 1;
                }
                out.push('—');
            }
            '"' => out.push(if opening { '“' } else { '”' }),
            '\'' => {
                let word: String = letters[at + 1..]
                    .iter()
                    .take_while(|c| c.is_alphabetic())
                    .collect::<String>()
                    .to_lowercase();
                // A word that has lost its beginning takes the mark that
                // stands for what is missing.
                let is_cut = matches!(
                    word.as_str(),
                    "tis"
                        | "twas"
                        | "twere"
                        | "twill"
                        | "twould"
                        | "em"
                        | "gainst"
                        | "scape"
                        | "t"
                        | "twixt"
                        | "tween"
                        | "bout"
                        | "cause"
                        | "tother"
                        | "gin"
                );
                let starts = letters.get(at + 1).is_some_and(|c| c.is_alphanumeric());
                out.push(if opening && starts && !is_cut {
                    '‘'
                } else {
                    '’'
                });
            }
            '.' if dots(&letters, at) > 0 => {
                at = dots(&letters, at);
                if out.ends_with(' ') && out.trim_end().ends_with(|c: char| c.is_alphanumeric()) {
                    out.pop();
                }
                out.push('…');
                continue;
            }
            '[' => {
                bracket += 1;
                out.push('[');
            }
            ']' => {
                bracket = bracket.saturating_sub(1);
                out.push(']');
            }
            // All of a direction is set in italic, so marks for it inside one
            // say nothing more. Bold and spacing have no use here at all.
            '_' if bracket > 0 => {}
            '=' | '+' => {}
            c => out.push(c),
        }
        at += 1;
    }
    out.trim().to_owned()
}

/// Where three dots or more that begin at `at` end, or nothing.
pub(super) fn dots(letters: &[char], at: usize) -> usize {
    let mut count = 0;
    let mut end = at;
    let mut next = at;
    while next < letters.len() && (letters[next] == '.' || letters[next] == ' ') {
        if letters[next] == '.' {
            count += 1;
            end = next + 1;
        }
        next += 1;
    }
    if count >= 3 {
        end
    } else {
        0
    }
}

fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The line after a list of the persons that starts here. Some books print it
/// between the prologue and the first act. It ends at a heading, or where the
/// page of the book did.
fn persons_end(lines: &[&str], at: usize) -> Option<usize> {
    let line = lines[at].trim().trim_matches(MARKS);
    let is_list = matches!(
        letters(line).as_str(),
        "dramatispersonae" | "dramatispersonæ" | "personsrepresented" | "characters"
    );
    if !is_list || line.contains(char::is_lowercase) {
        return None;
    }
    let (mut listed, mut empty) = (0, 0);
    for (next, line) in lines.iter().enumerate().skip(at + 1).take(90) {
        let line = line.trim();
        if line.is_empty() {
            empty += 1;
            continue;
        }
        let is_over = heading(line).is_some() || line.starts_with("SCENE") || empty >= 3;
        if listed > 1 && is_over {
            return Some(next);
        }
        listed += 1;
        empty = 0;
    }
    Some(at + 1)
}
