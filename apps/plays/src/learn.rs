//! Learning a part: the cue, then the words covered until they are asked for.
//!
//! A long speech is learned a few lines at a time, so it is taken a few lines
//! at a time here, and the end of each stretch is the cue for the next. The
//! stretches are cut by the text alone and never by the panel or the size of
//! the type, because the ones marked to go over again are saved by the place
//! they start at.

use crate::script::{tail, Kind, Script};
use std::collections::BTreeSet;
use std::ops::Range;

/// Lines of verse taken at once.
const VERSE: usize = 4;
/// Characters of prose taken at once, give or take a sentence.
const PROSE: usize = 200;
/// A few lines of the part, learned together.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub piece: usize,
    pub start: u32,
    pub end: u32,
}

/// What is said or done before a step.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Cue {
    /// Who says it. Empty when the part goes on from its own last words.
    pub name: String,
    pub words: String,
    /// Whether words were left out in front of these.
    pub cut: bool,
    /// The direction between the cue and the line, if there is one.
    pub direction: String,
}

/// The stretches of one speech, as ranges of bytes in it.
pub fn stretches(words: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in words.split_inclusive('\n') {
        lines.push(at..at + line.trim_end().len());
        at += line.len();
    }
    lines.retain(|line| !line.is_empty());
    let mut out = Vec::new();
    if lines.len() > 1 && lines.iter().all(|line| line.len() < PROSE) {
        let mut rest = lines.as_slice();
        while !rest.is_empty() {
            // Five lines are taken as five, rather than as four and then one
            // with no sense of its own.
            let take = if rest.len() <= VERSE + 1 {
                rest.len()
            } else {
                VERSE
            };
            out.push(rest[0].start..rest[take - 1].end);
            rest = &rest[take..];
        }
        return out;
    }
    for line in lines {
        prose(words, line, &mut out);
    }
    out
}

/// Cuts a paragraph at the ends of sentences, or of clauses where one
/// sentence runs on.
fn prose(words: &str, whole: Range<usize>, out: &mut Vec<Range<usize>>) {
    let mut start = whole.start;
    while start < whole.end {
        let rest = &words[start..whole.end];
        if rest.chars().count() <= PROSE + PROSE / 3 {
            out.push(start..whole.end);
            return;
        }
        let limit = rest
            .char_indices()
            .nth(PROSE)
            .map_or(rest.len(), |(offset, _)| offset);
        let window = &rest[..limit];
        let ends = |marks: &[char]| {
            window
                .match_indices(' ')
                .map(|(space, _)| space)
                .rfind(|space| {
                    window[..*space]
                        .trim_end_matches(['”', '’', ']', '_', '"'])
                        .ends_with(marks)
                })
                .filter(|space| *space * 3 > limit)
        };
        let cut = ends(&['.', '!', '?', '…'])
            .or_else(|| ends(&[';', ':', ',', '—']))
            .or_else(|| window.rfind(' '))
            .unwrap_or(limit)
            .max(1);
        out.push(start..start + rest[..cut].trim_end().len());
        start += cut;
        start += words[start..whole.end].len() - words[start..whole.end].trim_start().len();
    }
}

/// Everything a part says between two pieces, cut into steps.
pub fn steps(script: &Script, part: u16, pieces: Range<usize>) -> Vec<Step> {
    let mut out = Vec::new();
    for index in pieces {
        let Some(piece) = script.pieces.get(index) else {
            break;
        };
        if !script.is_said_by(piece, Some(part)) {
            continue;
        }
        for stretch in stretches(script.words(piece)) {
            let place = |offset: usize| piece.start + u32::try_from(offset).unwrap_or(0);
            out.push(Step {
                piece: index,
                start: place(stretch.start),
                end: place(stretch.end),
            });
        }
    }
    out
}

/// The steps of the whole part that were marked to go over again.
pub fn marked(script: &Script, part: u16, again: &BTreeSet<u32>) -> Vec<Step> {
    steps(script, part, 0..script.pieces.len())
        .into_iter()
        .filter(|step| again.contains(&step.start))
        .collect()
}

/// What to give for a step, no longer than `most` characters.
pub fn cue(script: &Script, step: &Step, most: usize) -> Cue {
    let piece = &script.pieces[step.piece];
    let own = script.words(piece);
    let into = (step.start - piece.start) as usize;
    if into > 0 {
        let before = own[..into].trim_end();
        let words = tail(before, most);
        return Cue {
            cut: words.len() < before.len(),
            words: words.to_owned(),
            ..Cue::default()
        };
    }
    let mut cue = Cue::default();
    for before in script.pieces[..step.piece].iter().rev() {
        match before.kind {
            Kind::Direction if cue.direction.is_empty() => {
                script.words(before).clone_into(&mut cue.direction);
            }
            Kind::Direction => {}
            Kind::Speech => {
                let all = script.words(before).trim_end();
                let words = tail(all, most);
                words.clone_into(&mut cue.words);
                cue.cut = words.len() < all.len();
                if let Some(voice) = script.voice_of(before) {
                    voice.name.clone_into(&mut cue.name);
                }
                break;
            }
            Kind::Act | Kind::Scene | Kind::End => break,
        }
    }
    cue
}

/// Something said or done before a line, to come in from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Before {
    /// Who says it. Empty for a direction.
    pub name: String,
    pub words: String,
}

/// The speeches and directions that lead up to the cue, the last one first.
/// They stop at the head of the scene.
pub fn before(script: &Script, step: &Step, most: usize) -> Vec<Before> {
    let mut from = step.piece;
    let is_first = step.start == script.pieces[step.piece].start;
    // The cue itself is given by [`cue`], and what came before it is wanted.
    if is_first {
        while from > 0 {
            from -= 1;
            match script.pieces[from].kind {
                Kind::Speech => break,
                Kind::Direction => {}
                Kind::Act | Kind::Scene | Kind::End => return Vec::new(),
            }
        }
    }
    script.pieces[..from]
        .iter()
        .rev()
        .take_while(|piece| matches!(piece.kind, Kind::Speech | Kind::Direction))
        .take(most)
        .map(|piece| Before {
            name: script
                .voice_of(piece)
                .filter(|_| piece.kind == Kind::Speech && piece.opens)
                .map_or_else(String::new, |voice| voice.name.clone()),
            words: script.words(piece).to_owned(),
        })
        .collect()
}
