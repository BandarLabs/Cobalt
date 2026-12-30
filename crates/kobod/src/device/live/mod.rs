//! Live lives in the panel owner. No application gets a framebuffer, input
//! node, MIDI device or network listener. The companion arrives over SSH.
#![allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]
mod keys;
mod organ;
mod wire;
use super::{Painter, COBALT_ROOT};
use kobo_hal::touch::TouchEvent;
use kobo_ui::{FontSize, Rect, Surface};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::mpsc::{Sender, SyncSender},
    time::Instant,
};
pub(crate) use wire::bridge;
pub(super) use wire::watch;

pub(super) fn enabled() -> bool {
    fs::read_to_string(Path::new(COBALT_ROOT).join("state/settings/live-tools"))
        .is_ok_and(|s| s.trim() == "on")
}
fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}
fn label(s: &mut Surface, r: Rect, text: &str, selected: bool) {
    let size = if kobo_ui::measure_text(text, FontSize::Body).0 < r.width - 8 {
        FontSize::Body
    } else {
        FontSize::Caption
    };
    let (w, h) = kobo_ui::measure_text(text, size);
    let (ink, paper) = if selected { (255, 0) } else { (0, 255) };
    s.fill_rect(r, paper);
    s.stroke_rect(r, 0);
    kobo_ui::draw_text(
        s,
        text,
        r.x + (r.width - w) / 2,
        r.y + (r.height - h) / 2,
        size,
        ink,
        r,
    );
}

pub(super) enum Command {
    Keyboard(SyncSender<String>),
    Start(bool, SyncSender<String>),
    Frame(Vec<u8>),
    Freeze,
    Resume,
    End,
}
pub(super) struct Request(pub Command, pub Sender<&'static str>);

struct Output {
    cable: Option<fs::File>,
    host: Option<SyncSender<String>>,
}
impl Output {
    fn open(host: Option<SyncSender<String>>) -> Self {
        let cable = (0..8).find_map(|n| {
            let name = fs::read_to_string(format!("/proc/asound/card{n}/id")).ok()?;
            if name.trim() != "fmidi" {
                return None;
            }
            let file = fs::OpenOptions::new()
                .write(true)
                .open(format!("/dev/snd/midiC{n}D0"))
                .ok()?;
            kobo_abi::set_nonblocking(&file).ok()?;
            Some(file)
        });
        Self { cable, host }
    }
    // Serial, keyboard and MIDI enumerate together. A silent All Notes Off
    // marks the actual USB MIDI choice and clears stale notes on the host.
    // The paired Live Tools path already starts its own instrument.
    fn selected(&mut self) -> bool {
        self.cable
            .as_mut()
            .is_some_and(|port| port.write_all(&[0xb0, 123, 0]).is_ok())
    }

    fn send(&mut self, organ: &mut organ::Organ) -> bool {
        for bytes in organ.out.drain(..) {
            if let Some(port) = &mut self.cable {
                if port.write_all(&bytes).is_err() {
                    self.cable = None;
                }
            }
            if self.host.as_ref().is_some_and(|host| {
                host.try_send(format!("midi {} {} {}", bytes[0], bytes[1], bytes[2]))
                    .is_err()
            }) {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    Connected,
    Storage,
    Saving,
    NotSaved,
    NoMidi,
    NoKeys,
}

#[derive(Default)]
pub(super) struct Desk {
    attached: bool,
    check: Option<Instant>,
    chooser: Option<Prompt>,
    keys: Option<keys::Keys>,
    keyboard: Option<SyncSender<String>>,
    music: Option<(organ::Organ, Output)>,
    display: Option<SyncSender<String>>,
    frame: Option<Vec<u8>>,
    frozen: bool,
    dirty: bool,
}

impl Desk {
    pub(super) fn saving_for_storage(&self) -> bool {
        self.chooser == Some(Prompt::Saving)
    }

    pub(super) fn storage_cancelled(&mut self) {
        self.chooser = Some(Prompt::NotSaved);
        self.dirty = true;
    }

    pub(super) fn sending_keys(&self) -> bool {
        self.keys.is_some()
    }
    pub(super) fn busy(&self) -> bool {
        self.display.is_some()
            || self.music.is_some()
            || self.chooser.is_some()
            || self.sending_keys()
    }
    pub(super) fn typing(&self) -> bool {
        self.keyboard.is_some()
    }
    pub(super) fn music(&self) -> bool {
        self.music.is_some()
    }
    pub(super) fn stop(&mut self) {
        if let Some((mut organ, mut output)) = self.music.take() {
            organ.stop();
            output.send(&mut organ);
            if let Some(host) = output.host {
                let _ = host.try_send("closed".into());
            }
        }
        if let Some(host) = self.display.take() {
            let _ = host.try_send("closed".into());
        }
        self.chooser = None;
        self.keys = None;
        if let Some(host) = self.keyboard.take() {
            let _ = host.try_send("closed".into());
        }
        self.frame = None;
        self.dirty = true;
        self.frozen = false;
    }
    pub(super) fn request(&mut self, command: Command, w: usize, h: usize) -> &'static str {
        match command {
            Command::Keyboard(host) => {
                self.stop();
                self.keyboard = Some(host);
            }
            Command::Start(music, host) => {
                self.stop();
                if music {
                    self.music = Some((organ::Organ::default(), Output::open(Some(host))));
                } else {
                    self.display = Some(host);
                }
            }
            Command::Frame(frame) if self.display.is_some() && frame.len() == w * (h - 88) => {
                if !self.frozen {
                    self.frame = Some(frame);
                    self.dirty = true;
                }
                return "frame";
            }
            Command::Freeze if self.display.is_some() => return self.freeze(w, h),
            Command::Resume if self.display.is_some() => {
                self.frozen = false;
                self.dirty = true;
            }
            Command::End => {
                if !self.frozen
                    && (self.keyboard.is_some()
                        || self.display.is_some()
                        || self
                            .music
                            .as_ref()
                            .is_some_and(|(_, port)| port.host.is_some()))
                {
                    self.stop();
                }
            }
            _ => return "closed",
        }
        "ok"
    }
    fn freeze(&mut self, w: usize, h: usize) -> &'static str {
        if self.frozen {
            return "saved";
        }
        let Some(grey) = &self.frame else {
            return "empty";
        };
        if save(Path::new(super::LIBRARY), w as u32, (h - 88) as u32, grey).is_err() {
            return "failed";
        }
        self.frozen = true;
        self.dirty = true;
        "saved"
    }
    pub(super) fn touch(&mut self, event: TouchEvent, w: usize, h: usize) {
        if let Some(keys) = self.keys.as_mut() {
            if !keys.touch(event, w, h) {
                self.stop();
            }
            self.dirty |= matches!(event, TouchEvent::Up { .. });
            return;
        }
        if let Some(choice) = self.chooser {
            if let TouchEvent::Up { x, y } = event {
                let Some(row) = (0..4).find(|&i| choice_rect(w, h, i).contains(x as i32, y as i32))
                else {
                    return;
                };
                if choice != Prompt::Connected {
                    if choice == Prompt::Storage {
                        self.chooser = Some(match row {
                            2 => Prompt::Saving,
                            3 => Prompt::Connected,
                            _ => return,
                        });
                        self.dirty = true;
                    } else if choice != Prompt::Saving && row == 3 {
                        self.stop();
                    }
                    return;
                }
                match row {
                    0 => self.chooser = Some(Prompt::Storage),
                    1 => {
                        self.keys = keys::Keys::open();
                        self.chooser = self.keys.is_none().then_some(Prompt::NoKeys);
                    }
                    2 => {
                        let mut output = Output::open(None);
                        if output.selected() {
                            self.chooser = None;
                            self.music = Some((organ::Organ::default(), output));
                        } else {
                            self.chooser = Some(Prompt::NoMidi);
                        }
                    }
                    _ => self.stop(),
                }
                self.dirty = true;
            }
            return;
        }
        if let Some((o, output)) = &mut self.music {
            // Only controls and step edits need the whole layout. The keys
            // are updated in place after both fingers have been sampled.
            self.dirty |= o.changes_controls(event, w);
            let keep = o.touch(event, h as i32, w as i32);
            if !output.send(o) || !keep {
                self.stop();
            }
        } else if let TouchEvent::Up { x, y } = event {
            if y < 88 {
                if x as usize >= w * 2 / 3 {
                    self.stop();
                } else if self.frozen {
                    self.frozen = false;
                    self.dirty = true;
                    if self
                        .display
                        .as_ref()
                        .is_none_or(|tx| tx.try_send("resume".into()).is_err())
                    {
                        self.stop();
                    }
                } else {
                    let answer = self.freeze(w, h);
                    if let Some(host) = &self.display {
                        let _ = host.try_send(answer.into());
                    }
                }
            }
        }
    }
    pub(super) fn connection(&mut self, now: Instant, ready: bool) {
        if self.check.is_some_and(|t| now < t) {
            return;
        }
        self.check = Some(now + std::time::Duration::from_secs(1));
        let on = enabled();
        let connected = on && kobo_abi::cable::computer_present();
        if !on && (self.busy() || self.typing()) {
            self.stop();
        }
        if connected && !self.attached && ready && !self.busy() && self.keyboard.is_none() && on {
            self.chooser = Some(Prompt::Connected);
            self.dirty = true;
        }
        if !connected
            && self.attached
            && (self.sending_keys()
                || self.chooser.is_some()
                || self.music.as_ref().is_some_and(|(_, o)| o.host.is_none()))
        {
            self.stop();
        }
        // If the cable arrived in the middle of a gesture, wait for it to end.
        self.attached = connected && (self.attached || ready);
    }
    pub(super) fn refresh(
        &mut self,
        panel: &mut Painter,
        base: &Surface,
        contacts: &kobo_hal::input::Quiescence,
    ) -> bool {
        let (w, h) = (base.width, base.height);
        if let Some((o, output)) = &mut self.music {
            o.pair(contacts.pair(), h as i32, w as i32);
            let now = Instant::now();
            o.tick(now);
            if !output.send(o) {
                self.stop();
            } else if !self.dirty {
                return panel
                    .overlay
                    .as_mut()
                    .is_some_and(|screen| o.feedback(std::sync::Arc::make_mut(screen), now));
            }
        }
        if !std::mem::take(&mut self.dirty) {
            return false;
        }
        if !self.busy() {
            return panel.overlay.take().is_some();
        }
        let mut screen = Surface::new(w, h);
        if let Some(choice) = self.chooser {
            for (pixel, &behind) in screen.pixels.iter_mut().zip(&base.pixels) {
                *pixel = 128 + behind / 2;
            }
            choose(&mut screen, choice);
        } else if let Some(keys) = &self.keys {
            keys.draw(&mut screen);
        } else if let Some((o, _)) = &mut self.music {
            o.draw(&mut screen);
        } else {
            if let Some(bytes) = &self.frame {
                screen.pixels[88 * w..].copy_from_slice(bytes);
            }
            let width = w as i32;
            let text = if self.frozen {
                "Saved to Frozen. Tap to resume."
            } else if self.frame.is_some() {
                "Freeze and save"
            } else {
                "Waiting for a picture"
            };
            label(&mut screen, rect(0, 0, width * 2 / 3, 88), text, true);
            label(
                &mut screen,
                rect(width * 2 / 3, 0, width / 3, 88),
                "Close",
                false,
            );
        }
        panel.overlay = Some(std::sync::Arc::new(screen));
        true
    }
}

// Store an ordinary one-page comic. Use a private staging area, never the
// printer's live index or retention queue. An interrupted capture is invisible.
fn save(root: &Path, width: u32, height: u32, grey: &[u8]) -> io::Result<()> {
    use kobod::print::{
        raster::Page,
        store::{Added, Pile},
    };
    let folder = root.join("Frozen");
    fs::create_dir_all(&folder)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    let target = folder.join(format!("Snapshot {now}.cbz"));
    if target.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let stage = folder.join(format!(".capture-{now}"));
    fs::create_dir(&stage)?;
    let saved = (|| {
        let mut doc = Pile::new(&stage).begin(0)?;
        if doc.add(&Page {
            width,
            height,
            grey: grey.to_vec(),
        })? != Added::Kept
        {
            return Err(io::Error::other("snapshot exceeds reader limits"));
        }
        let file = doc.finish("Snapshot")?.file;
        fs::rename(stage.join(file), target)
    })();
    let _ = fs::remove_dir_all(stage);
    saved
}

fn inset(r: Rect, x: i32, y: i32) -> Rect {
    rect(r.x + x, r.y + y, r.width - 2 * x, r.height - 2 * y)
}

fn centered(s: &mut Surface, r: Rect, title: &str, size: FontSize, ink: u8) {
    let size = [size, FontSize::Body, FontSize::Note, FontSize::Caption]
        .into_iter()
        .find(|&f| {
            let (w, h) = kobo_ui::measure_text(title, f);
            w + 8 <= r.width && h <= r.height
        })
        .unwrap_or(FontSize::Caption);
    let (w, h) = kobo_ui::measure_text(title, size);
    kobo_ui::draw_text(
        s,
        title,
        r.x + (r.width - w) / 2,
        r.y + (r.height - h) / 2,
        size,
        ink,
        r,
    );
}

fn choice_rect(w: usize, h: usize, i: usize) -> Rect {
    let (w, h) = (w as i32, h as i32);
    rect(
        w * 19 / 100,
        h * (44 + 9 * i as i32) / 100,
        w * 62 / 100,
        h * 75 / 1000,
    )
}

// The reader and a laptop, drawn at panel resolution.
fn computer(screen: &mut Surface, width: i32, height: i32) {
    let unit = (width / 65).min(height / 85);
    let x = width / 2 - 9 * unit;
    let y = height * 23 / 100;
    let mut block = |left: i32, top: i32, w: i32, h: i32, ink| {
        screen.fill_rect(
            rect(
                x + left * unit / 4,
                y + top * unit / 4,
                w * unit / 4,
                h * unit / 4,
            ),
            ink,
        );
    };
    block(4, 0, 50, 33, 0);
    block(6, 2, 46, 29, 255);
    block(0, 34, 58, 2, 0);
    block(2, 36, 54, 1, 0);
    block(24, 34, 10, 1, 255);
    block(45, 8, 28, 32, 255);
    block(47, 10, 24, 29, 0);
    block(49, 12, 20, 23, 255);
    for top in [17, 20, 23, 26] {
        block(52, top, if top == 26 { 8 } else { 14 }, 1, 0);
    }
    block(57, 36, 4, 1, 255);
}

fn choose(s: &mut Surface, choice: Prompt) {
    let (w, h) = (s.width as i32, s.height as i32);
    let card = rect(w * 13 / 100, h * 19 / 100, w * 74 / 100, h * 62 / 100);
    s.fill_rect(card, 0);
    s.fill_rect(inset(card, 4, 4), 255);
    if choice == Prompt::Connected {
        computer(s, w, h);
        centered(
            s,
            rect(card.x + 15, h * 35 / 100, card.width - 30, h * 7 / 100),
            "Computer connected",
            FontSize::Heading,
            0,
        );
        for (i, title) in ["Transfer files", "USB keyboard", "USB MIDI", "Keep reading"]
            .iter()
            .enumerate()
        {
            let r = choice_rect(s.width, s.height, i);
            if i < 3 {
                s.invert_rounded(r, 9);
                s.invert_rounded(inset(r, 3, 3), 6);
            }
            centered(s, r, title, FontSize::Body, 0);
        }
        return;
    }
    let (title, instructions) = match choice {
        Prompt::Storage => (
            "Close Cobalt?",
            [
                "On your Kobo, tap Connect.",
                "If the prompt doesn’t appear,",
                "reconnect the USB cable.",
            ],
        ),
        Prompt::Saving => {
            centered(s, card, "Saving…", FontSize::Heading, 0);
            return;
        }
        Prompt::NotSaved => (
            "Couldn’t close Cobalt",
            [
                "An app is still busy.",
                "Save your work, then",
                "reconnect the USB cable.",
            ],
        ),
        Prompt::NoMidi => (
            "USB MIDI unavailable",
            [
                "Reconnect the USB cable.",
                "Some readers cannot act",
                "as a USB MIDI controller.",
            ],
        ),
        Prompt::NoKeys => (
            "Keyboard unavailable",
            [
                "Reconnect the USB cable.",
                "Some readers cannot act",
                "as a USB keyboard.",
            ],
        ),
        Prompt::Connected => return,
    };
    centered(
        s,
        rect(card.x + 15, h * 30 / 100, card.width - 30, h / 12),
        title,
        FontSize::Heading,
        0,
    );
    for (i, line) in instructions.iter().enumerate() {
        centered(
            s,
            rect(
                card.x + 15,
                h * (40 + 6 * i as i32) / 100,
                card.width - 30,
                h / 16,
            ),
            line,
            FontSize::Body,
            0,
        );
    }
    let dismiss = if choice == Prompt::Storage {
        label(s, choice_rect(s.width, s.height, 2), "Return to Kobo", true);
        "Cancel"
    } else {
        "Done"
    };
    centered(
        s,
        choice_rect(s.width, s.height, 3),
        dismiss,
        FontSize::Body,
        0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn selecting_usb_midi_starts_with_all_notes_off() {
        let path = std::env::temp_dir().join(format!("cobalt-midi-choice-{}", std::process::id()));
        let mut output = Output {
            cable: None,
            host: None,
        };
        assert!(!output.selected());
        output.cable = Some(fs::File::create(&path).unwrap());
        assert!(output.selected());
        drop(output);
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(bytes, [0xb0, 123, 0]);
    }

    #[test]
    fn notes_leave_before_the_panel_changes_and_idle_keys_need_no_paint() {
        let (tx, rx) = mpsc::sync_channel(8);
        let mut desk = Desk {
            music: Some((
                organ::Organ::default(),
                Output {
                    cable: None,
                    host: Some(tx),
                },
            )),
            dirty: true,
            ..Desk::default()
        };
        let mut panel = Painter::new(700, 1000);
        let base = Surface::new(700, 1000);
        let contacts = kobo_hal::input::Quiescence::default();
        assert!(desk.refresh(&mut panel, &base, &contacts));
        let resting = panel.overlay.as_deref().unwrap().clone();
        let storage = resting.width * 45 + 20;
        let overlay = panel.overlay.as_deref().unwrap().pixels.as_ptr();
        desk.touch(TouchEvent::Down { x: 100, y: 45 }, 700, 1000);
        assert_eq!(rx.try_recv().unwrap(), "midi 144 48 100");
        assert_eq!(
            panel.overlay.as_deref().unwrap().pixels[storage],
            resting.pixels[storage]
        );
        assert!(desk.refresh(&mut panel, &base, &contacts));
        assert_ne!(
            panel.overlay.as_deref().unwrap().pixels[storage],
            resting.pixels[storage]
        );
        assert_eq!(panel.overlay.as_deref().unwrap().pixels.as_ptr(), overlay);
        assert!(!desk.refresh(&mut panel, &base, &contacts));
        desk.touch(TouchEvent::Cancel, 700, 1000);
        assert_eq!(rx.try_recv().unwrap(), "midi 128 48 0");
        assert!(desk.refresh(&mut panel, &base, &contacts));
        assert!(panel.overlay.as_deref() == Some(&resting));
        assert!(!desk.refresh(&mut panel, &base, &contacts));
    }

    #[test]
    fn the_organ_owns_the_whole_close_tap() {
        let mut keys = organ::Organ::default();
        assert!(keys.touch(TouchEvent::Down { x: 1000, y: 1200 }, 1448, 1072));
        assert!(!keys.touch(TouchEvent::Up { x: 1000, y: 1200 }, 1448, 1072));
    }

    #[test]
    fn full_storage_needs_confirmation_and_can_be_cancelled() {
        let mut desk = Desk {
            chooser: Some(Prompt::Connected),
            ..Desk::default()
        };
        let tap = |desk: &mut Desk, row| {
            let area = choice_rect(1072, 1448, row);
            desk.touch(
                TouchEvent::Up {
                    x: 536,
                    y: (area.y + area.height / 2) as _,
                },
                1072,
                1448,
            );
        };
        tap(&mut desk, 0);
        tap(&mut desk, 0);
        assert!(desk.chooser == Some(Prompt::Storage));
        tap(&mut desk, 3);
        assert!(desk.chooser == Some(Prompt::Connected));
        tap(&mut desk, 0);
        tap(&mut desk, 2);
        assert!(desk.saving_for_storage());
        desk.storage_cancelled();
        assert!(!desk.saving_for_storage());
        tap(&mut desk, 3);
        assert!(!desk.busy());
    }

    #[test]
    fn the_companion_can_start_a_display_after_keep_reading() {
        let mut tools = Desk {
            chooser: Some(Prompt::Connected),
            ..Desk::default()
        };
        tools.touch(TouchEvent::Up { x: 536, y: 1080 }, 1072, 1448);
        assert!(!tools.busy());
        let (host, _) = mpsc::sync_channel(8);
        assert_eq!(tools.request(Command::Start(false, host), 1072, 1448), "ok");
        assert!(tools.chooser.is_none());
        assert_eq!(tools.request(Command::Freeze, 1072, 1448), "empty");
        assert_eq!(tools.request(Command::Frame(vec![0]), 1072, 1448), "closed");
        tools.request(Command::End, 1072, 1448);
        assert!(!tools.busy());
    }

    #[test]
    fn a_frozen_frame_survives_disconnect_and_ignores_late_pixels() {
        let (host, _) = mpsc::sync_channel(8);
        let mut tools = Desk {
            display: Some(host),
            frozen: true,
            frame: Some(vec![7; 4]),
            ..Desk::default()
        };
        assert_eq!(tools.request(Command::Frame(vec![3; 4]), 2, 90), "frame");
        tools.request(Command::End, 2, 90);
        assert_eq!(tools.frame, Some(vec![7; 4]));
        tools.touch(TouchEvent::Up { x: 1000, y: 30 }, 1072, 1448);
        assert!(!tools.busy());
    }
}
