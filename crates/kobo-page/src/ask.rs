//! What a page asks of the program it runs in.
//!
//! A script can send the reader to another address, but the page cannot go
//! there itself: it only knows its own document. It leaves a request here, and
//! the program takes it when the script is done.

use crate::cookies::{Step, Why};
use crate::frame::Goal;
use crate::net::{Mode, Rank, Request};
use crate::page::{page, Page, Part};
use crate::windows::MAIN;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// Leaving for another address, by a link, a form or a script.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Navigation {
    pub url: String,
    /// `GET` or `POST`.
    pub method: String,
    /// Of the body, when there is one.
    pub content_type: Option<String>,
    pub body: Arc<Vec<u8>>,
    /// The name of the window it is meant for; empty for this one.
    pub target: String,
    /// The page's place in the history goes to the new one.
    pub replace: bool,
    /// The file name for something to be saved rather than shown. Empty when
    /// the page leaves the name to others.
    pub download: Option<String>,
    /// The new page may be told where the reader came from.
    pub referrer: bool,
    /// How much of that, by the element that leads there. Empty when it goes by
    /// what the page says.
    pub policy: &'static str,
    /// A new window for it is not to know which one it was opened from.
    pub alone: bool,
    /// The origin that wants it. Empty when it is like no other.
    pub from: String,
}
// What somebody has filled into a form is not for a line that we write.
impl fmt::Debug for Navigation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Navigation")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("body", &self.body.len())
            .field("target", &self.target)
            .field("replace", &self.replace)
            .field("download", &self.download)
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}
impl Navigation {
    /// Which cookies go with it when it becomes the page in front, and whether
    /// those of the answer are kept. An address that somebody has typed, a
    /// bookmark or a step back is [`Why::by_hand`] instead.
    pub fn why(&self) -> Why {
        self.request().why()
    }
    /// What to ask for, for a program that makes this the page in front.
    pub fn request(&self) -> Request {
        let kind = self.content_type.iter();
        Request {
            method: self.method.clone(),
            headers: kind.map(|t| ("Content-Type".into(), t.clone())).collect(),
            body: self.body.clone(),
            from: self.from.clone(),
            step: Step::Page,
            rank: Rank::First,
            dest: "document",
            mode: Mode::Navigate,
            ..Request::get(&self.url)
        }
    }
    /// Whether it leads to something that the page has made, a `blob:` or `data:`
    /// address. The request has it with it then.
    pub fn is_made_here(&self) -> bool {
        self.url.starts_with("blob:") || self.url.starts_with("data:")
    }
    pub fn get(url: impl Into<String>) -> Navigation {
        Navigation {
            url: url.into(),
            method: "GET".into(),
            referrer: true,
            ..Navigation::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Go(Navigation),
    Reload,
    /// So many steps through the history, back when less than zero.
    Travel(i32),
    /// The page has this address now, without having been left.
    Address(String),
    /// `window.close()` and `window.print()`.
    Close,
    Print,
    /// The control wants its list, calendar or file chooser shown.
    Picker(NodeId),
    /// This text goes on the clipboard.
    Copy(String),
    /// The element should be brought into view.
    Show(NodeId),
    /// The page should be scrolled to this place, in CSS pixels.
    Scroll(i32, i32),
    /// The control holds something that will not do, and the reader should be
    /// brought to it. [`crate::validity::message`] says what is wrong.
    Correct(NodeId),
    /// Something about a connection that stays open. Only a program is asked
    /// that has said it can; see [`crate::shell::Shell::sockets`].
    Socket(Socket),
    /// Something about what is to be heard. Only a program is asked that has
    /// said it can; see [`crate::shell::Shell::sound`].
    Sound(crate::sound::Sound),
    /// Something about the keys to films that are locked.
    #[cfg(feature = "locked")]
    Keys(crate::locked::Keys),
}
/// What a script wants of a `WebSocket`. The answers go to
/// [`crate::sockets::tell`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Socket {
    Open {
        /// Names the connection from here on.
        id: u32,
        /// `ws:` or `wss:`
        url: String,
        /// The ways of speaking that the server may choose from.
        protocols: Vec<String>,
        /// Whose script it is, for the server to know.
        origin: String,
        /// The origin of the page in front, as in [`crate::net::Request`].
        front: String,
    },
    Send {
        id: u32,
        frame: Frame,
    },
    /// Also for a connection that is still being made.
    Close {
        id: u32,
        code: Option<u16>,
        reason: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Text(String),
    Bytes(Vec<u8>),
}
impl Socket {
    /// Which cookies go along when a connection is opened. `None` for what is
    /// said later.
    pub fn why(&self) -> Option<Why> {
        match self {
            Socket::Open { origin, front, .. } => Some(Why::asked(front, origin, Step::No, "GET")),
            _ => None,
        }
    }
}
impl Frame {
    pub fn len(&self) -> usize {
        match self {
            Frame::Text(t) => t.len(),
            Frame::Bytes(b) => b.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Default)]
pub(crate) struct Asked(pub(crate) Vec<Ask>);
/// More than so many are not kept: a script can ask without end, and what it
/// asked last counts.
const MOST: usize = 256;
impl Part for Asked {
    fn weigh(&self) -> usize {
        let text = |a: &Ask| match a {
            Ask::Address(s) | Ask::Copy(s) => 100 + s.len(),
            Ask::Socket(Socket::Send { frame, .. }) => 100 + frame.len(),
            _ => 100,
        };
        self.0.iter().map(text).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.0
            .iter()
            .filter_map(|a| match a {
                Ask::Picker(n) | Ask::Show(n) | Ask::Correct(n) => Some(*n),
                Ask::Sound(s) => Some(s.node()),
                _ => None,
            })
            .collect()
    }
}

/// What a page has made by itself is at no address that anybody else could ask,
/// and mostly the page throws it away as soon as the link has been pressed. So
/// it goes along with the request.
fn take_along(vm: &mut Vm, to: &mut Navigation) {
    if !to.is_made_here() || !to.body.is_empty() {
        return;
    }
    let Some(mut url) = crate::url::Url::parse(&to.url, None) else {
        return;
    };
    let found = if url.scheme == "data" {
        crate::fetch::data::read(&url).map(|(kind, body)| (kind.write(), Arc::new(body)))
    } else {
        crate::blob::hold(vm, &mut url);
        url.blob.map(|(data, kind)| (kind, data.share()))
    };
    if let Some((kind, body)) = found {
        to.content_type = Some(kind);
        to.body = body;
    }
}
/// Leaves a request. Of several navigations asked for in a row only the last
/// happens, so an earlier one is dropped.
pub fn ask(vm: &mut Vm, mut what: Ask) {
    if let Ask::Go(to) = &mut what {
        take_along(vm, to);
    }
    let what = match what {
        // Such an address is a script for a page that is there, and no page.
        Ask::Go(to) if to.url.starts_with("javascript:") => return,
        Ask::Go(to) => match crate::frame::goal(page(vm), MAIN, &to.target.as_str().into()) {
            Goal::Frame(n) if to.download.is_none() => {
                return crate::frame::go(vm, n, to, Some(MAIN))
            }
            // Such an address is a script for a page that is there, and no page.
            _ if to.url.starts_with("javascript:") => return,
            _ => Ask::Go(to),
        },
        other => other,
    };
    leave(page(vm), what);
}
/// Leaves a request that needs no looking at.
pub fn leave(p: &mut Page, what: Ask) {
    let asked = &mut p.part::<Asked>().0;
    if let Ask::Go(new) = &what {
        // What is saved leaves the page where it is, so there may be several.
        let is_step = |to: &Navigation| to.download.is_none();
        let is_gone = |old: &Navigation| is_step(old) && old.target == new.target;
        asked.retain(|a| !(is_step(new) && matches!(a, Ask::Go(old) if is_gone(old))));
    }
    match &what {
        Ask::Scroll(..) => asked.retain(|a| !matches!(a, Ask::Scroll(..))),
        Ask::Copy(_) => asked.retain(|a| !matches!(a, Ask::Copy(_))),
        _ => {}
    }
    let is_word = |a: &Ask| matches!(a, Ask::Socket(_));
    if asked.len() >= MOST && !is_word(&what) {
        // A connection has to hear every word.
        if let Some(i) = asked.iter().position(|a| !is_word(a)) {
            asked.remove(i);
        }
    }
    asked.push(what);
}
/// Takes what was asked for since the last time.
pub fn take(vm: &mut Vm) -> Vec<Ask> {
    std::mem::take(&mut page(vm).part::<Asked>().0)
}

#[cfg(test)]
mod tests {
    use super::{Ask, Navigation};
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::time::Duration;

    fn goes(html: &str) -> Option<Navigation> {
        let options = Options::default();
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read(html);
        p.end();
        p.run(Duration::from_millis(500));
        p.asks().into_iter().find_map(|a| match a {
            Ask::Go(to) => Some(to),
            _ => None,
        })
    }
    #[test]
    fn a_file_that_a_page_makes_goes_along_though_it_is_thrown_away_at_once() {
        let to = goes(
            "<body><script>const a = document.createElement('a');
             a.href = URL.createObjectURL(new Blob(['a,b\\n1,2'], {type: 'text/csv'}));
             a.download = 'table.csv'; document.body.append(a); a.click(); a.remove();
             URL.revokeObjectURL(a.href)</script>",
        );
        let to = to.expect("it is asked for");
        assert_eq!(to.download.as_deref(), Some("table.csv"));
        assert_eq!(to.content_type.as_deref(), Some("text/csv"));
        assert_eq!(&**to.body, b"a,b\n1,2");
        assert!(to.is_made_here());
    }
    #[test]
    fn so_does_what_stands_in_an_address() {
        let to = goes(
            "<a id=a download href='data:text/plain;base64,aGk='>x</a><script>a.click()</script>",
        );
        let to = to.expect("it is asked for");
        assert_eq!(&**to.body, b"hi");
        assert_eq!(to.download.as_deref(), Some(""));
    }
    #[test]
    fn two_files_are_two_and_neither_keeps_the_page_from_leaving() {
        let options = Options::default();
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read(
            "<a id=a download=1 href=/1>x</a><a id=b href=/old>x</a><a id=c href=/new>x</a>
             <a id=d download=2 href=/2>x</a><script>a.click(); b.click(); c.click(); d.click()</script>",
        );
        p.end();
        p.run(Duration::from_millis(500));
        let asks = p.asks();
        let to = asks.iter().filter_map(|a| match a {
            Ask::Go(to) => to.url.rsplit('/').next(),
            _ => None,
        });
        assert_eq!(to.collect::<Vec<_>>(), ["1", "new", "2"]);
    }
    #[test]
    fn a_link_to_a_server_takes_nothing_along() {
        let to =
            goes("<a id=a download href=/b.zip>x</a><script>a.click()</script>").expect("it is");
        assert!(to.body.is_empty() && !to.is_made_here());
    }
}
