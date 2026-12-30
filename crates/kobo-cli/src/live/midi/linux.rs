//! Match the USB device above each ALSA raw MIDI port. ALSA's card name
//! alone may say only "MIDI Gadget", which is shared by unrelated hardware.
use super::synth::{Synth, BLOCK_BYTES};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn cobalt(product: &str, maker: &str, serial: &str) -> bool {
    maker == "Cobalt"
        && serial.starts_with("cobalt")
        && (product == "Kobo reader" || product.starts_with("Cobalt on "))
}

fn reader_port(dir: &Path) -> io::Result<Option<(String, PathBuf)>> {
    let mut found = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with("midiC") || !name.ends_with("D0") {
            continue;
        }
        let Ok(path) = fs::canonicalize(entry.path()) else {
            continue;
        };
        let Some(device) = path.ancestors().find(|d| d.join("idVendor").exists()) else {
            continue;
        };
        let field = |f| {
            fs::read_to_string(device.join(f))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let product = field("product");
        if cobalt(&product, &field("manufacturer"), &field("serial")) {
            if found.is_some() {
                return Err(io::Error::other("Connect just one Cobalt reader to play."));
            }
            found = Some((product, Path::new("/dev/snd").join(name)));
        }
    }
    Ok(found)
}

// MIDI real-time messages may occur even inside a note. A new non-real-time
// status replaces both the previous running status and any unfinished note.
#[derive(Default)]
struct Decoder {
    status: u8,
    first: Option<u8>,
}

impl Decoder {
    fn push(&mut self, byte: u8) -> Option<[u8; 3]> {
        match byte {
            0xff => {
                *self = Self::default();
                return Some([0xb0, 120, 0]);
            }
            0xf8.. => {}
            0x80.. => {
                self.status = byte;
                self.first = None;
            }
            _ if matches!(self.status, 0x80 | 0x89 | 0x90 | 0x99 | 0xb0 | 0xb9) => {
                if let Some(first) = self.first.take() {
                    return Some([self.status, first, byte]);
                }
                self.first = Some(byte);
            }
            _ => {}
        }
        None
    }
}

pub(super) fn listen(synth: &mut Synth) -> Result<(), String> {
    eprintln!("Waiting for a Cobalt reader. Choose USB MIDI and play. Ctrl+C stops.");
    let (name, port) = loop {
        match reader_port(Path::new("/sys/class/sound")) {
            Ok(Some(reader)) => break reader,
            Ok(None) => std::thread::sleep(Duration::from_millis(400)),
            Err(err) => return Err(format!("Could not find the ALSA MIDI port: {err}")),
        }
    };
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK on the x86_64 and arm64 Linux hosts Cobalt ships.
        options.custom_flags(0x800);
    }
    let mut file = options.open(&port).map_err(|e| {
        format!(
            "Could not open {}. Check MIDI permissions and close other players. {e}",
            port.display()
        )
    })?;
    eprintln!("Listening to {name}.");
    // Keyboard and MIDI ports appear at the same time. Leave the sound
    // device alone until the reader actually sends a complete MIDI message.
    let mut decoder = Decoder::default();
    let mut byte = [0];
    loop {
        match file.read(&mut byte) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                if let Some(event) = decoder.push(byte[0]) {
                    synth.event(event);
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("Could not read MIDI: {e}")),
        }
    }
    play(file, decoder, synth)
}

fn play(mut file: fs::File, mut decoder: Decoder, synth: &mut Synth) -> Result<(), String> {
    let mut player = Command::new("aplay")
        .args([
            "-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", "48000", "-B", "40000", "-F",
            "10000",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start aplay. Install alsa-utils for playback. {e}"))?;
    let mut input = [0; 768];
    let mut out = [0; BLOCK_BYTES];
    let mut next = Instant::now();
    let result = (|| -> io::Result<()> {
        let mut audio = player.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        loop {
            match file.read(&mut input) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    for &byte in &input[..n] {
                        if let Some(event) = decoder.push(byte) {
                            synth.event(event);
                        }
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e),
            }
            synth.render(&mut out);
            audio.write_all(&out)?;
            // Keep no more than one block ahead even when aplay's pipe is large.
            next = (next + Duration::from_millis(10)).max(Instant::now());
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    })();
    let _ = player.kill();
    let _ = player.wait();
    result.map_err(|e| format!("MIDI playback ended. Check the cable and audio output. {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cobalt_readers_are_opened() {
        assert!(cobalt("Kobo reader", "Cobalt", "cobaltN123"));
        assert!(cobalt("Cobalt on Clara BW", "Cobalt", "cobaltN123"));
        assert!(!cobalt("MIDI Gadget", "Cobalt", "cobaltN123"));
        assert!(!cobalt("Kobo reader", "Other", "cobaltN123"));
        assert!(!cobalt("Kobo reader", "Cobalt", "other"));
    }

    #[test]
    fn running_status_survives_clock_but_not_a_new_message() {
        let mut decoder = Decoder::default();
        let events = [0x90, 60, 0xf8, 100, 60, 0, 0xf0, 15, 23, 0xf7, 0x99, 36, 99]
            .into_iter()
            .filter_map(|byte| decoder.push(byte))
            .collect::<Vec<_>>();
        assert_eq!(events, [[0x90, 60, 100], [0x90, 60, 0], [0x99, 36, 99]]);
    }
}
