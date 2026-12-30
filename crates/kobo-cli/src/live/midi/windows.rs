//! The Windows helper handles just `WinMM` device I/O. Each output buffer
//! requests a block from this process, prefixed with the queued input events.
//! All synthesis stays in Rust and no user input enters `PowerShell` source.
use super::synth::{Synth, BLOCK_BYTES};
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

fn bridge(play: bool) -> Command {
    let mut command = Command::new("powershell.exe");
    let body = include_str!("winmm.cs");
    let start = if play { "[CobaltMidi]::Run()" } else { "" };
    let script = format!(
        "$ErrorActionPreference = 'Stop'\nAdd-Type -TypeDefinition @'\n{body}\n'@\n{start}"
    );
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &script,
    ]);
    command
}

fn pump(synth: &mut Synth, mut requests: impl Read, mut audio: impl Write) -> io::Result<()> {
    let mut out = [0; BLOCK_BYTES];
    let mut count = [0];
    while requests.read(&mut count)? != 0 {
        let mut event = [0; 3];
        for _ in 0..count[0] {
            requests.read_exact(&mut event)?;
            synth.event(event);
        }
        synth.render(&mut out);
        audio.write_all(&out)?;
        audio.flush()?;
    }
    Ok(())
}

pub(super) fn listen(synth: &mut Synth) -> Result<(), String> {
    eprintln!("Waiting for a Cobalt reader. Choose USB MIDI and play. Ctrl+C stops.");
    let mut child = bridge(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start Windows PowerShell for MIDI: {e}"))?;
    let result = (|| {
        let input = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let output = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        pump(synth, input, output)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result.map_err(|e| format!("The audio stream ended: {e}"))?;
    if !status.success() {
        return Err("Could not play through WinMM. Check the USB MIDI port, sound output and PowerShell diagnostics.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Instrument, Kit};
    use super::*;

    #[test]
    fn one_audio_block_per_request_and_no_incomplete_messages() {
        let mut synth = Synth::new(Instrument::Organ, Kit::Standard);
        let mut audio = Vec::new();
        pump(
            &mut synth,
            &[1, 0x90, 60, 100, 1, 0xb0, 123, 0][..],
            &mut audio,
        )
        .unwrap();
        assert_eq!(audio.len(), BLOCK_BYTES * 2);
        assert!(audio[..BLOCK_BYTES].iter().any(|x| *x != 0));
        assert!(audio[BLOCK_BYTES..].iter().all(|x| *x == 0));
        assert!(pump(&mut synth, &[1, 0x90][..], io::sink()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_compiles_the_adapter_without_opening_any_devices() {
        assert!(bridge(false).status().unwrap().success());
    }
}
