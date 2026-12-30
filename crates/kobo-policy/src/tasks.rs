//! Running application work off the event loop.
//!
//! An application never spawns its own thread. Threads it owned could outlive
//! the screen, hold the radio open after the reader walked away, or keep the
//! device from suspending, and none of that is visible from the outside. Here
//! every unit of work is registered, counted, cancellable, and reports back
//! exactly once.

use kobo_net::sockets::Greeted;
use kobo_net::{
    Exchange, LineStreamAction, LineStreamOwner, LineStreams, Reply, RequestOptions, Sockets,
    Upload, WriteMethod,
};
use kobo_protocol::packed::unpack;
use kobo_protocol::sockets::{read_said, Said, MAX_SAID, SOCKET_ADDRESS, SOCKET_HEADER};
use kobo_protocol::{
    answer_limit, is_exchange, Credential, CredentialUse, SecretHeader, Task, TaskError, TaskId,
    TaskOutcome, UpdateMethod, BODY_HEADER, EXCHANGE_HEADER, LARGE_ANSWER_HEADER, MAX_PIECE,
    MAX_PIECED_BODY, MAX_TASK_BYTES, MAX_TASK_BYTES_U32, PIECE_HEADER,
};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::Capability;

/// The ceiling on tasks in flight for one application at once.
///
/// Each task is a real thread and a real connection or file handle, and an
/// unbounded queue is an unbounded amount of radio time.
///
/// It was four, which is what every application is still held to that does not
/// ask for more: see [`crate::offers`]. A web page is some seventy files, and
/// with four at once most of the time was spent waiting for the next answer to
/// begin. By a model of 64 saved pages, twelve bring everything in a third
/// less time than four, and sixteen are hardly better than twelve. A task that
/// waits for its answer holds a few pages of memory and no processor time.
pub const MAX_TASKS_IN_FLIGHT: usize = 12;

/// How many of them may be at work with one host, which is what browsers keep
/// to and servers expect. The others wait here for their turn. A host whose
/// requests share one connection has no such limit, because it opens nothing
/// more for them and says itself how many it takes.
const MAX_WITH_ONE_HOST: usize = 6;

/// How many answers past [`MAX_TASK_BYTES`] may be on their way at once. A
/// reader has 500 MB for everything, and a dozen of the longest would be 192.
const MAX_LARGE: usize = 2;

/// Timers have places of their own. They cost next to nothing, and an
/// application that waits for something should not have to stop reading to do
/// it. There is one for each request that waits to be made again, and four for
/// the application.
const MAX_TIMERS: usize = MAX_TASKS_IN_FLIGHT + 4;

/// What is about a connection that stays open, or brings a piece of a body,
/// has places of its own as well. None of it asks a server for an answer, and
/// what waits here for a message has no thread. There may be one request to
/// open and one lot to send for each of six connections, one that listens, and
/// a piece for each of twelve bodies.
const MAX_BESIDE: usize = 32;

/// How far a task lets the rest of the reader go first: see
/// [`kobo_abi::give_way`]. It keeps about a quarter of the processor beside
/// one other thread that wants all of it.
const NICENESS: i32 = 5;

/// The longest any single task may run before it is abandoned.
///
/// A task with no deadline is a task that can hold the radio open until the
/// battery is flat.
pub const TASK_DEADLINE: Duration = Duration::from_secs(30);

/// The longest a sleep task may ask for.
pub const MAX_SLEEP_SECONDS: u32 = 300;

/// Why a task could not even be started.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RejectReason {
    /// Too many tasks are already running.
    AtCapacity,
    /// That identifier is already in use by a task still running.
    DuplicateId,
}

impl RejectReason {
    /// A duplicate is the existing task, not another completion for that ID.
    /// Capacity refusal uses the established wire error until a future
    /// protocol can expose a distinct busy result.
    #[must_use]
    pub const fn outcome(self) -> Option<TaskOutcome> {
        match self {
            Self::AtCapacity => Some(TaskOutcome::Failed(TaskError::Denied)),
            Self::DuplicateId => None,
        }
    }
}

/// One finished task, ready to be reported to the application.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Finished {
    pub task: TaskId,
    pub outcome: TaskOutcome,
    /// Whether it is one of many that say little, as each message over an open
    /// connection is. A runtime that writes down what has finished leaves
    /// these out, or the log would hold nothing else.
    pub is_beside: bool,
}

/// Asks one task to stop, and wakes it if it is waiting to be asked.
///
/// The flag is what every backend looks at between the pieces of its own
/// work, as it always has been. A timer has no pieces, so it waits here: on
/// the clock, or on being asked, whichever comes first. It used to wake
/// twenty times a second, for as long as the timer ran, to look at the flag.
#[derive(Debug, Default)]
struct Cancel {
    asked: AtomicBool,
    lock: Mutex<()>,
    changed: Condvar,
}

impl Cancel {
    fn ask(&self) {
        // Set with the lock held, so it cannot fall between a timer's look
        // at the flag and the start of its wait.
        let _waiting = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.asked.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    fn is_asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    /// Waits for `total`, and says whether the task was asked to stop first.
    ///
    /// Both the deadline and the wait are on the monotonic clock, which on
    /// the reader stands still while the system is suspended. The sleeps
    /// this replaced were on the same one, so a timer still finishes that
    /// much later for a suspend in the middle of it, and is unmoved by the
    /// wall clock being set.
    fn asked_within(&self, total: Duration) -> bool {
        let deadline = Instant::now() + total;
        let mut waiting = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if self.is_asked() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            waiting = self
                .changed
                .wait_timeout(waiting, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

struct Running {
    cancel: Arc<Cancel>,
    handle: Option<thread::JoinHandle<()>>,
    stream: Option<RunningStream>,
    manual_deadline: Option<u64>,
    /// Refused before anything ran: the result is already queued, and the
    /// entry only keeps the identifier and the slot until it is drained.
    settled: bool,
    place: Place,
    /// What it takes a place from while it works.
    share: Option<Share>,
}

/// Among which tasks one is counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Place {
    Work,
    Timer,
    Beside,
}

impl Place {
    const fn most(self) -> usize {
        match self {
            Self::Work => MAX_TASKS_IN_FLIGHT,
            Self::Timer => MAX_TIMERS,
            Self::Beside => MAX_BESIDE,
        }
    }
}

/// What a task says about a connection, or about a body that is being sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Beside {
    Open,
    Say(u32),
    Hear,
    Piece(u32),
}

impl Beside {
    /// `None` for every other task, and for one of these that is not exactly
    /// as it should be. That is refused later on, together with every header
    /// of the runtime's own that nobody knows.
    fn of(work: &Task) -> Option<Self> {
        let Task::Post {
            url,
            body,
            content_type,
            credential: None,
            headers,
            ..
        } = work
        else {
            return None;
        };
        let [header] = headers.as_slice() else {
            return None;
        };
        let number = |text: &str| {
            let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
            text.parse().ok().filter(|_| is_plain)
        };
        if header.name.eq_ignore_ascii_case(PIECE_HEADER) {
            return (url == SOCKET_ADDRESS)
                .then(|| number(&header.value).map(Self::Piece))
                .flatten();
        }
        if !header.name.eq_ignore_ascii_case(SOCKET_HEADER) {
            return None;
        }
        match header.value.as_str() {
            "open" => (content_type == kobo_net::exchanged::REQUEST_TYPE).then_some(Self::Open),
            _ if url != SOCKET_ADDRESS => None,
            "hear" => body.is_empty().then_some(Self::Hear),
            other => number(other.strip_prefix("say ")?).map(Self::Say),
        }
    }
}

/// Whether a task is one of many that say little: see
/// [`Finished::is_beside`].
#[must_use]
pub fn is_beside(work: &Task) -> bool {
    Beside::of(work).is_some()
}

fn place_of(work: &Task) -> Place {
    if matches!(work, Task::Sleep { .. }) {
        Place::Timer
    } else if is_beside(work) {
        Place::Beside
    } else {
        Place::Work
    }
}

impl Running {
    /// Work that is under way, with nothing but its cancel flag yet.
    fn new(cancel: Arc<Cancel>) -> Self {
        Self {
            place: Place::Work,
            share: None,
            cancel,
            handle: None,
            stream: None,
            manual_deadline: None,
            settled: false,
        }
    }
}

struct RunningStream {
    url: String,
    owner: LineStreamOwner,
}

#[derive(Clone, Debug)]
struct SecretStore {
    root: PathBuf,
    app: Option<String>,
}

/// The host-provided network implementation a task's fetch runs through.
///
/// It is a named type because the runtime, its builder and the worker all
/// mention it, and spelling the whole signature in three places invites them
/// to drift apart. The fourth argument is the resolved runtime credential,
/// kept separate so the backend retains its provenance; the fifth is the
/// application's non-secret headers, already checked against the ones the
/// runtime owns. These are the same guarantees `Poster` makes for `Post`.
pub type Fetcher = dyn Fn(
        &str,
        u32,
        u32,
        Option<(&str, &str)>,
        &[(&str, &str)],
        RequestOptions,
        &AtomicBool,
    ) -> Result<Vec<u8>, TaskError>
    + Send
    + Sync;

/// The host-provided implementation a `Post` task runs through.
///
/// The credential is the fourth argument, as a header name and its complete
/// value, and arrives already resolved: the application named a secret and
/// never supplied or observed it. The fifth argument is the non-secret headers
/// the application asked for, already checked against the ones the runtime
/// owns.
pub type Poster = dyn Fn(
        &str,
        &[u8],
        &str,
        Option<(&str, &str)>,
        &[(&str, &str)],
        u32,
        RequestOptions,
        &AtomicBool,
    ) -> Result<Vec<u8>, TaskError>
    + Send
    + Sync;

/// Host backend for explicitly selected PUT/PATCH requests.
pub type Updater = dyn Fn(
        WriteMethod,
        &str,
        &[u8],
        &str,
        Option<(&str, &str)>,
        &[(&str, &str)],
        u32,
        RequestOptions,
        &AtomicBool,
    ) -> Result<Vec<u8>, TaskError>
    + Send
    + Sync;

/// The host-provided implementation of a framed request that has something
/// with it which does not fit in the frame: a body that is not text, one that
/// is still arriving, or what the owner typed for the site.
///
/// The number is the longest answer that is wanted, and the flag refuses a
/// longer one instead of cutting it.
pub type Exchanger =
    dyn Fn(&str, &Exchange<'_>, u32, bool, &AtomicBool) -> Result<Vec<u8>, TaskError> + Send + Sync;

/// The host-provided way to open a connection that stays open.
pub type Greeter =
    dyn Fn(&str, &Exchange<'_>, &AtomicBool) -> Result<Greeted, TaskError> + Send + Sync;

/// Decides whether one named credential may be sent to one URL.
///
/// Secret files alone are not authority: without this second decision an
/// application could name a real key and an attacker-controlled destination.
pub type CredentialAuthorizer = dyn Fn(&Credential, &str, CredentialUse, Option<&str>, Option<&str>, Option<&str>) -> bool
    + Send
    + Sync;

/// Headers an application may not set, because the runtime decides them.
///
/// `Authorization` is here even though a credential may legitimately go there:
/// the runtime puts it on from a named secret, so an application setting it
/// directly is either supplying its own key (which defeats the whole point of
/// never letting an application hold one) or overwriting the runtime's.
const RESERVED_HEADERS: &[&str] = &[
    "authorization",
    "host",
    "content-length",
    "content-type",
    "connection",
    "transfer-encoding",
    "range",
    "accept-encoding",
];

const LINE_STREAM_HEADER: &str = "x-cobalt-line-stream";
const WAIT_HEADER: &str = "x-cobalt-wait-until-cancelled";
const RATE_LIMIT_HEADER: &str = "x-cobalt-rate-limit";
/// Ask for the beginning of a document that is larger than the ceiling.
///
/// A feed is the one document an application reads whole but needs only from
/// the front: it is written newest first, and the reader shows the newest
/// items. Without this, a nine megabyte newsletter feed is refused before the
/// application can cut it, because the transport will not hand back the eighth
/// of it that would have been read. The value is `1`; any other value is a
/// refusal rather than a coerced request.
const PARTIAL_HEADER: &str = "x-cobalt-partial";

/// What a request shares with others, of which only so many go at once.
#[derive(Clone, Eq, PartialEq)]
struct Share {
    host: String,
    port: u16,
    is_large: bool,
}

/// Something that waits until another request has been answered.
struct Queued {
    task: TaskId,
    work: Task,
    fault: Option<TaskError>,
    share: Share,
}

/// Whom a task has to talk to, and whether it may bring much.
fn share_of(work: &Task) -> Option<Share> {
    // One that cannot be read is refused where it is used.
    let address = kobo_net::parse(work.url()?).ok()?;
    let most = match work {
        Task::Fetch { max_bytes, .. } | Task::Post { max_bytes, .. } => *max_bytes,
        _ => 0,
    };
    Some(Share {
        host: address.host.to_ascii_lowercase(),
        port: address.port,
        is_large: most.min(work.answer_limit()) > MAX_TASK_BYTES_U32,
    })
}

/// Whether work that failed may be sent once more without asking anybody.
///
/// A lost answer does not say that the request was lost, so what changes
/// something at the other end goes out once. An update is such a request. A
/// framed one says its method in its body: it may repeat when that method
/// may, and a frame that cannot be read is not repeated either, since it is
/// refused the same way each time.
#[must_use]
pub fn may_repeat(work: &Task) -> bool {
    match work {
        Task::Update { .. } => false,
        Task::Post { headers, body, .. } if is_exchange(headers) => {
            // A body that was sent in pieces is not here to be sent again.
            let is_whole = own_headers(headers)
                .is_ok_and(|own| !matches!(own.controls.body, Some(Coming::Pieces(_))));
            is_whole && Exchange::parse(body).is_some_and(|exchange| exchange.asking.verb.repeats())
        }
        Task::Post { .. } if is_beside(work) => false,
        _ => true,
    }
}

/// Whether an application may set this header itself.
#[must_use]
pub fn header_is_the_applications_to_set(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.starts_with("x-cobalt-") && !RESERVED_HEADERS.contains(&name.as_str())
}

/// Turns a named credential into the header it will be sent as.
///
/// The one place that has both the naming convention and the value, so nothing
/// downstream has to know that Bearer is spelled differently from an API key
/// or that Basic is encoded at all. Shared by fetch and post: a catalogue
/// behind a subscription is reached with a GET, and a credential that only
/// worked on a POST would mean recognising a gated feed and never opening it.
fn resolved_credential(
    wanted: Option<&kobo_protocol::Credential>,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
    credentials: Option<&CredentialAuthorizer>,
    secrets: Option<&SecretStore>,
) -> Result<Option<(String, String)>, TaskError> {
    let Some(wanted) = wanted else {
        return Ok(None);
    };
    let bound = bound_secret(secrets, &wanted.secret)?;
    let server = bound.as_ref().map(|record| record.server.as_str());
    if let Some(server) = server {
        let app = secrets
            .and_then(|store| store.app.as_deref())
            .ok_or(TaskError::Denied)?;
        if !crate::credentials::allowed_request_with_server(
            app,
            wanted,
            url,
            usage,
            body,
            content_type,
            Some(server),
        ) {
            return Err(TaskError::Denied);
        }
    }
    if credentials.is_none_or(|allows| !allows(wanted, url, usage, body, content_type, server)) {
        return Err(TaskError::Denied);
    }
    // Not `Denied`. The application asked for a key it is allowed to ask for,
    // by the name the runtime publishes, and the check above already said so.
    // What is missing is the key itself, which is the reader owner's to
    // install.
    let Some(value) = bound
        .map(|record| record.value)
        .or_else(|| scoped_secret(secrets, &wanted.secret))
    else {
        return Err(TaskError::NoCredential);
    };
    Ok(Some((
        wanted.header_name().to_owned(),
        match wanted.header {
            SecretHeader::Bearer => format!("Bearer {value}"),
            SecretHeader::Named(_) => value,
            // Encoded here rather than by the application, which is the whole
            // point: an application asking for a gated feed never holds the
            // address or the password that make up the pair.
            SecretHeader::Basic => format!("Basic {}", base64(value.as_bytes())),
        },
    )))
}

fn credential_is_authorized(
    wanted: Option<&Credential>,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
    credentials: Option<&CredentialAuthorizer>,
) -> Result<(), TaskError> {
    let Some(wanted) = wanted else {
        return Err(TaskError::Denied);
    };
    if credentials.is_some_and(|allows| allows(wanted, url, usage, body, content_type, None)) {
        Ok(())
    } else {
        Err(TaskError::Denied)
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one runtime control that an application asks for by itself"
)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Controls {
    report_address: bool,
    stream: Option<LineStreamAction>,
    wait_until_cancelled: bool,
    report_rate_limit: bool,
    large_answer: bool,
    exchange: bool,
    partial: bool,
    body: Option<Coming>,
}

/// How the body of a framed request comes that is not the text behind it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Coming {
    Packed,
    Pieces(u32),
}

struct PreparedHeaders<'a> {
    forwarded: Vec<(&'a str, &'a str)>,
    controls: Controls,
}

/// Checks a task's headers, separates runtime controls, and hands only ordinary
/// non-secret pairs to the network backend.
///
/// Shared by `Fetch` and `Post` rather than duplicated, because the two
/// checks have to keep agreeing: `Range` is reserved for exactly the reason
/// `Authorization` is, and a fork here is how one of them would quietly stop
/// enforcing it.
fn own_headers(headers: &[kobo_protocol::Header]) -> Result<PreparedHeaders<'_>, TaskError> {
    let mut controls = Controls::default();
    let mut forwarded = Vec::with_capacity(headers.len());
    for header in headers {
        let name = header.name.to_ascii_lowercase();
        match name.as_str() {
            LINE_STREAM_HEADER => {
                if controls.stream.is_some() {
                    return Err(TaskError::Denied);
                }
                controls.stream = Some(match header.value.as_str() {
                    "open" => LineStreamAction::Open,
                    "next" => LineStreamAction::Next,
                    "close" => LineStreamAction::Close,
                    _ => return Err(TaskError::Denied),
                });
            }
            WAIT_HEADER => {
                if controls.wait_until_cancelled || header.value != "1" {
                    return Err(TaskError::Denied);
                }
                controls.wait_until_cancelled = true;
            }
            "x-cobalt-final-url" => {
                if controls.report_address || header.value != "1" {
                    return Err(TaskError::Denied);
                }
                controls.report_address = true;
            }
            RATE_LIMIT_HEADER => {
                if controls.report_rate_limit || header.value != "1" {
                    return Err(TaskError::Denied);
                }
                controls.report_rate_limit = true;
            }
            PARTIAL_HEADER => {
                if controls.partial || header.value != "1" {
                    return Err(TaskError::Denied);
                }
                controls.partial = true;
            }
            LARGE_ANSWER_HEADER => {
                if controls.large_answer || header.value != "1" {
                    return Err(TaskError::Denied);
                }
                controls.large_answer = true;
            }
            EXCHANGE_HEADER => {
                if controls.exchange || header.value != "framed" {
                    return Err(TaskError::Denied);
                }
                controls.exchange = true;
            }
            BODY_HEADER => {
                let coming = match header.value.as_str() {
                    "packed" => Coming::Packed,
                    length => Coming::Pieces(
                        length
                            .parse()
                            .ok()
                            .filter(|length| (1..=MAX_PIECED_BODY).contains(length))
                            .ok_or(TaskError::Denied)?,
                    ),
                };
                if controls.body.replace(coming).is_some() {
                    return Err(TaskError::Denied);
                }
            }
            _ if name.starts_with("x-cobalt-")
                || !header_is_the_applications_to_set(&header.name) =>
            {
                return Err(TaskError::Denied);
            }
            _ => forwarded.push((header.name.as_str(), header.value.as_str())),
        }
    }
    Ok(PreparedHeaders {
        forwarded,
        controls,
    })
}

fn line_stream_url(work: &Task) -> Option<String> {
    let Task::Fetch { url, headers, .. } = work else {
        return None;
    };
    headers
        .iter()
        .any(|header| {
            header.name.eq_ignore_ascii_case(LINE_STREAM_HEADER)
                && matches!(header.value.as_str(), "open" | "next")
        })
        .then(|| url.clone())
}

/// Told, from the finishing task's own thread, that a result is now waiting.
///
/// It carries nothing. The runtime still calls [`TaskRunner::drain`] for the
/// outcome, so this can never become a second, divergent delivery path.
pub type Wake = dyn Fn() + Send + Sync;

/// The longest a stored secret may be.
///
/// Every credential these applications use is far shorter. A ceiling means a
/// file that is not a secret at all (a log somebody dropped in the directory,
/// a truncated download) is refused rather than sent to a server.
pub const MAX_SECRET_BYTES: usize = 4096;

/// Runs application tasks under policy.
pub struct TaskRunner {
    pdf_roots: Vec<PathBuf>,
    /// The directory a `ReadFile` task is confined to. Every path is resolved
    /// against this and anything that escapes it is refused.
    root: PathBuf,
    granted: Vec<Capability>,
    running: HashMap<TaskId, Running>,
    /// Among `running` too, so that they hold their place and identifier.
    queued: VecDeque<Queued>,
    /// Whether requests to a host and port share one connection.
    shares: fn(&str, u16) -> bool,
    sender: Sender<Finished>,
    receiver: Receiver<Finished>,
    fetch: Option<Arc<Fetcher>>,
    post: Option<Arc<Poster>>,
    updates: Option<Arc<Updater>>,
    line_streams: Option<Arc<LineStreams>>,
    exchanges: Option<Arc<Exchanger>>,
    greet: Option<Arc<Greeter>>,
    sockets: Sockets,
    /// Whether another application is in front.
    is_away: bool,
    /// The task that waits for something to be heard, if one does.
    hearing: Option<TaskId>,
    /// The bodies that arrive in pieces, by the task that sends each.
    uploads: HashMap<TaskId, Arc<Upload>>,
    /// Whether this application may send what its owner has typed for a site.
    may_sign_in: bool,
    /// Where named secrets are read from, if anywhere.
    secrets: Option<SecretStore>,
    /// Which secret and destination pairs this application is trusted to use.
    credentials: Option<Arc<CredentialAuthorizer>>,
    /// Called once, from the task's own thread, the moment a result is ready.
    ///
    /// A runtime that only looks for results when something else happens keeps
    /// an answer sitting in the channel until the next touch, which reads as a
    /// hung application. This exists so the runtime can be woken instead of
    /// polled: a device that idles at zero power must not spin a loop to
    /// discover work it could have been told about.
    wake: Option<Arc<Wake>>,
    manual_clock: Option<Arc<crate::clock::ManualClock>>,
    paused: bool,
}

impl std::fmt::Debug for TaskRunner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskRunner")
            .field("root", &self.root)
            .field("granted", &self.granted)
            .field("running", &self.running.len())
            .field("networked", &self.fetch.is_some())
            // Deliberately whether, not where and never what. This type ends
            // up in error messages and traces.
            .field("posts", &self.post.is_some())
            .field("updates", &self.updates.is_some())
            .field("line_streams", &self.line_streams.is_some())
            .field("secrets", &self.secrets.is_some())
            .field("credential_policy", &self.credentials.is_some())
            .finish_non_exhaustive()
    }
}

fn required_capability(work: &Task) -> Option<Capability> {
    match work {
        Task::Fetch { .. } | Task::Post { .. } | Task::Update { .. } => Some(Capability::Network),
        Task::PdfPage { shelf: false, .. } | Task::PdfRegion { shelf: false, .. } => {
            Some(Capability::Library)
        }
        Task::PdfPage { shelf: true, .. }
        | Task::PdfRegion { shelf: true, .. }
        | Task::ReadFile { .. }
        | Task::Sleep { .. } => None,
    }
}

impl TaskRunner {
    /// A runner with no network at all.
    ///
    /// This is what the simulator uses. A fetch is refused rather than faked,
    /// because an application that only ever sees invented responses is an
    /// application whose error handling has never run.
    #[must_use]
    pub fn simulated(root: impl Into<PathBuf>) -> Self {
        let (sender, receiver) = channel();
        Self {
            root: root.into(),
            pdf_roots: Vec::new(),
            granted: Vec::new(),
            running: HashMap::new(),
            queued: VecDeque::new(),
            shares: kobo_net::is_shared,
            sender,
            receiver,
            fetch: None,
            post: None,
            updates: None,
            line_streams: None,
            exchanges: None,
            greet: None,
            sockets: Sockets::default(),
            is_away: false,
            hearing: None,
            uploads: HashMap::new(),
            may_sign_in: false,
            secrets: None,
            credentials: None,
            wake: None,
            manual_clock: None,
            paused: false,
        }
    }

    /// Runs sleep tasks on an explicitly advanced clock. Network deadlines
    /// remain real transport deadlines. Call drain after advancing the clock.
    #[must_use]
    pub fn with_manual_clock(mut self, clock: Arc<crate::clock::ManualClock>) -> Self {
        self.manual_clock = Some(clock);
        self
    }

    /// Restrict PDF requests to the same roots used by the library listing.
    #[must_use]
    pub fn with_pdf_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.pdf_roots = roots;
        self
    }

    /// Grants capabilities. Anything not granted is refused at submission.
    #[must_use]
    pub fn with_capabilities(mut self, granted: impl IntoIterator<Item = Capability>) -> Self {
        self.granted = granted.into_iter().collect();
        self
    }

    /// Supplies the network backend used by `Fetch`.
    #[must_use]
    pub fn with_fetch(mut self, fetch: Arc<Fetcher>) -> Self {
        self.fetch = Some(fetch);
        self
    }

    /// Supplies the network backend used by `Post`.
    #[must_use]
    pub fn with_post(mut self, post: Arc<Poster>) -> Self {
        self.post = Some(post);
        self
    }

    /// Supplies the backend for PUT/PATCH. POST grants and backends remain
    /// separate; this alone does not authorize any credential or network use.
    #[must_use]
    pub fn with_updates(mut self, updates: Arc<Updater>) -> Self {
        self.updates = Some(updates);
        self
    }

    /// Supplies the per-application retained line-stream backend.
    #[must_use]
    pub fn with_line_streams(mut self, streams: Arc<LineStreams>) -> Self {
        self.line_streams = Some(streams);
        self
    }

    /// Supplies the backend for framed requests with a body that is not text,
    /// or that say who the owner is.
    #[must_use]
    pub fn with_exchanges(mut self, exchanges: Arc<Exchanger>) -> Self {
        self.exchanges = Some(exchanges);
        self
    }

    /// Supplies the way to open connections that stay open.
    #[must_use]
    pub fn with_sockets(mut self, greet: Arc<Greeter>) -> Self {
        self.greet = Some(greet);
        self
    }

    /// Says that this application is `name`, which decides whether it may send
    /// a name and a password that its owner has typed into it.
    ///
    /// Only the browser may. A site that asks for them this way asks whoever
    /// opened it, so there is nothing that an owner could have installed
    /// beforehand, and every other application is written for services it
    /// knows and names a secret for them.
    #[must_use]
    pub fn for_app(mut self, name: &str) -> Self {
        self.may_sign_in = name == kobo_protocol::WEB_BROWSER;
        self
    }

    /// Supplies the directory named secrets are read from.
    ///
    /// A runner without one refuses every task that names a secret, which is
    /// why the simulator can run a networked application without ever holding
    /// a credential.
    #[must_use]
    pub fn with_secrets(mut self, directory: impl Into<PathBuf>) -> Self {
        self.secrets = Some(SecretStore {
            root: directory.into(),
            app: None,
        });
        self
    }

    /// Supplies app-scoped secrets plus the owner-managed global fallback.
    ///
    /// Lookup first tries `apps/{verified-app}/{name}`, then the legacy/global
    /// `{name}` file. This preserves CLI-installed owner credentials while an
    /// app-entered value can affect only the verified caller.
    #[must_use]
    pub fn with_app_secrets(
        mut self,
        directory: impl Into<PathBuf>,
        verified_app: impl Into<String>,
    ) -> Self {
        self.secrets = Some(SecretStore {
            root: directory.into(),
            app: Some(verified_app.into()),
        });
        self
    }

    /// Supplies the application-specific credential destination policy.
    ///
    /// A runner without one may still perform unauthenticated requests, but
    /// refuses every request naming a secret.
    #[must_use]
    pub fn with_credential_policy(mut self, policy: Arc<CredentialAuthorizer>) -> Self {
        self.credentials = Some(policy);
        self
    }

    /// Supplies the callback that tells the runtime a result is ready.
    ///
    /// Without one the runtime learns about a finished task only when it next
    /// looks, which is what made a reply that had already arrived appear not to
    /// have arrived at all.
    #[must_use]
    pub fn with_wake(mut self, wake: Arc<Wake>) -> Self {
        self.wake = Some(wake);
        self
    }

    /// How much is being worked on. What only waits for a message to arrive
    /// is not work, and nothing should be put off for it.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.count(Place::Work) + self.count(Place::Timer)
    }

    fn count(&self, place: Place) -> usize {
        self.running.values().filter(|r| r.place == place).count()
    }

    fn grants(&self, capability: Capability) -> bool {
        self.granted.contains(&capability)
    }

    /// Starts a task, or refuses it.
    ///
    /// A refusal that the application caused, such as asking for a capability
    /// it does not hold, is delivered as a normal outcome rather than an error,
    /// so an application always hears back about work it submitted.
    ///
    /// # Errors
    ///
    /// Returns the reason when the task could not be admitted at all.
    pub fn submit(&mut self, task: TaskId, work: Task) -> Result<(), RejectReason> {
        self.submit_with_fault(task, work, None)
    }

    /// Host-only failure injection through normal admission, request validation,
    /// credential authorization and result delivery. It cannot grant access or
    /// fabricate successful data. Local reads and sleeps ignore network faults.
    /// `NoCredential` models an unavailable secret store; other errors replace
    /// transport only after the request passes its ordinary gates. `Denied`
    /// withdraws the network grant before credential lookup. Stream close
    /// remains local cleanup and works while offline.
    ///
    /// # Errors
    /// Returns duplicate-ID or capacity refusal exactly as `submit` does.
    pub fn submit_with_fault(
        &mut self,
        task: TaskId,
        work: Task,
        fault: Option<TaskError>,
    ) -> Result<(), RejectReason> {
        if self.running.contains_key(&task) {
            return Err(RejectReason::DuplicateId);
        }
        let place = place_of(&work);
        if self.count(place) >= place.most() {
            return Err(RejectReason::AtCapacity);
        }

        if required_capability(&work)
            .is_some_and(|cap| !self.grants(cap) || fault == Some(TaskError::Denied))
        {
            self.settle(task, place, TaskOutcome::Failed(TaskError::Denied));
            return Ok(());
        }

        // Before anybody asks whether this is paused: that is when an
        // application has to be able to hear that its connections are closed.
        if let Some(beside) = Beside::of(&work) {
            return self.submit_beside(task, work, beside, fault);
        }

        if self.paused {
            self.settle(task, place, TaskOutcome::Cancelled);
            return Ok(());
        }

        if let (Some(clock), Task::Sleep { seconds }) = (&self.manual_clock, &work) {
            use crate::clock::Clock;
            let now = clock.now().map_err(|_| RejectReason::AtCapacity)?;
            let deadline = now
                .monotonic_millis
                .checked_add(u64::from((*seconds).min(MAX_SLEEP_SECONDS)) * 1000)
                .ok_or(RejectReason::AtCapacity)?;
            self.running.insert(
                task,
                Running {
                    manual_deadline: Some(deadline),
                    place,
                    ..Running::new(Arc::default())
                },
            );
            return Ok(());
        }

        if let Some(length) = awaited(&work) {
            self.uploads.insert(task, Upload::new(length));
        }
        if let Some(share) = share_of(&work) {
            if !self.has_room(&share) {
                self.running.insert(task, Running::new(Arc::default()));
                self.queued.push_back(Queued {
                    task,
                    work,
                    fault,
                    share,
                });
                return Ok(());
            }
        }
        self.start(task, work, fault)
    }

    /// Takes on what is about a connection, or brings a piece of a body.
    fn submit_beside(
        &mut self,
        task: TaskId,
        work: Task,
        beside: Beside,
        fault: Option<TaskError>,
    ) -> Result<(), RejectReason> {
        // Without a network no connection stays open.
        if fault.is_some_and(|fault| fault != TaskError::NoCredential) {
            self.sockets.close_all();
        }
        let body = match &work {
            Task::Post { body, .. } => body.as_str(),
            _ => "",
        };
        match beside {
            Beside::Open => return self.open(task, work, fault),
            Beside::Hear => {
                let reply = self.park(task);
                self.hearing = Some(task);
                self.sockets.hear(reply);
            }
            Beside::Say(socket) => {
                let messages = read_said(body).filter(|messages| {
                    !messages.is_empty()
                        && messages.iter().all(Said::is_allowed)
                        && messages.iter().map(Said::len).sum::<usize>() <= MAX_SAID
                });
                let reply = self.park(task);
                match messages {
                    Some(messages) => self.sockets.say(socket, messages, reply),
                    None => reply.give(Err(TaskError::Denied)),
                }
            }
            Beside::Piece(sender) => {
                let piece = unpack(body).filter(|piece| piece.len() <= MAX_PIECE);
                let reply = self.park(task);
                match (piece, self.uploads.get(&TaskId(sender))) {
                    (None, _) => reply.give(Err(TaskError::Denied)),
                    (_, None) => reply.give(Err(TaskError::NotFound)),
                    (Some(piece), Some(upload)) => upload.bring(piece, reply),
                }
            }
        }
        Ok(())
    }

    /// Gives a task no thread, only a way to be answered.
    fn park(&mut self, task: TaskId) -> Reply {
        let cancel = Arc::<Cancel>::default();
        self.running.insert(
            task,
            Running {
                place: Place::Beside,
                ..Running::new(Arc::clone(&cancel))
            },
        );
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        Reply::new(move |answer| {
            let outcome = match answer {
                // What has been heard is told, even to somebody who has
                // stopped listening: nobody else will hear it.
                Ok(bytes) => TaskOutcome::Completed(bytes),
                Err(_) if cancel.is_asked() => TaskOutcome::Cancelled,
                Err(error) => TaskOutcome::Failed(error),
            };
            let _ = sender.send(Finished {
                task,
                outcome,
                is_beside: true,
            });
            if let Some(wake) = wake {
                wake();
            }
        })
    }

    /// Opens a connection in a thread, which ends when the server has
    /// answered.
    fn open(
        &mut self,
        task: TaskId,
        work: Task,
        fault: Option<TaskError>,
    ) -> Result<(), RejectReason> {
        let refused = |error| Err(TaskOutcome::Failed(error));
        let ready = match (&self.greet, &work) {
            _ if self.paused || self.is_away => Err(TaskOutcome::Cancelled),
            (Some(greet), Task::Post { body, .. }) if self.may_open(body) => match fault {
                Some(error) if error != TaskError::NoCredential => refused(error),
                _ => self
                    .sockets
                    .place(task.0)
                    .map(|place| (Arc::clone(greet), place))
                    .or_else(refused),
            },
            _ => refused(TaskError::Denied),
        };
        let (greet, place) = match ready {
            Ok(ready) => ready,
            Err(outcome) => {
                self.settle(task, Place::Beside, outcome);
                return Ok(());
            }
        };
        let cancel = Arc::<Cancel>::default();
        let flag = Arc::clone(&cancel);
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        let handle = thread::Builder::new()
            .name(format!("kobo-task-{}", task.0))
            .spawn(move || {
                kobo_abi::give_way(NICENESS);
                let greeted = match &work {
                    Task::Post { url, body, .. } => Exchange::parse(body)
                        .ok_or(TaskError::Denied)
                        .and_then(|exchange| greet(url, &exchange, &flag.asked)),
                    _ => Err(TaskError::Denied),
                };
                let (outcome, open) = match greeted {
                    _ if flag.is_asked() => (TaskOutcome::Cancelled, None),
                    Ok(greeted) => (TaskOutcome::Completed(greeted.answer), greeted.open),
                    Err(error) => (TaskOutcome::Failed(error), None),
                };
                let _ = sender.send(Finished {
                    task,
                    outcome,
                    is_beside: true,
                });
                if let Some(wake) = wake {
                    wake();
                }
                // Only now, so that the application hears that it is open
                // before it hears anything else of it.
                if let Some(open) = open {
                    place.keep(open);
                }
            })
            .map_err(|_| RejectReason::AtCapacity)?;
        self.running.insert(
            task,
            Running {
                handle: Some(handle),
                place: Place::Beside,
                ..Running::new(cancel)
            },
        );
        Ok(())
    }

    fn may_open(&self, body: &str) -> bool {
        Exchange::parse(body)
            .is_some_and(|exchange| is_allowed(&exchange) && self.may_say_who(&exchange))
    }

    fn may_say_who(&self, exchange: &Exchange<'_>) -> bool {
        self.may_sign_in || !exchange.signs_in()
    }

    /// Whether another task like this may be at work.
    fn has_room(&self, share: &Share) -> bool {
        let shares = || self.running.values().filter_map(|r| r.share.as_ref());
        let there = shares().filter(|s| s.host == share.host && s.port == share.port);
        (there.count() < MAX_WITH_ONE_HOST || (self.shares)(&share.host, share.port))
            && (!share.is_large || shares().filter(|s| s.is_large).count() < MAX_LARGE)
    }

    /// Starts what has waited longest for a host that has room now.
    fn start_queued(&mut self) {
        while let Some(at) = self.queued.iter().position(|q| self.has_room(&q.share)) {
            let Some(next) = self.queued.remove(at) else {
                return;
            };
            if self.start(next.task, next.work, next.fault).is_err() {
                // It had been taken on, so it has to hear how it ended.
                let outcome = TaskOutcome::Failed(TaskError::Unreachable);
                self.settle(next.task, Place::Work, outcome);
            }
        }
    }

    /// Gives a task that has been let in its thread.
    fn start(
        &mut self,
        task: TaskId,
        work: Task,
        fault: Option<TaskError>,
    ) -> Result<(), RejectReason> {
        let place = place_of(&work);
        let share = share_of(&work);
        let gives_way = share.is_some();
        let cancel = Arc::<Cancel>::default();
        let stream = line_stream_url(&work).map(|url| RunningStream {
            url,
            owner: LineStreamOwner::default(),
        });
        let stream_owner = stream.as_ref().map(|stream| stream.owner.clone());
        let sender = self.sender.clone();
        let root = self.root.clone();
        let pdf_roots = if matches!(work, Task::PdfPage { .. } | Task::PdfRegion { .. }) {
            self.pdf_roots.clone()
        } else {
            Vec::new()
        };
        let fetch = self.fetch.clone();
        let post = self.post.clone();
        let updates = self.updates.clone();
        let exchanges = self.exchanges.clone();
        let may_sign_in = self.may_sign_in;
        let upload = self.uploads.get(&task).cloned();
        let line_streams = self.line_streams.clone();
        let secrets = self.secrets.clone();
        let credentials = self.credentials.clone();
        let flag = Arc::clone(&cancel);
        let wake = self.wake.clone();
        let handle = thread::Builder::new()
            .name(format!("kobo-task-{}", task.0))
            .spawn(move || {
                if gives_way {
                    kobo_abi::give_way(NICENESS);
                }
                let outcome = if matches!(work, Task::PdfPage { .. } | Task::PdfRegion { .. }) {
                    crate::pdf::render(&work, &root, &pdf_roots, &flag.asked)
                } else {
                    run(
                        &work,
                        &root,
                        Backends {
                            fetch: fetch.as_deref(),
                            post: post.as_deref(),
                            updates: updates.as_deref(),
                            exchanges: exchanges.as_deref(),
                            may_sign_in,
                            upload: upload.as_deref(),
                            line_streams: line_streams.as_deref(),
                            secrets: if fault == Some(TaskError::NoCredential) {
                                None
                            } else {
                                secrets.as_ref()
                            },
                            credentials: credentials.as_deref(),
                            network_failure: fault
                                .filter(|error| *error != TaskError::NoCredential),
                        },
                        &flag,
                        stream_owner.as_ref(),
                    )
                };
                // Whoever brings another piece hears that none is wanted.
                if let Some(upload) = upload {
                    upload.end();
                }
                let outcome = if flag.is_asked() {
                    TaskOutcome::Cancelled
                } else {
                    outcome
                };
                let _ = sender.send(Finished {
                    task,
                    outcome,
                    is_beside: false,
                });
                // After the result is in the channel, never before, so the
                // woken runtime always finds something to drain.
                if let Some(wake) = wake {
                    wake();
                }
            })
            .map_err(|_| RejectReason::AtCapacity)?;
        self.running.insert(
            task,
            Running {
                handle: Some(handle),
                stream,
                place,
                share,
                ..Running::new(cancel)
            },
        );
        Ok(())
    }

    /// Ends a task that no thread works on.
    fn settle(&mut self, task: TaskId, place: Place, outcome: TaskOutcome) {
        self.end_upload(task);
        // Keep the ID and capacity slot until the queued result is drained,
        // just like a worker that has already completed.
        self.running.insert(
            task,
            Running {
                settled: true,
                place,
                ..Running::new(Arc::default())
            },
        );
        let _ = self.sender.send(Finished {
            task,
            outcome,
            is_beside: place == Place::Beside,
        });
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    fn end_upload(&mut self, task: TaskId) {
        if let Some(upload) = self.uploads.remove(&task) {
            upload.end();
        }
    }

    /// Ends every connection that stays open, while everything else goes on.
    /// The application hears of each. For when Wi-Fi goes.
    pub fn close_sockets(&self) {
        self.sockets.close_all();
    }

    /// Says whether another application is in front now.
    ///
    /// One that is put away keeps its other work, but no connection: nobody
    /// sees what would arrive, and each message would wake the radio and the
    /// processor. It opens none until it is back either, for a page that has
    /// lost its connection often asks for another one at once.
    pub fn put_away(&mut self, is_away: bool) {
        self.is_away = is_away;
        if is_away {
            self.close_sockets();
        }
    }

    /// Asks a task to stop.
    ///
    /// The task still reports back, so an application never has to guess
    /// whether a cancellation took effect.
    pub fn cancel(&mut self, task: TaskId) {
        if let Some(at) = self.queued.iter().position(|queued| queued.task == task) {
            self.queued.remove(at);
            self.settle(task, Place::Work, TaskOutcome::Cancelled);
            return;
        }
        if let Some(running) = self.running.get(&task) {
            running.cancel.ask();
            if let (Some(streams), Some(stream)) =
                (self.line_streams.as_deref(), running.stream.as_ref())
            {
                streams.close_owned(&stream.url, &stream.owner);
            }
            if self.hearing == Some(task) {
                self.sockets.hush();
            }
        }
    }

    /// Cancels all current tasks while retaining their normal exactly-once
    /// result delivery. Unlike shutdown, the application stays connected.
    pub fn cancel_all(&mut self) {
        // First, so that whoever still listens is told.
        self.sockets.close_all();
        let tasks = self.running.keys().copied().collect::<Vec<_>>();
        for task in tasks {
            self.cancel(task);
        }
    }

    /// Stop current work and refuse new work until explicitly resumed.
    /// Cancelled work keeps its normal single result; resume never replays it.
    pub fn pause(&mut self) {
        if !std::mem::replace(&mut self.paused, true) {
            self.cancel_all();
        }
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Whether the runner is paused with nothing left that could still do
    /// anything, which is what a reader waits for before it sleeps.
    ///
    /// Work refused while paused does not count. It never ran and its result
    /// is already queued; the entry only keeps its identifier until the next
    /// drain. An application that starts a timer again each time its last one
    /// is cancelled, as a screen that scans on a clock does, would otherwise
    /// always have one such entry waiting, and the reader never slept: the
    /// power button seemed to do nothing for as long as that screen was up.
    #[must_use]
    pub fn is_quiescent(&self) -> bool {
        self.paused && self.running.values().all(|running| running.settled)
    }

    /// Collects any tasks that have finished, without blocking.
    pub fn drain(&mut self) -> Vec<Finished> {
        self.queue_manual_timers();
        let mut finished = Vec::new();
        while let Ok(item) = self.receiver.try_recv() {
            self.reap(item.task);
            finished.push(item);
        }
        finished
    }

    /// Waits up to `timeout` for one task to finish.
    #[must_use]
    pub fn wait(&mut self, timeout: Duration) -> Option<Finished> {
        self.queue_manual_timers();
        match self.receiver.recv_timeout(timeout) {
            Ok(item) => {
                self.reap(item.task);
                Some(item)
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }

    fn queue_manual_timers(&mut self) {
        use crate::clock::Clock;
        let Some(now) = self
            .manual_clock
            .as_ref()
            .and_then(|clock| clock.now().ok())
        else {
            return;
        };
        let mut due = self
            .running
            .iter()
            .filter_map(|(task, running)| {
                let deadline = running.manual_deadline?;
                let cancelled = running.cancel.is_asked();
                (cancelled || deadline <= now.monotonic_millis)
                    .then_some((deadline, task.0, cancelled))
            })
            .collect::<Vec<_>>();
        due.sort_unstable();
        for (_, id, cancelled) in due {
            let task = TaskId(id);
            // Clear before queueing, so successive drains cannot duplicate it.
            if let Some(running) = self.running.get_mut(&task) {
                running.manual_deadline = None;
            }
            let _ = self.sender.send(Finished {
                task,
                outcome: if cancelled {
                    TaskOutcome::Cancelled
                } else {
                    TaskOutcome::Completed(Vec::new())
                },
                is_beside: false,
            });
        }
    }

    fn reap(&mut self, task: TaskId) {
        self.end_upload(task);
        self.hearing = self.hearing.filter(|hearing| *hearing != task);
        if let Some(mut running) = self.running.remove(&task) {
            if let Some(handle) = running.handle.take() {
                let _ = handle.join();
            }
        }
        self.start_queued();
    }

    /// Cancels everything and waits for it to stop.
    ///
    /// Called when an application exits. Without this a task outliving its
    /// application would keep the radio or the file handle it was using, with
    /// nothing left to report to.
    pub fn shutdown(&mut self) {
        self.queued.clear();
        self.sockets.close_all();
        for running in self.running.values() {
            running.cancel.ask();
        }
        let tasks = self.running.keys().copied().collect::<Vec<_>>();
        for task in tasks {
            self.reap(task);
        }
        while self.receiver.try_recv().is_ok() {}
        if let Some(streams) = &self.line_streams {
            streams.close_all();
        }
    }
}

impl Drop for TaskRunner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// What the host lets a task reach.
#[derive(Clone, Copy)]
struct Backends<'a> {
    fetch: Option<&'a Fetcher>,
    post: Option<&'a Poster>,
    updates: Option<&'a Updater>,
    exchanges: Option<&'a Exchanger>,
    may_sign_in: bool,
    /// Where the body comes from that this task waits for.
    upload: Option<&'a Upload>,
    line_streams: Option<&'a LineStreams>,
    secrets: Option<&'a SecretStore>,
    credentials: Option<&'a CredentialAuthorizer>,
    network_failure: Option<TaskError>,
}

fn bound_secret(
    store: Option<&SecretStore>,
    name: &str,
) -> Result<Option<crate::credentials::servers::Record>, TaskError> {
    let Some(store) = store else {
        return Ok(None);
    };
    let Some(app) = store.app.as_deref() else {
        return Ok(None);
    };
    if !crate::credentials::servers::may_set(app, name) {
        return Ok(None);
    }
    let path =
        crate::credentials::servers::path(&store.root, app, name).ok_or(TaskError::Denied)?;
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(TaskError::Denied),
        Ok(_) => {}
    }
    let bytes = read_secret_value(&store.root, &path, false).ok_or(TaskError::Denied)?;
    crate::credentials::servers::decode(&bytes)
        .map(Some)
        .ok_or(TaskError::Denied)
}

/// Reads a named secret.
///
/// The name is treated as one path component and nothing else: no separators,
/// no dots, nothing that could walk out of the directory. An application
/// choosing its own secret name must not be able to turn that into a read of
/// an arbitrary file, because the value goes straight into a request to a
/// server the application also chose.
fn scoped_secret(store: Option<&SecretStore>, name: &str) -> Option<String> {
    let store = store?;
    if !crate::credentials::valid_secret_name(name) {
        return None;
    }
    if let Some(app) = store.app.as_deref() {
        let path = crate::credentials::app_secret_path(&store.root, app, name)?;
        if let Some(value) = read_secret_value(&store.root, &path, false) {
            return Some(value);
        }
    }
    read_secret(&store.root, &store.root.join(name))
}

/// Whether a request from `app` naming this secret would find a value to send.
///
/// Answered by the very lookup a request makes, in the same order: a bound
/// account, then the app's own copy, then the owner-wide file that
/// `kobo secret set` writes. A presence check that looked anywhere else would
/// sooner or later tell an app a key is missing while its requests go out
/// with one, and the app would stop at a screen asking for a key the owner
/// has already given it.
pub(crate) fn secret_resolves(root: &Path, app: &str, name: &str) -> bool {
    let store = SecretStore {
        root: root.to_owned(),
        app: Some(app.to_owned()),
    };
    match bound_secret(Some(&store), name) {
        Ok(Some(_)) => true,
        Ok(None) => scoped_secret(Some(&store), name).is_some(),
        // A request with an unreadable bound record is refused outright, so
        // nothing behind it counts.
        Err(_) => false,
    }
}

#[cfg(test)]
fn secret(directory: Option<&Path>, name: &str) -> Option<String> {
    let directory = directory?;
    if !crate::credentials::valid_secret_name(name) {
        return None;
    }
    read_secret(directory, &directory.join(name))
}

fn read_secret(root: &Path, path: &Path) -> Option<String> {
    read_secret_value(root, path, true)
}

fn read_secret_value(root: &Path, path: &Path, trim: bool) -> Option<String> {
    let root_metadata = std::fs::symlink_metadata(root).ok()?;
    if !root_metadata.file_type().is_dir() {
        return None;
    }
    let relative = path.strip_prefix(root).ok()?;
    let mut checked = root.to_owned();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return None;
        };
        checked.push(component);
        let metadata = std::fs::symlink_metadata(&checked).ok()?;
        if checked == path {
            if !metadata.file_type().is_file() {
                return None;
            }
        } else if !metadata.file_type().is_dir() {
            return None;
        }
    }
    let file = kobo_abi::open_read_nofollow(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_SECRET_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_SECRET_BYTES {
        return None;
    }
    let value = String::from_utf8(bytes).ok()?;
    let value = if trim { value.trim().to_owned() } else { value };
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn run(
    work: &Task,
    root: &Path,
    backends: Backends<'_>,
    cancel: &Cancel,
    stream_owner: Option<&LineStreamOwner>,
) -> TaskOutcome {
    match work {
        Task::Sleep { seconds } => {
            let total = Duration::from_secs(u64::from((*seconds).min(MAX_SLEEP_SECONDS)));
            if cancel.asked_within(total) {
                return TaskOutcome::Cancelled;
            }
            TaskOutcome::Completed(Vec::new())
        }
        Task::PdfPage { .. } | Task::PdfRegion { .. } => TaskOutcome::Failed(TaskError::Denied),
        Task::ReadFile { path } => match resolve(root, path) {
            None => TaskOutcome::Failed(TaskError::Denied),
            Some(path) => match std::fs::File::open(&path) {
                Err(_) => TaskOutcome::Failed(TaskError::NotFound),
                Ok(file) => {
                    let mut bytes = Vec::new();
                    // Bounded by one more byte than the ceiling, so a file
                    // exactly at the limit is accepted and one over is
                    // reported rather than silently truncated.
                    match file.take(MAX_TASK_BYTES as u64 + 1).read_to_end(&mut bytes) {
                        Err(_) => TaskOutcome::Failed(TaskError::NotFound),
                        Ok(_) if bytes.len() > MAX_TASK_BYTES => {
                            TaskOutcome::Failed(TaskError::TooLarge)
                        }
                        Ok(_) => TaskOutcome::Completed(bytes),
                    }
                }
            },
        },
        Task::Fetch {
            url,
            offset,
            max_bytes,
            credential: wanted,
            headers,
        } => run_fetch(
            url,
            *offset,
            *max_bytes,
            wanted.as_ref(),
            headers,
            backends,
            &cancel.asked,
            stream_owner,
        ),
        Task::Post {
            url,
            body,
            content_type,
            credential: wanted,
            headers,
            max_bytes,
        } => run_body(
            WriteMethod::Post,
            url,
            body,
            content_type,
            *max_bytes,
            wanted.as_ref(),
            headers,
            backends,
            &cancel.asked,
        ),
        Task::Update {
            method,
            url,
            body,
            content_type,
            credential,
            headers,
            max_bytes,
        } => run_body(
            match method {
                UpdateMethod::Put => WriteMethod::Put,
                UpdateMethod::Patch => WriteMethod::Patch,
            },
            url,
            body,
            content_type,
            *max_bytes,
            credential.as_ref(),
            headers,
            backends,
            &cancel.asked,
        ),
    }
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "ordinary fetch and retained-stream fetch share one credential, header, cancellation, and ownership gate"
)]
fn run_fetch(
    url: &str,
    offset: u32,
    max_bytes: u32,
    wanted: Option<&Credential>,
    headers: &[kobo_protocol::Header],
    backends: Backends<'_>,
    cancel: &AtomicBool,
    stream_owner: Option<&LineStreamOwner>,
) -> TaskOutcome {
    // `Range` and the runtime-owned credential cannot be replaced by app
    // headers; `own_headers` applies the same gate used for POST.
    let prepared = match own_headers(headers) {
        Ok(prepared) => prepared,
        Err(error) => return TaskOutcome::Failed(error),
    };
    let (extra, controls) = (prepared.forwarded, prepared.controls);
    if controls.wait_until_cancelled
        || (controls.large_answer && controls.stream.is_some())
        || controls.exchange
        || (controls.report_address
            && (offset != 0
                || wanted.is_some()
                || controls.stream.is_some()
                || controls.report_rate_limit))
    {
        return TaskOutcome::Failed(TaskError::Denied);
    }
    // A partial read is the opening of a document. It is not a window into the
    // middle, it is not a stream, and it is not a page with its address in
    // front or one that has to be whole. Those are refused rather than quietly
    // answered with something the caller did not ask for.
    if controls.partial
        && (offset != 0
            || controls.stream.is_some()
            || controls.large_answer
            || controls.report_address)
    {
        return TaskOutcome::Failed(TaskError::Denied);
    }
    if let Some(action) = controls.stream {
        if offset != 0 || wanted.is_none() {
            return TaskOutcome::Failed(TaskError::Denied);
        }
        let Some(streams) = backends.line_streams else {
            return TaskOutcome::Failed(TaskError::Denied);
        };
        if action == LineStreamAction::Close {
            let authorized = credential_is_authorized(
                wanted,
                url,
                CredentialUse::Fetch,
                None,
                None,
                backends.credentials,
            );
            return match authorized {
                Ok(()) => match streams.request(
                    action,
                    url,
                    max_bytes.min(MAX_TASK_BYTES_U32),
                    None,
                    &extra,
                    RequestOptions {
                        report_address: controls.report_address,
                        report_rate_limit: controls.report_rate_limit,
                        whole: controls.large_answer,
                        wait_until_cancelled: false,
                        exchange: false,
                        partial: false,
                    },
                    cancel,
                ) {
                    Ok(bytes) => TaskOutcome::Completed(bytes),
                    Err(error) => TaskOutcome::Failed(error),
                },
                Err(error) => TaskOutcome::Failed(error),
            };
        }
        let Some(owner) = stream_owner else {
            return TaskOutcome::Failed(TaskError::Unreachable);
        };
        if action == LineStreamAction::Next {
            if let Err(error) = streams.claim_current(url, owner, cancel) {
                return TaskOutcome::Failed(error);
            }
        }
        let resolved = match resolved_credential(
            wanted,
            url,
            CredentialUse::Fetch,
            None,
            None,
            backends.credentials,
            backends.secrets,
        ) {
            Ok(credential) => credential,
            Err(error) => {
                streams.close_owned(url, owner);
                return TaskOutcome::Failed(error);
            }
        };
        if let Some(error) = backends.network_failure {
            streams.close_owned(url, owner);
            return TaskOutcome::Failed(error);
        }
        return match streams.request_owned(
            owner,
            action,
            url,
            max_bytes.min(MAX_TASK_BYTES_U32),
            resolved
                .as_ref()
                .map(|(name, value)| (name.as_str(), value.as_str())),
            &extra,
            RequestOptions {
                report_address: controls.report_address,
                report_rate_limit: controls.report_rate_limit,
                whole: controls.large_answer,
                wait_until_cancelled: false,
                exchange: false,
                partial: false,
            },
            cancel,
        ) {
            Ok(bytes) => TaskOutcome::Completed(bytes),
            Err(error) => TaskOutcome::Failed(error),
        };
    }
    let Some(fetch) = backends.fetch else {
        return TaskOutcome::Failed(TaskError::Denied);
    };
    let resolved = match resolved_credential(
        wanted,
        url,
        CredentialUse::Fetch,
        None,
        None,
        backends.credentials,
        backends.secrets,
    ) {
        Ok(credential) => credential,
        Err(error) => return TaskOutcome::Failed(error),
    };
    if let Some(error) = backends.network_failure {
        return TaskOutcome::Failed(error);
    }
    match fetch(
        url,
        offset,
        max_bytes.min(answer_limit(headers)),
        resolved
            .as_ref()
            .map(|(name, value)| (name.as_str(), value.as_str())),
        &extra,
        RequestOptions {
            report_address: controls.report_address,
            report_rate_limit: controls.report_rate_limit,
            whole: controls.large_answer,
            wait_until_cancelled: false,
            exchange: false,
            partial: controls.partial,
        },
        cancel,
    ) {
        Ok(bytes) => TaskOutcome::Completed(bytes),
        Err(error) => TaskOutcome::Failed(error),
    }
}

/// The framed request in a task that may go out: a `Post` of the one type, with
/// nothing beside it, holding exactly one request the runtime would send.
///
/// The transport refuses the same things again. They are asked here first
/// because this is where the runtime's own headers are named, so that one
/// added to that list is refused in a frame from the same day.
fn exchange_of<'a>(
    method: WriteMethod,
    body: &'a str,
    content_type: &str,
    wanted: Option<&Credential>,
    prepared: &PreparedHeaders<'_>,
) -> Option<Exchange<'a>> {
    // Beside it there may only be the word that all of a long answer is
    // wanted, and how a body comes that is not text.
    let alone = Controls {
        exchange: true,
        large_answer: prepared.controls.large_answer,
        body: prepared.controls.body,
        ..Controls::default()
    };
    if method != WriteMethod::Post
        || content_type != kobo_net::exchanged::REQUEST_TYPE
        || wanted.is_some()
        || prepared.controls != alone
        || !prepared.forwarded.is_empty()
    {
        return None;
    }
    Exchange::parse(body).filter(is_allowed)
}

fn is_allowed(exchange: &Exchange<'_>) -> bool {
    exchange.asking.headers.iter().all(|(name, _)| {
        name.eq_ignore_ascii_case("content-type") || header_is_the_applications_to_set(name)
    })
}

/// How long the body is that a request waits for, if it does.
fn awaited(work: &Task) -> Option<u32> {
    let Task::Post { headers, .. } = work else {
        return None;
    };
    match own_headers(headers).ok()?.controls.body? {
        Coming::Pieces(length) => Some(length),
        Coming::Packed => None,
    }
}

/// Takes the body of a framed request out of its frame, or gives it the one
/// that is still arriving.
fn with_body<'a>(
    mut exchange: Exchange<'a>,
    coming: Option<Coming>,
    upload: Option<&'a Upload>,
) -> Option<Exchange<'a>> {
    match coming {
        None => Some(exchange),
        Some(Coming::Packed) => {
            let body = unpack(std::mem::take(&mut exchange.asking.body))?;
            exchange.with_bytes(body)
        }
        Some(Coming::Pieces(_)) => exchange.with_upload(upload?),
    }
}

/// Sends a framed request with what is not in its frame as text.
fn run_exchange(
    url: &str,
    exchange: Exchange<'_>,
    controls: Controls,
    limit: u32,
    backends: Backends<'_>,
    cancel: &AtomicBool,
) -> TaskOutcome {
    let Some((exchange, send)) =
        with_body(exchange, controls.body, backends.upload).zip(backends.exchanges)
    else {
        return TaskOutcome::Failed(TaskError::Denied);
    };
    let result = match backends.network_failure {
        Some(error) => Err(error),
        None => send(url, &exchange, limit, controls.large_answer, cancel),
    };
    match result {
        Ok(bytes) => TaskOutcome::Completed(bytes),
        Err(error) => TaskOutcome::Failed(error),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the closed body-task fields and runtime backends are passed explicitly"
)]
fn run_body(
    method: WriteMethod,
    url: &str,
    body: &str,
    content_type: &str,
    max_bytes: u32,
    wanted: Option<&Credential>,
    headers: &[kobo_protocol::Header],
    backends: Backends<'_>,
    cancel: &AtomicBool,
) -> TaskOutcome {
    if (method == WriteMethod::Post && backends.post.is_none())
        || (method != WriteMethod::Post && backends.updates.is_none())
    {
        return TaskOutcome::Failed(TaskError::Denied);
    }
    let prepared = match own_headers(headers) {
        Ok(prepared) => prepared,
        Err(error) => return TaskOutcome::Failed(error),
    };
    let controls = prepared.controls;
    let exchange = if controls.exchange {
        exchange_of(method, body, content_type, wanted, &prepared)
            .filter(|exchange| backends.may_sign_in || !exchange.signs_in())
    } else {
        None
    };
    if controls.report_address
        || (controls.large_answer && !controls.exchange)
        || controls.partial
        || controls.stream.is_some()
        || (controls.wait_until_cancelled && (wanted.is_none() || method != WriteMethod::Post))
        || controls.exchange != exchange.is_some()
        || (controls.body.is_some() && exchange.is_none())
    {
        return TaskOutcome::Failed(TaskError::Denied);
    }
    let has_more = |exchange: &Exchange<'_>| controls.body.is_some() || exchange.signs_in();
    if let Some(exchange) = exchange.filter(has_more) {
        let limit = max_bytes.min(answer_limit(headers));
        return run_exchange(url, exchange, controls, limit, backends, cancel);
    }
    let extra = prepared.forwarded;
    let limit = if controls.exchange {
        answer_limit(headers)
    } else {
        MAX_TASK_BYTES_U32
    };
    let resolved = match resolved_credential(
        wanted,
        url,
        match method {
            WriteMethod::Post => CredentialUse::Post,
            WriteMethod::Put => CredentialUse::Put,
            WriteMethod::Patch => CredentialUse::Patch,
        },
        Some(body),
        Some(content_type),
        backends.credentials,
        backends.secrets,
    ) {
        Ok(credential) => credential,
        Err(error) => return TaskOutcome::Failed(error),
    };
    if let Some(error) = backends.network_failure {
        return TaskOutcome::Failed(error);
    }
    let result = if method == WriteMethod::Post {
        backends.post.expect("checked POST backend")(
            url,
            body.as_bytes(),
            content_type,
            resolved
                .as_ref()
                .map(|(name, value)| (name.as_str(), value.as_str())),
            &extra,
            max_bytes.min(limit),
            RequestOptions {
                report_address: controls.report_address,
                report_rate_limit: controls.report_rate_limit,
                whole: controls.large_answer,
                wait_until_cancelled: controls.wait_until_cancelled,
                exchange: controls.exchange,
                partial: false,
            },
            cancel,
        )
    } else {
        backends.updates.expect("checked update backend")(
            method,
            url,
            body.as_bytes(),
            content_type,
            resolved
                .as_ref()
                .map(|(name, value)| (name.as_str(), value.as_str())),
            &extra,
            max_bytes.min(MAX_TASK_BYTES_U32),
            RequestOptions {
                report_address: controls.report_address,
                report_rate_limit: controls.report_rate_limit,
                wait_until_cancelled: controls.wait_until_cancelled,
                ..RequestOptions::default()
            },
            cancel,
        )
    };
    match result {
        Ok(bytes) => TaskOutcome::Completed(bytes),
        Err(error) => TaskOutcome::Failed(error),
    }
}

/// Resolves a task path inside the sandbox root, or refuses it.
///
/// Rejects absolute paths and any parent component outright rather than
/// canonicalising and comparing. Canonicalising is the usual approach and it is
/// wrong here: the user partition is vfat and case insensitive, so a string
/// comparison after canonicalisation can be defeated by changing case, and a
/// path that does not exist yet cannot be canonicalised at all.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return None;
    }
    let mut resolved = root.to_path_buf();
    for component in candidate.components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(resolved)
}

/// Standard base64, which is how a Basic credential is spelled on the wire.
///
/// Written out rather than taken from a crate: it is twenty lines, it runs on
/// a credential a few dozen bytes long, and a dependency that can see secrets
/// is a dependency worth not having.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut block = [0u8; 3];
        block[..chunk.len()].copy_from_slice(chunk);
        let packed = (u32::from(block[0]) << 16) | (u32::from(block[1]) << 8) | u32::from(block[2]);
        for index in 0..4 {
            // Every byte past the ones that were there is padding, and the
            // count of them is what says how much of the last block is real.
            if index <= chunk.len() {
                let shift = 18 - index * 6;
                let at = usize::try_from((packed >> shift) & 0b0011_1111).unwrap_or(0);
                out.push(char::from(ALPHABET[at]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_protocol::{Credential, Header};
    use std::sync::atomic::AtomicUsize;

    fn temp_root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("kobo-tasks-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&path);
        path
    }

    fn collect(runner: &mut TaskRunner, expected: usize) -> Vec<Finished> {
        let mut finished = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while finished.len() < expected && std::time::Instant::now() < deadline {
            if let Some(item) = runner.wait(Duration::from_millis(100)) {
                finished.push(item);
            }
        }
        finished
    }

    #[test]
    fn the_final_address_option_never_reaches_the_site() {
        let header = Header::new("X-Cobalt-Final-URL", "1");
        let fields = [header.clone(), Header::new("Accept", "text/html")];
        let prepared = own_headers(&fields).unwrap();
        assert!(prepared.controls.report_address);
        assert_eq!(prepared.forwarded, [("Accept", "text/html")]);
        assert!(own_headers(&[header.clone(), header]).is_err());
        assert!(own_headers(&[Header::new("X-Cobalt-Final-URL", "0")]).is_err());
    }

    fn fault_fetch() -> Task {
        Task::Fetch {
            url: "https://fixture.invalid/items".into(),
            offset: 0,
            max_bytes: 128,
            credential: Some(Credential::bearer("fixture")),
            headers: Vec::new(),
        }
    }
    fn fault_runner(name: &str) -> TaskRunner {
        let root = temp_root(name);
        std::fs::write(root.join("fixture"), "original-test-secret").unwrap();
        TaskRunner::simulated(&root)
            .with_secrets(&root)
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|_, _, _, _, _, _, _| {
                panic!("fault reached real transport")
            }))
            .with_post(Arc::new(|_, _, _, _, _, _, _, _| {
                panic!("fault reached real transport")
            }))
            .with_line_streams(Arc::new(LineStreams::default()))
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true))
    }

    #[test]
    fn app_entered_secret_preserves_spaces_while_legacy_files_keep_trimming() {
        let root =
            std::env::temp_dir().join(format!("cobalt-verbatim-secret-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        crate::credentials::install_app_secret(&root, "chat", "openai", "  synthetic key  ")
            .unwrap();
        let store = super::SecretStore {
            root: root.clone(),
            app: Some("chat".into()),
        };
        assert_eq!(
            super::scoped_secret(Some(&store), "openai").as_deref(),
            Some("  synthetic key  ")
        );
        std::fs::write(root.join("other"), b"legacy-key\n").unwrap();
        assert_eq!(
            super::scoped_secret(Some(&store), "other").as_deref(),
            Some("legacy-key")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fault_injection_keeps_admission_and_pending_refusal_ownership() {
        let mut runner = TaskRunner::simulated(temp_root("fault-admission"));
        for id in 1..=12 {
            runner.submit(TaskId(id), fault_fetch()).unwrap();
        }
        assert_eq!(
            runner.in_flight(),
            12,
            "queued refusals still own their IDs"
        );
        assert_eq!(
            runner.submit_with_fault(TaskId(1), fault_fetch(), Some(TaskError::Offline)),
            Err(RejectReason::DuplicateId)
        );
        assert_eq!(
            runner.submit_with_fault(TaskId(13), fault_fetch(), Some(TaskError::Offline)),
            Err(RejectReason::AtCapacity)
        );
        let results = runner.drain();
        assert_eq!(results.len(), 12);
        assert!(results
            .iter()
            .all(|item| item.outcome == TaskOutcome::Failed(TaskError::Denied)));
        assert!(runner.drain().is_empty());
        assert_eq!(runner.in_flight(), 0);
        assert_eq!(RejectReason::DuplicateId.outcome(), None);
        assert_eq!(
            RejectReason::AtCapacity.outcome(),
            Some(TaskOutcome::Failed(TaskError::Denied))
        );
    }

    #[test]
    fn network_faults_preserve_real_header_and_credential_gates() {
        let mut runner = fault_runner("fault-gates");
        let mut invalid = fault_fetch();
        if let Task::Fetch { headers, .. } = &mut invalid {
            headers.push(Header::new("Authorization", "forbidden"));
        }
        runner
            .submit_with_fault(TaskId(1), invalid, Some(TaskError::Offline))
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
        runner = runner.with_credential_policy(Arc::new(|_, _, _, _, _, _| false));
        runner
            .submit_with_fault(TaskId(2), fault_fetch(), Some(TaskError::NoCredential))
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
        runner = runner.with_credential_policy(Arc::new(|_, _, _, _, _, _| true));
        for (id, fault) in [
            (3, TaskError::NoCredential),
            (4, TaskError::Offline),
            (5, TaskError::TimedOut),
            (6, TaskError::Unreachable),
        ] {
            runner
                .submit_with_fault(TaskId(id), fault_fetch(), Some(fault))
                .unwrap();
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Failed(fault)
            );
        }
    }

    #[test]
    fn credentialed_post_and_stream_open_use_the_same_fault_pipeline() {
        let mut runner = fault_runner("fault-post-stream");
        let post = Task::Post {
            url: "https://fixture.invalid/items".into(),
            body: "{}".into(),
            content_type: "application/json".into(),
            max_bytes: 64,
            credential: Some(Credential::bearer("fixture")),
            headers: Vec::new(),
        };
        for (id, fault) in [(1, TaskError::NoCredential), (2, TaskError::TimedOut)] {
            runner
                .submit_with_fault(TaskId(id), post.clone(), Some(fault))
                .unwrap();
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Failed(fault)
            );
        }
        let mut stream = fault_fetch();
        if let Task::Fetch { headers, .. } = &mut stream {
            headers.push(Header::new("X-Cobalt-Line-Stream", "open"));
        }
        runner
            .submit_with_fault(TaskId(3), stream.clone(), Some(TaskError::Offline))
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Offline)
        );
        if let Task::Fetch { headers, .. } = &mut stream {
            *headers = vec![Header::new("X-Cobalt-Line-Stream", "close")];
        }
        runner
            .submit_with_fault(TaskId(4), stream, Some(TaskError::Offline))
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(Vec::new()),
            "local stream cleanup must work offline"
        );
    }

    #[test]
    fn network_faults_do_not_block_local_file_or_timer_work() {
        let root = temp_root("fault-local");
        std::fs::write(root.join("note"), "original sample").unwrap();
        let mut runner = TaskRunner::simulated(root);
        runner
            .submit_with_fault(
                TaskId(1),
                Task::ReadFile {
                    path: "note".into(),
                },
                Some(TaskError::Offline),
            )
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(b"original sample".to_vec())
        );
        runner
            .submit_with_fault(
                TaskId(2),
                Task::Sleep { seconds: 0 },
                Some(TaskError::TimedOut),
            )
            .unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(Vec::new())
        );
    }

    #[test]
    fn paused_runner_cancels_once_and_resume_does_not_replay_work() {
        let clock = Arc::new(
            crate::clock::ManualClock::new(crate::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let mut runner = TaskRunner::simulated(".").with_manual_clock(clock);
        assert!(!runner.is_quiescent());
        runner
            .submit(TaskId(1), Task::Sleep { seconds: 300 })
            .unwrap();
        runner.pause();
        runner.pause();
        assert!(!runner.is_quiescent());
        let outcomes = runner.drain();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome, TaskOutcome::Cancelled);
        assert!(runner.is_quiescent());
        runner
            .submit(TaskId(2), Task::Sleep { seconds: 300 })
            .unwrap();
        // Refused at once, so it never ran and holds nothing up.
        assert!(runner.is_quiescent());
        assert_eq!(
            runner.submit(TaskId(2), Task::Sleep { seconds: 0 }),
            Err(RejectReason::DuplicateId)
        );
        assert_eq!(runner.drain()[0].outcome, TaskOutcome::Cancelled);
        runner.resume();
        runner.resume();
        assert_eq!(runner.in_flight(), 0);
        assert!(runner.drain().is_empty());
        runner
            .submit(TaskId(3), Task::Sleep { seconds: 0 })
            .unwrap();
        assert_eq!(
            runner.drain()[0].outcome,
            TaskOutcome::Completed(Vec::new())
        );
    }

    #[test]
    fn an_application_that_restarts_its_timer_on_every_cancellation_still_lets_the_reader_sleep() {
        let clock = Arc::new(
            crate::clock::ManualClock::new(crate::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let mut runner = TaskRunner::simulated(".").with_manual_clock(clock);
        runner
            .submit(TaskId(1), Task::Sleep { seconds: 5 })
            .unwrap();
        runner.pause();
        // Each round the application hears its timer was cancelled and
        // starts another before the runtime looks again, so a refused timer
        // is waiting every time the reader asks whether it may sleep.
        for next in 2..20 {
            for finished in runner.drain() {
                assert_eq!(finished.outcome, TaskOutcome::Cancelled);
            }
            runner
                .submit(TaskId(next), Task::Sleep { seconds: 5 })
                .unwrap();
            assert_eq!(runner.in_flight(), 1, "the refused timer keeps its slot");
            assert!(runner.is_quiescent(), "round {next}");
        }
    }

    #[test]
    fn work_that_was_running_when_the_runner_paused_holds_sleep_until_it_reports() {
        let clock = Arc::new(
            crate::clock::ManualClock::new(crate::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let mut runner = TaskRunner::simulated(".").with_manual_clock(clock);
        runner
            .submit(TaskId(1), Task::Sleep { seconds: 300 })
            .unwrap();
        runner.pause();
        assert!(!runner.is_quiescent());
        assert_eq!(runner.drain()[0].outcome, TaskOutcome::Cancelled);
        assert!(runner.is_quiescent());
    }

    #[test]
    fn cancelling_all_preserves_outcomes_and_accepts_new_work() {
        let clock = Arc::new(
            crate::clock::ManualClock::new(crate::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let mut runner = TaskRunner::simulated(".").with_manual_clock(clock);
        for id in 1..=4 {
            runner
                .submit(TaskId(id), Task::Sleep { seconds: 300 })
                .unwrap();
        }
        runner.cancel_all();
        runner.cancel_all();
        let outcomes = runner.drain();
        assert_eq!(outcomes.len(), 4);
        assert!(outcomes
            .iter()
            .all(|item| item.outcome == TaskOutcome::Cancelled));
        assert!(runner.drain().is_empty());
        assert_eq!(runner.in_flight(), 0);
        runner
            .submit(TaskId(5), Task::Sleep { seconds: 0 })
            .unwrap();
        assert_eq!(
            runner.drain(),
            vec![Finished {
                is_beside: false,
                task: TaskId(5),
                outcome: TaskOutcome::Completed(Vec::new()),
            }]
        );
    }

    #[test]
    fn manual_timers_preserve_limits_order_cancellation_and_wall_independence() {
        use crate::clock::{ManualClock, Snapshot};
        let clock = Arc::new(
            ManualClock::new(Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let mut runner = TaskRunner::simulated(".").with_manual_clock(Arc::clone(&clock));
        for (id, seconds) in [(3, 2), (1, 2), (2, 1), (4, 300)] {
            runner.submit(TaskId(id), Task::Sleep { seconds }).unwrap();
        }
        let others = 101..101 + u32::try_from(MAX_TIMERS - 4).unwrap();
        for id in others.clone() {
            let work = Task::Sleep { seconds: 300 };
            runner.submit(TaskId(id), work).unwrap();
        }
        assert_eq!(
            runner.submit(TaskId(5), Task::Sleep { seconds: 0 }),
            Err(RejectReason::AtCapacity)
        );
        for id in others.clone() {
            runner.cancel(TaskId(id));
        }
        assert_eq!(runner.drain().len(), others.len());
        assert_eq!(
            runner.submit(TaskId(1), Task::Sleep { seconds: 0 }),
            Err(RejectReason::DuplicateId)
        );
        assert!(runner.drain().is_empty());
        clock.set_wall(86_400_000, 0).unwrap();
        assert!(runner.drain().is_empty());
        runner.cancel(TaskId(4));
        assert_eq!(
            runner.drain(),
            vec![Finished {
                is_beside: false,
                task: TaskId(4),
                outcome: TaskOutcome::Cancelled
            }]
        );
        clock.advance(Duration::from_secs(2)).unwrap();
        let finished = runner.drain();
        assert_eq!(
            finished.iter().map(|item| item.task.0).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert!(finished
            .iter()
            .all(|item| item.outcome == TaskOutcome::Completed(Vec::new())));
        assert!(runner.drain().is_empty());
        assert_eq!(runner.in_flight(), 0);
        runner
            .submit(TaskId(9), Task::Sleep { seconds: 500 })
            .unwrap();
        clock.advance(Duration::from_secs(300)).unwrap();
        assert_eq!(runner.wait(Duration::ZERO).unwrap().task, TaskId(9));
        runner
            .submit(TaskId(10), Task::Sleep { seconds: 1 })
            .unwrap();
        runner.shutdown();
        clock.advance(Duration::from_secs(1)).unwrap();
        assert!(runner.drain().is_empty());
    }

    #[test]
    fn a_task_needing_a_capability_the_app_lacks_is_refused_not_run() {
        let mut runner = TaskRunner::simulated(temp_root("denied"));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.invalid/catalog".into(),
                    offset: 0,
                    max_bytes: 1024,
                    credential: None,
                    headers: Vec::new(),
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        assert_eq!(
            finished,
            vec![Finished {
                is_beside: false,
                task: TaskId(1),
                outcome: TaskOutcome::Failed(TaskError::Denied),
            }]
        );
    }

    #[test]
    fn a_refused_task_still_reports_back() {
        // An application that submitted work must always hear about it, or it
        // will sit showing an activity row forever.
        let mut runner = TaskRunner::simulated(temp_root("reports"));
        runner
            .submit(
                TaskId(7),
                Task::Fetch {
                    url: "https://example.invalid".into(),
                    offset: 0,
                    max_bytes: 16,
                    credential: None,
                    headers: Vec::new(),
                },
            )
            .expect("submitted");
        assert_eq!(collect(&mut runner, 1).len(), 1);
    }

    #[test]
    fn a_finished_task_wakes_the_runtime_rather_than_waiting_to_be_noticed() {
        // The defect this covers: the runtime drained results only when some
        // other event arrived, so a reply that had already come back sat unread
        // until the owner touched the panel.
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&woken);
        let mut runner = TaskRunner::simulated(temp_root("wake")).with_wake(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        runner
            .submit(TaskId(3), Task::Sleep { seconds: 0 })
            .expect("submitted");
        assert_eq!(collect(&mut runner, 1).len(), 1);
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_refusal_wakes_the_runtime_too() {
        // A denial is delivered without a thread, so it has its own path to the
        // channel and therefore its own way of being missed.
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&woken);
        let mut runner =
            TaskRunner::simulated(temp_root("wake-refusal")).with_wake(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }));
        runner
            .submit(
                TaskId(4),
                Task::Fetch {
                    url: "https://example.invalid".into(),
                    offset: 0,
                    max_bytes: 16,
                    credential: None,
                    headers: Vec::new(),
                },
            )
            .expect("submitted");
        assert_eq!(collect(&mut runner, 1).len(), 1);
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn capacity_is_bounded_rather_than_queued_without_limit() {
        let mut runner = TaskRunner::simulated(temp_root("capacity"));
        for index in 0..MAX_TIMERS {
            runner
                .submit(
                    TaskId(u32::try_from(index).expect("a small index") + 1),
                    Task::Sleep { seconds: 30 },
                )
                .expect("submitted");
        }
        assert_eq!(
            runner.submit(TaskId(99), Task::Sleep { seconds: 1 }),
            Err(RejectReason::AtCapacity)
        );
        // None of them has taken a place from work of another kind.
        let read = |n: usize| {
            (
                TaskId(200 + u32::try_from(n).expect("a small index")),
                Task::ReadFile {
                    path: "missing".into(),
                },
            )
        };
        for index in 0..MAX_TASKS_IN_FLIGHT {
            let (task, work) = read(index);
            runner.submit(task, work).expect("submitted");
        }
        let (task, work) = read(MAX_TASKS_IN_FLIGHT);
        assert_eq!(runner.submit(task, work), Err(RejectReason::AtCapacity));
        runner.shutdown();
    }

    /// A runner whose fetches answer when told to, and who is asked meanwhile.
    fn waiting_fetches(name: &str) -> (TaskRunner, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(AtomicBool::new(false));
        let (seen, go) = (Arc::clone(&asked), Arc::clone(&answers));
        let runner = TaskRunner::simulated(temp_root(name))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(move |url, _, max_bytes, _, _, _, cancel| {
                seen.lock().expect("the list").push(url.to_owned());
                while !go.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(TaskError::TimedOut);
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                Ok(max_bytes.to_be_bytes().to_vec())
            }));
        (runner, asked, answers)
    }

    fn fetch_of(url: String) -> Task {
        Task::Fetch {
            url,
            offset: 0,
            max_bytes: 16,
            credential: None,
            headers: Vec::new(),
        }
    }

    fn started(asked: &Mutex<Vec<String>>, count: usize) -> Vec<String> {
        let until = Instant::now() + Duration::from_secs(20);
        while asked.lock().expect("the list").len() < count && Instant::now() < until {
            thread::sleep(Duration::from_millis(2));
        }
        // Long enough for one too many to show itself.
        thread::sleep(Duration::from_millis(50));
        let asked = asked.lock().expect("the list").clone();
        assert_eq!(asked.len(), count, "{asked:?}");
        asked
    }

    #[test]
    fn a_host_is_asked_six_things_at_once_and_the_others_wait_their_turn() {
        let (mut runner, asked, answers) = waiting_fetches("one-host");
        for n in 1..=9 {
            let work = fetch_of(format!("https://a.example/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        // Another host is not kept waiting for the first.
        for n in 10..=12 {
            let work = fetch_of(format!("https://b.example/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        let asked_of =
            |host: &str, urls: &[String]| urls.iter().filter(|url| url.contains(host)).count();
        let urls = started(&asked, 9);
        assert_eq!((asked_of("//a.", &urls), asked_of("//b.", &urls)), (6, 3));
        assert_eq!(runner.in_flight(), 12);
        assert_eq!(
            runner.submit(TaskId(13), fetch_of("https://c.example/".into())),
            Err(RejectReason::AtCapacity)
        );
        assert_eq!(
            runner.submit(TaskId(9), fetch_of("https://c.example/".into())),
            Err(RejectReason::DuplicateId)
        );
        // One that waits is cancelled like any other, and is never asked for.
        runner.cancel(TaskId(8));
        answers.store(true, Ordering::SeqCst);
        let mut finished = collect(&mut runner, 12);
        finished.sort_by_key(|f| f.task);
        for (n, one) in (1..=12).zip(&finished) {
            assert_eq!(one.task, TaskId(n));
            let was_cancelled = one.outcome == TaskOutcome::Cancelled;
            assert_eq!(was_cancelled, n == 8, "{one:?}");
        }
        assert_eq!(finished.len(), 12);
        let urls = started(&asked, 11);
        assert!(!urls.iter().any(|url| url.ends_with("/8")));
        assert_eq!(runner.in_flight(), 0);
    }

    #[test]
    fn a_host_whose_requests_share_a_connection_is_asked_everything_at_once() {
        let (mut runner, asked, answers) = waiting_fetches("shared-host");
        runner.shares = |host, port| (host, port) == ("a.example", 443);
        for n in 1..=10 {
            let work = fetch_of(format!("https://A.example/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        started(&asked, 10);
        answers.store(true, Ordering::SeqCst);
        assert_eq!(collect(&mut runner, 10).len(), 10);
        // The same name at another port is another server.
        answers.store(false, Ordering::SeqCst);
        for n in 11..=20 {
            let work = fetch_of(format!("https://a.example:444/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        started(&asked, 16);
        runner.shutdown();
    }

    #[test]
    fn work_that_waits_for_its_host_ends_with_a_pause_and_with_the_application() {
        let (mut runner, asked, _answers) = waiting_fetches("pause-queued");
        for n in 1..=9 {
            let work = fetch_of(format!("https://a.example/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        started(&asked, 6);
        runner.pause();
        let finished = collect(&mut runner, 9);
        assert_eq!(finished.len(), 9);
        assert!(finished.iter().all(|f| f.outcome == TaskOutcome::Cancelled));
        assert!(runner.is_quiescent());
        runner.resume();
        for n in 11..=19 {
            let work = fetch_of(format!("https://a.example/{n}"));
            runner.submit(TaskId(n), work).expect("submitted");
        }
        started(&asked, 12);
        runner.shutdown();
        assert_eq!(runner.in_flight(), 0);
        started(&asked, 12);
    }

    #[test]
    fn an_answer_past_the_old_limit_goes_only_to_an_application_that_asked_for_one() {
        let (mut runner, _asked, answers) = waiting_fetches("large");
        answers.store(true, Ordering::SeqCst);
        let mut limit = |headers: Vec<kobo_protocol::Header>| {
            let work = Task::Fetch {
                url: "https://a.example/program.js".into(),
                offset: 0,
                max_bytes: u32::MAX,
                credential: None,
                headers,
            };
            runner.submit(TaskId(1), work).expect("submitted");
            match collect(&mut runner, 1).remove(0).outcome {
                TaskOutcome::Completed(bytes) => {
                    u32::from_be_bytes(bytes.try_into().expect("four bytes"))
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(limit(Vec::new()), MAX_TASK_BYTES_U32);
        let asks = kobo_protocol::Header::new("X-Cobalt-Large-Answer", "1");
        assert_eq!(limit(vec![asks]), kobo_protocol::MAX_LARGE_ANSWER);
    }

    #[test]
    fn no_more_than_two_of_the_longest_answers_are_on_their_way_at_once() {
        let (mut runner, asked, answers) = waiting_fetches("large-at-once");
        for n in 1..=4 {
            let work = Task::Fetch {
                url: format!("https://host{n}.example/large"),
                offset: 0,
                max_bytes: u32::MAX,
                credential: None,
                headers: vec![Header::new("X-Cobalt-Large-Answer", "1")],
            };
            runner.submit(TaskId(n), work).expect("submitted");
        }
        let small = fetch_of("https://host5.example/small".into());
        runner.submit(TaskId(5), small).expect("submitted");
        let urls = started(&asked, 3);
        assert_eq!(urls.iter().filter(|url| url.ends_with("large")).count(), 2);
        answers.store(true, Ordering::SeqCst);
        assert_eq!(collect(&mut runner, 5).len(), 5);
    }

    #[test]
    fn a_reused_identifier_is_refused_so_two_tasks_cannot_report_as_one() {
        let mut runner = TaskRunner::simulated(temp_root("duplicate"));
        runner
            .submit(TaskId(1), Task::Sleep { seconds: 30 })
            .expect("submitted");
        assert_eq!(
            runner.submit(TaskId(1), Task::Sleep { seconds: 1 }),
            Err(RejectReason::DuplicateId)
        );
        runner.shutdown();
    }

    #[test]
    fn a_timer_is_never_early_and_does_not_sleep_through_being_cancelled() {
        let cancel = Arc::<super::Cancel>::default();
        let total = Duration::from_millis(120);
        let started = Instant::now();
        assert!(!cancel.asked_within(total));
        assert!(started.elapsed() >= total);
        assert!(!cancel.asked_within(Duration::ZERO));
        // Asked while it waits, at whatever moment that falls.
        for pause in 0..20 {
            let cancel = Arc::<super::Cancel>::default();
            let waiting = Arc::clone(&cancel);
            let started = Instant::now();
            let timer = thread::spawn(move || waiting.asked_within(Duration::from_secs(300)));
            thread::sleep(Duration::from_micros(pause * 100));
            cancel.ask();
            assert!(timer.join().expect("the timer"));
            assert!(started.elapsed() < Duration::from_secs(60));
            // And asked before it begins.
            assert!(cancel.asked_within(Duration::from_secs(300)));
        }
    }

    #[test]
    fn cancelling_a_long_sleep_returns_promptly_rather_than_after_the_sleep() {
        let mut runner = TaskRunner::simulated(temp_root("cancel"));
        runner
            .submit(TaskId(1), Task::Sleep { seconds: 300 })
            .expect("submitted");
        let started = std::time::Instant::now();
        runner.cancel(TaskId(1));
        let finished = collect(&mut runner, 1);
        assert_eq!(finished[0].outcome, TaskOutcome::Cancelled);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancellation waited for the sleep to finish"
        );
    }

    #[test]
    fn a_file_inside_the_sandbox_is_read() {
        let root = temp_root("read");
        std::fs::write(root.join("note.txt"), b"hello").expect("write");
        let mut runner = TaskRunner::simulated(&root);
        runner
            .submit(
                TaskId(1),
                Task::ReadFile {
                    path: "note.txt".into(),
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        assert_eq!(
            finished[0].outcome,
            TaskOutcome::Completed(b"hello".to_vec())
        );
    }

    #[test]
    fn separate_app_roots_cannot_read_each_others_files_or_escape() {
        let root = temp_root("app-isolation");
        let nonograms = root.join("nonograms");
        let panels = root.join("panels");
        std::fs::create_dir_all(&nonograms).expect("nonograms directory");
        std::fs::create_dir_all(&panels).expect("panels directory");
        std::fs::write(nonograms.join("photo.png"), b"nonograms").expect("photo");

        let mut own = TaskRunner::simulated(&nonograms);
        own.submit(
            TaskId(1),
            Task::ReadFile {
                path: "photo.png".into(),
            },
        )
        .expect("own read");
        assert_eq!(
            collect(&mut own, 1)[0].outcome,
            TaskOutcome::Completed(b"nonograms".to_vec())
        );

        let mut other = TaskRunner::simulated(&panels);
        other
            .submit(
                TaskId(2),
                Task::ReadFile {
                    path: "../nonograms/photo.png".into(),
                },
            )
            .expect("escape request");
        assert_eq!(
            collect(&mut other, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );

        let store = crate::store::Store::new(&nonograms);
        for key in [
            "progress-photo-5-0123456789abcdef01234567",
            "progress-photo-5-89abcdef0123456789abcdef",
        ] {
            assert!(key.len() <= 64);
            assert!(matches!(
                store.handle(&kobo_protocol::StoreRequest::Save {
                    key: key.to_owned(),
                    value: b"state".to_vec(),
                }),
                kobo_protocol::StoreResult::Saved { key: saved } if saved == key
            ));
        }
        drop(store);
        drop(other);
        drop(own);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn paths_that_climb_out_of_the_sandbox_are_refused() {
        for escape in [
            "../../../etc/passwd",
            "/etc/passwd",
            "sub/../../outside",
            "..",
        ] {
            assert!(
                resolve(Path::new("/tmp/sandbox"), escape).is_none(),
                "{escape} escaped the sandbox"
            );
        }
    }

    #[test]
    fn ordinary_paths_resolve_inside_the_sandbox() {
        let resolved = resolve(Path::new("/tmp/sandbox"), "data/./file.txt").expect("resolved");
        assert_eq!(resolved, Path::new("/tmp/sandbox/data/file.txt"));
    }

    #[test]
    fn shutdown_stops_everything_so_nothing_outlives_the_application() {
        let mut runner = TaskRunner::simulated(temp_root("shutdown"));
        for index in 0..MAX_TASKS_IN_FLIGHT {
            runner
                .submit(
                    TaskId(u32::try_from(index).expect("a small index") + 1),
                    Task::Sleep { seconds: 300 },
                )
                .expect("submitted");
        }
        let started = std::time::Instant::now();
        runner.shutdown();
        assert_eq!(runner.in_flight(), 0);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn shutdown_interrupts_a_stream_blocked_writing_its_tls_request_head() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind blocking server");
        let port = listener.local_addr().expect("server address").port();
        let (report_accepted, accepted) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (_socket, _) = listener.accept().expect("accept stream");
            report_accepted.send(()).expect("report connection");
            let _ = wait.recv_timeout(Duration::from_secs(5));
        });
        let secrets = secret_dir("shutdown-stream-head");
        let streams = Arc::new(LineStreams::default());
        let mut runner = TaskRunner::simulated(temp_root("shutdown-stream-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(secrets)
            .with_line_streams(streams)
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: format!("https://localhost:{port}/api/stream/event"),
                    offset: 0,
                    max_bytes: 4096,
                    credential: Some(Credential::bearer("openai")),
                    headers: vec![
                        Header::new("Accept", "application/x-ndjson"),
                        Header::new("X-Cobalt-Line-Stream", "open"),
                    ],
                },
            )
            .expect("submit stream");
        accepted
            .recv_timeout(Duration::from_secs(2))
            .expect("stream reached TCP server");
        let started = std::time::Instant::now();
        runner.shutdown();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(runner.in_flight(), 0);
        release.send(()).expect("release server");
        server.join().expect("blocking server");
    }

    #[test]
    fn final_address_control_never_reaches_a_web_server() {
        let control = kobo_protocol::Header::new("X-Cobalt-Final-URL", "1");
        let headers = super::own_headers(std::slice::from_ref(&control)).unwrap();
        assert!(headers.controls.report_address);
        assert!(headers.forwarded.is_empty());
        assert!(super::own_headers(&[control.clone(), control]).is_err());
    }

    const FRAMED: &str = "\0Cobalt-Request DELETE\ncookie: s=1\ncontent-type: text/plain\n\nx";

    fn framed_post(body: &str) -> Task {
        Task::Post {
            url: "https://example.invalid/item".into(),
            body: body.into(),
            content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header::new("X-Cobalt-Exchange", "framed")],
            max_bytes: 1024,
        }
    }

    #[test]
    fn a_framed_request_reaches_the_transport_whole_and_its_control_does_not() {
        let mut runner = TaskRunner::simulated(temp_root("framed"))
            .with_capabilities([Capability::Network])
            .with_post(Arc::new(
                |_, body, _, credential, headers, limit, options, _| {
                    assert!(body == FRAMED.as_bytes());
                    assert!(credential.is_none() && headers.is_empty());
                    assert_eq!(limit, 1024);
                    assert_eq!(
                        options,
                        kobo_net::RequestOptions {
                            exchange: true,
                            ..Default::default()
                        }
                    );
                    Ok(b"framed answer".to_vec())
                },
            ));
        runner.submit(TaskId(1), framed_post(FRAMED)).unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(b"framed answer".to_vec())
        );
    }

    #[test]
    fn a_framed_request_may_ask_for_a_long_answer_and_then_wants_all_of_it() {
        let mut runner = TaskRunner::simulated(temp_root("framed-long"))
            .with_capabilities([Capability::Network])
            .with_post(Arc::new(|_, _, _, _, headers, limit, options, _| {
                assert!(headers.is_empty() && options.exchange);
                assert_eq!(options.whole, limit > MAX_TASK_BYTES_U32);
                Ok(limit.to_be_bytes().to_vec())
            }));
        let mut ask = |body: &str, asks: Option<&str>| {
            let mut work = framed_post(body);
            if let Task::Post {
                headers, max_bytes, ..
            } = &mut work
            {
                *max_bytes = u32::MAX;
                headers.extend(asks.map(|value| Header::new("X-Cobalt-Large-Answer", value)));
            }
            runner.submit(TaskId(1), work).unwrap();
            collect(&mut runner, 1).remove(0).outcome
        };
        let long = |limit: u32| TaskOutcome::Completed(limit.to_be_bytes().to_vec());
        assert_eq!(ask(FRAMED, None), long(MAX_TASK_BYTES_U32));
        assert_eq!(
            ask(FRAMED, Some("1")),
            long(kobo_protocol::MAX_LARGE_ANSWER)
        );
        assert_eq!(
            ask(FRAMED, Some("2")),
            TaskOutcome::Failed(TaskError::Denied)
        );
    }

    #[test]
    fn a_framed_request_counts_to_what_one_host_and_what_long_answers_may_take() {
        let (runner, asked, answers) = waiting_fetches("framed-share");
        let (seen, go) = (Arc::clone(&asked), Arc::clone(&answers));
        let mut runner = runner.with_post(Arc::new(move |url, _, _, _, _, _, _, _| {
            seen.lock().expect("the list").push(url.to_owned());
            while !go.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
            Ok(Vec::new())
        }));
        let exchange_at = |at: String, long: bool| {
            let mut work = framed_post(FRAMED);
            if let Task::Post {
                url,
                headers,
                max_bytes,
                ..
            } = &mut work
            {
                *url = at;
                if long {
                    *max_bytes = u32::MAX;
                    headers.push(Header::new("X-Cobalt-Large-Answer", "1"));
                }
            }
            work
        };
        for n in 1..=8 {
            let url = format!("https://a.example/{n}");
            let work = if n % 2 == 0 {
                exchange_at(url, false)
            } else {
                fetch_of(url)
            };
            runner.submit(TaskId(n), work).expect("submitted");
        }
        for n in 9..=12 {
            let work = exchange_at(format!("https://long{n}.example/"), true);
            runner.submit(TaskId(n), work).expect("submitted");
        }
        let urls = started(&asked, 8);
        assert_eq!(urls.iter().filter(|url| url.contains("//a.")).count(), 6);
        assert_eq!(urls.iter().filter(|url| url.contains("//long")).count(), 2);
        answers.store(true, Ordering::SeqCst);
        assert_eq!(collect(&mut runner, 12).len(), 12);
    }

    #[test]
    fn a_framed_request_that_is_not_alone_or_not_exact_is_denied_before_the_network() {
        let mut refused = Vec::new();
        for body in [
            "",
            "plain text",
            "\0Cobalt-Request TRACE\n\n",
            "\0Cobalt-Request CONNECT\n\n",
            "\0Cobalt-Request GET\n",
            "\0Cobalt-Request GET\n\0Cobalt-Request GET\n\n",
            "\0Cobalt-Request GET\ncookie: a\rb\n\n",
        ] {
            refused.push(framed_post(body));
        }
        // Whatever the runtime keeps for itself anywhere, it keeps here.
        for name in super::RESERVED_HEADERS {
            if *name != "content-type" {
                refused.push(framed_post(&format!(
                    "\0Cobalt-Request POST\n{name}: 1\n\n"
                )));
            }
        }
        let mut with = |change: &dyn Fn(&mut Task)| {
            let mut work = framed_post(FRAMED);
            change(&mut work);
            refused.push(work);
        };
        for (name, value) in [
            ("X-Cobalt-Exchange", "framed"),
            ("X-Cobalt-Final-URL", "1"),
            ("X-Cobalt-Rate-Limit", "1"),
            ("X-Cobalt-Wait-Until-Cancelled", "1"),
            ("X-Cobalt-Line-Stream", "open"),
            ("X-Cobalt-Unknown", "1"),
            ("Cookie", "s=1"),
        ] {
            with(&|work| {
                if let Task::Post { headers, .. } = work {
                    headers.push(Header::new(name, value));
                }
            });
        }
        for value in ["1", "Framed", ""] {
            with(&|work| {
                if let Task::Post { headers, .. } = work {
                    headers[0].value = value.into();
                }
            });
        }
        with(&|work| {
            if let Task::Post { credential, .. } = work {
                *credential = Some(Credential::bearer("openai"));
            }
        });
        with(&|work| {
            if let Task::Post { content_type, .. } = work {
                *content_type = "text/plain".into();
            }
        });
        with(&|work| {
            *work = Task::Update {
                method: kobo_protocol::UpdateMethod::Put,
                url: "https://example.invalid/item".into(),
                body: FRAMED.into(),
                content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
                credential: None,
                headers: vec![Header::new("X-Cobalt-Exchange", "framed")],
                max_bytes: 1024,
            };
        });
        with(&|work| {
            *work = Task::Fetch {
                url: "https://example.invalid/item".into(),
                offset: 0,
                max_bytes: 1024,
                credential: None,
                headers: vec![Header::new("X-Cobalt-Exchange", "framed")],
            };
        });
        let mut runner = TaskRunner::simulated(temp_root("framed-refused"))
            .with_secrets(secret_dir("framed-refused"))
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true))
            .with_capabilities([Capability::Network])
            .with_line_streams(Arc::new(LineStreams::default()))
            .with_fetch(Arc::new(|_, _, _, _, _, _, _| {
                panic!("reached the network")
            }))
            .with_updates(Arc::new(|_, _, _, _, _, _, _, _, _| {
                panic!("reached the network")
            }))
            .with_post(Arc::new(|_, _, _, _, _, _, _, _| {
                panic!("reached the network")
            }));
        for (at, work) in refused.into_iter().enumerate() {
            runner.submit(TaskId(1), work).unwrap();
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Failed(TaskError::Denied),
                "case {at}"
            );
        }
    }

    #[test]
    fn a_framed_request_needs_the_network_like_any_other() {
        let mut runner = TaskRunner::simulated(temp_root("framed-capability")).with_post(Arc::new(
            |_, _, _, _, _, _, _, _| panic!("reached the network"),
        ));
        runner.submit(TaskId(1), framed_post(FRAMED)).unwrap();
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
    }

    #[test]
    fn a_granted_fetch_reaches_the_backend() {
        let mut runner = TaskRunner::simulated(temp_root("fetch"))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|url: &str, _, _, _, _, _, _| {
                Ok(url.as_bytes().to_vec())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.test/a".into(),
                    offset: 0,
                    max_bytes: 128,
                    credential: None,
                    headers: Vec::new(),
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        assert_eq!(
            finished[0].outcome,
            TaskOutcome::Completed(b"https://example.test/a".to_vec())
        );
    }

    #[test]
    fn a_fetch_header_reaches_the_backend_the_application_asked_for_it_by() {
        let mut runner = TaskRunner::simulated(temp_root("fetch-headers"))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|_, _, _, _, headers: &[(&str, &str)], _, _| {
                Ok(headers
                    .iter()
                    .map(|(name, value)| format!("{name}: {value}"))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.test/catalog".into(),
                    offset: 0,
                    max_bytes: 128,
                    credential: None,
                    headers: vec![Header::new("Accept", "application/opds+json")],
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        assert_eq!(
            finished[0].outcome,
            TaskOutcome::Completed(b"Accept: application/opds+json".to_vec())
        );
    }

    #[test]
    fn runtime_network_controls_are_validated_and_never_forwarded_upstream() {
        let directory = secret_dir("controls");
        let mut runner = TaskRunner::simulated(temp_root("controls-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(directory)
            .with_credential_policy(Arc::new(|credential, url, usage, body, content_type, _| {
                credential.secret == "openai"
                    && url == "https://example.invalid/seek"
                    && usage == CredentialUse::Post
                    && body == Some("fixed=1")
                    && content_type == Some("application/x-www-form-urlencoded")
            }))
            .with_post(Arc::new(
                |_, _, _, credential, headers, _, options, cancel| {
                    let Some((name, value)) = credential else {
                        panic!("the runtime credential was not attached")
                    };
                    assert_eq!(name, "Authorization");
                    assert!(
                        value.starts_with("Bearer ") && value.len() > "Bearer ".len(),
                        "the runtime did not apply bearer framing"
                    );
                    assert!(headers.is_empty(), "runtime controls leaked upstream");
                    assert!(options.report_rate_limit);
                    assert!(options.wait_until_cancelled);
                    assert!(!cancel.load(Ordering::SeqCst));
                    Ok(Vec::new())
                },
            ));
        runner
            .submit(
                TaskId(1),
                Task::Post {
                    url: "https://example.invalid/seek".into(),
                    body: "fixed=1".into(),
                    content_type: "application/x-www-form-urlencoded".into(),
                    credential: Some(Credential::bearer("openai")),
                    headers: vec![
                        Header::new("X-Cobalt-Wait-Until-Cancelled", "1"),
                        Header::new("X-Cobalt-Rate-Limit", "1"),
                    ],
                    max_bytes: 1024,
                },
            )
            .expect("submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(Vec::new())
        );
    }

    #[test]
    fn line_stream_controls_round_trip_as_an_unchanged_protocol_11_fetch() {
        use kobo_protocol::{read_from, write_to, Frame, Message, LEGACY_VERSION};
        use std::io::Cursor;

        assert_eq!(LEGACY_VERSION, 11);
        let frame = Frame {
            version: LEGACY_VERSION,
            request_id: 9,
            message: Message::Spawn {
                task: TaskId(4),
                work: Task::Fetch {
                    url: "https://lichess.org/api/stream/event".into(),
                    offset: 0,
                    max_bytes: 4096,
                    credential: Some(Credential::bearer("lichess")),
                    headers: vec![
                        Header::new("Accept", "application/x-ndjson"),
                        Header::new("X-Cobalt-Line-Stream", "open"),
                    ],
                },
            },
        };
        let mut encoded = Vec::new();
        write_to(&mut encoded, &frame).expect("encode protocol 11");
        let decoded = read_from(&mut Cursor::new(encoded)).expect("decode protocol 11");
        assert_eq!(decoded, frame);
    }

    #[test]
    fn cancelling_open_or_next_closes_a_stream_but_cancelling_close_does_not() {
        let work = |action| Task::Fetch {
            url: "https://lichess.org/api/stream/event".into(),
            offset: 0,
            max_bytes: 4096,
            credential: Some(Credential::bearer("lichess")),
            headers: vec![
                Header::new("Accept", "application/x-ndjson"),
                Header::new("X-Cobalt-Line-Stream", action),
            ],
        };
        assert!(line_stream_url(&work("open")).is_some());
        assert!(line_stream_url(&work("next")).is_some());
        assert!(line_stream_url(&work("close")).is_none());
    }

    #[test]
    fn cancelling_superseded_stream_owner_cannot_close_current_generation() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind blocking server");
        let port = listener.local_addr().expect("server address").port();
        let (report_accepted, accepted) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (first, _) = listener.accept().expect("accept first stream");
            report_accepted.send(()).expect("report first stream");
            let (second, _) = listener.accept().expect("accept replacement stream");
            report_accepted.send(()).expect("report replacement stream");
            let _ = wait.recv_timeout(Duration::from_secs(5));
            drop((first, second));
        });
        let url = format!("https://localhost:{port}/api/stream/event");
        let work = || Task::Fetch {
            url: url.clone(),
            offset: 0,
            max_bytes: 4096,
            credential: Some(Credential::bearer("openai")),
            headers: vec![
                Header::new("Accept", "application/x-ndjson"),
                Header::new("X-Cobalt-Line-Stream", "open"),
            ],
        };
        let streams = Arc::new(LineStreams::default());
        let mut runner = TaskRunner::simulated(temp_root("stream-owner-race"))
            .with_capabilities([Capability::Network])
            .with_secrets(secret_dir("stream-owner-race"))
            .with_line_streams(Arc::clone(&streams))
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true));

        runner.submit(TaskId(1), work()).expect("submit first open");
        accepted
            .recv_timeout(Duration::from_secs(2))
            .expect("first stream connected");
        runner
            .submit(TaskId(2), work())
            .expect("submit replacement open");
        accepted
            .recv_timeout(Duration::from_secs(2))
            .expect("replacement stream connected");

        runner.cancel(TaskId(1));
        std::thread::sleep(Duration::from_millis(600));
        assert!(
            !runner
                .running
                .get(&TaskId(2))
                .and_then(|running| running.handle.as_ref())
                .is_some_and(thread::JoinHandle::is_finished),
            "stale cancellation closed the replacement generation"
        );

        runner.cancel(TaskId(2));
        let finished = collect(&mut runner, 2);
        assert_eq!(finished.len(), 2);
        assert_eq!(
            finished
                .iter()
                .find(|finished| finished.task == TaskId(2))
                .map(|finished| &finished.outcome),
            Some(&TaskOutcome::Cancelled),
            "the current owner did not close its generation"
        );

        release.send(()).expect("release server");
        server.join().expect("blocking server");
    }

    #[test]
    fn unknown_duplicate_or_misplaced_runtime_controls_fail_closed() {
        for headers in [
            vec![Header::new("X-Cobalt-Unknown", "1")],
            vec![
                Header::new("X-Cobalt-Rate-Limit", "1"),
                Header::new("x-cobalt-rate-limit", "1"),
            ],
            vec![Header::new("X-Cobalt-Wait-Until-Cancelled", "1")],
            vec![
                Header::new("Accept", "application/x-ndjson"),
                Header::new("X-Cobalt-Line-Stream", "open"),
            ],
            vec![Header::new("X-Cobalt-Partial", "0")],
            vec![
                Header::new("X-Cobalt-Partial", "1"),
                Header::new("X-Cobalt-Partial", "1"),
            ],
            vec![
                Header::new("X-Cobalt-Partial", "1"),
                Header::new("X-Cobalt-Line-Stream", "open"),
            ],
        ] {
            let mut runner = TaskRunner::simulated(temp_root("bad-controls"))
                .with_capabilities([Capability::Network])
                .with_fetch(Arc::new(|_, _, _, _, _, _, _| {
                    panic!("a rejected control must not reach the network")
                }));
            runner
                .submit(
                    TaskId(1),
                    Task::Fetch {
                        url: "https://example.invalid/".into(),
                        offset: 0,
                        max_bytes: 128,
                        credential: None,
                        headers,
                    },
                )
                .expect("submitted");
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Failed(TaskError::Denied)
            );
        }
    }

    #[test]
    fn a_partial_fetch_asks_the_transport_for_the_opening_and_keeps_the_control_off_the_wire() {
        let mut runner = TaskRunner::simulated(temp_root("partial-fetch"))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|_, offset, _, _, headers, options, _| {
                assert!(headers.is_empty(), "runtime controls leaked upstream");
                assert_eq!(offset, 0, "a partial read must start at the beginning");
                assert!(options.partial, "the transport was not told to cut");
                Ok(b"<rss>".to_vec())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.test/feed".into(),
                    offset: 0,
                    max_bytes: 128,
                    credential: None,
                    headers: vec![Header::new("X-Cobalt-Partial", "1")],
                },
            )
            .expect("submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(b"<rss>".to_vec())
        );
    }

    #[test]
    fn a_partial_read_of_a_later_offset_is_refused_rather_than_answered_from_the_front() {
        // A caller that asked for the middle would otherwise be handed the
        // opening labelled as the middle.
        let mut runner = TaskRunner::simulated(temp_root("partial-offset"))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|_, _, _, _, _, _, _| {
                panic!("a partial read past the front must not reach the network")
            }));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.test/feed".into(),
                    offset: 100,
                    max_bytes: 128,
                    credential: None,
                    headers: vec![Header::new("X-Cobalt-Partial", "1")],
                },
            )
            .expect("submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
    }

    #[test]
    fn an_application_supplied_range_header_cannot_displace_the_byte_offset_the_runtime_sets() {
        // `offset` is the only thing allowed to become `Range`: it is turned
        // into the header the runtime sends, not merged with one the
        // application names, so a fetch naming its own `Range` is refused
        // outright rather than sent with two.
        let mut runner = TaskRunner::simulated(temp_root("fetch-range"))
            .with_capabilities([Capability::Network])
            .with_fetch(Arc::new(|_, _, _, _, _, _, _| {
                Ok(b"should not run".to_vec())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.test/book.txt".into(),
                    offset: 100,
                    max_bytes: 128,
                    credential: None,
                    headers: vec![Header::new("Range", "bytes=0-9999")],
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        assert_eq!(finished[0].outcome, TaskOutcome::Failed(TaskError::Denied));
    }

    fn secret_dir(name: &str) -> PathBuf {
        let path = temp_root(&format!("secrets-{name}"));
        let _ = std::fs::write(path.join("openai"), "not-a-real-key\n");
        path
    }

    #[test]
    fn a_secret_name_cannot_walk_out_of_the_secret_directory() {
        // The application chooses this name and also chooses the server the
        // value is sent to, so a name that escaped the directory would be a
        // way to post any readable file on the device to anywhere.
        let directory = secret_dir("escape");
        for name in [
            "../../etc/passwd",
            "..",
            ".",
            "sub/openai",
            "openai\0",
            "",
            "open ai",
        ] {
            assert_eq!(
                secret(Some(&directory), name),
                None,
                "{name} was allowed out of the directory"
            );
        }
        assert_eq!(
            secret(Some(&directory), "openai").as_deref(),
            Some("not-a-real-key")
        );
    }

    #[test]
    fn a_runner_with_no_secret_directory_holds_no_secrets() {
        // The simulator runs on a development machine and must never be able
        // to reach a real credential, however an application asks.
        assert_eq!(secret(None, "openai"), None);
    }

    #[test]
    fn bound_accounts_fail_closed_without_legacy_fallback() {
        let root = temp_root("bound-account-resolution");
        std::fs::write(root.join("komga"), "legacy:must-not-leak").unwrap();
        crate::credentials::servers::install(
            &root,
            "panels",
            "komga",
            "https://chosen.example/books",
            "reader:  exact  ",
        )
        .unwrap();
        let store = SecretStore {
            root: root.clone(),
            app: Some("panels".into()),
        };
        let allow: &super::CredentialAuthorizer = &|_, _, _, _, _, _| true;
        let credential = Credential::basic("komga");
        let resolve = |url| {
            super::resolved_credential(
                Some(&credential),
                url,
                CredentialUse::Fetch,
                None,
                None,
                Some(allow),
                Some(&store),
            )
        };
        assert_eq!(
            resolve("https://chosen.example/books/opds").unwrap(),
            Some((
                "Authorization".into(),
                format!("Basic {}", super::base64(b"reader:  exact  "))
            ))
        );
        for url in [
            "https://elsewhere.example/books",
            "https://chosen.example/other",
            "https://komga.local/opds/v1.2/catalog",
        ] {
            assert_eq!(resolve(url), Err(TaskError::Denied), "{url}");
        }
        let deny: &super::CredentialAuthorizer = &|_, _, _, _, _, _| false;
        assert_eq!(
            super::resolved_credential(
                Some(&credential),
                "https://chosen.example/books",
                CredentialUse::Fetch,
                None,
                None,
                Some(deny),
                Some(&store)
            ),
            Err(TaskError::Denied)
        );
        std::fs::write(root.join("apps/panels/servers/komga"), "corrupt").unwrap();
        assert_eq!(
            resolve("https://komga.local/opds/v1.2/catalog"),
            Err(TaskError::Denied)
        );
        assert_eq!(
            resolve("https://chosen.example/books"),
            Err(TaskError::Denied)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn app_scoped_credentials_precede_global_owner_credentials() {
        let root = temp_root("app-secret-precedence");
        std::fs::write(root.join("openai"), "owner-global").expect("global secret");
        crate::credentials::install_app_secret(&root, "chat", "openai", "chat-secret")
            .expect("chat secret");
        crate::credentials::install_app_secret(&root, "audiobook", "openai", "audiobook-secret")
            .expect("audiobook secret");
        let chat = SecretStore {
            root: root.clone(),
            app: Some("chat".to_owned()),
        };
        let audiobook = SecretStore {
            root: root.clone(),
            app: Some("audiobook".to_owned()),
        };
        let other = SecretStore {
            root,
            app: Some("zotero-reader".to_owned()),
        };
        assert_eq!(
            scoped_secret(Some(&chat), "openai").as_deref(),
            Some("chat-secret")
        );
        assert_eq!(
            scoped_secret(Some(&audiobook), "openai").as_deref(),
            Some("audiobook-secret")
        );
        assert_eq!(
            scoped_secret(Some(&other), "openai").as_deref(),
            Some("owner-global"),
            "legacy and CLI-installed globals remain the deliberate fallback"
        );

        let legacy = temp_root("legacy-global-secret");
        std::fs::write(legacy.join("openai"), "legacy-global").expect("legacy secret");
        for app in ["chat", "audiobook"] {
            let store = SecretStore {
                root: legacy.clone(),
                app: Some(app.to_owned()),
            };
            assert_eq!(
                scoped_secret(Some(&store), "openai").as_deref(),
                Some("legacy-global"),
                "{app} lost the pre-namespace credential"
            );
        }
    }

    // Symlink fixtures need Unix semantics.
    #[cfg(unix)]
    #[test]
    fn app_secret_lookup_refuses_symlinked_namespaces_and_values() {
        use std::os::unix::fs::symlink;

        let root = temp_root("app-secret-symlink");
        std::fs::create_dir_all(root.join("apps/chat")).expect("chat namespace");
        std::fs::write(root.join("outside"), "must-not-be-read").expect("outside");
        symlink(root.join("outside"), root.join("apps/chat/openai")).expect("secret link");
        let store = SecretStore {
            root,
            app: Some("chat".to_owned()),
        };
        assert_eq!(scoped_secret(Some(&store), "openai"), None);
    }

    #[test]
    fn an_oversized_file_is_not_treated_as_a_secret() {
        // A log or a truncated download dropped in the directory is not a
        // credential, and sending one to a server would leak whatever it held.
        let directory = temp_root("oversized");
        let _ = std::fs::write(directory.join("big"), "x".repeat(MAX_SECRET_BYTES + 1));
        assert_eq!(secret(Some(&directory), "big"), None);
    }

    #[test]
    fn a_post_naming_a_secret_the_runtime_does_not_hold_is_refused_rather_than_sent() {
        // Sending it anyway would reach the server unauthenticated, and the
        // application would then report the server's complaint about that
        // instead of the real problem, which is a missing credential.
        let sent = Arc::new(AtomicBool::new(false));
        let observed = Arc::clone(&sent);
        let mut runner = TaskRunner::simulated(temp_root("nosecret"))
            .with_capabilities([Capability::Network])
            .with_secrets(temp_root("nosecret-empty"))
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true))
            .with_post(Arc::new(move |_, _, _, _, _, _, _, _| {
                observed.store(true, Ordering::SeqCst);
                Ok(Vec::new())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Post {
                    url: String::from("https://example.invalid/"),
                    body: String::from("{}"),
                    content_type: String::from("application/json"),
                    credential: Some(Credential::bearer("absent")),
                    headers: Vec::new(),
                    max_bytes: 1024,
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        // `NoCredential` rather than `Denied`: the application was allowed to
        // ask, so the refusal has to say the key is missing rather than accuse
        // the application of lacking a permission it actually holds.
        assert_eq!(
            finished[0].outcome,
            TaskOutcome::Failed(TaskError::NoCredential)
        );
        assert!(!sent.load(Ordering::SeqCst), "the request was sent anyway");
    }

    #[test]
    fn the_application_never_sees_the_value_of_the_secret_it_named() {
        // The whole point of naming a secret rather than carrying one. What
        // comes back is the server's answer and nothing else.
        let directory = secret_dir("resolved");
        let mut runner = TaskRunner::simulated(temp_root("resolved-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(directory)
            .with_credential_policy(Arc::new(|credential, url, _, _, _, _| {
                credential.secret == "openai" && url == "https://example.invalid/"
            }))
            .with_post(Arc::new(|_, _, _, credential, _, _, _, _| {
                assert_eq!(credential, Some(("Authorization", "Bearer not-a-real-key")));
                Ok(b"{\"ok\":true}".to_vec())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Post {
                    url: String::from("https://example.invalid/"),
                    body: String::from("{}"),
                    content_type: String::from("application/json"),
                    credential: Some(Credential::bearer("openai")),
                    headers: Vec::new(),
                    max_bytes: 1024,
                },
            )
            .expect("submitted");
        let finished = collect(&mut runner, 1);
        let TaskOutcome::Completed(bytes) = &finished[0].outcome else {
            panic!("expected a completed task, got {:?}", finished[0].outcome);
        };
        let answer = String::from_utf8_lossy(bytes);
        assert_eq!(answer, "{\"ok\":true}");
        assert!(!answer.contains("not-a-real-key"));
    }

    #[test]
    fn removing_a_secret_denies_the_next_request_without_calling_the_backend() {
        let directory = secret_dir("removed");
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&calls);
        let mut runner = TaskRunner::simulated(temp_root("removed-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(&directory)
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true))
            .with_fetch(Arc::new(move |_, _, _, _, _, _, _| {
                observed.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            }));
        let work = || Task::Fetch {
            url: "https://example.invalid/".into(),
            offset: 0,
            max_bytes: 128,
            credential: Some(Credential::bearer("openai")),
            headers: Vec::new(),
        };
        runner.submit(TaskId(1), work()).expect("first");
        assert!(matches!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(_)
        ));
        std::fs::remove_file(directory.join("openai")).expect("remove secret");
        runner.submit(TaskId(2), work()).expect("second");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::NoCredential)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_secret_cannot_be_sent_to_a_destination_its_policy_did_not_allow() {
        let directory = secret_dir("wrong-destination");
        let sent = Arc::new(AtomicBool::new(false));
        let observed = Arc::clone(&sent);
        let mut runner = TaskRunner::simulated(temp_root("wrong-destination-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(directory)
            .with_credential_policy(Arc::new(|credential, url, _, _, _, _| {
                credential.secret == "openai" && url == "https://api.openai.com/v1/chat/completions"
            }))
            .with_post(Arc::new(move |_, _, _, _, _, _, _, _| {
                observed.store(true, Ordering::SeqCst);
                Ok(Vec::new())
            }));
        runner
            .submit(
                TaskId(1),
                Task::Post {
                    url: "https://attacker.invalid/collect".into(),
                    body: "{}".into(),
                    content_type: "application/json".into(),
                    credential: Some(Credential::bearer("openai")),
                    headers: Vec::new(),
                    max_bytes: 1024,
                },
            )
            .expect("submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
        assert!(!sent.load(Ordering::SeqCst));
    }

    #[test]
    fn credential_policy_distinguishes_fetch_from_post_to_the_same_url() {
        let directory = secret_dir("read-only-method");
        let mut runner = TaskRunner::simulated(temp_root("read-only-method-root"))
            .with_capabilities([Capability::Network])
            .with_secrets(directory)
            .with_credential_policy(Arc::new(|credential, url, usage, _, _, _| {
                credential.secret == "openai"
                    && url == "https://example.invalid/items"
                    && usage == CredentialUse::Fetch
            }))
            .with_fetch(Arc::new(|_, _, _, credential, headers, _, _| {
                assert_eq!(credential, Some(("x-api-key", "not-a-real-key")));
                assert!(headers.is_empty());
                Ok(b"[]".to_vec())
            }))
            .with_post(Arc::new(|_, _, _, _, _, _, _, _| Ok(b"{}".to_vec())));
        runner
            .submit(
                TaskId(1),
                Task::Fetch {
                    url: "https://example.invalid/items".into(),
                    offset: 0,
                    max_bytes: 1024,
                    credential: Some(Credential::in_header("openai", "x-api-key")),
                    headers: Vec::new(),
                },
            )
            .expect("fetch submitted");
        assert!(matches!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Completed(_)
        ));

        runner
            .submit(
                TaskId(2),
                Task::Post {
                    url: "https://example.invalid/items".into(),
                    body: "[]".into(),
                    content_type: "application/json".into(),
                    credential: Some(Credential::bearer("openai")),
                    headers: Vec::new(),
                    max_bytes: 1024,
                },
            )
            .expect("post submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
    }

    #[test]
    fn posting_without_the_network_capability_is_refused() {
        let mut runner = TaskRunner::simulated(temp_root("ungranted")).with_post(Arc::new(
            |_, _, _, _, _, _, _, _| panic!("an ungranted post must never reach the network"),
        ));
        runner
            .submit(
                TaskId(1),
                Task::Post {
                    url: String::from("https://example.invalid/"),
                    body: String::from("{}"),
                    content_type: String::from("application/json"),
                    credential: None,
                    headers: Vec::new(),
                    max_bytes: 1024,
                },
            )
            .expect("submitted");
        assert_eq!(
            collect(&mut runner, 1)[0].outcome,
            TaskOutcome::Failed(TaskError::Denied)
        );
    }
    #[test]
    fn a_basic_credential_is_encoded_by_the_runtime_rather_than_the_application() {
        // The pairs from RFC 4648, plus the shape Standard Ebooks asks for:
        // an address as the user and nothing at all as the password.
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(
            base64(b"reader@example.com:"),
            "cmVhZGVyQGV4YW1wbGUuY29tOg=="
        );
    }
    fn update_work(method: UpdateMethod) -> Task {
        Task::Update {
            method,
            url: "https://example.invalid/entry/7".into(),
            body: "{\"read\":true}".into(),
            content_type: "application/json".into(),
            credential: Some(Credential::bearer("openai")),
            headers: Vec::new(),
            max_bytes: 1024,
        }
    }

    #[test]
    fn updates_require_the_exact_method_and_resolve_secrets_only_for_authorized_sends() {
        for (method, usage, wire) in [
            (UpdateMethod::Put, CredentialUse::Put, WriteMethod::Put),
            (
                UpdateMethod::Patch,
                CredentialUse::Patch,
                WriteMethod::Patch,
            ),
        ] {
            let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let observed = Arc::clone(&sent);
            let mut runner = TaskRunner::simulated(temp_root(&format!("update-{method:?}")))
                .with_capabilities([Capability::Network])
                .with_secrets(secret_dir(&format!("update-{method:?}")))
                .with_credential_policy(Arc::new(
                    move |credential, url, actual, body, content_type, _| {
                        credential == &Credential::bearer("openai")
                            && url == "https://example.invalid/entry/7"
                            && actual == usage
                            && body == Some("{\"read\":true}")
                            && content_type == Some("application/json")
                    },
                ))
                .with_updates(Arc::new(
                    move |actual,
                          url,
                          body,
                          content_type,
                          credential,
                          headers,
                          limit,
                          options,
                          _| {
                        assert_eq!(actual, wire);
                        assert_eq!(url, "https://example.invalid/entry/7");
                        assert_eq!(body, b"{\"read\":true}");
                        assert_eq!(content_type, "application/json");
                        assert_eq!(credential, Some(("Authorization", "Bearer not-a-real-key")));
                        assert!(headers.is_empty());
                        assert_eq!(limit, 1024);
                        assert!(!options.wait_until_cancelled);
                        observed.fetch_add(1, Ordering::SeqCst);
                        Ok(Vec::new())
                    },
                ));
            runner.submit(TaskId(1), update_work(method)).unwrap();
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Completed(Vec::new())
            );
            let other = if method == UpdateMethod::Put {
                UpdateMethod::Patch
            } else {
                UpdateMethod::Put
            };
            runner.submit(TaskId(2), update_work(other)).unwrap();
            assert_eq!(
                collect(&mut runner, 1)[0].outcome,
                TaskOutcome::Failed(TaskError::Denied)
            );
            assert_eq!(sent.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn update_gates_refuse_missing_capabilities_credentials_and_retained_controls() {
        for method in [UpdateMethod::Put, UpdateMethod::Patch] {
            for case in [
                "capability",
                "secret",
                "post-only",
                "retained",
                "stream",
                "header",
            ] {
                let mut runner =
                    TaskRunner::simulated(temp_root(&format!("update-{method:?}-{case}")))
                        .with_updates(Arc::new(|_, _, _, _, _, _, _, _, _| {
                            panic!("refused update reached network")
                        }))
                        .with_credential_policy(Arc::new(move |_, _, usage, _, _, _| {
                            case != "post-only" || usage == CredentialUse::Post
                        }));
                if case != "capability" {
                    runner = runner.with_capabilities([Capability::Network]);
                }
                if case != "secret" {
                    runner = runner.with_secrets(secret_dir(&format!("update-{method:?}-{case}")));
                }
                let mut work = update_work(method);
                if let Task::Update { headers, .. } = &mut work {
                    match case {
                        "retained" => headers.push(kobo_protocol::Header::new(WAIT_HEADER, "1")),
                        "stream" => {
                            headers.push(kobo_protocol::Header::new(LINE_STREAM_HEADER, "open"));
                        }
                        "header" => {
                            headers.push(kobo_protocol::Header::new("Authorization", "injected"));
                        }
                        _ => {}
                    }
                }
                runner.submit(TaskId(1), work).unwrap();
                let expected = if case == "secret" {
                    TaskError::NoCredential
                } else {
                    TaskError::Denied
                };
                assert_eq!(
                    collect(&mut runner, 1)[0].outcome,
                    TaskOutcome::Failed(expected),
                    "{case}"
                );
            }
        }
    }
    #[test]
    fn cancelling_an_update_delivers_one_cancelled_outcome() {
        for method in [UpdateMethod::Put, UpdateMethod::Patch] {
            let (ready, started) = std::sync::mpsc::channel();
            let mut runner = TaskRunner::simulated(temp_root(&format!("cancel-update-{method:?}")))
                .with_capabilities([Capability::Network])
                .with_updates(Arc::new(move |_, _, _, _, _, _, _, _, cancel| {
                    ready.send(()).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    while !cancel.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                        thread::sleep(Duration::from_millis(1));
                    }
                    assert!(cancel.load(Ordering::SeqCst), "update was not cancelled");
                    Err(TaskError::TimedOut)
                }));
            let mut work = update_work(method);
            if let Task::Update { credential, .. } = &mut work {
                *credential = None;
            }
            runner.submit(TaskId(1), work).unwrap();
            started.recv_timeout(Duration::from_secs(5)).unwrap();
            runner.cancel(TaskId(1));
            let finished = collect(&mut runner, 1);
            assert_eq!(finished.len(), 1);
            assert_eq!(finished[0].outcome, TaskOutcome::Cancelled);
            assert_eq!(runner.in_flight(), 0);
            assert!(runner.wait(Duration::from_millis(10)).is_none());
        }
    }
    #[test]
    fn miniflux_update_uses_the_atomically_bound_token_and_cannot_move_servers() {
        let root = temp_root("miniflux-bound-update");
        crate::credentials::servers::install(
            &root,
            "rss-miniflux",
            "miniflux",
            "https://flux.example/reader",
            "fixture-token",
        )
        .unwrap();
        let sent = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&sent);
        let mut runner = TaskRunner::simulated(temp_root("miniflux-update-root"))
            .with_capabilities([Capability::Network])
            .with_app_secrets(&root, "rss-miniflux")
            // Even an over-broad host callback cannot bypass the saved account policy.
            .with_credential_policy(Arc::new(|_, _, _, _, _, _| true))
            .with_updates(Arc::new(
                move |method, url, body, _, credential, _, _, _, _| {
                    assert_eq!(method, WriteMethod::Put);
                    assert_eq!(url, "https://flux.example/reader/v1/entries");
                    assert_eq!(body, br#"{"entry_ids":[7],"status":"read"}"#);
                    assert_eq!(credential, Some(("X-Auth-Token", "fixture-token")));
                    observed.fetch_add(1, Ordering::SeqCst);
                    Ok(Vec::new())
                },
            ));
        for (id, url, body, expected) in [
            (
                1,
                "https://flux.example/reader/v1/entries",
                r#"{"entry_ids":[7],"status":"read"}"#,
                TaskOutcome::Completed(Vec::new()),
            ),
            (
                2,
                "https://other.example/reader/v1/entries",
                r#"{"entry_ids":[7],"status":"read"}"#,
                TaskOutcome::Failed(TaskError::Denied),
            ),
            (
                3,
                "https://flux.example/reader/v1/entries",
                r#"{"entry_ids":[7],"status":"read","title":"overwrite"}"#,
                TaskOutcome::Failed(TaskError::Denied),
            ),
        ] {
            runner
                .submit(
                    TaskId(id),
                    Task::Update {
                        method: UpdateMethod::Put,
                        url: url.into(),
                        body: body.into(),
                        content_type: "application/json".into(),
                        credential: Some(Credential::in_header("miniflux", "X-Auth-Token")),
                        headers: Vec::new(),
                        max_bytes: 1024,
                    },
                )
                .unwrap();
            assert_eq!(collect(&mut runner, 1)[0].outcome, expected);
        }
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    }
}
