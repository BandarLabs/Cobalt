//! USB MIDI is local. The paired tools use a full-duplex SSH session. Only the fixed
//! command goes to the login shell. Wait for the reader before forwarding
//! bytes so the shell cannot read ahead into the first frame.
mod midi;

use std::io::{self, BufRead, BufReader, Write};
use std::process::Stdio;

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::targets::{self, DefaultReader};
    if args.first().is_some_and(|word| word == "midi") {
        return midi::run(&args[1..]);
    }
    let usage = "usage: kobo live usb|network [--reader NAME]\n       kobo live midi [--instrument NAME] [--kit NAME]";
    let (route, name) = match args {
        [flag] if matches!(flag.as_str(), "-h" | "--help") => {
            println!(
                "{usage}\nFor local playback on Linux and Windows, see kobo live midi --help."
            );
            return Ok(());
        }
        [route] => match targets::configured()? {
            DefaultReader::Nickname(name) => (route, name),
            DefaultReader::Address(_) => {
                return Err("Choose a saved reader with --reader NAME".into())
            }
        },
        [route, flag, name] if flag == "--reader" => (route, name.clone()),
        _ => return Err(usage.into()),
    };
    let host = match route.as_str() {
        "usb" => targets::usb_only(&name)?,
        "network" => targets::look_on_the_network(&name, true)?.address,
        _ => return Err(usage.into()),
    };
    if crate::reader_keys::options_for(&host).is_none() {
        return Err("Pair the reader first with kobo setup.".into());
    }
    let mut child = crate::remote_shell_command(&format!("root@{host}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| -> io::Result<()> {
        let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut output = BufReader::new(child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?);
        writeln!(input, "exec /mnt/onboard/.adds/cobalt/bin/kobod --live")?;
        let mut greeting = String::new();
        output.read_line(&mut greeting)?;
        if !greeting.starts_with("LIVE ") {
            return Err(io::Error::other(
                "Open Cobalt on the reader and turn on Live tools.",
            ));
        }
        let mut screen = io::stdout().lock();
        screen.write_all(greeting.as_bytes())?;
        screen.flush()?;
        std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut input);
        });
        for line in output.lines() {
            writeln!(screen, "{}", line?)?;
            screen.flush()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Live link ended.".into())
    }
}
