//! What sites have left with Browse so that they know its owner again, and the
//! requests that carry it.
//!
//! The rules on who gets which cookie are the engine's ([`Why`] and [`Jar`]).
//! This is what they need around them: a request that goes out as it was
//! written and comes back with everything the server said, steps between
//! addresses that are taken one at a time, since each has a say about cookies,
//! and a place where they outlast Browse.
//!
//! Nothing here prints a cookie, and what stands in one is not told to the
//! page or to the owner in any message. Whoever has it is signed in.

use kobo_net::exchanged::{MAX_REQUEST_VALUE, REQUEST_TYPE};
use kobo_net::{Asking, Exchanged, SignIn, Told, Verb};
use kobo_page::cookies::{Jar, Step, Why};
use kobo_page::net::{Arrival, Head, Passed, Request};
use kobo_page::url::Url;
use kobo_sdk::{Context, Header, Task, TaskError, TaskId, TaskOutcome, MAX_URL_LEN};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The name the jar is kept under.
pub(crate) const KEY: &str = "cookies";
/// How long the jar waits after it was written before it is written again. A
/// page may set cookies many times a second, and the flash wears.
const BETWEEN: Duration = Duration::from_secs(5);
/// How many times a server may send a request elsewhere.
const STEPS: u8 = 20;

/// Whether requests go out with the cookies of their site. Without, Browse asks
/// as it always has, and nothing that a site leaves here is sent to anyone or
/// kept once Browse is closed.
const ON: bool = true;
#[cfg(not(test))]
pub(crate) const fn are_on() -> bool {
    ON
}
/// Tests may look at either. All of them can be run with cookies by setting
/// `BROWSE_COOKIES`.
#[cfg(test)]
pub(crate) fn are_on() -> bool {
    tests::ARE_ON.with(std::cell::Cell::get)
}

/// The jar, and what is known about the place it is kept in.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own about the jar or about this Cobalt"
)]
pub(crate) struct Cookies {
    jar: Jar,
    place: Place,
    /// The jar holds something that has not been written.
    owes: bool,
    written: Option<Instant>,
    /// Nothing was found when it was asked for. That is also what a card looks
    /// like that was away for a moment, and then what is kept is still there.
    /// So it is asked for once more before anything is written over it.
    found_nothing: bool,
    /// Goes up when the owner clears the jar. An answer to something that was
    /// asked for before that must not sign them in again.
    era: u32,
    /// Whether this Cobalt sends requests as they are written. True only once
    /// one was answered in full, and nothing is written down before. An older
    /// Cobalt would put the jar where any computer that the reader is plugged
    /// into can read it, and it closes a program that hands it an address of
    /// more than [`MAX_URL_LEN`] characters.
    exchanges: Option<bool>,
    /// Names and passwords for the sites that ask for them before they send
    /// anything, each with its origin and the name. They last until Browse is
    /// closed.
    signed_in: Vec<(String, String, SignIn)>,
    /// This Cobalt sends those, and what a page writes into `Authorization`.
    pub(crate) signs_in: bool,
    /// This Cobalt says of a request that asks when each step of it was taken.
    pub(crate) tells_the_way: bool,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    /// What was kept has not come yet. Nothing is written before it has, or it
    /// would be lost.
    #[default]
    Unread,
    Open,
    /// It is asked for once more. Nothing is written until that has come.
    Again,
    /// It could not be read. Whatever is in there stays, and what comes now
    /// lasts until Browse is closed.
    Shut,
}

impl std::fmt::Debug for Cookies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cookies({})", self.jar.all().len())
    }
}

impl Errand {
    /// Where it goes now.
    pub(crate) fn goes_to(&self) -> String {
        self.url.href()
    }
}

impl Cookies {
    /// Asks for what was kept. Nothing should be sent before it has come, as a
    /// site would take its owner for somebody new and might say so in a cookie.
    pub(crate) fn open(context: &mut Context) {
        context.store().load(KEY);
    }
    /// Those of a reader whose Cobalt is known to send nothing in this way.
    #[cfg(test)]
    pub(crate) fn of_an_older_cobalt() -> Self {
        Self {
            place: Place::Open,
            exchanges: Some(false),
            ..Self::default()
        }
    }
    /// Whether what was kept has come, or never will.
    pub(crate) fn is_open(&self) -> bool {
        self.place != Place::Unread
    }
    /// Takes the answer to [`Cookies::open`].
    pub(crate) fn opened(&mut self, kept: Option<&[u8]>) {
        match self.place {
            Place::Unread => self.found_nothing = kept.is_none(),
            // Twice nothing means that there is none. It was asked for to write,
            // and Browse may have been put away since: that waits for nothing.
            Place::Again => {
                self.found_nothing = false;
                self.written = None;
            }
            // The owner may have cleared all of it since that was asked.
            Place::Open | Place::Shut => return,
        }
        self.place = Place::Open;
        // Anything wrong in it is left out by `read`.
        let text = kept.map(String::from_utf8_lossy).unwrap_or_default();
        self.jar.add_older(Jar::read(&text));
    }
    /// The same when it could not be read.
    pub(crate) fn not_opened(&mut self) {
        match self.place {
            Place::Unread => self.place = Place::Shut,
            // It is asked for again after a while.
            Place::Again => {
                self.place = Place::Open;
                self.written = Some(Instant::now());
            }
            Place::Open | Place::Shut => {}
        }
    }

    /// Writes the jar down if there is something new in it and it was not
    /// written just now. Says when to come back for the rest.
    pub(crate) fn keep(&mut self, context: &mut Context) -> Option<Duration> {
        self.keep_at(context, Instant::now())
    }
    fn keep_at(&mut self, context: &mut Context, now: Instant) -> Option<Duration> {
        self.owes |= self.jar.take_changed();
        if !self.owes || !self.may_write() {
            return None;
        }
        let since = self.written.map(|t| now.saturating_duration_since(t));
        match since.and_then(|since| BETWEEN.checked_sub(since)) {
            Some(left) if !left.is_zero() => Some(left),
            _ => {
                if !self.looks_again(context) {
                    self.write(context);
                    self.written = Some(now);
                }
                None
            }
        }
    }
    /// Asks once more for what was kept if nothing was found the first time.
    /// Whoever takes the answer calls [`Cookies::keep`] then.
    fn looks_again(&mut self, context: &mut Context) -> bool {
        if self.found_nothing {
            self.place = Place::Again;
            context.store().load(KEY);
        }
        self.found_nothing
    }
    /// Writes down what is left, as Browse is about to be left. If it is not
    /// known yet what is there, and Browse ends before that has come, the last
    /// cookies are lost: better these than those of all other sites.
    pub(crate) fn leave(&mut self, context: &mut Context) {
        self.owes |= self.jar.take_changed();
        if self.owes && self.may_write() && !self.looks_again(context) {
            self.write(context);
        }
    }
    fn may_write(&self) -> bool {
        self.place == Place::Open && self.exchanges == Some(true)
    }
    fn write(&mut self, context: &mut Context) {
        context.store().save(KEY, self.jar.write().into_bytes());
        self.owes = false;
    }
    /// It could not be written, which is tried again with the next change or
    /// after a while, whichever comes first.
    pub(crate) fn not_kept(&mut self) {
        self.owes = true;
    }

    /// Forgets every site. A page that is open still knows what it has read,
    /// and has to be closed or loaded again by whoever calls this.
    pub(crate) fn clear(&mut self, context: &mut Context) {
        self.jar.clear();
        self.jar.take_changed();
        self.signed_in.clear();
        self.era += 1;
        self.place = Place::Open;
        self.found_nothing = false;
        if self.may_write() {
            // An empty one rather than none: only when something could not be
            // saved does the answer say what it was, and what stays there by
            // mistake would sign its owner in again after the next start.
            self.write(context);
        } else {
            context.store().forget(KEY);
            self.owes = true;
        }
    }
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.jar.all().is_empty()
    }

    /// What `document.cookie` says and does.
    pub(crate) fn of_page(&mut self, url: &str) -> String {
        self.jar.get(url, true)
    }
    pub(crate) fn set_by_page(&mut self, url: &str, line: &str) {
        self.jar.set(url, line, true);
    }
    /// Whether requests can be sent in this way. True until Cobalt has said
    /// otherwise.
    pub(crate) fn can_send(&self) -> bool {
        self.exchanges != Some(false)
    }
    /// Whether what Browse asks for next goes out with cookies.
    pub(crate) fn are_sent(&self) -> bool {
        are_on() && self.can_send()
    }
    /// Keeps what the owner has typed for the site of this address. False when
    /// it cannot be sent, as with a colon in the name.
    pub(crate) fn sign_in(&mut self, url: &str, name: &str, password: &str) -> bool {
        let Some(sign_in) = SignIn::basic(url, name, password) else {
            return false;
        };
        self.sign_out(url);
        let origin = kobo_page::url::origin(url);
        self.signed_in.push((origin, name.to_owned(), sign_in));
        true
    }
    /// The name that goes along to this address.
    pub(crate) fn name_for(&self, url: &str) -> Option<String> {
        let origin = kobo_page::url::origin(url);
        let mut all = self.signed_in.iter();
        all.find(|s| s.0 == origin).map(|s| s.1.clone())
    }
    pub(crate) fn sign_out(&mut self, url: &str) {
        let origin = kobo_page::url::origin(url);
        self.signed_in.retain(|s| s.0 != origin);
    }
    /// What signs a request in that goes to this address: the word of the page
    /// that sends it, or else what the owner has typed for the site, which only
    /// its own pages send along.
    fn signature(&self, url: &str, request: &Request) -> Option<SignIn> {
        if !self.signs_in {
            return None;
        }
        let mut headers = request.headers.iter();
        if let Some(own) = headers.find(|h| h.0.eq_ignore_ascii_case("authorization")) {
            return SignIn::of_page(url, &as_text(&own.1)?);
        }
        let origin = kobo_page::url::origin(url);
        let is_page = request.step != Step::No;
        if !request.credentials || !(is_page || request.from == origin) {
            return None;
        }
        let mut all = self.signed_in.iter();
        all.find(|s| s.0 == origin).map(|s| s.2.clone())
    }

    /// The same for a connection that a script keeps open.
    pub(crate) fn signs_a_socket_in(&self, page: &str, origin: &str) -> Option<SignIn> {
        let mut request = Request::get(page);
        origin.clone_into(&mut request.from);
        self.signature(page, &request)
    }
    /// The headers to greet the server of a connection with, besides those
    /// that a page has no say in.
    pub(crate) fn greeting(&mut self, url: &str, why: &Why, origin: &str) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Origin".to_owned(), origin.to_owned()),
            ("User-Agent".to_owned(), crate::agent::of(origin).to_owned()),
        ];
        let line = fitting(&self.jar.for_request(url, why));
        if !line.is_empty() {
            headers.push(("Cookie".into(), line));
        }
        headers
    }
    /// Takes the cookies of such a server.
    pub(crate) fn greeted(&mut self, url: &str, why: &Why, answer: &[u8]) {
        if let Some(got) = Exchanged::parse(answer) {
            self.jar.answered(url, &headers_of(&got), why);
        }
    }
    /// What to begin with for this address.
    fn ask(&self, url: &Url) -> Ask {
        match self.exchanges {
            None if is_long(url) => Ask::First,
            _ => Ask::It,
        }
    }
}

/// One request on its way, perhaps over several addresses.
pub(crate) struct Errand {
    request: Request,
    /// Where it goes now. Always `https:`.
    url: Url,
    why: Why,
    steps: u8,
    /// It was sent on to the same address without a cipher.
    turned_away: bool,
    era: u32,
    ask: Ask,
    /// The headers that ask whether what is kept is still the same.
    questions: Vec<(&'static str, String)>,
    /// When it was handed over, for one whose page may ask how it went.
    since: Option<Instant>,
    /// What the server said that has just sent it on, for such a one.
    turned: Option<Head>,
}
/// What the next task of an errand is for.
///
/// An older Cobalt refuses any exchange before anything goes out, and says
/// [`TaskError::Denied`]. A newer one says the same of a name that leads to an
/// address at home, as where the house answers so for advertisers. So the
/// first refusal is followed by a question that only an older one refuses, at
/// the reader's own address, where nobody listens and nothing leaves it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// The request.
    It,
    /// The first page of the same site, without anything that says who asks, and
    /// then the request, whose address is too long for an older Cobalt.
    First,
    /// The same after the request was refused.
    Why,
}
const NOBODY: &str = "https://127.0.0.1:1/";
/// The longest body that goes along in the text of a request. A longer one is
/// handed over beside it, or it would be in memory several times.
const SHORT: usize = 64 * 1024;

/// What has become of a request that was to be sent.
pub(crate) enum Sent {
    As(TaskId),
    /// Every place is taken. The next answer makes room.
    Crowded,
    /// This Cobalt does not send it at all.
    Never,
}

/// What an answer led to.
pub(crate) enum Led {
    /// The server has sent it elsewhere: ask for [`Errand::task`] again.
    On(Box<Errand>),
    Done(Answer),
    /// The server has sent it to where the page's own rules do not let it go,
    /// and nobody there has been asked. The page sees the address and nothing
    /// else.
    Stopped(Head),
    /// The server wants to know who is there before it sends the page. The
    /// request can be sent once more when it has been told: see
    /// [`Cookies::sign_in`]. Until then this is all it says.
    Who(Box<Errand>, Answer),
    /// It came to nothing.
    Failed(TaskError),
    /// This Cobalt cannot send requests as they are written, and nothing has
    /// gone out. The request is handed back to be sent in the old way, without
    /// cookies. [`Cookies::can_send`] says so from here on.
    Older(Box<Request>),
}
/// What a header says, in its parts. A semicolon between quotes is one of a
/// name and ends nothing.
fn parts_of(said: &str) -> Vec<&str> {
    let (mut parts, mut from) = (Vec::new(), 0);
    let (mut is_quoted, mut is_escaped) = (false, false);
    for (at, letter) in said.char_indices() {
        match letter {
            _ if is_escaped => is_escaped = false,
            '\\' if is_quoted => is_escaped = true,
            '"' => is_quoted = !is_quoted,
            ';' if !is_quoted => {
                parts.push(&said[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&said[from..]);
    parts
}
/// What stands between the quotes, if there are any.
fn unquoted(value: &str) -> String {
    let Some(quoted) = value.strip_prefix('"') else {
        return value.to_owned();
    };
    let mut plain = String::new();
    let mut letters = quoted.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => break,
            '\\' => plain.extend(letters.next()),
            _ => plain.push(letter),
        }
    }
    plain
}

/// All that a server has answered.
#[derive(Clone)]
pub(crate) struct Answer {
    pub(crate) status: u16,
    /// Where it came from in the end, with the part behind `#`.
    pub(crate) url: String,
    /// In the order they came. Each character stands for a byte.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl std::fmt::Debug for Errand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Errand({} steps)", self.steps)
    }
}
impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Answer({}, {} bytes)", self.status, self.body.len())
    }
}

/// What a refusal looks like to the page and to the owner: like a name behind
/// which nobody answers. A page must not learn who lives at home.
const REFUSED: TaskError = TaskError::Unreachable;

/// Has Cobalt send a request as it is written. `None` when it would not.
fn exchange(
    url: String,
    asking: &Asking<'_>,
    sign_in: Option<&SignIn>,
    with_way: bool,
    max_bytes: u32,
) -> Option<Task> {
    let task = Task::Post {
        body: match sign_in {
            _ if with_way => asking.framed_with_way(sign_in)?,
            Some(sign_in) => asking.framed_as(sign_in)?,
            None => asking.framed()?,
        },
        url,
        content_type: REQUEST_TYPE.into(),
        credential: None,
        headers: vec![Header::new("X-Cobalt-Exchange", "framed")],
        max_bytes,
    };
    task.is_sendable().then_some(task)
}

impl Errand {
    /// Takes a request as a page or Browse has made it. For what a page asks
    /// for that is the engine's own; for a link or form that leads to a new
    /// page [`kobo_page::ask::Navigation::request`]; for an address that was
    /// typed, a bookmark or a step back [`Request::by_hand`].
    ///
    /// `None` when it is for a place where nothing is sent in this way.
    pub(crate) fn new(cookies: &Cookies, request: Request) -> Option<Errand> {
        let url = may_go(Url::parse(&request.url, None)?)?;
        Some(Errand {
            ask: cookies.ask(&url),
            url,
            why: request.why(),
            request,
            steps: 0,
            turned_away: false,
            era: cookies.era,
            questions: Vec::new(),
            since: None,
            turned: None,
        })
    }
    /// It is handed over next, and its page may ask how it went. The document
    /// of a page has nobody to ask that yet, and is not told of it.
    pub(crate) fn goes_now(&mut self) {
        self.since = Some(Instant::now());
    }
    /// What Cobalt says of how it went that has now been answered.
    pub(crate) fn passed(&self, outcome: &TaskOutcome) -> Vec<Passed> {
        let told = match (self.since, self.ask, outcome) {
            (Some(since), Ask::It, TaskOutcome::Completed(bytes)) => Exchanged::told(bytes, since),
            _ => None,
        };
        told.map(|told| as_passed(&told)).unwrap_or_default()
    }
    /// The answer that has just sent it on to where it goes now.
    pub(crate) fn turned(&mut self) -> Option<Head> {
        self.turned.take()
    }
    /// The address that was asked for first.
    pub(crate) fn asked_for(&self) -> &str {
        &self.request.url
    }
    /// Asks the server only for what has changed. The page does not hear of it.
    pub(crate) fn asks_whether(&mut self, questions: Vec<(&'static str, String)>) {
        self.questions = questions;
    }
    /// The request, if it goes out with such a question of Browse's own.
    pub(crate) fn asked_whether(&self) -> Option<&Request> {
        self.request().filter(|_| !self.questions.is_empty())
    }
    /// The request as the page made it, as long as no server has sent it on.
    pub(crate) fn request(&self) -> Option<&Request> {
        (self.steps == 0).then_some(&self.request)
    }
    /// The request, to be sent from the start once more. `None` for one that
    /// might do something twice.
    pub(crate) fn again(self) -> Option<Request> {
        (self.request.method == "GET").then_some(self.request)
    }
    /// Whether the page only wants to tell somebody something with it.
    pub(crate) fn is_report(&self) -> bool {
        self.request.report
    }
    /// Whether the request itself is on its way, and asking for it once more
    /// does nothing that asking once does not.
    pub(crate) fn may_be_asked_again(&self) -> bool {
        self.ask == Ask::It && self.request.method == "GET"
    }
    /// Where it goes next, for whoever wants a say in that, such as the list of
    /// advertisers.
    pub(crate) fn url(&self) -> String {
        self.url.href()
    }

    /// Whether the site knows who asks by what goes along with it.
    pub(crate) fn is_known(&self, cookies: &mut Cookies) -> bool {
        let url = self.url.without_fragment();
        !cookies.jar.for_request(&url, &self.why).is_empty()
            || cookies.signature(&url, &self.request).is_some()
    }
    /// The task that sends it. `None` when Cobalt would refuse it.
    pub(crate) fn task(&self, cookies: &mut Cookies, max_bytes: u32) -> Option<Task> {
        if self.ask != Ask::It {
            let nothing = Asking {
                verb: Verb::Head,
                headers: Vec::new(),
                body: "",
            };
            let to = match self.ask {
                Ask::First => format!("{}/", self.url.origin()),
                _ => NOBODY.into(),
            };
            return exchange(to, &nothing, None, false, 1024);
        }
        let r = &self.request;
        let url = self.url.without_fragment();
        let verb = Verb::parse(&r.method)?;
        let mut headers: Vec<(&str, String)> = Vec::new();
        for (name, value) in &r.headers {
            // Whatever the page says, its cookies come from the jar, and it has
            // no say in what asks for it.
            let is_ours = ["cookie", "user-agent"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n));
            if is_ours || !is_theirs(name, value) {
                continue;
            }
            let Some(value) = as_text(value) else {
                continue;
            };
            match headers.iter_mut().find(|h| h.0.eq_ignore_ascii_case(name)) {
                Some(there) => there.1 = format!("{}, {value}", there.1),
                None => headers.push((name, value)),
            }
        }
        if !headers.iter().any(|h| h.0.eq_ignore_ascii_case("accept")) {
            headers.push(("Accept", "*/*".into()));
        }
        // Another address knows nothing of what is kept from this one.
        if self.steps == 0 {
            let all = self.questions.iter().filter(|q| is_theirs(q.0, &q.1));
            headers.extend(all.cloned());
        }
        let page = if r.step == Step::Page { &url } else { &r.front };
        headers.push(("User-Agent", crate::agent::of(page).into()));
        let line = fitting(&cookies.jar.for_request(&url, &self.why));
        if !line.is_empty() {
            headers.push(("Cookie", line));
        }
        let asking = Asking {
            verb,
            headers: headers.iter().map(|h| (h.0, &*h.1)).collect(),
            body: self.text().unwrap_or_default(),
        };
        let sign_in = cookies.signature(&url, r);
        let with_way = self.since.is_some() && cookies.tells_the_way;
        exchange(url, &asking, sign_in.as_ref(), with_way, max_bytes)
    }
    /// The body, if it goes along as text.
    fn text(&self) -> Option<&str> {
        let body = &self.request.body;
        std::str::from_utf8(body).ok().filter(|b| b.len() <= SHORT)
    }
    /// Sends it with this task, which is the one of [`Errand::task`].
    pub(crate) fn send(&self, context: &mut Context, task: Task) -> Sent {
        let body = &self.request.body;
        let beside = self.ask == Ask::It && self.text().is_none();
        let longest = context.longest_body() as usize;
        let may = match (beside, longest) {
            (false, _) => true,
            // An older one takes text only, all of it with the request.
            (true, 0) => std::str::from_utf8(body).is_ok_and(|text| {
                let mut task = task.clone();
                if let Task::Post { body, .. } = &mut task {
                    body.push_str(text);
                }
                task.is_sendable() && context.can_send(&task)
            }),
            (true, _) => body.len() <= longest,
        };
        if !may || !context.can_send(&task) {
            return Sent::Never;
        }
        let sent = if beside {
            context.spawn_with_body(task, Arc::clone(body))
        } else {
            context.spawn(task)
        };
        sent.map_or(Sent::Crowded, Sent::As)
    }

    /// Takes the answer to the task.
    pub(crate) fn answered(self, cookies: &mut Cookies, outcome: &TaskOutcome) -> Led {
        self.taken(cookies, outcome.clone())
    }
    /// The same without a second copy of the answer, which may have many
    /// megabytes.
    pub(crate) fn taken(self, cookies: &mut Cookies, outcome: TaskOutcome) -> Led {
        let mut body = 0;
        let mut led = self.read(cookies, &outcome, &mut body);
        if let (Led::Done(answer) | Led::Who(_, answer), TaskOutcome::Completed(mut bytes)) =
            (&mut led, outcome)
        {
            // It comes last.
            bytes.drain(..bytes.len() - body);
            answer.body = bytes;
        }
        led
    }
    /// All of it but the body, of which it only says how long it is.
    fn read(mut self, cookies: &mut Cookies, outcome: &TaskOutcome, body: &mut usize) -> Led {
        let bytes = match outcome {
            TaskOutcome::Failed(TaskError::Denied) if cookies.exchanges == Some(false) => {
                return self.older();
            }
            TaskOutcome::Failed(TaskError::Denied) if self.ask == Ask::Why => {
                // Another errand may have had an answer by now.
                if cookies.exchanges.is_none() {
                    cookies.exchanges = Some(false);
                    return self.older();
                }
                return Led::Failed(REFUSED);
            }
            TaskOutcome::Failed(TaskError::Denied) if cookies.exchanges.is_none() => {
                self.ask = Ask::Why;
                return Led::On(Box::new(self));
            }
            TaskOutcome::Failed(TaskError::Denied) | TaskOutcome::Cancelled => {
                return Led::Failed(REFUSED);
            }
            // It is no older one, but that is not an answer in full yet.
            _ if self.ask == Ask::Why => return Led::Failed(REFUSED),
            TaskOutcome::Completed(bytes) => bytes,
            TaskOutcome::Failed(why) => return Led::Failed(*why),
        };
        let Some(got) = Exchanged::parse(bytes) else {
            return Led::Failed(TaskError::Unreachable);
        };
        cookies.exchanges = Some(true);
        if self.ask == Ask::First {
            self.ask = Ask::It;
            return Led::On(Box::new(self));
        }
        let headers = headers_of(&got);
        if self.era == cookies.era {
            // Of every step, as a sign-in leaves its cookies on the way.
            cookies.jar.answered(&self.url.href(), &headers, &self.why);
        }
        // Servers write addresses in UTF-8 if not in ASCII.
        let to = got.header("location").map(String::from_utf8_lossy);
        let moved = matches!(got.status, 301 | 302 | 303 | 307 | 308);
        let head = Head {
            status: got.status,
            url: self.url.href(),
            headers,
            ..Head::default()
        };
        // What is not for the page is not kept for it either, and an answer
        // that only leads on has to be for it as much as the last one. One
        // that says that nothing has changed speaks to Browse alone.
        let is_ours = got.status == 304 && !self.questions.is_empty();
        if !is_ours && self.request.refuses(&head).is_some() {
            return Led::Failed(REFUSED);
        }
        if let (true, true, Some(to)) = (moved, self.request.follow, to) {
            return self.step(&head, &to);
        }
        *body = got.body.len();
        let answer = Answer {
            status: head.status,
            url: head.url,
            headers: head.headers,
            body: Vec::new(),
        };
        let is_page = self.request.step == Step::Page;
        if is_page && cookies.signs_in && answer.asks_who_is_there() {
            return Led::Who(Box::new(self), answer);
        }
        Led::Done(answer)
    }

    /// Hands the request back, unless the old way cannot carry it either.
    fn older(self) -> Led {
        if is_long(&self.url) {
            return Led::Failed(REFUSED);
        }
        Led::Older(Box::new(self.request))
    }

    /// Goes where the server has sent it, if Browse and the page's own rules
    /// let it.
    fn step(mut self, answer: &Head, to: &str) -> Led {
        self.steps += 1;
        let next = Url::parse(to, Some(&self.url)).filter(|_| self.steps <= STEPS);
        let Some(mut next) = next else {
            return Led::Failed(REFUSED);
        };
        if next.fragment.is_none() {
            next.fragment.clone_from(&self.url.fragment);
        }
        let is_open = next.scheme == "http";
        let Some(next) = may_go(self.request.led_to(next)) else {
            return Led::Failed(REFUSED);
        };
        // A server that knows itself only without a cipher sends us there from
        // here for ever. Once may be for a cookie.
        if is_open && next.href() == self.url.href() {
            if self.turned_away {
                return Led::Failed(REFUSED);
            }
            self.turned_away = true;
        }
        // Before anybody is asked there, for the asking alone could tell them
        // something.
        if let Some(head) = self.request.is_stopped_at(&next) {
            return Led::Stopped(head);
        }
        self.request.is_sent_on(answer, &self.url, &next);
        self.turned = self.since.map(|_| answer.clone());
        let last = self.url.href();
        self.why = self.why.through(&last, &self.request.method);
        self.url = next;
        Led::On(Box::new(self))
    }
}

/// The same in the words of the engine, in the order in which it happened.
fn as_passed(told: &Told) -> Vec<Passed> {
    let mut all = Vec::new();
    let speaks = told.speaks.unwrap_or_default().to_owned();
    all.extend(told.named.map(|(from, to)| Passed::Named { from, to }));
    all.push(match told.line {
        Some((from, safe, to)) => Passed::Line {
            from,
            safe: Some(safe),
            to,
            speaks,
        },
        None => Passed::Over(speaks),
    });
    all.extend(told.asked.map(Passed::Asked));
    all.extend(told.early.map(Passed::Early));
    all.extend(told.first.map(Passed::First));
    all.extend(told.last.map(Passed::Last));
    all.extend(told.packed.map(Passed::Packed));
    all
}

impl Answer {
    /// The same for whoever wants a page and nothing else: its bytes, or why
    /// there are none, as Cobalt says it of a request it follows by itself.
    pub(crate) fn outcome(self) -> TaskOutcome {
        let wait = self.field("retry-after");
        let is_spent = self.field("x-ratelimit-remaining");
        let is_busy = self.status == 429
            || (self.status == 403
                && (wait.is_some() || is_spent.is_some_and(|left| left.trim() == "0")));
        if is_busy {
            let seconds = wait.and_then(|v| v.trim().parse().ok());
            let seconds: u32 = seconds.unwrap_or(60);
            return TaskOutcome::Failed(TaskError::RateLimited(seconds.clamp(1, 3600)));
        }
        if self.is_refusal() {
            return TaskOutcome::Completed(self.body);
        }
        TaskOutcome::Failed(match self.status {
            200..=299 => return TaskOutcome::Completed(self.body),
            401 | 403 => TaskError::Unauthorized,
            400..=499 => TaskError::NotFound,
            _ => TaskError::Unreachable,
        })
    }
    /// What its server says it is.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.field("content-type")
    }
    /// The last header of a name, which is the one that counts.
    fn field(&self, name: &str) -> Option<&str> {
        let mut all = self.headers.iter().rev();
        all.find(|h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.as_str())
    }
    /// Whether this is a page that says why there is not the one that was asked
    /// for, such as one for signing in, or a form with what is wrong in it.
    pub(crate) fn is_refusal(&self) -> bool {
        let kind = self.field("content-type").unwrap_or_default();
        matches!(self.status, 400..=428 | 430..=499)
            && kind.trim().to_ascii_lowercase().starts_with("text/html")
            && !self.body.trim_ascii().is_empty()
    }
    /// Whether the server wants a name and a password before it sends this.
    fn asks_who_is_there(&self) -> bool {
        let mut all = self.headers.iter();
        self.status == 401
            && all.any(|h| {
                h.0.eq_ignore_ascii_case("www-authenticate") && {
                    let ways = h.1.to_ascii_lowercase();
                    ways.split(',')
                        .any(|way| way.split_whitespace().next() == Some("basic"))
                }
            })
    }
    /// Whether the server sends this to be kept and not shown, and then the
    /// name it gives it, which may be none, and what it says it is.
    pub(crate) fn attached(&self) -> Option<(String, Option<String>)> {
        let said = self.field("content-disposition")?;
        let parts = parts_of(said);
        if !parts.first()?.trim().eq_ignore_ascii_case("attachment") {
            return None;
        }
        let named = |key: &str| {
            parts.iter().skip(1).find_map(|part| {
                let (name, value) = part.split_once('=')?;
                name.trim()
                    .eq_ignore_ascii_case(key)
                    .then(|| unquoted(value.trim()))
            })
        };
        // The second form says how it is written before the name itself.
        let name = named("filename").or_else(|| {
            let long = named("filename*")?;
            Some(long.rsplit('\'').next().unwrap_or_default().to_owned())
        });
        let kind = self.field("content-type").map(str::to_owned);
        Some((name.unwrap_or_default(), kind))
    }
    /// Whether the server wants no copy to stay behind.
    pub(crate) fn may_be_kept(&self) -> bool {
        let mut all = self.headers.iter();
        !all.any(|h| {
            h.0.eq_ignore_ascii_case("cache-control")
                && h.1
                    .split(',')
                    .any(|v| v.trim().eq_ignore_ascii_case("no-store"))
        })
    }
    pub(crate) fn arrivals(self) -> Vec<Arrival> {
        let head = Head {
            status: self.status,
            reason: String::new(),
            url: self.url,
            headers: self.headers,
        };
        vec![Arrival::Head(head), Arrival::Data(self.body), Arrival::Done]
    }
}

/// Each byte of a value as a character of its own.
fn headers_of(got: &Exchanged<'_>) -> Vec<(String, String)> {
    let text = |v: &[u8]| v.iter().map(|&b| char::from(b)).collect::<String>();
    let headers = got.headers.iter();
    headers.map(|h| (h.0.to_string(), text(h.1))).collect()
}

/// Whether the runtime lets an application send this.
fn is_theirs(name: &str, value: &str) -> bool {
    let alone = Asking {
        verb: Verb::Post,
        headers: vec![(name, value)],
        body: "",
    };
    alone.framed().is_some()
}
/// What a header holds as the text that a frame is written in. In the engine
/// each character stands for one byte, and the runtime sends the bytes of the
/// text. `None` for bytes that are no text, which a frame cannot carry.
fn as_text(value: &str) -> Option<String> {
    let bytes: Result<Vec<u8>, _> = value.chars().map(u8::try_from).collect();
    String::from_utf8(bytes.ok()?).ok()
}
/// As many cookies as one line holds, from the first, which belong most to
/// where they go. Those that cannot be sent are left out.
fn fitting(line: &str) -> String {
    let mut out = String::new();
    for one in line.split("; ").filter_map(as_text) {
        let one = &*one;
        if !is_theirs("Cookie", one) || out.len() + one.len() + 2 > MAX_REQUEST_VALUE {
            continue;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(one);
    }
    out
}

/// The address as Browse asks there: always over a cipher, whatever a page or
/// server says, and never at home.
fn may_go(mut url: Url) -> Option<Url> {
    if url.scheme == "http" {
        url.scheme = "https".into();
    }
    if url.scheme != "https" {
        return None;
    }
    if url.has_credentials() {
        return None;
    }
    match &url.host {
        Some(host) if !host.is_nearby() => Some(url),
        _ => None,
    }
}
/// Whether only an exchange can carry this address.
fn is_long(url: &Url) -> bool {
    url.without_fragment().len() > MAX_URL_LEN
}
/// Whether an address leads to a place that no page may ask, or to none.
pub(crate) fn is_at_home(url: &str) -> bool {
    let host = Url::parse(url, None).and_then(|url| url.host);
    host.is_none_or(|host| host.is_nearby())
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kobo_page::net::Net;
    use kobo_page::{LivePage, Options};
    use kobo_sdk::{ActionId, AppRunner, Command, KoboApp, StoreError, StoreRequest, StoreResult};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    thread_local! {
        pub(crate) static ARE_ON: std::cell::Cell<bool> =
            std::cell::Cell::new(ON || std::env::var_os("BROWSE_COOKIES").is_some());
    }

    const BANK: &str = "https://bank.example/";

    /// Everything the sites here have been asked, each as a method, an address
    /// and the cookies that came with it.
    pub(crate) type Log = Rc<RefCell<Vec<String>>>;

    /// Where `go.example` sends whoever asks it, by the name that is asked for,
    /// and what it says besides.
    fn leads(name: &str) -> (&str, Option<&str>) {
        match name {
            "open" => ("http://bank.example/", None),
            "lent" => (BANK, Some("Access-Control-Allow-Origin: *")),
            "own" => (BANK, Some("Cross-Origin-Resource-Policy: same-origin")),
            "home" => ("https://192.168.1.1/", None),
            "home6" => ("https://[fe80::1]/", None),
            "round" => ("/round", None),
            "file" => ("file:///etc/passwd", None),
            _ => ("http://go.example/unsafe", None),
        }
    }
    /// A bank that knows who has signed in, a site that signs people in for
    /// others, and a few that only send people elsewhere.
    fn site(verb: &str, url: &str, cookie: &str, body: &str) -> (u16, Vec<String>, String) {
        let is_ann = cookie.split("; ").any(|c| c == "sid=42");
        let signs_in = "Set-Cookie: sid=42; Max-Age=999999; HttpOnly; Secure".to_string();
        let to = |status, to: &str, more: Vec<String>| {
            let mut all = vec![format!("Location: {to}")];
            all.extend(more);
            (status, all, String::new())
        };
        let page = |text: &str| {
            let kind = vec!["Content-Type: text/html".to_string()];
            (200, kind, text.to_string())
        };
        let (at, query) = url.split_once('?').unwrap_or((url, ""));
        match (verb, at) {
            (_, BANK) if is_ann => page("Hello Ann"),
            (_, BANK) => page("Who are you?"),
            ("POST", "https://bank.example/sign-in") if body == "name=ann" => {
                to(303, "/", vec![signs_in])
            }
            ("GET", "https://bank.example/came") if query == "code=7" => {
                to(302, "/", vec![signs_in])
            }
            // The whole way of somebody who signs in at another site: a page
            // whose script sends its form, there, and back.
            (_, "https://bank.example/enter") => page(
                "<form method=post action=/start><input name=who value=ann></form>
                <script>document.forms[0].submit()</script>",
            ),
            ("POST", "https://bank.example/start") => to(
                303,
                "https://login.example/ask?for=begun",
                vec!["Set-Cookie: began=1".into()],
            ),
            ("GET", "https://bank.example/came") if query == "code=8" => {
                let has_begun = cookie.split("; ").any(|c| c == "began=1");
                to(302, if has_begun { "/" } else { "/lost" }, vec![signs_in])
            }
            // Two pages that share a script, which may be used again, and one
            // that is another each time.
            (_, "https://bank.example/one" | "https://bank.example/two") => page(
                "<p id=a>Page</p><script src=/shared.js></script><script src=/now.js></script>",
            ),
            (_, "https://bank.example/shared.js") => (
                200,
                vec![
                    "Cache-Control: public, max-age=6000".into(),
                    "Content-Type: text/javascript".into(),
                ],
                "a.append(' shared')".into(),
            ),
            (_, "https://bank.example/now.js") => (200, vec![], "a.append(' now')".into()),
            // Counts in what a script can keep, in both of the places for that.
            (_, "https://notes.example/") => page(
                "<p id=n></p><p id=d></p><script>
                const say = (id, n) => document.getElementById(id).textContent = id + n;
                say('n', localStorage.n = +(localStorage.n || 0) + 1);
                const open = indexedDB.open('notes', 1);
                open.onupgradeneeded = () => open.result.createObjectStore('all');
                open.onsuccess = () => {
                    const all = open.result.transaction('all', 'readwrite').objectStore('all');
                    const had = all.get('d');
                    had.onsuccess = () => {
                        const d = (had.result?.count || 0) + 1;
                        all.put({ count: d }, 'd').onsuccess = () => say('d', d);
                    };
                };</script>",
            ),
            // Something that counts its readers by way of its own address.
            (_, "https://bank.example/news") => {
                page("<p>What is new</p><script src=/own.js></script><script src=/count></script>")
            }
            ("GET", "https://bank.example/count") => {
                to(302, "https://www.googletagmanager.com/gtm.js", Vec::new())
            }
            ("GET", "https://bank.example/own.js") => {
                let kind = vec!["Content-Type: text/javascript".to_string()];
                (
                    200,
                    kind,
                    "document.querySelector('p').append(' today')".into(),
                )
            }
            ("POST", "https://bank.example/pay") if is_ann => page("Paid"),
            ("GET", "https://bank.example/strict") => {
                let mut answer = page("");
                let line = "Set-Cookie: strict=1; Max-Age=999999; SameSite=Strict; Secure";
                answer.1.push(line.into());
                answer
            }
            ("GET", "https://login.example/ask") => to(
                302,
                match query {
                    "for=begun" => "https://bank.example/came?code=8",
                    _ => "https://bank.example/came?code=7",
                },
                vec!["Set-Cookie: login=1; Max-Age=999999".into()],
            ),
            ("GET", at) if at.starts_with("https://go.example/") => {
                let (to, more) = leads(at.rsplit('/').next().unwrap_or_default());
                let mut all = vec![format!("Location: {to}")];
                all.extend(more.map(String::from));
                (302, all, String::new())
            }
            _ => (403, Vec::new(), "No".into()),
        }
    }
    #[test]
    fn a_server_says_that_a_file_is_to_be_kept_and_may_say_under_which_name() {
        let answer = |said: &[(&str, &str)]| Answer {
            status: 200,
            url: BANK.into(),
            headers: said.iter().map(|h| (h.0.into(), h.1.into())).collect(),
            body: Vec::new(),
        };
        let kind = ("Content-Type", "text/csv");
        let kept = |how: &'static str| answer(&[kind, ("Content-Disposition", how)]).attached();
        let named = |name: &str| Some((name.to_owned(), Some("text/csv".to_owned())));
        assert_eq!(
            kept("attachment; filename=\"march.csv\""),
            named("march.csv")
        );
        assert_eq!(kept("Attachment;filename=march.csv"), named("march.csv"));
        assert_eq!(
            kept("attachment; filename*=UTF-8''m%C3%A4rz.csv"),
            named("m%C3%A4rz.csv")
        );
        // What is between quotes is the name, whatever is in it.
        assert_eq!(
            kept("attachment; filename=\"report;final.csv\"; size=7"),
            named("report;final.csv")
        );
        assert_eq!(
            kept(r#"attachment; filename="the \"big\" one; 2.csv""#),
            named(r#"the "big" one; 2.csv"#)
        );
        assert_eq!(kept("attachment"), named(""));
        // What is shown in the page is a page, whatever it is called.
        assert_eq!(kept("inline; filename=\"march.csv\""), None);
        assert_eq!(answer(&[kind]).attached(), None);
    }

    pub(crate) fn is_exchange(header: &Header) -> bool {
        header.name.eq_ignore_ascii_case("x-cobalt-exchange")
    }
    /// Answers any request with a file, or that there is none, as a Cobalt
    /// that can do both.
    pub(crate) fn answer(task: &Task, file: Option<&[u8]>) -> TaskOutcome {
        if let Task::Fetch { max_bytes, .. } | Task::Post { max_bytes, .. } = task {
            if file.is_some_and(|file| file.len() > *max_bytes as usize) {
                return TaskOutcome::Failed(TaskError::TooLarge);
            }
        }
        let framed = match task {
            Task::Post {
                url, body, headers, ..
            } if headers.iter().any(is_exchange) => Some((url, body)),
            _ => None,
        };
        let Some((url, body)) = framed else {
            return file.map_or(TaskOutcome::Failed(TaskError::NotFound), |file| {
                TaskOutcome::Completed(file.to_vec())
            });
        };
        let asking = Asking::parse(body).expect("a frame that Cobalt takes");
        let origin = asking
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("origin"));
        // These files are for everybody.
        let origin = origin.map_or("*", |h| h.1);
        let is_sheet = asking
            .headers
            .iter()
            .any(|h| h.0.eq_ignore_ascii_case("accept") && h.1.starts_with("text/css"));
        let kind = match file {
            Some(_) if is_sheet => "text/css",
            Some(file) => crate::scripted::kind_of(url, file),
            None => "text/plain",
        };
        let status = if file.is_some() { 200 } else { 404 };
        let head = format!(
            "\0Cobalt-Exchange {status} {url}\ncontent-type: {kind}\n\
             access-control-allow-origin: {origin}\n\
             access-control-allow-credentials: true\n\n"
        );
        let mut out = head.into_bytes();
        out.extend_from_slice(file.unwrap_or_default());
        TaskOutcome::Completed(out)
    }
    /// Answers a task as Cobalt does.
    pub(crate) fn cobalt(task: &Task, log: &Log) -> TaskOutcome {
        let Task::Post {
            url, body, headers, ..
        } = task
        else {
            panic!("only framed requests go out, not {task:?}");
        };
        // What signs somebody in is as good as a header once it has arrived.
        let host = url.split('/').nth(2).unwrap_or_default();
        let line = format!("x-cobalt-sign-in: {host}:443 ");
        let body = &body.replacen(&line, "x-signed-in: ", 1);
        // How it went is not told here, which an older Cobalt does not either.
        let body = &body.replacen("\n:way\n", "\n", 1);
        let is_packed = headers.iter().any(|h| h.name == kobo_protocol::BODY_HEADER);
        let bytes = is_packed.then(|| {
            let (_, packed) = body.split_once("\n\n").expect("a head");
            kobo_protocol::packed::unpack(packed).expect("a body")
        });
        let bytes = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
        let mut asking = Asking::parse(body).expect("a frame that Cobalt takes");
        if is_packed {
            asking.body = &bytes;
        }
        let of = |name: &str| {
            let mut all = asking.headers.iter();
            all.find(|h| h.0.eq_ignore_ascii_case(name))
                .map_or("", |h| h.1)
        };
        let verb = asking.verb.as_str();
        log.borrow_mut()
            .push(format!("{verb} {url} [{}]", of("cookie")));
        let (status, headers, text) = crate::sign_in_tests::site(&asking, url)
            .or_else(|| crate::exchange_tests::site(&asking, url))
            .unwrap_or_else(|| site(verb, url, of("cookie"), asking.body));
        let mut out = format!("\0Cobalt-Exchange {status} {url}\n");
        for h in headers {
            out.push_str(&h);
            out.push('\n');
        }
        let cyrillic = out.contains("charset=windows-1251");
        out.push('\n');
        let mut out = out.into_bytes();
        out.extend(text.chars().flat_map(|c| match u32::from(c) {
            n @ 0x410..=0x44F if cyrillic => vec![u8::try_from(n - 0x410 + 0xC0).unwrap()],
            _ => c.to_string().into_bytes(),
        }));
        TaskOutcome::Completed(out)
    }
    fn send(cookies: &mut Cookies, log: &Log, request: Request) -> Result<Answer, TaskError> {
        let mut errand = Errand::new(cookies, request).ok_or(TaskError::NotFound)?;
        loop {
            let task = errand.task(cookies, 1 << 20).expect("a task");
            errand = match errand.answered(cookies, &cobalt(&task, log)) {
                Led::On(next) => *next,
                Led::Done(answer) | Led::Who(_, answer) => return Ok(answer),
                Led::Stopped(head) => {
                    return Ok(Answer {
                        status: head.status,
                        url: head.url,
                        headers: head.headers,
                        body: Vec::new(),
                    })
                }
                Led::Failed(why) => return Err(why),
                Led::Older(_) => panic!("an older one"),
            };
        }
    }
    fn text(answer: Result<Answer, TaskError>) -> String {
        String::from_utf8(answer.expect("an answer").body).unwrap()
    }
    fn form(from: &str, to: &str, body: &str) -> Request {
        let kind = "application/x-www-form-urlencoded".to_string();
        Request {
            method: "POST".into(),
            headers: vec![
                ("Content-Type".into(), kind),
                ("Origin".into(), kobo_page::url::origin(from)),
            ],
            body: Arc::new(body.into()),
            from: kobo_page::url::origin(from),
            step: Step::Page,
            ..Request::get(to)
        }
    }
    fn link(from: &str, to: &str) -> Request {
        Request {
            from: kobo_page::url::origin(from),
            step: Step::Page,
            ..Request::get(to)
        }
    }
    fn signed_in(log: &Log) -> Cookies {
        let mut cookies = Cookies::default();
        cookies.opened(None);
        let to = "https://bank.example/sign-in";
        let page = send(&mut cookies, log, form(BANK, to, "name=ann"));
        assert_eq!(text(page), "Hello Ann");
        cookies
    }

    /// A program that has nothing but a jar.
    struct Program {
        cookies: Cookies,
        /// What it does next.
        act: fn(&mut Cookies, &mut Context),
    }
    impl KoboApp for Program {
        fn on_start(&mut self, context: &mut Context) {
            Cookies::open(context);
        }
        fn on_action(&mut self, context: &mut Context, _: ActionId) {
            (self.act)(&mut self.cookies, context);
        }
        fn on_store(&mut self, context: &mut Context, result: StoreResult) {
            match result {
                StoreResult::Loaded { value, .. } => {
                    self.cookies.opened(value.as_deref());
                    self.cookies.keep(context);
                }
                StoreResult::Denied(StoreError::NoRoom) => self.cookies.not_kept(),
                StoreResult::Denied(_) => self.cookies.not_opened(),
                _ => {}
            }
        }
    }
    /// The reader's storage and Browse on it.
    struct Reader {
        runner: AppRunner<Program>,
        kept: Option<Vec<u8>>,
        writes: usize,
        /// Nothing more can be saved.
        full: bool,
        /// The card has dropped out: what is kept is there, and nobody finds it.
        away: bool,
        /// Nothing can be read.
        broken: bool,
    }
    impl Reader {
        fn start(kept: Option<Vec<u8>>) -> Reader {
            Reader::start_with(kept, false)
        }
        fn start_with(kept: Option<Vec<u8>>, away: bool) -> Reader {
            let program = Program {
                cookies: Cookies::default(),
                act: |_, _| {},
            };
            let mut reader = Reader {
                runner: AppRunner::new(program),
                kept,
                writes: 0,
                full: false,
                away,
                broken: false,
            };
            let commands = reader.runner.start();
            reader.serve(commands);
            reader
        }
        fn serve(&mut self, commands: Vec<Command>) {
            for c in commands {
                let Command::Store(request) = c else { continue };
                let result = match request {
                    StoreRequest::Load { .. } if self.broken => {
                        StoreResult::Denied(StoreError::Unwritable)
                    }
                    StoreRequest::Load { key } => {
                        assert_eq!(key, KEY);
                        let value = self.kept.clone().filter(|_| !self.away);
                        StoreResult::Loaded { key, value }
                    }
                    StoreRequest::Save { .. } if self.full => {
                        StoreResult::Denied(StoreError::NoRoom)
                    }
                    StoreRequest::Save { key, value } => {
                        self.kept = Some(value);
                        self.writes += 1;
                        StoreResult::Saved { key }
                    }
                    StoreRequest::Forget { key } => {
                        self.kept = None;
                        StoreResult::Forgotten { key }
                    }
                    _ => continue,
                };
                let more = self.runner.store_result(result);
                self.serve(more);
            }
        }
        fn act(&mut self, act: fn(&mut Cookies, &mut Context)) {
            self.runner.app_mut().act = act;
            let commands = self.runner.action(ActionId(1));
            self.serve(commands);
        }
        fn cookies(&mut self) -> &mut Cookies {
            &mut self.runner.app_mut().cookies
        }
    }

    #[test]
    fn whoever_signs_in_stays_signed_in_after_a_restart_until_all_is_cleared() {
        let log = Log::default();
        let mut reader = Reader::start(None);
        assert!(reader.cookies().is_open());
        let to = "https://bank.example/sign-in";
        let page = send(reader.cookies(), &log, form(BANK, to, "name=ann"));
        assert_eq!(text(page), "Hello Ann");
        assert_eq!(
            log.take(),
            [
                "POST https://bank.example/sign-in []",
                "GET https://bank.example/ [sid=42]",
            ]
        );
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 1);

        let mut reader = Reader::start(reader.kept.take());
        let page = send(reader.cookies(), &log, Request::by_hand(BANK));
        assert_eq!(text(page), "Hello Ann");
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 0, "nothing was new");

        reader.act(Cookies::clear);
        let kept = String::from_utf8(reader.kept.clone().unwrap()).unwrap();
        assert!(!kept.contains("bank") && !kept.contains("42"));
        assert!(reader.cookies().is_empty());
        let page = send(reader.cookies(), &log, Request::by_hand(BANK));
        assert_eq!(text(page), "Who are you?");
        reader.act(Cookies::leave);
        let mut reader = Reader::start(reader.kept.take());
        let page = send(reader.cookies(), &log, Request::by_hand(BANK));
        assert_eq!(text(page), "Who are you?");
    }
    #[test]
    fn a_sign_in_by_way_of_another_site_leaves_the_cookies_of_both() {
        let log = Log::default();
        let mut cookies = Cookies::default();
        cookies.opened(None);
        let to = "https://login.example/ask?for=bank";
        let page = send(&mut cookies, &log, link(BANK, to)).unwrap();
        assert_eq!(page.url, BANK);
        assert_eq!(text(Ok(page)), "Hello Ann");
        let page = send(&mut cookies, &log, link(BANK, to));
        assert_eq!(text(page), "Hello Ann");
        assert_eq!(
            log.take(),
            [
                "GET https://login.example/ask?for=bank []",
                "GET https://bank.example/came?code=7 []",
                "GET https://bank.example/ [sid=42]",
                "GET https://login.example/ask?for=bank [login=1]",
                "GET https://bank.example/came?code=7 [sid=42]",
                "GET https://bank.example/ [sid=42]",
            ]
        );
    }
    #[test]
    fn a_strict_cookie_stays_back_when_another_site_has_had_a_hand_in_it() {
        let log = Log::default();
        let mut cookies = signed_in(&log);
        let strict = "https://bank.example/strict";
        send(&mut cookies, &log, Request::by_hand(strict)).unwrap();
        log.take();
        for request in [
            Request::by_hand(BANK),
            link(BANK, BANK),
            link("https://evil.example/", BANK),
            link(BANK, "https://go.example/open"),
        ] {
            assert_eq!(text(send(&mut cookies, &log, request)), "Hello Ann");
        }
        assert_eq!(
            log.take(),
            [
                "GET https://bank.example/ [sid=42; strict=1]",
                "GET https://bank.example/ [sid=42; strict=1]",
                "GET https://bank.example/ [sid=42]",
                "GET https://go.example/open []",
                "GET https://bank.example/ [sid=42]",
            ]
        );
    }
    #[test]
    fn a_form_that_another_site_has_made_up_comes_without_the_cookie() {
        let log = Log::default();
        let mut cookies = signed_in(&log);
        let to = "https://bank.example/pay";
        let page = send(&mut cookies, &log, form("https://evil.example/", to, "a=9"));
        assert_eq!(page.unwrap().status, 403);
        assert_eq!(
            text(send(&mut cookies, &log, form(BANK, to, "a=9"))),
            "Paid"
        );
        assert_eq!(
            log.borrow()[2..],
            [
                "POST https://bank.example/pay []",
                "POST https://bank.example/pay [sid=42]",
            ]
        );
    }
    /// Some sites are told by such a form that somebody has signed in elsewhere.
    #[test]
    fn a_form_on_the_way_back_brings_the_cookie_that_was_set_for_it() {
        let log = Log::default();
        let mut cookies = Cookies::default();
        cookies.opened(None);
        for more in [
            "wait=1; SameSite=None; Secure",
            "unsaid=1",
            "lax=1; SameSite=Lax",
        ] {
            let line = ("Set-Cookie".to_string(), more.to_string());
            cookies.jar.answered(BANK, &[line], &Why::by_hand(BANK));
        }
        let to = "https://bank.example/told";
        send(
            &mut cookies,
            &log,
            form("https://login.example/", to, "ok=1"),
        )
        .unwrap();
        assert_eq!(log.take(), ["POST https://bank.example/told [wait=1]"]);
    }

    /// The way between a page and the sites here.
    struct Web {
        cookies: Rc<RefCell<Cookies>>,
        log: Log,
        came: VecDeque<(u64, Arrival)>,
    }
    impl Net for Web {
        fn start(&mut self, id: u64, request: Request) {
            let got = send(&mut self.cookies.borrow_mut(), &self.log, request);
            let all = got.map_or_else(
                |e| vec![Arrival::Failed(format!("{e:?}"))],
                Answer::arrivals,
            );
            self.came.extend(all.into_iter().map(|a| (id, a)));
        }
        fn cancel(&mut self, id: u64) {
            self.came.retain(|c| c.0 != id);
        }
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.came.pop_front()
        }
        fn busy(&self) -> bool {
            !self.came.is_empty()
        }
    }
    fn tries_to_read(url: &str, cookies: &Rc<RefCell<Cookies>>, log: &Log) -> Vec<String> {
        let net = Web {
            cookies: cookies.clone(),
            log: log.clone(),
            came: VecDeque::new(),
        };
        let mut page = LivePage::new(url, Options::default(), Box::new(net));
        page.read(
            "<script>
            const to = 'https://bank.example/';
            const say = s => console.log(s);
            for (const how of [{}, { credentials: 'include' }, { mode: 'no-cors', credentials: 'include' }])
                fetch(to, how).then(r => r.text()).then(t => say('read: ' + t), () => say('refused'));
            const x = new XMLHttpRequest;
            x.open('GET', to); x.withCredentials = true;
            x.onload = () => say('read: ' + x.responseText); x.onerror = () => say('refused');
            x.send();
            </script>",
        );
        page.end();
        page.run(Duration::from_secs(1));
        let mut said = std::mem::take(&mut page.page().console);
        said.retain(|l| l.starts_with("re"));
        said.sort();
        said
    }
    #[test]
    fn a_script_of_another_site_reads_nothing_of_a_page_that_knows_its_owner() {
        let log = Log::default();
        let cookies = Rc::new(RefCell::new(signed_in(&log)));
        log.take();
        let said = tries_to_read("https://evil.example/", &cookies, &log);
        // What it may not read is an empty text, not an error, for the one that
        // has asked in that way.
        assert_eq!(said, ["read: ", "refused", "refused", "refused"]);
        let asked = log.take();
        assert!(!asked.is_empty());
        assert!(asked.iter().all(|l| l.ends_with("[]")), "{asked:?}");
        // The bank's own scripts are another matter.
        let said = tries_to_read("https://bank.example/account", &cookies, &log);
        assert_eq!(said, ["read: Hello Ann"; 4]);
    }

    /// What sites hear of a page of a third site with these elements in it.
    fn hears_of(head: &str, body: &str) -> Vec<String> {
        let log = Log::default();
        let net = Web {
            cookies: Rc::new(RefCell::new(signed_in(&log))),
            log: log.clone(),
            came: VecDeque::new(),
        };
        log.take();
        let to = "https://evil.example/";
        let mut page = LivePage::new(to, Options::default(), Box::new(net));
        page.read(&format!("<head>{head}</head><body>{body}"));
        page.end();
        page.run(Duration::from_secs(1));
        log.take()
    }
    #[test]
    fn nobody_is_asked_where_the_rules_of_a_page_do_not_let_a_server_lead() {
        let rule = "<meta http-equiv=Content-Security-Policy content=\"
            img-src https://go.example; script-src https://go.example\">";
        let first = ["GET https://go.example/open []"];
        for what in ["<img src=", "<script src="] {
            let what = format!("{what}https://go.example/open></script>");
            assert_eq!(hears_of(rule, &what), first, "{what}");
            let both = [
                "GET https://go.example/open []",
                "GET https://bank.example/ []",
            ];
            assert_eq!(hears_of("", &what), both, "{what}");
        }
    }
    #[test]
    fn a_server_that_does_not_lend_its_answer_leads_a_page_nowhere_with_it() {
        let script = |how: &str, name: &str| {
            let what = format!("<script {how} src=https://go.example/{name}></script>");
            hears_of("", &what).len()
        };
        assert_eq!(script("", "open"), 2);
        assert_eq!(script("", "own"), 1);
        assert_eq!(script("crossorigin", "open"), 1);
        assert_eq!(script("crossorigin", "lent"), 2);
    }
    #[test]
    fn the_place_in_a_page_that_was_meant_last_is_where_it_ends_up() {
        let log = Log::default();
        let mut cookies = signed_in(&log);
        let to = "https://go.example/open#here";
        let page = send(&mut cookies, &log, Request::by_hand(to)).unwrap();
        assert_eq!(page.url, "https://bank.example/#here");
    }

    #[test]
    fn nothing_goes_to_an_address_at_home_or_without_a_cipher() {
        let log = Log::default();
        let mut cookies = signed_in(&log);
        log.take();
        let go = |cookies: &mut Cookies, to: &str| {
            let to = format!("https://go.example/{to}");
            send(cookies, &log, Request::by_hand(&to)).map(|a| a.url)
        };
        assert_eq!(go(&mut cookies, "open").as_deref(), Ok(BANK));
        for to in ["home", "home6", "file", "round", "unsafe"] {
            assert!(go(&mut cookies, to).is_err(), "{to}");
        }
        let log = log.take();
        assert!(log.iter().all(|l| l.contains(" https://")));
        assert!(!log.iter().any(|l| l.contains("192.") || l.contains("[fe")));
        assert_eq!(log.iter().filter(|l| l.contains("/round")).count(), 21);
        assert_eq!(log.iter().filter(|l| l.contains("/unsafe")).count(), 2);
        for to in [
            "https://192.168.0.1/",
            "https://0x7f.1/",
            "https://2130706433/",
            "https://printer/",
            "https://printer.local./",
            "https://[::1]/",
            "https://ann:word@bank.example/",
            "data:text/html,x",
        ] {
            assert!(
                Errand::new(&cookies, Request::by_hand(to)).is_none(),
                "{to}"
            );
        }
    }
    #[test]
    fn an_older_cobalt_is_told_from_one_that_refuses_an_address() {
        let denied = TaskOutcome::Failed(TaskError::Denied);
        let refused = TaskOutcome::Failed(TaskError::Unreachable);
        let address = |errand: &Errand, cookies: &mut Cookies| {
            let Some(Task::Post { url, .. }) = errand.task(cookies, 9) else {
                panic!("no task");
            };
            url
        };
        let new = |cookies: &Cookies| Errand::new(cookies, Request::by_hand(BANK)).unwrap();
        let on = |led: Led| match led {
            Led::On(errand) => *errand,
            _ => panic!("it goes on"),
        };
        // An older one: whatever was on its way by then is handed back too.
        let mut cookies = signed_in(&Log::default());
        cookies.exchanges = None;
        let (a, b, c) = (new(&cookies), new(&cookies), new(&cookies));
        assert_eq!(address(&a, &mut cookies), BANK);
        let a = on(a.answered(&mut cookies, &denied));
        let b = on(b.answered(&mut cookies, &denied));
        assert_eq!(address(&a, &mut cookies), NOBODY);
        let Some(Task::Post { body, .. }) = a.task(&mut cookies, 9) else {
            panic!("no task");
        };
        assert!(!body.contains("sid"));
        assert!(cookies.can_send());
        for errand in [a, b, c] {
            let led = errand.answered(&mut cookies, &denied);
            assert!(matches!(led, Led::Older(r) if r.url == BANK));
            assert!(!cookies.can_send());
        }
        // A newer one that refuses this one name.
        cookies.exchanges = None;
        let a = on(new(&cookies).answered(&mut cookies, &denied));
        assert!(matches!(
            a.answered(&mut cookies, &refused),
            Led::Failed(REFUSED)
        ));
        assert!(cookies.can_send());
        // That one is reached by nobody proves nothing more.
        assert_eq!(cookies.exchanges, None);
        // A long address waits until something short was answered in full.
        let far = format!("{BANK}{}", "x".repeat(5000));
        let first = |cookies: &mut Cookies| {
            cookies.exchanges = None;
            let errand = Errand::new(cookies, Request::by_hand(&far)).unwrap();
            assert_eq!(address(&errand, cookies), BANK);
            errand
        };
        let errand = first(&mut cookies);
        let log = Log::default();
        let task = errand.task(&mut cookies, 9).unwrap();
        let errand = on(errand.answered(&mut cookies, &cobalt(&task, &log)));
        assert_eq!(log.take(), ["HEAD https://bank.example/ []"]);
        assert_eq!(address(&errand, &mut cookies), far);
        let led = first(&mut cookies).answered(&mut cookies, &refused);
        assert!(matches!(led, Led::Failed(TaskError::Unreachable)));
        // An older one never hears of it, in neither way.
        let errand = on(first(&mut cookies).answered(&mut cookies, &denied));
        assert_eq!(address(&errand, &mut cookies), NOBODY);
        let led = errand.answered(&mut cookies, &denied);
        assert!(matches!(led, Led::Failed(REFUSED)));
        assert!(!cookies.can_send());
        // That many are the end for any.
        cookies.exchanges = Some(true);
        let far = format!("{BANK}{}", "x".repeat(17_000));
        let errand = Errand::new(&cookies, Request::by_hand(&far)).unwrap();
        assert!(errand.task(&mut cookies, 9).is_none());
    }
    #[test]
    fn nothing_is_written_before_a_request_was_answered_in_full() {
        let denied = TaskOutcome::Failed(TaskError::Denied);
        let mut reader = Reader::start(Some(b"left by another".to_vec()));
        reader.cookies().set_by_page(BANK, "a=1; Max-Age=99");
        reader.act(|cookies, context| assert_eq!(cookies.keep(context), None));
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 0);
        // What is there goes when it has to, which writes nothing.
        reader.act(Cookies::clear);
        assert_eq!((reader.writes, reader.kept.take()), (0, None));
        reader.cookies().set_by_page(BANK, "a=1; Max-Age=99");
        let mut errand = Errand::new(reader.cookies(), Request::by_hand(BANK)).unwrap();
        for _ in 0..2 {
            errand = match errand.answered(reader.cookies(), &denied) {
                Led::On(errand) => *errand,
                Led::Older(_) => break,
                _ => panic!("it is an older one"),
            };
            reader.act(Cookies::leave);
        }
        assert!(!reader.cookies().can_send());
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 0);

        reader.cookies().exchanges = None;
        send(reader.cookies(), &Log::default(), Request::by_hand(BANK)).unwrap();
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 1);
    }
    #[test]
    fn an_answer_to_what_was_asked_before_the_jar_was_cleared_signs_nobody_in() {
        let log = Log::default();
        let mut reader = Reader::start(None);
        let to = "https://bank.example/sign-in";
        let errand = Errand::new(reader.cookies(), form(BANK, to, "name=ann")).unwrap();
        let task = errand.task(reader.cookies(), 1 << 20).unwrap();
        reader.act(Cookies::clear);
        let led = errand.answered(reader.cookies(), &cobalt(&task, &log));
        assert!(matches!(led, Led::On(_)));
        assert!(reader.cookies().is_empty());
    }

    #[test]
    fn a_jar_that_could_not_be_cleared_on_disk_is_cleared_there_later() {
        let log = Log::default();
        let mut reader = Reader::start(None);
        let to = "https://bank.example/sign-in";
        send(reader.cookies(), &log, form(BANK, to, "name=ann")).unwrap();
        reader.act(Cookies::leave);
        reader.full = true;
        reader.act(Cookies::clear);
        assert!(reader.cookies().is_empty());
        reader.full = false;
        reader.act(Cookies::leave);
        let mut reader = Reader::start(reader.kept.take());
        assert!(reader.cookies().is_empty());
    }

    #[test]
    fn the_jar_is_written_at_most_every_few_seconds_and_never_before_it_was_read() {
        let mut reader = Reader::start(Some(Vec::new()));
        reader.cookies().exchanges = Some(true);
        reader.act(|cookies, context| {
            let start = Instant::now();
            let set = |c: &mut Cookies, n: u32| c.set_by_page(BANK, &format!("a={n}; Max-Age=99"));
            assert_eq!(cookies.keep_at(context, start), None);
            set(cookies, 1);
            assert_eq!(cookies.keep_at(context, start), None);
            set(cookies, 2);
            let soon = start + Duration::from_secs(2);
            let left = cookies.keep_at(context, soon);
            assert_eq!(left, Some(Duration::from_secs(3)));
            assert_eq!(cookies.keep_at(context, start + BETWEEN), None);
            // Nothing new.
            cookies.leave(context);
            // The reader was full.
            cookies.not_kept();
            cookies.leave(context);
        });
        assert_eq!(reader.writes, 3);
        assert_eq!(reader.cookies().of_page(BANK), "a=2");

        let mut early = Cookies {
            exchanges: Some(true),
            ..Cookies::default()
        };
        early.set_by_page(BANK, "a=3");
        early.set_by_page(BANK, "b=3");
        assert!(!early.is_open());
        reader.runner.app_mut().cookies = early;
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 3);
        let kept = reader.kept.clone();
        reader.cookies().opened(kept.as_deref());
        assert_eq!(reader.cookies().of_page(BANK), "a=3; b=3");
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 4);

        // What could not be read is left as it is.
        let mut shut = Cookies {
            exchanges: Some(true),
            ..Cookies::default()
        };
        shut.not_opened();
        shut.set_by_page(BANK, "a=4");
        reader.runner.app_mut().cookies = shut;
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 4);
        assert_eq!(reader.cookies().of_page(BANK), "a=4");
    }
    /// The card may be gone for a moment, and what is kept looks like nothing.
    #[test]
    fn nothing_found_is_no_reason_to_write_nothing_over_what_is_there() {
        for kept in [None, Some(Vec::new())] {
            let mut reader = Reader::start(kept);
            send(reader.cookies(), &Log::default(), Request::by_hand(BANK)).unwrap();
            assert_eq!(reader.cookies().exchanges, Some(true));
            reader.act(|cookies, context| assert_eq!(cookies.keep(context), None));
            // One that is gone before it was there changes nothing either.
            let line = "a=1; Max-Age=0";
            reader.cookies().set_by_page(BANK, line);
            reader.act(Cookies::leave);
            assert_eq!(reader.writes, 0);
            reader.cookies().set_by_page(BANK, "a=1; Max-Age=99");
            reader.act(Cookies::leave);
            assert_eq!(reader.writes, 1);
        }
    }
    #[test]
    fn a_card_that_was_away_at_the_start_keeps_the_cookies_of_all_other_sites() {
        const SHOP: &str = "https://shop.example/";
        let kept = || {
            let mut jar = Jar::new();
            jar.set(BANK, "a=1; Max-Age=99", false);
            jar.set(SHOP, "b=1; Max-Age=99", false);
            Some(jar.write().into_bytes())
        };
        // By an event while Browse is open, and as it is put away.
        let ways: [fn(&mut Cookies, &mut Context); 2] = [
            |cookies, context| assert_eq!(cookies.keep(context), None),
            Cookies::leave,
        ];
        for write in ways {
            let mut reader = Reader::start_with(kept(), true);
            assert!(reader.cookies().is_open() && reader.cookies().is_empty());
            reader.cookies().exchanges = Some(true);
            reader.away = false;
            // Nothing is asked for as long as nothing has to be written.
            reader.act(write);
            assert!(reader.cookies().is_empty());
            reader.cookies().set_by_page(BANK, "a=2; Max-Age=99");
            reader.act(write);
            assert_eq!(reader.writes, 1);
            assert_eq!(reader.cookies().of_page(SHOP), "b=1");
            let mut reader = Reader::start(reader.kept.take());
            assert_eq!(reader.cookies().of_page(BANK), "a=2");
            assert_eq!(reader.cookies().of_page(SHOP), "b=1");
        }

        // While that cannot be read nothing is written, and it is tried again.
        let mut reader = Reader::start_with(kept(), true);
        reader.cookies().exchanges = Some(true);
        reader.away = false;
        reader.broken = true;
        reader.cookies().set_by_page(BANK, "a=2; Max-Age=99");
        reader.act(Cookies::leave);
        reader.act(|cookies, context| {
            let left = cookies.keep(context).expect("not at once");
            assert!(left <= BETWEEN);
        });
        assert_eq!(reader.writes, 0);
        reader.broken = false;
        reader.act(Cookies::leave);
        assert_eq!(reader.writes, 1);
        assert_eq!(reader.cookies().of_page(SHOP), "b=1");

        // What the owner has cleared does not come back in this way.
        let mut reader = Reader::start_with(kept(), true);
        reader.cookies().exchanges = Some(true);
        reader.away = false;
        reader.act(|cookies, context| {
            cookies.set_by_page(BANK, "a=2; Max-Age=99");
            cookies.leave(context);
            cookies.clear(context);
        });
        assert!(reader.cookies().is_empty());
        let mut reader = Reader::start(reader.kept.take());
        assert!(reader.cookies().is_empty());
    }
    #[test]
    fn a_file_that_makes_no_sense_is_an_empty_jar() {
        for kept in [&b""[..], b"\xFF\xFE\0\0", b"cookies 1\n\x1F\x1F\nx", b"{}"] {
            let mut cookies = Cookies::default();
            cookies.opened(Some(kept));
            assert!(cookies.is_open() && cookies.is_empty());
        }
    }

    #[test]
    fn only_what_cobalt_takes_goes_into_a_request() {
        let mut cookies = Cookies::default();
        cookies.opened(None);
        cookies.set_by_page(BANK, "good=1");
        cookies.set_by_page(BANK, "caf\u{E9}=1");
        for n in 0..5 {
            cookies.set_by_page(BANK, &format!("big{n}={}", "x".repeat(3000)));
        }
        let headers = [
            ("Accept", "text/html"),
            ("X-One", "1"),
            ("x-one", "2"),
            ("Host", "evil.example"),
            ("Cookie", "sid=1"),
            ("user-agent", "Another"),
            ("X-Cobalt-Final-URL", "1"),
            ("X-Odd", "\u{E9}"),
        ];
        let headers = headers.map(|h| (h.0.to_string(), h.1.to_string()));
        let request = Request {
            headers: headers.into(),
            ..Request::by_hand("http://bank.example/#part")
        };
        let errand = Errand::new(&cookies, request).unwrap();
        assert_eq!(errand.url(), "https://bank.example/#part");
        let Some(Task::Post { url, body, .. }) = errand.task(&mut cookies, 9) else {
            panic!("no task");
        };
        assert_eq!(url, BANK);
        let asking = Asking::parse(&body).unwrap();
        let line = asking.headers.last().unwrap();
        assert_eq!(line.0, "Cookie");
        let names = line.1.split("; ").map(|c| c.split('=').next().unwrap());
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["good", "caf\u{E9}", "big0", "big1"]
        );
        assert_eq!(
            asking.headers[..2],
            [("Accept", "text/html"), ("X-One", "1, 2")]
        );
        assert_eq!(asking.headers[2], ("User-Agent", crate::agent::AGENT));
        assert_eq!(asking.headers.len(), 4);
        let odd = Request {
            method: "TRACE".into(),
            ..Request::by_hand(BANK)
        };
        let errand = Errand::new(&cookies, odd).unwrap();
        assert!(errand.task(&mut cookies, 9).is_none());
    }
    #[test]
    fn only_the_file_of_a_page_asks_how_it_went_and_only_a_cobalt_that_can_say() {
        let mut cookies = signed_in(&Log::default());
        let mut errand = Errand::new(&cookies, Request::by_hand(BANK)).unwrap();
        let asks = |cookies: &mut Cookies, errand: &Errand| {
            let Some(Task::Post { body, .. }) = errand.task(cookies, 9) else {
                panic!("no task");
            };
            body.contains("\n:way\n")
        };
        cookies.tells_the_way = true;
        assert!(!asks(&mut cookies, &errand));
        errand.goes_now();
        assert!(asks(&mut cookies, &errand));
        cookies.tells_the_way = false;
        assert!(!asks(&mut cookies, &errand));
        // Of an answer that says nothing of it, nothing is made up.
        let plain = format!("\0Cobalt-Exchange 200 {BANK}\n\n").into_bytes();
        assert!(errand.passed(&TaskOutcome::Completed(plain)).is_empty());
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros();
        let timed = |at: u128| {
            let said = format!(":way at={at} asked=0 last=0 speaks=h2 packed=7");
            let whole = format!("\0Cobalt-Exchange 200 {BANK}\n{said}\n\n");
            errand.passed(&TaskOutcome::Completed(whole.into_bytes()))
        };
        let all = timed(at);
        assert!(matches!(&all[0], Passed::Over(speaks) if speaks == "h2"));
        assert!(matches!(all[1], Passed::Asked(_)) && matches!(all[2], Passed::Last(_)));
        assert!(matches!(all[3], Passed::Packed(7)) && all.len() == 4);
        // It cannot have been over a minute before it was handed over.
        assert!(timed(at - 60_000_000).is_empty());
    }
    #[test]
    fn nothing_that_is_printed_says_what_is_in_a_cookie() {
        let mut cookies = signed_in(&Log::default());
        let errand = Errand::new(&cookies, Request::by_hand(BANK)).unwrap();
        let task = errand.task(&mut cookies, 9).unwrap();
        let answer = Answer {
            status: 200,
            url: BANK.into(),
            headers: vec![("Set-Cookie".into(), "sid=42".into())],
            body: b"sid=42".to_vec(),
        };
        let said = format!("{cookies:?} {errand:?} {task:?} {answer:?}");
        assert!(!said.contains("sid") && !said.contains("42"), "{said}");
    }
}
