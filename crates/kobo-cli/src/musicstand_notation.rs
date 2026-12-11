//! From notes as they were played to notes as they are written.
//!
//! A transcription model hears when each note started and stopped, in
//! seconds. A score says the same thing in beats and bars, which is what a
//! player reads. Between the two sit a few guesses this module makes on its
//! own, so that they are the same guesses whichever model heard the notes,
//! and so that a MIDI file from anywhere else can be read the same way:
//!
//! - where the beats fall, followed through the piece so that a player who
//!   speeds up does not drift off the grid;
//! - which beat starts a bar, and whether bars hold three beats or four;
//! - the key, from which pitches are heard most;
//! - which staff each note goes on, and how long each written note is.
//!
//! Every guess is plain arithmetic over the notes, so the same notes always
//! give the same score.
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Sixteenths in a quarter note: the finest step a written note takes.
const DIVISIONS: u32 = 4;
/// Notes heard closer together than this start together.
const SAME_ONSET_SECONDS: f64 = 0.03;
/// The most notes kept in one chord on one staff. A model hears every
/// overtone a band makes, and a chord of nine notes is not one a person
/// reads at sight.
const TREBLE_CHORD: usize = 4;
const BASS_CHORD: usize = 3;
/// Middle C, the line between the two staves of a piano score.
const MIDDLE_C: u8 = 60;

/// One note as it was heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Played {
    pub start: f64,
    pub end: f64,
    pub pitch: u8,
    pub velocity: u8,
}

/// The notes of one instrument, as a model or a MIDI file names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub name: String,
    pub drum: bool,
    pub notes: Vec<Played>,
}

/// Which of the notes heard go into the score.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Part {
    /// Every pitched note, as a piano score.
    All,
    /// The highest note at each moment, on one staff.
    Melody,
    /// One instrument's notes, by the name its track has.
    Track(String),
}

impl Part {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "all" => Self::All,
            "melody" => Self::Melody,
            name => Self::Track(name.to_owned()),
        }
    }
}

/// A key signature: sharps when positive, flats when negative.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key {
    pub fifths: i8,
    pub minor: bool,
}

impl Key {
    /// The key's name, as a player would say it.
    #[must_use]
    pub fn name(self) -> String {
        let tonic_fifths = if self.minor {
            self.fifths + 3
        } else {
            self.fifths
        };
        let names = [
            "C flat", "G flat", "D flat", "A flat", "E flat", "B flat", "F", "C", "G", "D", "A",
            "E", "B", "F sharp", "C sharp", "G sharp", "D sharp", "A sharp",
        ];
        let index = usize::try_from(i16::from(tonic_fifths) + 7).unwrap_or(0);
        let tonic = names.get(index).copied().unwrap_or("C");
        format!("{tonic} {}", if self.minor { "minor" } else { "major" })
    }
}

/// What the notes were read as: the tempo, the bar and the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub bpm: f64,
    pub beats_per_bar: u32,
    pub key: Key,
    pub staves: Staves,
    pub bars: u32,
    pub notes: usize,
}

/// One staff in the treble clef, one in the bass clef, or both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Staves {
    Treble,
    Bass,
    Piano,
}

/// The notes of the part asked for, or why there are none.
///
/// # Errors
///
/// When a named track is not among them, or nothing pitched was heard.
pub fn choose(tracks: &[Track], part: &Part) -> Result<Vec<Played>, String> {
    let pitched = tracks.iter().filter(|track| !track.drum);
    let mut notes: Vec<Played> = match part {
        Part::All | Part::Melody => pitched
            .flat_map(|track| track.notes.iter().copied())
            .collect(),
        Part::Track(name) => {
            let Some(track) = tracks
                .iter()
                .find(|track| !track.drum && track.name.eq_ignore_ascii_case(name))
            else {
                let names: Vec<&str> = tracks
                    .iter()
                    .filter(|track| !track.drum)
                    .map(|track| track.name.as_str())
                    .collect();
                return Err(format!(
                    "there is no {name} part; the parts heard are {}",
                    if names.is_empty() {
                        "none".to_owned()
                    } else {
                        names.join(", ")
                    }
                ));
            };
            track.notes.clone()
        }
    };
    notes.retain(|note| note.end > note.start && note.start >= 0.0);
    notes.sort_by(|left, right| {
        left.start
            .total_cmp(&right.start)
            .then(left.pitch.cmp(&right.pitch))
    });
    if notes.is_empty() {
        return Err("no notes were heard; try a louder or longer recording".to_owned());
    }
    if *part == Part::Melody {
        notes = skyline(&notes);
    }
    Ok(notes)
}

/// The highest note at each onset, each one held until the next begins.
fn skyline(notes: &[Played]) -> Vec<Played> {
    let mut line: Vec<Played> = Vec::new();
    for note in notes {
        match line.last_mut() {
            Some(last) if note.start - last.start < SAME_ONSET_SECONDS => {
                if note.pitch > last.pitch {
                    *last = *note;
                }
            }
            _ => line.push(*note),
        }
    }
    for index in 1..line.len() {
        let next = line[index].start;
        if line[index - 1].end > next {
            line[index - 1].end = next;
        }
    }
    line
}

/// The times the notes begin, with a chord counted once.
fn onsets(notes: &[Played]) -> Vec<f64> {
    let mut times: Vec<f64> = notes.iter().map(|note| note.start).collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|later, earlier| *later - *earlier < SAME_ONSET_SECONDS);
    times
}

/// How well beats of `period` seconds starting at `phase` fall on the
/// onsets: the balance of beats that land on a note and notes that land on
/// a beat. Too slow a beat misses notes; too quick a one has beats nobody
/// played; the right one does neither.
fn fit(onsets: &[f64], period: f64, phase: f64) -> f64 {
    let (Some(&first), Some(&last)) = (onsets.first(), onsets.last()) else {
        return 0.0;
    };
    let tolerance = (0.15 * period).min(0.06);
    let hits = onsets
        .iter()
        .filter(|&&time| {
            let offset = (time - phase).rem_euclid(period);
            offset.min(period - offset) <= tolerance
        })
        .count();
    let beats = ((last - phase) / period).floor() - ((first - phase) / period).ceil() + 1.0;
    if hits == 0 || beats < 1.0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let (hits, count) = (hits as f64, onsets.len() as f64);
    let precision = (hits / beats).min(1.0);
    let recall = hits / count;
    2.0 * precision * recall / (precision + recall)
}

/// The steady tempo that fits the onsets best, and where its first beat is.
///
/// A slight pull towards 110 beats a minute settles ties, which is where
/// most music is written; a beat quicker than 160 is halved and one slower
/// than 60 doubled, so that the beat is a quarter note a player would count.
fn steady_tempo(onsets: &[f64]) -> (f64, f64) {
    let Some(&first) = onsets.first() else {
        return (120.0, 0.0);
    };
    if onsets.len() < 3 {
        return (120.0, first);
    }
    let mut best = (0.0, 120.0, first);
    for half_bpm in 80..=480_u32 {
        let bpm = f64::from(half_bpm) / 2.0;
        let period = 60.0 / bpm;
        let prior = (-0.5 * ((bpm / 110.0).log2() / 1.2).powi(2)).exp();
        let steps = (period / 0.01).ceil();
        let mut step = 0.0;
        while step < steps {
            let phase = first + step * 0.01;
            let score = fit(onsets, period, phase) * (0.85 + 0.15 * prior);
            if score > best.0 + 1e-9 {
                best = (score, bpm, phase);
            }
            step += 1.0;
        }
    }
    let (_, mut bpm, phase) = best;
    while bpm > 160.0 {
        bpm /= 2.0;
    }
    while bpm < 60.0 {
        bpm *= 2.0;
    }
    (bpm, phase)
}

/// The beats through the piece, each one nudged towards a note played near
/// it, so that a player who drifts is followed rather than left behind.
fn follow_beats(onsets: &[f64], bpm: f64, phase: f64, end: f64) -> Vec<f64> {
    let mut period = 60.0 / bpm;
    let mut beat = phase;
    // Back to the first beat at or before the first note.
    if let Some(&first) = onsets.first() {
        while beat > first + 1e-9 {
            beat -= period;
        }
    }
    let mut beats = vec![beat];
    while beat < end + period {
        let predicted = beat + period;
        let window = 0.15 * period;
        let near = onsets
            .iter()
            .copied()
            .filter(|time| (time - predicted).abs() <= window)
            .min_by(|left, right| {
                (left - predicted)
                    .abs()
                    .total_cmp(&(right - predicted).abs())
            });
        let next = near.map_or(predicted, |time| predicted + 0.8 * (time - predicted));
        period = (0.7 * period + 0.3 * (next - beat)).clamp(60.0 / 240.0, 60.0 / 40.0);
        beat = next;
        beats.push(beat);
    }
    beats
}

/// A time in seconds as a count of sixteenths from the first beat.
fn tick(beats: &[f64], time: f64) -> i64 {
    let index = beats.partition_point(|beat| *beat <= time);
    let (from, to, base) = match index {
        0 => (beats[0], beats[1], 0_usize),
        index if index >= beats.len() => {
            let last = beats.len() - 1;
            (beats[last - 1], beats[last], last - 1)
        }
        index => (beats[index - 1], beats[index], index - 1),
    };
    #[allow(clippy::cast_precision_loss)]
    let position = base as f64 + (time - from) / (to - from);
    #[allow(clippy::cast_possible_truncation)]
    let ticks = (position * f64::from(DIVISIONS)).round() as i64;
    ticks
}

/// One note as it is written: where it starts and how long it lasts, in
/// sixteenths from the start of the first bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Written {
    start: u32,
    length: u32,
    pitch: u8,
}

/// How strongly each beat of the bar is leaned on, with the bar starting on
/// each beat in turn; the strongest is where bars begin. Long and loud notes
/// lean hardest, which is where a downbeat usually is.
fn downbeat(starts: &[(i64, f64)], beats_per_bar: i64) -> (i64, f64) {
    let mut weights = vec![0.0; usize::try_from(beats_per_bar).unwrap_or(4)];
    let mut total = 0.0;
    for &(start, weight) in starts {
        if start % i64::from(DIVISIONS) != 0 {
            continue;
        }
        let beat = (start / i64::from(DIVISIONS)).rem_euclid(beats_per_bar);
        weights[usize::try_from(beat).unwrap_or(0)] += weight;
        total += weight;
    }
    let (best, weight) = weights
        .iter()
        .copied()
        .enumerate()
        .max_by(|left, right| left.1.total_cmp(&right.1))
        .unwrap_or((0, 0.0));
    #[allow(clippy::cast_precision_loss)]
    let mean = total / beats_per_bar as f64;
    let strength = if mean > 0.0 { weight / mean } else { 1.0 };
    (i64::try_from(best).unwrap_or(0), strength)
}

/// The key whose usual pitches match the ones heard most, by how long each
/// pitch sounds.
fn key_of(notes: &[Played]) -> Key {
    const MAJOR: [f64; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MINOR: [f64; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];
    let mut heard = [0.0; 12];
    for note in notes {
        heard[usize::from(note.pitch % 12)] += note.end - note.start;
    }
    let correlation = |profile: &[f64; 12], tonic: usize| {
        let mean_heard = heard.iter().sum::<f64>() / 12.0;
        let mean_profile = profile.iter().sum::<f64>() / 12.0;
        let (mut both, mut left, mut right) = (0.0, 0.0, 0.0);
        for pitch in 0..12 {
            let a = heard[(pitch + tonic) % 12] - mean_heard;
            let b = profile[pitch] - mean_profile;
            both += a * b;
            left += a * a;
            right += b * b;
        }
        if left == 0.0 || right == 0.0 {
            0.0
        } else {
            both / (left * right).sqrt()
        }
    };
    let mut best = (f64::MIN, 0_usize, false);
    for tonic in 0..12 {
        for (profile, minor) in [(&MAJOR, false), (&MINOR, true)] {
            let score = correlation(profile, tonic);
            if score > best.0 + 1e-9 {
                best = (score, tonic, minor);
            }
        }
    }
    let (_, tonic, minor) = best;
    let major_tonic = if minor { (tonic + 3) % 12 } else { tonic };
    let fifths = i8::try_from((major_tonic * 7) % 12).unwrap_or(0);
    Key {
        fifths: if fifths > 6 { fifths - 12 } else { fifths },
        minor,
    }
}

/// Reads the notes as a score: finds the beat, the bar and the key, and
/// writes each note on a sixteenth grid.
fn read(notes: &[Played], bpm_given: Option<f64>) -> (Reading, Vec<Written>) {
    let times = onsets(notes);
    let (bpm, phase) = match bpm_given {
        Some(bpm) => (bpm, times.first().copied().unwrap_or(0.0)),
        None => steady_tempo(&times),
    };
    let end = notes.iter().map(|note| note.end).fold(0.0, f64::max);
    let beats = follow_beats(&times, bpm, phase, end);
    let placed: Vec<(i64, i64, u8, f64)> = notes
        .iter()
        .map(|note| {
            let start = tick(&beats, note.start);
            let stop = tick(&beats, note.end).max(start + 1);
            let weight = f64::from(note.velocity) * (note.end - note.start).min(2.0);
            (start, stop, note.pitch, weight)
        })
        .collect();
    let starts: Vec<(i64, f64)> = placed
        .iter()
        .map(|&(start, _, _, weight)| (start, weight))
        .collect();
    // Three beats to the bar only when the music leans on every third beat
    // clearly harder than on every fourth: most music is in four.
    let (four_at, four) = downbeat(&starts, 4);
    let (three_at, three) = downbeat(&starts, 3);
    let (beats_per_bar, first_downbeat) = if three > four * 1.25 {
        (3, three_at)
    } else {
        (4, four_at)
    };
    let bar = beats_per_bar * i64::from(DIVISIONS);
    let earliest = placed.iter().map(|&(start, ..)| start).min().unwrap_or(0);
    // The first bar starts on the downbeat at or before the first note, so
    // a pickup is a bar that begins with rests.
    let mut origin = first_downbeat * i64::from(DIVISIONS);
    while origin > earliest {
        origin -= bar;
    }
    while origin + bar <= earliest {
        origin += bar;
    }
    let written: Vec<Written> = placed
        .iter()
        .map(|&(start, stop, pitch, _)| Written {
            start: u32::try_from(start - origin).unwrap_or(0),
            length: u32::try_from(stop - start).unwrap_or(1).max(1),
            pitch,
        })
        .collect();
    let last = written
        .iter()
        .map(|note| note.start + note.length)
        .max()
        .unwrap_or(0);
    let bar_len = u32::try_from(bar).unwrap_or(16);
    let lowest = notes
        .iter()
        .map(|note| note.pitch)
        .min()
        .unwrap_or(MIDDLE_C);
    let highest = notes
        .iter()
        .map(|note| note.pitch)
        .max()
        .unwrap_or(MIDDLE_C);
    let staves = if lowest >= 55 {
        Staves::Treble
    } else if highest <= 64 {
        Staves::Bass
    } else {
        Staves::Piano
    };
    let reading = Reading {
        bpm: (bpm * 2.0).round() / 2.0,
        beats_per_bar: u32::try_from(beats_per_bar).unwrap_or(4),
        key: key_of(notes),
        staves,
        bars: last.div_ceil(bar_len).max(1),
        notes: written.len(),
    };
    (reading, written)
}

/// One moment on one staff: a chord, or a rest when `pitches` is empty.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Event {
    start: u32,
    length: u32,
    pitches: Vec<u8>,
}

/// The notes of one staff as a line of chords and rests.
///
/// Notes that start together are one chord, held as long as its longest
/// note, so that a short overtone the model also heard does not cut the
/// chord short, and every chord stops where the next one starts. That loses the
/// odd held note under a moving line, and gains a part one hand can read.
fn line(notes: &[Written], cap: usize, keep_high: bool, total: u32) -> Vec<Event> {
    let mut chords: BTreeMap<u32, (u32, Vec<u8>)> = BTreeMap::new();
    for note in notes {
        let entry = chords
            .entry(note.start)
            .or_insert((note.length, Vec::new()));
        entry.0 = entry.0.max(note.length);
        if !entry.1.contains(&note.pitch) {
            entry.1.push(note.pitch);
        }
    }
    let mut events = Vec::new();
    let mut at = 0;
    let starts: Vec<u32> = chords.keys().copied().collect();
    for (index, (&start, (length, pitches))) in chords.iter().enumerate() {
        if start > at {
            events.push(Event {
                start: at,
                length: start - at,
                pitches: Vec::new(),
            });
        }
        let next = starts.get(index + 1).copied().unwrap_or(u32::MAX);
        let length = (*length).min(next - start).max(1);
        let mut pitches = pitches.clone();
        pitches.sort_unstable();
        if pitches.len() > cap {
            if keep_high {
                pitches.drain(..pitches.len() - cap);
            } else {
                pitches.truncate(cap);
            }
        }
        events.push(Event {
            start,
            length,
            pitches,
        });
        at = start + length;
    }
    if at < total {
        events.push(Event {
            start: at,
            length: total - at,
            pitches: Vec::new(),
        });
    }
    events
}

/// The written lengths a stretch of `length` sixteenths is made of, from
/// `position` in the bar: the longest that fits and starts where a player
/// would expect it, then the rest, tied.
fn pieces(mut position: u32, mut length: u32) -> Vec<u32> {
    const VALUES: [(u32, u32); 8] = [
        (16, 16),
        (12, 4),
        (8, 8),
        (6, 2),
        (4, 2),
        (3, 1),
        (2, 1),
        (1, 1),
    ];
    let mut out = Vec::new();
    while length > 0 {
        let value = VALUES
            .iter()
            .find(|(value, align)| *value <= length && position % align == 0)
            .map_or(1, |(value, _)| *value);
        out.push(value);
        position += value;
        length -= value;
    }
    out
}

fn note_type(value: u32) -> (&'static str, bool) {
    match value {
        16 => ("whole", false),
        12 => ("half", true),
        8 => ("half", false),
        6 => ("quarter", true),
        4 => ("quarter", false),
        3 => ("eighth", true),
        2 => ("eighth", false),
        _ => ("16th", false),
    }
}

/// How a pitch is spelled in a key: the letter, and how far it is raised
/// or lowered. Sharp keys spell black keys as sharps, flat keys as flats.
fn spell(pitch: u8, key: Key) -> (char, i8, i8) {
    const SHARPS: [(char, i8); 12] = [
        ('C', 0),
        ('C', 1),
        ('D', 0),
        ('D', 1),
        ('E', 0),
        ('F', 0),
        ('F', 1),
        ('G', 0),
        ('G', 1),
        ('A', 0),
        ('A', 1),
        ('B', 0),
    ];
    const FLATS: [(char, i8); 12] = [
        ('C', 0),
        ('D', -1),
        ('D', 0),
        ('E', -1),
        ('E', 0),
        ('F', 0),
        ('G', -1),
        ('G', 0),
        ('A', -1),
        ('A', 0),
        ('B', -1),
        ('B', 0),
    ];
    let names = if key.fifths >= 0 { &SHARPS } else { &FLATS };
    let (step, alter) = names[usize::from(pitch % 12)];
    let octave = i8::try_from(pitch / 12).unwrap_or(5) - 1;
    (step, alter, octave)
}

/// How the key signature alters each letter.
fn signature(key: Key) -> BTreeMap<char, i8> {
    const SHARP_ORDER: [char; 7] = ['F', 'C', 'G', 'D', 'A', 'E', 'B'];
    let mut altered = BTreeMap::new();
    let count = usize::from(key.fifths.unsigned_abs());
    if key.fifths > 0 {
        for step in SHARP_ORDER.iter().take(count) {
            altered.insert(*step, 1);
        }
    } else {
        for step in SHARP_ORDER.iter().rev().take(count) {
            altered.insert(*step, -1);
        }
    }
    altered
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes one staff's part of one bar.
fn write_bar(
    xml: &mut String,
    events: &[Event],
    bar_start: u32,
    bar_len: u32,
    staff: u8,
    key: Key,
) {
    let voice = if staff == 1 { 1 } else { 5 };
    let keyed = signature(key);
    let mut shown: BTreeMap<(char, i8), i8> = BTreeMap::new();
    let bar_end = bar_start + bar_len;
    for event in events {
        let from = event.start.max(bar_start);
        let to = (event.start + event.length).min(bar_end);
        if to <= from {
            continue;
        }
        if event.pitches.is_empty() && from == bar_start && to == bar_end {
            let _ = write!(
                xml,
                "<note><rest measure=\"yes\"/><duration>{bar_len}</duration><voice>{voice}</voice><staff>{staff}</staff></note>"
            );
            continue;
        }
        let parts = pieces(from - bar_start, to - from);
        let count = parts.len();
        for (index, value) in parts.into_iter().enumerate() {
            let (kind, dotted) = note_type(value);
            let dot = if dotted { "<dot/>" } else { "" };
            if event.pitches.is_empty() {
                let _ = write!(
                    xml,
                    "<note><rest/><duration>{value}</duration><voice>{voice}</voice><type>{kind}</type>{dot}<staff>{staff}</staff></note>"
                );
                continue;
            }
            let tied_in = index > 0 || from > event.start;
            let tied_out = index + 1 < count || to < event.start + event.length;
            for (chord_index, &pitch) in event.pitches.iter().enumerate() {
                let (step, alter, octave) = spell(pitch, key);
                let current = shown
                    .get(&(step, octave))
                    .copied()
                    .unwrap_or_else(|| keyed.get(&step).copied().unwrap_or(0));
                let accidental = if alter != current && !tied_in {
                    match alter {
                        1 => "<accidental>sharp</accidental>",
                        -1 => "<accidental>flat</accidental>",
                        _ => "<accidental>natural</accidental>",
                    }
                } else {
                    ""
                };
                shown.insert((step, octave), alter);
                let chord = if chord_index > 0 { "<chord/>" } else { "" };
                let alter_xml = if alter == 0 {
                    String::new()
                } else {
                    format!("<alter>{alter}</alter>")
                };
                let mut sound_ties = String::new();
                let mut drawn_ties = String::new();
                if tied_in {
                    sound_ties.push_str("<tie type=\"stop\"/>");
                    drawn_ties.push_str("<tied type=\"stop\"/>");
                }
                if tied_out {
                    sound_ties.push_str("<tie type=\"start\"/>");
                    drawn_ties.push_str("<tied type=\"start\"/>");
                }
                let notations = if drawn_ties.is_empty() {
                    String::new()
                } else {
                    format!("<notations>{drawn_ties}</notations>")
                };
                let _ = write!(
                    xml,
                    "<note>{chord}<pitch><step>{step}</step>{alter_xml}<octave>{octave}</octave></pitch><duration>{value}</duration>{sound_ties}<voice>{voice}</voice><type>{kind}</type>{dot}{accidental}<staff>{staff}</staff>{notations}</note>"
                );
            }
        }
    }
}

/// The finished score: what it was read as, and the `MusicXML`.
#[derive(Clone, Debug)]
pub struct Score {
    pub reading: Reading,
    pub musicxml: String,
}

/// Reads `notes` as a score and writes it as `MusicXML` for one instrument,
/// on one staff or, when the notes reach both sides of middle C, two.
#[must_use]
pub fn score(title: &str, notes: &[Played], bpm: Option<f64>) -> Score {
    let (reading, written) = read(notes, bpm);
    let bar_len = reading.beats_per_bar * DIVISIONS;
    let total = reading.bars * bar_len;
    let (treble, bass): (Vec<Written>, Vec<Written>) = match reading.staves {
        Staves::Treble => (written, Vec::new()),
        Staves::Bass => (Vec::new(), written),
        Staves::Piano => written.into_iter().partition(|note| note.pitch >= MIDDLE_C),
    };
    let staves: Vec<(u8, Vec<Event>)> = match reading.staves {
        Staves::Treble => vec![(1, line(&treble, TREBLE_CHORD, true, total))],
        Staves::Bass => vec![(1, line(&bass, BASS_CHORD, false, total))],
        Staves::Piano => vec![
            (1, line(&treble, TREBLE_CHORD, true, total)),
            (2, line(&bass, BASS_CHORD, false, total)),
        ],
    };
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n<score-partwise version=\"4.0\">",
    );
    let title = escape(title);
    let _ = write!(
        xml,
        "<work><work-title>{title}</work-title></work><movement-title>{title}</movement-title><identification><encoding><software>Cobalt</software></encoding></identification><part-list><score-part id=\"P1\"><part-name print-object=\"no\">Music</part-name></score-part></part-list><part id=\"P1\">"
    );
    for bar in 0..reading.bars {
        let _ = write!(xml, "<measure number=\"{}\">", bar + 1);
        if bar == 0 {
            let clefs = match reading.staves {
                Staves::Treble => "<clef><sign>G</sign><line>2</line></clef>".to_owned(),
                Staves::Bass => "<clef><sign>F</sign><line>4</line></clef>".to_owned(),
                Staves::Piano => "<staves>2</staves><clef number=\"1\"><sign>G</sign><line>2</line></clef><clef number=\"2\"><sign>F</sign><line>4</line></clef>".to_owned(),
            };
            let _ = write!(
                xml,
                "<attributes><divisions>{DIVISIONS}</divisions><key><fifths>{}</fifths><mode>{}</mode></key><time><beats>{}</beats><beat-type>4</beat-type></time>{clefs}</attributes>",
                reading.key.fifths,
                if reading.key.minor { "minor" } else { "major" },
                reading.beats_per_bar,
            );
            // The tempo is kept for playback but not drawn: the note in a
            // metronome mark is a glyph of the engraver's own font, which
            // only a browser can draw.
            let bpm = reading.bpm.round();
            let _ = write!(xml, "<sound tempo=\"{bpm}\"/>");
        }
        for (index, (staff, events)) in staves.iter().enumerate() {
            if index > 0 {
                let _ = write!(xml, "<backup><duration>{bar_len}</duration></backup>");
            }
            write_bar(
                &mut xml,
                events,
                bar * bar_len,
                bar_len,
                *staff,
                reading.key,
            );
        }
        if bar + 1 == reading.bars {
            xml.push_str(
                "<barline location=\"right\"><bar-style>light-heavy</bar-style></barline>",
            );
        }
        xml.push_str("</measure>");
    }
    xml.push_str("</part></score-partwise>\n");
    Score {
        reading,
        musicxml: xml,
    }
}

/// What a MIDI file's tracks hold, before notes are paired up.
#[derive(Default)]
struct MidiEvents {
    /// (track, channel, tick, pitch, velocity for a note on or nothing for
    /// a note off)
    notes: Vec<(usize, u8, u64, u8, Option<u8>)>,
    /// (tick, microseconds a quarter note) from that tick on
    tempos: Vec<(u64, u32)>,
    names: Vec<String>,
}

fn not_midi() -> String {
    "this is not a MIDI file Cobalt can read".to_owned()
}

/// A MIDI variable-length number, and where the bytes after it start.
fn variable(body: &[u8], index: &mut usize) -> Result<u64, String> {
    let mut value: u64 = 0;
    for _ in 0..4 {
        let byte = *body.get(*index).ok_or_else(not_midi)?;
        *index += 1;
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(not_midi())
}

/// Reads one track's events into `found`.
fn read_track(track: usize, body: &[u8], found: &mut MidiEvents) -> Result<(), String> {
    found.names.push(String::new());
    let mut index = 0;
    let mut tick: u64 = 0;
    let mut running: u8 = 0;
    while index < body.len() {
        tick += variable(body, &mut index)?;
        let mut status = *body.get(index).ok_or_else(not_midi)?;
        if status & 0x80 == 0 {
            status = running;
        } else {
            index += 1;
        }
        match status {
            0xff => {
                let kind = *body.get(index).ok_or_else(not_midi)?;
                index += 1;
                let length =
                    usize::try_from(variable(body, &mut index)?).map_err(|_| not_midi())?;
                let data = body.get(index..index + length).ok_or_else(not_midi)?;
                index += length;
                match kind {
                    0x51 if data.len() == 3 => {
                        found
                            .tempos
                            .push((tick, u32::from_be_bytes([0, data[0], data[1], data[2]])));
                    }
                    0x03 => String::from_utf8_lossy(data)
                        .trim()
                        .clone_into(&mut found.names[track]),
                    0x2f => break,
                    _ => {}
                }
            }
            0xf0 | 0xf7 => {
                let length =
                    usize::try_from(variable(body, &mut index)?).map_err(|_| not_midi())?;
                index += length;
            }
            status if status >= 0x80 => {
                running = status;
                let size = if matches!(status & 0xf0, 0xc0 | 0xd0) {
                    1
                } else {
                    2
                };
                let data = body.get(index..index + size).ok_or_else(not_midi)?;
                index += size;
                let channel = status & 0x0f;
                match status & 0xf0 {
                    0x90 if data[1] > 0 => {
                        found
                            .notes
                            .push((track, channel, tick, data[0], Some(data[1])));
                    }
                    0x80 | 0x90 => found.notes.push((track, channel, tick, data[0], None)),
                    _ => {}
                }
            }
            _ => return Err(not_midi()),
        }
    }
    Ok(())
}

/// Seconds from the start of the file to `tick`, following every tempo
/// change before it.
fn seconds(tempos: &[(u64, u32)], division: u16, tick: u64) -> f64 {
    let mut time = 0.0;
    let mut from = 0;
    let mut per_quarter = 500_000.0;
    #[allow(clippy::cast_precision_loss)]
    let span =
        |ticks: u64, per_quarter: f64| ticks as f64 * per_quarter / f64::from(division) / 1e6;
    for &(change, tempo) in tempos {
        if change >= tick {
            break;
        }
        time += span(change - from, per_quarter);
        from = change;
        per_quarter = f64::from(tempo);
    }
    time + span(tick - from, per_quarter)
}

/// Reads the notes out of a standard MIDI file, one track per instrument.
///
/// Notes on MIDI channel 10 are drums, as every MIDI file agrees. Tempo
/// changes anywhere in the file are followed, so seconds come out right.
///
/// # Errors
///
/// When the bytes are not a MIDI file this can read.
pub fn read_midi(bytes: &[u8]) -> Result<Vec<Track>, String> {
    if bytes.len() < 14 || &bytes[..4] != b"MThd" {
        return Err(not_midi());
    }
    let header = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let track_count = usize::from(u16::from_be_bytes([bytes[10], bytes[11]]));
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    if division & 0x8000 != 0 || division == 0 {
        return Err("MIDI files timed in frames are not read; save it with beats".to_owned());
    }
    let mut found = MidiEvents {
        tempos: vec![(0, 500_000)],
        ..MidiEvents::default()
    };
    let mut at = 8 + header;
    for track in 0..track_count {
        if at + 8 > bytes.len() || &bytes[at..at + 4] != b"MTrk" {
            break;
        }
        let length =
            u32::from_be_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
                as usize;
        let body = bytes.get(at + 8..at + 8 + length).ok_or_else(not_midi)?;
        at += 8 + length;
        read_track(track, body, &mut found)?;
    }
    found.tempos.sort_by_key(|&(tick, _)| tick);
    found
        .notes
        .sort_by_key(|&(track, channel, tick, _, on)| (track, channel, tick, on.is_some()));
    let mut tracks: BTreeMap<(usize, bool), Vec<Played>> = BTreeMap::new();
    let mut sounding: BTreeMap<(usize, u8, u8), Vec<(u64, u8)>> = BTreeMap::new();
    for &(track, channel, tick, pitch, on) in &found.notes {
        let key = (track, channel, pitch);
        if let Some(velocity) = on {
            sounding.entry(key).or_default().push((tick, velocity));
            continue;
        }
        let Some((began, velocity)) = sounding
            .get_mut(&key)
            .and_then(|starts| (!starts.is_empty()).then(|| starts.remove(0)))
        else {
            continue;
        };
        tracks
            .entry((track, channel == 9))
            .or_default()
            .push(Played {
                start: seconds(&found.tempos, division, began),
                end: seconds(&found.tempos, division, tick),
                pitch,
                velocity,
            });
    }
    Ok(tracks
        .into_iter()
        .map(|((track, drum), mut notes)| {
            notes.sort_by(|left, right| left.start.total_cmp(&right.start));
            let name = found
                .names
                .get(track)
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    if drum {
                        "Drums".to_owned()
                    } else {
                        format!("Track {}", track + 1)
                    }
                });
            Track { name, drum, notes }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn played(notes: &[(f64, f64, u8)]) -> Vec<Played> {
        notes
            .iter()
            .map(|&(start, end, pitch)| Played {
                start,
                end,
                pitch,
                velocity: 90,
            })
            .collect()
    }

    /// Quarter notes at `bpm`, starting `offset` seconds in.
    fn quarters(bpm: f64, offset: f64, pitches: &[u8]) -> Vec<Played> {
        let beat = 60.0 / bpm;
        pitches
            .iter()
            .enumerate()
            .map(|(index, &pitch)| {
                #[allow(clippy::cast_precision_loss)]
                let start = offset + index as f64 * beat;
                Played {
                    start,
                    end: start + beat * 0.9,
                    pitch,
                    velocity: 90,
                }
            })
            .collect()
    }

    #[test]
    fn a_steady_melody_is_read_at_the_tempo_it_was_played() {
        let notes = quarters(
            100.0,
            0.3,
            &[60, 62, 64, 65, 67, 69, 71, 72, 71, 69, 67, 65],
        );
        let (reading, written) = read(&notes, None);
        assert!((reading.bpm - 100.0).abs() <= 2.0, "{}", reading.bpm);
        assert_eq!(reading.beats_per_bar, 4);
        let starts: Vec<u32> = written.iter().map(|note| note.start).collect();
        assert!(
            starts.windows(2).all(|pair| pair[1] - pair[0] == 4),
            "{starts:?}"
        );
    }

    #[test]
    fn a_quick_beat_is_counted_as_a_quarter_a_player_would_count() {
        let notes = quarters(200.0, 0.0, &[60; 24]);
        let (reading, _) = read(&notes, None);
        assert!(
            reading.bpm >= 60.0 && reading.bpm <= 160.0,
            "{}",
            reading.bpm
        );
    }

    #[test]
    fn a_player_who_slows_down_is_followed_rather_than_left_behind() {
        let mut notes = Vec::new();
        let mut time = 0.0;
        let mut beat = 0.6;
        for index in 0..24_u8 {
            notes.push(Played {
                start: time,
                end: time + beat * 0.8,
                pitch: 60 + index % 8,
                velocity: 90,
            });
            time += beat;
            beat *= 1.01;
        }
        let (_, written) = read(&notes, None);
        let starts: Vec<u32> = written.iter().map(|note| note.start).collect();
        assert!(
            starts.windows(2).all(|pair| pair[1] - pair[0] == 4),
            "{starts:?}"
        );
    }

    #[test]
    fn a_waltz_that_leans_on_every_third_beat_has_three_beats_to_the_bar() {
        let mut notes = Vec::new();
        for bar in 0..8 {
            for beat in 0..3 {
                let start = f64::from(bar * 3 + beat) * 0.5;
                let (pitch, length, velocity) = if beat == 0 {
                    (48, 0.45, 120)
                } else {
                    (64, 0.2, 50)
                };
                notes.push(Played {
                    start,
                    end: start + length,
                    pitch,
                    velocity,
                });
            }
        }
        let (reading, _) = read(&notes, None);
        assert_eq!(reading.beats_per_bar, 3);
    }

    #[test]
    fn the_key_is_the_one_whose_pitches_are_heard_most() {
        let g_major = quarters(
            100.0,
            0.0,
            &[67, 69, 71, 72, 74, 76, 78, 79, 74, 71, 67, 62],
        );
        assert_eq!(
            key_of(&g_major),
            Key {
                fifths: 1,
                minor: false
            }
        );
        let f_major = quarters(
            100.0,
            0.0,
            &[65, 67, 69, 70, 72, 74, 76, 77, 72, 69, 65, 60],
        );
        assert_eq!(key_of(&f_major).fifths, -1);
        assert_eq!(
            Key {
                fifths: -3,
                minor: true
            }
            .name(),
            "C minor"
        );
        assert_eq!(
            Key {
                fifths: 2,
                minor: false
            }
            .name(),
            "D major"
        );
    }

    #[test]
    fn a_long_note_across_a_barline_is_written_as_two_tied_notes() {
        let notes = vec![Written {
            start: 12,
            length: 8,
            pitch: 60,
        }];
        let events = line(&notes, 4, true, 32);
        let mut xml = String::new();
        let key = Key {
            fifths: 0,
            minor: false,
        };
        write_bar(&mut xml, &events, 0, 16, 1, key);
        assert!(xml.contains("<tie type=\"start\"/>"), "{xml}");
        let mut second = String::new();
        write_bar(&mut second, &events, 16, 16, 1, key);
        assert!(second.contains("<tie type=\"stop\"/>"), "{second}");
    }

    #[test]
    fn written_lengths_start_where_a_player_expects_them() {
        assert_eq!(pieces(0, 16), vec![16]);
        assert_eq!(pieces(0, 6), vec![6]);
        assert_eq!(pieces(1, 4), vec![3, 1]);
        assert_eq!(pieces(4, 12), vec![12]);
        assert_eq!(pieces(2, 8), vec![6, 2]);
    }

    #[test]
    fn black_keys_are_spelled_as_the_key_signature_spells_them() {
        assert_eq!(
            spell(
                61,
                Key {
                    fifths: 2,
                    minor: false
                }
            ),
            ('C', 1, 4)
        );
        assert_eq!(
            spell(
                61,
                Key {
                    fifths: -4,
                    minor: false
                }
            ),
            ('D', -1, 4)
        );
    }

    #[test]
    fn an_accidental_is_shown_once_a_bar_and_a_natural_cancels_it() {
        let notes = vec![
            Written {
                start: 0,
                length: 4,
                pitch: 66,
            },
            Written {
                start: 4,
                length: 4,
                pitch: 66,
            },
            Written {
                start: 8,
                length: 4,
                pitch: 65,
            },
        ];
        let events = line(&notes, 4, true, 16);
        let mut xml = String::new();
        write_bar(
            &mut xml,
            &events,
            0,
            16,
            1,
            Key {
                fifths: 0,
                minor: false,
            },
        );
        assert_eq!(
            xml.matches("<accidental>sharp</accidental>").count(),
            1,
            "{xml}"
        );
        assert_eq!(
            xml.matches("<accidental>natural</accidental>").count(),
            1,
            "{xml}"
        );
    }

    #[test]
    fn notes_on_both_sides_of_middle_c_make_a_piano_score_and_high_ones_one_staff() {
        let both = played(&[
            (0.0, 0.5, 48),
            (0.0, 0.5, 72),
            (0.6, 1.1, 50),
            (0.6, 1.1, 74),
        ]);
        let piano = score("Both", &both, Some(100.0));
        assert_eq!(piano.reading.staves, Staves::Piano);
        assert!(piano.musicxml.contains("<staves>2</staves>"));
        assert!(piano.musicxml.contains("<backup>"));
        let high = played(&[(0.0, 0.5, 72), (0.6, 1.1, 74)]);
        assert_eq!(
            score("High", &high, Some(100.0)).reading.staves,
            Staves::Treble
        );
    }

    #[test]
    fn every_bar_of_the_musicxml_adds_up_to_a_full_bar() {
        let notes = quarters(
            96.0,
            0.21,
            &[60, 64, 67, 72, 71, 67, 62, 59, 60, 55, 52, 48, 60],
        );
        let written = score("Bars & <things>", &notes, None);
        assert!(written.musicxml.contains("Bars &amp; &lt;things&gt;"));
        let bar = written.reading.beats_per_bar * DIVISIONS;
        for measure in written.musicxml.split("<measure ").skip(1) {
            for staff in measure.split("<backup>") {
                let mut total = 0;
                for note in staff.split("<note>").skip(1) {
                    if note.starts_with("<chord/>") {
                        continue;
                    }
                    let duration = note
                        .split("<duration>")
                        .nth(1)
                        .and_then(|rest| rest.split('<').next())
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or(0);
                    total += duration;
                }
                assert_eq!(total, bar, "{measure}");
            }
        }
    }

    #[test]
    fn the_melody_part_keeps_the_highest_note_at_each_moment() {
        let tracks = vec![Track {
            name: "Piano".to_owned(),
            drum: false,
            notes: played(&[(0.0, 1.0, 48), (0.0, 1.0, 72), (0.5, 1.0, 74)]),
        }];
        let melody = choose(&tracks, &Part::Melody).expect("notes");
        assert_eq!(
            melody.iter().map(|note| note.pitch).collect::<Vec<_>>(),
            vec![72, 74]
        );
        assert!((melody[0].end - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_part_that_was_not_heard_is_refused_with_the_parts_that_were() {
        let tracks = vec![
            Track {
                name: "Bass".to_owned(),
                drum: false,
                notes: played(&[(0.0, 1.0, 40)]),
            },
            Track {
                name: "Drums".to_owned(),
                drum: true,
                notes: played(&[(0.0, 0.1, 36)]),
            },
        ];
        let refusal = choose(&tracks, &Part::Track("Violin".to_owned())).expect_err("no violin");
        assert!(
            refusal.contains("Bass") && !refusal.contains("Drums"),
            "{refusal}"
        );
        assert_eq!(
            choose(&tracks, &Part::Track("bass".to_owned()))
                .expect("bass")
                .len(),
            1
        );
    }

    #[test]
    fn a_midi_file_is_read_in_seconds_with_its_drums_kept_apart() {
        // One track, 480 ticks a quarter at 120 beats a minute: middle C for
        // one beat, then a drum hit on channel 10.
        let mut track = vec![
            0x00, 0xff, 0x03, 0x05, b'P', b'i', b'a', b'n', b'o', 0x00, 0xff, 0x51, 0x03, 0x07,
            0xa1, 0x20, 0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 0, 0x00, 0x99, 36, 100, 0x60,
            0x89, 36, 0, 0x00, 0xff, 0x2f, 0x00,
        ];
        let mut file = b"MThd".to_vec();
        file.extend([0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xe0]);
        file.extend(b"MTrk");
        file.extend(u32::try_from(track.len()).expect("small").to_be_bytes());
        file.append(&mut track);
        let tracks = read_midi(&file).expect("midi");
        assert_eq!(tracks.len(), 2);
        let piano = tracks.iter().find(|track| !track.drum).expect("piano");
        assert_eq!(piano.name, "Piano");
        assert_eq!(piano.notes[0].pitch, 60);
        assert!((piano.notes[0].end - 0.5).abs() < 1e-6, "{:?}", piano.notes);
        assert!(tracks.iter().any(|track| track.drum));
        assert!(read_midi(b"not a midi file at all").is_err());
    }
}
