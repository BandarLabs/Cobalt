//! The cable link: the reader's own SSH server, reachable down a USB cable.
//!
//! Everything a computer does to a reader it does over SSH, and until now
//! that meant Wi-Fi. A reader plugged into the same computer was only being
//! charged by it. This module offers the kernel's serial function on the USB
//! port and joins that serial line to the SSH server already listening on
//! the reader, so the same login, with the same key and the same host
//! identity, works with the radio off.
//!
//! Two things about this kernel decide the shape of the code, and both were
//! found the hard way on a reader. It keeps one device behind every gadget
//! under one fixed name, so there can only ever be one gadget, and a second
//! is refused as out of memory. And removing a gadget once left that device
//! behind, after which none could be made until the reader was restarted.
//! The reader's own software lives with the same kernel by making one gadget
//! under one name the first time it is needed and never removing it. So this
//! module uses that same gadget, makes it only if it is not there, and when
//! the link comes down takes out nothing but its own function. The stock
//! "connect to computer" finds its gadget exactly where it expects it.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The one gadget this kernel allows, under the name the reader's own
/// software gives it.
pub const GADGET: &str = "g1";

/// The serial function this module adds to that gadget and later takes out.
pub const FUNCTION: &str = "acm.cobalt";
const MIDI: &str = "midi.cobalt";
const HID: &str = "ffs.cobalt-keys";
#[cfg(feature = "device-write")]
mod keyboard;

/// The gadget's one configuration, again as the reader's own software names
/// it.
const CONFIGURATION: &str = "c.1";

/// The identifiers of a composite gadget made of standard functions, which
/// is what a serial line is. Every desktop system attaches its own serial
/// driver to it without being asked.
const VENDOR: &str = "0x1d6b";
const PRODUCT: &str = "0x0104";

/// What the serial number a computer sees begins with.
///
/// A Mac names the port after the serial number and Linux puts it in the
/// port's stable name, so this is how a computer tells a reader's line from
/// a modem's or a microcontroller's without opening either.
pub const SERIAL_PREFIX: &str = "cobalt";

/// What the computer is told this device is.
#[derive(Debug, Clone, Copy)]
pub struct Identity<'a> {
    /// The model, as the owner would say it.
    pub product: &'a str,
    /// What follows [`SERIAL_PREFIX`] in the serial number. Letters and
    /// digits only, because it becomes part of a port's name.
    pub serial: &'a str,
}

/// Why the link was left down without anything having gone wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skipped {
    /// This reader has no USB controller a gadget can use.
    NoController,
    /// The port is already serving something else, which on a reader is its
    /// own storage mode. That owns the library while it is up, and nothing
    /// here may reach under it.
    InUse,
}

/// The serial line the link is carried on, once it is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Which of the kernel's gadget serial lines this function was given.
    pub port: u32,
}

impl Line {
    /// The device a program on the reader opens to talk down the cable.
    #[must_use]
    pub fn device(&self) -> PathBuf {
        PathBuf::from(format!("/dev/ttyGS{}", self.port))
    }
}

/// Whether anything is feeding the reader power, which is the only sign of a
/// cable this module needs.
///
/// A wall charger answers yes too. Offering a serial line to a charger costs
/// nothing and nobody is there to see it, and telling the two apart would
/// mean trusting a charger-type reading that differs from model to model.
#[must_use]
pub fn cable_present_at(supplies: &Path) -> bool {
    let Ok(entries) = fs::read_dir(supplies) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let supply = entry.path();
        let kind = fs::read_to_string(supply.join("type")).unwrap_or_default();
        let online = fs::read_to_string(supply.join("online")).unwrap_or_default();
        kind.trim() != "Battery" && online.trim().parse::<u32>().is_ok_and(|value| value != 0)
    })
}

/// Offers the serial function on the USB port.
///
/// The gadget is made only if it is not there already. Whatever else was
/// linked into its configuration is unlinked first: the reader's storage
/// mode leaves its disk function linked after its first use, and binding
/// with that still in place would hand the computer the library's partition
/// while the reader has it mounted. Storage mode links it again by itself
/// the next time it is wanted.
///
/// Calling this while the link is already up changes nothing and answers
/// with the same line.
///
/// # Errors
/// Returns the kernel's refusal. Whatever this call linked is unlinked again
/// before it returns, so a failure leaves the port as it was found.
pub fn bring_up_at(
    gadgets: &Path,
    controllers: &Path,
    identity: Identity<'_>,
) -> io::Result<Result<Line, Skipped>> {
    compose(gadgets, controllers, identity, false, |_| Ok(()))
}

fn compose(
    gadgets: &Path,
    controllers: &Path,
    identity: Identity<'_>,
    extras: bool,
    prepare_keys: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<Result<Line, Skipped>> {
    let Some(controller) = controller_at(controllers) else {
        return Ok(Err(Skipped::NoController));
    };
    let gadget = gadgets.join(GADGET);
    let configuration = gadget.join("configs").join(CONFIGURATION);
    let function = gadget.join("functions").join(FUNCTION);
    let link = configuration.join(FUNCTION);

    let bound = fs::read_to_string(gadget.join("UDC")).unwrap_or_default();
    if !bound.trim().is_empty() {
        return Ok(if link.exists() {
            Ok(line_of(&function))
        } else {
            Err(Skipped::InUse)
        });
    }

    make(&gadget)?;
    fs::write(gadget.join("idVendor"), VENDOR)?;
    fs::write(gadget.join("idProduct"), PRODUCT)?;
    let strings = gadget.join("strings").join("0x409");
    make(&strings)?;
    fs::write(strings.join("manufacturer"), "Cobalt")?;
    fs::write(strings.join("product"), identity.product)?;
    fs::write(
        strings.join("serialnumber"),
        format!("{SERIAL_PREFIX}{}", identity.serial),
    )?;
    make(&configuration)?;
    make(&configuration.join("strings").join("0x409"))?;
    fs::write(
        configuration
            .join("strings")
            .join("0x409")
            .join("configuration"),
        "Cobalt",
    )?;
    make(&function)?;
    unlink_others(&configuration)?;
    if !link.exists() {
        std::os::unix::fs::symlink(&function, &link)?;
    }
    // Some controllers have fewer endpoints. Try the complete set first,
    // then drop the keyboard, then MIDI. Always preserve the serial port.
    if extras {
        let music = gadget.join("functions").join(MIDI);
        let port = configuration.join(MIDI);
        let has_midi = make(&music)
            .and_then(|()| std::os::unix::fs::symlink(&music, &port))
            .is_ok();
        let keys = configuration.join(HID);
        let hid = gadget.join("functions").join(HID);
        if make(&hid)
            .and_then(|()| prepare_keys(&hid))
            .and_then(|()| std::os::unix::fs::symlink(&hid, &keys))
            .is_ok()
        {
            if fs::write(gadget.join("UDC"), &controller).is_ok() {
                return Ok(Ok(line_of(&function)));
            }
            fs::remove_file(keys)?;
        }
        if has_midi {
            if fs::write(gadget.join("UDC"), &controller).is_ok() {
                return Ok(Ok(line_of(&function)));
            }
            fs::remove_file(port)?;
        }
    }
    if let Err(error) = fs::write(gadget.join("UDC"), &controller) {
        let _ = fs::remove_file(&link);
        return Err(error);
    }
    Ok(Ok(line_of(&function)))
}

/// Takes the serial function off the USB port.
///
/// The port is released and this module's function is unlinked. The gadget,
/// its configuration and the function's own directory stay, because removing
/// them is what once cost a reader its USB port until it was restarted.
/// Nothing is touched when the port is serving something this module did not
/// put there.
///
/// # Errors
/// Returns the kernel's refusal to release the port.
pub fn take_down_at(gadgets: &Path) -> io::Result<()> {
    let gadget = gadgets.join(GADGET);
    let link = gadget.join("configs").join(CONFIGURATION).join(FUNCTION);
    if fs::symlink_metadata(&link).is_err() {
        return Ok(());
    }
    // An empty line is how a gadget is told to let go of its controller.
    fs::write(gadget.join("UDC"), "\n")?;
    for name in [MIDI, HID] {
        let extra = link.with_file_name(name);
        if extra.is_symlink() {
            fs::remove_file(extra)?;
        }
    }
    fs::remove_file(&link)
}

/// A computer assigns an address before it asks permission to use a new
/// keyboard. Offer the storage handoff even while that decision is pending.
/// A charger only supplies power.
#[must_use]
pub fn computer_present_at(controllers: &Path) -> bool {
    controller_at(controllers).is_some_and(|controller| {
        fs::read_to_string(controllers.join(controller).join("state"))
            .is_ok_and(|state| matches!(state.trim(), "addressed" | "configured"))
    })
}

fn controller_at(controllers: &Path) -> Option<String> {
    let mut names: Vec<String> = fs::read_dir(controllers)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

fn line_of(function: &Path) -> Line {
    let port = fs::read_to_string(function.join("port_num"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0);
    Line { port }
}

/// Makes a directory that may already be there.
///
/// The kernel's configuration tree answers a directory that exists with the
/// same refusal as one it cannot make, so asking first is the only way to
/// tell them apart. The levels between are the kernel's own and are always
/// there on a reader; making them as well costs nothing and lets the same
/// code run against an ordinary directory.
fn make(directory: &Path) -> io::Result<()> {
    if directory.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(directory)
}

fn unlink_others(configuration: &Path) -> io::Result<()> {
    for entry in fs::read_dir(configuration)?.flatten() {
        let linked = fs::symlink_metadata(entry.path()).is_ok_and(|kind| kind.is_symlink());
        if linked && entry.file_name() != FUNCTION {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// How long a joined session may pass nothing in either direction before it
/// is taken to be abandoned.
///
/// A computer that goes away without closing its session leaves no sign on a
/// serial line. The computer's side asks the server for a sign of life well
/// inside this, so a session someone is still in never reaches it.
pub const QUIET_LIMIT: Duration = Duration::from_secs(90);

/// What the computer's end says first on the line, followed by [`MARK`]
/// characters of its own choosing and a line end.
///
/// The reader says the whole line back before anything else in the session,
/// and the computer throws away everything it hears before that. A serial
/// line has no connections: what the reader had queued for a client that
/// died is still on its way when the next one opens the port, and the
/// newcomer read the dead session's bytes as the start of its own. That was
/// found on a reader, by ending a client in the middle of a large file. A
/// line the computer has only just chosen cannot be among what was queued
/// before it chose.
pub const HELLO: &[u8] = b"cobalt-line ";

/// How many characters of the computer's choosing follow [`HELLO`].
pub const MARK: usize = 32;

/// The most the line may say before a hello is given up on and the oldest of
/// it forgotten.
const HELLO_WINDOW: usize = 512;

/// How long the reader keeps trying to say a hello back to a computer that
/// is not listening.
const ECHO_LIMIT: Duration = Duration::from_secs(5);

/// How long one wait for room on the line lasts before whoever is waiting
/// looks at whether it should still be waiting.
const ROOM_WAIT: Duration = Duration::from_millis(100);

/// One end of the serial line, as the joining code needs it.
///
/// A read that finds the line idle answers with nothing read, or with the
/// would-block or timed-out errors, rather than waiting for ever. That is
/// what lets the loop notice a finished session or a pulled cable while no
/// bytes are arriving. A write that finds the line full answers the same
/// way, for the reason [`Duplex::wait_for_room`] gives.
pub trait Duplex: Read + Write + Send + Sized + 'static {
    /// A second handle on the same line, for the thread writing to it.
    ///
    /// # Errors
    /// Returns the system's refusal to duplicate the handle.
    fn another(&self) -> io::Result<Self>;

    /// Whether the line has been hung up, after which this handle is dead.
    ///
    /// The kernel hangs a gadget's serial line up whenever the computer goes
    /// away. A handle opened before that reads as idle for ever afterwards,
    /// even once a computer is back, so the only cure is to open the line
    /// again, and this is how the loop learns that it must.
    fn hung_up(&self) -> bool {
        false
    }

    /// Waits, for no longer than `limit`, until the line can take more.
    ///
    /// A computer that has gone away stops reading without a word, and the
    /// line fills. A write that waited for it would hold its thread for
    /// ever, and with it the session that is trying to end and every
    /// session after. So writes never wait, and whoever is writing comes
    /// here between tries and then looks at whether to go on.
    fn wait_for_room(&self, limit: Duration) {
        thread::sleep(limit.min(Duration::from_millis(5)));
    }
}

/// The reader's end of the real line: one handle that reads and one that
/// writes.
///
/// They are opened apart because they want different things. Reads give up
/// after a fifth of a second with nothing, which is a setting of the line.
/// Writes must never wait at all, and that is a property of a handle, which
/// two handles made from one opening would share.
pub struct Serial {
    reading: fs::File,
    writing: fs::File,
}

impl Read for Serial {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reading.read(buffer)
    }
}

impl Write for Serial {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writing.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Duplex for Serial {
    fn another(&self) -> io::Result<Self> {
        Ok(Self {
            reading: self.reading.try_clone()?,
            writing: self.writing.try_clone()?,
        })
    }

    fn hung_up(&self) -> bool {
        polled(&self.reading, 0, Duration::ZERO) & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)
            != 0
    }

    fn wait_for_room(&self, limit: Duration) {
        polled(&self.writing, libc::POLLOUT, limit);
    }
}

/// What the kernel says of `file` within `limit`, asked about `events`.
fn polled(file: &fs::File, events: libc::c_short, limit: Duration) -> libc::c_short {
    use std::os::fd::AsRawFd;

    let mut asked = libc::pollfd {
        fd: file.as_raw_fd(),
        events,
        revents: 0,
    };
    let wait = libc::c_int::try_from(limit.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: one valid `pollfd` is passed with a count of one, and the
    // descriptor is open for as long as `file` is borrowed.
    let answered = unsafe { libc::poll(&mut asked, 1, wait) };
    if answered > 0 {
        asked.revents
    } else {
        0
    }
}

/// Joins the line to the server, one session at a time, until told to stop
/// or until the line is hung up, when the caller has to open it again.
///
/// There is one owner of the line and it is this loop. An earlier trial used
/// separate programs for the two directions; the one reading the line
/// outlived each session and swallowed the next client's opening, so every
/// second login failed. Here the reading end is this thread, and nothing a
/// client sends can reach anything else.
///
/// A session begins when a [`HELLO`] arrives. The server is connected to
/// only then, so its greeting is never sent down a line nobody is listening
/// on, and the hello is said back before anything of the server's, which is
/// how the computer tells this session's bytes from an older one's. A
/// session ends when the server closes, when `keep_going` says no, when
/// `quiet_limit` passes in silence, or when another hello arrives. That last
/// one is a client that was ended without saying goodbye and has been
/// replaced: the serial line gives no other sign of it, and the newcomer is
/// served at once rather than left to time out against the dead session.
pub fn join<L: Duplex>(
    line: &mut L,
    server: SocketAddr,
    keep_going: &dyn Fn() -> bool,
    quiet_limit: Duration,
) {
    let mut carried: Vec<u8> = Vec::new();
    while keep_going() {
        let Some((hello, behind)) = hello(line, std::mem::take(&mut carried), keep_going) else {
            return;
        };
        let Ok(mut stream) = TcpStream::connect_timeout(&server, Duration::from_secs(3)) else {
            // No server to join to. The client gives up by itself, and the
            // pause keeps a line full of hellos from spinning this loop.
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        let _ = stream.set_nodelay(true);
        let asked = Instant::now();
        let said = pass_down(line, &hello, &|| {
            !keep_going() || asked.elapsed() > ECHO_LIMIT
        });
        if said && stream.write_all(&behind).is_ok() {
            carried = session(line, &mut stream, keep_going, quiet_limit);
        }
        let _ = stream.shutdown(Shutdown::Both);
    }
}

/// Waits for a computer's hello and answers with it and with whatever
/// arrived behind it, or with nothing once told to stop or hung up on.
///
/// `seen` is what has been read from the line already. Everything before a
/// hello is skipped, so what a finished session left on the line needs no
/// clearing away.
fn hello<L: Duplex>(
    line: &mut L,
    mut seen: Vec<u8>,
    keep_going: &dyn Fn() -> bool,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let whole = HELLO.len() + MARK + 1;
    let mut chunk = [0_u8; 256];
    loop {
        if let Some(start) = find(&seen, HELLO) {
            if seen.len() - start >= whole {
                let mark = &seen[start + HELLO.len()..start + whole];
                if mark[..MARK].iter().all(u8::is_ascii_hexdigit) && mark[MARK] == b'\n' {
                    let behind = seen.split_off(start + whole);
                    return Some((seen.split_off(start), behind));
                }
                // The word without what has to follow it. Look past it.
                seen.drain(..=start);
                continue;
            }
            seen.drain(..start);
        } else if seen.len() > HELLO_WINDOW {
            // Keep only what could still be the start of a hello.
            let keep = seen.len() - (HELLO.len() - 1);
            seen.drain(..keep);
        }
        if !keep_going() {
            return None;
        }
        match read_some(line, &mut chunk)? {
            0 if line.hung_up() => return None,
            count => seen.extend_from_slice(&chunk[..count]),
        }
    }
}

/// Carries one session until either end is done with it, and answers with
/// whatever was read of a hello that cut it short.
fn session<L: Duplex>(
    line: &mut L,
    stream: &mut TcpStream,
    keep_going: &dyn Fn() -> bool,
    quiet_limit: Duration,
) -> Vec<u8> {
    let (Ok(mut down), Ok(mut from_server)) = (line.another(), stream.try_clone()) else {
        return Vec::new();
    };
    let finished = Arc::new(AtomicBool::new(false));
    let over = Arc::new(AtomicBool::new(false));
    let last = Arc::new(Mutex::new(Instant::now()));
    let answering = {
        let (finished, over, last) = (Arc::clone(&finished), Arc::clone(&over), Arc::clone(&last));
        thread::spawn(move || {
            let mut buffer = vec![0_u8; 16 * 1024];
            loop {
                match from_server.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        if !pass_down(&mut down, &buffer[..count], &|| over.load(Ordering::SeqCst))
                        {
                            break;
                        }
                        touch(&last);
                    }
                }
            }
            finished.store(true, Ordering::SeqCst);
        })
    };
    let mut newcomer = Vec::new();
    // The end of what was last passed on, kept so a hello split across two
    // reads is still seen.
    let mut tail: Vec<u8> = Vec::new();
    let mut buffer = vec![0_u8; 16 * 1024];
    while keep_going() && !finished.load(Ordering::SeqCst) {
        match read_some(line, &mut buffer) {
            None => break,
            Some(0) => {
                let quiet = last.lock().map_or(Duration::ZERO, |last| last.elapsed());
                if quiet > quiet_limit || line.hung_up() {
                    break;
                }
            }
            Some(count) => {
                let kept = tail.len();
                tail.extend_from_slice(&buffer[..count]);
                // An encrypted stream holds these twelve bytes by chance
                // far less often than once in the life of the universe.
                if let Some(start) = find(&tail, HELLO) {
                    let old = start.saturating_sub(kept);
                    let _ = stream.write_all(&buffer[..old]);
                    newcomer = tail.split_off(start);
                    break;
                }
                if stream.write_all(&buffer[..count]).is_err() {
                    break;
                }
                let keep = tail.len().min(HELLO.len() - 1);
                tail.drain(..tail.len() - keep);
                touch(&last);
            }
        }
    }
    // The answering thread is told the session is over, which takes it out
    // of a write to a line nobody is reading, and the server's end is
    // closed, which takes it out of a read. Only then is it waited for, so
    // that nothing of this session can be written once the next has begun.
    over.store(true, Ordering::SeqCst);
    let _ = stream.shutdown(Shutdown::Both);
    let _ = answering.join();
    newcomer
}

/// Writes all of `bytes` to the line, and answers whether it did. It stops
/// short when the line fails or when `give_up` says to.
fn pass_down<L: Duplex>(line: &mut L, mut bytes: &[u8], give_up: &dyn Fn() -> bool) -> bool {
    while !bytes.is_empty() {
        if give_up() {
            return false;
        }
        match line.write(bytes) {
            Ok(0) => return false,
            Ok(count) => bytes = &bytes[count..],
            Err(error) if idle(&error) => line.wait_for_room(ROOM_WAIT),
            Err(_) => return false,
        }
    }
    true
}

fn touch(last: &Mutex<Instant>) {
    if let Ok(mut last) = last.lock() {
        *last = Instant::now();
    }
}

/// Whether `error` only means there was nothing to do just now.
fn idle(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

/// Reads what the line has, answering zero when it is idle and nothing when
/// it has failed.
fn read_some<L: Duplex>(line: &mut L, buffer: &mut [u8]) -> Option<usize> {
    match line.read(buffer) {
        Ok(count) => Some(count),
        Err(error) if idle(&error) => Some(0),
        Err(_) => None,
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The places the kernel keeps gadgets, controllers and power supplies.
#[cfg(feature = "device-write")]
mod device {
    pub const GADGETS: &str = "/sys/kernel/config/usb_gadget";
    pub const CONTROLLERS: &str = "/sys/class/udc";
    pub const SUPPLIES: &str = "/sys/class/power_supply";
}

/// Whether the reader is being fed power.
#[cfg(feature = "device-write")]
#[must_use]
pub fn cable_present() -> bool {
    cable_present_at(Path::new(device::SUPPLIES))
}

/// Offers the serial function on this reader's USB port.
///
/// # Errors
/// As [`bring_up_at`].
#[cfg(feature = "device-write")]
pub fn bring_up(identity: Identity<'_>) -> io::Result<Result<Line, Skipped>> {
    bring_up_at(
        Path::new(device::GADGETS),
        Path::new(device::CONTROLLERS),
        identity,
    )
}

/// Held while the port is being changed, so the end of a session taking
/// the link down cannot cross the loop in [`serve`] putting it up.
#[cfg(feature = "device-write")]
static PORT: Mutex<()> = Mutex::new(());

/// Takes the serial function off this reader's USB port.
///
/// A caller that wants it to stay down makes whatever [`serve`] asks say so
/// first. The loop asks again with the port held, so nothing it had already
/// begun can put the link back afterwards.
///
/// # Errors
/// As [`take_down_at`].
#[cfg(feature = "device-write")]
pub fn take_down() -> io::Result<()> {
    let _held = PORT.lock();
    take_down_at(Path::new(device::GADGETS))?;
    keyboard::stop();
    Ok(())
}

/// Whether a computer has addressed or configured this reader's USB port.
#[cfg(feature = "device-write")]
#[must_use]
pub fn computer_present() -> bool {
    computer_present_at(Path::new(device::CONTROLLERS))
}

/// Opens the Cobalt keyboard only when the reader owns the active interface.
///
/// # Errors
/// Returns an error if USB keyboard mode is unavailable or disconnected.
#[cfg(feature = "device-write")]
pub fn open_keyboard() -> io::Result<fs::File> {
    let root = Path::new(device::GADGETS).join(GADGET);
    if !root
        .join("configs")
        .join(CONFIGURATION)
        .join(HID)
        .is_symlink()
    {
        return Err(io::ErrorKind::NotConnected.into());
    }
    keyboard::open()
}

/// How long the line's device is waited for after its function is bound.
#[cfg(feature = "device-write")]
const NODE_WAIT: Duration = Duration::from_secs(3);

/// Opens the serial line for [`join`].
///
/// The line is put in raw mode, since it carries an encrypted stream and
/// every byte matters, and its reads are made to give up after a fifth of a
/// second with nothing, which is the idle answer [`Duplex`] asks for. The
/// device is made a moment after the function is bound, so it is waited for
/// briefly: on a reader the first opening came too early and was refused.
///
/// # Errors
/// Returns the system's refusal to open or configure the line.
#[cfg(feature = "device-write")]
pub fn open(line: &Line) -> io::Result<Serial> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let device = line.device();
    let bound = Instant::now();
    while !device.exists() && bound.elapsed() < NODE_WAIT {
        thread::sleep(Duration::from_millis(100));
    }
    let reading = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(&device)?;
    // SAFETY: `termios` is plain data that the kernel fills in whole, and
    // the descriptor is open for the length of both calls.
    unsafe {
        let mut settings: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(reading.as_raw_fd(), &mut settings) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::cfmakeraw(&mut settings);
        settings.c_cflag |= libc::CLOCAL | libc::CREAD;
        settings.c_cc[libc::VMIN] = 0;
        settings.c_cc[libc::VTIME] = 2;
        if libc::tcsetattr(reading.as_raw_fd(), libc::TCSANOW, &settings) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let writing = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(&device)?;
    Ok(Serial { reading, writing })
}

/// How often the reader looks at whether the link is still wanted.
#[cfg(feature = "device-write")]
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Keeps the link as `wanted` says it should be, for as long as the process
/// lives: up and joined to `server` while it is wanted, down while it is not.
///
/// `wanted` is asked every couple of seconds, so a cable pulled out has its
/// function taken off the port well before the reader could think of
/// sleeping, and a cable put back is served again without anyone touching
/// the reader. `note` is told, once each time it changes, what the link is
/// doing, for the session's log.
#[cfg(feature = "device-write")]
pub fn serve(
    identity: Identity<'_>,
    server: SocketAddr,
    wanted: &dyn Fn() -> bool,
    note: &dyn Fn(&str),
) -> ! {
    serve_live(identity, server, wanted, &|| true, &|| false, note)
}

/// Like [`serve`], with USB keyboard and MIDI when the owner opts in before binding.
#[cfg(feature = "device-write")]
pub fn serve_live(
    identity: Identity<'_>,
    server: SocketAddr,
    wanted: &dyn Fn() -> bool,
    paired: &dyn Fn() -> bool,
    extras: &dyn Fn() -> bool,
    note: &dyn Fn(&str),
) -> ! {
    use std::cell::Cell;

    let mut said = String::new();
    let mut say = |words: String| {
        if words != said {
            note(&words);
            said = words;
        }
    };
    let mut up = false;
    loop {
        if !wanted() {
            if up {
                match take_down() {
                    Ok(()) => say("cable link is down".to_owned()),
                    Err(error) => say(format!("cable link could not be taken down: {error}")),
                }
                up = false;
            }
            thread::sleep(LOOK_EVERY);
            continue;
        }
        let brought = {
            let _held = PORT.lock();
            // Asked again with the port held: see [`take_down`].
            if !wanted() {
                continue;
            }
            compose(
                Path::new(device::GADGETS),
                Path::new(device::CONTROLLERS),
                identity,
                extras(),
                |_| {
                    keyboard::start()
                        .inspect_err(|error| note(&format!("USB keyboard unavailable: {error}")))
                },
            )
        };
        match brought {
            Ok(Ok(line)) => {
                up = true;
                // Standalone keyboard and MIDI work without setup. No
                // unpaired reader gets a path to the login server.
                if !paired() {
                    thread::sleep(LOOK_EVERY);
                    continue;
                }
                match open(&line) {
                    Ok(mut file) => {
                        say(format!("cable link is up on {}", line.device().display()));
                        let looked = Cell::new(Instant::now());
                        let still = Cell::new(true);
                        join(
                            &mut file,
                            server,
                            &|| {
                                if looked.get().elapsed() >= LOOK_EVERY {
                                    looked.set(Instant::now());
                                    still.set(wanted() && paired());
                                }
                                still.get()
                            },
                            QUIET_LIMIT,
                        );
                    }
                    Err(error) => say(format!("cable link could not open its line: {error}")),
                }
            }
            Ok(Err(Skipped::NoController)) => say("cable link: no USB controller".to_owned()),
            Ok(Err(Skipped::InUse)) => say("cable link: the port is in use".to_owned()),
            Err(error) => say(format!("cable link could not come up: {error}")),
        }
        thread::sleep(LOOK_EVERY);
    }
}

/// Why the computer's end of the line could not be carried.
#[derive(Debug)]
pub enum CarryError {
    /// Another program has the port, which is another session on this
    /// cable.
    Busy,
    /// The port could not be opened or set up.
    Port(io::Error),
    /// The reader never said the hello back.
    Silent,
}

impl std::fmt::Display for CarryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => write!(formatter, "the cable is in use by another program"),
            Self::Port(error) => write!(formatter, "the cable's port did not open: {error}"),
            Self::Silent => write!(formatter, "the reader did not answer on the cable"),
        }
    }
}

/// How long the computer's end waits for the reader to say its hello back.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// The most of the client's bytes held for a port that is not taking them.
const HELD: usize = 256 * 1024;

/// The computer's end: carries this process's input to the serial port and
/// what the port says to this process's output, until either closes.
///
/// It is what an SSH client is given to run in place of a network
/// connection. The port is taken for this process alone while it runs: two
/// sessions writing to one serial line would each be reading pieces of the
/// other's answers, and neither could tell.
///
/// # Errors
/// Returns why the port could not be taken, or that the reader never
/// answered. Once the reader has, this returns only when the session is
/// over.
pub fn carry(port: &Path) -> Result<(), CarryError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    // Opened without waiting, because some serial drivers hold an ordinary
    // open until a carrier signal this kind of port never raises, and left
    // that way, because [`carry_between`] never waits inside a read.
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(port)
        .map_err(|error| {
            if error.raw_os_error() == Some(libc::EBUSY) {
                CarryError::Busy
            } else {
                CarryError::Port(error)
            }
        })?;
    let descriptor = file.as_raw_fd();
    // SAFETY: the descriptor is open for all of these calls, `termios` is
    // plain data the kernel fills in whole, and the request takes no
    // argument beyond the ones given. The request number is cast because
    // its type differs between systems and the call's does too.
    unsafe {
        if libc::ioctl(descriptor, libc::TIOCEXCL as _) != 0 {
            return Err(CarryError::Port(io::Error::last_os_error()));
        }
        let mut settings: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(descriptor, &mut settings) != 0 {
            return Err(CarryError::Port(io::Error::last_os_error()));
        }
        libc::cfmakeraw(&mut settings);
        settings.c_cflag |= libc::CLOCAL | libc::CREAD;
        settings.c_cc[libc::VMIN] = 1;
        settings.c_cc[libc::VTIME] = 0;
        if libc::tcsetattr(descriptor, libc::TCSANOW, &settings) != 0 {
            return Err(CarryError::Port(io::Error::last_os_error()));
        }
    }
    let mut mark = [0_u8; MARK / 2];
    crate::entropy::random_bytes(&mut mark).map_err(CarryError::Port)?;
    carry_between(descriptor, 0, 1, &hello_with(&mark), ANSWER_LIMIT)
}

/// The line a computer opens a session with: [`HELLO`], `mark` written out
/// as [`MARK`] characters, and a line end.
fn hello_with(mark: &[u8]) -> Vec<u8> {
    let mut line = HELLO.to_vec();
    for byte in mark {
        line.extend_from_slice(format!("{byte:02x}").as_bytes());
    }
    line.push(b'\n');
    line
}

/// Carries `input` to `port` and `port` to `output`, after saying `hello`
/// and hearing it back.
///
/// Everything the port says before the hello comes back belongs to some
/// earlier session and is thrown away, which is the computer's half of what
/// [`HELLO`] describes.
///
/// One thread does all of it, waiting on the port and the input together
/// and never inside a read. The first version read the port from a thread
/// of its own that waited in the read, and on a Mac the reader's stream
/// would now and then stop in the middle of a large file and never start
/// again. Thirty transfers in a row done this way, while the reader was
/// busy on Wi-Fi, all arrived whole.
fn carry_between(
    port: libc::c_int,
    input: libc::c_int,
    output: libc::c_int,
    hello: &[u8],
    answer_limit: Duration,
) -> Result<(), CarryError> {
    let began = Instant::now();
    // Owed to the port. The hello goes first and the client's own opening
    // follows straight behind it, which the reader holds until it is ready.
    let mut owed = hello.to_vec();
    // What the port has said so far, while the hello is still awaited.
    let mut unanswered = Some(Vec::new());
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if unanswered.is_some() && began.elapsed() > answer_limit {
            return Err(CarryError::Silent);
        }
        let ready = ready(port, (owed.len() < HELD).then_some(input), !owed.is_empty());
        if ready.port_has {
            match read_from(port, &mut buffer) {
                Some(0) => return Ok(()),
                Some(count) => {
                    let said = &buffer[..count];
                    if let Some(before) = unanswered.as_mut() {
                        before.extend_from_slice(said);
                        if let Some(start) = find(before, hello) {
                            let after = before.split_off(start + hello.len());
                            unanswered = None;
                            if !write_all_to(output, &after) {
                                return Ok(());
                            }
                        } else {
                            let keep = before.len().min(hello.len() - 1);
                            before.drain(..before.len() - keep);
                        }
                    } else if !write_all_to(output, said) {
                        return Ok(());
                    }
                }
                None => {}
            }
        }
        if ready.input_has {
            match read_from(input, &mut buffer) {
                // The client has closed its end, so the session is over.
                Some(0) => return Ok(()),
                Some(count) => owed.extend_from_slice(&buffer[..count]),
                None => {}
            }
        }
        if ready.port_takes {
            // SAFETY: the pointer and length are those of a live vector and
            // the descriptor is open for the length of the call.
            let wrote = unsafe { libc::write(port, owed.as_ptr().cast(), owed.len()) };
            if let Ok(wrote) = usize::try_from(wrote) {
                owed.drain(..wrote);
            } else if !idle(&io::Error::last_os_error()) {
                return Ok(());
            }
        }
    }
}

/// What [`carry_between`] can do without waiting.
struct Ready {
    port_has: bool,
    input_has: bool,
    port_takes: bool,
}

/// Waits a quarter of a second at most for the port to have something, for
/// `input` to have something if it is asked about, or for the port to take
/// more if there is more to give it.
///
/// It asks with `select`, because on a Mac `poll` does not answer for
/// serial devices.
fn ready(port: libc::c_int, input: Option<libc::c_int>, giving: bool) -> Ready {
    // SAFETY: the sets are plain data initialised by `FD_ZERO` before use,
    // every descriptor put in them is open and small, and `select` is given
    // one more than the largest of them.
    unsafe {
        let mut reads: libc::fd_set = std::mem::zeroed();
        let mut writes: libc::fd_set = std::mem::zeroed();
        libc::FD_ZERO(&mut reads);
        libc::FD_ZERO(&mut writes);
        libc::FD_SET(port, &mut reads);
        if let Some(input) = input {
            libc::FD_SET(input, &mut reads);
        }
        if giving {
            libc::FD_SET(port, &mut writes);
        }
        let mut wait = libc::timeval {
            tv_sec: 0,
            tv_usec: 250_000,
        };
        let most = port.max(input.unwrap_or(0));
        let answered = libc::select(
            most + 1,
            &mut reads,
            &mut writes,
            std::ptr::null_mut(),
            &mut wait,
        );
        if answered <= 0 {
            return Ready {
                port_has: false,
                input_has: false,
                port_takes: false,
            };
        }
        Ready {
            port_has: libc::FD_ISSET(port, &reads),
            input_has: input.is_some_and(|input| libc::FD_ISSET(input, &reads)),
            port_takes: giving && libc::FD_ISSET(port, &writes),
        }
    }
}

/// Reads what `descriptor` has: a count, zero when it has closed or failed,
/// and nothing when there was nothing just now.
fn read_from(descriptor: libc::c_int, buffer: &mut [u8]) -> Option<usize> {
    // SAFETY: the pointer and length are those of a live slice and the
    // descriptor is open for the length of the call.
    let count = unsafe { libc::read(descriptor, buffer.as_mut_ptr().cast(), buffer.len()) };
    match usize::try_from(count) {
        Ok(count) => Some(count),
        Err(_) if idle(&io::Error::last_os_error()) => None,
        Err(_) => Some(0),
    }
}

/// Writes all of `bytes` to `descriptor`, waiting for it, and answers
/// whether it took them.
fn write_all_to(descriptor: libc::c_int, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        // SAFETY: the pointer and length are those of a live slice and the
        // descriptor is open for the length of the call.
        let wrote = unsafe { libc::write(descriptor, bytes.as_ptr().cast(), bytes.len()) };
        match usize::try_from(wrote) {
            Ok(0) => return false,
            Ok(wrote) => bytes = &bytes[wrote..],
            Err(_) if idle(&io::Error::last_os_error()) => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{
        bring_up_at, cable_present_at, carry_between, compose, computer_present_at, hello_with,
        join, take_down_at, CarryError, Duplex, Identity, Line, Skipped, FUNCTION, GADGET, MARK,
        MIDI,
    };
    use std::fs;
    use std::io::{self, Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    const IDENTITY: Identity<'static> = Identity {
        product: "Cobalt on Clara BW",
        serial: "0a1b2c3d",
    };

    /// A directory laid out the way the kernel lays out its own, as far as
    /// this module looks: one controller, and no gadget yet.
    struct Tree {
        root: PathBuf,
    }

    impl Tree {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("cobalt-cable-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("gadgets")).unwrap();
            fs::create_dir_all(root.join("controllers").join("11211000.usb")).unwrap();
            Self { root }
        }

        fn gadgets(&self) -> PathBuf {
            self.root.join("gadgets")
        }

        fn controllers(&self) -> PathBuf {
            self.root.join("controllers")
        }

        fn gadget(&self) -> PathBuf {
            self.gadgets().join(GADGET)
        }

        fn bound(&self) -> String {
            fs::read_to_string(self.gadget().join("UDC"))
                .unwrap_or_default()
                .trim()
                .to_owned()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn supply(root: &Path, name: &str, kind: &str, online: &str) {
        let supply = root.join(name);
        fs::create_dir_all(&supply).unwrap();
        fs::write(supply.join("type"), kind).unwrap();
        fs::write(supply.join("online"), online).unwrap();
    }

    #[test]
    fn music_and_serial_share_one_bind_and_leave_no_link() {
        let tree = Tree::new("music");
        compose(&tree.gadgets(), &tree.controllers(), IDENTITY, true, |_| {
            Ok(())
        })
        .unwrap()
        .unwrap();
        let config = tree.gadget().join("configs/c.1");
        assert!(config.join(MIDI).exists() && config.join(FUNCTION).exists());
        assert!(config.join(super::HID).is_symlink());
        take_down_at(&tree.gadgets()).unwrap();
        assert!(!config.join(MIDI).is_symlink() && !config.join(FUNCTION).is_symlink());
        assert!(!config.join(super::HID).is_symlink());
        assert!(tree.gadget().is_dir());
    }

    #[test]
    fn the_link_comes_up_on_a_port_nothing_has_used_and_names_itself() {
        let tree = Tree::new("fresh");
        let line = bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY)
            .unwrap()
            .unwrap();
        assert_eq!(line, Line { port: 0 });
        assert_eq!(line.device(), PathBuf::from("/dev/ttyGS0"));
        assert_eq!(tree.bound(), "11211000.usb");
        let strings = tree.gadget().join("strings").join("0x409");
        assert_eq!(
            fs::read_to_string(strings.join("product")).unwrap(),
            "Cobalt on Clara BW"
        );
        assert_eq!(
            fs::read_to_string(strings.join("serialnumber")).unwrap(),
            "cobalt0a1b2c3d"
        );
        assert_eq!(
            fs::read_to_string(strings.join("manufacturer")).unwrap(),
            "Cobalt"
        );
        assert!(tree.gadget().join("configs/c.1").join(FUNCTION).exists());
    }

    #[test]
    fn a_disk_function_left_linked_by_storage_mode_is_not_offered_with_the_line() {
        let tree = Tree::new("storage-left");
        let disk = tree.gadget().join("functions/mass_storage.0");
        fs::create_dir_all(&disk).unwrap();
        fs::create_dir_all(tree.gadget().join("configs/c.1")).unwrap();
        std::os::unix::fs::symlink(&disk, tree.gadget().join("configs/c.1/mass_storage.0"))
            .unwrap();
        bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY)
            .unwrap()
            .unwrap();
        assert!(fs::symlink_metadata(tree.gadget().join("configs/c.1/mass_storage.0")).is_err());
        // The function itself is storage mode's to keep.
        assert!(disk.is_dir());
    }

    #[test]
    fn a_port_serving_storage_mode_is_left_exactly_as_it_is() {
        let tree = Tree::new("in-use");
        fs::create_dir_all(tree.gadget().join("configs/c.1")).unwrap();
        fs::write(tree.gadget().join("UDC"), "11211000.usb\n").unwrap();
        fs::write(tree.gadget().join("idVendor"), "0x2237").unwrap();
        let answer = bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY).unwrap();
        assert_eq!(answer, Err(Skipped::InUse));
        assert_eq!(
            fs::read_to_string(tree.gadget().join("idVendor")).unwrap(),
            "0x2237"
        );
        take_down_at(&tree.gadgets()).unwrap();
        assert_eq!(tree.bound(), "11211000.usb");
    }

    #[test]
    fn bringing_the_link_up_twice_answers_the_same_line_and_changes_nothing() {
        let tree = Tree::new("twice");
        let first = bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY).unwrap();
        fs::write(
            tree.gadget()
                .join("functions")
                .join(FUNCTION)
                .join("port_num"),
            "1\n",
        )
        .unwrap();
        let second = bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY).unwrap();
        assert_eq!(first, Ok(Line { port: 0 }));
        assert_eq!(second, Ok(Line { port: 1 }));
        assert_eq!(tree.bound(), "11211000.usb");
    }

    #[test]
    fn taking_the_link_down_releases_the_port_and_keeps_the_gadget() {
        let tree = Tree::new("down");
        bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY)
            .unwrap()
            .unwrap();
        take_down_at(&tree.gadgets()).unwrap();
        assert_eq!(tree.bound(), "");
        assert!(tree.gadget().is_dir());
        assert!(tree.gadget().join("functions").join(FUNCTION).is_dir());
        assert!(!tree.gadget().join("configs/c.1").join(FUNCTION).exists());
        // And it comes up again afterwards, which is the whole of a cable
        // being pulled out and put back.
        bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY)
            .unwrap()
            .unwrap();
        assert_eq!(tree.bound(), "11211000.usb");
    }

    #[test]
    fn a_reader_with_no_usb_controller_is_skipped_and_nothing_is_made() {
        let tree = Tree::new("no-controller");
        fs::remove_dir_all(tree.controllers().join("11211000.usb")).unwrap();
        let answer = bring_up_at(&tree.gadgets(), &tree.controllers(), IDENTITY).unwrap();
        assert_eq!(answer, Err(Skipped::NoController));
        assert!(!tree.gadget().exists());
    }

    #[test]
    fn power_from_anything_but_the_battery_counts_as_a_cable() {
        let tree = Tree::new("power");
        let supplies = tree.root.join("supplies");
        supply(&supplies, "battery", "Battery\n", "1\n");
        supply(&supplies, "mains", "Mains\n", "0\n");
        assert!(!cable_present_at(&supplies));
        // This reader reports two, not one, with a computer on the cable.
        supply(&supplies, "mains", "Mains\n", "2\n");
        assert!(cable_present_at(&supplies));
        assert!(!cable_present_at(&tree.root.join("absent")));
    }

    #[test]
    fn a_computer_can_offer_storage_before_accepting_the_keyboard() {
        let tree = Tree::new("configured");
        let state = tree.controllers().join("11211000.usb").join("state");
        fs::write(&state, "not attached\n").unwrap();
        assert!(!computer_present_at(&tree.controllers()));
        fs::write(&state, "powered\n").unwrap();
        assert!(!computer_present_at(&tree.controllers()));
        fs::write(&state, "addressed\n").unwrap();
        assert!(computer_present_at(&tree.controllers()));
        fs::write(&state, "configured\n").unwrap();
        assert!(computer_present_at(&tree.controllers()));
    }

    /// The reader's end of a serial line, played by one end of a socket pair
    /// whose reads and writes give up when they cannot go on, as the real
    /// line's do.
    struct Wire(UnixStream);

    impl Wire {
        fn new(stream: UnixStream) -> Self {
            stream
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            Self(stream)
        }
    }

    impl Read for Wire {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for Wire {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl Duplex for Wire {
        fn another(&self) -> io::Result<Self> {
            self.0.try_clone().map(Wire)
        }
    }

    /// The line a computer opens a session with, its mark made of `digit`.
    fn hello_of(digit: char) -> Vec<u8> {
        format!("cobalt-line {}\n", digit.to_string().repeat(MARK)).into_bytes()
    }

    /// A server that greets, reads one line and says it back, once for each
    /// connection, and counts how many it had.
    fn server(sessions: usize) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let mut heard = Vec::new();
            for _ in 0..sessions {
                let (mut stream, _) = listener.accept().unwrap();
                stream.write_all(b"SSH-2.0-server\r\n").unwrap();
                let mut bytes = Vec::new();
                let mut one = [0_u8; 1];
                while stream.read(&mut one).unwrap_or(0) == 1 {
                    bytes.push(one[0]);
                    if bytes.ends_with(b"over\n") {
                        break;
                    }
                }
                heard.push(String::from_utf8_lossy(&bytes).into_owned());
                stream.write_all(b"heard\n").unwrap();
            }
            heard
        });
        (address, handle)
    }

    fn read_until(computer: &mut UnixStream, end: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut one = [0_u8; 1];
        while !bytes.ends_with(end) {
            assert_eq!(computer.read(&mut one).unwrap(), 1, "the line closed early");
            bytes.push(one[0]);
        }
        bytes
    }

    #[test]
    fn one_session_after_another_each_reaches_the_server_whole() {
        let (reader_end, mut computer) = UnixStream::pair().unwrap();
        let (address, heard) = server(3);
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire::new(reader_end);
                join(
                    &mut wire,
                    address,
                    &|| going.load(Ordering::SeqCst),
                    Duration::from_secs(30),
                );
            })
        };
        for (number, digit) in [(1, 'a'), (2, 'b'), (3, 'c')] {
            // What a session before this one left behind must not be taken
            // for the start of this one, nor swallow it.
            computer.write_all(b"\x00\x17left over").unwrap();
            computer.write_all(&hello_of(digit)).unwrap();
            computer
                .write_all(format!("SSH-2.0-client\r\nsession {number} over\n").as_bytes())
                .unwrap();
            // The hello comes back first, and the server's words only then.
            let mut expected = hello_of(digit);
            expected.extend_from_slice(b"SSH-2.0-server\r\nheard\n");
            assert_eq!(read_until(&mut computer, b"heard\n"), expected);
        }
        going.store(false, Ordering::SeqCst);
        joining.join().unwrap();
        assert_eq!(
            heard.join().unwrap(),
            [
                "SSH-2.0-client\r\nsession 1 over\n",
                "SSH-2.0-client\r\nsession 2 over\n",
                "SSH-2.0-client\r\nsession 3 over\n",
            ]
        );
    }

    #[test]
    fn a_line_that_never_says_a_whole_hello_never_reaches_the_server() {
        let (reader_end, mut computer) = UnixStream::pair().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire::new(reader_end);
                join(
                    &mut wire,
                    address,
                    &|| going.load(Ordering::SeqCst),
                    Duration::from_secs(30),
                );
            })
        };
        computer.write_all(&[b'A'; 2000]).unwrap();
        // A modem probe, a client with no hello, and the word with a mark
        // that is too short and one that is not made of the right letters.
        computer
            .write_all(b"AT+CGMI\r\nSSH-2.0-client\r\n")
            .unwrap();
        computer.write_all(b"cobalt-line 1234\n").unwrap();
        computer
            .write_all(format!("cobalt-line {}\n", "z".repeat(MARK)).as_bytes())
            .unwrap();
        thread::sleep(Duration::from_millis(200));
        assert!(listener.accept().is_err(), "noise was joined to the server");
        going.store(false, Ordering::SeqCst);
        joining.join().unwrap();
    }

    /// The reader's end of a line and the computer's, with a listener
    /// standing in for the server, joined with `quiet_limit`.
    fn joined(
        quiet_limit: Duration,
    ) -> (
        UnixStream,
        TcpListener,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let (reader_end, computer) = UnixStream::pair().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire::new(reader_end);
                join(
                    &mut wire,
                    address,
                    &|| going.load(Ordering::SeqCst),
                    quiet_limit,
                );
            })
        };
        (computer, listener, going, joining)
    }

    #[test]
    fn a_client_killed_without_a_goodbye_is_replaced_by_the_next_at_once() {
        let (mut computer, listener, going, joining) = joined(Duration::from_secs(30));
        computer.write_all(&hello_of('1')).unwrap();
        computer.write_all(b"SSH-2.0-first\r\nhalf a pack").unwrap();
        let (mut first, _) = listener.accept().unwrap();
        // The newcomer's hello arrives in two pieces, split inside the word
        // that marks it.
        computer.write_all(b"et cobalt-").unwrap();
        thread::sleep(Duration::from_millis(60));
        computer
            .write_all(&hello_of('2')[b"cobalt-".len()..])
            .unwrap();
        computer.write_all(b"SSH-2.0-second\r\nhello").unwrap();
        let (mut second, _) = listener.accept().unwrap();
        let mut old = Vec::new();
        first.read_to_end(&mut old).unwrap();
        // The dead session may be handed the first piece of the newcomer's
        // hello before it is seen for what it is, which harms nobody.
        assert!(
            old.starts_with(b"SSH-2.0-first\r\nhalf a packet "),
            "the first session lost what was its own: {old:?}"
        );
        let mut opening = [0_u8; 21];
        second.read_exact(&mut opening).unwrap();
        assert_eq!(&opening, b"SSH-2.0-second\r\nhello");
        going.store(false, Ordering::SeqCst);
        drop(second);
        joining.join().unwrap();
    }

    #[test]
    fn what_a_dead_session_left_unsent_never_reaches_the_client_after_it() {
        let (mut computer, listener, going, joining) = joined(Duration::from_secs(30));
        computer.write_all(&hello_of('1')).unwrap();
        computer.write_all(b"SSH-2.0-first\r\n").unwrap();
        let (first, _) = listener.accept().unwrap();
        // The server sends far more than the line holds to a computer that
        // has stopped reading, which is a client ended in the middle of a
        // large file. Found on a reader: the thread writing to the line
        // waited for ever, and the next client read this as its own.
        let flooding = thread::spawn(move || {
            let mut first = first;
            let flood = vec![0xA5_u8; 64 * 1024];
            while first.write_all(&flood).is_ok() {}
        });
        thread::sleep(Duration::from_millis(200));
        computer.write_all(&hello_of('2')).unwrap();
        computer.write_all(b"SSH-2.0-second\r\n").unwrap();
        let (mut second, _) = listener.accept().unwrap();
        second.write_all(b"SSH-2.0-server\r\nthe second").unwrap();
        // The computer throws away everything before its own hello comes
        // back, and what follows must be the second session's and nothing
        // else.
        read_until(&mut computer, &hello_of('2'));
        let mut after = [0_u8; 26];
        computer.read_exact(&mut after).unwrap();
        assert_eq!(&after, b"SSH-2.0-server\r\nthe second");
        flooding.join().unwrap();
        going.store(false, Ordering::SeqCst);
        drop(second);
        joining.join().unwrap();
    }

    #[test]
    fn a_session_that_falls_silent_is_ended() {
        let (mut computer, listener, going, joining) = joined(Duration::from_millis(200));
        computer.write_all(&hello_of('1')).unwrap();
        computer.write_all(b"SSH-2.0-gone\r\n").unwrap();
        let (mut first, _) = listener.accept().unwrap();
        // The computer says nothing more, as one whose cable was pulled
        // would. The server's end is closed for it.
        let mut rest = Vec::new();
        first.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"SSH-2.0-gone\r\n");
        going.store(false, Ordering::SeqCst);
        joining.join().unwrap();
    }

    /// The computer's end run between sockets: what stands in for the port,
    /// what the client writes to, what the client reads from, and the
    /// carrying itself.
    fn carried(
        hello: &[u8],
        answer_limit: Duration,
    ) -> (
        UnixStream,
        UnixStream,
        UnixStream,
        thread::JoinHandle<Result<(), CarryError>>,
    ) {
        use std::os::fd::IntoRawFd;

        let (port, reader) = UnixStream::pair().unwrap();
        let (input, client_out) = UnixStream::pair().unwrap();
        let (output, client_in) = UnixStream::pair().unwrap();
        port.set_nonblocking(true).unwrap();
        let hello = hello.to_vec();
        let (port, input, output) = (
            port.into_raw_fd(),
            input.into_raw_fd(),
            output.into_raw_fd(),
        );
        let carrying = thread::spawn(move || {
            let outcome = carry_between(port, input, output, &hello, answer_limit);
            // SAFETY: the three descriptors were taken from their sockets
            // above and nothing else closes them.
            unsafe {
                libc::close(port);
                libc::close(input);
                libc::close(output);
            }
            outcome
        });
        (reader, client_out, client_in, carrying)
    }

    #[test]
    fn the_computer_passes_on_only_what_follows_its_own_hello() {
        let hello = hello_with(&[0x5a; MARK / 2]);
        assert_eq!(
            hello,
            format!("cobalt-line {}\n", "5a".repeat(MARK / 2)).into_bytes()
        );
        let (mut reader, mut client_out, mut client_in, carrying) =
            carried(&hello, Duration::from_secs(10));
        // What an older session left on the line, with another computer's
        // hello among it.
        reader.write_all(&vec![0xA5_u8; 50_000]).unwrap();
        reader.write_all(&hello_of('9')).unwrap();
        reader.write_all(b"SSH-2.0-stale\r\n").unwrap();
        client_out.write_all(b"SSH-2.0-client\r\n").unwrap();
        let mut said = vec![0_u8; hello.len() + 16];
        reader.read_exact(&mut said).unwrap();
        assert_eq!(&said[..hello.len()], &hello[..]);
        assert_eq!(&said[hello.len()..], b"SSH-2.0-client\r\n");
        reader.write_all(&hello).unwrap();
        reader.write_all(b"SSH-2.0-server\r\n").unwrap();
        let mut heard = [0_u8; 16];
        client_in.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"SSH-2.0-server\r\n");
        // The client closing its end is the end of the session.
        drop(client_out);
        assert!(carrying.join().unwrap().is_ok());
    }

    #[test]
    fn a_reader_that_never_says_the_hello_back_is_given_up_on() {
        let hello = hello_with(&[7; MARK / 2]);
        let (mut reader, _client_out, _client_in, carrying) =
            carried(&hello, Duration::from_millis(300));
        reader.write_all(b"SSH-2.0-server\r\n").unwrap();
        assert!(matches!(carrying.join().unwrap(), Err(CarryError::Silent)));
    }

    #[test]
    fn a_line_that_is_hung_up_ends_the_joining_so_it_can_be_opened_again() {
        struct Dead;
        impl Read for Dead {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for Dead {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Duplex for Dead {
            fn another(&self) -> io::Result<Self> {
                Ok(Dead)
            }
            fn hung_up(&self) -> bool {
                true
            }
        }
        let address: SocketAddr = "127.0.0.1:9".parse().unwrap();
        // Returns by itself; nothing ever tells it to stop.
        join(&mut Dead, address, &|| true, Duration::from_secs(30));
    }
}
