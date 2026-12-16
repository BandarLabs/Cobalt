//! Asking the owner before a device on the network is let in.
//!
//! A service the runtime offers to the local network is reachable by
//! everything on that network: the owner's phone, a guest's laptop, a
//! television. Being switched on in Settings says the owner wants the
//! service. It does not say who may use it. So the first time a device
//! reaches for one, the runtime asks on the panel, once, and keeps the
//! answer. A device allowed once is not asked about again, and a device
//! refused once is turned away without the panel being troubled again.
//!
//! This is the part of that every service shares: who a caller is, the kept
//! answers, and the desk a service's own thread waits at while the session
//! puts the question on the panel. What the question says is the service's
//! business, so the service supplies the words.
//!
//! # What an answer is worth
//!
//! A caller is known by the hardware address its packets carry on the link,
//! or by its network address when the reader cannot see one. Both can be
//! forged by anything on the same network. This keeps a neighbour's laptop
//! from sending pages by accident and makes a stranger show up on the panel
//! before anything of theirs is kept. It is not a lock, and nothing a caller
//! is let do after a yes may assume it is one.
//!
//! # Why refusals are forgotten when the service is switched off
//!
//! An answer of no is kept so a refused device cannot put the question back
//! up every few seconds. It also has to be possible to take back, because a
//! finger lands on the wrong button, and there is no list of refused devices
//! to edit. Switching the service off and on is what an owner does to start
//! over, so that is what forgets the refusals. Allowed devices stay allowed.

use std::fs;
use std::io::Write as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The label on the button that lets a caller in.
pub const ALLOW: &str = "Allow";
/// The label on the button that turns a caller away.
pub const REFUSE: &str = "Refuse";

/// How many kept answers the ledger holds. A home has a handful of devices;
/// past this the oldest answers go, so a network that invents callers cannot
/// grow the file without end.
pub const MAX_KEPT: usize = 64;
/// The largest ledger read back. One far larger than [`MAX_KEPT`] lines was
/// not written here.
const MAX_LEDGER_BYTES: u64 = 16 * 1024;
/// How long a question stays on the panel with nobody answering and the
/// caller no longer asking. A device that gave up leaves no question behind.
pub const QUESTION_LIFE: Duration = Duration::from_secs(120);
/// How long after one question closes before another may be raised. A
/// network that invents a new caller for every packet gets one question in
/// this long, not a panel that cannot be used.
pub const QUIET_AFTER_A_QUESTION: Duration = Duration::from_secs(30);
/// The longest name of a caller that is shown. The name is the caller's own
/// word about itself and is drawn on the panel.
const MAX_NAME_CHARS: usize = 32;

/// Whether `address` is on a network a home or an office runs: one of the
/// private IPv4 ranges, or the range devices give themselves when nothing
/// hands out addresses.
///
/// Not the range a tailnet uses, not loopback and not a public address. A
/// service for the room the reader is in has no business answering any of
/// those, and with no packet filter on the reader this check is what keeps
/// it to the room.
#[must_use]
pub fn on_local_network(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_private() || address.is_link_local(),
        IpAddr::V6(_) => false,
    }
}

/// A device reaching for a service.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Caller {
    pub address: IpAddr,
    /// The hardware address its packets carry, when the reader can see it.
    pub hardware: Option<String>,
    /// What it calls itself, already made plain. Empty when it gave no name
    /// or gave one that is not fit to draw.
    pub name: String,
}

impl Caller {
    /// A caller at `address` calling itself `name`, with the hardware
    /// address the reader's own table of neighbours gives for it.
    #[must_use]
    pub fn seen(address: IpAddr, name: &str) -> Self {
        Self {
            address,
            hardware: fs::read_to_string("/proc/net/arp")
                .ok()
                .and_then(|table| hardware_address(&table, address)),
            name: plain_name(name),
        }
    }

    /// What its answer is kept under.
    #[must_use]
    pub fn key(&self) -> String {
        self.hardware
            .clone()
            .unwrap_or_else(|| self.address.to_string())
    }

    /// How the caller is named to the owner: what it calls itself, which is
    /// the name the owner gave the phone or computer, or where it is when it
    /// gave none. An address beside a name told the owner nothing the name
    /// had not, and pushed the question onto another line.
    #[must_use]
    pub fn shown(&self) -> String {
        if self.name.is_empty() {
            self.address.to_string()
        } else {
            self.name.clone()
        }
    }
}

/// A caller's name made fit to draw: letters, digits, spaces and a few marks
/// a login name or a device's name carries, and not long. Anything else is no
/// name at all, since a cleaned-up half of a name is a different name.
///
/// The typographic apostrophe is one of the marks because phones put it in
/// the names they give themselves ("Asha’s phone"), and without it every such
/// phone was asked about by its address alone.
#[must_use]
pub fn plain_name(name: &str) -> String {
    let name = name.trim();
    let plain = !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(
                    c,
                    ' ' | '-' | '_' | '.' | '@' | '\'' | '\u{2018}' | '\u{2019}'
                )
        });
    if plain {
        name.to_owned()
    } else {
        String::new()
    }
}

/// The hardware address the kernel's table of neighbours holds for
/// `address`, if it has a finished entry for it.
///
/// The table has a heading, then a line per neighbour: its address, the kind
/// of hardware, flags, the hardware address, a mask and the interface. The
/// flag `0x2` marks an entry the kernel has an answer for; an entry still
/// being asked about carries zeroes for an address.
#[must_use]
pub fn hardware_address(table: &str, address: IpAddr) -> Option<String> {
    let wanted = address.to_string();
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let complete = fields
            .get(2)
            .and_then(|flags| u32::from_str_radix(flags.trim_start_matches("0x"), 16).ok())
            .is_some_and(|flags| flags & 0x2 != 0);
        let hardware = fields.get(3)?.to_ascii_lowercase();
        let sound = hardware.len() == 17
            && hardware != "00:00:00:00:00:00"
            && hardware
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b':');
        (*fields.first()? == wanted && complete && sound).then_some(hardware)
    })
}

/// What the owner said about a caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Allowed,
    Refused,
}

/// The kept answers, a line each: the service, the caller's key and the
/// answer, oldest first.
#[derive(Debug)]
pub struct Ledger {
    path: PathBuf,
    kept: Vec<(String, String, Answer)>,
}

impl Ledger {
    /// Opens the answers kept at `path`, none if there is no file or it
    /// cannot be read. A ledger lost costs the owner the questions again,
    /// which is the safe way for it to fail.
    #[must_use]
    pub fn open(path: &Path) -> Self {
        let text = fs::metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file() && metadata.len() <= MAX_LEDGER_BYTES)
            .and_then(|_| fs::read_to_string(path).ok())
            .unwrap_or_default();
        let kept = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let service = fields.next()?;
                let key = fields.next()?;
                let answer = match fields.next()? {
                    "allowed" => Answer::Allowed,
                    "refused" => Answer::Refused,
                    _ => return None,
                };
                (!service.is_empty() && !key.is_empty())
                    .then(|| (service.to_owned(), key.to_owned(), answer))
            })
            .collect::<Vec<_>>();
        let extra = kept.len().saturating_sub(MAX_KEPT);
        Self {
            path: path.to_path_buf(),
            kept: kept.into_iter().skip(extra).collect(),
        }
    }

    /// What the owner said about this caller of this service, if anything.
    #[must_use]
    pub fn answer_for(&self, service: &str, key: &str) -> Option<Answer> {
        self.kept
            .iter()
            .rev()
            .find(|(kept_service, kept_key, _)| kept_service == service && kept_key == key)
            .map(|(_, _, answer)| *answer)
    }

    /// Keeps an answer, in place of any earlier one for the same caller.
    ///
    /// # Errors
    ///
    /// When the ledger cannot be written. The answer still stands for this
    /// session; it is the next session that will ask again.
    pub fn record(&mut self, service: &str, key: &str, answer: Answer) -> std::io::Result<()> {
        self.kept
            .retain(|(kept_service, kept_key, _)| !(kept_service == service && kept_key == key));
        self.kept.push((service.to_owned(), key.to_owned(), answer));
        let extra = self.kept.len().saturating_sub(MAX_KEPT);
        self.kept.drain(..extra);
        self.save()
    }

    /// Forgets every refusal of `service`, so those callers are asked about
    /// again. Returns whether there were any.
    ///
    /// # Errors
    ///
    /// When the ledger cannot be written.
    pub fn forget_refusals(&mut self, service: &str) -> std::io::Result<bool> {
        let before = self.kept.len();
        self.kept.retain(|(kept_service, _, answer)| {
            !(kept_service == service && *answer == Answer::Refused)
        });
        if self.kept.len() == before {
            return Ok(false);
        }
        self.save().map(|()| true)
    }

    /// Written whole beside the ledger and renamed over it, so a reader that
    /// loses power mid-write keeps the answers it had.
    fn save(&self) -> std::io::Result<()> {
        let folder = self.path.parent().ok_or(std::io::ErrorKind::NotFound)?;
        fs::create_dir_all(folder)?;
        let mut text = String::new();
        for (service, key, answer) in &self.kept {
            text.push_str(service);
            text.push('\t');
            text.push_str(key);
            text.push('\t');
            text.push_str(match answer {
                Answer::Allowed => "allowed",
                Answer::Refused => "refused",
            });
            text.push('\n');
        }
        let next = self.path.with_extension("next");
        let mut file = fs::File::create(&next)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&next, &self.path)
    }
}

/// What a service does with a caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// The owner said yes, now or before.
    Allowed,
    /// The owner said no, now or before.
    Refused,
    /// The owner has not answered yet. The caller may try again; the
    /// question stays up for a while, and its answer will be waiting.
    Unanswered,
}

/// The question the session is to put on the panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Question {
    /// Which asking this is, so an answer to a question that has since gone
    /// is not taken for an answer to the one that replaced it.
    pub id: u64,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
struct Asking {
    question: Question,
    service: String,
    key: String,
    /// When its caller last reached for the service.
    knocked: Instant,
}

#[derive(Debug)]
struct State {
    ledger: Ledger,
    asking: Option<Asking>,
    next_id: u64,
    /// When the last question closed, however it closed.
    closed: Option<Instant>,
    /// Services that are switched off. A caller waiting on one is sent away
    /// without an answer, and nothing is asked on its behalf.
    shut: Vec<String>,
}

/// Where a service's thread waits for the owner, and where the session
/// looks for a question to put on the panel.
#[derive(Debug)]
pub struct Desk {
    state: Mutex<State>,
    answered: Condvar,
}

impl Desk {
    /// A desk over the answers kept at `ledger`.
    #[must_use]
    pub fn open(ledger: &Path) -> Self {
        Self {
            state: Mutex::new(State {
                ledger: Ledger::open(ledger),
                asking: None,
                next_id: 1,
                closed: None,
                shut: Vec::new(),
            }),
            answered: Condvar::new(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        // A thread that panicked while holding this left the ledger as it
        // was, and the answers in it are still the owner's.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A service asks whether `caller` may use it, waiting up to `wait` for
    /// the owner when they have not said before. `title` and `body` are the
    /// question as the panel will put it.
    ///
    /// Called from the service's own thread, never from the session's loop,
    /// which is what answers.
    #[must_use]
    pub fn admit(
        &self,
        service: &str,
        caller: &Caller,
        title: &str,
        body: &str,
        wait: Duration,
    ) -> Verdict {
        let key = caller.key();
        let deadline = Instant::now() + wait;
        let mut state = self.state();
        loop {
            if state.shut.iter().any(|shut| shut == service) {
                return Verdict::Unanswered;
            }
            match state.ledger.answer_for(service, &key) {
                Some(Answer::Allowed) => return Verdict::Allowed,
                Some(Answer::Refused) => return Verdict::Refused,
                None => {}
            }
            let now = Instant::now();
            match state.asking.as_mut() {
                Some(asking) if asking.service == service && asking.key == key => {
                    asking.knocked = now;
                }
                // Somebody else is being asked about. One question at a
                // time: this caller waits its turn and tries again.
                Some(_) => {}
                None => {
                    let quiet = state
                        .closed
                        .is_some_and(|closed| now.duration_since(closed) < QUIET_AFTER_A_QUESTION);
                    if !quiet {
                        let id = state.next_id;
                        state.next_id += 1;
                        state.asking = Some(Asking {
                            question: Question {
                                id,
                                title: title.to_owned(),
                                body: body.to_owned(),
                            },
                            service: service.to_owned(),
                            key: key.clone(),
                            knocked: now,
                        });
                    }
                }
            }
            let Some(left) = deadline
                .checked_duration_since(now)
                .filter(|left| !left.is_zero())
            else {
                return Verdict::Unanswered;
            };
            state = self
                .answered
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The question to have on the panel at `now`, if there is one. A
    /// question whose caller stopped asking [`QUESTION_LIFE`] ago is taken
    /// down here and is no longer returned.
    #[must_use]
    pub fn asking(&self, now: Instant) -> Option<Question> {
        let mut state = self.state();
        if state
            .asking
            .as_ref()
            .is_some_and(|asking| now.saturating_duration_since(asking.knocked) >= QUESTION_LIFE)
        {
            state.asking = None;
            state.closed = Some(now);
        }
        state.asking.as_ref().map(|asking| asking.question.clone())
    }

    /// The owner answered question `id`. An answer to a question that is no
    /// longer the one up changes nothing.
    pub fn answer(&self, id: u64, answer: Answer) {
        let mut state = self.state();
        let Some(asking) = state.asking.take_if(|asking| asking.question.id == id) else {
            return;
        };
        state.closed = Some(Instant::now());
        if let Err(error) = state.ledger.record(&asking.service, &asking.key, answer) {
            eprintln!("callers: the answer could not be kept: {error}");
        }
        drop(state);
        self.answered.notify_all();
    }

    /// Whether the owner has already answered for `caller` at `service`, so
    /// that asking would put no question on the panel.
    #[must_use]
    pub fn decided(&self, service: &str, caller: &Caller) -> bool {
        self.state()
            .ledger
            .answer_for(service, &caller.key())
            .is_some()
    }

    /// Whether `service` is switched off as far as its callers go.
    #[must_use]
    pub fn is_shut(&self, service: &str) -> bool {
        self.state().shut.iter().any(|shut| shut == service)
    }

    /// The service was switched on, and its callers may be asked about.
    pub fn opened(&self, service: &str) {
        self.state().shut.retain(|shut| shut != service);
    }

    /// The service was switched off: its question comes down, whoever was
    /// waiting on it is sent away, and its refusals are forgotten. See the
    /// module's notes for why.
    pub fn closed(&self, service: &str) {
        let mut state = self.state();
        if !state.shut.iter().any(|shut| shut == service) {
            state.shut.push(service.to_owned());
        }
        if state
            .asking
            .take_if(|asking| asking.service == service)
            .is_some()
        {
            state.closed = Some(Instant::now());
        }
        if let Err(error) = state.ledger.forget_refusals(service) {
            eprintln!("callers: the refusals could not be forgotten: {error}");
        }
        drop(state);
        self.answered.notify_all();
    }
}

#[cfg(test)]
#[path = "callers_tests.rs"]
mod tests;
