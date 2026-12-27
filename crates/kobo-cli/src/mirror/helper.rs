//! Talking to the Sidekick helper, which keeps the page for the reader.

use kobo_json::{ObjectBuilder, Value};
use kobo_mirror_format::{Header, Wish};
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::time::Duration;

pub struct Helper {
    code: String,
}

/// What the helper has to say about the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct News {
    pub noticed: u64,
    /// Whether Mirror is open on the reader.
    pub watching: bool,
    /// Whether there is a page for it to show.
    pub holding: bool,
    /// What was asked for on the reader, and the address it was asked from.
    pub wishes: Vec<(Wish, Option<IpAddr>)>,
}

impl Helper {
    /// # Errors
    ///
    /// When this computer has never been paired with a reader.
    pub fn paired() -> Result<Self, String> {
        let path = crate::sidekick::config()?.join("pairing");
        let code = std::fs::read_to_string(&path)
            .map(|code| code.trim().to_owned())
            .map_err(|_| "This computer is not paired. Run kobo sidekick init.".to_owned())?;
        Ok(Self { code })
    }

    /// Hands over a page, or with no `body` a new place in the page already
    /// handed over.
    ///
    /// # Errors
    ///
    /// When the helper is not running or would not take it.
    pub fn show(&self, header: &Header, body: &[u8]) -> Result<Taken, String> {
        let bytes = kobo_mirror_format::join(&header.to_value(), body);
        let (status, _) = self.call("POST", "/mirror/show", "", &bytes, 10)?;
        match status {
            200 => Ok(Taken::Yes),
            409 => Ok(Taken::SendWhole),
            413 => Err("The page is too large for the reader.".to_owned()),
            404 => Err(
                "The Sidekick helper is from before Mirror. Run kobo sidekick stop, then kobo sidekick run."
                    .to_owned(),
            ),
            _ => Err(format!("The Sidekick helper refused the page ({status}).")),
        }
    }

    /// # Errors
    ///
    /// As [`Self::show`].
    pub fn clear(&self) -> Result<(), String> {
        self.call("POST", "/mirror/clear", "", b"", 10).map(drop)
    }

    /// Has something said on the reader.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    pub fn say(&self, word: &str) -> Result<(), String> {
        let body = ObjectBuilder::new().set("word", word).build().to_json();
        self.call("POST", "/mirror/say", "", body.as_bytes(), 10)
            .map(drop)
    }

    /// What has changed since `noticed`, waiting up to `wait` seconds for
    /// something to.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    pub fn news(&self, noticed: u64, wait: u64) -> Result<News, String> {
        let query = format!("&noticed={noticed}&wait={wait}");
        let (status, body) = self.call("GET", "/mirror/news", &query, b"", wait + 10)?;
        if status != 200 {
            return Err(format!("The Sidekick helper answered {status}."));
        }
        let news = std::str::from_utf8(&body)
            .ok()
            .and_then(|text| kobo_json::parse(text).ok())
            .ok_or("The Sidekick helper gave no answer.")?;
        let said = |name: &str| news.get(name).and_then(Value::as_bool) == Some(true);
        Ok(News {
            noticed: news
                .get("noticed")
                .and_then(Value::as_str)
                .and_then(|count| count.parse().ok())
                .unwrap_or_default(),
            watching: said("watching"),
            holding: said("holding"),
            wishes: news
                .get("taps")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(|tap| {
                    let from = tap.get("from").and_then(Value::as_str);
                    let wish = Wish::from_value(tap.get("wish")?)?;
                    Some((wish, from.and_then(|from| from.parse().ok())))
                })
                .collect(),
        })
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        query: &str,
        body: &[u8],
        patience: u64,
    ) -> Result<(u16, Vec<u8>), String> {
        let port = port();
        let broken = |error: std::io::Error| match error.kind() {
            ErrorKind::ConnectionRefused => {
                "The Sidekick helper is not running. Run kobo sidekick run.".to_owned()
            }
            _ => format!("The Sidekick helper did not answer: {error}"),
        };
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(broken)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(patience)))
            .map_err(broken)?;
        let head = format!(
            "{method} {path}?token={}{query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.code,
            body.len()
        );
        stream.write_all(head.as_bytes()).map_err(broken)?;
        stream.write_all(body).map_err(broken)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(broken)?;
        read_answer(&answer).ok_or_else(|| "The Sidekick helper gave no answer.".to_owned())
    }
}

/// Where the helper listens. The variable is the helper's own, so a test run
/// of both finds itself and not the one its owner is using.
fn port() -> u16 {
    std::env::var("KOBO_SIDEKICK_HOOK_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(crate::sidekick::HOOK_PORT)
}

/// Whether the helper took a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Taken {
    Yes,
    /// It was sent a place in a page it does not hold, having been restarted
    /// since, and wants the page again.
    SendWhole,
}

fn read_answer(answer: &[u8]) -> Option<(u16, Vec<u8>)> {
    let end = answer.windows(4).position(|four| four == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&answer[..end]).ok()?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, answer[end + 4..].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::read_answer;

    #[test]
    fn an_answer_is_its_status_and_what_follows_the_head() {
        let answer = b"HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(read_answer(answer), Some((409, b"{}".to_vec())));
        assert_eq!(read_answer(b"HTTP/1.1 200 OK"), None);
    }
}
