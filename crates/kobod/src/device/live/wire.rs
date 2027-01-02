use super::super::{bind_for_root, Event};
use super::{enabled, Command, Request};
use kobo_hal::keys::KeyEvent;
use kobo_protocol::KeyPress;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};
const SOCKET: &str = "/tmp/cobalt-live.sock";

pub(crate) fn bridge() -> io::Result<()> {
    let mut link = UnixStream::connect(SOCKET)?;
    let output = link.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut link);
        let _ = link.shutdown(std::net::Shutdown::Write);
    });
    // Forward small responses immediately, even when stdout is a pipe.
    let mut screen = io::stdout().lock();
    for line in BufReader::new(output).lines() {
        writeln!(screen, "{}", line?)?;
        screen.flush()?;
    }
    Ok(())
}

pub(in crate::device) fn watch(sender: &Sender<Event>) {
    let Ok(listener) = bind_for_root(Path::new(SOCKET)) else {
        return;
    };
    let events = sender.clone();
    thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(mut link) = incoming else {
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            if !enabled() {
                let _ = writeln!(link, "disabled");
                continue;
            }
            let metrics = crate::device_metrics();
            let _ = serve(
                &mut link,
                &events,
                metrics.width as usize,
                metrics.height as usize,
            );
            let _ = link.shutdown(std::net::Shutdown::Both);
            let _ = ask(&events, Command::End);
        }
    });
}

fn ask(events: &Sender<Event>, command: Command) -> io::Result<&'static str> {
    let (tx, rx) = mpsc::channel();
    events
        .send(Event::Live(Request(command, tx)))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    rx.recv_timeout(Duration::from_secs(4))
        .map_err(|_| io::ErrorKind::TimedOut.into())
}

fn stroke(line: &str, w: usize, h: usize) -> io::Result<Vec<KeyEvent>> {
    if let Some(text) = line.strip_prefix("text ") {
        if text.chars().count() <= 32 && !text.chars().any(char::is_control) {
            return Ok(text
                .chars()
                .map(|c| KeyEvent::Press(KeyPress::character(c)))
                .collect());
        }
    }
    if line.starts_with("key ") {
        if let Ok(command) = kobod::developer::Command::parse(line, w as u32, h as u32) {
            return Ok(command.key_events());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn picture(bytes: &[u8], w: usize, h: usize) -> io::Result<Vec<u8>> {
    let bad = io::ErrorKind::InvalidData;
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n")
        || bytes.get(16..20) != Some(&(w as u32).to_be_bytes())
        || bytes.get(20..24) != Some(&(h as u32).to_be_bytes())
    {
        return Err(bad.into());
    }
    let image = kobo_image::decode_for_panel(bytes, false).map_err(|_| bad)?;
    if image.width() as usize != w || image.height() as usize != h {
        return Err(bad.into());
    }
    Ok(image.into_grey())
}

fn serve(link: &mut UnixStream, events: &Sender<Event>, w: usize, h: usize) -> io::Result<()> {
    link.set_read_timeout(Some(Duration::from_secs(12)))?;
    link.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(link.try_clone()?);
    writeln!(link, "LIVE {w} {}", h - 88)?;
    let (tx, rx) = mpsc::sync_channel::<String>(128);
    let mut writer = link.try_clone()?;
    thread::spawn(move || {
        while let Ok(line) = rx.recv() {
            if writeln!(writer, "{line}").is_err() || line == "closed" {
                let _ = writer.shutdown(std::net::Shutdown::Both);
                break;
            }
        }
    });
    let mut mode = None;
    loop {
        let mut raw = String::new();
        reader.by_ref().take(512).read_line(&mut raw)?;
        let Some(message) = raw.strip_suffix('\n') else {
            break;
        };
        if !enabled() || message == "stop" {
            break;
        }
        let response = match message {
            "ping" => "pong",
            "keyboard" | "organ" | "display" if mode.is_none() => {
                mode = Some(message.to_owned());
                if message == "keyboard" {
                    ask(events, Command::Keyboard(tx.clone()))?
                } else {
                    ask(events, Command::Start(message == "organ", tx.clone()))?
                }
            }
            "freeze" if mode.as_deref() == Some("display") => ask(events, Command::Freeze)?,
            "resume" if mode.as_deref() == Some("display") => ask(events, Command::Resume)?,
            _ if mode.as_deref() == Some("keyboard") => {
                for key in stroke(message, w, h)? {
                    let (done, ack) = mpsc::channel();
                    events
                        .send(Event::LiveKey(key, done))
                        .map_err(|_| io::ErrorKind::BrokenPipe)?;
                    if !ack.recv_timeout(Duration::from_secs(3)).unwrap_or(false) {
                        return Ok(());
                    }
                }
                "key"
            }
            _ if mode.as_deref() == Some("display") => {
                let count = message
                    .strip_prefix("frame ")
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&n| n > 0 && n <= kobo_image::MAX_SOURCE_BYTES)
                    .ok_or(io::ErrorKind::InvalidData)?;
                let mut bytes = vec![0; count];
                reader.read_exact(&mut bytes)?;
                ask(events, Command::Frame(picture(&bytes, w, h - 88)?))?
            }
            _ => break,
        };
        tx.send(response.into())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_text_is_literal() {
        assert_eq!(stroke("text éб中 ", 10, 20).unwrap().len(), 4);
        assert!(stroke("text a\rb", 10, 20).is_err());
        assert!(stroke("tap 1,1", 10, 20).is_err());
        assert!(stroke("key left", 10, 20).is_ok());
    }
    #[test]
    fn pictures_have_exact_dimensions() {
        let pixels = vec![255, 0, 12, 69];
        let bytes = kobo_image::encode_png_grey(2, 2, &pixels).unwrap();
        assert_eq!(picture(&bytes, 2, 2).unwrap(), pixels);
        assert!(picture(&bytes, 2, 3).is_err());
        assert!(picture(&bytes[..19], 2, 2).is_err());
    }
}
