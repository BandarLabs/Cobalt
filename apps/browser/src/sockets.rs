//! The connections that a page's scripts keep open, over which both sides can
//! say something at any time.
//!
//! The engine asks for them ([`Ask::Socket`]) and the runtime has them. What
//! is in between is what a browser owes the two: the page's own site decides
//! which cookies go along, nobody at home and no advertiser is reached this
//! way, and a page that has been left has none.
//!
//! [`Ask::Socket`]: kobo_page::ask::Ask::Socket

use crate::jar::{is_at_home, Cookies};
use kobo_page::ask::{Frame, Socket};
use kobo_page::cookies::Why;
use kobo_page::sockets::News;
use kobo_sdk::{Context, SocketId, SocketMessage, SocketNews};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How many connections may come to nothing one after another within [`WHILE`]
/// before the next one is not tried at all. A page whose server has gone tries
/// again at once if nobody stops it, and each time costs the radio.
const TRIES: usize = 5;
const WHILE: Duration = Duration::from_secs(60);
/// How a connection has ended that nobody closed.
const LOST: u16 = 1006;

struct Line {
    /// The page's name for it.
    id: u32,
    url: String,
    why: Why,
    is_open: bool,
}

/// All that one page has open.
#[derive(Default)]
pub(crate) struct Lines {
    all: BTreeMap<SocketId, Line>,
    lost: Vec<Instant>,
}

pub(crate) fn lost() -> News {
    News::Closed {
        clean: false,
        code: LOST,
        reason: String::new(),
    }
}

/// The address of the same server as one asks for a page of it. Browse asks
/// for nothing without a cipher, so `ws:` is taken for its other half.
pub(crate) fn as_page(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    Some(format!("https://{rest}"))
}

impl Lines {
    /// Does what a script wants. What it says of a connection that is not
    /// there is about one that has ended in the meantime.
    ///
    /// `None` when all is well, and otherwise what to tell the page of this
    /// one of its connections.
    pub(crate) fn want(
        &mut self,
        context: &mut Context,
        cookies: &mut Cookies,
        what: Socket,
        is_allowed: impl Fn(&str) -> bool,
    ) -> Option<(u32, News)> {
        let why = what.why();
        match what {
            Socket::Open {
                id,
                url,
                protocols,
                origin,
                ..
            } => {
                let page = as_page(&url).filter(|page| !is_at_home(page) && is_allowed(page));
                self.lost.retain(|since| since.elapsed() < WHILE);
                let (Some(page), Some(why), true) = (page, why, self.lost.len() < TRIES) else {
                    return Some((id, lost()));
                };
                let mut headers = cookies.greeting(&page, &why, &origin);
                if !protocols.is_empty() {
                    headers.push(("Sec-WebSocket-Protocol".into(), protocols.join(", ")));
                }
                let headers: Vec<_> = headers.iter().map(|h| (&*h.0, &*h.1)).collect();
                let to = page.replacen("https", "wss", 1);
                let sign_in = cookies.signs_a_socket_in(&page, &origin);
                let Some(socket) = context.open_socket(&to, &headers, sign_in.as_ref()) else {
                    return Some((id, lost()));
                };
                let line = Line {
                    id,
                    url: page,
                    why,
                    is_open: false,
                };
                self.all.insert(socket, line);
            }
            Socket::Send { id, frame } => {
                let socket = self.named(id)?;
                let message = match frame {
                    Frame::Text(text) => SocketMessage::Text(text),
                    Frame::Bytes(bytes) => SocketMessage::Bytes(bytes),
                };
                // A server that misses one may take the next for another.
                if !context.say(socket, message) {
                    context.close_socket(socket, None, "");
                }
            }
            Socket::Close { id, code, reason } => {
                context.close_socket(self.named(id)?, code, &reason);
            }
        }
        None
    }
    fn named(&self, id: u32) -> Option<SocketId> {
        let mut all = self.all.iter();
        all.find(|(_, line)| line.id == id).map(|(s, _)| *s)
    }

    /// What the page hears of the news about one of them, if that is its own.
    pub(crate) fn heard(
        &mut self,
        cookies: &mut Cookies,
        socket: SocketId,
        news: SocketNews,
    ) -> Option<(u32, News)> {
        let line = self.all.get_mut(&socket)?;
        let id = line.id;
        let news = match news {
            SocketNews::Answered(answer) => {
                cookies.greeted(&line.url, &line.why, &answer);
                return None;
            }
            SocketNews::Opened {
                protocol,
                extensions,
            } => {
                line.is_open = true;
                self.lost.clear();
                News::Opened {
                    protocol,
                    extensions,
                }
            }
            SocketNews::Text(text) => News::Message(Frame::Text(text)),
            SocketNews::Bytes(bytes) => News::Message(Frame::Bytes(bytes)),
            SocketNews::Sent(length) => News::Sent(length),
            SocketNews::Closed {
                clean,
                code,
                reason,
            } => {
                if !line.is_open {
                    self.lost.push(Instant::now());
                }
                self.all.remove(&socket);
                News::Closed {
                    clean,
                    code,
                    reason,
                }
            }
        };
        Some((id, news))
    }

    /// Closes all of them, as the page is left. Says which there were.
    pub(crate) fn end(&mut self, context: &mut Context) -> Vec<u32> {
        let all = std::mem::take(&mut self.all);
        for socket in all.keys() {
            context.close_socket(*socket, None, "");
        }
        all.into_values().map(|line| line.id).collect()
    }
}
