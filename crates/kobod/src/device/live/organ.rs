//! A sideways manual. Sound goes out on contact, independent of paint.
use super::{label, rect};
use kobo_hal::touch::TouchEvent;
use kobo_ui::{Rect, Surface};
use std::time::{Duration, Instant};

#[derive(Default, PartialEq, Eq)]
enum Layout {
    #[default]
    Keys,
    Chords,
    Steps,
}

pub(super) struct Organ {
    page: Layout,
    base: u8,
    sustain: bool,
    held: Vec<u8>,
    sounding: Vec<u8>,
    lights: Lights,
    pattern: [u16; 4],
    drums: [bool; 4],
    bpm: u16,
    next: Option<Instant>,
    step: usize,
    pub(super) out: Vec<[u8; 3]>,
}

/// One bit per semitone above the current octave. Keep the most recent
/// strike until ink can show it, even when the note has already ended.
#[derive(Default)]
struct Lights {
    pending: u32,
    shown: u32,
    until: Option<Instant>,
}

const WHITE: [u8; 10] = [0, 2, 4, 5, 7, 9, 11, 12, 14, 16];
const PADS: [u8; 4] = [36, 38, 42, 46];
const NAMES: [&str; 10] = ["C", "D", "E", "F", "G", "A", "B", "C", "D", "E"];

impl Default for Organ {
    fn default() -> Self {
        Self {
            page: Layout::Keys,
            base: 48,
            sustain: false,
            held: vec![],
            sounding: vec![],
            lights: Lights::default(),
            pattern: [0; 4],
            drums: [false; 4],
            bpm: 100,
            next: None,
            step: 0,
            out: vec![],
        }
    }
}

impl Organ {
    fn release(&mut self) {
        self.held.clear();
        if !self.sustain {
            self.silence();
        }
    }

    fn silence(&mut self) {
        for key in self.sounding.drain(..) {
            self.out.push([0x80, key, 0]);
        }
    }

    pub(super) fn stop(&mut self) {
        self.lights.pending = 0;
        self.lights.until = None;
        self.held.clear();
        self.silence();
        self.next = None;
        self.step = 0;
        self.sustain = false;
        self.release_drums();
    }

    fn release_drums(&mut self) {
        for (active, pitch) in self.drums.iter_mut().zip(PADS) {
            if std::mem::take(active) {
                self.out.push([0x89, pitch, 0]);
            }
        }
    }

    fn play(&mut self, notes: Vec<u8>) {
        if self.held == notes {
            return;
        }
        if !self.sustain {
            self.sounding.retain(|key| {
                if notes.contains(key) {
                    true
                } else {
                    self.out.push([0x80, *key, 0]);
                    false
                }
            });
        }
        for &pitch in &notes {
            if !self.sounding.contains(&pitch) {
                self.sounding.push(pitch);
                self.out.push([0x90, pitch, 100]);
            }
        }
        self.held = notes;
        self.lights.pending = self.pressed();
    }

    pub(super) fn pair(&mut self, points: [Option<(u32, u32)>; 2], w: i32, h: i32) {
        if self.page != Layout::Keys || points == [None; 2] {
            return;
        }
        let manual = keys(w, h);
        let mut notes: Vec<_> = points
            .into_iter()
            .flatten()
            .filter_map(|(x, y)| {
                manual
                    .iter()
                    .rev()
                    .find(|(r, _, _)| r.contains(y as i32, h - 1 - x as i32))
                    .map(|(_, pitch, _)| self.base + pitch)
            })
            .collect();
        notes.sort_unstable();
        notes.dedup();
        self.play(notes);
    }

    pub(super) fn tick(&mut self, now: Instant) {
        let Some(due) = self.next.filter(|&d| now >= d) else {
            return;
        };
        self.release_drums();
        for (row, pitch) in PADS.iter().enumerate() {
            if self.pattern[row] & (1 << self.step) != 0 {
                self.drums[row] = true;
                self.out.push([0x99, *pitch, 100]);
            }
        }
        self.step = (self.step + 1) % 16;
        let delta = Duration::from_micros(15_000_000 / u64::from(self.bpm));
        self.next = Some(if due + delta <= now {
            now + delta
        } else {
            due + delta
        });
    }

    pub(super) fn changes_controls(&self, event: TouchEvent, width: usize) -> bool {
        match event {
            TouchEvent::Down { x, .. } => {
                self.page == Layout::Steps || x as usize >= width - 2 * (width / 7)
            }
            TouchEvent::Cancel => self.sustain || self.playing(),
            _ => false,
        }
    }
    pub(super) fn playing(&self) -> bool {
        self.next.is_some()
    }

    // Return false for Close. The same rectangles drive drawing and hits.
    pub(super) fn touch(&mut self, event: TouchEvent, w: i32, h: i32) -> bool {
        let down = matches!(event, TouchEvent::Down { .. });
        let (x, y) = match event {
            TouchEvent::Down { x, y } | TouchEvent::Move { x, y } => (y as i32, h - 1 - x as i32),
            TouchEvent::Up { x, y } => {
                self.release();
                return !(h - 1 - (x as i32) < h / 7 && 4 * (y as i32) / w == 3);
            }
            TouchEvent::Pinch { .. } => {
                self.release();
                return true;
            }
            TouchEvent::Cancel => {
                self.stop();
                return true;
            }
        };
        let bar = h / 7;
        if y < bar {
            self.release();
            if !down {
                return true;
            }
            self.stop();
            self.page = match 4 * x / w {
                0 => Layout::Keys,
                1 => Layout::Chords,
                2 => Layout::Steps,
                _ => return true,
            };
        } else if y < 2 * bar {
            self.release();
            if !down {
                return true;
            }
            let part = 4 * x / w;
            if self.page == Layout::Steps {
                match part {
                    0 => self.bpm = self.bpm.saturating_sub(5).max(40),
                    1 => self.bpm = (self.bpm + 5).min(220),
                    2 => self.pattern = [0; 4],
                    _ if self.playing() => self.stop(),
                    _ => self.next = Some(Instant::now()),
                }
            } else {
                match part {
                    0 => {
                        self.stop();
                        self.base = self.base.saturating_sub(12).max(24);
                    }
                    1 => {
                        self.stop();
                        self.base = (self.base + 12).min(96);
                    }
                    2 => {
                        self.sustain = !self.sustain;
                        if !self.sustain {
                            self.silence();
                        }
                    }
                    _ => self.stop(),
                }
            }
        } else {
            match self.page {
                Layout::Keys => {
                    if let Some((_, pitch, _)) = keys(w, h)
                        .into_iter()
                        .rev()
                        .find(|(r, _, _)| r.contains(x, y))
                    {
                        self.play(vec![self.base + pitch]);
                    }
                }
                Layout::Chords => {
                    let degree = ((7 * x / w).clamp(0, 6)) as usize;
                    self.play(vec![
                        self.base + WHITE[degree],
                        self.base + WHITE[degree + 2],
                        self.base + WHITE[degree + 4],
                    ]);
                }
                Layout::Steps if down => {
                    for (index, cell) in grid(w, h).enumerate() {
                        if cell.contains(x, y) {
                            self.pattern[index / 16] ^= 1 << (index % 16);
                        }
                    }
                }
                Layout::Steps => {}
            }
        }
        true
    }

    fn pressed(&self) -> u32 {
        // Chords have a single pad, identified by the root note.
        let mut mask = 0;
        for &pitch in &self.held {
            mask |= 1 << (pitch - self.base);
            if self.page == Layout::Chords {
                break;
            }
        }
        mask
    }

    /// Invert just the changing key tips in the finished, rotated frame.
    /// Give short taps time to show. Fast slides go straight to the latest
    /// position, and no more ink is needed while the same fingers stay down.
    pub(super) fn feedback(&mut self, target: &mut Surface, now: Instant) -> bool {
        if self.lights.until.is_some_and(|until| now < until) {
            return false;
        }
        let next = if self.lights.pending != 0 {
            self.lights.until = Some(now + Duration::from_millis(100));
            std::mem::take(&mut self.lights.pending)
        } else {
            self.pressed()
        };
        let changed = self.lights.shown ^ next;
        if changed == 0 {
            return false;
        }
        self.lights.shown = next;
        let (w, h) = (target.height as i32, target.width as i32);
        let mut flip = |r: Rect| {
            target.invert_rect(rect(h - r.y - r.height, r.x, r.height, r.width));
        };
        match self.page {
            Layout::Keys => {
                for (r, pitch, name) in keys(w, h) {
                    if changed & (1 << pitch) != 0 {
                        // Stay below the overlapping black keys on each white key.
                        let length = if name.is_empty() { r.height / 4 } else { 96 };
                        flip(rect(
                            r.x + 4,
                            r.y + r.height - length - 4,
                            r.width - 8,
                            length,
                        ));
                    }
                }
            }
            Layout::Chords => {
                let bar = h / 7;
                for (i, pitch) in WHITE[..7].iter().enumerate() {
                    if changed & (1 << pitch) != 0 {
                        flip(rect(i as i32 * w / 7 + 4, (h + bar) / 2, w / 7 - 8, bar));
                    }
                }
            }
            Layout::Steps => {}
        }
        true
    }

    pub(super) fn draw(&mut self, target: &mut Surface) {
        let (w, h) = (target.height as i32, target.width as i32);
        let mut s = Surface::new(target.height, target.width);
        let bar = h / 7;
        let page = match self.page {
            Layout::Keys => 0,
            Layout::Chords => 1,
            Layout::Steps => 2,
        };
        for (i, text) in ["Organ", "Chords", "Sequencer", "Close"].iter().enumerate() {
            let r = rect(i as i32 * w / 4, 0, w / 4, bar);
            label(&mut s, r, text, i == page);
        }
        let controls = if page == 2 {
            [
                format!("−  {} BPM", self.bpm),
                "+  Tempo".into(),
                "Clear".into(),
                if self.playing() { "Stop" } else { "Play" }.into(),
            ]
        } else {
            [
                format!("−  C{}", self.base / 12 - 1),
                "+  Octave".into(),
                if self.sustain {
                    "Sustain on"
                } else {
                    "Sustain"
                }
                .into(),
                "All off".into(),
            ]
        };
        for (i, text) in controls.iter().enumerate() {
            label(
                &mut s,
                rect(i as i32 * w / 4, bar, w / 4, bar),
                text,
                (page != 2 && i == 2 && self.sustain) || (page == 2 && i == 3 && self.playing()),
            );
        }
        match self.page {
            Layout::Keys => {
                for (r, _, name) in keys(w, h) {
                    let black = name.is_empty();
                    s.fill_rect(r, if black { 0 } else { 255 });
                    s.stroke_rect(r, 0);
                    if !black {
                        label(&mut s, rect(r.x, h - 100, r.width, 96), name, false);
                    }
                }
            }
            Layout::Chords => {
                for (i, chord) in ["C", "Dm", "Em", "F", "G", "Am", "Bdim"].iter().enumerate() {
                    label(
                        &mut s,
                        rect(i as i32 * w / 7, bar * 2, w / 7, h - bar * 2),
                        chord,
                        false,
                    );
                }
            }
            Layout::Steps => {
                for (i, r) in grid(w, h).enumerate() {
                    if i % 16 == 0 {
                        label(
                            &mut s,
                            rect(0, r.y, w / 8, r.height),
                            ["Kick", "Snare", "Hat", "Open"][i / 16],
                            false,
                        );
                    }
                    let tile = rect(r.x + 4, r.y + 5, r.width - 8, r.height - 10);
                    if self.pattern[i / 16] & (1 << (i % 16)) != 0 {
                        s.fill_rect(tile, 0);
                    } else {
                        s.stroke_rect(tile, 0);
                    }
                }
            }
        }
        for (y, row) in target.pixels.chunks_exact_mut(target.width).enumerate() {
            for (x, value) in row.iter_mut().rev().enumerate() {
                *value = s.pixels[x * s.width + y];
            }
        }
        // A new page or a control change replaces the old inverted pixels.
        self.lights.shown = 0;
        self.lights.until = None;
        self.feedback(target, Instant::now());
    }
}

fn grid(w: i32, h: i32) -> impl Iterator<Item = Rect> {
    let top = 2 * (h / 7);
    (0..64).map(move |i| {
        let width = w - w / 8;
        rect(
            w / 8 + (i % 16) * width / 16,
            top + i / 16 * (h - top) / 4,
            width / 16,
            (h - top) / 4,
        )
    })
}

fn keys(w: i32, h: i32) -> Vec<(Rect, u8, &'static str)> {
    let mut buttons = vec![];
    let top = 2 * (h / 7);
    for i in 0..10 {
        let start = i * w / 10;
        buttons.push((
            rect(start, top, (i + 1) * w / 10 - start, h - top),
            WHITE[i as usize],
            NAMES[i as usize],
        ));
    }
    for i in [1, 2, 4, 5, 6, 8, 9] {
        buttons.push((
            rect(i * w / 10 - w / 34, top, w / 17, (h - top) * 3 / 5),
            WHITE[i as usize] - 1,
            "",
        ));
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn black_keys_win_and_gliding_releases_before_retrigger() {
        let mut organ = Organ::default();
        organ.touch(TouchEvent::Down { x: 400, y: 100 }, 1000, 700);
        organ.touch(TouchEvent::Move { x: 100, y: 140 }, 1000, 700);
        organ.touch(TouchEvent::Cancel, 1000, 700);
        assert_eq!(
            &organ.out[..4],
            &[[144, 49, 100], [128, 49, 0], [144, 50, 100], [128, 50, 0]]
        );
    }
    #[test]
    fn lifting_either_finger_preserves_the_other() {
        let mut organ = Organ::default();
        organ.pair([Some((100, 45)), Some((100, 135))], 1000, 700);
        organ.pair([Some((100, 135)), None], 1000, 700);
        assert_eq!(organ.out, [[144, 48, 100], [144, 50, 100], [128, 48, 0]]);
    }
    #[test]
    fn a_quick_black_key_tap_outlasts_note_off_without_changing_the_white_key() {
        let mut organ = Organ::default();
        let mut screen = Surface::new(700, 1000);
        organ.draw(&mut screen);
        let before = screen.clone();
        let now = Instant::now();
        organ.touch(TouchEvent::Down { x: 400, y: 100 }, 1000, 700);
        organ.touch(TouchEvent::Up { x: 400, y: 100 }, 1000, 700);
        assert_eq!(organ.out, [[144, 49, 100], [128, 49, 0]]);
        assert!(organ.feedback(&mut screen, now));
        assert_eq!(screen.pixels[700 * 100 + 230], 255);
        assert_eq!(before.pixels[700 * 100 + 230], 0);
        assert_eq!(screen.pixels[700 * 45 + 20], 255);
        assert!(!organ.feedback(&mut screen, now + Duration::from_millis(40)));
        assert!(organ.feedback(&mut screen, now + Duration::from_millis(110)));
        assert!(screen == before);
    }

    #[test]
    fn a_slide_and_two_touches_show_only_the_latest_positions() {
        let mut organ = Organ::default();
        let mut screen = Surface::new(700, 1000);
        organ.draw(&mut screen);
        let before = screen.clone();
        let mut now = Instant::now();
        organ.touch(TouchEvent::Down { x: 100, y: 45 }, 1000, 700);
        assert!(organ.feedback(&mut screen, now));
        organ.touch(TouchEvent::Move { x: 100, y: 135 }, 1000, 700);
        assert!(!organ.feedback(&mut screen, now));
        organ.pair([Some((100, 135)), Some((100, 235))], 1000, 700);
        now += Duration::from_millis(100);
        assert!(organ.feedback(&mut screen, now));
        assert_eq!(screen.pixels[700 * 45 + 20], 255);
        assert_eq!(screen.pixels[700 * 135 + 20], 0);
        assert_eq!(screen.pixels[700 * 235 + 20], 0);
        let held = screen.clone();
        now += Duration::from_secs(1);
        assert!(!organ.feedback(&mut screen, now));
        assert!(screen == held);
        organ.pair([Some((100, 235)), None], 1000, 700);
        assert!(organ.feedback(&mut screen, now));
        assert_eq!(screen.pixels[700 * 135 + 20], 255);
        assert_eq!(screen.pixels[700 * 235 + 20], 0);
        organ.touch(TouchEvent::Cancel, 1000, 700);
        assert!(organ.feedback(&mut screen, now));
        assert!(screen == before);
    }

    #[test]
    fn a_chord_lights_only_its_pad_and_sustain_does_not_hold_the_ink() {
        let mut organ = Organ {
            page: Layout::Chords,
            sustain: true,
            ..Organ::default()
        };
        let mut screen = Surface::new(700, 1000);
        organ.draw(&mut screen);
        let before = screen.clone();
        let now = Instant::now();
        organ.touch(TouchEvent::Down { x: 100, y: 40 }, 1000, 700);
        assert!(organ.feedback(&mut screen, now));
        assert_ne!(screen.pixels[700 * 40 + 240], before.pixels[700 * 40 + 240]);
        assert_eq!(
            screen.pixels[700 * 345 + 240],
            before.pixels[700 * 345 + 240]
        );
        organ.touch(TouchEvent::Up { x: 100, y: 40 }, 1000, 700);
        assert!(organ.feedback(&mut screen, now + Duration::from_secs(1)));
        assert!(screen == before);
        assert_eq!(organ.sounding, [48, 52, 55]);
        organ.touch(TouchEvent::Cancel, 1000, 700);
        assert!(organ.sounding.is_empty());
    }

    #[test]
    fn no_catch_up_burst_after_stall() {
        let now = Instant::now();
        let mut o = Organ {
            pattern: [1, 0, 0, 0],
            next: Some(now),
            ..Organ::default()
        };
        o.tick(now + Duration::from_secs(1));
        o.tick(now + Duration::from_secs(1));
        assert_eq!(o.step, 1);
        assert!(o.out.contains(&[153, 36, 100]));
        o.stop();
        assert!(!o.playing());
    }
}
