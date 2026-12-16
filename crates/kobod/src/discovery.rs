//! Answering the local network when it asks who is here.
//!
//! Phones and computers find a printer, or any other service on the same
//! network, without anybody typing an address: they send a question to a
//! group address every device on the link listens on, and whatever offers
//! the service answers. This module is the reader's side of that. It holds a
//! name for the reader and the services the runtime offers, and answers the
//! questions that are about them. Nothing here knows what a service is for,
//! so the next thing the runtime offers to the network registers a
//! [`Service`] and is found the same way.
//!
//! # Why the asker is answered directly as well
//!
//! The usual answer goes to the group, so every device on the link learns it
//! at once. On the one home network this was tried on, nothing the reader
//! sent to a group address reached a computer on it, while packets sent
//! straight to the computer, and group packets from the computer to the
//! reader, all arrived. The cause was not found. So an answer goes out twice:
//! once to the group, which is all a well-behaved network needs, and once to
//! the address the question came from. A device that asked a moment ago
//! accepts an answer sent straight to it, which is what makes the reader
//! appear in a list of printers on a network that loses its group packets.
//! What that does not rescue is a device that never asks and only listens
//! for announcements.
//!
//! # What is left out
//!
//! The reader answers on IPv4 only, and it does not first ask whether its
//! names are already taken, as a careful responder does before it starts.
//! Two readers of the same model on one network therefore offer the same
//! service name. The host name carries a few characters of an identifier
//! made on the reader, so that one does not collide.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The port every device on a link asks and answers on.
pub const PORT: u16 = 5353;
/// The group address questions and answers are sent to.
pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_AAAA: u16 = 28;
const TYPE_SRV: u16 = 33;
const TYPE_NSEC: u16 = 47;
const TYPE_ANY: u16 = 255;
const CLASS_INTERNET: u16 = 1;
/// Set on a question's class by an asker that wants the answer sent to it,
/// and on a record's class to say it replaces what was known before.
const TOP_BIT: u16 = 0x8000;

/// How long a device may keep a record that names a host or a port. Short,
/// because the reader's address changes when it joins another network.
const HOST_TTL: u32 = 120;
/// How long a device may keep the other records.
const SERVICE_TTL: u32 = 4500;
/// The most an answer to a question from an ordinary port may be kept for.
/// Such an asker is not a participant on the group, hears no later
/// corrections, and so is told to ask again soon.
const LEGACY_TTL: u32 = 10;

/// The largest packet read. A question is a few names; anything longer than
/// a link's frame is not one this answers.
const MAX_PACKET: usize = 1500;
/// How many questions or known answers one packet may carry here. The rest
/// of a packet that carries more is not read.
const MAX_ENTRIES: usize = 32;
/// The longest label a name may have, which the wire format fixes.
const MAX_LABEL: usize = 63;
/// How many answers leave the reader in one second at most. A link full of
/// devices looking for printers asks a few times a second; a flood of
/// questions must not turn into a flood of answers from a battery.
const MAX_ANSWERS_PER_SECOND: usize = 20;
/// The gap between two identical answers to the group. An answer sent to the
/// group has reached everyone, so saying it again within a second is noise.
const GROUP_QUIET: Duration = Duration::from_secs(1);
/// How often the waiting thread looks up to see whether it has been stopped.
const LOOK_UP_EVERY: Duration = Duration::from_millis(500);
/// When the reader says unasked that it is here: at once, then once more a
/// second later, since one packet on a wireless link is easily lost.
const ANNOUNCE_AT: [Duration; 2] = [Duration::from_millis(0), Duration::from_secs(1)];

/// One thing the runtime offers to the network.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Service {
    /// The name a person sees in a list, such as the reader's model.
    pub instance: String,
    /// What it is, in the form `_ipp._tcp`.
    pub kind: String,
    /// Narrower kinds it also answers to, such as `_print`.
    pub subtypes: Vec<String>,
    /// The TCP port it listens on. Zero offers the name with no listener,
    /// which is how a name is held for a kind the reader does not serve.
    pub port: u16,
    /// What it says about itself, as keys and values in order.
    pub text: Vec<(String, String)>,
}

/// The reader's name on the link and everything it offers there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Names {
    host: String,
    services: Vec<Service>,
}

impl Names {
    /// A reader called `host`, without the `.local` every such name ends in.
    ///
    /// The host is cut to what one label holds and anything but letters,
    /// digits and hyphens is dropped, so a name made from a model or an
    /// identifier cannot produce a packet no device can read.
    #[must_use]
    pub fn new(host: &str) -> Self {
        let mut plain: String = host
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(MAX_LABEL)
            .collect::<String>()
            .to_ascii_lowercase();
        if plain.is_empty() {
            plain.push_str("reader");
        }
        Self {
            host: plain,
            services: Vec::new(),
        }
    }

    /// Adds a service to what the reader offers.
    #[must_use]
    pub fn with(mut self, service: Service) -> Self {
        self.services.push(service);
        self
    }

    /// The reader's full name on the link.
    #[must_use]
    pub fn host_name(&self) -> String {
        format!("{}.local", self.host)
    }

    fn host_labels(&self) -> Vec<String> {
        vec![self.host.clone(), "local".to_owned()]
    }

    /// Every record the reader owns while its address is `address`.
    fn records(&self, address: Ipv4Addr) -> Vec<Record> {
        let mut records = vec![Record {
            owner: self.host_labels(),
            kind: TYPE_A,
            unique: true,
            ttl: HOST_TTL,
            data: address.octets().to_vec(),
        }];
        for service in &self.services {
            let kind = labels(&format!("{}.local", service.kind));
            let mut instance = vec![clip_label(&service.instance)];
            instance.extend(kind.iter().cloned());
            let pointer = encode_name(&instance);
            records.push(Record {
                owner: labels("_services._dns-sd._udp.local"),
                kind: TYPE_PTR,
                unique: false,
                ttl: SERVICE_TTL,
                data: encode_name(&kind),
            });
            records.push(Record {
                owner: kind.clone(),
                kind: TYPE_PTR,
                unique: false,
                ttl: SERVICE_TTL,
                data: pointer.clone(),
            });
            for subtype in &service.subtypes {
                let mut owner = vec![subtype.clone(), "_sub".to_owned()];
                owner.extend(kind.iter().cloned());
                records.push(Record {
                    owner,
                    kind: TYPE_PTR,
                    unique: false,
                    ttl: SERVICE_TTL,
                    data: pointer.clone(),
                });
            }
            let mut target = Vec::new();
            target.extend_from_slice(&0_u16.to_be_bytes());
            target.extend_from_slice(&0_u16.to_be_bytes());
            target.extend_from_slice(&service.port.to_be_bytes());
            target.extend_from_slice(&encode_name(&self.host_labels()));
            records.push(Record {
                owner: instance.clone(),
                kind: TYPE_SRV,
                unique: true,
                ttl: HOST_TTL,
                data: target,
            });
            records.push(Record {
                owner: instance,
                kind: TYPE_TXT,
                unique: true,
                ttl: SERVICE_TTL,
                data: encode_text(&service.text),
            });
        }
        records
    }

    /// The answer to `query` from a reader at `address`, or `None` when
    /// nothing in it is about this reader or the asker already knows it all.
    ///
    /// `legacy` is an asker on an ordinary port, a lookup made by a program
    /// rather than by a device's own responder. It is answered the way an
    /// ordinary name server answers: its own identifier and question back,
    /// and records it should not keep for long.
    #[must_use]
    pub fn answer(&self, query: &Query, address: Ipv4Addr, legacy: bool) -> Option<Vec<u8>> {
        let records = self.records(address);
        let mut answers: Vec<&Record> = Vec::new();
        let mut extras: Vec<&Record> = Vec::new();
        let mut absent: Vec<Record> = Vec::new();
        let host = self.host_labels();
        for question in &query.questions {
            let before = answers.len();
            for record in &records {
                let asked = question.kind == record.kind || question.kind == TYPE_ANY;
                if asked
                    && same_name(&record.owner, &question.name)
                    && !query.knows(record)
                    && !answers.iter().any(|kept| std::ptr::eq(*kept, record))
                {
                    answers.push(record);
                }
            }
            // The reader has no IPv6 address to give. Saying so outright
            // spares the asker the wait it would otherwise sit through
            // before it gives up on one and uses the address it was given.
            if answers.len() == before
                && question.kind == TYPE_AAAA
                && same_name(&host, &question.name)
            {
                absent.push(Record {
                    owner: host.clone(),
                    kind: TYPE_NSEC,
                    unique: true,
                    ttl: HOST_TTL,
                    data: only_an_address(&host),
                });
            }
        }
        if answers.is_empty() && absent.is_empty() {
            return None;
        }
        // An asker that follows a pointer to a service next asks where it
        // listens and at what address. Sending those along saves two more
        // questions, each of which is another packet the link may lose.
        for answer in answers.clone() {
            let wanted: &[u16] = match answer.kind {
                TYPE_PTR => &[TYPE_SRV, TYPE_TXT, TYPE_A],
                TYPE_SRV => &[TYPE_A],
                _ => &[],
            };
            for record in &records {
                let follows = match record.kind {
                    TYPE_A => true,
                    _ => answer.kind == TYPE_PTR && answer.data == encode_name(&record.owner),
                };
                if follows
                    && wanted.contains(&record.kind)
                    && !answers.iter().any(|kept| std::ptr::eq(*kept, record))
                    && !extras.iter().any(|kept| std::ptr::eq(*kept, record))
                {
                    extras.push(record);
                }
            }
        }
        let mut packet = Vec::with_capacity(512);
        packet.extend_from_slice(&(if legacy { query.id } else { 0 }).to_be_bytes());
        // An answer, from the one that owns the names.
        packet.extend_from_slice(&0x8400_u16.to_be_bytes());
        let questions = if legacy { query.questions.len() } else { 0 };
        for count in [questions, answers.len() + absent.len(), 0, extras.len()] {
            packet.extend_from_slice(&u16::try_from(count).unwrap_or(u16::MAX).to_be_bytes());
        }
        if legacy {
            for question in &query.questions {
                packet.extend_from_slice(&encode_name(&question.name));
                packet.extend_from_slice(&question.kind.to_be_bytes());
                packet.extend_from_slice(&CLASS_INTERNET.to_be_bytes());
            }
        }
        for record in answers.iter().copied().chain(&absent).chain(extras) {
            record.write(&mut packet, legacy, None);
        }
        Some(packet)
    }

    /// Everything the reader offers, said unasked to the group. With
    /// `leaving`, the same records marked as no longer true, so a device
    /// that listed the reader drops it at once rather than when its copy
    /// runs out.
    #[must_use]
    pub fn announcement(&self, address: Ipv4Addr, leaving: bool) -> Vec<u8> {
        let records = self.records(address);
        let mut packet = Vec::with_capacity(512);
        packet.extend_from_slice(&0_u16.to_be_bytes());
        packet.extend_from_slice(&0x8400_u16.to_be_bytes());
        for count in [0, records.len(), 0, 0] {
            packet.extend_from_slice(&u16::try_from(count).unwrap_or(u16::MAX).to_be_bytes());
        }
        for record in &records {
            record.write(&mut packet, false, leaving.then_some(0));
        }
        packet
    }
}

/// One record the reader owns.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Record {
    owner: Vec<String>,
    kind: u16,
    /// Whether the reader is the only one that may hold a record of this
    /// name and kind, which lets it tell devices to forget any other.
    unique: bool,
    ttl: u32,
    data: Vec<u8>,
}

impl Record {
    fn write(&self, packet: &mut Vec<u8>, legacy: bool, ttl: Option<u32>) {
        packet.extend_from_slice(&encode_name(&self.owner));
        packet.extend_from_slice(&self.kind.to_be_bytes());
        let class = if self.unique && !legacy {
            CLASS_INTERNET | TOP_BIT
        } else {
            CLASS_INTERNET
        };
        packet.extend_from_slice(&class.to_be_bytes());
        let ttl = ttl.unwrap_or(if legacy {
            self.ttl.min(LEGACY_TTL)
        } else {
            self.ttl
        });
        packet.extend_from_slice(&ttl.to_be_bytes());
        packet.extend_from_slice(
            &u16::try_from(self.data.len())
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        packet.extend_from_slice(&self.data);
    }
}

/// One thing a packet asks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Question {
    name: Vec<String>,
    kind: u16,
    /// Whether the asker wants the answer sent straight to it.
    pub direct: bool,
}

/// A packet of questions, with the answers its sender already holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Query {
    id: u16,
    pub questions: Vec<Question>,
    /// Pointers the asker says it already has, as owner and target, with
    /// how long it will still keep each.
    known: Vec<(Vec<String>, Vec<u8>, u32)>,
}

impl Query {
    /// Whether the asker already holds `record` and will for a while yet.
    ///
    /// A device browsing for printers asks again and again, and lists what
    /// it has found so far so that those who are already on the list stay
    /// quiet. Only pointers are checked: they are what a browse repeats.
    fn knows(&self, record: &Record) -> bool {
        record.kind == TYPE_PTR
            && self.known.iter().any(|(owner, target, ttl)| {
                same_name(owner, &record.owner)
                    && *ttl >= record.ttl / 2
                    && same_encoded(target, &record.data)
            })
    }
}

/// Reads a packet of questions. `None` for anything else: an answer, a
/// packet cut short, or one that is not in this format at all.
#[must_use]
pub fn parse_query(packet: &[u8]) -> Option<Query> {
    let word = |at: usize| -> Option<u16> {
        Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]))
    };
    // Shorter than the six numbers every packet opens with.
    if packet.len() < 12 {
        return None;
    }
    let flags = word(2)?;
    // The top bit marks an answer, and the four after it anything but an
    // ordinary question.
    if flags & 0xf800 != 0 {
        return None;
    }
    let questions = usize::from(word(4)?);
    let known = usize::from(word(6)?);
    let mut query = Query {
        id: word(0)?,
        ..Query::default()
    };
    let mut at = 12;
    for _ in 0..questions.min(MAX_ENTRIES) {
        let (name, next) = decode_name(packet, at)?;
        let kind = word(next)?;
        let class = word(next + 2)?;
        at = next + 4;
        if class & !TOP_BIT == CLASS_INTERNET || class & !TOP_BIT == TYPE_ANY {
            query.questions.push(Question {
                name,
                kind,
                direct: class & TOP_BIT != 0,
            });
        }
    }
    if questions > MAX_ENTRIES {
        return Some(query);
    }
    for _ in 0..known.min(MAX_ENTRIES) {
        // A list of known answers that cannot be read costs the asker an
        // answer it did not need, never the answer it did.
        let Some((owner, next)) = decode_name(packet, at) else {
            break;
        };
        let (Some(kind), Some(length)) = (word(next), word(next + 8)) else {
            break;
        };
        let (Some(high), Some(low)) = (word(next + 4), word(next + 6)) else {
            break;
        };
        let data = next + 10;
        at = data + usize::from(length);
        if at > packet.len() {
            break;
        }
        if kind == TYPE_PTR {
            if let Some((target, _)) = decode_name(packet, data) {
                query.known.push((
                    owner,
                    encode_name(&target),
                    (u32::from(high) << 16) | u32::from(low),
                ));
            }
        }
    }
    Some(query)
}

/// How long a device that asks to print is given to say what it is called.
pub const NAME_WAIT: Duration = Duration::from_millis(1500);

/// The question every responder answers with the kinds of service it offers.
const SERVICE_KINDS: &str = "_services._dns-sd._udp.local";

/// How many of a device's kinds of service are asked about for its name.
const MAX_KINDS_ASKED: usize = 8;

/// The name the device at `address` gives itself, asked of that device and no
/// other. `None` when it does not answer within `wait`, or says nothing that
/// reads as a name.
///
/// A phone or a computer does not say its name when it prints, only the name
/// of whoever is signed in, if that. What it does do is answer the network
/// under the name the owner gave it. So it is asked, straight at its address,
/// which kinds of service it offers and what those are called, and the name
/// most of them share is its own: a computer answers that way with its name
/// as the owner typed it. A phone may offer its services only under a random
/// identifier, which is passed over, and then it is asked for the host name
/// behind its address, which is its name with the spaces made hyphens and
/// the apostrophes dropped. That is turned back into words as far as it can
/// be. Asking the one device rather than the group keeps the rest of the
/// network out of it, and costs a busy network nothing.
#[must_use]
pub fn published_name(address: Ipv4Addr, wait: Duration) -> Option<String> {
    name_at(
        SocketAddr::V4(SocketAddrV4::new(address, PORT)),
        address,
        wait,
    )
}

fn name_at(device: SocketAddr, address: Ipv4Addr, wait: Duration) -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    let started = Instant::now();
    let deadline = started + wait;
    let kinds: Vec<Vec<String>> = ask_device(
        &socket,
        device,
        &pointer_query(&[labels(SERVICE_KINDS)]),
        started + wait / 3,
    )
    .into_iter()
    .map(|(_, kind)| kind)
    .filter(|kind| !same_name(kind, &labels(SERVICE_KINDS)))
    .take(MAX_KINDS_ASKED)
    .collect();
    if !kinds.is_empty() {
        let instances: Vec<Vec<String>> = ask_device(
            &socket,
            device,
            &pointer_query(&kinds),
            started + wait * 2 / 3,
        )
        .into_iter()
        .map(|(_, instance)| instance)
        .collect();
        if let Some(name) = instance_name(&instances) {
            return Some(name);
        }
    }
    let reverse = reverse_name(address);
    ask_device(
        &socket,
        device,
        &pointer_query(&[reverse.clone()]),
        deadline,
    )
    .into_iter()
    .find(|(owner, _)| same_name(owner, &reverse))
    .and_then(|(_, host)| host_words(&host))
}

/// The name a device's address is looked up under to find its host name.
fn reverse_name(address: Ipv4Addr) -> Vec<String> {
    let mut name: Vec<String> = address
        .octets()
        .iter()
        .rev()
        .map(ToString::to_string)
        .collect();
    name.extend(["in-addr".to_owned(), "arpa".to_owned()]);
    name
}

/// A host name read back as the name it was made from: `Ashas-phone.local`
/// is "Ashas phone". `None` for a host name that is an identifier.
fn host_words(host: &[String]) -> Option<String> {
    let words = host.first()?.replace('-', " ");
    let words = words.trim();
    (!words.is_empty() && !is_identifier(words)).then(|| words.to_owned())
}

/// Whether `name` is a string of hexadecimal digits and separators, as the
/// random identifiers some devices offer their services under are, rather
/// than anything a person named.
fn is_identifier(name: &str) -> bool {
    let digits = name.chars().filter(char::is_ascii_hexdigit).count();
    digits >= 12
        && name
            .chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, '-' | ':' | ' '))
}

/// Sends `query` to `device` and gathers the pointers it answers with until
/// `until`, or a moment after its first answer, whichever is sooner. Anything
/// from another address is passed over.
fn ask_device(
    socket: &UdpSocket,
    device: SocketAddr,
    query: &[u8],
    until: Instant,
) -> Vec<(Vec<String>, Vec<String>)> {
    let mut found = Vec::new();
    if socket.send_to(query, device).is_err() {
        return found;
    }
    let mut until = until;
    let mut packet = [0_u8; 9000];
    loop {
        let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
        else {
            return found;
        };
        if socket.set_read_timeout(Some(left)).is_err() {
            return found;
        }
        let Ok((length, from)) = socket.recv_from(&mut packet) else {
            return found;
        };
        if from.ip() != device.ip() {
            continue;
        }
        if found.is_empty() {
            // A device answers a question in one packet, or a few sent
            // together; waiting out the whole time for more only delays
            // the question on the reader.
            until = until.min(Instant::now() + Duration::from_millis(150));
        }
        found.extend(pointers(&packet[..length]));
    }
}

/// A question for the pointers of each of `names`, answered to the asker.
fn pointer_query(names: &[Vec<String>]) -> Vec<u8> {
    let mut packet = Vec::new();
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&u16::try_from(names.len()).unwrap_or(0).to_be_bytes());
    packet.extend_from_slice(&[0; 6]);
    for name in names {
        packet.extend(encode_name(name));
        packet.extend_from_slice(&TYPE_PTR.to_be_bytes());
        packet.extend_from_slice(&CLASS_INTERNET.to_be_bytes());
    }
    packet
}

/// The pointers in an answer, as owner and target. Empty for anything that
/// is not an answer or cannot be read.
fn pointers(packet: &[u8]) -> Vec<(Vec<String>, Vec<String>)> {
    let word = |at: usize| -> Option<u16> {
        Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]))
    };
    let mut found = Vec::new();
    let (Some(flags), Some(questions)) = (word(2), word(4)) else {
        return found;
    };
    if flags & TOP_BIT == 0 {
        return found;
    }
    let records = [word(6), word(8), word(10)]
        .into_iter()
        .map(|count| usize::from(count.unwrap_or(0)))
        .sum::<usize>();
    let mut at = 12;
    for _ in 0..usize::from(questions).min(MAX_ENTRIES) {
        let Some((_, next)) = decode_name(packet, at) else {
            return found;
        };
        at = next + 4;
    }
    for _ in 0..records.min(MAX_ENTRIES * 4) {
        let Some((owner, next)) = decode_name(packet, at) else {
            return found;
        };
        let (Some(kind), Some(length)) = (word(next), word(next + 8)) else {
            return found;
        };
        let data = next + 10;
        at = data + usize::from(length);
        if at > packet.len() {
            return found;
        }
        if kind == TYPE_PTR {
            if let Some((target, _)) = decode_name(packet, data) {
                found.push((owner, target));
            }
        }
    }
    found
}

/// The name most of a device's services go by: the first label of each,
/// with anything up to an `@` taken off, since some services put an
/// identifier in front of the device's name. Identifiers and labels that are
/// not plain names are passed over. The earliest wins a tie.
fn instance_name(instances: &[Vec<String>]) -> Option<String> {
    let names: Vec<&str> = instances
        .iter()
        .filter_map(|instance| instance.first())
        .map(|label| {
            label
                .rsplit_once('@')
                .map_or(label.as_str(), |(_, name)| name)
        })
        .map(str::trim)
        // Only a name the question could show counts: one a device puts
        // together from addresses and flags is no name, and taking it would
        // stop the reader asking for the host name, which is.
        .filter(|name| !is_identifier(name) && crate::callers::plain_name(name) == *name)
        .collect();
    let mut best: Option<(&str, usize)> = None;
    for name in &names {
        let count = names.iter().filter(|other| *other == name).count();
        if best.is_none_or(|(_, most)| count > most) {
            best = Some((name, count));
        }
    }
    best.map(|(name, _)| name.to_owned())
}

/// The labels of a dotted name.
fn labels(name: &str) -> Vec<String> {
    name.split('.')
        .filter(|label| !label.is_empty())
        .map(clip_label)
        .collect()
}

/// A label cut to what the wire holds, on a character boundary.
fn clip_label(label: &str) -> String {
    let mut clipped = String::new();
    for character in label.chars() {
        if clipped.len() + character.len_utf8() > MAX_LABEL {
            break;
        }
        clipped.push(character);
    }
    clipped
}

fn encode_name(name: &[String]) -> Vec<u8> {
    let mut encoded = Vec::new();
    for label in name {
        let bytes = &label.as_bytes()[..label.len().min(MAX_LABEL)];
        encoded.push(u8::try_from(bytes.len()).unwrap_or(0));
        encoded.extend_from_slice(bytes);
    }
    encoded.push(0);
    encoded
}

/// Reads the name at `at`, following the back-references a packet uses to
/// say a name once. Returns the labels and where reading continues.
fn decode_name(packet: &[u8], mut at: usize) -> Option<(Vec<String>, usize)> {
    let mut name = Vec::new();
    let mut after = None;
    // A reference may only point backwards in a sound packet, but one built
    // to loop would point anywhere, so the hops are counted.
    let mut hops = 0;
    loop {
        let length = usize::from(*packet.get(at)?);
        if length == 0 {
            return Some((name, after.unwrap_or(at + 1)));
        }
        if length & 0xc0 == 0xc0 {
            let low = usize::from(*packet.get(at + 1)?);
            after.get_or_insert(at + 2);
            at = ((length & 0x3f) << 8) | low;
            hops += 1;
            if hops > MAX_ENTRIES {
                return None;
            }
            continue;
        }
        if length > MAX_LABEL || name.len() >= MAX_ENTRIES {
            return None;
        }
        let label = packet.get(at + 1..at + 1 + length)?;
        name.push(String::from_utf8_lossy(label).into_owned());
        at += 1 + length;
    }
}

/// Names are the same whatever the case of their ASCII letters.
fn same_name(left: &[String], right: &[String]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn same_encoded(left: &[u8], right: &[u8]) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// A service's keys and values as the wire carries them: one length-prefixed
/// `key=value` after another. A pair too long for its length byte is left
/// out whole, since half a value is a different value.
fn encode_text(text: &[(String, String)]) -> Vec<u8> {
    let mut encoded = Vec::new();
    for (key, value) in text {
        let pair = format!("{key}={value}");
        if let Ok(length) = u8::try_from(pair.len()) {
            encoded.push(length);
            encoded.extend_from_slice(pair.as_bytes());
        }
    }
    if encoded.is_empty() {
        encoded.push(0);
    }
    encoded
}

/// The record that says `host` has an IPv4 address and nothing else.
fn only_an_address(host: &[String]) -> Vec<u8> {
    let mut data = encode_name(host);
    // One block of kinds, one byte long, with the bit for an IPv4 address.
    data.extend_from_slice(&[0, 1, 0x40]);
    data
}

/// The address this reader would send from to reach `peer`, if it has one.
///
/// Connecting a UDP socket sends nothing. It asks the kernel which of the
/// reader's addresses routes there, which is the address the asker can reach
/// the reader at, whichever network that asker is on.
#[must_use]
pub fn address_toward(peer: SocketAddr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(peer).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(address) if !address.is_unspecified() && !address.is_loopback() => Some(address),
        _ => None,
    }
}

/// How the waiting thread reaches the network, apart from the thread, so a
/// test can stand in for the link.
pub struct Link {
    /// Where an answer for everybody goes, or `None` to send none.
    pub group: Option<SocketAddr>,
    /// The reader's address as `peer` would reach it.
    pub address: Box<dyn Fn(SocketAddr) -> Option<Ipv4Addr> + Send>,
    /// Whether a question from `peer` is answered at all.
    pub answers: Box<dyn Fn(IpAddr) -> bool + Send>,
}

impl Link {
    /// The reader's own network: answers go to the group and to the asker,
    /// and only an asker on a home or office network is answered.
    #[must_use]
    pub fn local_network() -> Self {
        Self {
            group: Some(SocketAddr::V4(SocketAddrV4::new(GROUP, PORT))),
            address: Box::new(|peer| {
                address_toward(peer)
                    .filter(|address| crate::callers::on_local_network((*address).into()))
            }),
            answers: Box::new(crate::callers::on_local_network),
        }
    }
}

/// The thread that answers, for as long as this is kept.
#[derive(Debug)]
pub struct Responder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Responder {
    /// Starts answering for `names` on the local network.
    ///
    /// # Errors
    ///
    /// When the port cannot be opened or the group cannot be joined, which
    /// is what a reader with no network says.
    pub fn start(names: Names) -> io::Result<Self> {
        let socket = kobo_abi::shared_udp_port(PORT)?;
        let group = SocketAddr::V4(SocketAddrV4::new(GROUP, PORT));
        // Joined on the address that reaches the group, so a reader with a
        // tunnel up as well as Wi-Fi listens on the Wi-Fi.
        let interface = address_toward(group).unwrap_or(Ipv4Addr::UNSPECIFIED);
        socket.join_multicast_v4(&GROUP, &interface)?;
        // Devices drop a packet for the group that has crossed a router,
        // and tell by this number still being what it was sent with.
        socket.set_multicast_ttl_v4(255)?;
        socket.set_ttl(255)?;
        Self::serve(socket, names, Link::local_network())
    }

    /// Starts answering on `socket` over `link`.
    ///
    /// # Errors
    ///
    /// When the socket cannot be given a timeout or the thread cannot start.
    pub fn serve(socket: UdpSocket, names: Names, link: Link) -> io::Result<Self> {
        socket.set_read_timeout(Some(LOOK_UP_EVERY))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("discovery".to_owned())
            .spawn(move || answer_until_stopped(&socket, &names, &link, &stopped))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ignored = thread.join();
        }
    }
}

fn answer_until_stopped(socket: &UdpSocket, names: &Names, link: &Link, stop: &AtomicBool) {
    let started = Instant::now();
    let mut announced = 0;
    let mut window = Instant::now();
    let mut sent_in_window = 0;
    let mut last_to_group: Option<(Vec<u8>, Instant)> = None;
    let mut packet = [0_u8; MAX_PACKET];
    while !stop.load(Ordering::Acquire) {
        if let Some(group) = link.group {
            while announced < ANNOUNCE_AT.len() && started.elapsed() >= ANNOUNCE_AT[announced] {
                announced += 1;
                if let Some(address) = (link.address)(group) {
                    let _ignored = socket.send_to(&names.announcement(address, false), group);
                }
            }
        }
        let Ok((length, peer)) = socket.recv_from(&mut packet) else {
            continue;
        };
        if !(link.answers)(peer.ip()) {
            continue;
        }
        let Some(query) = parse_query(&packet[..length]) else {
            continue;
        };
        let Some(address) = (link.address)(peer) else {
            continue;
        };
        let legacy = peer.port() != PORT;
        let Some(answer) = names.answer(&query, address, legacy) else {
            continue;
        };
        let now = Instant::now();
        if now.duration_since(window) >= Duration::from_secs(1) {
            window = now;
            sent_in_window = 0;
        }
        if sent_in_window >= MAX_ANSWERS_PER_SECOND {
            continue;
        }
        sent_in_window += 1;
        let _ignored = socket.send_to(&answer, peer);
        if legacy {
            continue;
        }
        if let Some(group) = link.group {
            let repeated = last_to_group
                .as_ref()
                .is_some_and(|(last, at)| *last == answer && now.duration_since(*at) < GROUP_QUIET);
            if !repeated {
                let _ignored = socket.send_to(&answer, group);
                last_to_group = Some((answer, now));
            }
        }
    }
    if let Some(group) = link.group {
        if let Some(address) = (link.address)(group) {
            let _ignored = socket.send_to(&names.announcement(address, true), group);
        }
    }
}

#[cfg(test)]
#[path = "discovery_tests.rs"]
mod tests;
