//! What an application and the runtime say to each other about connections
//! that stay open.
//!
//! No frame of the protocol was made for these, and a new one would cost every
//! installed application a new build. So they travel in tasks, which both
//! sides have always had. A [`crate::Task::Post`] with [`SOCKET_HEADER`] is one
//! of three things:
//!
//! - `open`: its body is a framed request, and the task's own number is the
//!   connection's name from then on.
//! - `say N`: its body holds messages for the connection `N`, written by
//!   [`said`]. It is answered when they have left the reader.
//! - `hear`: it is answered when there is something to hear from any of the
//!   connections, with everything there is, as [`news`] reads it. One that
//!   waits costs nothing: no thread, no timer and no place among the tasks.
//!
//! An application therefore hears only when it asks, and a slow one is not
//! buried: what it has not asked for waits at the server.
//!
//! A runtime from before refuses the header, as it does every one of its own
//! that it does not know.

use std::fmt;

/// The control header of a task that is about a connection. It never leaves
/// the reader.
pub const SOCKET_HEADER: &str = "x-cobalt-socket";

/// Where a task goes that has no address of its own: one that is about
/// connections, or that brings a piece of a body. No such host exists or can.
pub const SOCKET_ADDRESS: &str = "https://socket.invalid/";

/// How many connections one application may have at once.
pub const MAX_SOCKETS: usize = 6;

/// The longest message that can be sent.
pub const MAX_SAID: usize = 256 * 1024;

/// The longest message that is received. A longer one ends its connection.
pub const MAX_HEARD: usize = 1024 * 1024;

/// The longest reason that fits in the message which ends a connection.
pub const MAX_CLOSE_REASON: usize = 123;

const TEXT: u8 = 1;
const BYTES: u8 = 2;
const CLOSE: u8 = 8;

/// One thing an application says over a connection.
#[derive(Clone, Eq, PartialEq)]
pub enum Said {
    Text(String),
    Bytes(Vec<u8>),
    /// The last thing. Nothing said after it is sent.
    Close {
        code: Option<u16>,
        reason: String,
    },
}

/// One thing that has become of a connection.
#[derive(Clone, Eq, PartialEq)]
pub enum News {
    Text(String),
    Bytes(Vec<u8>),
    /// It has ended.
    Closed {
        /// Both sides had said that they were done.
        clean: bool,
        /// 1005 when the server gave none, and 1006 when it said nothing.
        code: u16,
        reason: String,
    },
}

/// What somebody writes to somebody else is not for a log.
impl fmt::Debug for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(formatter, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(formatter, "Bytes({} bytes)", bytes.len()),
            Self::Close { code, .. } => write!(formatter, "Close({code:?})"),
        }
    }
}

impl fmt::Debug for News {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(formatter, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(formatter, "Bytes({} bytes)", bytes.len()),
            Self::Closed { clean, code, .. } => write!(formatter, "Closed({clean}, {code})"),
        }
    }
}

impl Said {
    /// How much of a message it is. The end is none.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Bytes(bytes) => bytes.len(),
            Self::Close { .. } => 0,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether it may be sent: no longer than [`MAX_SAID`], and an end with
    /// nothing but what a client may give as its reason.
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        match self {
            Self::Close { code, reason } => {
                reason.len() <= MAX_CLOSE_REASON
                    && (code.is_some() || reason.is_empty())
                    && code.is_none_or(|code| code == 1000 || (3000..5000).contains(&code))
            }
            other => other.len() <= MAX_SAID,
        }
    }
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// Reads what [`put`] wrote, and gives it with what follows.
fn take(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    rest.split_at_checked(usize::try_from(u32::from_be_bytes(*length)).ok()?)
}

/// Writes messages as the body of a `say`.
#[must_use]
pub fn said(messages: &[Said]) -> String {
    let mut out = Vec::with_capacity(messages.iter().map(|one| one.len() + 8).sum());
    for message in messages {
        match message {
            Said::Text(text) => {
                out.push(TEXT);
                put(&mut out, text.as_bytes());
            }
            Said::Bytes(bytes) => {
                out.push(BYTES);
                put(&mut out, bytes);
            }
            Said::Close { code, reason } => {
                out.push(CLOSE);
                out.extend_from_slice(&code.unwrap_or_default().to_be_bytes());
                put(&mut out, reason.as_bytes());
            }
        }
    }
    crate::packed::pack(&out)
}

/// Reads the body of a `say`. `None` when any of it is not as it must be.
#[must_use]
pub fn read_said(body: &str) -> Option<Vec<Said>> {
    let bytes = crate::packed::unpack(body)?;
    let mut rest = bytes.as_slice();
    let mut messages = Vec::new();
    while let Some((kind, after)) = rest.split_first() {
        let message;
        (message, rest) = match *kind {
            TEXT => {
                let (text, after) = take(after)?;
                (
                    Said::Text(std::str::from_utf8(text).ok()?.to_owned()),
                    after,
                )
            }
            BYTES => {
                let (bytes, after) = take(after)?;
                (Said::Bytes(bytes.to_vec()), after)
            }
            CLOSE => {
                let (code, after) = after.split_first_chunk::<2>()?;
                let (reason, after) = take(after)?;
                let code = Some(u16::from_be_bytes(*code)).filter(|code| *code != 0);
                let reason = std::str::from_utf8(reason).ok()?.to_owned();
                (Said::Close { code, reason }, after)
            }
            _ => return None,
        };
        if !message.is_allowed() {
            return None;
        }
        messages.push(message);
    }
    Some(messages)
}

/// Adds what has become of `socket` to the answer of a `hear`.
pub fn add_news(out: &mut Vec<u8>, socket: u32, news: &News) {
    let mut start = |kind: u8| {
        out.push(kind);
        out.extend_from_slice(&socket.to_be_bytes());
    };
    match news {
        News::Text(text) => {
            start(TEXT);
            put(out, text.as_bytes());
        }
        News::Bytes(bytes) => {
            start(BYTES);
            put(out, bytes);
        }
        News::Closed {
            clean,
            code,
            reason,
        } => {
            start(CLOSE);
            out.push(u8::from(*clean));
            out.extend_from_slice(&code.to_be_bytes());
            put(out, reason.as_bytes());
        }
    }
}

/// Reads the answer of a `hear`: which connection, and what became of it.
/// `None` when any of it is not as it must be.
#[must_use]
pub fn news(bytes: &[u8]) -> Option<Vec<(u32, News)>> {
    let mut rest = bytes;
    let mut all = Vec::new();
    while let Some((kind, after)) = rest.split_first() {
        let (socket, after) = after.split_first_chunk::<4>()?;
        let news;
        (news, rest) = match *kind {
            TEXT => {
                let (text, after) = take(after)?;
                (
                    News::Text(std::str::from_utf8(text).ok()?.to_owned()),
                    after,
                )
            }
            BYTES => {
                let (bytes, after) = take(after)?;
                (News::Bytes(bytes.to_vec()), after)
            }
            CLOSE => {
                let ([clean, high, low], after) = after.split_first_chunk::<3>()?;
                let (reason, after) = take(after)?;
                let closed = News::Closed {
                    clean: *clean != 0,
                    code: u16::from_be_bytes([*high, *low]),
                    reason: std::str::from_utf8(reason).ok()?.to_owned(),
                };
                (closed, after)
            }
            _ => return None,
        };
        all.push((u32::from_be_bytes(*socket), news));
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::{add_news, news, read_said, said, News, Said, MAX_SAID};

    fn closing(code: Option<u16>, reason: &str) -> Said {
        Said::Close {
            code,
            reason: reason.into(),
        }
    }

    #[test]
    fn what_is_said_and_heard_reads_back_in_its_order() {
        let messages = vec![
            Said::Text("\u{e9}t\u{e9}".into()),
            Said::Text(String::new()),
            Said::Bytes(vec![0, 255, 10]),
            closing(Some(3001), "done"),
        ];
        assert!(read_said(&said(&messages)) == Some(messages));
        assert!(read_said("") == Some(Vec::new()));

        let all = vec![
            (7, News::Text("one".into())),
            (u32::MAX, News::Bytes(vec![0; 300])),
            (
                7,
                News::Closed {
                    clean: true,
                    code: 1000,
                    reason: "bye".into(),
                },
            ),
        ];
        let mut bytes = Vec::new();
        for (socket, one) in &all {
            add_news(&mut bytes, *socket, one);
        }
        assert!(news(&bytes) == Some(all));
        // Cut or changed anywhere it is read or not, but it returns.
        for end in 1..bytes.len() {
            let _ = news(&bytes[..end]);
            let mut bad = bytes.clone();
            bad[end] ^= 0xff;
            let _ = news(&bad);
        }
    }

    #[test]
    fn what_may_not_be_sent_is_not_read() {
        for message in [
            closing(Some(1001), ""),
            closing(Some(2999), ""),
            closing(None, "why"),
            closing(Some(1000), &"x".repeat(124)),
            Said::Bytes(vec![0; MAX_SAID + 1]),
        ] {
            assert!(!message.is_allowed());
            assert!(read_said(&said(&[message])).is_none());
        }
        assert!(Said::Text("x".repeat(MAX_SAID)).is_allowed());
        assert!(closing(None, "").is_allowed());
    }

    #[test]
    fn printing_for_a_log_shows_no_message() {
        let printed = format!(
            "{:?} {:?} {:?}",
            Said::Text("secret".into()),
            News::Bytes(b"secret".to_vec()),
            News::Closed {
                clean: false,
                code: 1006,
                reason: "secret".into()
            }
        );
        assert_eq!(printed, "Text(6 bytes) Bytes(6 bytes) Closed(false, 1006)");
    }
}
