//! Sound off the network, decoded ahead of the thread that delivers it.
//!
//! The thread that writes to the headphones has a deadline every fifty
//! milliseconds and the network has none. So a stream is opened, moved about
//! in and decoded on a thread of its own, which keeps a few seconds of sound
//! ready. The delivering thread only ever takes what is there, and what is
//! not there yet is silence and never a wait.

use super::{fault_error, Command};
use kobo_audio::stream::{Control, Opener, Stream};
use kobo_audio::{Book, Description, Fault};
use kobo_protocol::DeviceError;
use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

/// How much decoded sound is kept ready.
const READY_MS: u32 = 3_000;
/// How much has to be ready before the sound starts, or goes on after it ran
/// dry. Less, and a slow network would be heard as one word at a time.
const START_MS: u32 = 1_500;
/// How much is decoded at a time.
const CHUNK_FRAMES: usize = 4_096;
/// How far an estimated length may be past the real one.
const NEAR_END_MS: u32 = 15_000;
/// How often a stream is opened anew, with no sound in between, when its
/// address turns out to lead to something else or its sound is broken off in
/// a way no decoder can pick up.
const REOPENINGS: u32 = 3;

/// What a stream turned out to be.
#[derive(Clone, Debug)]
pub(super) struct Opened {
    pub description: Arc<Description>,
    pub duration_ms: u32,
    /// A station: no length, and nowhere to go to.
    pub endless: bool,
}

/// What [`Feed::take`] had to give.
pub(super) enum Given {
    /// Frames at this rate were appended, and the sound is at this position.
    Sound {
        rate: u32,
        position_ms: u32,
    },
    /// Nothing is ready yet.
    Short,
    End,
}

struct Chunk {
    samples: Vec<i16>,
    rate: u32,
    position_ms: u32,
}

#[derive(Default)]
struct Queue {
    opened: Option<Result<Opened, DeviceError>>,
    chunks: VecDeque<Chunk>,
    ready_ms: u32,
    seek: Option<u32>,
    ended: bool,
    fault: Option<DeviceError>,
    closed: bool,
    /// The stream is being opened. A new wish waits for that: broken off in
    /// the middle, it would look like a file that cannot be read.
    opening: bool,
    /// Ends the wait for the network of whatever stream is open.
    control: Option<Control>,
}

impl Queue {
    fn empty(&mut self) {
        self.chunks.clear();
        self.ready_ms = 0;
        self.ended = false;
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One stream being decoded, for as long as this is kept.
pub(super) struct Feed {
    shared: Arc<Shared>,
}

impl Feed {
    /// Opens `url` and decodes from `from_ms` on. The worker is told with
    /// [`Command::Opened`] once it is known what the stream is.
    pub fn start(
        url: &str,
        opener: Opener,
        from_ms: u32,
        id: u64,
        told: mpsc::Sender<Command>,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        shared.lock().seek = (from_ms > 0).then_some(from_ms);
        let mine = Arc::clone(&shared);
        let url = url.to_owned();
        thread::spawn(move || {
            Decoding {
                shared: &mine,
                url: &url,
                opener: &opener,
                position_ms: from_ms,
                reopenings: 0,
            }
            .run(|| {
                let _ = told.send(Command::Opened(id));
            });
        });
        Self { shared }
    }

    /// What the stream is, once that is known.
    pub fn opened(&self) -> Option<Result<Opened, DeviceError>> {
        self.shared.lock().opened.clone()
    }

    /// Whether enough is ready to start with, or all there is.
    pub fn can_start(&self) -> bool {
        let queue = self.shared.lock();
        queue.ready_ms >= START_MS || queue.ended || queue.fault.is_some()
    }

    /// Goes to another place. What was decoded for the old one is dropped.
    pub fn seek(&self, position_ms: u32) {
        let mut queue = self.shared.lock();
        queue.empty();
        queue.seek = Some(position_ms);
        if !queue.opening {
            if let Some(control) = &queue.control {
                control.interrupt();
            }
        }
        drop(queue);
        self.shared.changed.notify_all();
    }

    /// Takes the next piece of sound.
    ///
    /// # Errors
    /// The sound cannot go on, and everything before that has been taken.
    pub fn take(&self, out: &mut Vec<i16>) -> Result<Given, DeviceError> {
        let mut queue = self.shared.lock();
        let Some(chunk) = queue.chunks.pop_front() else {
            return match queue.fault {
                Some(error) => Err(error),
                None if queue.ended => Ok(Given::End),
                None => Ok(Given::Short),
            };
        };
        queue.ready_ms = queue.ready_ms.saturating_sub(length_ms(&chunk));
        drop(queue);
        self.shared.changed.notify_all();
        out.extend_from_slice(&chunk.samples);
        Ok(Given::Sound {
            rate: chunk.rate,
            position_ms: chunk.position_ms,
        })
    }

    /// Whether the sound has broken off for good and has to be asked for
    /// again.
    pub fn failed(&self) -> bool {
        self.shared.lock().fault.is_some()
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.closed = true;
        queue.empty();
        if let Some(control) = queue.control.take() {
            control.close();
        }
        drop(queue);
        self.shared.changed.notify_all();
    }
}

/// Why a stream gave no more sound: the network, if it was that, and else
/// what the decoder found wrong.
fn broken_off(stream: &Stream, fault: Fault) -> DeviceError {
    stream
        .trouble()
        .map_or_else(|| fault_error(fault), network_error)
}

/// The network's own word for not being reached is what a player already takes
/// for missing headphones, and would send the listener to look for those.
const fn network_error(error: DeviceError) -> DeviceError {
    match error {
        DeviceError::Unreachable => DeviceError::TimedOut,
        other => other,
    }
}

fn length_ms(chunk: &Chunk) -> u32 {
    let frames = chunk.samples.len() as u64 / 2;
    u32::try_from(frames * 1_000 / u64::from(chunk.rate.max(1))).unwrap_or(0)
}

/// What the decoding thread does next.
enum Next {
    Stop,
    Seek(u32),
    Decode,
}

struct Decoding<'a> {
    shared: &'a Shared,
    url: &'a str,
    opener: &'a Opener,
    /// Where the sound decoded last ends.
    position_ms: u32,
    reopenings: u32,
}

impl Decoding<'_> {
    fn run(&mut self, told: impl Fn()) {
        let (mut stream, mut book) = match self.open() {
            Ok(open) => open,
            Err(error) => {
                let mut queue = self.shared.lock();
                queue.opened = Some(Err(error));
                queue.fault = Some(error);
                drop(queue);
                told();
                return;
            }
        };
        self.shared.lock().opened = Some(Ok(Opened {
            description: Arc::new(book.description().clone()),
            duration_ms: book.duration_ms(),
            endless: stream.endless(),
        }));
        told();
        loop {
            let done = match self.next() {
                Next::Stop => return,
                Next::Seek(position_ms) => self.seek(&stream, &mut book, position_ms),
                Next::Decode => self.decode(&mut book),
            };
            let Err(fault) = done else {
                continue;
            };
            if self.shared.lock().seek.is_some() {
                // The read was broken off because the sound is wanted from
                // somewhere else, which the next round goes to.
                continue;
            }
            match self.again(&stream, fault) {
                Ok((fresh, reopened)) => (stream, book) = (fresh, reopened),
                Err(error) => {
                    self.shared.lock().fault = Some(error);
                }
            }
        }
    }

    /// Opens the stream and reads what it is.
    fn open(&self) -> Result<(Arc<Stream>, Book), DeviceError> {
        let opened = self.open_now();
        self.shared.lock().opening = false;
        opened
    }

    fn open_now(&self) -> Result<(Arc<Stream>, Book), DeviceError> {
        let stream = Arc::new(Stream::start(self.url, Arc::clone(self.opener)));
        {
            let mut queue = self.shared.lock();
            if queue.closed {
                return Err(DeviceError::Unreachable);
            }
            queue.opening = true;
            queue.control = Some(stream.control());
        }
        let container = stream.container(self.url).map_err(network_error)?;
        // Without a name of its own it has none here: the name at the end of
        // an address is a number as often as not, and whoever asked for the
        // stream knows a better one.
        let book = Book::open_stream(&stream, container, "")
            .map_err(|fault| broken_off(&stream, fault))?;
        Ok((stream, book))
    }

    /// Opens the stream anew where that can help, and goes on from where the
    /// sound broke off.
    fn again(&mut self, stream: &Stream, fault: Fault) -> Result<(Arc<Stream>, Book), DeviceError> {
        let error = broken_off(stream, fault);
        // A station that came back has begun a new song or a new file, which
        // is damage only to a decoder that is still in the old one.
        let can_help = stream.replaced() || (stream.endless() && stream.trouble().is_none());
        if !can_help || self.reopenings >= REOPENINGS {
            return Err(error);
        }
        self.reopenings += 1;
        // Its bytes and its connection are of no more use, and the next one
        // needs the room.
        stream.control().close();
        let (stream, book) = self.open()?;
        if !stream.endless() && self.position_ms > 0 {
            let mut queue = self.shared.lock();
            // Not over a place the listener chose in the meantime.
            queue.seek.get_or_insert(self.position_ms);
        }
        Ok((stream, book))
    }

    /// Waits until there is something to do.
    fn next(&self) -> Next {
        let mut queue = self.shared.lock();
        loop {
            if queue.closed {
                return Next::Stop;
            }
            if let Some(position_ms) = queue.seek {
                if queue.fault.is_none() {
                    queue.seek = None;
                    // Under the same lock the wish was made with, so that no
                    // later wish is missed.
                    if let Some(control) = &queue.control {
                        control.carry_on();
                    }
                    return Next::Seek(position_ms);
                }
            }
            if !queue.ended && queue.fault.is_none() && queue.ready_ms < READY_MS {
                return Next::Decode;
            }
            queue = self
                .shared
                .changed
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn seek(&mut self, stream: &Stream, book: &mut Book, position_ms: u32) -> Result<(), Fault> {
        if stream.endless() {
            return Ok(());
        }
        self.position_ms = position_ms;
        match book.seek(position_ms) {
            Ok(()) => {
                self.position_ms = book.position_ms();
                Ok(())
            }
            // Lengths off the network are often estimates. A place past the
            // real end is the end, and not a fault in the sound.
            Err(fault) => {
                let mut queue = self.shared.lock();
                let near_end = position_ms.saturating_add(NEAR_END_MS) >= book.duration_ms();
                if stream.trouble().is_some() || queue.seek.is_some() || !near_end {
                    return Err(fault);
                }
                queue.ended = true;
                Ok(())
            }
        }
    }

    fn decode(&mut self, book: &mut Book) -> Result<(), Fault> {
        let mut samples = Vec::with_capacity(CHUNK_FRAMES * 2);
        let sound = book.read(CHUNK_FRAMES, &mut samples)?;
        let mut queue = self.shared.lock();
        if queue.seek.is_some() || queue.closed {
            return Ok(());
        }
        if sound.frames == 0 {
            queue.ended = true;
            return Ok(());
        }
        self.reopenings = 0;
        self.position_ms = book.position_ms();
        let chunk = Chunk {
            samples,
            rate: sound.rate,
            position_ms: self.position_ms,
        };
        queue.ready_ms = queue.ready_ms.saturating_add(length_ms(&chunk));
        queue.chunks.push_back(chunk);
        Ok(())
    }
}
