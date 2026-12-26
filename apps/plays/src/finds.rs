//! What can be found in the text of a play itself: the stretches where only
//! two people speak, and the longest speeches.
//!
//! Both are counted, never chosen. The library's lists are made by running
//! this over every play on it, and a script the owner sends is searched on
//! the reader in the same way.

use crate::script::{Kind, Script};

/// Words an actor says in a minute. Speech on a stage is slower than talk,
/// and this is a round figure to plan by.
pub const WORDS_A_MINUTE: u32 = 150;

/// The fewest speeches and words that make a scene to work on.
const FEWEST_SPEECHES: usize = 8;
const FEWEST_WORDS: u32 = 150;
/// The fewest speeches either of the two has.
const FEWEST_EACH: usize = 3;
/// The fewest words of a long speech, a little under a minute.
const LONG: u32 = 120;

/// A stretch of one scene in which exactly two people speak.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pair {
    /// Bytes of the play it runs from and to.
    pub start: u32,
    pub end: u32,
    /// Its two parts, in the order they first speak.
    pub parts: [u16; 2],
    pub words: u32,
    /// How many speeches each of them has.
    pub speeches: [usize; 2],
}

/// One speech, with the directions in the middle of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Long {
    pub start: u32,
    pub end: u32,
    pub part: u16,
    pub words: u32,
}

/// Whole minutes, and never none.
pub const fn minutes(words: u32) -> u32 {
    let whole = (words + WORDS_A_MINUTE / 2) / WORDS_A_MINUTE;
    if whole == 0 {
        1
    } else {
        whole
    }
}

/// The words said aloud in a piece of the play: its directions are left out.
pub fn spoken(words: &str) -> u32 {
    let mut count = 0;
    let mut depth = 0_u32;
    for word in words.split_whitespace() {
        let opens = word.matches(['[', '(']).count();
        let closes = word.matches([']', ')']).count();
        if depth == 0 && opens == 0 && word.chars().any(char::is_alphanumeric) {
            count += 1;
        }
        depth = (depth + u32::try_from(opens).unwrap_or(0))
            .saturating_sub(u32::try_from(closes).unwrap_or(0));
    }
    count
}

/// One speech as the text gives it, from its name to the next.
struct Speech {
    start: u32,
    end: u32,
    parts: Vec<u16>,
    words: u32,
}

/// The most speeches of a chorus that is one actor who opens the acts. One that
/// says more than this is the crowd of the Greeks.
const FEW: usize = 10;

/// The parts that are not one person: they neither make a scene for two nor
/// have a speech for an audition.
fn crowds(script: &Script) -> Vec<bool> {
    script
        .parts
        .iter()
        .map(|part| part.name.contains("Chorus") && part.speeches > FEW)
        .collect()
}

/// The speeches between two pieces. Nobody is named for what a crowd says.
fn speeches(script: &Script, first: usize, last: usize) -> Vec<Speech> {
    let mut out: Vec<Speech> = Vec::new();
    let crowds = crowds(script);
    let is_crowd = |part: &u16| crowds.get(usize::from(*part)) == Some(&true);
    for piece in &script.pieces[first..last.min(script.pieces.len())] {
        if piece.kind != Kind::Speech {
            continue;
        }
        let words = spoken(script.words(piece));
        if let (false, Some(speech)) = (piece.opens, out.last_mut()) {
            speech.end = piece.end;
            speech.words += words;
            continue;
        }
        out.push(Speech {
            start: piece.start,
            end: piece.end,
            parts: script
                .voice_of(piece)
                .filter(|voice| !voice.parts.iter().any(is_crowd))
                .map_or_else(Vec::new, |voice| voice.parts.clone()),
            words,
        });
    }
    out
}

/// Every longest stretch of a scene in which exactly two people speak, in the
/// order of the play.
pub fn pairs(script: &Script) -> Vec<Pair> {
    let mut found = Vec::new();
    for scene in &script.scenes {
        let speeches = speeches(script, scene.first, scene.last);
        let mut from = 0;
        while from < speeches.len() {
            let mut two: Vec<u16> = Vec::new();
            let mut to = from;
            while to < speeches.len() {
                let parts = &speeches[to].parts;
                let new: Vec<u16> = parts
                    .iter()
                    .copied()
                    .filter(|part| !two.contains(part))
                    .collect();
                // Words said by a crowd bring in everybody.
                if parts.is_empty() || two.len() + new.len() > 2 {
                    break;
                }
                two.extend(new);
                to += 1;
            }
            if let Some(pair) = pair(&speeches[from..to], &two) {
                found.push(pair);
            }
            if to >= speeches.len() {
                break;
            }
            // The next stretch can begin with the last words of whoever goes
            // on speaking into it.
            let stays = |speech: &Speech| {
                !speech.parts.is_empty()
                    && !speeches[to].parts.is_empty()
                    && speech.parts == speeches[to - 1].parts
            };
            let mut next = to;
            if to > from && !speeches[to].parts.is_empty() {
                while next > from + 1 && stays(&speeches[next - 1]) {
                    next -= 1;
                }
            } else {
                next = to + 1;
            }
            from = next.max(from + 1);
        }
    }
    found
}

fn pair(speeches: &[Speech], two: &[u16]) -> Option<Pair> {
    let &[one, other] = two else {
        return None;
    };
    let by = |part: u16| {
        speeches
            .iter()
            .filter(|speech| speech.parts.contains(&part))
            .count()
    };
    let counts = [by(one), by(other)];
    let words = speeches.iter().map(|speech| speech.words).sum();
    if speeches.len() < FEWEST_SPEECHES
        || words < FEWEST_WORDS
        || counts.iter().any(|count| *count < FEWEST_EACH)
    {
        return None;
    }
    Some(Pair {
        start: speeches.first()?.start,
        end: speeches.last()?.end,
        parts: [one, other],
        words,
        speeches: counts,
    })
}

/// Every long speech by one person, the longest first.
pub fn long_speeches(script: &Script) -> Vec<Long> {
    let mut found: Vec<Long> = script
        .scenes
        .iter()
        .flat_map(|scene| speeches(script, scene.first, scene.last))
        .filter(|speech| speech.words >= LONG)
        .filter_map(|speech| {
            let &[part] = speech.parts.as_slice() else {
                return None;
            };
            Some(Long {
                start: speech.start,
                end: speech.end,
                part,
                words: speech.words,
            })
        })
        .collect();
    found.sort_by_key(|speech| (std::cmp::Reverse(speech.words), speech.start));
    found
}

/// The first words of a speech, without its directions, for a list of them.
pub fn opening(words: &str, most: usize) -> String {
    let mut out = String::new();
    let mut depth = 0_u32;
    let mut count = 0;
    // The mark of somebody who speaks on after a direction is on a line of its
    // own and is not said.
    let said = words.lines().filter(|line| !line.starts_with('@'));
    let said = said.flat_map(|line| line.chars().chain(['\n']));
    for character in said {
        match character {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '_' => {}
            // One line of verse says which speech it is better than a line
            // and the start of the next does.
            '\n' if count >= 24 => break,
            _ => {
                let space = character.is_whitespace();
                if space && (out.is_empty() || out.ends_with(' ')) {
                    continue;
                }
                out.push(if space { ' ' } else { character });
                count += 1;
                if count >= most && space {
                    break;
                }
            }
        }
    }
    let kept = out.trim_end_matches([',', ';', ':', ' ', '\u{2014}', '.']);
    kept.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// A scene of so many speeches, turn and turn about, each of twenty-five
    /// words.
    fn turns(names: &[&str], count: usize) -> String {
        let words = ["word"; 25].join(" ");
        let mut out = String::new();
        for at in 0..count {
            let _ = writeln!(out, "@{}\n{words}.", names[at % names.len()]);
        }
        out
    }

    fn script(body: &str) -> Script {
        Script::parse(format!("#title\tT\n#author\tA\n= Act I\n{body}")).expect("a script")
    }

    fn names(script: &Script, pair: &Pair) -> [String; 2] {
        pair.parts
            .map(|part| script.parts[usize::from(part)].name.clone())
    }

    #[test]
    fn a_chorus_that_talks_all_through_the_play_is_not_one_of_two() {
        let greek = script(&turns(&["Electra", "Chorus"], 40));
        assert!(pairs(&greek).is_empty());
        // One that opens the acts is an actor like another.
        let long = ["word"; 150].join(" ");
        let english = script(&format!("@Chorus\n{long}.\n"));
        assert_eq!(long_speeches(&english).len(), 1);
    }

    #[test]
    fn a_speech_that_goes_on_after_a_direction_opens_with_its_words() {
        let words = "@\nAway unto the Grecian land";
        assert_eq!(opening(words, 60), "Away unto the Grecian land");
    }

    #[test]
    fn a_stretch_with_two_people_is_a_scene_for_two_and_says_who_they_are() {
        let script = script(&turns(&["Anna", "Peter"], 10));
        let found = pairs(&script);
        assert_eq!(found.len(), 1);
        assert_eq!(names(&script, &found[0]), ["Anna", "Peter"]);
        assert_eq!(found[0].words, 250);
        assert_eq!(found[0].speeches, [5, 5]);
    }

    #[test]
    fn a_third_voice_ends_a_scene_for_two() {
        let body = turns(&["Anna", "Peter"], 10) + "@Clerk\nA letter.\n" + &turns(&["Anna"], 1);
        let script = script(&body);
        let found = pairs(&script);
        assert_eq!(found.len(), 1);
        let end = found[0].end as usize;
        assert!(!script.text()[found[0].start as usize..end].contains("letter"));
    }

    #[test]
    fn a_scene_where_one_of_the_two_hardly_speaks_is_not_for_two() {
        let body = turns(&["Anna"], 9) + "@Peter\nNo.\n";
        assert!(pairs(&script(&body)).is_empty());
    }

    #[test]
    fn a_new_scene_of_the_play_is_a_new_scene_for_two() {
        let body = format!(
            "== Scene I. A room\n{0}== Scene II. A street\n{0}",
            turns(&["Anna", "Peter"], 8)
        );
        assert_eq!(pairs(&script(&body)).len(), 2);
    }

    #[test]
    fn long_speeches_come_longest_first_and_leave_out_the_short_ones() {
        let body = format!(
            "@Anna\n{}.\n@Peter\n{}.\n@Anna\n{}.\n",
            ["word"; 130].join(" "),
            ["word"; 200].join(" "),
            ["word"; 40].join(" ")
        );
        let script = script(&body);
        let words: Vec<u32> = long_speeches(&script)
            .iter()
            .map(|speech| speech.words)
            .collect();
        assert_eq!(words, [200, 130]);
    }

    #[test]
    fn directions_are_not_counted_as_words_that_are_said() {
        assert_eq!(spoken("[going to the door] Good night, (he bows) Anna."), 3);
    }

    #[test]
    fn a_speech_is_listed_by_its_first_words_without_the_direction() {
        assert_eq!(
            opening(
                "[aside] To be, or not to be, that is the question:\nWhether",
                60
            ),
            "To be, or not to be, that is the question"
        );
    }
}
