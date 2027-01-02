//! Lines of type set at a size of their own, for a page that is drawn as one
//! picture rather than laid out as a screen.
//!
//! The interface has six sizes and they are the right six for reading and for
//! pressing. A page meant to be looked at across a room, a title over a
//! photograph or a poem on a sleeping reader, is set by the panel it fills
//! instead, so everything here is told its capitals' height in pixels.

use super::wallpaper::put;
use super::{typesetter, BreakOpportunity, Face, Surface};

/// Which drawing of a face a line is set in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Cut {
    #[default]
    Regular,
    Heavy,
    Italic,
}

/// How a line is set: its face, the cut of it, and how tall its capitals are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub face: Face,
    pub cut: Cut,
    pub cap: i32,
}

impl Style {
    pub const fn new(face: Face, cut: Cut, cap: i32) -> Self {
        Self { face, cut, cap }
    }

    pub fn width(self, words: &str) -> i32 {
        typesetter()
            .and_then(|type_| type_.measure_lettering(words, self.face, self.cut, self.cap))
            .unwrap_or(0)
    }

    /// Sets `words` with their left edge and baseline at `at`.
    pub fn draw(self, surface: &mut Surface, words: &str, at: (i32, i32), rgb: [u8; 3]) {
        if let Some(type_) = typesetter() {
            type_.draw_lettering(
                words,
                at,
                self.face,
                self.cut,
                self.cap,
                &mut |x, y, coverage| {
                    if coverage > 0 {
                        put(surface, x, y, rgb, coverage);
                    }
                },
            );
        }
    }

    /// `words` broken to `room`, at the places a line may break in the script
    /// they are written in. A word wider than the line is broken between
    /// letters, so nothing is ever set past the edge.
    pub fn wrap(self, words: &str, room: i32) -> Vec<String> {
        let Some(type_) = typesetter() else {
            return vec![words.to_owned()];
        };
        let mut lines = Vec::new();
        let mut line = String::new();
        let mut from = 0;
        for (until, opportunity) in type_.line_breaks(words) {
            let part = &words[from..until];
            from = until;
            if !line.is_empty() && self.width(format!("{line}{part}").trim_end()) > room {
                lines.push(std::mem::take(&mut line).trim_end().to_owned());
            }
            line.push_str(part);
            while self.width(line.trim_end()) > room {
                let mut fits = 0;
                for end in type_.grapheme_boundaries(&line) {
                    if fits > 0 && self.width(&line[..end]) > room {
                        break;
                    }
                    fits = end;
                }
                if fits == 0 || fits >= line.len() {
                    break;
                }
                let rest = line.split_off(fits);
                lines.push(std::mem::replace(&mut line, rest));
            }
            if opportunity == BreakOpportunity::Mandatory && until < words.len() {
                lines.push(std::mem::take(&mut line).trim_end().to_owned());
            }
        }
        line.push_str(&words[from..]);
        let last = line.trim_end();
        if !last.is_empty() {
            lines.push(last.to_owned());
        }
        lines
    }

    /// The first `most` lines of `words`, the last of them ending in an
    /// ellipsis when there was more to say.
    pub fn opening(self, words: &str, room: i32, most: usize) -> Vec<String> {
        let mut lines = self.wrap(words, room);
        if lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                *last = self.shortened(last, room, true);
            }
        }
        lines
    }

    /// `words` on one line of `room`, ending in an ellipsis when they are
    /// cut, or when `cut` says there was more after them.
    pub fn shortened(self, words: &str, room: i32, cut: bool) -> String {
        if !cut && self.width(words) <= room {
            return words.to_owned();
        }
        let mut kept = words.trim_end().to_owned();
        loop {
            let trimmed = kept.trim_end_matches([' ', ',', ';', ':', '.', '-', '–', '—']);
            let line = format!("{trimmed}…");
            if self.width(&line) <= room || kept.is_empty() {
                return line;
            }
            // Back to the end of the word before, where there is one: half a
            // word reads as a different word.
            match kept.trim_end().rfind(' ').filter(|&at| at * 2 > kept.len()) {
                Some(at) => kept.truncate(at),
                None => {
                    kept.pop();
                }
            }
        }
    }

    /// Sets `words` in capitals with a little air between them, the way a
    /// magazine names a department, and returns where they end.
    pub fn spaced(
        self,
        surface: &mut Surface,
        words: &str,
        (x, baseline): (i32, i32),
        air: i32,
        rgb: [u8; 3],
    ) {
        let mut pen = x;
        for letter in words.to_uppercase().chars() {
            let letter = letter.to_string();
            self.draw(surface, &letter, (pen, baseline), rgb);
            pen += self.width(&letter) + air;
        }
    }

    /// How wide [`Self::spaced`] sets `words`.
    pub fn spaced_width(self, words: &str, air: i32) -> i32 {
        words
            .to_uppercase()
            .chars()
            .map(|letter| self.width(&letter.to_string()) + air)
            .sum::<i32>()
            - air
    }

    /// Whether spacing these letters apart leaves them readable. Scripts
    /// whose letters join, or lean on the one before, come apart when they
    /// are set singly, so only scripts that stand letter by letter are.
    pub fn may_be_spaced(words: &str) -> bool {
        words
            .chars()
            .all(|c| matches!(c, '\u{20}'..='\u{52f}' | '\u{1e00}'..='\u{1fff}' | '\u{2010}'..='\u{2027}'))
            && !words.chars().any(|c| matches!(c, '\u{300}'..='\u{36f}'))
    }
}
