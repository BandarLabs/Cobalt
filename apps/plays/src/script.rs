//! A play as an actor uses one: who speaks, what they say, and which scene it
//! is.
//!
//! The text is one long string and everything here is a range of bytes in it.
//! Hamlet is nearly two hundred kilobytes and four thousand lines, and a copy
//! of every line would cost the reader several times that. It also gives each
//! place in a play one number, which is what is saved when the app closes.
//!
//! The form, one line each:
//!
//! ```text
//! #title<TAB>Hamlet          about the play, and #author and #translator
//! #part<TAB>Hamlet<TAB>Prince of Denmark
//! = Act I                    an act
//! == Scene I. Elsinore.      a scene
//! > Enter Hamlet.            a stage direction
//! @Hamlet                    who speaks next; a bare @ goes on after a break
//! To be, or not to be        a line of verse, or a whole paragraph of prose
//! ```

use std::borrow::Cow;

/// The longest play that is read. The bundled ones are under two hundred
/// kilobytes, and a file far past this is not one play.
pub const MAX_SCRIPT: usize = 2 * 1024 * 1024;

/// Speakers who are a crowd rather than a part anybody is cast in.
const CROWDS: [&str; 4] = ["All", "Both", "Omnes", "Everyone"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Act,
    Scene,
    Direction,
    Speech,
    /// After the last word, so a page can say that it is the last.
    End,
}

/// One block of the page: a heading, a direction or a speech.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Piece {
    pub kind: Kind,
    /// Which of [`Script::voices`] says it.
    pub voice: Option<u16>,
    /// Whether the speaker's name is set before it. A speech broken by a
    /// direction goes on without the name being said twice.
    pub opens: bool,
    pub start: u32,
    pub end: u32,
}

/// A name as printed before a speech. Two people can share one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Voice {
    pub name: String,
    /// Which of [`Script::parts`] speak with it. None for a crowd.
    pub parts: Vec<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub name: String,
    /// Who they are, from the edition's own list of persons.
    pub about: String,
    pub speeches: usize,
}

/// A scene, or an act that has none.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scene {
    /// "Act I, Scene II".
    pub label: String,
    /// "A room of state in the Castle."
    pub place: String,
    /// The pieces from this one up to the next scene's first.
    pub first: usize,
    pub last: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Script {
    pub title: String,
    pub author: String,
    pub translator: String,
    pub parts: Vec<Part>,
    pub voices: Vec<Voice>,
    pub pieces: Vec<Piece>,
    pub scenes: Vec<Scene>,
    text: Cow<'static, str>,
}

fn at(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or(u32::MAX)
}

impl Script {
    /// Reads a play in the form above.
    ///
    /// # Errors
    ///
    /// Says why, in a sentence for the owner, when nobody speaks in it or it
    /// is too long to be one play.
    pub fn parse(text: impl Into<Cow<'static, str>>) -> Result<Self, String> {
        let text = text.into();
        if text.len() > MAX_SCRIPT {
            return Err("It is too long to be one play. The limit is 2 MB.".to_owned());
        }
        let mut script = Self::default();
        let mut about: Vec<(String, String)> = Vec::new();
        // The speech being gathered: its first and last byte so far.
        let mut speech: Option<(usize, usize)> = None;
        let mut voice: Option<u16> = None;
        let mut opens = false;
        let mut next = 0;
        for line in text.split('\n') {
            let start = next;
            next = start + line.len() + 1;
            let line = line.strip_suffix('\r').unwrap_or(line);
            let end = start + line.len();
            if line.trim().is_empty() {
                continue;
            }
            let marked = matches!(line.as_bytes()[0], b'#' | b'=' | b'>' | b'@');
            if !marked {
                speech = Some((speech.map_or(start, |(from, _)| from), end));
                continue;
            }
            script.close(&mut speech, voice, &mut opens);
            if let Some(field) = line.strip_prefix('#') {
                script.field(field, &mut about);
            } else if let Some(name) = line.strip_prefix('@') {
                let name = name.trim();
                if !name.is_empty() {
                    voice = Some(script.voice(name));
                    opens = true;
                }
            } else {
                let (kind, mark) = if line.starts_with("==") {
                    (Kind::Scene, 2)
                } else if line.starts_with('=') {
                    (Kind::Act, 1)
                } else {
                    (Kind::Direction, 1)
                };
                let words = line[mark..].trim_start();
                if words.is_empty() {
                    continue;
                }
                if kind != Kind::Direction {
                    voice = None;
                    opens = false;
                }
                script.pieces.push(Piece {
                    kind,
                    voice: None,
                    opens: false,
                    start: at(end - words.len()),
                    end: at(end),
                });
            }
        }
        script.close(&mut speech, voice, &mut opens);
        if script.parts.iter().all(|part| part.speeches == 0) {
            return Err("No parts were found in it.".to_owned());
        }
        script.pieces.push(Piece {
            kind: Kind::End,
            voice: None,
            opens: false,
            start: at(text.len()),
            end: at(text.len()),
        });
        for part in &mut script.parts {
            if let Some((_, words)) = about.iter().find(|(name, _)| *name == part.name) {
                part.about.clone_from(words);
            }
        }
        script.text = text;
        script.divide();
        Ok(script)
    }

    fn close(&mut self, speech: &mut Option<(usize, usize)>, voice: Option<u16>, opens: &mut bool) {
        let Some((start, end)) = speech.take() else {
            return;
        };
        // Words before anybody has been named are the edition's, and are set
        // as a direction rather than lost.
        let (kind, opening) = if voice.is_some() {
            (Kind::Speech, std::mem::take(opens))
        } else {
            (Kind::Direction, false)
        };
        if let (true, Some(voice)) = (opening, voice) {
            for &part in &self.voices[usize::from(voice)].parts {
                self.parts[usize::from(part)].speeches += 1;
            }
        }
        self.pieces.push(Piece {
            kind,
            voice,
            opens: opening,
            start: at(start),
            end: at(end),
        });
    }

    fn field(&mut self, field: &str, about: &mut Vec<(String, String)>) {
        let mut columns = field.split('\t').map(str::trim);
        let name = columns.next().unwrap_or_default();
        let value = columns.next().unwrap_or_default().to_owned();
        match name {
            "title" => self.title = value,
            "author" => self.author = value,
            "translator" => self.translator = value,
            "part" => about.push((value, columns.next().unwrap_or_default().to_owned())),
            _ => {}
        }
    }

    /// The number of the voice called `name`, made the first time it speaks.
    fn voice(&mut self, name: &str) -> u16 {
        if let Some(known) = self.voices.iter().position(|voice| voice.name == name) {
            return u16::try_from(known).unwrap_or(0);
        }
        // A file that names a new speaker on every line has not been read as
        // it was meant, and the last voice stands in rather than wrapping.
        if self.voices.len() >= usize::from(u16::MAX) {
            return u16::MAX - 1;
        }
        let parts = if CROWDS.contains(&name) {
            Vec::new()
        } else {
            name.split(" and ")
                .map(str::trim)
                .filter(|one| !one.is_empty())
                .map(|one| self.part(one))
                .collect()
        };
        self.voices.push(Voice {
            name: name.to_owned(),
            parts,
        });
        u16::try_from(self.voices.len() - 1).unwrap_or(0)
    }

    fn part(&mut self, name: &str) -> u16 {
        let known = self.parts.iter().position(|part| part.name == name);
        let place = known.unwrap_or_else(|| {
            self.parts.push(Part {
                name: name.to_owned(),
                about: String::new(),
                speeches: 0,
            });
            self.parts.len() - 1
        });
        u16::try_from(place).unwrap_or(u16::MAX)
    }

    /// Works out the scenes from the headings.
    fn divide(&mut self) {
        let mut act = String::new();
        let mut scenes: Vec<Scene> = Vec::new();
        for (index, piece) in self.pieces.iter().enumerate() {
            let words = &self.text[piece.start as usize..piece.end as usize];
            let (label, place) = match piece.kind {
                Kind::Act => {
                    words.clone_into(&mut act);
                    (act.clone(), String::new())
                }
                Kind::Scene => {
                    // "Scene II. A room of state" is a number and a place.
                    // "INT. HALL - NIGHT" is one name with a stop in it.
                    let (short, place) = words
                        .split_once(". ")
                        .filter(|_| words.starts_with("Scene"))
                        .unwrap_or((words, ""));
                    let short = short.trim_end_matches('.');
                    // An act heading with its first scene right under it is
                    // one place in the play, not two.
                    if scenes.last().is_some_and(|scene| {
                        scene.first + 1 == index && self.pieces[scene.first].kind == Kind::Act
                    }) {
                        scenes.pop();
                    }
                    let label = if act.is_empty() {
                        short.to_owned()
                    } else {
                        format!("{act}, {short}")
                    };
                    (label, place.trim_end_matches('.').to_owned())
                }
                _ if scenes.is_empty() => ("Opening".to_owned(), String::new()),
                _ => continue,
            };
            let first = if piece.kind == Kind::Scene
                && index > 0
                && self.pieces[index - 1].kind == Kind::Act
            {
                index - 1
            } else {
                index
            };
            if let Some(before) = scenes.last_mut() {
                before.last = first;
            }
            scenes.push(Scene {
                label,
                place,
                first,
                last: self.pieces.len(),
            });
        }
        self.scenes = scenes;
    }

    /// How many bytes of text there are, which is the unit places count in.
    pub fn size(&self) -> u32 {
        at(self.text.len())
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn words(&self, piece: &Piece) -> &str {
        self.text
            .get(piece.start as usize..piece.end as usize)
            .unwrap_or_default()
    }

    /// The piece that holds a place in the text.
    pub fn piece_at(&self, offset: u32) -> usize {
        self.pieces
            .partition_point(|piece| piece.start <= offset)
            .saturating_sub(1)
    }

    /// The scene that holds a piece.
    pub fn scene_at(&self, piece: usize) -> usize {
        self.scenes
            .partition_point(|scene| scene.first <= piece)
            .saturating_sub(1)
    }

    pub fn voice_of(&self, piece: &Piece) -> Option<&Voice> {
        self.voices.get(usize::from(piece.voice?))
    }

    /// Whether `part` says this piece, alone or with others.
    pub fn is_said_by(&self, piece: &Piece, part: Option<u16>) -> bool {
        piece.kind == Kind::Speech
            && part.is_some_and(|part| {
                self.voice_of(piece)
                    .is_some_and(|voice| voice.parts.contains(&part))
            })
    }

    pub fn part_named(&self, name: &str) -> Option<u16> {
        let place = self.parts.iter().position(|part| part.name == name)?;
        u16::try_from(place).ok()
    }

    /// How many speeches a part has in a scene.
    pub fn speeches_in(&self, scene: &Scene, part: u16) -> usize {
        self.pieces[scene.first..scene.last]
            .iter()
            .filter(|piece| piece.opens && self.is_said_by(piece, Some(part)))
            .count()
    }

    /// The parts, the largest first, which is the order they are chosen from.
    pub fn cast(&self) -> Vec<u16> {
        let mut cast: Vec<u16> = (0..self.parts.len())
            .filter_map(|part| u16::try_from(part).ok())
            .filter(|part| self.parts[usize::from(*part)].speeches > 0)
            .collect();
        cast.sort_by_key(|part| std::cmp::Reverse(self.parts[usize::from(*part)].speeches));
        cast
    }
}

/// The end of a speech, as the cue for whoever speaks next: the last lines of
/// verse or the last sentences of prose, whole where they are short enough.
pub fn tail(words: &str, most: usize) -> &str {
    let words = words.trim_end();
    if words.chars().count() <= most {
        return words;
    }
    let from = words
        .char_indices()
        .rev()
        .nth(most.max(1) - 1)
        .map_or(0, |(offset, _)| offset);
    let window = &words[from..];
    // A line of verse or a sentence that begins inside the window is the
    // best place to come in, and a word is the next best. One that begins
    // near the end would leave a cue of a word or two, which is no cue.
    let sentence = window
        .char_indices()
        .zip(window.chars().skip(1))
        .filter(|((_, one), two)| {
            *one == '\n' || (matches!(one, '.' | '!' | '?' | ']' | '”' | '’') && *two == ' ')
        })
        .map(|((offset, one), _)| offset + one.len_utf8())
        .find(|offset| *offset < window.len() * 2 / 3);
    let word = window.find(' ');
    let start = sentence.or(word).unwrap_or(0);
    window[start..].trim_start()
}
