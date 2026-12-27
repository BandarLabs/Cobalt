//! Sound that plays while it arrives.
//!
//! A [`Stream`] looks like a file to the decoders: it can be read, and it can
//! be moved about in. Behind it one thread keeps a connection open and a few
//! megabytes of the sound at hand, mostly what comes next and a little of
//! what has just been heard. A file that is wanted from somewhere else is
//! asked for from there, so an hour of speech, ten hours of it and a radio
//! station cost the same memory.
//!
//! Every read here may wait for the network. It is meant for a thread that
//! decodes ahead of the sound, never for the one that delivers it.

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use kobo_protocol::DeviceError;
use symphonia::core::io::MediaSource;

use crate::Container;

/// How much is fetched ahead of what is being decoded: five minutes of an
/// ordinary podcast, so a walk through a dead corner of the house is not
/// heard.
pub const AHEAD_BYTES: u64 = 5 * 1024 * 1024;
/// How much of what was heard is kept, so that going back half a minute asks
/// nobody for anything.
pub const BEHIND_BYTES: u64 = 1024 * 1024;
/// The most a stream ever holds.
pub const HELD_BYTES: usize = 6 * 1024 * 1024;
/// Fetching starts again only when this much has been used, so the radio
/// works in bursts instead of waking for every block.
const REFILL_BYTES: u64 = 512 * 1024;
/// A place this little ahead of the connection is waited for. Asking again
/// from there costs a new connection, which takes longer than this does.
const SKIP_BYTES: u64 = 256 * 1024;
/// What one block holds. Small, because blocks are given back whole.
const BLOCK_BYTES: usize = 32 * 1024;
/// The most one read of the connection takes.
const READ_BYTES: usize = 16 * 1024;
/// How often a lost connection is tried again in a row, with nothing
/// arriving in between, before the listener is told.
const TRIES: u32 = 5;
/// The wait before the second try. It doubles with each further one.
const FIRST_WAIT: Duration = Duration::from_millis(500);
/// Enough of the beginning to tell one body from another.
const OPENING_BYTES: usize = 256;
/// Tags at the very end of a file, from which the search for them starts,
/// all lie within this.
const TAIL_BYTES: u64 = 1024;

/// One answer of a server, and the sound that follows it.
pub struct Piece {
    /// Where in the whole the first byte of `body` lies. A server that
    /// ignores ranges starts at nothing, whatever it was asked for.
    pub start: u64,
    /// How long the whole is, if the server says.
    pub total: Option<u64>,
    /// Whether the server can start in the middle.
    pub ranges: bool,
    /// Whether the server calls this a station: it plays on and has no end.
    pub endless: bool,
    pub content_type: Option<String>,
    /// Where the body came from once every redirect was followed.
    pub address: String,
    /// The bytes. An end where more was promised must be an error.
    pub body: Box<dyn Read + Send>,
}

/// Asks for an address from a byte onwards. The flag is raised when nobody
/// wants the answer any more, and both the request and the reads of its body
/// must notice that within a moment.
pub type Opener =
    Arc<dyn Fn(&str, u64, &Arc<AtomicBool>) -> Result<Piece, DeviceError> + Send + Sync>;

/// A run of bytes that are held, in blocks.
struct Extent {
    start: u64,
    end: u64,
    blocks: VecDeque<Vec<u8>>,
}

impl Extent {
    fn at(start: u64) -> Self {
        Self {
            start,
            end: start,
            blocks: VecDeque::new(),
        }
    }

    fn holds(&self, at: u64) -> bool {
        (self.start..self.end).contains(&at)
    }

    fn append(&mut self, mut bytes: &[u8]) {
        self.end += bytes.len() as u64;
        while !bytes.is_empty() {
            let full = self
                .blocks
                .back()
                .is_none_or(|block| block.len() == BLOCK_BYTES);
            if full {
                self.blocks.push_back(Vec::with_capacity(BLOCK_BYTES));
            }
            let Some(block) = self.blocks.back_mut() else {
                return;
            };
            let take = bytes.len().min(BLOCK_BYTES - block.len());
            block.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
        }
    }

    /// Copies what is held from `at` on, which must be held.
    fn copy(&self, at: u64, out: &mut [u8]) -> usize {
        let mut offset = usize::try_from(at - self.start).unwrap_or(usize::MAX);
        let mut given = 0;
        for block in &self.blocks {
            if offset >= block.len() {
                offset -= block.len();
                continue;
            }
            let take = (block.len() - offset).min(out.len() - given);
            out[given..given + take].copy_from_slice(&block[offset..offset + take]);
            given += take;
            offset = 0;
            if given == out.len() {
                break;
            }
        }
        given
    }

    fn drop_first(&mut self) {
        if let Some(block) = self.blocks.pop_front() {
            self.start += block.len() as u64;
        }
    }

    fn bytes(&self) -> usize {
        self.blocks.len() * BLOCK_BYTES
    }
}

/// What the two threads share.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own about the server or the listener, and they come in any mix"
)]
struct Held {
    extents: Vec<Extent>,
    /// Where the decoder reads next.
    wanted: u64,
    /// The decoder is standing still until something arrives.
    waiting: bool,
    /// Where the connection's next byte goes, while there is one.
    arriving: Option<u64>,
    /// Raised to end the connection in use.
    cancel: Arc<AtomicBool>,
    opened: bool,
    total: Option<u64>,
    ranges: bool,
    endless: bool,
    content_type: Option<String>,
    error: Option<DeviceError>,
    /// Set when the address answered with a different file than before.
    replaced: bool,
    interrupted: bool,
    closed: bool,
    /// Set while a container is being opened that must not look around.
    straight_on: bool,
    /// Set for a kind that can never be searched on this server.
    forward_only: bool,
    /// A book has been made of the stream.
    settled: bool,
    /// Enough is at hand. Fetching goes on once a good part has been used.
    resting: bool,
    /// The most that has been held at once.
    highest: usize,
}

impl Held {
    fn extent_at(&self, at: u64) -> Option<&Extent> {
        self.extents.iter().find(|extent| extent.holds(at))
    }

    /// Where the bytes held from `at` on run out.
    fn runs_out(&self, at: u64) -> u64 {
        self.extent_at(at).map_or(at, |extent| extent.end)
    }

    fn at_end(&self, at: u64) -> bool {
        self.total.is_some_and(|total| at >= total)
    }

    fn bytes(&self) -> usize {
        self.extents.iter().map(Extent::bytes).sum()
    }

    /// Keeps `bytes`, which lie at `at`, and gives back what is furthest from
    /// being needed until everything fits again.
    fn keep(&mut self, mut at: u64, mut bytes: &[u8]) {
        let end = at + bytes.len() as u64;
        // On the way to a place far ahead, on a server that only starts at
        // the beginning, most of what comes past is of no use to anybody. While
        // nobody waits, a place far ahead is only being looked at, as the
        // index at the end of a file is, and what arrives is for afterwards.
        if self.waiting && end + BEHIND_BYTES < self.wanted {
            return;
        }
        // A server that starts over sends what is already here once more.
        if let Some(extent) = self.extent_at(at) {
            if extent.end >= end {
                return;
            }
            let known = usize::try_from(extent.end - at).unwrap_or(bytes.len());
            at = extent.end;
            bytes = &bytes[known..];
        }
        let index = if let Some(index) = self.extents.iter().position(|extent| extent.end == at) {
            index
        } else {
            self.extents
                .retain(|extent| extent.end <= at || extent.start >= end);
            self.extents.push(Extent::at(at));
            self.extents.len() - 1
        };
        self.extents[index].append(bytes);
        let (start, end) = (self.extents[index].start, self.extents[index].end);
        // Whatever was fetched before from here on is now held twice.
        self.extents
            .retain(|extent| extent.start == start || extent.start >= end || extent.end <= start);
        self.trim(end);
        self.highest = self.highest.max(self.bytes());
    }

    fn trim(&mut self, newest_end: u64) {
        while self.bytes() > HELD_BYTES {
            let elsewhere = self
                .extents
                .iter()
                .position(|extent| extent.end != newest_end && !extent.holds(self.wanted));
            let heard = || {
                self.extents
                    .iter()
                    .position(|extent| extent.start + BLOCK_BYTES as u64 <= self.wanted)
            };
            let index = elsewhere.or_else(heard).unwrap_or(0);
            self.extents[index].drop_first();
            if self.extents[index].blocks.is_empty() {
                self.extents.remove(index);
            }
        }
    }

    /// Where the network thread should read next, or nothing when enough is
    /// at hand.
    fn next_fetch(&mut self) -> Option<u64> {
        if self.error.is_some() {
            return None;
        }
        if !self.opened {
            return Some(0);
        }
        let from = self.runs_out(self.wanted);
        if self.at_end(from) {
            return None;
        }
        // A container looks at a file here and there before its sound is
        // wanted. To get back from each place a server without ranges has to
        // send everything anew, so that is not done just to be ahead.
        let starts_over = !self.ranges && !self.on_the_way(from);
        if starts_over && !self.settled && !self.waiting {
            return None;
        }
        let ahead = from - self.wanted;
        if ahead >= AHEAD_BYTES {
            self.resting = true;
        } else if ahead < AHEAD_BYTES - REFILL_BYTES {
            self.resting = false;
        }
        (!self.resting).then_some(from)
    }

    /// Whether the connection in use gets to `place` by itself soon enough.
    fn on_the_way(&self, place: u64) -> bool {
        self.arriving.is_some_and(|at| {
            at <= place && (self.endless || !self.ranges || place - at <= SKIP_BYTES)
        })
    }
}

struct Shared {
    held: Mutex<Held>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, held: MutexGuard<'a, Held>) -> MutexGuard<'a, Held> {
        self.changed
            .wait(held)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// One address being read, for as long as this is kept.
pub struct Stream {
    shared: Arc<Shared>,
}

/// Ends a stream from another thread than the one that waits on it.
#[derive(Clone)]
pub struct Control {
    shared: Arc<Shared>,
}

impl Control {
    /// Ends the stream: every read fails from now on and the connection goes.
    pub fn close(&self) {
        let mut held = self.shared.lock();
        held.closed = true;
        held.cancel.store(true, Ordering::SeqCst);
        // Given back now. The thread that waits for the network may take a
        // moment to notice, and the next stream wants the room.
        held.extents.clear();
        drop(held);
        self.shared.changed.notify_all();
    }

    /// Makes a read that waits for the network fail, so its thread can do
    /// something else, until [`Self::carry_on`].
    pub fn interrupt(&self) {
        self.shared.lock().interrupted = true;
        self.shared.changed.notify_all();
    }

    pub fn carry_on(&self) {
        self.shared.lock().interrupted = false;
    }
}

impl Stream {
    /// Starts reading `url`. Nothing is waited for here.
    #[must_use]
    pub fn start(url: &str, opener: Opener) -> Self {
        let shared = Arc::new(Shared {
            held: Mutex::new(Held {
                extents: Vec::new(),
                wanted: 0,
                waiting: false,
                arriving: None,
                cancel: Arc::new(AtomicBool::new(false)),
                opened: false,
                total: None,
                ranges: false,
                endless: false,
                content_type: None,
                error: None,
                replaced: false,
                interrupted: false,
                closed: false,
                straight_on: false,
                forward_only: false,
                settled: false,
                resting: false,
                highest: 0,
            }),
            changed: Condvar::new(),
        });
        let mine = Arc::clone(&shared);
        let first = url.to_owned();
        thread::spawn(move || {
            Fetching {
                shared: &mine,
                opener: &opener,
                first,
                last: None,
                opening: Vec::new(),
                asked_last: false,
                failures: 0,
            }
            .run();
        });
        Self { shared }
    }

    #[must_use]
    pub fn control(&self) -> Control {
        Control {
            shared: Arc::clone(&self.shared),
        }
    }

    /// A reader at the beginning. Every reader shares what is held.
    #[must_use]
    pub fn reader(&self) -> Cursor {
        Cursor {
            shared: Arc::clone(&self.shared),
            at: 0,
            begun: false,
        }
    }

    /// What kind of sound this is, from its first bytes, then from what the
    /// server calls it, then from its address. Waits for those first bytes.
    ///
    /// # Errors
    /// Nothing could be fetched, or it is nothing this crate plays.
    pub fn container(&self, url: &str) -> Result<Container, DeviceError> {
        let mut first = [0; 64];
        let mut known = 0;
        let mut reader = self.reader();
        while known < first.len() {
            match reader.read(&mut first[known..]) {
                Ok(0) => break,
                Ok(read) => known += read,
                Err(_) => return Err(self.trouble().unwrap_or(DeviceError::Unreachable)),
            }
        }
        if known == 0 {
            return Err(DeviceError::NotFound);
        }
        let mut held = self.shared.lock();
        let container = Container::of_bytes(&first[..known])
            .or_else(|| {
                held.content_type
                    .as_deref()
                    .and_then(Container::from_content_type)
            })
            .or_else(|| {
                let path = url.split(['?', '#']).next().unwrap_or(url);
                Container::from_name(path.rsplit('/').next().unwrap_or(path))
            })
            .filter(|container| *container != Container::Mp3z)
            .ok_or(DeviceError::InvalidInput)?;
        // Two kinds are measured by looking in several places of the file.
        // For one that comes off the network, and above all from a server
        // that cannot start in the middle, that is most of the file fetched
        // before the first sound.
        let bare_aac = container == Container::Mp4 && first[0] == 0xff;
        let paged = matches!(container, Container::Ogg | Container::Opus);
        held.forward_only = paged && !held.ranges;
        held.straight_on = bare_aac || held.forward_only;
        Ok(container)
    }

    /// Called once a book has been made of the stream, after which looking
    /// around in it is allowed again.
    pub fn settled(&self) {
        let mut held = self.shared.lock();
        held.settled = true;
        held.straight_on = held.forward_only;
    }

    /// Whether this is a station, which has no length and no place to go to.
    #[must_use]
    pub fn endless(&self) -> bool {
        self.shared.lock().endless
    }

    #[must_use]
    pub fn total(&self) -> Option<u64> {
        self.shared.lock().total
    }

    /// Why the last read failed, when the network was the reason.
    #[must_use]
    pub fn trouble(&self) -> Option<DeviceError> {
        self.shared.lock().error
    }

    /// Whether the address now leads to another file than the one that was
    /// being read, so that nothing known about the first still holds.
    #[must_use]
    pub fn replaced(&self) -> bool {
        self.shared.lock().replaced
    }

    /// The most bytes ever held at once, for the tests that promise a limit.
    #[must_use]
    pub fn most_held(&self) -> usize {
        self.shared.lock().highest
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.control().close();
    }
}

/// A place in a [`Stream`].
pub struct Cursor {
    shared: Arc<Shared>,
    at: u64,
    /// Whether the first byte has been read. Before that, a search for tags
    /// at the end is the only thing that reads anywhere.
    begun: bool,
}

impl Read for Cursor {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let mut held = self.shared.lock();
        loop {
            held.waiting = false;
            if held.closed {
                return Err(io::Error::other("the stream was closed"));
            }
            if held.interrupted {
                return Err(io::Error::other("the stream is wanted elsewhere"));
            }
            if held.opened && held.at_end(self.at) {
                return Ok(0);
            }
            if let Some(extent) = held.extent_at(self.at) {
                let read = extent.copy(self.at, out);
                self.begun |= self.at == 0;
                self.at += read as u64;
                held.wanted = self.at;
                drop(held);
                self.shared.changed.notify_all();
                return Ok(read);
            }
            if let Some(total) = held.total.filter(|_| held.opened && !self.begun) {
                // The probe looks for old tags at the end before it reads the
                // beginning. A page has already said what this is, so they
                // are not worth a connection of their own before the first
                // sound: it finds silence there.
                if self.at > 0 && self.at + TAIL_BYTES >= total {
                    let read = out
                        .len()
                        .min(usize::try_from(total - self.at).unwrap_or(usize::MAX));
                    out[..read].fill(0);
                    self.at += read as u64;
                    return Ok(read);
                }
            }
            if held.error.is_some() {
                return Err(io::Error::other("the stream stopped arriving"));
            }
            held.wanted = self.at;
            held.waiting = true;
            if held.arriving.is_some() && !held.on_the_way(self.at) {
                held.cancel.store(true, Ordering::SeqCst);
            }
            self.shared.changed.notify_all();
            held = self.shared.wait(held);
        }
    }
}

impl Seek for Cursor {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self
                .shared
                .lock()
                .total
                .and_then(|total| total.checked_add_signed(by)),
        };
        self.at = at.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

impl MediaSource for Cursor {
    fn is_seekable(&self) -> bool {
        let held = self.shared.lock();
        !held.endless && !held.straight_on && (held.settled || held.total.is_some())
    }

    fn byte_len(&self) -> Option<u64> {
        self.shared.lock().total
    }
}

/// What the network thread should do next.
enum Next {
    Stop,
    Fetch(u64),
}

/// The network thread.
struct Fetching<'a> {
    shared: &'a Shared,
    opener: &'a Opener,
    /// The address that was asked for.
    first: String,
    /// Where it led the last time that worked. Asked before `first`, which
    /// may be a chain of redirects several hosts long.
    last: Option<String>,
    /// How the body began, to know it again.
    opening: Vec<u8>,
    /// Whether the last try was of an address that had worked before.
    asked_last: bool,
    failures: u32,
}

impl Fetching<'_> {
    fn run(&mut self) {
        let mut body: Option<Box<dyn Read + Send>> = None;
        let mut buffer = vec![0; READ_BYTES];
        while let Next::Fetch(place) = self.next(&mut body) {
            if body.is_none() {
                match self.connect(place) {
                    Ok(opened) => body = Some(opened),
                    Err(error) => {
                        self.failed(error);
                        continue;
                    }
                }
            }
            let Some(open) = body.as_mut() else {
                continue;
            };
            let read = open.read(&mut buffer);
            if self.arrived(place, read, &buffer) {
                body = None;
            }
        }
    }

    /// Waits until something has to be fetched, and lets go of a connection
    /// that is in the wrong place for it.
    fn next(&self, body: &mut Option<Box<dyn Read + Send>>) -> Next {
        let mut held = self.shared.lock();
        loop {
            if held.closed {
                return Next::Stop;
            }
            if let Some(place) = held.next_fetch() {
                if body.is_some() && !held.on_the_way(place) {
                    held.arriving = None;
                    *body = None;
                }
                if body.is_none() {
                    held.cancel = Arc::new(AtomicBool::new(false));
                }
                return Next::Fetch(place);
            }
            if held.arriving.is_some_and(|at| held.at_end(at)) {
                // Nothing more will be asked of a connection that has
                // delivered the end. One that has not is kept, as a decoder
                // that looks at the end of a file soon comes back.
                held.arriving = None;
                *body = None;
            }
            held = self.shared.wait(held);
        }
    }

    /// Asks for the sound from `place` on.
    fn connect(&mut self, place: u64) -> Result<Box<dyn Read + Send>, DeviceError> {
        let cancel = Arc::clone(&self.shared.lock().cancel);
        self.asked_last = self.last.is_some();
        let address = self.last.take().unwrap_or_else(|| self.first.clone());
        let mut piece = (self.opener)(&address, place, &cancel)?;
        let known = {
            let held = self.shared.lock();
            held.opened.then_some((held.total, held.endless))
        };
        // The first bytes are looked at whenever a body starts over: they say
        // whether this is the same file once more, which has to be read up to
        // where the last connection broke, or a station that simply goes on.
        let mut opening = Vec::new();
        if piece.start == 0 {
            opening = first_bytes(&mut piece.body)?;
        }
        let mut endless = piece.endless;
        if let Some((total, was_endless)) = known {
            if piece.total.is_some() && total.is_some() && piece.total != total {
                self.shared.lock().replaced = true;
                return Err(DeviceError::Backend);
            }
            endless = was_endless
                || (total.is_none()
                    && piece.total.is_none()
                    && piece.start == 0
                    && place > 0
                    && opening != self.opening);
        }
        if piece.start > place {
            return Err(DeviceError::Backend);
        }
        let start = if known.is_some() && endless {
            place
        } else {
            piece.start
        };
        if self.opening.is_empty() {
            self.opening.clone_from(&opening);
        }
        self.last = Some(piece.address);
        let mut held = self.shared.lock();
        held.opened = true;
        held.endless = endless;
        held.ranges = piece.ranges;
        held.total = held.total.or(piece.total).filter(|_| !endless);
        held.content_type = held.content_type.take().or(piece.content_type);
        if !opening.is_empty() {
            held.keep(start, &opening);
        }
        let end = start + opening.len() as u64;
        if end > place {
            self.failures = 0;
        }
        held.arriving = Some(end);
        drop(held);
        self.shared.changed.notify_all();
        Ok(piece.body)
    }

    /// Takes in one read of the connection. Answers whether the connection
    /// is finished with.
    fn arrived(&mut self, place: u64, read: io::Result<usize>, buffer: &[u8]) -> bool {
        let mut held = self.shared.lock();
        let at = held.arriving.unwrap_or(held.wanted);
        match read {
            Ok(read) if read > 0 => {
                // A server without ranges starts over after each break.
                // Only bytes beyond the requested offset count as progress.
                let end = at + read as u64;
                if end > place {
                    self.failures = 0;
                }
                held.arriving = Some(end);
                held.keep(at, &buffer[..read]);
                drop(held);
                self.shared.changed.notify_all();
                false
            }
            Ok(_) if !held.endless && held.total.is_none_or(|total| at >= total) => {
                held.total = Some(at);
                held.arriving = None;
                drop(held);
                self.shared.changed.notify_all();
                true
            }
            // A station that hangs up, a body shorter than promised, or a
            // connection that went away: all of them are gone on from.
            result => {
                held.arriving = None;
                let wanted_gone = held.cancel.load(Ordering::SeqCst);
                drop(held);
                if !wanted_gone {
                    self.failed(match result {
                        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                            DeviceError::TimedOut
                        }
                        _ => DeviceError::Unreachable,
                    });
                }
                true
            }
        }
    }

    /// Something went wrong. Waits a little before the next try, or tells the
    /// listener when enough have been made.
    fn failed(&mut self, error: DeviceError) {
        let mut held = self.shared.lock();
        held.arriving = None;
        if held.cancel.load(Ordering::SeqCst) || held.closed {
            return;
        }
        let refused = matches!(
            error,
            DeviceError::NotFound | DeviceError::Authentication | DeviceError::InvalidInput
        );
        if refused && self.asked_last {
            // An address that has expired. The one that was asked for first
            // is asked again, and may well lead to a fresh one.
            self.asked_last = false;
            return;
        }
        self.failures += 1;
        if held.replaced || refused || (self.failures >= TRIES && held.waiting) {
            held.error = Some(error);
            drop(held);
            self.shared.changed.notify_all();
            return;
        }
        if self.failures >= TRIES {
            // There is still sound at hand and nobody is waiting. Trying on
            // would only cost battery, so the next try is when more of what
            // is held has been used.
            let wanted = held.wanted;
            while held.wanted == wanted && !held.closed && !held.waiting {
                held = self.shared.wait(held);
            }
            self.failures = TRIES - 1;
        }
        let until = Instant::now() + FIRST_WAIT * 2_u32.pow(self.failures.min(4) - 1);
        while !held.closed && !held.cancel.load(Ordering::SeqCst) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            held = self
                .shared
                .changed
                .wait_timeout(held, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

fn first_bytes(body: &mut Box<dyn Read + Send>) -> Result<Vec<u8>, DeviceError> {
    let mut first = vec![0; OPENING_BYTES];
    let mut known = 0;
    while known < first.len() {
        match body.read(&mut first[known..]) {
            Ok(0) => break,
            Ok(read) => known += read,
            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                return Err(DeviceError::TimedOut)
            }
            Err(_) => return Err(DeviceError::Unreachable),
        }
    }
    first.truncate(known);
    Ok(first)
}

#[cfg(test)]
mod tests;
