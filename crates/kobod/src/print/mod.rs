//! The reader as a printer on the owner's network.
//!
//! Phones and computers can print to a printer they have never seen and
//! have no driver for, as long as it says what it is on the network and
//! takes pages as pictures. With the switch in Settings on, the reader is
//! such a printer. Its paper is its own screen, and what is printed to it
//! lands in Books as a document of page pictures.
//!
//! The pieces, each its own module:
//!
//! - [`crate::discovery`] says the printer is here. It knows nothing of
//!   printing and is there for whatever the runtime offers a network next.
//! - [`crate::callers`] asks the owner, once for each new sender, whether
//!   it may print. Also not about printing.
//! - [`server`] is the listener, and holds every connection to the room.
//! - [`ipp`] reads requests and writes answers.
//! - [`printer`] decides what the answers are.
//! - [`raster`] reads the page pictures, shrinking each as it arrives.
//! - [`store`] keeps them, and the list Books reads.
//!
//! This module is the switch: it starts all of that when the owner has
//! turned the printer on and the reader is on a network, and stops it when
//! either stops being true.

pub mod ipp;
pub mod printer;
pub mod raster;
pub mod server;
pub mod store;

use crate::callers::{Caller, Desk};
use crate::discovery::{self, Names, Responder};
use kobo_protocol::printed::{self, Document};
use printer::{Identity, Printer};
use server::{Gate, Listener};
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the printer's records are kept under, in the runtime's state and in
/// the kept answers about senders. Reserved, so no application has it.
pub const SERVICE: &str = "printer";
/// The port printers of this kind listen on.
pub const PORT: u16 = 631;
/// The path on that port, as the name on the network gives it.
pub const PATH: &str = "ipp/print";
/// Where Settings keeps the switch: `on` or `off`, and off when missing.
pub const SWITCH_FILE: &str = "state/settings/printer";
/// The answers the owner has given about senders.
const SENDERS_FILE: &str = "state/printer/senders";
/// The bytes that are this printer's own.
const IDENTITY_FILE: &str = "state/printer/id";
/// How often the switch and the network are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How long after a start that failed before another is tried.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);

/// The title of the question about a new sender.
pub const QUESTION_TITLE: &str = "Allow printing?";
/// What a document is called when its sender gave it no name.
pub const UNTITLED: &str = "Printed pages";
/// The heading of the notice that a document arrived.
pub const ARRIVED: &str = "Printed pages arrived";

/// The question about `caller`, under [`QUESTION_TITLE`].
#[must_use]
pub fn question(caller: &Caller) -> String {
    format!(
        "{} wants to print to this Kobo. Your answer is remembered for this sender.",
        caller.shown()
    )
}

/// Whether the owner has the printer switched on.
#[must_use]
pub fn switched_on(root: &Path) -> bool {
    fs::read_to_string(root.join(SWITCH_FILE)).is_ok_and(|word| word.trim() == "on")
}

/// What the service needs to know of the reader it runs on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reader {
    /// Cobalt's own folder, which holds its state.
    pub root: PathBuf,
    /// Where printed documents are kept.
    pub folder: PathBuf,
    /// Where a notice is dropped for the session to show.
    pub inbox: PathBuf,
    /// What the reader is called, as its owner knows it.
    pub name: String,
    /// The panel in pixels, the way a page is read.
    pub panel: (u32, u32),
}

struct Running {
    address: Ipv4Addr,
    /// Dropped before the listener, so the name leaves the network before
    /// the port it points at closes.
    _responder: Option<Responder>,
    _listener: Listener,
}

/// The printer service: off until [`Service::tend`] finds reason to run it.
pub struct Service {
    reader: Reader,
    desk: Arc<Desk>,
    running: Option<Running>,
    looked: Option<Instant>,
    failed: Option<Instant>,
}

impl Service {
    /// A service for `reader`, not yet running.
    #[must_use]
    pub fn new(reader: Reader) -> Self {
        let desk = Arc::new(Desk::open(&reader.root.join(SENDERS_FILE)));
        desk.closed(SERVICE);
        store::Pile::new(&reader.folder).sweep();
        Self {
            reader,
            desk,
            running: None,
            looked: None,
            failed: None,
        }
    }

    /// Where the session looks for a question to put on the panel, and
    /// answers it.
    #[must_use]
    pub fn desk(&self) -> &Arc<Desk> {
        &self.desk
    }

    /// Whether the printer is on the network now.
    #[must_use]
    pub const fn running(&self) -> bool {
        self.running.is_some()
    }

    /// Starts or stops the printer to match the switch and the network.
    /// Called every turn of the session's loop; looks only so often.
    pub fn tend(&mut self, online: bool) {
        let now = Instant::now();
        if self
            .looked
            .is_some_and(|looked| now.duration_since(looked) < LOOK_EVERY)
            && (online || self.running.is_none())
        {
            return;
        }
        self.looked = Some(now);
        let on = switched_on(&self.reader.root);
        // Switching off forgets the senders the owner turned away, and that
        // has to happen whether or not a printer was running to stop. One
        // switched off while the reader was off the network would otherwise
        // keep its refusals, and a sender turned away before would still be
        // turned away, unasked, once it was switched back on.
        if !on && !self.desk.is_shut(SERVICE) {
            self.desk.closed(SERVICE);
        }
        let address = (online && on).then(local_address).flatten();
        match (&self.running, address) {
            (Some(running), Some(address)) if running.address == address => {}
            (None, None) => {}
            (Some(_), _) => {
                // Off, offline, or on another network: the name it gave is
                // no longer true. Stopped now, started again next look.
                self.running = None;
                self.failed = None;
                println!("print: stopped");
            }
            (None, Some(address)) => {
                if self
                    .failed
                    .is_some_and(|failed| now.duration_since(failed) < TRY_AGAIN_AFTER)
                {
                    return;
                }
                match self.start(address) {
                    Ok(running) => {
                        self.running = Some(running);
                        self.failed = None;
                        println!("print: started");
                    }
                    Err(error) => {
                        self.failed = Some(now);
                        println!("print: not started: {error}");
                    }
                }
            }
        }
    }

    fn start(&self, address: Ipv4Addr) -> std::io::Result<Running> {
        let id = identity(&self.reader.root)?;
        let identity = Identity {
            name: self.reader.name.clone(),
            id,
            panel: self.reader.panel,
        };
        let inbox = self.reader.inbox.clone();
        let printer = Arc::new(
            Printer::new(
                identity.clone(),
                store::Pile::new(&self.reader.folder),
                Arc::clone(&self.desk),
                Box::new(move |document| {
                    if let Err(error) = announce(&inbox, document) {
                        eprintln!("print: the notice could not be left: {error}");
                    }
                }),
            )
            .naming(Box::new(|address| match address {
                IpAddr::V4(address) => {
                    crate::discovery::published_name(address, crate::discovery::NAME_WAIT)
                }
                IpAddr::V6(_) => None,
            })),
        );
        let listener = Listener::start(PORT, printer, Gate::local_network())?;
        self.desk.opened(SERVICE);
        // A printer nobody can find still prints for a sender given its
        // address, so the name failing does not stop the rest.
        let responder = match Responder::start(names(&identity)) {
            Ok(responder) => Some(responder),
            Err(error) => {
                println!("print: not announced: {error}");
                None
            }
        };
        Ok(Running {
            address,
            _responder: responder,
            _listener: listener,
        })
    }
}

impl std::fmt::Debug for Service {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Service")
            .field("reader", &self.reader)
            .field("running", &self.running.is_some())
            .finish_non_exhaustive()
    }
}

/// The reader's address on a home or office network, if it is on one.
fn local_address() -> Option<Ipv4Addr> {
    discovery::address_toward((discovery::GROUP, discovery::PORT).into())
        .filter(|address| crate::callers::on_local_network((*address).into()))
}

/// The printer's own bytes, made once and kept, so the printer a sender
/// added last month is the printer it finds today.
fn identity(root: &Path) -> std::io::Result<[u8; 16]> {
    let path = root.join(IDENTITY_FILE);
    if let Some(kept) = fs::read_to_string(&path)
        .ok()
        .and_then(|text| unhex(text.trim()))
    {
        return Ok(kept);
    }
    let mut id = [0_u8; 16];
    kobo_abi::entropy::random_bytes(&mut id)?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(&path, hex(&id))?;
    Ok(id)
}

/// Bytes as the two letters or digits each is written with.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn unhex(text: &str) -> Option<[u8; 16]> {
    let mut id = [0_u8; 16];
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    for (place, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * place..2 * place + 2], 16).ok()?;
    }
    Some(id)
}

/// What the printer says on the network so senders find it.
///
/// The printer is offered under the kind senders look for, with the
/// narrower kinds that say it needs no driver. The older kind of printer is
/// named too, with no port: the name is held so nothing else on the network
/// takes it, and a sender that only speaks the old way learns not to try.
#[must_use]
pub fn names(identity: &Identity) -> Names {
    let text = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<Vec<_>>()
    };
    let uuid = identity.uuid();
    Names::new(&format!("kobo-{}", &hex(&identity.id)[..6]))
        .with(discovery::Service {
            instance: identity.name.clone(),
            kind: "_ipp._tcp".to_owned(),
            subtypes: vec!["_print".to_owned(), "_universal".to_owned()],
            port: PORT,
            text: text(&[
                ("txtvers", "1"),
                ("qtotal", "1"),
                ("rp", PATH),
                ("ty", &identity.name),
                ("pdl", "image/urf,image/pwg-raster"),
                ("URF", "V1.4,CP1,W8,RS300"),
                ("UUID", &uuid),
                ("Color", "F"),
                ("Duplex", "F"),
                ("TLS", "none"),
            ]),
        })
        .with(discovery::Service {
            instance: identity.name.clone(),
            kind: "_printer._tcp".to_owned(),
            subtypes: Vec::new(),
            port: 0,
            text: Vec::new(),
        })
}

/// Leaves a notice that `document` arrived, for the session to show. Tapped,
/// it opens the document in Books.
fn announce(inbox: &Path, document: &Document) -> std::io::Result<()> {
    fs::create_dir_all(inbox)?;
    #[allow(
        clippy::cast_precision_loss,
        reason = "a time in milliseconds is far inside what a double holds exactly"
    )]
    let record = kobo_json::ObjectBuilder::new()
        .set("kind", "printed")
        .set("heading", ARRIVED)
        .set("title", document.title.as_str())
        .set("app", "books")
        .set(
            "path",
            format!("{}/{}", printed::FOLDER, document.file).as_str(),
        )
        .set("time", document.printed_at as f64)
        .build();
    // Written under a name the session passes over, then given its own, so
    // half a record is never read.
    let stem = document.file.trim_end_matches(printed::SUFFIX);
    let partial = inbox.join(format!(".{stem}.part"));
    fs::write(&partial, record.to_json())?;
    fs::rename(&partial, inbox.join(format!("{stem}.json")))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
