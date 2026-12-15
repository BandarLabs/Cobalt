//! What the printer says about itself and what it does with what it is sent.
//!
//! A sender talks to a printer in requests: what are you, would you take
//! this, here is a job, here is its document, how is it going. This answers
//! each of them from the reader's point of view. Its paper is its screen, it
//! prints in grey on one side, and a job is finished when its pages are in
//! Books.
//!
//! # Who is asked about, and when
//!
//! Anything on the network may ask what the printer is. That is how it gets
//! into a list of printers at all, and the answer says nothing the name on
//! the network did not. Sending pages is different: the first request that
//! would lead to pages being kept waits on the owner, through
//! [`crate::callers`]. A sender the owner has not answered about yet is told
//! the printer is busy, which senders take as a reason to try again, and the
//! question stays on the panel for them to come back to.
//!
//! # Whose job a job is
//!
//! A job's name is the title of what somebody printed. Another device on
//! the network has no business reading it, so a job is shown only to the
//! sender that made it, and to anyone else it does not exist.

use super::ipp::{self, operation, status, Request, Response, Value};
use super::raster::{Fault, Limits, Pages};
use super::store::{Added, Pile};
use crate::callers::{Caller, Desk, Verdict};
use kobo_protocol::printed::{self, Document};
use std::io::Read;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a request waits for the owner before the sender is told to try
/// again. Short of the half minute after which senders tend to give up on a
/// printer that has gone quiet.
pub const ADMIT_WAIT: Duration = Duration::from_secs(20);
/// How many jobs are remembered, finished ones included.
const MAX_JOBS: usize = 16;
/// How long a job may wait for its document before it is given up.
const DOCUMENT_WAIT: Duration = Duration::from_secs(300);
/// The finest the pages are asked for, in dots per inch. The panel is about
/// this fine, so a page sent at this size is a page of the panel's pixels.
const DOTS_PER_INCH: u32 = 300;
/// The largest page a sender may describe. Larger than any paper a sender
/// would fall back to at twice the resolution asked for.
const MAX_SENT_WIDTH: u32 = 10_000;
const MAX_SENT_HEIGHT: u32 = 15_000;
/// The formats documents are taken in. The last is a sender saying it will
/// not say, which is fine: the document's first bytes do.
const FORMATS: [&str; 3] = ["image/pwg-raster", "image/urf", "application/octet-stream"];

/// What the printer is called and how large its pages are.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    /// The name in a list of printers.
    pub name: String,
    /// Sixteen bytes that are this printer's and no other's, so a sender
    /// that has seen it before knows it again under a new address.
    pub id: [u8; 16],
    /// The panel, in pixels, the way a page is read: across and down.
    pub panel: (u32, u32),
}

impl Identity {
    /// The identifier as senders write it.
    #[must_use]
    pub fn uuid(&self) -> String {
        let mut id = self.id;
        // The two marks that say the identifier was made from random bytes.
        id[6] = (id[6] & 0x0f) | 0x40;
        id[8] = (id[8] & 0x3f) | 0x80;
        let hex = super::hex(&id);
        format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    }

    /// The page, in hundredths of a millimetre, which is how senders are
    /// told a paper size. Rounded up, so a sender that turns it back into
    /// dots gets the panel's pixels and not one fewer.
    #[must_use]
    pub fn paper(&self) -> (i32, i32) {
        let hundredths = |pixels: u32| {
            i32::try_from((u64::from(pixels) * 2540).div_ceil(u64::from(DOTS_PER_INCH)))
                .unwrap_or(i32::MAX)
        };
        (hundredths(self.panel.0), hundredths(self.panel.1))
    }

    /// The paper's name, in the form senders expect of a size that is
    /// nobody's standard: what it is, then its width and height.
    #[must_use]
    pub fn paper_name(&self) -> String {
        let (across, down) = self.paper();
        format!(
            "custom_screen_{}x{}mm",
            millimetres(across),
            millimetres(down)
        )
    }

    /// What bounds a page sent to this printer.
    #[must_use]
    pub fn limits(&self) -> Limits {
        Limits {
            sent_width: MAX_SENT_WIDTH,
            sent_height: MAX_SENT_HEIGHT,
            // Up to twice the panel each way is kept, for zooming into a
            // page of small print, and never more than the page view opens.
            kept_pixels: (4 * u64::from(self.panel.0) * u64::from(self.panel.1))
                .min(kobo_image::MAX_PIXELS),
        }
    }
}

/// Hundredths of a millimetre as millimetres, without zeros nobody needs.
fn millimetres(hundredths: i32) -> String {
    let text = format!("{}.{:02}", hundredths / 100, hundredths % 100);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Where a job stands, numbered as senders are told it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stage {
    /// Made, and waiting for its document.
    Pending = 3,
    Processing = 5,
    Canceled = 7,
    Aborted = 8,
    Completed = 9,
}

impl Stage {
    const fn over(self) -> bool {
        matches!(self, Self::Canceled | Self::Aborted | Self::Completed)
    }
}

#[derive(Clone, Debug)]
struct Job {
    id: i32,
    /// The key of the caller that made it.
    owner: String,
    user: String,
    name: String,
    stage: Stage,
    reason: &'static str,
    pages: i32,
    made: Instant,
    began: Option<Instant>,
    ended: Option<Instant>,
    /// Its document is being put in Books, past the point where a cancel
    /// can still keep it out.
    publishing: bool,
}

#[derive(Debug)]
struct Jobs {
    next: i32,
    kept: Vec<Job>,
}

/// Why a document was not kept.
enum Lost {
    Read(Fault),
    Card(std::io::Error),
    Canceled,
    Empty,
}

/// The printer.
pub struct Printer {
    identity: Identity,
    pile: Pile,
    desk: Arc<Desk>,
    started: Instant,
    jobs: Mutex<Jobs>,
    /// Held while a document is read, so one page is in memory at a time
    /// however many senders print at once.
    press: Mutex<()>,
    /// Told of each document as it lands.
    arrived: Box<dyn Fn(&Document) + Send + Sync>,
    /// How long a request waits for the owner's answer.
    wait: Duration,
    /// Finds out what a sender calls itself on the network. See
    /// [`Printer::naming`].
    names: Box<dyn Fn(IpAddr) -> Option<String> + Send + Sync>,
    /// What each sender asked about so far turned out to be called, by the
    /// key its answer is kept under, so a sender that tries again while the
    /// question is up is not looked up again.
    found_names: Mutex<Vec<(String, Option<String>)>>,
}

/// How many senders' names are remembered at once.
const MAX_FOUND_NAMES: usize = 32;

impl std::fmt::Debug for Printer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Printer")
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl Printer {
    /// A printer that keeps what it is sent in `pile`, asks about senders
    /// at `desk`, and tells `arrived` of each document that lands.
    #[must_use]
    pub fn new(
        identity: Identity,
        pile: Pile,
        desk: Arc<Desk>,
        arrived: Box<dyn Fn(&Document) + Send + Sync>,
    ) -> Self {
        Self {
            identity,
            pile,
            desk,
            started: Instant::now(),
            jobs: Mutex::new(Jobs {
                next: 1,
                kept: Vec::new(),
            }),
            press: Mutex::new(()),
            arrived,
            wait: ADMIT_WAIT,
            names: Box::new(|_| None),
            found_names: Mutex::new(Vec::new()),
        }
    }

    /// The same printer, asking `names` what a new sender is called before
    /// the owner is asked about it. Without this the question names a sender
    /// by its address.
    #[must_use]
    pub fn naming(mut self, names: Box<dyn Fn(IpAddr) -> Option<String> + Send + Sync>) -> Self {
        self.names = names;
        self
    }

    /// The same printer, waiting `wait` for the owner in place of
    /// [`ADMIT_WAIT`].
    #[must_use]
    pub fn waiting(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// What the printer is called.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.identity.name
    }

    fn jobs(&self) -> std::sync::MutexGuard<'_, Jobs> {
        // A thread that panicked mid-job left the table as it was, and the
        // other jobs in it are still true.
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn seconds_since_start(&self, moment: Instant) -> i32 {
        i32::try_from(moment.saturating_duration_since(self.started).as_secs())
            .unwrap_or(i32::MAX)
            .max(1)
    }

    /// Answers one request read from `body`, which holds the request and,
    /// after it, the document when the request carries one. `peer` is who
    /// sent it and `host` is the name and port they reached the printer by.
    ///
    /// Whatever of the document this does not read is left in `body`.
    pub fn answer(&self, peer: IpAddr, host: &str, body: &mut dyn Read) -> Vec<u8> {
        let mut body = body;
        let Ok(request) = Request::read(&mut body) else {
            return Response::new((1, 1), status::BAD_REQUEST, 0).finish();
        };
        if !matches!(request.version.0, 1 | 2) {
            return Response::new((1, 1), status::VERSION_NOT_SUPPORTED, request.id).finish();
        }
        let caller = Caller::seen(
            peer,
            &request.text("requesting-user-name").unwrap_or_default(),
        );
        match request.operation {
            operation::GET_PRINTER_ATTRIBUTES => self.describe_printer(&request, host),
            operation::VALIDATE_JOB => {
                let outcome = unsuitable(&request).map_or_else(|| self.admit(&caller), Err);
                reply(&request, outcome.err().unwrap_or(status::OK)).finish()
            }
            operation::CREATE_JOB => match self
                .admit(&caller)
                .and_then(|()| self.make(&request, &caller))
            {
                Ok(id) => self.describe_job(&request, status::OK, id, host),
                Err(refusal) => reply(&request, refusal).finish(),
            },
            operation::PRINT_JOB => {
                let made = unsuitable(&request)
                    .map_or_else(|| self.admit(&caller), Err)
                    .and_then(|()| self.make(&request, &caller));
                match made {
                    Ok(id) => {
                        let outcome = self.take(id, body);
                        self.describe_job(&request, outcome, id, host)
                    }
                    Err(refusal) => reply(&request, refusal).finish(),
                }
            }
            operation::SEND_DOCUMENT => self.send_document(&request, &caller, host, body),
            operation::CLOSE_JOB | operation::GET_JOB_ATTRIBUTES => {
                match self.job_of(&request, &caller) {
                    Some(job) => self.describe_job(&request, status::OK, job.id, host),
                    None => reply(&request, status::NOT_FOUND).finish(),
                }
            }
            operation::CANCEL_JOB => {
                let outcome = match self.job_of(&request, &caller) {
                    None => status::NOT_FOUND,
                    Some(job) if self.cancel(job.id) => status::OK,
                    Some(_) => status::NOT_POSSIBLE,
                };
                reply(&request, outcome).finish()
            }
            operation::CANCEL_MY_JOBS => {
                let mine: Vec<i32> = self
                    .jobs()
                    .kept
                    .iter()
                    .filter(|job| job.owner == caller.key() && !job.stage.over())
                    .map(|job| job.id)
                    .collect();
                for id in mine {
                    let _ = self.cancel(id);
                }
                reply(&request, status::OK).finish()
            }
            operation::GET_JOBS => self.describe_jobs(&request, &caller, host),
            _ => reply(&request, status::OPERATION_NOT_SUPPORTED).finish(),
        }
    }

    /// Whether `caller` may send pages, asking the owner if they have not
    /// said. The refusal is the status the sender is answered with.
    fn admit(&self, caller: &Caller) -> Result<(), u16> {
        let body = if self.desk.decided(super::SERVICE, caller) {
            String::new()
        } else {
            super::question(&self.named(caller))
        };
        match self.desk.admit(
            super::SERVICE,
            caller,
            super::QUESTION_TITLE,
            &body,
            self.wait,
        ) {
            Verdict::Allowed => Ok(()),
            Verdict::Refused => Err(status::FORBIDDEN),
            Verdict::Unanswered => Err(status::BUSY),
        }
    }

    /// `caller` under the name it gives itself on the network, when it gives
    /// one that is fit to draw, and by its address otherwise.
    ///
    /// What a sender puts in the job is not used for this. A computer sends
    /// the login name and a phone a fixed word, and the owner found either
    /// worse than the address: neither is the name they gave the device.
    fn named(&self, caller: &Caller) -> Caller {
        let key = caller.key();
        let found = self
            .found_names
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(seen, _)| *seen == key)
            .map(|(_, name)| name.clone());
        let name = found.unwrap_or_else(|| {
            // Looked up without the list held: a sender that does not
            // answer must not keep another's question waiting.
            let name = (self.names)(caller.address)
                .map(|name| crate::callers::plain_name(&name))
                .filter(|name| !name.is_empty());
            let mut found = self
                .found_names
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if found.len() >= MAX_FOUND_NAMES {
                found.remove(0);
            }
            found.push((key, name.clone()));
            name
        });
        let mut named = caller.clone();
        named.name = name.unwrap_or_default();
        named
    }

    /// Makes a job for `caller`, waiting for its document.
    fn make(&self, request: &Request, caller: &Caller) -> Result<i32, u16> {
        let now = Instant::now();
        let mut jobs = self.jobs();
        // A job whose document never came is given up, so a sender that
        // makes jobs and walks away cannot fill the table.
        for job in &mut jobs.kept {
            if job.stage == Stage::Pending && now.duration_since(job.made) >= DOCUMENT_WAIT {
                job.stage = Stage::Aborted;
                job.reason = "aborted-by-system";
                job.ended = Some(now);
            }
        }
        while jobs.kept.len() >= MAX_JOBS {
            let Some(oldest_over) = jobs.kept.iter().position(|job| job.stage.over()) else {
                return Err(status::BUSY);
            };
            jobs.kept.remove(oldest_over);
        }
        let id = jobs.next;
        jobs.next = jobs.next.checked_add(1).unwrap_or(1);
        let name = document_name(request).unwrap_or_else(|| super::UNTITLED.to_owned());
        jobs.kept.push(Job {
            id,
            owner: caller.key(),
            user: caller.name.clone(),
            name,
            stage: Stage::Pending,
            reason: "job-incoming",
            pages: 0,
            made: now,
            began: None,
            ended: None,
            publishing: false,
        });
        Ok(id)
    }

    /// The job a request names, when it is `caller`'s.
    fn job_of(&self, request: &Request, caller: &Caller) -> Option<Job> {
        let id = request.integer("job-id").or_else(|| {
            request
                .text("job-uri")?
                .rsplit('/')
                .next()?
                .parse::<i32>()
                .ok()
        })?;
        self.jobs()
            .kept
            .iter()
            .find(|job| job.id == id && job.owner == caller.key())
            .cloned()
    }

    fn change(&self, id: i32, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.jobs().kept.iter_mut().find(|job| job.id == id) {
            change(job);
        }
    }

    /// Cancels job `id`, and says whether it was. A job that has ended, or
    /// whose document is already going into Books, is not: the sender is
    /// told it is too late rather than that a document it will find in
    /// Books was stopped.
    fn cancel(&self, id: i32) -> bool {
        let mut canceled = false;
        self.change(id, |job| {
            if !job.stage.over() && !job.publishing {
                job.stage = Stage::Canceled;
                job.reason = "job-canceled-by-user";
                job.ended = Some(Instant::now());
                canceled = true;
            }
        });
        canceled
    }

    fn send_document(
        &self,
        request: &Request,
        caller: &Caller,
        host: &str,
        body: &mut dyn Read,
    ) -> Vec<u8> {
        let Some(job) = self.job_of(request, caller) else {
            return reply(request, status::NOT_FOUND).finish();
        };
        if job.stage != Stage::Pending {
            return reply(request, status::NOT_POSSIBLE).finish();
        }
        if let Some(refusal) = unsuitable(request) {
            self.change(job.id, |job| {
                job.stage = Stage::Aborted;
                job.reason = "document-format-error";
                job.ended = Some(Instant::now());
            });
            return reply(request, refusal).finish();
        }
        // A sender that makes the job first may name the document only now,
        // with its pages, and that name is the file's.
        if let Some(name) = request
            .text("document-name")
            .and_then(|name| printed::plain_title(&name))
        {
            self.change(job.id, |job| job.name = name);
        }
        let outcome = self.take(job.id, body);
        self.describe_job(request, outcome, job.id, host)
    }

    /// Reads job `id`'s document from `body` into the pile and says how it
    /// went, as the status the sender is answered with.
    fn take(&self, id: i32, body: &mut dyn Read) -> u16 {
        let press = self.press.lock().unwrap_or_else(PoisonError::into_inner);
        let mut title = String::new();
        let mut canceled = false;
        self.change(id, |job| {
            title.clone_from(&job.name);
            if job.stage == Stage::Pending {
                job.stage = Stage::Processing;
                job.reason = "job-printing";
                job.began = Some(Instant::now());
            } else {
                canceled = true;
            }
        });
        let kept = if canceled {
            Err(Lost::Canceled)
        } else {
            self.keep(id, &title, body)
        };
        drop(press);
        let (stage, reason, outcome) = match kept {
            Ok(false) => (Stage::Completed, "job-completed-successfully", status::OK),
            // Longer than a document may be: what fitted is in Books.
            Ok(true) => (Stage::Completed, "job-completed-with-warnings", status::OK),
            Err(Lost::Canceled) => (Stage::Canceled, "job-canceled-by-user", status::OK),
            Err(Lost::Empty | Lost::Read(Fault::Format(_))) => (
                Stage::Aborted,
                "document-format-error",
                status::DOCUMENT_FORMAT_ERROR,
            ),
            Err(Lost::Read(Fault::Stream(_))) => {
                (Stage::Aborted, "job-data-insufficient", status::BAD_REQUEST)
            }
            Err(Lost::Card(error)) => {
                eprintln!("print: a document could not be kept: {error}");
                (Stage::Aborted, "aborted-by-system", status::INTERNAL_ERROR)
            }
        };
        self.change(id, |job| {
            job.stage = stage;
            job.reason = reason;
            job.ended = Some(Instant::now());
        });
        outcome
    }

    /// Keeps the document in `body` under `title`. Says whether it was cut
    /// short for being longer than a document may be.
    fn keep(&self, id: i32, title: &str, body: &mut dyn Read) -> Result<bool, Lost> {
        let mut pages = Pages::open(body, self.identity.limits()).map_err(Lost::Read)?;
        let mut writing = self
            .pile
            .begin(crate::notices::now_millis())
            .map_err(Lost::Card)?;
        let mut short = false;
        while let Some(page) = pages.next_page().map_err(Lost::Read)? {
            if matches!(writing.add(&page).map_err(Lost::Card)?, Added::Full) {
                short = true;
                break;
            }
            let mut canceled = false;
            self.change(id, |job| {
                job.pages = i32::try_from(writing.pages()).unwrap_or(i32::MAX);
                canceled = job.stage == Stage::Canceled;
            });
            if canceled {
                return Err(Lost::Canceled);
            }
        }
        if writing.pages() == 0 {
            return Err(Lost::Empty);
        }
        // A cancel can come while the last page is read, after the check
        // that follows it. Whether the document is kept or the cancel is is
        // settled here, under the same lock a cancel takes, so the sender is
        // never told a job was canceled and then finds it in Books. A cancel
        // that wins drops the pages written so far with `writing`.
        let mut canceled = false;
        self.change(id, |job| {
            canceled = job.stage == Stage::Canceled;
            job.publishing = !canceled;
        });
        if canceled {
            return Err(Lost::Canceled);
        }
        let document = writing.finish(title).map_err(Lost::Card)?;
        (self.arrived)(&document);
        Ok(short)
    }

    fn job_attributes(&self, response: &mut Response, job: &Job, host: &str) {
        let moment = |moment: Option<Instant>| {
            moment.map_or(Value::NoValue, |moment| {
                Value::Integer(self.seconds_since_start(moment))
            })
        };
        response.group(ipp::JOB);
        response.set("job-id", &[Value::Integer(job.id)]);
        response.set(
            "job-uri",
            &[Value::Uri(format!(
                "ipp://{host}/{}/{}",
                super::PATH,
                job.id
            ))],
        );
        response.set("job-printer-uri", &[Value::Uri(printer_uri(host))]);
        response.set("job-state", &[Value::Enum(job.stage as i32)]);
        response.set("job-state-reasons", &[Value::keyword(job.reason)]);
        response.set("job-name", &[Value::Name(job.name.clone())]);
        response.set(
            "job-originating-user-name",
            &[Value::Name(job.user.clone())],
        );
        response.set("time-at-creation", &[moment(Some(job.made))]);
        response.set("time-at-processing", &[moment(job.began)]);
        response.set("time-at-completed", &[moment(job.ended)]);
        response.set(
            "job-printer-up-time",
            &[Value::Integer(self.seconds_since_start(Instant::now()))],
        );
        response.set("job-impressions-completed", &[Value::Integer(job.pages)]);
        response.set("job-media-sheets-completed", &[Value::Integer(job.pages)]);
    }

    fn describe_job(&self, request: &Request, outcome: u16, id: i32, host: &str) -> Vec<u8> {
        let mut response = reply(request, outcome);
        let job = self.jobs().kept.iter().find(|job| job.id == id).cloned();
        if let Some(job) = job {
            self.job_attributes(&mut response, &job, host);
        }
        response.finish()
    }

    fn describe_jobs(&self, request: &Request, caller: &Caller, host: &str) -> Vec<u8> {
        let finished = request.text("which-jobs").as_deref() == Some("completed");
        let limit = request
            .integer("limit")
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .unwrap_or(MAX_JOBS);
        let mine: Vec<Job> = self
            .jobs()
            .kept
            .iter()
            .filter(|job| job.owner == caller.key() && job.stage.over() == finished)
            .take(limit)
            .cloned()
            .collect();
        let mut response = reply(request, status::OK);
        for job in &mine {
            self.job_attributes(&mut response, job, host);
        }
        response.finish()
    }

    fn describe_printer(&self, request: &Request, host: &str) -> Vec<u8> {
        let asked = request.texts("requested-attributes");
        let mut response = reply(request, status::OK);
        response.group(ipp::PRINTER);
        for (name, values) in self.printer_attributes(host) {
            if wanted(&asked, name) {
                response.set(name, &values);
            }
        }
        response.finish()
    }

    /// Everything the printer says about itself.
    #[allow(
        clippy::too_many_lines,
        reason = "one flat list of what the printer says, in the order a sender reads it"
    )]
    fn printer_attributes(&self, host: &str) -> Vec<(&'static str, Vec<Value>)> {
        let keyword = Value::keyword;
        let keywords = |words: &[&str]| words.iter().map(|word| keyword(word)).collect::<Vec<_>>();
        let (across, down) = self.identity.paper();
        let paper = self.identity.paper_name();
        let size = Value::Collection(vec![
            ("x-dimension".to_owned(), vec![Value::Integer(across)]),
            ("y-dimension".to_owned(), vec![Value::Integer(down)]),
        ]);
        // The page with no margins: the panel has no edge it cannot draw to.
        let sheet = Value::Collection(vec![
            ("media-size".to_owned(), vec![size.clone()]),
            ("media-top-margin".to_owned(), vec![Value::Integer(0)]),
            ("media-bottom-margin".to_owned(), vec![Value::Integer(0)]),
            ("media-left-margin".to_owned(), vec![Value::Integer(0)]),
            ("media-right-margin".to_owned(), vec![Value::Integer(0)]),
            ("media-source".to_owned(), vec![keyword("main")]),
            ("media-type".to_owned(), vec![keyword("stationery")]),
        ]);
        let (working, waiting) = {
            let jobs = self.jobs();
            (
                jobs.kept.iter().any(|job| job.stage == Stage::Processing),
                jobs.kept.iter().filter(|job| !job.stage.over()).count(),
            )
        };
        let dots = i32::try_from(DOTS_PER_INCH).unwrap_or(i32::MAX);
        let resolution = Value::Resolution(dots, dots);
        let operations = [
            operation::PRINT_JOB,
            operation::VALIDATE_JOB,
            operation::CREATE_JOB,
            operation::SEND_DOCUMENT,
            operation::CANCEL_JOB,
            operation::GET_JOB_ATTRIBUTES,
            operation::GET_JOBS,
            operation::GET_PRINTER_ATTRIBUTES,
            operation::CANCEL_MY_JOBS,
            operation::CLOSE_JOB,
        ];
        vec![
            ("printer-uri-supported", vec![Value::Uri(printer_uri(host))]),
            ("uri-security-supported", keywords(&["none"])),
            ("uri-authentication-supported", keywords(&["none"])),
            (
                "printer-name",
                vec![Value::Name(self.identity.name.clone())],
            ),
            ("printer-info", vec![Value::text(&self.identity.name)]),
            (
                "printer-make-and-model",
                vec![Value::text(&self.identity.name)],
            ),
            ("printer-location", vec![Value::text("")]),
            (
                "printer-more-info",
                vec![Value::Uri(format!("http://{host}/"))],
            ),
            (
                "printer-uuid",
                vec![Value::Uri(format!("urn:uuid:{}", self.identity.uuid()))],
            ),
            (
                "printer-state",
                vec![Value::Enum(if working { 4 } else { 3 })],
            ),
            ("printer-state-reasons", keywords(&["none"])),
            ("printer-is-accepting-jobs", vec![Value::Boolean(true)]),
            (
                "queued-job-count",
                vec![Value::Integer(i32::try_from(waiting).unwrap_or(i32::MAX))],
            ),
            (
                "printer-up-time",
                vec![Value::Integer(self.seconds_since_start(Instant::now()))],
            ),
            ("ipp-versions-supported", keywords(&["1.1", "2.0"])),
            // Not "ipp-everywhere": that profile asks for operations and
            // attributes this printer does not have, and a sender that took
            // the claim at its word would ask for them.
            ("ipp-features-supported", keywords(&["none"])),
            (
                "operations-supported",
                operations
                    .iter()
                    .map(|operation| Value::Enum(i32::from(*operation)))
                    .collect(),
            ),
            (
                "charset-configured",
                vec![Value::Charset("utf-8".to_owned())],
            ),
            (
                "charset-supported",
                vec![Value::Charset("utf-8".to_owned())],
            ),
            (
                "natural-language-configured",
                vec![Value::Language("en".to_owned())],
            ),
            (
                "generated-natural-language-supported",
                vec![Value::Language("en".to_owned())],
            ),
            (
                "document-format-default",
                vec![Value::Mime(FORMATS[0].to_owned())],
            ),
            (
                "document-format-supported",
                FORMATS
                    .iter()
                    .map(|format| Value::Mime((*format).to_owned()))
                    .collect(),
            ),
            ("pdl-override-supported", keywords(&["attempted"])),
            ("compression-supported", keywords(&["none"])),
            (
                "multiple-document-jobs-supported",
                vec![Value::Boolean(false)],
            ),
            ("multiple-operation-time-out", vec![Value::Integer(60)]),
            (
                "which-jobs-supported",
                keywords(&["completed", "not-completed"]),
            ),
            (
                "job-creation-attributes-supported",
                keywords(&[
                    "copies",
                    "job-name",
                    "media",
                    "media-col",
                    "orientation-requested",
                    "print-color-mode",
                    "print-quality",
                    "printer-resolution",
                    "sides",
                ]),
            ),
            // Grey, a byte a pixel, at the one resolution, in both formats'
            // own words for it.
            (
                "urf-supported",
                keywords(&["V1.4", "CP1", "W8", &format!("RS{DOTS_PER_INCH}")]),
            ),
            (
                "pwg-raster-document-resolution-supported",
                vec![resolution.clone()],
            ),
            ("pwg-raster-document-type-supported", keywords(&["sgray_8"])),
            ("color-supported", vec![Value::Boolean(false)]),
            ("print-color-mode-default", keywords(&["monochrome"])),
            (
                "print-color-mode-supported",
                keywords(&["monochrome", "auto"]),
            ),
            ("sides-default", keywords(&["one-sided"])),
            ("sides-supported", keywords(&["one-sided"])),
            ("copies-default", vec![Value::Integer(1)]),
            ("copies-supported", vec![Value::Range(1, 1)]),
            ("orientation-requested-default", vec![Value::Enum(3)]),
            ("orientation-requested-supported", vec![Value::Enum(3)]),
            ("print-quality-default", vec![Value::Enum(4)]),
            ("print-quality-supported", vec![Value::Enum(4)]),
            ("printer-resolution-default", vec![resolution.clone()]),
            ("printer-resolution-supported", vec![resolution]),
            ("media-default", keywords(&[&paper])),
            ("media-supported", keywords(&[&paper])),
            ("media-ready", keywords(&[&paper])),
            ("media-size-supported", vec![size]),
            ("media-col-default", vec![sheet.clone()]),
            ("media-col-ready", vec![sheet.clone()]),
            ("media-col-database", vec![sheet]),
            (
                "media-col-supported",
                keywords(&[
                    "media-size",
                    "media-top-margin",
                    "media-bottom-margin",
                    "media-left-margin",
                    "media-right-margin",
                    "media-source",
                    "media-type",
                ]),
            ),
            ("media-top-margin-supported", vec![Value::Integer(0)]),
            ("media-bottom-margin-supported", vec![Value::Integer(0)]),
            ("media-left-margin-supported", vec![Value::Integer(0)]),
            ("media-right-margin-supported", vec![Value::Integer(0)]),
            ("media-source-supported", keywords(&["main"])),
            ("media-type-supported", keywords(&["stationery"])),
        ]
    }
}

/// An answer to `request` saying `outcome`, in the version it was asked in.
fn reply(request: &Request, outcome: u16) -> Response {
    Response::new(request.version, outcome, request.id)
}

/// Where the printer is, as a sender that reached it by `host` names it.
fn printer_uri(host: &str) -> String {
    format!("ipp://{host}/{}", super::PATH)
}

/// Why the document a request describes would not be taken, if it would
/// not: a format the reader does not read, or one packed in a way it does
/// not unpack.
fn unsuitable(request: &Request) -> Option<u16> {
    if request
        .text("document-format")
        .is_some_and(|format| !FORMATS.contains(&format.as_str()))
    {
        return Some(status::FORMAT_NOT_SUPPORTED);
    }
    if request
        .text("compression")
        .is_some_and(|compression| compression != "none")
    {
        return Some(status::COMPRESSION_NOT_SUPPORTED);
    }
    None
}

/// Whether a sender that asked for `asked` wants the attribute `name`.
/// Asking for nothing in particular, or for a whole group, gets everything:
/// the groups a sender can name all describe the printer, and this list is
/// short enough to send whole.
fn wanted(asked: &[String], name: &str) -> bool {
    const GROUPS: [&str; 3] = ["all", "printer-description", "job-template"];
    asked.is_empty()
        || asked
            .iter()
            .any(|asked| asked == name || GROUPS.contains(&asked.as_str()))
}

/// What a document is called in Books: the name of the file it was printed
/// from when the sender says, which is what the owner knows it by, and the
/// job's name otherwise, which some senders set to a word of their own.
fn document_name(request: &Request) -> Option<String> {
    request
        .text("document-name")
        .and_then(|name| printed::plain_title(&name))
        .or_else(|| {
            request
                .text("job-name")
                .and_then(|name| printed::plain_title(&name))
        })
}

#[cfg(test)]
#[path = "printer_tests.rs"]
mod tests;
