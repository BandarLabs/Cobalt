//! Talks to other programs over D-Bus, many questions at a time.
//!
//! A page in a browser is thousands of pieces, and each has to be asked for
//! what it is, where it is and what is in it. Asked one after another, each
//! question waits for the one before it to cross two sockets and come back,
//! and a long article takes seconds. Here a whole layer of the page is asked
//! about at once and the answers are matched up as they come, which takes as
//! long as the browser takes to give them.
//!
//! Only what that needs of the protocol is here. File descriptors and the big
//! end first are not.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::io::{self, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Questions sent before the first answer is waited for. The bus holds what a
/// program has not read yet, and drops a program that lets too much gather.
const MOST_AHEAD: usize = 2000;

/// The largest message there may be, by the protocol's own rule.
const MOST_BYTES: usize = 128 << 20;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The other program said no, by the name it gave for that.
    Refused(String),
    /// No answer in time, or one that made no sense.
    Silent,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(out, "{error}"),
            Self::Refused(name) => write!(out, "refused: {name}"),
            Self::Silent => write!(out, "no answer"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

// MARK: Values

/// The values of a message being written.
#[derive(Clone, Debug, Default)]
pub struct Body {
    signature: String,
    bytes: Vec<u8>,
}

impl Body {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn string(mut self, value: &str) -> Self {
        self.signature.push('s');
        put_string(&mut self.bytes, value);
        self
    }

    #[must_use]
    pub fn int(mut self, value: i32) -> Self {
        self.signature.push('i');
        align(&mut self.bytes, 4);
        self.bytes.extend(value.to_le_bytes());
        self
    }

    #[must_use]
    pub fn uint(mut self, value: u32) -> Self {
        self.signature.push('u');
        put_uint(&mut self.bytes, value);
        self
    }

    #[must_use]
    pub fn bool(mut self, value: bool) -> Self {
        self.signature.push('b');
        put_uint(&mut self.bytes, u32::from(value));
        self
    }

    /// A yes or a no, wrapped as something that could have been anything.
    #[must_use]
    pub fn any_bool(mut self, value: bool) -> Self {
        self.signature.push('v');
        put_signature(&mut self.bytes, "b");
        put_uint(&mut self.bytes, u32::from(value));
        self
    }

    /// No strings, where a list of them is wanted.
    #[must_use]
    pub fn no_strings(mut self) -> Self {
        self.signature.push_str("as");
        put_uint(&mut self.bytes, 0);
        self
    }
}

fn align(bytes: &mut Vec<u8>, to: usize) {
    bytes.resize(bytes.len().next_multiple_of(to), 0);
}

fn put_uint(bytes: &mut Vec<u8>, value: u32) {
    align(bytes, 4);
    bytes.extend(value.to_le_bytes());
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    put_uint(bytes, u32::try_from(value.len()).unwrap_or(0));
    bytes.extend(value.as_bytes());
    bytes.push(0);
}

fn put_signature(bytes: &mut Vec<u8>, value: &str) {
    bytes.push(u8::try_from(value.len()).unwrap_or(0));
    bytes.extend(value.as_bytes());
    bytes.push(0);
}

/// Reads the values of a message, one after another. Nothing is said once a
/// message has turned out shorter than it should be.
#[derive(Clone, Copy, Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn align(&mut self, to: usize) {
        self.at = self.at.next_multiple_of(to);
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(length)?;
        let part = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(part)
    }

    pub fn uint(&mut self) -> Option<u32> {
        self.align(4);
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn int(&mut self) -> Option<i32> {
        self.uint()
            .map(|value| i32::from_le_bytes(value.to_le_bytes()))
    }

    pub fn string(&mut self) -> Option<&'a str> {
        let length = usize::try_from(self.uint()?).ok()?;
        let words = std::str::from_utf8(self.take(length)?).ok()?;
        self.take(1)?;
        Some(words)
    }

    fn signature(&mut self) -> Option<&'a str> {
        let length = usize::from(*self.take(1)?.first()?);
        let words = std::str::from_utf8(self.take(length)?).ok()?;
        self.take(1)?;
        Some(words)
    }

    /// Something that could be anything, as a reader of its own and what it
    /// turned out to be.
    pub fn any(&mut self) -> Option<(&'a str, Self)> {
        let signature = self.signature()?;
        let inside = *self;
        self.skip(signature)?;
        Some((signature, inside))
    }

    pub fn any_string(&mut self) -> Option<&'a str> {
        let (signature, mut inside) = self.any()?;
        (signature == "s").then(|| inside.string())?
    }

    pub fn any_int(&mut self) -> Option<i32> {
        let (signature, mut inside) = self.any()?;
        matches!(signature, "i" | "u").then(|| inside.int())?
    }

    pub fn any_bool(&mut self) -> Option<bool> {
        let (signature, mut inside) = self.any()?;
        (signature == "b").then(|| inside.uint().map(|value| value != 0))?
    }

    /// Reads a list whose values begin at multiples of `aligned`.
    pub fn list<T>(
        &mut self,
        aligned: usize,
        mut each: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<Vec<T>> {
        let length = usize::try_from(self.uint()?).ok()?;
        self.align(aligned);
        let end = self.at.checked_add(length)?;
        if end > self.bytes.len() {
            return None;
        }
        let mut all = Vec::new();
        while self.at < end {
            self.align(aligned);
            all.push(each(self)?);
        }
        Some(all)
    }

    /// Something in a program: the program's name on the bus, and its own
    /// name for the thing.
    ///
    /// The bus hangs up on whoever sends it a name that is not one, so none
    /// is taken here that could not be sent back.
    pub fn place(&mut self) -> Option<Place> {
        self.align(8);
        let (program, path) = (self.string()?, self.string()?);
        (is_program(program) && is_path(path)).then(|| Place::new(program, path))
    }

    pub fn places(&mut self) -> Option<Vec<Place>> {
        self.list(8, Self::place)
    }

    /// Names and what is said of each.
    pub fn pairs(&mut self) -> Option<Vec<(&'a str, &'a str)>> {
        self.list(8, |reader| Some((reader.string()?, reader.string()?)))
    }

    /// Goes past one value of each kind in a signature.
    fn skip(&mut self, signature: &str) -> Option<()> {
        let mut rest = signature;
        while !rest.is_empty() {
            let (one, after) = rest.split_at(one(rest)?);
            self.skip_one(one)?;
            rest = after;
        }
        Some(())
    }

    fn skip_one(&mut self, signature: &str) -> Option<()> {
        match signature.as_bytes().first()? {
            b'y' => self.take(1).map(drop),
            b'n' | b'q' => {
                self.align(2);
                self.take(2).map(drop)
            }
            b'b' | b'i' | b'u' | b'h' => self.uint().map(drop),
            b'x' | b't' | b'd' => {
                self.align(8);
                self.take(8).map(drop)
            }
            b's' | b'o' => self.string().map(drop),
            b'g' => self.signature().map(drop),
            b'v' => self.any().map(drop),
            b'a' => {
                let length = usize::try_from(self.uint()?).ok()?;
                self.align(alignment(*signature.as_bytes().get(1)?));
                self.take(length).map(drop)
            }
            b'(' | b'{' => {
                self.align(8);
                self.skip(signature.get(1..signature.len() - 1)?)
            }
            _ => None,
        }
    }
}

/// Whether the bus would take this as the name of a program.
fn is_program(name: &str) -> bool {
    let rest = name.strip_prefix(':').unwrap_or(name);
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, b'_' | b'-'))
    };
    name.len() < 256 && rest.contains('.') && rest.split('.').all(is_part)
}

/// Whether it would take this as the name of something in one.
fn is_path(path: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
    };
    path == "/"
        || path
            .strip_prefix('/')
            .is_some_and(|rest| rest.split('/').all(is_part))
}

/// How long the first whole kind in a signature is.
fn one(signature: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, letter) in signature.bytes().enumerate() {
        match letter {
            b'a' => continue,
            b'(' | b'{' => depth += 1,
            b')' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if depth == 0 {
            return Some(at + 1);
        }
    }
    None
}

fn alignment(kind: u8) -> usize {
    match kind {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

// MARK: Messages

/// Something in a program that can be asked about.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Place {
    pub program: Arc<str>,
    pub path: Arc<str>,
}

impl Place {
    #[must_use]
    pub fn new(program: &str, path: &str) -> Self {
        Self {
            program: program.into(),
            path: path.into(),
        }
    }

    /// Whether it stands for nothing, which is how a program says there is
    /// no such thing.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.path.ends_with("/null")
    }

    /// A question to be put to it.
    #[must_use]
    pub fn ask(&self, interface: &'static str, member: &'static str, body: Body) -> Call {
        Call {
            may_start: true,
            place: self.clone(),
            interface,
            member,
            body,
        }
    }

    /// Asks for one of its properties.
    #[must_use]
    pub fn property(&self, interface: &str, name: &str) -> Call {
        self.ask(
            "org.freedesktop.DBus.Properties",
            "Get",
            Body::new().string(interface).string(name),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Call {
    /// Whether the program asked may be started to answer.
    may_start: bool,
    place: Place,
    interface: &'static str,
    member: &'static str,
    body: Body,
}

impl Call {
    /// The same, for a program that is running already or not at all.
    #[must_use]
    pub fn of_running(mut self) -> Self {
        self.may_start = false;
        self
    }

    fn write(&self, serial: u32) -> Vec<u8> {
        let mut out = vec![b'l', 1, if self.may_start { 0 } else { 2 }, 1];
        out.extend(
            u32::try_from(self.body.bytes.len())
                .unwrap_or(0)
                .to_le_bytes(),
        );
        out.extend(serial.to_le_bytes());
        let mut fields = Vec::new();
        let words = [
            (1, 'o', &*self.place.path),
            (2, 's', self.interface),
            (3, 's', self.member),
            (6, 's', &*self.place.program),
        ];
        for (code, kind, value) in words {
            // What is counted from is the start of the message, and the
            // fields begin sixteen bytes into it.
            align(&mut fields, 8);
            fields.push(code);
            put_signature(&mut fields, &kind.to_string());
            put_string(&mut fields, value);
        }
        if !self.body.signature.is_empty() {
            align(&mut fields, 8);
            fields.push(8);
            put_signature(&mut fields, "g");
            put_signature(&mut fields, &self.body.signature);
        }
        out.extend(u32::try_from(fields.len()).unwrap_or(0).to_le_bytes());
        out.extend(fields);
        align(&mut out, 8);
        out.extend(&self.body.bytes);
        out
    }
}

/// An answer, or something a program announced.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub sender: String,
    pub path: String,
    pub interface: String,
    pub member: String,
    error: Option<String>,
    body: Vec<u8>,
}

impl Message {
    #[must_use]
    pub fn read(&self) -> Reader<'_> {
        Reader::new(&self.body)
    }

    /// Reads one message, and which question it answers.
    fn from(stream: &mut impl Read) -> io::Result<(Option<u32>, bool, Self)> {
        let nonsense = || io::Error::from(io::ErrorKind::InvalidData);
        let mut head = [0_u8; 16];
        stream.read_exact(&mut head)?;
        if head[0] != b'l' || head[3] != 1 {
            return Err(nonsense());
        }
        let number = |at: usize| {
            u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize
        };
        let fields = number(12).next_multiple_of(8);
        let length = number(4);
        if fields + length > MOST_BYTES {
            return Err(nonsense());
        }
        // The fields are read as if from the start of the message, which is
        // what their places are counted from. Sixteen is a multiple of all.
        let mut rest = vec![0; fields];
        stream.read_exact(&mut rest)?;
        let mut message = Self {
            body: vec![0; length],
            ..Self::default()
        };
        stream.read_exact(&mut message.body)?;
        let mut reader = Reader::new(&rest[..number(12)]);
        let mut answers = None;
        while reader.at < reader.bytes.len() {
            reader.align(8);
            let Some(code) = reader.take(1).map(|code| code[0]) else {
                break;
            };
            let (_, mut value) = reader.any().ok_or_else(nonsense)?;
            match code {
                1 => value
                    .string()
                    .unwrap_or_default()
                    .clone_into(&mut message.path),
                2 => value
                    .string()
                    .unwrap_or_default()
                    .clone_into(&mut message.interface),
                3 => value
                    .string()
                    .unwrap_or_default()
                    .clone_into(&mut message.member),
                4 => message.error = Some(value.string().unwrap_or_default().to_owned()),
                5 => answers = value.uint(),
                7 => value
                    .string()
                    .unwrap_or_default()
                    .clone_into(&mut message.sender),
                _ => {}
            }
        }
        Ok((answers, head[1] == 4, message))
    }
}

// MARK: The bus

type Waiting = Arc<Mutex<HashMap<u32, (usize, Sender<(usize, Message)>)>>>;

/// A connection to a message bus.
pub struct Bus {
    stream: Mutex<UnixStream>,
    serial: AtomicU32,
    waiting: Waiting,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Bus {
    /// The bus of whoever is logged in here.
    ///
    /// # Errors
    ///
    /// When there is none, as in a session with no desktop.
    pub fn session() -> Result<(Self, Receiver<Message>), Error> {
        let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").or_else(|_| {
            std::env::var("XDG_RUNTIME_DIR").map(|folder| format!("unix:path={folder}/bus"))
        });
        Self::open(&address.map_err(|_| Error::Silent)?)
    }

    /// Opens the bus at an address, and gives what programs announce on it.
    ///
    /// # Errors
    ///
    /// When it is not there or will not have this program.
    pub fn open(address: &str) -> Result<(Self, Receiver<Message>), Error> {
        let mut stream = address
            .split(';')
            .find_map(|address| connect(address).ok())
            .ok_or(Error::Silent)?;
        sign_in(&mut stream)?;
        let waiting = Waiting::default();
        let (announce, announced) = mpsc::channel();
        listen(stream.try_clone()?, Arc::clone(&waiting), announce);
        let bus = Self {
            stream: Mutex::new(stream),
            serial: AtomicU32::new(1),
            waiting,
        };
        let hello = Self::itself().ask("org.freedesktop.DBus", "Hello", Body::new());
        bus.call(&hello, Duration::from_secs(5))?;
        Ok((bus, announced))
    }

    fn itself() -> Place {
        Place::new("org.freedesktop.DBus", "/org/freedesktop/DBus")
    }

    /// Has what matches a rule announced here.
    ///
    /// # Errors
    ///
    /// When the bus does not take the rule.
    pub fn hear(&self, rule: &str) -> Result<(), Error> {
        let add = Self::itself().ask("org.freedesktop.DBus", "AddMatch", Body::new().string(rule));
        self.call(&add, Duration::from_secs(5)).map(drop)
    }

    /// Has what was heard by a rule no longer announced here.
    pub fn leave(&self, rule: &str) {
        let body = Body::new().string(rule);
        let leave = Self::itself().ask("org.freedesktop.DBus", "RemoveMatch", body);
        let _ = self.call(&leave, Duration::from_secs(5));
    }

    /// The process a program on the bus is.
    #[must_use]
    pub fn process(&self, program: &str) -> Option<u32> {
        let ask = Self::itself().ask(
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            Body::new().string(program),
        );
        self.call(&ask, Duration::from_secs(1)).ok()?.read().uint()
    }

    /// Asks one thing.
    ///
    /// # Errors
    ///
    /// When the answer was a refusal, or did not come in time.
    pub fn call(&self, call: &Call, patience: Duration) -> Result<Message, Error> {
        let answer = self.calls(std::slice::from_ref(call), patience).pop();
        let answer = answer.flatten().ok_or(Error::Silent)?;
        match answer.error {
            Some(name) => Err(Error::Refused(name)),
            None => Ok(answer),
        }
    }

    /// Asks many things at once. The answers are in the order they were asked
    /// in, with nothing where there was a refusal or none came in time.
    pub fn ask(&self, calls: &[Call], patience: Duration) -> Vec<Option<Message>> {
        let mut answers = self.calls(calls, patience);
        for answer in &mut answers {
            if answer.as_ref().is_some_and(|answer| answer.error.is_some()) {
                *answer = None;
            }
        }
        answers
    }

    /// `patience` is how long the next answer may take, not all of them.
    fn calls(&self, calls: &[Call], patience: Duration) -> Vec<Option<Message>> {
        let mut answers: Vec<Option<Message>> = vec![None; calls.len()];
        let (sender, receiver) = mpsc::channel();
        let count = u32::try_from(calls.len()).unwrap_or(u32::MAX);
        let first = self.serial.fetch_add(count, Ordering::Relaxed);
        let serials = || (0..count).map(|number| first.wrapping_add(number));
        let mut sent = 0;
        let mut come = 0;
        while come < calls.len() {
            let upto = (come + MOST_AHEAD).min(calls.len());
            if upto - sent > MOST_AHEAD / 2 || sent < upto && upto == calls.len() {
                let mut bytes = Vec::with_capacity((upto - sent) * 256);
                {
                    let mut waiting = held(&self.waiting);
                    for (index, serial) in serials().enumerate().take(upto).skip(sent) {
                        waiting.insert(serial, (index, sender.clone()));
                        bytes.extend(calls[index].write(serial));
                    }
                }
                if held(&self.stream).write_all(&bytes).is_err() {
                    break;
                }
                sent = upto;
            }
            let Ok((index, answer)) = receiver.recv_timeout(patience) else {
                break;
            };
            answers[index] = Some(answer);
            come += 1;
        }
        if come < sent {
            let mut waiting = held(&self.waiting);
            for serial in serials().take(sent) {
                waiting.remove(&serial);
            }
        }
        answers
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = held(&self.stream).shutdown(std::net::Shutdown::Both);
    }
}

fn connect(address: &str) -> Result<UnixStream, Error> {
    let places = address.strip_prefix("unix:").ok_or(Error::Silent)?;
    for part in places.split(',') {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let value = unescaped(value);
        match name {
            "path" => return Ok(UnixStream::connect(value)?),
            "abstract" => {
                let address = SocketAddr::from_abstract_name(value)?;
                return Ok(UnixStream::connect_addr(&address)?);
            }
            _ => {}
        }
    }
    Err(Error::Silent)
}

/// An address with the letters it had to spell out put back.
fn unescaped(value: &str) -> String {
    let mut out = Vec::new();
    let mut rest = value.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let spelt = (*first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok());
        out.push(spelt.unwrap_or(*first));
        rest = if spelt.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Says who this is, which the system vouches for.
fn sign_in(stream: &mut UnixStream) -> Result<(), Error> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let user = std::fs::metadata("/proc/self")?.uid().to_string();
    let mut spelt = String::new();
    for digit in user.bytes() {
        let _ = write!(spelt, "{digit:02x}");
    }
    stream.write_all(format!("\0AUTH EXTERNAL {spelt}\r\n").as_bytes())?;
    let mut line = Vec::new();
    let mut byte = [0];
    while !line.ends_with(b"\r\n") {
        stream.read_exact(&mut byte)?;
        line.push(byte[0]);
        if line.len() > 512 {
            return Err(Error::Silent);
        }
    }
    if !line.starts_with(b"OK ") {
        return Err(Error::Silent);
    }
    stream.write_all(b"BEGIN\r\n")?;
    stream.set_read_timeout(None)?;
    Ok(())
}

/// Hands each answer to whoever asked, and each announcement to the owner of
/// the bus, for as long as it is open.
fn listen(stream: UnixStream, waiting: Waiting, announce: Sender<Message>) {
    std::thread::spawn(move || {
        let mut stream = BufReader::with_capacity(1 << 16, stream);
        while let Ok((answers, is_announced, message)) = Message::from(&mut stream) {
            if is_announced {
                // Nobody has to listen.
                let _ = announce.send(message);
            } else if let Some(serial) = answers {
                let asked = held(&waiting).remove(&serial);
                if let Some((index, sender)) = asked {
                    let _ = sender.send((index, message));
                }
            }
        }
        // Nobody will be answered any more.
        held(&waiting).clear();
    });
}

/// Seconds on a clock that only goes forward.
#[must_use]
pub fn now() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: u8, body: &Body, answers: u32) -> Vec<u8> {
        let call = Place::new("org.example", "/thing").ask("org.example.One", "Said", body.clone());
        let mut bytes = call.write(7);
        bytes[1] = kind;
        // An answer names the question it is to, which a question does not.
        let mut field = vec![5];
        put_signature(&mut field, "u");
        put_uint(&mut field, answers);
        let mut head = bytes[..16].to_vec();
        head[12..16].copy_from_slice(&8_u32.to_le_bytes());
        head.extend(field);
        head.extend(&bytes[bytes.len() - body.bytes.len()..]);
        head
    }

    #[test]
    fn what_is_written_is_read_back_the_same() {
        let body = Body::new().string("Zoë").int(-4).uint(9).any_bool(true);
        let bytes = message(2, &body, 41);
        let (answers, is_announced, message) = Message::from(&mut bytes.as_slice()).unwrap();
        assert_eq!((answers, is_announced), (Some(41), false));
        let mut reader = message.read();
        assert_eq!(reader.string(), Some("Zoë"));
        assert_eq!(reader.int(), Some(-4));
        assert_eq!(reader.uint(), Some(9));
        assert_eq!(reader.any_bool(), Some(true));
        assert_eq!(reader.uint(), None, "and there is no more");
    }

    #[test]
    fn a_value_of_any_kind_is_gone_past() {
        // A list of pairs, a number of eight bytes and then some words.
        let mut bytes = Vec::new();
        put_uint(&mut bytes, 16);
        align(&mut bytes, 8);
        put_string(&mut bytes, "a");
        align(&mut bytes, 4);
        put_string(&mut bytes, "bc");
        align(&mut bytes, 8);
        bytes.extend([1; 8]);
        put_string(&mut bytes, "end");
        let mut reader = Reader::new(&bytes);
        reader.skip("a{ss}(t)").unwrap();
        assert_eq!(reader.string(), Some("end"));
    }

    #[test]
    fn a_message_cut_short_says_nothing_and_does_no_harm() {
        let body = Body::new().string("some words that will not all come");
        let bytes = message(4, &body, 1);
        for length in 0..bytes.len() {
            assert!(Message::from(&mut &bytes[..length]).is_err());
        }
        let mut reader = Reader::new(&[255, 255, 255, 255, 0]);
        assert_eq!(reader.string(), None);
        let mut reader = Reader::new(&[255, 255, 255, 127, 0]);
        assert!(reader.places().is_none());
    }

    #[test]
    fn a_name_the_bus_would_hang_up_on_is_not_taken() {
        let read = |program, path| {
            let body = Body::new().string(program).string(path);
            Reader::new(&body.bytes).place()
        };
        assert!(read(":1.42", "/org/a11y/atspi/accessible/7").is_some());
        assert!(read("org.example.Reader", "/").is_some());
        assert!(read(":1.42", "left").is_none());
        assert!(read(":1.42", "/a//b").is_none());
        assert!(read(":1.42", "/a/").is_none());
        assert!(read("", "/a").is_none());
        assert!(read("nobody", "/a").is_none());
    }

    #[test]
    fn letters_spelt_out_in_an_address_are_put_back() {
        assert_eq!(unescaped("/run/user%2f1000/a%20b"), "/run/user/1000/a b");
        assert_eq!(unescaped("100%"), "100%");
    }
}
