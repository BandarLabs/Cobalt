//! One isolated Chrome profile per live reader. A command consumes exactly
//! one displayed revision. Never retry input after an ambiguous failure.
use super::{
    destination, respond_json, Command, CommandGroup, Duration, Mutex, Read, Request, Stdio, Write,
    LIMIT,
};
use kobo_json::{parse, Value};
use std::sync::mpsc::{sync_channel, Receiver};

static ACTIVE: Mutex<Option<Tab>> = Mutex::new(None);

struct Tab {
    process: command_group::GroupChild,
    frames: Receiver<Vec<u8>>,
    session: String,
    revision: i64,
}

fn read_frame(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut size = [0; 4];
    stream.read_exact(&mut size).ok()?;
    let n = u32::from_le_bytes(size) as usize;
    if !(5..=LIMIT).contains(&n) {
        return None;
    }
    let mut frame = vec![0; n];
    stream.read_exact(&mut frame).ok()?;
    Some(frame)
}

impl Tab {
    fn launch() -> Option<Self> {
        let mut process =
            Command::new(std::env::var_os("KOBO_NODE").unwrap_or_else(|| "node".into()))
                .args([
                    "-e",
                    concat!(
                        include_str!("../render.cjs"),
                        "\n",
                        include_str!("../live.cjs")
                    ),
                ])
                .env("KOBO_LIVE", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .group_spawn()
                .ok()?;
        let mut output = process.inner().stdout.take()?;
        let (sender, frames) = sync_channel(1);
        std::thread::spawn(move || {
            while let Some(frame) = read_frame(&mut output) {
                if sender.send(frame).is_err() {
                    break;
                }
            }
        });
        Some(Self {
            process,
            frames,
            session: String::new(),
            revision: 0,
        })
    }

    fn accepts(&self, r: &Value) -> bool {
        r.get("session").and_then(Value::as_str) == Some(&self.session)
            && r.get("revision").and_then(Value::as_i64) == Some(self.revision)
    }

    fn send(&mut self, command: &Value) -> Option<Vec<u8>> {
        let input = self.process.inner().stdin.as_mut()?;
        writeln!(input, "{}", command.to_json()).ok()?;
        let frame = self.frames.recv_timeout(Duration::from_secs(14)).ok()?;
        let n = u32::from_le_bytes(frame.get(..4)?.try_into().ok()?) as usize;
        let meta = parse(std::str::from_utf8(frame.get(4..)?.get(..n)?).ok()?).ok()?;
        self.revision += 1;
        if self.revision == 1 {
            meta.get("session")?.as_str()?.clone_into(&mut self.session);
        }
        self.accepts(&meta).then_some(frame)
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        // EOF lets the helper remove its temporary profile before reaping.
        self.process.inner().stdin.take();
        for _ in 0..20 {
            if matches!(self.process.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn authorized(request: &Request, token: &str) -> Option<Value> {
    if request.method != "POST" || request.body.len() > 8192 || token.len() != 44 {
        return None;
    }
    let mut command = parse(std::str::from_utf8(&request.body).ok()?).ok()?;
    if command.get("token")?.as_str()? != token {
        return None;
    }
    if command.get("op")?.as_str()? == "start" {
        destination(request, token)?.1?;
    }
    let Value::Object(fields) = &mut command else {
        return None;
    };
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    if fields.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    fields.retain(|(key, _)| key != "token");
    Some(command)
}

fn exchange(command: &Value) -> Option<Vec<u8>> {
    let mut active = ACTIVE.try_lock().ok()?;
    let op = command.get("op")?.as_str()?;
    if op == "start" {
        *active = Some(Tab::launch()?);
    } else if !active.as_ref()?.accepts(command) {
        return None;
    }
    if op == "close" {
        *active = None;
        return Some(Vec::new());
    }
    let reply = active.as_mut()?.send(command);
    if reply.is_none() {
        *active = None;
    }
    reply
}

pub fn route(request: &Request, stream: &mut impl Write) {
    let Some(command) = crate::state::state_directory()
        .ok()
        .and_then(|dir| super::paired_token(&dir, request, true))
        .and_then(|token| authorized(request, &token))
    else {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    };
    let Some(frame) = exchange(&command) else {
        respond_json(stream, 503, "Unavailable", "{}");
        return;
    };
    let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",frame.len());
    let _ = stream.write_all(&frame);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_pairing_and_remove_credentials_before_launch() {
        let token = "a".repeat(44);
        let request = |extra: &str| Request {
            method: "POST".into(),
            target: "/browser/live".into(),
            body: format!(
                r#"{{"op":"start","token":"{token}","width":1072,"height":1172,{extra}}}"#
            )
            .into_bytes(),
        };
        let valid = request(r#""url":"https://example.org/""#);
        let sanitized = authorized(&valid, &token).unwrap();
        assert!(!sanitized.to_json().contains(&token));
        assert!(authorized(&valid, &"z".repeat(44)).is_none());
        assert!(authorized(
            &request(r#""url":"https://example.org/?category=science""#),
            &token
        )
        .is_some());
        for fields in [
            r#""url":"http://example.org/""#,
            r#""url":"https://example.org/","op":"close""#,
            r#""url":"https://example.org/","width":2"#,
        ] {
            assert!(authorized(&request(fields), &token).is_none());
        }
    }

    #[test]
    fn frame_reader_rejects_oversize_and_partial_packets() {
        for size in [0u32, 4, 524_289, u32::MAX] {
            assert!(read_frame(&mut size.to_le_bytes().as_slice()).is_none());
        }
        let mut packet = 5u32.to_le_bytes().to_vec();
        packet.extend(b"data");
        assert!(read_frame(&mut packet.as_slice()).is_none());
        packet.push(0);
        assert_eq!(read_frame(&mut packet.as_slice()).unwrap(), b"data\0");
    }
}
