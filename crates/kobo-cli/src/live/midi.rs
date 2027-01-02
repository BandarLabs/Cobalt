//! Play only the notes coming from the reader. No saved reader, sound bank,
//! network connection or device setup commands are involved.
mod linux;
mod synth;
mod windows;

use synth::{Instrument, Kit, Synth};

const HELP: &str = "usage: kobo live midi [--instrument piano|organ|bass|bell|drums] [--kit standard|electronic|808]

Turn on Settings > About > Live tools, connect a USB data cable and choose
USB MIDI on the reader. Play notes or start the sequencer. Ctrl+C stops.
The default is piano with the standard kit. Use --instrument drums to play
the selected kit from the keys too. The sequencer always uses the kit.

Linux needs ALSA MIDI access and aplay (alsa-utils). Windows uses Windows
PowerShell and WinMM. On Mac, open Reader > Cobalt Keys in the Cobalt app.";

fn choices(args: &[String]) -> Result<(Instrument, Kit), String> {
    let (mut instrument, mut kit) = (None, None);
    let mut rest = args;
    while let [flag, value, tail @ ..] = rest {
        match (flag.as_str(), value.as_str()) {
            ("--instrument", name) if instrument.is_none() => {
                instrument = Some(match name {
                    "piano" => Instrument::Piano,
                    "organ" => Instrument::Organ,
                    "bass" => Instrument::Bass,
                    "bell" => Instrument::Bell,
                    "drums" => Instrument::Drums,
                    _ => return Err(HELP.into()),
                });
            }
            ("--kit", name) if kit.is_none() => {
                kit = Some(match name {
                    "standard" => Kit::Standard,
                    "electronic" => Kit::Electronic,
                    "808" => Kit::EightOhEight,
                    _ => return Err(HELP.into()),
                });
            }
            _ => return Err(HELP.into()),
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(HELP.into());
    }
    Ok((
        instrument.unwrap_or(Instrument::Piano),
        kit.unwrap_or(Kit::Standard),
    ))
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if matches!(args, [arg] if matches!(arg.as_str(), "--help" | "-h")) {
        println!("{HELP}");
        return Ok(());
    }
    let (instrument, kit) = choices(args)?;
    let mut synth = Synth::new(instrument, kit);
    if cfg!(target_os = "linux") {
        linux::listen(&mut synth)
    } else if cfg!(windows) {
        windows::listen(&mut synth)
    } else if cfg!(target_os = "macos") {
        Err("In the Cobalt app on this Mac, choose Reader > Cobalt Keys.".into())
    } else {
        Err("USB MIDI playback in this command needs Windows or Linux.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_named_programs_and_one_choice_per_option() {
        assert_eq!(choices(&[]), Ok((Instrument::Piano, Kit::Standard)));
        let parse = |s: &str| choices(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(
            parse("--kit 808 --instrument drums"),
            Ok((Instrument::Drums, Kit::EightOhEight))
        );
        for bad in [
            "--kit",
            "--instrument unknown",
            "--kit 808 --kit standard",
            "--reader test",
        ] {
            assert!(parse(bad).is_err());
        }
    }
}
