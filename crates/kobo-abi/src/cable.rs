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
    fs::remove_file(&link)
}

/// Whether a computer has configured the port, which is as close as the
/// reader gets to knowing someone is on the other end of the cable.
#[must_use]
pub fn configured_at(controllers: &Path) -> bool {
    controller_at(controllers).is_some_and(|controller| {
        fs::read_to_string(controllers.join(controller).join("state"))
            .is_ok_and(|state| state.trim() == "configured")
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

/// What an SSH client says first, and so what marks the start of a session
/// on a line that carries nothing else.
const GREETING: &[u8] = b"SSH-2.0-";

/// The most the line may say before a greeting is given up on and the oldest
/// of it forgotten. A greeting is a short line by the protocol's own rule.
const GREETING_WINDOW: usize = 512;

/// One end of the serial line, as the joining code needs it.
///
/// A read that finds the line idle answers with nothing read, or with the
/// would-block or timed-out errors, rather than waiting for ever. That is
/// what lets the loop notice a finished session or a pulled cable while no
/// bytes are arriving.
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
}

impl Duplex for fs::File {
    fn another(&self) -> io::Result<Self> {
        self.try_clone()
    }

    fn hung_up(&self) -> bool {
        use std::os::fd::AsRawFd;

        let mut asked = libc::pollfd {
            fd: self.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: one valid `pollfd` is passed with a count of one, and a
        // timeout of zero makes the call return at once.
        let answered = unsafe { libc::poll(&mut asked, 1, 0) };
        answered > 0 && asked.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
    }
}

/// Joins the line to the server, one session at a time, until told to stop
/// or until the line is hung up, when the caller has to open it again.
///
/// There is one owner of the line and it is this loop. An earlier trial used
/// separate programs for the two directions; the one reading the line
/// outlived each session and swallowed the next client's greeting, so every
/// second login failed. Here the reading end is this thread, and nothing a
/// client sends can reach anything else.
///
/// A session begins when a greeting arrives, and the server is connected to
/// only then, so the server's own greeting is never sent down a line nobody
/// is listening on. It ends when the server closes, when `keep_going` says
/// no, when [`QUIET_LIMIT`] passes in silence, or when another greeting
/// arrives. That last one is a client that was killed without saying
/// goodbye and has been replaced: the serial line gives no other sign of
/// it, and the newcomer is served at once from its own greeting rather than
/// left to time out against the dead session. What a finished session left
/// on the line needs no clearing away, because everything before a greeting
/// is skipped anyway.
pub fn join<L: Duplex>(
    line: &mut L,
    server: SocketAddr,
    keep_going: &dyn Fn() -> bool,
    quiet_limit: Duration,
) {
    let mut carried: Vec<u8> = Vec::new();
    while keep_going() {
        let Some(opening) = greeting(line, std::mem::take(&mut carried), keep_going) else {
            return;
        };
        let Ok(mut stream) = TcpStream::connect_timeout(&server, Duration::from_secs(3)) else {
            // No server to join to. The client times out by itself, and the
            // pause keeps a line full of greetings from spinning this loop.
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        let _ = stream.set_nodelay(true);
        if stream.write_all(&opening).is_ok() {
            carried = session(line, &mut stream, keep_going, quiet_limit);
        }
        let _ = stream.shutdown(Shutdown::Both);
    }
}

/// Waits for a client's greeting and answers with it and anything that
/// arrived behind it, or with nothing once told to stop or hung up on.
///
/// `seen` is what has been read from the line already.
fn greeting<L: Duplex>(
    line: &mut L,
    mut seen: Vec<u8>,
    keep_going: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    let mut chunk = [0_u8; 256];
    loop {
        if let Some(start) = find(&seen, GREETING) {
            if seen[start..].contains(&b'\n') {
                return Some(seen.split_off(start));
            }
            seen.drain(..start);
        } else if seen.len() > GREETING_WINDOW {
            // Keep only what could still be the start of a greeting.
            let keep = seen.len() - (GREETING.len() - 1);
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
/// whatever was read of a greeting that cut it short.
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
    let last = Arc::new(Mutex::new(Instant::now()));
    let answering = {
        let (finished, last) = (Arc::clone(&finished), Arc::clone(&last));
        thread::spawn(move || {
            let mut buffer = vec![0_u8; 16 * 1024];
            loop {
                match from_server.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        if down.write_all(&buffer[..count]).is_err() {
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
    // The end of what was last passed on, kept so a greeting split across
    // two reads is still seen.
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
                // An encrypted stream holds these eight bytes by chance
                // about once in the life of the universe.
                if let Some(start) = find(&tail, GREETING) {
                    let old = start.saturating_sub(kept);
                    let _ = stream.write_all(&buffer[..old]);
                    newcomer = tail.split_off(start);
                    break;
                }
                if stream.write_all(&buffer[..count]).is_err() {
                    break;
                }
                let keep = tail.len().min(GREETING.len() - 1);
                tail.drain(..tail.len() - keep);
                touch(&last);
            }
        }
    }
    // Closing the server's end is what releases the answering thread from
    // its read, so it is done before waiting for that thread.
    let _ = stream.shutdown(Shutdown::Both);
    let _ = answering.join();
    newcomer
}

fn touch(last: &Mutex<Instant>) {
    if let Ok(mut last) = last.lock() {
        *last = Instant::now();
    }
}

/// Reads what the line has, answering zero when it is idle and nothing when
/// it has failed.
fn read_some<L: Duplex>(line: &mut L, buffer: &mut [u8]) -> Option<usize> {
    match line.read(buffer) {
        Ok(count) => Some(count),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            Some(0)
        }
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
    take_down_at(Path::new(device::GADGETS))
}

/// Whether a computer has configured this reader's USB port.
#[cfg(feature = "device-write")]
#[must_use]
pub fn configured() -> bool {
    configured_at(Path::new(device::CONTROLLERS))
}

/// Opens the serial line for [`join`].
///
/// The line is put in raw mode, since it carries an encrypted stream and
/// every byte matters, and its reads are made to give up after a fifth of a
/// second with nothing, which is the idle answer [`Duplex`] asks for.
///
/// # Errors
/// Returns the system's refusal to open or configure the line.
#[cfg(feature = "device-write")]
pub fn open(line: &Line) -> io::Result<fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(line.device())?;
    // SAFETY: `termios` is plain data that the kernel fills in whole, and
    // the descriptor is open for the length of both calls.
    unsafe {
        let mut settings: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(file.as_raw_fd(), &mut settings) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::cfmakeraw(&mut settings);
        settings.c_cflag |= libc::CLOCAL | libc::CREAD;
        settings.c_cc[libc::VMIN] = 0;
        settings.c_cc[libc::VTIME] = 2;
        if libc::tcsetattr(file.as_raw_fd(), libc::TCSANOW, &settings) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(file)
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
            bring_up(identity)
        };
        match brought {
            Ok(Ok(line)) => {
                up = true;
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
                                    still.set(wanted());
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
}

impl std::fmt::Display for CarryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => write!(formatter, "the cable is in use by another program"),
            Self::Port(error) => write!(formatter, "the cable's port did not open: {error}"),
        }
    }
}

/// The computer's end: carries this process's input to the serial port and
/// what the port says to this process's output, until either closes.
///
/// It is what an SSH client is given to run in place of a network
/// connection. The port is taken for this process alone while it runs: two
/// sessions writing to one serial line would each be reading pieces of the
/// other's answers, and neither could tell.
///
/// # Errors
/// Returns why the port could not be taken. Once it has been, this returns
/// only when the session is over.
pub fn carry(port: &Path) -> Result<(), CarryError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    // Opened without waiting, because some serial drivers hold an ordinary
    // open until a carrier signal this kind of port never raises.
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
    // plain data the kernel fills in whole, and the two requests take no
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
        let flags = libc::fcntl(descriptor, libc::F_GETFL);
        if flags < 0 || libc::fcntl(descriptor, libc::F_SETFL, flags & !libc::O_NONBLOCK) != 0 {
            return Err(CarryError::Port(io::Error::last_os_error()));
        }
    }
    let mut out = file.try_clone().map_err(CarryError::Port)?;
    // The session is over as soon as either direction ends. The thread
    // still blocked in the other is not waited for: it would wait on a read
    // that may never return, and the process is about to end anyway.
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let sending = done.clone();
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut out);
        let _ = sending.send(());
    });
    thread::spawn(move || {
        let mut port = file;
        let mut output = io::stdout().lock();
        let mut buffer = vec![0_u8; 16 * 1024];
        loop {
            match port.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if output
                        .write_all(&buffer[..count])
                        .and_then(|()| output.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
        let _ = done.send(());
    });
    let _ = ended.recv();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        bring_up_at, cable_present_at, configured_at, join, take_down_at, Duplex, Identity, Line,
        Skipped, FUNCTION, GADGET,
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
        product: "Kobo reader",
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
    fn only_a_port_a_computer_has_configured_counts_as_someone_there() {
        let tree = Tree::new("configured");
        let state = tree.controllers().join("11211000.usb").join("state");
        fs::write(&state, "not attached\n").unwrap();
        assert!(!configured_at(&tree.controllers()));
        fs::write(&state, "configured\n").unwrap();
        assert!(configured_at(&tree.controllers()));
    }

    /// The reader's end of a serial line, played by one end of a socket pair
    /// whose reads give up when nothing arrives, as the real line's do.
    struct Wire(UnixStream);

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
        reader_end
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let (address, heard) = server(3);
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire(reader_end);
                join(
                    &mut wire,
                    address,
                    &|| going.load(Ordering::SeqCst),
                    Duration::from_secs(30),
                );
            })
        };
        for number in 1..=3 {
            // What a session before this one left behind must not be taken
            // for the start of this one, nor swallow it.
            computer.write_all(b"\x00\x17left over").unwrap();
            computer
                .write_all(format!("SSH-2.0-client\r\nsession {number} over\n").as_bytes())
                .unwrap();
            assert_eq!(
                read_until(&mut computer, b"heard\n"),
                b"SSH-2.0-server\r\nheard\n"
            );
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
    fn a_line_that_only_ever_carries_noise_never_reaches_the_server() {
        let (reader_end, mut computer) = UnixStream::pair().unwrap();
        reader_end
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire(reader_end);
                join(
                    &mut wire,
                    address,
                    &|| going.load(Ordering::SeqCst),
                    Duration::from_secs(30),
                );
            })
        };
        computer.write_all(&[b'A'; 2000]).unwrap();
        computer.write_all(b"AT+CGMI\r\nSSH-1.99-old\r\n").unwrap();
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
        reader_end
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let joining = {
            let going = Arc::clone(&going);
            thread::spawn(move || {
                let mut wire = Wire(reader_end);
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
        computer.write_all(b"SSH-2.0-first\r\nhalf a pack").unwrap();
        let (mut first, _) = listener.accept().unwrap();
        // The newcomer's greeting arrives in two pieces, split inside the
        // word that marks it.
        computer.write_all(b"et SSH-").unwrap();
        thread::sleep(Duration::from_millis(60));
        computer.write_all(b"2.0-second\r\nhello").unwrap();
        let (mut second, _) = listener.accept().unwrap();
        let mut old = Vec::new();
        first.read_to_end(&mut old).unwrap();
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
    fn a_session_that_falls_silent_is_ended() {
        let (mut computer, listener, going, joining) = joined(Duration::from_millis(200));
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
