//! Connections that stay open, and bodies too long for one task.
//!
//! An application says what it wants through [`Context`] and hears what has
//! come in [`KoboApp::on_socket`]. What lies between, one task that listens
//! for all connections and one at a time that sends for each, is kept here,
//! so that no application has to do it again.

use crate::{AppRunner, Command, Context, KoboApp, Task, TaskId, TaskOutcome};
use kobo_net::{Asking, Exchanged, SignIn, Verb};
use kobo_protocol::packed::pack;
use kobo_protocol::sockets::{
    news, said, News, Said, MAX_CLOSE_REASON, MAX_HEARD, MAX_SAID, SOCKET_ADDRESS, SOCKET_HEADER,
};
use kobo_protocol::{Header, BODY_HEADER, MAX_HEADERS, MAX_PIECE, PIECE_HEADER};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;

/// How much may wait in an application for a connection that takes it slower
/// than it is said. Past this, [`Context::say`] takes no more.
const MAX_WAITING: usize = 4 * 1024 * 1024;

/// The longest body that travels in the frame of its request. A longer one
/// would be in memory several times over.
const MAX_IN_FRAME: usize = 64 * 1024;

/// How a connection that nobody closed is said to have ended.
const LOST: u16 = 1006;

/// The longest message an application can send over a connection.
pub const MAX_SOCKET_MESSAGE: usize = MAX_SAID;

/// The longest message it can receive. A longer one ends the connection.
pub const MAX_SOCKET_ANSWER: usize = MAX_HEARD;

/// Names one connection for as long as the application runs. No other one gets
/// the same name.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SocketId(TaskId);

/// What an application says over a connection.
#[derive(Clone, Eq, PartialEq)]
pub enum SocketMessage {
    Text(String),
    Bytes(Vec<u8>),
}

/// What has become of a connection, for [`KoboApp::on_socket`].
#[derive(Clone, Eq, PartialEq)]
pub enum SocketNews {
    /// The server has answered, whatever it said. This is the whole answer as
    /// [`Exchanged::parse`] reads it, without a body, for the cookies and the
    /// status in it. Either [`Self::Opened`] or [`Self::Closed`] comes next.
    Answered(Vec<u8>),
    /// The connection is there, with the way of speaking that the server has
    /// chosen and what it has said of extensions. Both may be empty.
    Opened {
        protocol: String,
        extensions: String,
    },
    Text(String),
    Bytes(Vec<u8>),
    /// So many bytes of what was said have left the reader.
    Sent(usize),
    /// It has ended, or never was. Nothing more comes from it.
    Closed {
        /// Both sides had agreed on it.
        clean: bool,
        /// 1005 when the server gave no code, and 1006 when the connection
        /// was lost, could not be opened, or was ended by the reader.
        code: u16,
        reason: String,
    },
}

/// Lengths only: what is said over a connection is nobody else's.
impl fmt::Debug for SocketMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(formatter, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(formatter, "Bytes({} bytes)", bytes.len()),
        }
    }
}

impl fmt::Debug for SocketNews {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Answered(answer) => write!(formatter, "Answered({} bytes)", answer.len()),
            Self::Opened { .. } => formatter.write_str("Opened"),
            Self::Text(text) => write!(formatter, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(formatter, "Bytes({} bytes)", bytes.len()),
            Self::Sent(length) => write!(formatter, "Sent({length})"),
            Self::Closed { clean, code, .. } => {
                write!(formatter, "Closed({code}, clean: {clean})")
            }
        }
    }
}

fn lost() -> SocketNews {
    SocketNews::Closed {
        clean: false,
        code: LOST,
        reason: String::new(),
    }
}

/// What a callback has asked for, until the runner takes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Order {
    Open(SocketId, Task),
    Say(SocketId, Said),
    Upload(TaskId, Upload),
}

/// What a context knows of the connections there are: how many bytes wait to
/// be sent over each.
pub(crate) type Waiting = BTreeMap<SocketId, usize>;

/// A body that is sent in pieces, and how much of it has been.
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Upload {
    body: Arc<Vec<u8>>,
    sent: usize,
}

impl fmt::Debug for Upload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Upload({} of {})", self.sent, self.body.len())
    }
}

/// One connection, seen from the application's side.
#[derive(Debug, Default)]
struct Line {
    is_open: bool,
    /// Nothing may be said any more, because an end was.
    is_parted: bool,
    waiting: VecDeque<Said>,
    /// With what is on its way.
    unsent: usize,
    is_saying: bool,
}

/// Everything the runner keeps about connections and long bodies.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    all: BTreeMap<SocketId, Line>,
    /// The task that listens.
    hearing: Option<TaskId>,
    /// The tasks that send, with the connection and how many bytes.
    saying: BTreeMap<TaskId, (SocketId, usize)>,
    uploads: BTreeMap<TaskId, Upload>,
    /// The tasks that bring pieces, with the task that sends them on.
    pieces: BTreeMap<TaskId, TaskId>,
}

impl Lines {
    pub(crate) fn waiting(&self) -> Waiting {
        self.all
            .iter()
            .filter(|(_, line)| !line.is_parted)
            .map(|(socket, line)| (*socket, line.unsent))
            .collect()
    }

    fn count(&self) -> usize {
        self.all.len()
    }

    /// Forgets a connection, and says that it has ended.
    fn end(&mut self, socket: SocketId, events: &mut Vec<(SocketId, SocketNews)>) {
        if self.all.remove(&socket).is_some() {
            events.push((socket, lost()));
        }
    }
}

fn about(value: String, body: String) -> Task {
    Task::Post {
        url: SOCKET_ADDRESS.into(),
        body,
        content_type: "application/octet-stream".into(),
        credential: None,
        headers: vec![Header::new(SOCKET_HEADER, value)],
        max_bytes: 0,
    }
}

impl Context {
    /// Opens a connection over which both sides can say something at any
    /// time, a `WebSocket`, and names it.
    ///
    /// `url` begins with `wss:`. One without encryption is refused like every
    /// other address without it. `headers` are the ones to greet the server
    /// with, checked like those of a framed request: `Origin`, `Cookie`,
    /// `User-Agent`, and `Sec-WebSocket-Protocol` with the ways of speaking
    /// that the server may choose from, separated by commas. The others that
    /// begin with `Sec-WebSocket` are the runtime's. `sign_in` is for a site
    /// that wants to know who is there: see [`Self::may_sign_in`].
    ///
    /// Everything that becomes of it arrives at [`KoboApp::on_socket`], the
    /// server's answer first. A redirect is not followed.
    ///
    /// `None` when the runtime has no such connections, when there are as many
    /// as [`Self::sockets_at_once`], or when the request may not be sent. That
    /// is what an application says to whoever asked, for no news will come.
    ///
    /// All of them close when the application is put away, when the reader
    /// sleeps and when Wi-Fi goes. Each is then reported closed with 1006. An
    /// application that opens one again waits before it does, longer each
    /// time: a server that has just gone is not back at once, and one that
    /// turns everybody away would otherwise be asked without a pause.
    pub fn open_socket(
        &mut self,
        url: &str,
        headers: &[(&str, &str)],
        sign_in: Option<&SignIn>,
    ) -> Option<SocketId> {
        if self.sockets.len() + self.sockets_ending >= self.offers.sockets
            || (sign_in.is_some() && !self.offers.sign_in)
        {
            return None;
        }
        let scheme = url.get(..4)?;
        if !scheme.eq_ignore_ascii_case("wss:") {
            return None;
        }
        let asking = Asking {
            verb: Verb::Get,
            headers: headers.to_vec(),
            body: "",
        };
        let body = match sign_in {
            Some(sign_in) => asking.framed_as(sign_in)?,
            None => asking.framed()?,
        };
        let work = Task::Post {
            url: format!("https:{}", &url[4..]),
            body,
            content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header::new(SOCKET_HEADER, "open")],
            max_bytes: 0,
        };
        if !self.can_send(&work) {
            return None;
        }
        self.next_task = self.next_task.saturating_add(1);
        let socket = SocketId(TaskId(self.next_task));
        self.sockets.insert(socket, 0);
        self.orders.push(Order::Open(socket, work));
        Some(socket)
    }

    /// Says something over a connection, after what was said before. What is
    /// said before it is open waits until it is.
    ///
    /// [`SocketNews::Sent`] tells how much has left the reader. `false` when
    /// the message is longer than [`MAX_SOCKET_MESSAGE`], when 4 MB wait
    /// already, and when the connection has ended or been closed. A message
    /// that was not taken is lost, and a server that misses one may
    /// understand the next one wrongly, so close the connection after that.
    pub fn say(&mut self, socket: SocketId, message: SocketMessage) -> bool {
        let said = match message {
            SocketMessage::Text(text) => Said::Text(text),
            SocketMessage::Bytes(bytes) => Said::Bytes(bytes),
        };
        let Some(waiting) = self.sockets.get_mut(&socket) else {
            return false;
        };
        if !said.is_allowed() || *waiting + said.len() > MAX_WAITING {
            return false;
        }
        *waiting += said.len();
        self.orders.push(Order::Say(socket, said));
        true
    }

    /// Ends a connection once everything said before has been sent, or gives
    /// up opening it. [`SocketNews::Closed`] still comes, after what the
    /// server has yet to say of it.
    ///
    /// `code` is 1000 or between 3000 and 4999, and without one there is no
    /// reason either. A reason is at most 123 bytes long. `false` when that is
    /// not so, or when there is no such connection.
    pub fn close_socket(&mut self, socket: SocketId, code: Option<u16>, reason: &str) -> bool {
        let end = Said::Close {
            code,
            reason: reason.to_owned(),
        };
        if reason.len() > MAX_CLOSE_REASON
            || !end.is_allowed()
            || self.sockets.remove(&socket).is_none()
        {
            return false;
        }
        self.sockets_ending += 1;
        self.orders.push(Order::Say(socket, end));
        true
    }

    /// How many connections this application may have open at once. None on a
    /// runtime from before there were any.
    #[must_use]
    pub const fn sockets_at_once(&self) -> usize {
        self.offers.sockets
    }

    /// The longest body that [`Self::spawn_with_body`] sends which is not
    /// text, in bytes. None on a runtime that takes only text.
    #[must_use]
    pub const fn longest_body(&self) -> u32 {
        self.offers.body
    }

    /// Whether a framed request of this application may say who its owner is,
    /// with [`Asking::framed_as`].
    ///
    /// Only the web browser may: for a site that has answered with 401 and
    /// `WWW-Authenticate: Basic`, and for a page that sends a token of its
    /// own to the site that gave it out. A name and a password that somebody
    /// has typed into another application belong into a credential that the
    /// runtime keeps: see [`crate::Credential`].
    #[must_use]
    pub const fn may_sign_in(&self) -> bool {
        self.offers.sign_in
    }

    /// Whether a framed request may ask how it went, with
    /// [`Asking::framed_with_way`]. A runtime from before that refuses one.
    #[must_use]
    pub const fn tells_the_way(&self) -> bool {
        self.offers.way
    }

    /// Hands over a framed request together with a body that may be any bytes,
    /// up to [`Self::longest_body`].
    ///
    /// `work` is a `Post` that carries a request written with
    /// [`Asking::framed`], with no body behind it, and one whose method has a
    /// body. Its outcome arrives at [`KoboApp::on_task`] as always. A long
    /// body is sent in pieces, taken from `body` as they are wanted, so there
    /// is no second copy of it, and it is let go of when the task has ended.
    ///
    /// `None` when [`Self::spawn`] would say so, when the body is too long,
    /// and when it is no text and the runtime takes only text. Such a request
    /// is sent once, and never by itself again.
    pub fn spawn_with_body(&mut self, mut work: Task, body: Arc<Vec<u8>>) -> Option<TaskId> {
        if body.is_empty() {
            return self.spawn(work);
        }
        let Task::Post {
            body: framed,
            headers,
            ..
        } = &mut work
        else {
            return None;
        };
        if !kobo_protocol::is_exchange(headers) || !framed.ends_with("\n\n") {
            return None;
        }
        let takes_bytes = self.offers.body > 0 && headers.len() < MAX_HEADERS;
        let is_short = body.len() <= MAX_IN_FRAME;
        let text = std::str::from_utf8(&body).ok();
        match text {
            Some(text) if is_short || !takes_bytes => {
                framed.push_str(text);
                return self.spawn(work);
            }
            _ if !takes_bytes || body.len() > self.offers.body as usize => return None,
            _ if is_short => {
                framed.push_str(&pack(&body));
                headers.push(Header::new(BODY_HEADER, "packed"));
                return self.spawn(work);
            }
            _ => headers.push(Header::new(BODY_HEADER, body.len().to_string())),
        }
        let task = self.spawn(work)?;
        self.orders
            .push(Order::Upload(task, Upload { body, sent: 0 }));
        Some(task)
    }
}

impl<A: KoboApp> AppRunner<A> {
    /// The connections that are open or being opened, for an application's
    /// tests.
    #[must_use]
    pub fn sockets(&self) -> Vec<SocketId> {
        self.lines.all.keys().copied().collect()
    }

    /// Tells the application something about one of its connections, as the
    /// runtime would, for an application's tests.
    pub fn socket_news(&mut self, socket: SocketId, news: SocketNews) -> Vec<Command> {
        match &news {
            SocketNews::Opened { .. } => {
                if let Some(line) = self.lines.all.get_mut(&socket) {
                    line.is_open = true;
                }
            }
            SocketNews::Closed { .. } => {
                self.lines.all.remove(&socket);
            }
            _ => {}
        }
        self.tell(vec![(socket, news)])
    }

    fn tell(&mut self, events: Vec<(SocketId, SocketNews)>) -> Vec<Command> {
        self.dispatch(|app, context| {
            for (socket, news) in events {
                app.on_socket(context, socket, news);
            }
        })
    }

    /// Takes the end of a task that is not one of the application's own. Gives
    /// it back when it is.
    pub(crate) fn line_outcome(
        &mut self,
        task: TaskId,
        outcome: TaskOutcome,
    ) -> Result<Vec<Command>, TaskOutcome> {
        if let Some(sender) = self.lines.pieces.remove(&task) {
            let mut commands = Vec::new();
            if matches!(outcome, TaskOutcome::Completed(_)) {
                self.next_piece(sender, &mut commands);
            } else {
                // The request has ended, and says so itself.
                self.lines.uploads.remove(&sender);
            }
            return Ok(commands);
        }
        let mut events = Vec::new();
        if self.lines.hearing == Some(task) {
            self.lines.hearing = None;
            self.heard(&outcome, &mut events);
        } else if let Some((socket, length)) = self.lines.saying.remove(&task) {
            if let Some(line) = self.lines.all.get_mut(&socket) {
                line.is_saying = false;
                line.unsent = line.unsent.saturating_sub(length);
                if matches!(outcome, TaskOutcome::Completed(_)) {
                    if length > 0 {
                        events.push((socket, SocketNews::Sent(length)));
                    }
                } else {
                    // It has ended, which whoever listens is about to hear.
                    line.waiting.clear();
                    line.unsent = 0;
                }
            }
        } else if self.lines.all.contains_key(&SocketId(task)) {
            self.opened(SocketId(task), outcome, &mut events);
        } else {
            self.lines.uploads.remove(&task);
            return Err(outcome);
        }
        if events.is_empty() {
            let mut commands = Vec::new();
            self.pump(&mut commands);
            return Ok(commands);
        }
        Ok(self.tell(events))
    }

    fn opened(
        &mut self,
        socket: SocketId,
        outcome: TaskOutcome,
        events: &mut Vec<(SocketId, SocketNews)>,
    ) {
        let TaskOutcome::Completed(answer) = outcome else {
            return self.lines.end(socket, events);
        };
        let said = |name: &str| {
            Exchanged::parse(&answer)
                .and_then(|read| read.header(name).map(String::from_utf8_lossy))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let is_open = Exchanged::parse(&answer).is_some_and(|read| read.status == 101);
        let opened = SocketNews::Opened {
            protocol: said("sec-websocket-protocol"),
            extensions: said("sec-websocket-extensions"),
        };
        events.push((socket, SocketNews::Answered(answer)));
        if !is_open {
            return self.lines.end(socket, events);
        }
        if let Some(line) = self.lines.all.get_mut(&socket) {
            line.is_open = true;
            // Whoever has given it up does not want to hear that it is there.
            if !line.is_parted {
                events.push((socket, opened));
            }
        }
    }

    fn heard(&mut self, outcome: &TaskOutcome, events: &mut Vec<(SocketId, SocketNews)>) {
        let all = match outcome {
            TaskOutcome::Completed(bytes) => news(bytes).filter(|all| !all.is_empty()),
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => None,
        };
        let Some(all) = all else {
            // There is nobody to hear from, or no way to.
            let open = |(socket, line): (&SocketId, &Line)| line.is_open.then_some(*socket);
            let open: Vec<_> = self.lines.all.iter().filter_map(open).collect();
            for socket in open {
                self.lines.end(socket, events);
            }
            return;
        };
        for (socket, one) in all {
            let socket = SocketId(TaskId(socket));
            if !self.lines.all.contains_key(&socket) {
                continue;
            }
            let one = match one {
                News::Text(text) => SocketNews::Text(text),
                News::Bytes(bytes) => SocketNews::Bytes(bytes),
                News::Closed {
                    clean,
                    code,
                    reason,
                } => {
                    self.lines.all.remove(&socket);
                    SocketNews::Closed {
                        clean,
                        code,
                        reason,
                    }
                }
            };
            events.push((socket, one));
        }
    }

    /// Takes what a callback has asked for, and asks the runtime for it.
    pub(crate) fn take_orders(&mut self, orders: Vec<Order>, commands: &mut Vec<Command>) {
        for order in orders {
            match order {
                Order::Open(socket, work) => {
                    self.lines.all.insert(socket, Line::default());
                    let SocketId(task) = socket;
                    commands.push(Command::Spawn { task, work });
                }
                Order::Say(socket, said) => {
                    let Some(line) = self.lines.all.get_mut(&socket) else {
                        continue;
                    };
                    line.is_parted |= matches!(said, Said::Close { .. });
                    if line.is_parted && !line.is_open {
                        // Nothing of it was sent, so there is only the
                        // greeting to stop.
                        line.waiting.clear();
                        line.unsent = 0;
                        commands.push(Command::Cancel(socket.0));
                    }
                    if !matches!(said, Said::Close { .. }) {
                        line.unsent += said.len();
                    }
                    line.waiting.push_back(said);
                }
                Order::Upload(task, upload) => {
                    self.lines.uploads.insert(task, upload);
                    self.next_piece(task, commands);
                }
            }
        }
        self.pump(commands);
    }

    fn next_piece(&mut self, sender: TaskId, commands: &mut Vec<Command>) {
        let Some(upload) = self.lines.uploads.get_mut(&sender) else {
            return;
        };
        let rest = &upload.body[upload.sent..];
        let piece = &rest[..rest.len().min(MAX_PIECE)];
        upload.sent += piece.len();
        let work = Task::Post {
            url: SOCKET_ADDRESS.into(),
            body: pack(piece),
            content_type: "application/octet-stream".into(),
            credential: None,
            headers: vec![Header::new(PIECE_HEADER, sender.0.to_string())],
            max_bytes: 0,
        };
        if upload.sent == upload.body.len() {
            self.lines.uploads.remove(&sender);
        }
        let (task, command) = self.hand_over(work);
        self.lines.pieces.insert(task, sender);
        commands.push(command);
    }

    /// Sends what waits, one lot at a time for each connection, and listens
    /// while there is anything to hear from.
    fn pump(&mut self, commands: &mut Vec<Command>) {
        let mut lots = Vec::new();
        for (socket, line) in &mut self.lines.all {
            if !line.is_open || line.is_saying || line.waiting.is_empty() {
                continue;
            }
            let mut lot = Vec::new();
            let mut length = 0;
            while let Some(next) = line.waiting.front() {
                if !lot.is_empty() && length + next.len() > MAX_SAID {
                    break;
                }
                length += next.len();
                lot.extend(line.waiting.pop_front());
            }
            line.is_saying = true;
            let ends = |one: &Said| matches!(one, Said::Close { .. });
            let sent = lot.iter().filter(|one| !ends(one)).map(Said::len).sum();
            lots.push((*socket, said(&lot), sent));
        }
        for (socket, lot, length) in lots {
            let SocketId(TaskId(name)) = socket;
            let (task, command) = self.hand_over(about(format!("say {name}"), lot));
            self.lines.saying.insert(task, (socket, length));
            commands.push(command);
        }
        if self.lines.hearing.is_none() && self.lines.all.values().any(|line| line.is_open) {
            let (task, command) = self.hand_over(about("hear".into(), String::new()));
            self.lines.hearing = Some(task);
            commands.push(command);
        }
    }

    /// How many connections there are that the application may not speak over
    /// any more, which still take their places.
    pub(crate) fn sockets_ending(&self) -> usize {
        self.lines.count() - self.lines.waiting().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActionId, Offers, TaskError};
    use kobo_protocol::packed::unpack;
    use kobo_protocol::sockets::{add_news, read_said, MAX_SOCKETS};
    use kobo_protocol::MAX_PIECED_BODY;

    type Doing = Box<dyn FnMut(&mut Context)>;

    #[derive(Default)]
    struct Talker {
        doing: Option<Doing>,
        heard: Vec<(SocketId, SocketNews)>,
        ended: Vec<(TaskId, TaskOutcome)>,
        /// Says so much again whenever something has been heard.
        echoes: bool,
    }

    impl KoboApp for Talker {
        fn on_start(&mut self, _: &mut Context) {}
        fn on_action(&mut self, context: &mut Context, _: ActionId) {
            if let Some(mut doing) = self.doing.take() {
                doing(context);
            }
        }
        fn on_socket(&mut self, context: &mut Context, socket: SocketId, news: SocketNews) {
            if self.echoes && matches!(news, SocketNews::Text(_)) {
                assert!(context.say(socket, SocketMessage::Text("echo".into())));
            }
            self.heard.push((socket, news));
        }
        fn on_task(&mut self, _: &mut Context, task: TaskId, outcome: TaskOutcome) {
            self.ended.push((task, outcome));
        }
    }

    fn talker(offers: Offers) -> AppRunner<Talker> {
        AppRunner::new(Talker::default()).offered(offers)
    }

    fn doing(
        runner: &mut AppRunner<Talker>,
        doing: impl FnMut(&mut Context) + 'static,
    ) -> Vec<(TaskId, String, String)> {
        runner.app_mut().doing = Some(Box::new(doing));
        asked(runner.action(ActionId(1)))
    }

    /// The tasks among some commands, each with what its first header says and
    /// its body.
    fn asked(commands: Vec<Command>) -> Vec<(TaskId, String, String)> {
        commands
            .into_iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Post { headers, body, .. },
                } => Some((task, headers.last()?.value.clone(), body)),
                Command::Cancel(task) => Some((task, "cancel".into(), String::new())),
                _ => None,
            })
            .collect()
    }

    fn says(asked: &[(TaskId, String, String)]) -> Vec<&str> {
        asked.iter().map(|(_, says, _)| says.as_str()).collect()
    }

    const YES: &[u8] = b"\0Cobalt-Exchange 101 https://a.example/\nset-cookie: a=1\nsec-websocket-protocol: v2\n\n";
    const NO: &[u8] = b"\0Cobalt-Exchange 401 https://a.example/\nset-cookie: a=1\n\n";

    fn done(bytes: &[u8]) -> TaskOutcome {
        TaskOutcome::Completed(bytes.to_vec())
    }

    fn report(all: &[(SocketId, News)]) -> TaskOutcome {
        let mut out = Vec::new();
        for (socket, news) in all {
            add_news(&mut out, socket.0 .0, news);
        }
        TaskOutcome::Completed(out)
    }

    /// Opens a connection, and gives it with the task that listens.
    fn open(runner: &mut AppRunner<Talker>) -> (SocketId, TaskId) {
        doing(runner, |context| {
            context
                .open_socket("wss://a.example/x", &[], None)
                .expect("a connection");
        });
        let socket = *runner.sockets().last().unwrap();
        let next = asked(runner.task_outcome(socket.0, done(YES)));
        assert_eq!(says(&next), ["hear"]);
        runner.app_mut().heard.clear();
        (socket, next[0].0)
    }

    #[test]
    fn a_connection_is_opened_heard_and_spoken_over_without_taking_a_place() {
        let mut runner = talker(Offers::HERE);
        let first = doing(&mut runner, |context| {
            let headers = [("Origin", "https://a.example"), ("Cookie", "s=1")];
            let socket = context.open_socket("WSS://a.example/x?y=1", &headers, None);
            assert!(context.say(socket.unwrap(), SocketMessage::Text("early".into())));
        });
        assert_eq!(says(&first), ["open"]);
        assert_eq!(
            first[0].2,
            "\0Cobalt-Request GET\nOrigin: https://a.example\nCookie: s=1\n\n"
        );
        assert_eq!(runner.tasks_in_flight(), 0);
        let socket = SocketId(first[0].0);
        let next = asked(runner.task_outcome(first[0].0, done(YES)));
        let say = format!("say {}", socket.0 .0);
        assert_eq!(says(&next), [say.as_str(), "hear"]);
        assert!(read_said(&next[0].2) == Some(vec![Said::Text("early".into())]));
        let opened = SocketNews::Opened {
            protocol: "v2".into(),
            extensions: String::new(),
        };
        let wanted = [
            (socket, SocketNews::Answered(YES.to_vec())),
            (socket, opened),
        ];
        assert!(runner.app().heard == wanted);
        runner.app_mut().heard.clear();

        // What is said while something is on its way goes with the next lot.
        let more = doing(&mut runner, move |context| {
            for text in ["a", "bc"] {
                assert!(context.say(socket, SocketMessage::Text(text.into())));
            }
        });
        assert!(more.is_empty());
        let next2 = asked(runner.task_outcome(next[0].0, done(b"")));
        assert_eq!(says(&next2), [say.as_str()]);
        assert_eq!(read_said(&next2[0].2).unwrap().len(), 2);
        let bytes = News::Bytes(vec![7]);
        runner.app_mut().echoes = true;
        let text = News::Text("hello".into());
        let next3 =
            asked(runner.task_outcome(next[1].0, report(&[(socket, bytes), (socket, text)])));
        // It listens on, and the echo waits for the lot before it.
        assert_eq!(says(&next3), ["hear"]);
        let wanted = [
            (socket, SocketNews::Sent(5)),
            (socket, SocketNews::Bytes(vec![7])),
            (socket, SocketNews::Text("hello".into())),
        ];
        assert!(runner.app().heard == wanted);
        let end = News::Closed {
            clean: true,
            code: 1000,
            reason: "bye".into(),
        };
        assert!(runner
            .task_outcome(next3[0].0, report(&[(socket, end)]))
            .is_empty());
        assert!(runner.sockets().is_empty());
        // Answers that come after that say nothing to anybody.
        assert!(runner.task_outcome(next2[0].0, done(b"")).is_empty());
        assert_eq!(runner.app().heard.len(), 4);
        assert!(runner.app().ended.is_empty());
    }

    #[test]
    fn one_that_does_not_open_tells_what_the_server_said_and_ends() {
        let mut runner = talker(Offers::HERE);
        for (outcome, count) in [
            (done(NO), 2),
            (done(b"noise"), 2),
            (TaskOutcome::Failed(TaskError::Unreachable), 1),
            (TaskOutcome::Cancelled, 1),
        ] {
            let first = doing(&mut runner, |context| {
                context.open_socket("wss://a.example/", &[], None).unwrap();
            });
            assert!(runner.task_outcome(first[0].0, outcome).is_empty());
            let heard = std::mem::take(&mut runner.app_mut().heard);
            assert_eq!(heard.len(), count);
            assert!(heard.last().unwrap().1 == lost());
            assert!(runner.sockets().is_empty());
        }
    }

    #[test]
    fn a_runtime_that_closes_everything_is_not_asked_again() {
        let mut runner = talker(Offers::HERE);
        for outcome in [
            done(b""),
            done(b"\xff"),
            TaskOutcome::Cancelled,
            TaskOutcome::Failed(TaskError::Offline),
        ] {
            let (_, hearing) = open(&mut runner);
            assert!(runner.task_outcome(hearing, outcome).is_empty());
            assert!(runner.app().heard.last().unwrap().1 == lost());
            assert!(runner.sockets().is_empty());
        }
    }

    #[test]
    fn a_connection_that_is_closed_takes_nothing_more_and_still_reports_its_end() {
        let mut runner = talker(Offers::HERE);
        let (socket, hearing) = open(&mut runner);
        let last = doing(&mut runner, move |context| {
            assert!(context.say(socket, SocketMessage::Text("last".into())));
            assert!(!context.close_socket(socket, Some(1001), ""));
            assert!(!context.close_socket(socket, None, "a reason needs a code"));
            assert!(!context.close_socket(socket, Some(3000), &"x".repeat(124)));
            assert!(context.close_socket(socket, Some(3000), "done"));
            assert!(!context.close_socket(socket, None, ""));
            assert!(!context.say(socket, SocketMessage::Text("late".into())));
        });
        let wanted = vec![
            Said::Text("last".into()),
            Said::Close {
                code: Some(3000),
                reason: "done".into(),
            },
        ];
        assert!(read_said(&last[0].2) == Some(wanted));
        runner.task_outcome(last[0].0, done(b""));
        assert_eq!(runner.sockets(), [socket]);
        runner.task_outcome(hearing, done(b""));
        assert!(runner.app().heard == [(socket, SocketNews::Sent(4)), (socket, lost())]);

        // One that is given up while it opens is not reported as open, also
        // when the server was quicker.
        for (outcome, lots) in [(TaskOutcome::Cancelled, 0), (done(YES), 2)] {
            let given_up = doing(&mut runner, |context| {
                let socket = context.open_socket("wss://a.example/", &[], None).unwrap();
                context.say(socket, SocketMessage::Text("never".into()));
                assert!(context.close_socket(socket, None, ""));
            });
            assert_eq!(says(&given_up), ["open", "cancel"]);
            runner.app_mut().heard.clear();
            let next = asked(runner.task_outcome(given_up[0].0, outcome));
            assert_eq!(next.len(), lots);
            let heard = &runner.app().heard;
            assert!(!heard
                .iter()
                .any(|(_, one)| matches!(one, SocketNews::Opened { .. })));
            if let [say, hear] = &next[..] {
                assert_eq!(read_said(&say.2).unwrap().len(), 1);
                runner.task_outcome(hear.0, done(b""));
            }
            assert!(runner.sockets().is_empty());
        }
    }

    #[test]
    fn an_application_cannot_open_too_many_or_fill_its_own_memory() {
        let mut runner = talker(Offers::HERE);
        let opened = doing(&mut runner, |context| {
            for at in 0..=MAX_SOCKETS {
                let socket = context.open_socket("wss://a.example/", &[], None);
                assert_eq!(socket.is_some(), at < MAX_SOCKETS);
            }
            for (url, headers) in [
                ("ws://a.example/", &[][..]),
                ("https://a.example/", &[]),
                ("w\u{fc}", &[]),
                ("wss://a.example/", &[("Authorization", "Bearer x")]),
            ] {
                assert!(context.open_socket(url, headers, None).is_none());
            }
        });
        assert_eq!(opened.len(), MAX_SOCKETS);
        let socket = runner.sockets()[0];
        doing(&mut runner, move |context| {
            let message = |length| SocketMessage::Bytes(vec![0; length]);
            assert!(!context.say(socket, message(MAX_SOCKET_MESSAGE + 1)));
            for _ in 0..MAX_WAITING / MAX_SOCKET_MESSAGE {
                assert!(context.say(socket, message(MAX_SOCKET_MESSAGE)));
            }
            assert!(!context.say(socket, message(1)));
            // Closing does not free its place before it has ended.
            assert!(context.close_socket(socket, None, ""));
            assert!(context.open_socket("wss://a.example/", &[], None).is_none());
        });
    }

    #[test]
    fn a_runtime_from_before_is_asked_for_none_of_it() {
        let mut runner = talker(Offers::default());
        let asked = doing(&mut runner, |context| {
            assert_eq!(context.sockets_at_once(), 0);
            assert!(context.open_socket("wss://a.example/", &[], None).is_none());
            assert!(!context.may_sign_in());
            let bytes = Arc::new(vec![0xff; 9]);
            assert!(context.spawn_with_body(framed(), bytes).is_none());
        });
        assert!(asked.is_empty());
        // Text went before, and goes as it did, however long.
        let sent = doing(&mut runner, |context| {
            let text = Arc::new(vec![b'a'; 200_000]);
            assert!(context.spawn_with_body(framed(), text).is_some());
        });
        assert_eq!(says(&sent), ["framed"]);
        assert!(sent[0].2.len() > 200_000);
    }

    fn framed() -> Task {
        let asking = Asking {
            verb: Verb::Post,
            headers: Vec::new(),
            body: "",
        };
        Task::Post {
            url: "https://a.example/".into(),
            body: asking.framed().unwrap(),
            content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header::new(kobo_protocol::EXCHANGE_HEADER, "framed")],
            max_bytes: 100,
        }
    }

    fn send(runner: &mut AppRunner<Talker>, body: Vec<u8>) -> Vec<(TaskId, String, String)> {
        let body = Arc::new(body);
        doing(runner, move |context| {
            assert!(context
                .spawn_with_body(framed(), Arc::clone(&body))
                .is_some());
        })
    }

    #[test]
    fn a_body_goes_as_text_packed_or_in_pieces() {
        let mut runner = talker(Offers::HERE);
        let head = "\0Cobalt-Request POST\n\n";
        let text = send(&mut runner, b"text".to_vec());
        assert_eq!(says(&text), ["framed"]);
        assert_eq!(text[0].2, format!("{head}text"));
        let packed = send(&mut runner, vec![0xff, 0]);
        assert_eq!(says(&packed), ["packed"]);
        let body = packed[0].2.strip_prefix(head).unwrap();
        assert_eq!(unpack(body), Some(vec![0xff, 0]));

        let long: Vec<u8> = (0..MAX_PIECE * 2 + 9)
            .map(|at| u8::try_from(at % 251).unwrap())
            .collect();
        let mut asked_for = send(&mut runner, long.clone());
        let sender = asked_for[0].0;
        assert_eq!(asked_for[0].1, long.len().to_string());
        let mut whole = Vec::new();
        while let Some((task, says, body)) = asked_for.pop().filter(|one| one.0 != sender) {
            assert_eq!(says, sender.0.to_string());
            whole.extend(unpack(&body).unwrap());
            asked_for = asked(runner.task_outcome(task, done(b"")));
        }
        assert!(whole == long);
        // The pieces take no place, and nobody hears of them.
        assert_eq!(runner.tasks_in_flight(), 3);
        runner.task_outcome(sender, done(b"answer"));
        assert_eq!(runner.app().ended, [(sender, done(b"answer"))]);
    }

    #[test]
    fn a_long_body_is_let_go_of_when_its_request_ends() {
        let mut runner = talker(Offers::HERE);
        let body = Arc::new(vec![1; MAX_PIECE * 5]);
        let held = Arc::downgrade(&body);
        let mut body = Some(body);
        let sent = doing(&mut runner, move |context| {
            context
                .spawn_with_body(framed(), body.take().unwrap())
                .unwrap();
        });
        let [(sender, ..), (piece, ..)] = &sent[..] else {
            panic!("not a request and a piece")
        };
        assert!(held.upgrade().is_some());
        let gone = TaskOutcome::Failed(TaskError::NotFound);
        assert!(runner.task_outcome(*piece, gone).is_empty());
        assert!(held.upgrade().is_none());
        assert!(runner.app().ended.is_empty());
        runner.task_outcome(*sender, TaskOutcome::Cancelled);
        assert_eq!(runner.app().ended.len(), 1);
    }

    #[test]
    fn a_body_that_is_too_long_or_has_no_request_is_not_taken() {
        let mut runner = talker(Offers::HERE);
        doing(&mut runner, |context| {
            let too_long = Arc::new(vec![0xff; MAX_PIECED_BODY as usize + 1]);
            assert!(context.spawn_with_body(framed(), too_long).is_none());
            let bytes = || Arc::new(vec![1]);
            assert!(context
                .spawn_with_body(Task::Sleep { seconds: 1 }, bytes())
                .is_none());
            let mut other = framed();
            if let Task::Post { headers, .. } = &mut other {
                headers.clear();
            }
            assert!(context.spawn_with_body(other, bytes()).is_none());
            assert_eq!(context.tasks_in_flight(), 0);
        });
    }

    #[test]
    fn an_open_connection_does_not_keep_a_reader_awake() {
        let mut runner = talker(Offers::HERE);
        let (_, hearing) = open(&mut runner);
        let ready = runner.prepare_suspend(1);
        assert!(matches!(
            ready[..],
            [Command::SuspendReady { ready: true, .. }]
        ));
        assert!(runner.task_outcome(hearing, done(b"")).is_empty());
        assert!(runner.app().heard.last().unwrap().1 == lost());
    }

    #[test]
    fn nothing_that_was_said_is_printed() {
        let news = [
            SocketNews::Answered(b"secret".to_vec()),
            SocketNews::Text("secret".into()),
            SocketNews::Opened {
                protocol: "secret".into(),
                extensions: String::new(),
            },
            SocketNews::Closed {
                clean: true,
                code: 1000,
                reason: "secret".into(),
            },
        ];
        let said = SocketMessage::Text("secret".into());
        assert!(!format!("{news:?} {said:?}").contains("secret"));
    }
}
