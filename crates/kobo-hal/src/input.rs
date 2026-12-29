//! Exclusive touch ownership.
//!
//! While an application is on screen the runtime must be the only reader of the
//! touch device. Otherwise the stock reader also sees every tap and navigates
//! its own library underneath us, repainting the panel we are drawing on.
//!
//! `EVIOCGRAB` is unusually safe for something this consequential: the grab
//! belongs to the open file description, so the kernel drops it when the file is
//! closed or the process dies for any reason at all, including `SIGKILL`. There
//! is no way to leak an exclusive grab past the lifetime of the process, and
//! nothing a reboot would need to undo. Contrast that with the reader itself,
//! which stays stopped until something restarts it.
//!
//! The one rule that needs care is *when* to grab. Taking the device while a
//! finger is down means the stock reader never sees the matching release and is
//! left believing a contact is still active. So a grab is only ever taken from a
//! quiescent state, and the same applies in reverse on release.

use crate::touch::{contact_reporting, InputEvent32, TouchDecoder, TouchEvent};
use kobo_abi::input;
use kobo_profile::PanelPose;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// One evdev event is 16 bytes on this 32-bit target.
const EVENT_BYTES: usize = 16;
const READ_CHUNK_EVENTS: usize = 64;
/// How long the device must report no active contact before it may be grabbed.
const QUIESCENT_WINDOW: Duration = Duration::from_millis(250);
/// How long to wait for the panel to become quiescent before giving up.
const QUIESCENT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long [`Quiescence::forget`] waits for reports the kernel already holds
/// to be read. The reader thread takes them as soon as it runs, so this only
/// ends the wait on a panel that never stops reporting.
const UNREAD_LIMIT: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub enum InputError {
    /// The device at this path is not the touch panel this profile describes.
    WrongDevice {
        expected: String,
        found: String,
    },
    /// A finger stayed on the panel, so a grab was never safe to take.
    NeverQuiescent,
    /// Another process already holds an exclusive grab.
    AlreadyGrabbed,
    Io(io::Error),
}

impl fmt::Display for InputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongDevice { expected, found } => write!(
                formatter,
                "touch device is {found:?}, but this profile requires {expected:?}"
            ),
            Self::NeverQuiescent => write!(
                formatter,
                "the panel never became quiescent; grabbing while a finger is down would strand the reader with a contact it never sees released"
            ),
            Self::AlreadyGrabbed => {
                write!(formatter, "another process already owns the touch device")
            }
            Self::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for InputError {}

impl From<io::Error> for InputError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The one input decoder, and whether anything still reads the panel for it.
#[derive(Default)]
struct Contacts {
    decoder: TouchDecoder,
    reading: bool,
}

/// The input decoder's latest contact state, shared with the thread that
/// feeds it.
#[derive(Clone, Default)]
pub struct Quiescence {
    contacts: Arc<Mutex<Contacts>>,
    /// The panel the decoder is fed from, to see whether the kernel holds
    /// reports that have not been read yet.
    device: Option<Arc<File>>,
}

impl Quiescence {
    /// Display coordinates while a two-finger gesture owns the contacts.
    #[must_use]
    pub fn pair(&self) -> [Option<(u32, u32)>; 2] {
        self.contacts().decoder.pair
    }

    /// Let the foreground picture follow a spread before both fingers lift.
    pub fn set_pinch_steps(&self, enabled: bool) {
        self.contacts().decoder.set_pinch_steps(enabled);
    }

    /// Whether no finger is on the panel. A panel nobody reads any more is
    /// not quiet: what is on it is unknown.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        let contacts = self.contacts();
        contacts.reading && contacts.decoder.is_quiescent()
    }

    /// Lets go of any contact the panel was left holding, and returns whether
    /// there was one. For a reader that has just been asleep, where a finger
    /// that lifted meanwhile is never reported. See
    /// [`TouchDecoder::forget_contacts`].
    ///
    /// Reports from before the sleep may still be waiting to be read, and one
    /// of them would bring the contact straight back. So they are read first.
    /// The thread takes what it reads and decodes it under the same lock, so
    /// once nothing is waiting here, nothing older is on its way either.
    #[must_use]
    pub fn forget(&self) -> bool {
        self.forget_within(UNREAD_LIMIT)
    }

    fn forget_within(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            let mut contacts = self.contacts();
            let unread = self.device.as_ref().is_some_and(|device| {
                input::readable(device, Some(Duration::ZERO)).unwrap_or(false)
            });
            if !unread || !contacts.reading || Instant::now() >= deadline {
                let held = !contacts.decoder.is_quiescent();
                contacts.decoder.forget_contacts();
                return held;
            }
            drop(contacts);
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn contacts(&self) -> MutexGuard<'_, Contacts> {
        self.contacts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Marks the panel as read for as long as the thread reading it runs.
struct DecoderLifetime(Quiescence);
impl DecoderLifetime {
    fn new(quiet: Quiescence) -> Self {
        quiet.contacts().reading = true;
        Self(quiet)
    }
}
impl Drop for DecoderLifetime {
    fn drop(&mut self) {
        self.0.contacts().reading = false;
    }
}

/// Exclusive ownership of the touch panel for the lifetime of this value.
pub struct TouchSession {
    device: File,
    events: Option<Receiver<TouchEvent>>,
    released: bool,
    grabbed: bool,
    quiet: Quiescence,
    /// The pose the reader thread maps every contact through.
    ///
    /// Shared rather than moved into the thread so that a reader calibrated
    /// during the session can start mapping correctly without the touch
    /// device being closed and reopened, which would need the panel to go
    /// quiet a second time.
    pose: Arc<Mutex<PanelPose<'static>>>,
}

impl TouchSession {
    /// Opens the profile's touch device, waits for it to go quiet, and takes an
    /// exclusive grab.
    ///
    /// # Errors
    ///
    /// Returns an error when the device is not the expected panel, never
    /// becomes quiescent, or is already owned by another process.
    pub fn acquire(path: &Path, pose: PanelPose<'static>) -> Result<Self, InputError> {
        let device = File::open(path)?;
        let name = input::device_name(&device)?;
        if name != pose.profile().touch_name {
            return Err(InputError::WrongDevice {
                expected: pose.profile().touch_name.to_owned(),
                found: name,
            });
        }

        // Exactly one thread ever reads this device. An earlier version used a
        // second, temporary reader to detect quiescence and left it running;
        // the two threads then raced for events and each received a fraction of
        // every report. A decoder that sees some of a report and not the rest
        // never assembles a complete touch, so taps silently did nothing.
        let reader = device.try_clone()?;
        let reporting = contact_reporting(&device);
        let shared_pose = Arc::new(Mutex::new(pose));
        let decoder_pose = Arc::clone(&shared_pose);
        let (sender, events) = mpsc::channel();
        let quiescent = Quiescence {
            contacts: Arc::new(Mutex::new(Contacts {
                decoder: TouchDecoder::new(reporting).with_pinches(),
                reading: false,
            })),
            device: Some(Arc::new(device.try_clone()?)),
        };
        let health = DecoderLifetime::new(quiescent.clone());
        // Raw tracing is opt-in because it is the only way to tell a device
        // that reports nothing from a decoder that discards everything.
        let trace = std::env::var_os("KOBO_TOUCH_TRACE").is_some();
        thread::spawn(move || {
            let health = health;
            let mut reader = reader;
            let mut buffer = [0_u8; EVENT_BYTES * READ_CHUNK_EVENTS];
            loop {
                // Waited for before the lock is taken, and read under it, so
                // that nothing is ever read and not yet decoded while
                // somebody else holds the decoder.
                if input::readable(&reader, None).is_err() {
                    return;
                }
                let mut contacts = health.0.contacts();
                let decoder = &mut contacts.decoder;
                let Ok(read) = reader.read(&mut buffer) else {
                    return;
                };
                if read == 0 {
                    return;
                }
                for chunk in buffer[..read].chunks_exact(EVENT_BYTES) {
                    let Some(event) = InputEvent32::decode(chunk) else {
                        continue;
                    };
                    if trace {
                        println!(
                            "raw type={} code={} value={}",
                            event.kind, event.code, event.value
                        );
                    }
                    let pose = *decoder_pose.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(touch) = decoder.push(event, &pose) {
                        if sender.send(touch).is_err() {
                            return;
                        }
                    }
                    if decoder.needs_resynchronization() {
                        let snapshot = input::touch_snapshot(&reader);
                        if trace {
                            println!("touch resynchronization: {snapshot:?}");
                        }
                        decoder.resynchronize(snapshot.ok());
                    }
                }
            }
        });

        // Quiescence is simply the absence of any touch for a whole window,
        // observed on that same stream. Grabbing while a finger is down would
        // leave the stock reader waiting forever for a release it never sees.
        wait_for_quiescence(&events, &quiescent)?;

        // Measured on the Clara BW: EVIOCGRAB succeeds and then this kernel
        // stops delivering events to the grabbing client entirely. The same
        // binary reading the same node receives every report without it and
        // none with it, so the grab is off by default. It is not needed in the
        // first place, because a session only runs once the stock reader has
        // been stopped and nothing else reads the panel then. The switch stays
        // so other firmware can be retested rather than assumed.
        let grabbed = std::env::var_os("KOBO_TOUCH_GRAB").is_some();
        if grabbed {
            input::set_exclusive(&device, true).map_err(|error| {
                if error.raw_os_error() == Some(16) {
                    InputError::AlreadyGrabbed
                } else {
                    InputError::Io(error)
                }
            })?;
        }

        Ok(Self {
            device,
            events: Some(events),
            released: false,
            grabbed,
            quiet: quiescent,
            pose: shared_pose,
        })
    }

    /// The pose contacts are currently mapped through.
    #[must_use]
    pub fn pose(&self) -> PanelPose<'static> {
        *self.pose.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Maps every later contact through `pose` instead.
    ///
    /// For a calibration taken during the session. A contact already in
    /// progress finishes under whichever pose its last frame was read with,
    /// so callers change it between taps rather than during one.
    pub fn set_pose(&self, pose: PanelPose<'static>) {
        *self.pose.lock().unwrap_or_else(PoisonError::into_inner) = pose;
    }

    /// A live observation from the one input decoder, including dropped-report
    /// resynchronization. Hosts must treat false as an outstanding contact.
    #[must_use]
    pub fn quiescence(&self) -> Quiescence {
        self.quiet.clone()
    }

    /// Waits up to `timeout` for the next touch.
    ///
    /// Returns `None` when nothing arrived in time, which is the normal idle
    /// case rather than an error.
    #[must_use]
    pub fn next_touch(&self, timeout: Duration) -> Option<TouchEvent> {
        self.events.as_ref()?.recv_timeout(timeout).ok()
    }

    /// Hands the touch stream to a caller that multiplexes several sources.
    ///
    /// A runtime waiting on both touches and application messages must block on
    /// a single channel; polling each in turn with a short timeout would keep
    /// the processor awake between events, which on a device that idles at zero
    /// power is a battery defect. Returns `None` if the stream was already
    /// taken.
    pub fn take_events(&mut self) -> Option<Receiver<TouchEvent>> {
        self.events.take()
    }

    /// Gives the touch device back to the stock reader.
    ///
    /// This is explicit rather than a `Drop` guard because release builds abort
    /// on panic and would never run one. Closing the file would release the
    /// grab anyway; doing it deliberately means the release is visible in the
    /// code that owns the handoff.
    ///
    /// # Errors
    ///
    /// Returns an error when the ungrab fails, which leaves the kernel to
    /// release the grab when the process exits.
    pub fn release(&mut self) -> Result<(), InputError> {
        if self.released {
            return Ok(());
        }
        self.released = true;
        if self.grabbed {
            input::set_exclusive(&self.device, false)?;
        }
        Ok(())
    }
}

/// Blocks until no touch has been reported for [`QUIESCENT_WINDOW`].
fn wait_for_quiescence(
    events: &Receiver<TouchEvent>,
    quiescent: &Quiescence,
) -> Result<(), InputError> {
    wait_for_quiescence_for(events, quiescent, QUIESCENT_WINDOW, QUIESCENT_TIMEOUT)
}

fn wait_for_quiescence_for(
    events: &Receiver<TouchEvent>,
    quiescent: &Quiescence,
    window: Duration,
    timeout: Duration,
) -> Result<(), InputError> {
    let deadline = Instant::now() + timeout;
    loop {
        match events.recv_timeout(window) {
            Err(RecvTimeoutError::Timeout) if quiescent.is_quiet() => return Ok(()),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(InputError::Io(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "touch reader stopped before quiescence was established",
                )))
            }
            Err(RecvTimeoutError::Timeout) | Ok(_) => {
                if Instant::now() >= deadline {
                    return Err(InputError::NeverQuiescent);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{InputError, EVENT_BYTES, QUIESCENT_TIMEOUT, QUIESCENT_WINDOW};

    #[test]
    fn a_disconnected_decoder_never_reports_safe_input() {
        let quiet = super::Quiescence::default();
        assert!(!quiet.is_quiet());
        let reader = super::DecoderLifetime::new(quiet.clone());
        assert!(quiet.is_quiet());
        drop(reader);
        assert!(!quiet.is_quiet());
        // Forgetting what was on it does not make an unread panel known.
        assert!(!quiet.forget());
        assert!(!quiet.is_quiet());
    }

    /// Presses the panel at one place, the way the Clara BW reports it.
    fn press(quiet: &super::Quiescence) -> Option<crate::touch::TouchEvent> {
        press_into(&mut quiet.contacts())
    }

    fn press_into(contacts: &mut super::Contacts) -> Option<crate::touch::TouchEvent> {
        let pose = kobo_profile::PanelPose::reference(&kobo_profile::CLARA_BW_391);
        [(3, 57, 0), (3, 53, 374), (3, 54, 267), (0, 2, 0), (0, 0, 0)]
            .into_iter()
            .filter_map(|(kind, code, value)| {
                let event = crate::touch::InputEvent32 { kind, code, value };
                contacts.decoder.push(event, &pose)
            })
            .last()
    }

    #[test]
    fn a_finger_that_lifted_while_the_reader_slept_is_forgotten_once_it_is_awake() {
        let quiet = super::Quiescence::default();
        let _reader = super::DecoderLifetime::new(quiet.clone());
        assert!(!quiet.forget(), "nothing was held");
        assert!(press(&quiet).is_some());
        assert!(!quiet.is_quiet());
        assert!(quiet.forget());
        assert!(quiet.is_quiet());
        // The next touch is a press like any other.
        assert!(matches!(
            press(&quiet),
            Some(crate::touch::TouchEvent::Down { .. })
        ));
        assert!(!quiet.is_quiet());
    }

    /// The kernel can still hold the press itself when the reader wakes, and
    /// forgetting before it is read would leave the finger down for good.
    #[cfg(unix)]
    #[test]
    fn a_press_the_kernel_still_holds_is_read_before_the_finger_is_forgotten() {
        use std::io::{Read, Write};

        let (theirs, mut ours) = std::os::unix::net::UnixStream::pair().expect("a pair");
        let file = |stream: std::os::unix::net::UnixStream| {
            std::fs::File::from(std::os::fd::OwnedFd::from(stream))
        };
        let mut panel = file(theirs);
        let quiet = super::Quiescence {
            device: Some(std::sync::Arc::new(panel.try_clone().expect("a handle"))),
            ..super::Quiescence::default()
        };
        let reading = super::DecoderLifetime::new(quiet.clone());
        ours.write_all(&[1]).expect("a report");
        let late = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(40));
            assert!(kobo_abi::input::readable(&panel, None).expect("a panel"));
            // Read and decoded under one lock, as the reader thread does it.
            // Let go of in between, the press would be nowhere to be seen.
            let mut contacts = reading.0.contacts();
            panel.read_exact(&mut [0]).expect("the report");
            press_into(&mut contacts);
            drop(contacts);
            reading
        });
        // Longer than a session waits, for a machine too busy to run the thread.
        let held = quiet.forget_within(std::time::Duration::from_secs(20));
        assert!(held, "the press was read and then let go of");
        let _reading = late.join().expect("the reader thread");
        assert!(quiet.is_quiet());
    }

    #[test]
    fn an_evdev_event_is_sixteen_bytes_on_this_target() {
        // The device is 32-bit, so a timeval is two 32-bit words. Reading with
        // the host's 64-bit layout would misparse every event.
        assert_eq!(EVENT_BYTES, 16);
    }

    #[test]
    fn the_quiescent_window_is_shorter_than_the_timeout() {
        // Otherwise the first window would always exhaust the budget and a grab
        // could never be taken.
        assert!(QUIESCENT_WINDOW < QUIESCENT_TIMEOUT);
    }

    #[test]
    fn a_wrong_device_is_reported_with_both_names() {
        let error = InputError::WrongDevice {
            expected: "cyttsp5_mt".to_owned(),
            found: "something-else".to_owned(),
        };
        let message = error.to_string();
        assert!(message.contains("cyttsp5_mt"));
        assert!(message.contains("something-else"));
    }

    #[test]
    fn the_quiescence_error_explains_why_it_matters() {
        // This error exists to stop a specific bug, so the message says which.
        let message = InputError::NeverQuiescent.to_string();
        assert!(message.contains("released"));
    }

    #[test]
    fn a_busy_device_is_distinguished_from_other_errors() {
        // EBUSY means someone else holds the grab, which is actionable, unlike
        // a generic io error.
        assert_eq!(
            InputError::AlreadyGrabbed.to_string(),
            "another process already owns the touch device"
        );
    }
    #[test]
    fn silence_during_lost_input_does_not_count_as_quiescence() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let unknown = super::Quiescence::default();
        let result = super::wait_for_quiescence_for(
            &receiver,
            &unknown,
            std::time::Duration::from_millis(2),
            std::time::Duration::from_millis(10),
        );
        assert!(matches!(result, Err(InputError::NeverQuiescent)));
    }

    #[test]
    fn a_stopped_input_reader_is_not_a_quiet_panel() {
        let (sender, receiver) = std::sync::mpsc::channel();
        drop(sender);
        let quiet = super::Quiescence::default();
        let _reading = super::DecoderLifetime::new(quiet.clone());
        assert!(matches!(
            super::wait_for_quiescence(&receiver, &quiet),
            Err(InputError::Io(_))
        ));
    }
}
