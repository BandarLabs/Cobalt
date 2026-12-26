//! Chord names: reading them, and moving them to another key.
//!
//! A chord is a root, a quality and sometimes a bass note. Only the root and
//! the bass change when a song is transposed, so the quality is kept exactly
//! as it was written. A name that does not read as a chord is never guessed
//! at: it is drawn as it came and left where it is.

/// Semitones above C of the seven natural notes, C first.
const NATURAL: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];

/// One written note: a letter and how many semitones it is raised or lowered.
///
/// The spelling is kept rather than only the pitch, because F sharp and G
/// flat are the same key on a piano and different notes in a song.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Note {
    /// Which of the seven letters, counted from C.
    letter: usize,
    accidental: i32,
}

impl Note {
    /// Reads a note from the start of `text` and returns what follows it.
    fn read(text: &str) -> Option<(Self, &str)> {
        let first = text.chars().next()?;
        let letter = LETTERS.iter().position(|letter| *letter == first)?;
        let mut rest = &text[1..];
        let mut accidental = 0_i32;
        while let Some(mark) = rest.chars().next() {
            match mark {
                '#' | '\u{266f}' if accidental >= 0 => accidental += 1,
                'b' | '\u{266d}' if accidental <= 0 => accidental -= 1,
                _ => break,
            }
            rest = &rest[mark.len_utf8()..];
        }
        (accidental.abs() <= 2).then_some((Self { letter, accidental }, rest))
    }

    /// How many semitones above C this note sounds, from 0 to 11.
    pub fn pitch(self) -> i32 {
        (NATURAL[self.letter] + self.accidental).rem_euclid(12)
    }

    /// The note written with `#` and `b`, which every face can draw.
    pub fn name(self) -> String {
        let mark = if self.accidental < 0 { 'b' } else { '#' };
        let mut name = String::from(LETTERS[self.letter]);
        for _ in 0..self.accidental.abs() {
            name.push(mark);
        }
        name
    }

    /// The usual name of a pitch, with flats or sharps as asked.
    fn plain(pitch: i32, flats: bool) -> Self {
        let pitch = pitch.rem_euclid(12);
        let find = |accidental: i32| {
            NATURAL
                .iter()
                .position(|natural| (natural + accidental).rem_euclid(12) == pitch)
                .map(|letter| Self { letter, accidental })
        };
        find(0)
            .or_else(|| find(if flats { -1 } else { 1 }))
            .unwrap_or(Self {
                letter: 0,
                accidental: 0,
            })
    }
}

/// The key a song is in, as a file states it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key {
    note: Note,
    minor: bool,
}

/// The usual tonic of each major and minor key, by semitones above C. These
/// are the spellings with the fewest sharps or flats in the key signature.
const MAJOR_KEYS: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const MINOR_KEYS: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "G#", "A", "Bb", "B",
];

impl Key {
    /// Reads `G`, `Am`, `F# minor` or `Bb major`.
    pub fn read(text: &str) -> Option<Self> {
        let (note, rest) = Note::read(text.trim())?;
        let minor = match rest.trim().to_ascii_lowercase().as_str() {
            "" | "maj" | "major" => false,
            "m" | "min" | "minor" => true,
            // A capital M on its own means major, and lowering the case above
            // would have turned it into minor.
            _ => return None,
        };
        let minor = minor && rest.trim() != "M";
        Some(Self { note, minor })
    }

    /// `G`, `Am`.
    pub fn name(self) -> String {
        let mut name = self.note.name();
        if self.minor {
            name.push('m');
        }
        name
    }

    fn moved(self, semitones: i32) -> Self {
        if semitones.rem_euclid(12) == 0 {
            return self;
        }
        let pitch = (self.note.pitch() + semitones).rem_euclid(12);
        let table = if self.minor { &MINOR_KEYS } else { &MAJOR_KEYS };
        let name = table[usize::try_from(pitch).unwrap_or(0)];
        let note = Note::read(name).map_or(self.note, |(note, _)| note);
        Self { note, ..self }
    }
}

/// One chord as it is played.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chord {
    root: Note,
    quality: String,
    bass: Option<Note>,
}

impl Chord {
    /// Reads a chord name, or says it is not one.
    pub fn read(text: &str) -> Option<Self> {
        let (root, rest) = Note::read(text)?;
        let (quality, bass) = match rest.rsplit_once('/') {
            Some((quality, tail)) => match Note::read(tail) {
                Some((note, "")) => (quality, Some(note)),
                // `C6/9` is a quality, not a chord over a bass note.
                _ => (rest, None),
            },
            None => (rest, None),
        };
        is_quality(quality).then(|| Self {
            root,
            quality: quality.to_owned(),
            bass,
        })
    }

    pub fn name(&self) -> String {
        let mut name = self.root.name();
        name.push_str(
            &self
                .quality
                .replace('\u{266f}', "#")
                .replace('\u{266d}', "b"),
        );
        if let Some(bass) = self.bass {
            name.push('/');
            name.push_str(&bass.name());
        }
        name
    }

    fn minor(&self) -> bool {
        self.quality.starts_with('m') && !self.quality.starts_with("maj")
    }

    /// The key this chord would be the home chord of. Used only to choose
    /// between sharps and flats when a file names no key, and never shown.
    pub fn as_key(&self) -> Key {
        Key {
            note: self.root,
            minor: self.minor(),
        }
    }
}

/// Whether everything after the root is a chord quality.
///
/// The parts are read one after another, so a word that merely starts with a
/// note name, such as `Gather`, is not taken for a chord.
fn is_quality(quality: &str) -> bool {
    const WORDS: [&str; 13] = [
        "major", "minor", "maj", "min", "dim", "aug", "sus", "add", "omit", "alt", "no", "m", "M",
    ];
    let mut rest = quality;
    while !rest.is_empty() {
        if let Some(word) = WORDS.iter().find(|word| rest.starts_with(**word)) {
            rest = &rest[word.len()..];
            continue;
        }
        let mut characters = rest.chars();
        let first = characters.next().unwrap_or(' ');
        let then_digit = characters.next().is_some_and(|next| next.is_ascii_digit());
        let known = match first {
            '0'..='9'
            | '+'
            | '-'
            | '('
            | ')'
            | ','
            | '/'
            | '\u{b0}'
            | '\u{ba}'
            | '\u{f8}'
            | '\u{394}' => true,
            // `b5` and `#11` alter a degree, so a digit has to follow, and
            // `o7` is a diminished seventh while `o` alone starts a word.
            'b' | '#' | '\u{266d}' | '\u{266f}' | 'o' => then_digit,
            _ => false,
        };
        if !known {
            return false;
        }
        rest = &rest[first.len_utf8()..];
    }
    true
}

/// A move from the key a song is written in to the key its shapes are shown
/// in.
#[derive(Clone, Copy, Debug)]
pub struct Shift {
    semitones: i32,
    /// How many letters every note moves by, so that a third stays a third
    /// however the new key is spelled.
    letters: usize,
    flats: bool,
}

impl Shift {
    /// Moves a song in `home` by `semitones`. Without a key the usual sharps
    /// and flats are used.
    pub fn new(home: Option<Key>, semitones: i32) -> Self {
        let semitones = semitones.rem_euclid(12);
        let home = home.unwrap_or(Key {
            note: Note {
                letter: 0,
                accidental: 0,
            },
            minor: false,
        });
        let target = home.moved(semitones);
        Self {
            semitones,
            letters: (target.note.letter + 7 - home.note.letter) % 7,
            flats: target.note.accidental < 0 || target.note.letter == 3,
        }
    }

    fn note(self, note: Note) -> Note {
        if self.semitones == 0 {
            return note;
        }
        let pitch = (note.pitch() + self.semitones).rem_euclid(12);
        let letter = (note.letter + self.letters) % 7;
        let mut accidental = (pitch - NATURAL[letter]).rem_euclid(12);
        if accidental > 6 {
            accidental -= 12;
        }
        // A double sharp is correct and hard to read at speed, so the plain
        // name of the same pitch is used instead.
        if accidental.abs() > 1 {
            return Note::plain(pitch, self.flats);
        }
        Note { letter, accidental }
    }

    /// The key after the move.
    pub fn key(self, key: Key) -> Key {
        key.moved(self.semitones)
    }

    /// What to print for a chord written as `text`. Anything that is not a
    /// chord comes back as it was.
    pub fn show(self, text: &str) -> String {
        let trimmed = text.trim();
        if let Some(chord) = Chord::read(trimmed) {
            return self.chord(&chord).name();
        }
        // Optional chords are written in brackets.
        if let Some(inside) = trimmed
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            if let Some(chord) = Chord::read(inside) {
                return format!("({})", self.chord(&chord).name());
            }
        }
        trimmed.to_owned()
    }

    fn chord(self, chord: &Chord) -> Chord {
        Chord {
            root: self.note(chord.root),
            quality: chord.quality.clone(),
            bass: chord.bass.map(|bass| self.note(bass)),
        }
    }
}

/// Whether `text` is something that stands in for a chord without naming
/// one: no chord, a repeat, a bar line or a count.
pub fn is_filler(text: &str) -> bool {
    let bare = text.trim_matches(['(', ')', ',']);
    matches!(
        bare,
        "N.C." | "N.C" | "NC" | "n.c." | "%" | "|" | "||" | "|:" | ":|" | "|." | "/" | "." | "-"
    ) || bare
        .strip_prefix(['x', 'X'])
        .or_else(|| bare.strip_suffix(['x', 'X']))
        .is_some_and(|count| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether `text` names a chord, with or without brackets round it.
pub fn is_chord(text: &str) -> bool {
    let bare = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(text);
    Chord::read(bare).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(key: &str, by: i32, chords: &str) -> String {
        let shift = Shift::new(Key::read(key), by);
        chords
            .split(' ')
            .map(|chord| shift.show(chord))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn ordinary_chord_names_are_read_and_written_back_unchanged() {
        for name in [
            "C", "Am", "F#m7b5", "Bb", "C/E", "Dsus4", "Gmaj7", "C6/9", "E7(#9)", "Abadd9", "Bdim",
            "Co7", "D+", "A-7", "Cm(maj7)", "G#/B#",
        ] {
            let chord = Chord::read(name).unwrap_or_else(|| panic!("{name} is a chord"));
            assert_eq!(chord.name(), name);
        }
    }

    #[test]
    fn words_that_start_with_a_note_name_are_not_chords() {
        for word in [
            "Gather", "Be", "Do", "Bad", "Face", "Add", "Hello", "", "a", "Dear", "Cabbage", "Go",
        ] {
            assert!(Chord::read(word).is_none(), "{word} was taken for a chord");
        }
    }

    #[test]
    fn printed_sharp_and_flat_signs_become_the_letters_every_face_can_draw() {
        let shift = Shift::new(None, 0);
        assert_eq!(shift.show("F\u{266f}m"), "F#m");
        assert_eq!(shift.show("B\u{266d}/D"), "Bb/D");
    }

    #[test]
    fn a_song_moves_to_another_key_with_the_spelling_that_key_uses() {
        assert_eq!(moved("G", 2, "G C D7 Em"), "A D E7 F#m");
        assert_eq!(moved("G", 3, "G C D7 Em"), "Bb Eb F7 Gm");
        assert_eq!(moved("C", 5, "C F G7 Bb"), "F Bb C7 Eb");
        assert_eq!(moved("D", 2, "D A/C# G"), "E B/D# A");
        assert_eq!(moved("Am", 2, "Am Dm E7"), "Bm Em F#7");
    }

    #[test]
    fn moving_by_a_whole_octave_or_not_at_all_changes_nothing() {
        assert_eq!(moved("F#", 0, "F# B C#7 E#dim"), "F# B C#7 E#dim");
        assert_eq!(moved("F#", 12, "F# B C#7"), "F# B C#7");
        assert_eq!(moved("G", -12, "G C"), "G C");
    }

    #[test]
    fn every_chord_moves_by_the_same_number_of_semitones_in_every_key() {
        for home in MAJOR_KEYS {
            let key = Key::read(home).expect("a key");
            for by in 0..12 {
                let shift = Shift::new(Some(key), by);
                for name in [
                    "C", "C#", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "B",
                ] {
                    let before = Chord::read(name).expect("a chord").root.pitch();
                    let after = Chord::read(&shift.show(name)).expect("still a chord");
                    assert_eq!(
                        after.root.pitch(),
                        (before + by) % 12,
                        "{name} in {home} by {by}"
                    );
                    assert!(after.root.accidental.abs() <= 1, "{after:?}");
                }
            }
        }
    }

    #[test]
    fn a_name_that_is_not_a_chord_is_left_as_it_was_written() {
        assert_eq!(moved("G", 2, "N.C. riff (G)"), "N.C. riff (A)");
    }

    #[test]
    fn keys_are_read_with_or_without_the_word_minor() {
        assert_eq!(Key::read("Am").map(Key::name).as_deref(), Some("Am"));
        assert_eq!(Key::read("F# minor").map(Key::name).as_deref(), Some("F#m"));
        assert_eq!(Key::read("Bb major").map(Key::name).as_deref(), Some("Bb"));
        assert_eq!(Key::read("GM").map(Key::name).as_deref(), Some("G"));
        assert_eq!(Key::read("key of the sea"), None);
    }

    #[test]
    fn fillers_in_a_chord_line_are_recognised() {
        for text in ["N.C.", "|", "x2", "%", "(x3)", "4x"] {
            assert!(is_filler(text), "{text}");
        }
        assert!(!is_filler("x"));
        assert!(!is_filler("next"));
    }
}
