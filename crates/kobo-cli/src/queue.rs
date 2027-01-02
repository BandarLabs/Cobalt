//! `kobo queue`: what is waiting for a reader, and getting it there.
//!
//! A book sent with `kobo send` and an article clipped with `kobo clip` wait
//! in one folder on this computer when the reader is not there to take them.
//! This is the command for that folder: it lists what waits, sends it,
//! removes what was sent by mistake, and watches for the reader so that
//! nobody has to do any of that.
//!
//! The watcher is the part that makes "send it to my Kobo" mean what it
//! says. A reader is asleep most of the day, and whoever drops a book on the
//! window in the morning opens the reader on the sofa in the evening; by
//! then the book should be on it. So while anything is waiting, the watcher
//! knocks on the door of each reader it is for, and when one answers, sends
//! it what it is owed.
//!
//! It is careful about how it looks, because it looks unasked and for as
//! long as it runs. A knock is a TCP handshake, dropped before a byte is
//! sent. A login is made only at an address that has just answered a knock,
//! and an address that turns out to be somebody else's machine is not logged
//! into again for an hour. The network is swept only when it is one the
//! reader has been seen on before. With nothing waiting it touches no
//! network at all, unless the owner chose a folder for it to send from, and
//! a page saved there has pictures to fetch.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;

use super::clip_delivery::{self as delivery, Addressed, Held, Reader, Waiting};
use super::console;
use super::readers::{SavedReader, Store};
use super::targets;

const USAGE: &str = "\
usage: kobo queue [list] [--json]
       kobo queue history [--json]
       kobo queue send [--sim | --device IP | --reader NAME]
       kobo queue remove NUMBER... | --all
       kobo queue watch [--once]
       kobo queue background on | off | status
       kobo queue folder DIR | off | status [--json]

What is waiting for your Kobo: the books, documents and files for apps that
kobo send and the apps' own push commands kept, and the articles kobo clip
kept, because the reader was asleep or away when they were sent. They wait on
this computer and nowhere else, and a file sent to a saved reader goes to that
reader and no other.

  list        What is waiting, numbered, oldest first. This is what kobo queue
              prints with nothing after it. --json prints it for a program.
  history     The last 50 transfers and failures, newest first.
  send        Send what is waiting now. The reader has to be awake and on
              Wi-Fi. With no reader named, each thing goes to the reader it
              was sent to, and an article goes to your saved reader. Files
              an app on the reader would not take are tried again only here;
              list says why they were not taken.
  remove      Take things out of the queue without sending them, by the
              numbers list gives. --all empties it.
  watch       Look for the reader every half minute and send what is waiting
              when it answers, until interrupted. --once looks one time.
  background  Keep watch running in the background from the moment you log in,
              so a book sent in the morning is on the reader by the evening
              with nothing left open: a launch agent on a Mac, a systemd user
              unit on Linux. It is set up the first time something is sent or
              Sidekick is set up. on starts it, off stops it, takes it out
              again and keeps it out, status says which. On Windows, keep kobo
              sidekick keep running instead: it watches the queue too.
  folder      Choose a folder whose new files go to your Kobo by themselves.
              Save a web page into it from any browser and it goes as an
              article, as kobo clip makes one; an EPUB goes to Books. Only
              files saved after you choose it are sent, once they have stopped
              growing. Nothing in it is moved or deleted, and folders inside
              it and other kinds of file are left alone. Web archives are
              read on a Mac. DIR is made if it is not there. off stops it,
              status says which folder it is. On a Mac, a folder of its own
              such as \"Send to Kobo\" in your home folder needs no permission;
              macOS asks once before kobo reads Desktop, Documents or
              Downloads. It is off until you choose one.

While nothing is waiting, watch uses no network, except to fetch the pictures
of a page saved in the folder you chose. While something is waiting, it
knocks on the reader's last known addresses, and looks across the local
network only where the reader has been seen before. The Cobalt window does
the same for as long as it is open.";

/// How often the watcher looks while something is waiting.
///
/// A reader woken to read a page or two is on Wi-Fi for a minute or so
/// before its radio is let go. Half a minute catches that, and is still
/// only two handshakes a minute against a quiet address.
const LOOK_EVERY: Duration = Duration::from_secs(30);

/// How often the local network is swept for a reader that has moved to a
/// new address. A sweep is two hundred and fifty handshakes, which is
/// nothing to a router once and a habit worth keeping slow.
const SWEEP_EVERY: Duration = Duration::from_secs(120);

/// How long a machine that answered a knock and was not the reader is left
/// alone. It is somebody's server or laptop, and a login attempt every half
/// minute is how a tool gets itself blocked, or noticed.
const STRANGER_FOR: Duration = Duration::from_secs(60 * 60);

/// How long a watcher's last look vouches for it. A second watcher that
/// finds a fresher look than this stands aside, so the window and the
/// background service do not both knock on the same door.
const VOUCHED_FOR: Duration = Duration::from_secs(90);

pub fn command(arguments: &[String]) -> Result<(), String> {
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h" || argument == "help")
    {
        println!("{USAGE}");
        return Ok(());
    }
    match arguments
        .split_first()
        .map(|(verb, rest)| (verb.as_str(), rest))
    {
        None => list(&[]),
        Some(("--json", _)) => list(arguments),
        Some(("list", rest)) => list(rest),
        Some(("history", rest)) => history(rest),
        Some(("send", rest)) => send(rest),
        Some(("remove", rest)) => remove(rest),
        Some(("watch", rest)) => watch(rest),
        Some(("background", rest)) => background(rest),
        Some(("folder", rest)) => super::drop_folder::command(rest),
        Some((other, _)) => Err(console::usage(format!(
            "Unknown queue command {other:?}.\n\n{USAGE}"
        ))),
    }
}

fn history(arguments: &[String]) -> Result<(), String> {
    use crate::sent_history::{self, Outcome};
    let (as_json, rest) = super::take_json(arguments);
    if !rest.is_empty() {
        return Err(console::usage(USAGE));
    }
    let entries = sent_history::recent(&delivery::queue_folder(), sent_history::HISTORY_SHOWN);
    if as_json {
        console::Console::print_json(
            "queue history",
            &json!({"history": sent_history::history_json(&entries)}),
        );
    } else if entries.is_empty() {
        println!("No recent transfers on this computer.");
    } else {
        let now = super::steps::now();
        let clean = |s: &str| s.replace(char::is_control, " ");
        for entry in entries {
            let outcome = match entry.outcome {
                Outcome::Sent => "Sent",
                Outcome::Failed => "Failed",
            };
            println!(
                "{outcome}  {}  {}",
                clean(&entry.title),
                age_words(entry.at, now)
            );
            if let Some(note) = entry.note {
                println!("  {}", clean(&note));
            }
        }
    }
    Ok(())
}

/// The saved readers, or none when the store cannot be read: a queue can
/// still be listed and emptied on a computer whose store is damaged.
fn saved() -> Store {
    Store::load(&super::readers::store_path()).unwrap_or_default()
}

/// The name of the saved reader with this serial, for a sentence.
fn name_of<'a>(store: &'a Store, serial: &str) -> Option<&'a str> {
    store
        .readers
        .iter()
        .find(|reader| reader.serial == serial)
        .map(|reader| reader.nickname.as_str())
}

/// How long ago `since` was, in the roughest words that are still true.
///
/// A queue is looked at to answer "is that still waiting from this
/// morning?", which wants "3 hours" and not a timestamp to subtract from.
pub(crate) fn age_words(since: u64, now: u64) -> String {
    let seconds = now.saturating_sub(since);
    let (count, unit) = match seconds {
        0..=89 => return "just now".to_owned(),
        90..=3_569 => ((seconds + 30) / 60, "minute"),
        3_570..=84_599 => ((seconds + 1_800) / 3_600, "hour"),
        _ => ((seconds + 43_200) / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// One waiting thing as a line of the list: what it is called, what it is,
/// and the facts that tell two like it apart.
fn line(number: usize, waiting: &Waiting, store: &Store, now: u64) -> String {
    // Files for an app are named for the app already, as "2 photos for
    // Frame", so the kind would only say "app" again.
    let mut facts = vec![
        waiting.held.word().to_owned(),
        super::books::size_words(waiting.bytes),
    ];
    if waiting.held == Held::App {
        facts.remove(0);
    }
    if let Some(site) = &waiting.site {
        facts.push(site.clone());
    }
    if let Some(serial) = &waiting.reader {
        facts.push(match name_of(store, serial) {
            Some(name) => format!("for \"{name}\""),
            None => "reader no longer saved".to_owned(),
        });
    }
    facts.push(age_words(waiting.since(), now));
    if let Some(why) = waiting
        .app
        .as_ref()
        .and_then(|send| send.refused.as_deref())
    {
        facts.push(format!("not taken: {why}"));
    }
    let shown = match waiting.held {
        Held::Article | Held::App => waiting.title.as_str(),
        Held::Book => waiting.file_name.as_str(),
    };
    format!("{number:>3}  {shown}\n       {}", facts.join(", "))
}

/// `kobo queue list`.
fn list(arguments: &[String]) -> Result<(), String> {
    let as_json = match arguments {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let queue = delivery::queue_folder();
    let waiting = delivery::waiting(&queue);
    let store = saved();
    if as_json {
        console::Console::print_json(
            "queue",
            &listing(&waiting, &store, &Agent::here(), &delivery::config_root()),
        );
        return Ok(());
    }
    if waiting.is_empty() {
        println!("Nothing is waiting for your Kobo.");
        return Ok(());
    }
    println!(
        "Waiting for your Kobo: {}.",
        delivery::waiting_words(&waiting)
    );
    let now = super::steps::now();
    for (index, entry) in waiting.iter().enumerate() {
        println!("{}", line(index + 1, entry, &store, now));
    }
    let missing = waiting
        .iter()
        .filter(|entry| missing_destination(entry, &store))
        .count();
    if missing > 0 {
        println!("{MISSING_DESTINATION}");
        if missing == waiting.len() {
            return Ok(());
        }
    }
    println!(
        "{}",
        match Agent::here().state() {
            Background::On => {
                "Background sending is on: these go when the reader is next on Wi-Fi. \
                 kobo queue send sends them now."
            }
            Background::Off => {
                "These go with kobo queue send, or by themselves once kobo queue background \
                 on has been run."
            }
            Background::Unsupported(_) => {
                "These go with kobo queue send, or by themselves while kobo queue watch is \
                 running."
            }
        }
    );
    Ok(())
}

/// What is waiting and how it will go, as data. The window draws the same
/// answer `kobo queue list --json` prints, so neither can know something
/// the other does not.
pub fn listing(
    waiting: &[Waiting],
    store: &Store,
    agent: &Agent,
    config: &Path,
) -> serde_json::Value {
    let background = agent.state();
    let seen = Seen::load(&seen_in(config));
    json!({
        "waiting": waiting
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let mut listed = json!({
                    "number": index + 1,
                    "id": entry.id,
                    "title": entry.title,
                    "file": entry.file_name,
                    "kind": entry.held.word(),
                    "bytes": entry.bytes,
                    "site": entry.site,
                    "reader": entry.reader.as_deref().and_then(|serial| name_of(store, serial)),
                    "since": entry.since(),
                });
                if missing_destination(entry, store) {
                    listed["reader_missing"] = json!(true);
                }
                // Only files for an app say which app, and why the reader
                // last would not take them, so a list of books reads as it
                // always did.
                if let Some(send) = &entry.app {
                    listed["app"] = json!(send.app);
                    if let Some(why) = &send.refused {
                        listed["refused"] = json!(why);
                    }
                }
                listed
            })
            .collect::<Vec<_>>(),
        "background": {
            "supported": !matches!(background, Background::Unsupported(_)),
            "on": background == Background::On,
            "why": match &background {
                Background::Unsupported(why) => Some(why.clone()),
                _ => None,
            },
        },
        "reached": seen.reached.map(|at| json!({ "reader": seen.reader, "at": at })),
    })
}

/// `kobo queue remove`.
fn remove(arguments: &[String]) -> Result<(), String> {
    let queue = delivery::queue_folder();
    let waiting = delivery::waiting(&queue);
    let chosen: Vec<&Waiting> = match arguments {
        [] => {
            return Err(console::usage(
                "kobo queue remove NUMBER... | --all: name what to remove by the numbers \
                 kobo queue gives",
            ))
        }
        [all] if all == "--all" => waiting.iter().collect(),
        numbers => {
            let mut chosen = Vec::new();
            for word in numbers {
                let entry = word
                    .parse::<usize>()
                    .ok()
                    .and_then(|number| number.checked_sub(1))
                    .and_then(|index| waiting.get(index))
                    .ok_or_else(|| {
                        console::usage(format!(
                            "{word} is not a number kobo queue gives. {} waiting.",
                            match waiting.len() {
                                0 => "Nothing is".to_owned(),
                                1 => "1 thing is".to_owned(),
                                several => format!("{several} things are, numbered 1 to {several}"),
                            }
                        ))
                    })?;
                if !chosen.iter().any(|kept: &&Waiting| kept.id == entry.id) {
                    chosen.push(entry);
                }
            }
            chosen
        }
    };
    if chosen.is_empty() {
        println!("Nothing is waiting for your Kobo.");
        return Ok(());
    }
    for entry in chosen {
        if delivery::remove(&queue, &entry.id)? {
            println!(
                "Removed {} from the queue. It was not sent.",
                match entry.held {
                    Held::Article | Held::App => &entry.title,
                    Held::Book => &entry.file_name,
                }
            );
        }
    }
    Ok(())
}

/// One reader the queue has something for, and what of it that reader
/// takes.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Stop {
    reader: SavedReader,
    /// Whether what was sent to no reader by name goes here too.
    unnamed: bool,
}

const MISSING_DESTINATION: &str = "Some files are waiting for a reader that is no longer saved. \
    Pair that reader again, or use kobo queue list and kobo queue remove NUMBER to cancel a send.";

fn missing_destination(entry: &Waiting, store: &Store) -> bool {
    entry
        .reader
        .as_deref()
        .is_some_and(|serial| name_of(store, serial).is_none())
}

fn all_destinations_missing(waiting: &[Waiting], store: &Store) -> bool {
    !waiting.is_empty()
        && waiting
            .iter()
            .all(|entry| missing_destination(entry, store))
}

/// Only unaddressed items go to the default reader. Delivery still checks
/// the original serial after a reader is forgotten, so visiting the default
/// for those files would wake it without ever emptying the queue.
fn stops(waiting: &[Waiting], store: &Store, default: Option<&str>) -> Vec<Stop> {
    let mut stops: Vec<Stop> = Vec::new();
    for entry in waiting {
        let reader = match &entry.reader {
            Some(serial) => store.readers.iter().find(|reader| reader.serial == *serial),
            None => default.and_then(|name| store.find(name)),
        };
        let Some(reader) = reader else { continue };
        let unnamed = entry.reader.is_none();
        match stops
            .iter_mut()
            .find(|stop| stop.reader.serial == reader.serial)
        {
            Some(stop) => stop.unnamed |= unnamed,
            None => stops.push(Stop {
                reader: reader.clone(),
                unnamed,
            }),
        }
    }
    stops
}

/// The saved reader a command with no target acts on, by name.
fn default_name() -> Option<String> {
    match targets::configured_default()? {
        targets::DefaultReader::Nickname(name) => Some(name),
        // An address in KOBO_READER is somebody driving by hand. It names
        // no saved reader for the queue to go to by itself.
        targets::DefaultReader::Address(_) => None,
    }
}

/// What a sync says when it is done, in the lines `kobo queue send` prints
/// and the watcher logs.
fn said_of(report: &delivery::Report, reader: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if !report.delivered.is_empty() {
        lines.push(format!("Landed on {reader}: {}.", report.landed_words()));
        lines.extend(report.delivered.iter().map(|title| format!("  {title}")));
    }
    lines
}

/// `kobo queue send`.
fn send(arguments: &[String]) -> Result<(), String> {
    let (target, rest) = targets::TargetArgs::parse(arguments)?;
    if !rest.is_empty() {
        return Err(USAGE.to_owned());
    }
    let queue = delivery::queue_folder();
    let waiting = delivery::waiting(&queue);
    if waiting.is_empty() {
        println!("Nothing is waiting for your Kobo.");
        return Ok(());
    }
    let mut store = saved();
    // A reader named on the line takes everything that is not another
    // reader's, exactly as kobo clip sync has always sent the queue to
    // whichever reader it was told to.
    let visits: Vec<(Reader, String, Option<String>, bool)> = if target.is_empty() {
        let found = stops(&waiting, &store, default_name().as_deref());
        if all_destinations_missing(&waiting, &store) {
            return Err(MISSING_DESTINATION.to_owned());
        }
        if found.is_empty() {
            return Err(targets::missing_reader(
                &store
                    .readers
                    .iter()
                    .map(|reader| reader.nickname.as_str())
                    .collect::<Vec<_>>(),
            ));
        }
        let mut visits = Vec::new();
        for stop in found {
            let label = format!("\"{}\"", stop.reader.nickname);
            match targets::resolve_nickname(&stop.reader.nickname) {
                Ok(address) => visits.push((
                    Reader::Device(address),
                    label,
                    Some(stop.reader.serial),
                    stop.unnamed,
                )),
                Err(error) => eprintln!("{}", console::display(&error)),
            }
        }
        visits
    } else {
        match target.resolve()? {
            targets::Target::Simulator => {
                vec![(Reader::Simulator, "the simulator".to_owned(), None, true)]
            }
            targets::Target::Address(host) => {
                if !super::valid_device_host(&host) {
                    return Err(format!("{host:?} is not an address this can reach"));
                }
                let serial = targets::probe_serial(&host);
                vec![(
                    Reader::Device(host.clone()),
                    format!("the reader at {host}"),
                    serial,
                    true,
                )]
            }
            targets::Target::Nickname(name) => {
                let address = targets::resolve_nickname(&name)?;
                store = saved();
                let serial = store.find(&name).map(|reader| reader.serial.clone());
                vec![(Reader::Device(address), format!("\"{name}\""), serial, true)]
            }
        }
    };
    let mut problem = None;
    let mut unconfirmed = false;
    for (reader, label, serial, unnamed) in visits {
        let report = delivery::sync_for(
            &queue,
            &reader,
            delivery::patience_for_all(&delivery::waiting(&queue)),
            Addressed {
                serial: serial.as_deref(),
                unnamed,
                again: true,
            },
        );
        if let Some(detail) = report
            .detail
            .as_deref()
            .filter(|_| console::Console::details_wanted())
        {
            eprintln!("details: {detail}");
        }
        for line in said_of(&report, &label) {
            println!("{line}");
        }
        if report.problem.is_some() {
            problem.clone_from(&report.problem);
        }
        unconfirmed |= report.unconfirmed > 0;
    }
    let left = delivery::waiting(&queue);
    if left.is_empty() {
        return Ok(());
    }
    Err(still_waiting(&left, &store, problem, unconfirmed))
}

/// What `kobo queue send` says when something is still waiting.
///
/// A reader that answered but could not be asked which it is did not fall
/// asleep, and saying it did would send the owner off to wake it.
fn still_waiting(
    left: &[Waiting],
    store: &Store,
    problem: Option<String>,
    unconfirmed: bool,
) -> String {
    let fallback = if all_destinations_missing(left, store) {
        MISSING_DESTINATION
    } else if unconfirmed {
        delivery::UNCONFIRMED
    } else {
        delivery::AWAY
    };
    format!(
        "Still waiting for your Kobo: {}. {}",
        delivery::waiting_words(left),
        problem.unwrap_or_else(|| fallback.to_owned())
    )
}

/// How the watcher reaches the network, so that what it does with the
/// answers can be held to examples without one.
pub(crate) struct Net<'a> {
    /// Whether `host` accepts a connection on the SSH port.
    pub knock: &'a dyn Fn(&str) -> bool,
    /// The serial of the Kobo at `host`, which is a login.
    pub serial: &'a dyn Fn(&str) -> Option<String>,
    /// The first three octets of the network this computer is on.
    pub subnet: &'a dyn Fn() -> Option<String>,
    /// Every address on that network that accepts a connection.
    pub sweep: &'a dyn Fn(&str) -> Vec<String>,
}

/// What the watcher remembers between looks.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    /// Machines that answered and were not the reader being looked for,
    /// the serial each gave when it was a Kobo, and when.
    ///
    /// What a machine said is kept, and not only that it was a stranger,
    /// because one look goes after every reader with something waiting. A
    /// Kobo met while looking for another is the one the next search is for,
    /// and taking it for a stranger to all of them left a sleeping reader
    /// keeping the awake one's books from it.
    strangers: HashMap<String, (Option<String>, Instant)>,
    swept: Option<Instant>,
}

impl Memory {
    /// Whether `address` answered lately as something other than the reader
    /// with `serial`.
    fn is_stranger(&self, address: &str, serial: &str, now: Instant) -> bool {
        self.strangers.get(address).is_some_and(|(said, met)| {
            now.duration_since(*met) < STRANGER_FOR && said.as_deref() != Some(serial)
        })
    }

    /// The addresses that answered lately as the reader with `serial` while
    /// another reader was looked for, in address order.
    fn met_as(&self, serial: &str, now: Instant) -> Vec<String> {
        let mut met: Vec<String> = self
            .strangers
            .iter()
            .filter(|(_, (said, met))| {
                now.duration_since(*met) < STRANGER_FOR && said.as_deref() == Some(serial)
            })
            .map(|(address, _)| address.clone())
            .collect();
        met.sort();
        met
    }
}

/// The address `reader` is answering at now, if it is answering.
///
/// The addresses it was last seen at are knocked on first, and only one
/// that answers is asked who it is. When none is the reader and this is a
/// network the reader has been on, the network is swept, no more often than
/// [`SWEEP_EVERY`], and the same two steps are taken at whatever answers
/// there. Nothing is ever taken for the reader on its address alone: an
/// address is a lease, and a book for one reader delivered to the Kobo that
/// inherited its address is a mistake nobody would find.
///
/// Between the two, an address that said it was this reader while another
/// was looked for is asked again, so a reader met on another's old address
/// is found in the same look without waiting for the next sweep.
pub(crate) fn find(
    reader: &SavedReader,
    memory: &mut Memory,
    net: &Net<'_>,
    now: Instant,
) -> Option<String> {
    let is_reader = |address: &str, memory: &mut Memory| {
        if memory.is_stranger(address, &reader.serial, now) || !(net.knock)(address) {
            return false;
        }
        let said = (net.serial)(address);
        if said.as_deref() == Some(reader.serial.as_str()) {
            return true;
        }
        memory.strangers.insert(address.to_owned(), (said, now));
        false
    };
    for address in &reader.addresses {
        if is_reader(address, memory) {
            return Some(address.clone());
        }
    }
    for address in memory.met_as(&reader.serial, now) {
        if !reader.addresses.contains(&address) && is_reader(&address, memory) {
            return Some(address);
        }
    }
    let subnet = (net.subnet)()?;
    if !reader.seen_on(&subnet)
        || memory
            .swept
            .is_some_and(|swept| now.duration_since(swept) < SWEEP_EVERY)
    {
        return None;
    }
    memory.swept = Some(now);
    (net.sweep)(&subnet)
        .into_iter()
        .filter(|address| !reader.addresses.contains(address))
        .find(|address| is_reader(address, memory))
}

/// `reader` with its tailnet route, when it has a usable one, tried first:
/// a reader away from home answers there and nowhere else, and at home the
/// route reaches it as well as the LAN does.
fn with_tunnel(reader: &SavedReader, tunnel: Option<String>) -> SavedReader {
    let mut routes = reader.clone();
    if let Some(address) = tunnel {
        routes.addresses.retain(|known| *known != address);
        routes.addresses.insert(0, address);
    }
    routes
}

/// The real network.
fn find_here(reader: &SavedReader, memory: &mut Memory) -> Option<String> {
    let routes = with_tunnel(reader, reader.tunnel());
    find(
        &routes,
        memory,
        &Net {
            knock: &|host| super::connect::knock(host, super::connect::PROBE_TIMEOUT),
            serial: &targets::probe_serial,
            subnet: &super::connect::local_subnet,
            sweep: &|subnet| {
                super::connect::sweep(subnet, super::connect::PROBE_TIMEOUT)
                    .iter()
                    .map(ToString::to_string)
                    .collect()
            },
        },
        Instant::now(),
    )
}

/// Where the watcher writes down that it is looking and when it last
/// reached a reader.
fn seen_path() -> PathBuf {
    seen_in(&delivery::config_root())
}

/// The same file, under whichever folder the companion keeps its state in.
fn seen_in(config: &Path) -> PathBuf {
    config.join("clip").join("watch")
}

/// The watcher's few facts, kept in a file so that a second watcher can see
/// the first and a window can say when the reader was last reached.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Seen {
    /// The process that is watching.
    pid: Option<u32>,
    /// When it last looked, in seconds since 1970.
    looked: Option<u64>,
    /// When a reader last took something from the queue.
    pub reached: Option<u64>,
    /// The name of that reader.
    pub reader: Option<String>,
}

impl Seen {
    pub(crate) fn parse(text: &str) -> Self {
        let mut seen = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "pid" => seen.pid = value.parse().ok(),
                "looked" => seen.looked = value.parse().ok(),
                "reached" => seen.reached = value.parse().ok(),
                "reader" if !value.is_empty() => seen.reader = Some(value.to_owned()),
                _ => {}
            }
        }
        seen
    }

    pub(crate) fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn render(&self) -> String {
        let mut text = String::new();
        if let Some(pid) = self.pid {
            let _ = writeln!(text, "pid = {pid}");
        }
        if let Some(looked) = self.looked {
            let _ = writeln!(text, "looked = {looked}");
        }
        if let Some(reached) = self.reached {
            let _ = writeln!(text, "reached = {reached}");
        }
        if let Some(reader) = &self.reader {
            let _ = writeln!(text, "reader = {reader}");
        }
        text
    }

    /// Written under another name and moved, so a window reading it never
    /// finds half of one.
    fn save(&self, path: &Path) {
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let partial = path.with_extension("writing");
        if fs::write(&partial, self.render()).is_ok() {
            let _ = fs::rename(&partial, path);
        }
    }

    /// Whether some other process looked recently enough to be taken as
    /// still watching.
    pub(crate) fn another_is_watching(&self, me: u32, now: u64) -> bool {
        self.pid.is_some_and(|pid| pid != me)
            && self
                .looked
                .is_some_and(|looked| now.saturating_sub(looked) < VOUCHED_FOR.as_secs())
    }
}

/// One look: every reader the queue has something for is looked for, and
/// sent what it is owed if it answers. Returns what there is to say.
fn look(queue: &Path, memory: &mut Memory, seen: &mut Seen) -> Vec<String> {
    // Files an app's reader refused wait for the owner to send them again
    // with kobo queue send, so they are no reason to go looking.
    let waiting: Vec<Waiting> = delivery::waiting(queue)
        .into_iter()
        .filter(|entry| !entry.was_refused())
        .collect();
    if waiting.is_empty() {
        return Vec::new();
    }
    let path = super::readers::store_path();
    let mut store = Store::load(&path).unwrap_or_default();
    let mut said = Vec::new();
    for stop in stops(&waiting, &store, default_name().as_deref()) {
        let Some(address) = find_here(&stop.reader, memory) else {
            continue;
        };
        // An address the reader has moved to is worth keeping: the next
        // look, and the next command, find it at the first knock.
        if !stop.reader.addresses.contains(&address) {
            store.remember(&stop.reader.serial, &address, None);
            super::readers::keep_address(&path, &stop.reader.serial, &address);
        }
        let report = delivery::sync_for(
            queue,
            &Reader::Device(address),
            delivery::patience_for_all(&delivery::waiting(queue)),
            Addressed {
                serial: Some(&stop.reader.serial),
                unnamed: stop.unnamed,
                again: false,
            },
        );
        if !report.delivered.is_empty() || !report.already.is_empty() {
            seen.reached = Some(super::steps::now());
            seen.reader = Some(stop.reader.nickname.clone());
        }
        said.extend(said_of(&report, &format!("\"{}\"", stop.reader.nickname)));
        // A reader that went back to sleep half way is the ordinary end of
        // a look and is tried again at the next one. A refusal is worth a
        // line, because it will be refused again until somebody acts.
        if let (Some(problem), Some(detail)) = (&report.problem, &report.detail) {
            if problem != delivery::AWAY {
                said.push(format!("{problem} {detail}"));
            }
        }
    }
    said
}

/// How a watch ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Watched {
    /// It was told to stop, or it looked once as asked.
    Stopped,
    /// A newer kobo was installed and selected while it ran, and it stood
    /// down so that the newer one sends.
    Superseded,
}

/// Watches until told to stop, looking every [`LOOK_EVERY`].
///
/// `stopped` is asked between looks. A watcher that finds another already
/// at work stands aside for as long as that one keeps looking, and takes
/// over when it stops, so closing the window hands the watch to the
/// background service and the other way about with nothing to arrange.
pub fn watch_until(stopped: impl FnMut() -> bool, say: impl FnMut(&str), once: bool) -> Watched {
    watch_in(
        &delivery::queue_folder(),
        &seen_path(),
        superseded,
        stopped,
        say,
        once,
    )
}

/// Whether this process is an installed kobo that an update has replaced.
///
/// An update selects a new release and leaves running whatever was already
/// running. A window still open runs the kobo it came with, and so does a
/// background service started from a release's own folder. Both went on
/// watching the queue and taking its claim, and sent what a newer kobo had
/// kept the way the older one knew how. A kobo that was not installed by the
/// installer, such as one built from source, is never replaced this way.
fn superseded() -> bool {
    crate::installed_host().is_some_and(|host| !host.running)
}

/// The watch itself, on `queue`, writing down that it looks at `seen`, and
/// asking `superseded` before each look whether a newer kobo has taken over.
fn watch_in(
    queue: &Path,
    seen: &Path,
    mut superseded: impl FnMut() -> bool,
    mut stopped: impl FnMut() -> bool,
    mut say: impl FnMut(&str),
    once: bool,
) -> Watched {
    let me = std::process::id();
    let mut memory = Memory::default();
    loop {
        let mut facts = Seen::load(seen);
        if superseded() {
            // Let go of the watch at once, so a newer watcher does not wait
            // out the time this one's last look still vouches for.
            if facts.pid == Some(me) {
                facts.pid = None;
                facts.looked = None;
                facts.save(seen);
            }
            return Watched::Superseded;
        }
        if facts.another_is_watching(me, super::steps::now()) {
            if once {
                say("Another kobo queue watch is already looking for the reader.");
                return Watched::Stopped;
            }
        } else {
            // Claimed before the look, which can take as long as the books
            // it sends, so a watcher started meanwhile sees this one.
            facts.pid = Some(me);
            facts.looked = Some(super::steps::now());
            facts.save(seen);
            // The owner's chosen folder first, so a page saved a moment ago
            // is waiting by the time the reader is looked for.
            if let Some(state) = seen.parent() {
                for line in super::drop_folder::look(state, queue) {
                    say(&line);
                }
            }
            for line in look(queue, &mut memory, &mut facts) {
                say(&line);
            }
            facts.looked = Some(super::steps::now());
            facts.save(seen);
        }
        if once {
            return Watched::Stopped;
        }
        // Slept a second at a time, so that being told to stop is answered
        // now and not at the end of half a minute.
        let woken = Instant::now() + LOOK_EVERY;
        while Instant::now() < woken {
            if stopped() {
                return Watched::Stopped;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// `kobo queue watch`.
///
/// Ends with an error when a newer kobo has been selected. The background
/// service runs this through the installer's launcher, and the system starts
/// a service that failed again, so the watch comes back on the new release.
fn watch(arguments: &[String]) -> Result<(), String> {
    let once = match arguments {
        [] => false,
        [flag] if flag == "--once" => true,
        _ => return Err(USAGE.to_owned()),
    };
    if !once {
        eprintln!(
            "Watching for your Kobo. What is waiting goes when it is next on Wi-Fi. Press \
             Control-C to stop."
        );
    }
    match watch_until(|| false, |line| println!("{line}"), once) {
        Watched::Stopped => Ok(()),
        Watched::Superseded => Err(
            "A newer kobo has been installed, so this one stopped watching. Run kobo queue \
             watch again to watch with the new one."
                .to_owned(),
        ),
    }
}

/// Whether what is waiting is sent with nothing left open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Background {
    On,
    Off,
    /// This system has no way this program knows of, and what to do
    /// instead.
    Unsupported(String),
}

/// One program the system keeps running from login, and how it is named
/// and spoken of.
///
/// The queue watcher, Sidekick keeper and optional web companion
/// use the same launch agent or user unit with different arguments.
#[derive(Debug, Eq, PartialEq)]
pub struct Service {
    /// The name the service goes by, to launchd.
    pub label: &'static str,
    /// The systemd user unit's file name.
    unit: &'static str,
    /// What `kobo` is run with.
    arguments: &'static [&'static str],
    /// The unit's description.
    description: &'static str,
    /// The variable that moves this service's state folder, carried into
    /// the service when it is set.
    config_variable: &'static str,
    /// Where its own words go, under the companion's state folder.
    log: &'static str,
    /// The mark the owner's `off` leaves, under the same folder, so the
    /// service is never set up again by default once it was turned off.
    off_mark: &'static str,
    /// What the service is called in a sentence.
    name: &'static str,
    /// What to run on a system with no service of its own.
    instead: &'static str,
}

/// The send queue's watcher.
pub const QUEUE: Service = Service {
    label: "io.github.bandarlabs.cobalt.queue",
    unit: "cobalt-queue.service",
    arguments: &["queue", "watch"],
    description: "Send what is waiting to a Kobo when it is next on Wi-Fi",
    config_variable: "KOBO_CONFIG_DIR",
    log: "clip/watch.log",
    off_mark: "clip/background-off",
    name: "background sending",
    instead: "keep kobo sidekick keep, or kobo queue watch, running, or leave the Cobalt \
              window open",
};

/// The web companion runs once at login and can be stopped independently.
pub const WEB: Service = Service {
    label: "io.github.bandarlabs.cobalt.web",
    unit: "cobalt-web.service",
    arguments: &["daemon", "--serve"],
    description: "Cobalt browser companion",
    config_variable: "KOBO_CONFIG_DIR",
    log: "web/service.log",
    off_mark: "web/background-off",
    name: "the browser companion",
    instead: "run kobo daemon start",
};

/// The Sidekick keeper: the helper Browse, Sync and Deck reach kept
/// running and the reader kept paired. The queue has its own service.
pub const SIDEKICK: Service = Service {
    label: "io.github.bandarlabs.cobalt.sidekick",
    unit: "cobalt-sidekick.service",
    arguments: &["sidekick", "keep"],
    description: "Keep the Sidekick helper running and the Kobo paired with this computer",
    config_variable: "KOBO_SIDEKICK_CONFIG_DIR",
    log: "sidekick/keep.log",
    off_mark: "sidekick/background-off",
    name: "the Sidekick keeper",
    instead: "keep kobo sidekick keep running, or leave the Cobalt window open",
};

/// What follows the screen for Mirror, where that is not the Mac app's work.
/// Windows has no service of this kind, and starts it another way.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const MIRROR: Service = Service {
    label: "io.github.bandarlabs.cobalt.mirror",
    unit: "cobalt-mirror.service",
    arguments: &["mirror", "watch"],
    description: "Show what is open on this computer in Mirror on a Kobo",
    config_variable: "KOBO_CONFIG_DIR",
    log: "mirror/watch.log",
    off_mark: "mirror/background-off",
    name: "Mirror",
    instead: "keep kobo mirror watch running",
};

/// The name the queue's service goes by, to the system that runs it.
#[cfg(test)]
const LABEL: &str = QUEUE.label;

/// The service that keeps `kobo queue watch`, or another [`Service`],
/// running from login: a launch agent on a Mac, a user unit under systemd.
///
/// Both are the system's own way of doing exactly this, which is why there
/// is no process here that puts itself in the background and writes down
/// its number. The system starts the watcher at login, starts it again if
/// it dies, and stops it when asked, and it says truthfully whether it is
/// running.
pub struct Agent {
    /// Which service this is.
    service: &'static Service,
    /// The owner's home folder, where both systems keep such services.
    home: PathBuf,
    /// The program the service runs: this one.
    program: PathBuf,
    /// Where the companion keeps its state, when it is not the usual place,
    /// so the service watches the queue this command writes to.
    config: Option<PathBuf>,
    kind: Kind,
    /// Runs a system command and says whether it succeeded.
    run: Runs,
}

/// How a system command is run: its name and arguments in, whether it
/// succeeded out. The real one starts the program; a test's records what it
/// was asked and answers as the test needs.
type Runs = Box<dyn Fn(&str, &[&str]) -> bool + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Launchd,
    Systemd,
    None,
}

impl Agent {
    /// The queue's service on this computer.
    #[must_use]
    pub fn here() -> Self {
        Self::here_for(&QUEUE)
    }

    /// `service` on this computer.
    #[must_use]
    pub fn here_for(service: &'static Service) -> Self {
        Self {
            service,
            home: kobo_abi::home_directory().unwrap_or_default(),
            program: lasting_program(std::env::current_exe().and_then(fs::canonicalize)),
            config: std::env::var_os(service.config_variable).map(PathBuf::from),
            kind: if cfg!(target_os = "macos") {
                Kind::Launchd
            } else if cfg!(target_os = "linux") {
                Kind::Systemd
            } else {
                Kind::None
            },
            run: Box::new(|program, arguments| {
                Command::new(program)
                    .args(arguments)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            }),
        }
    }

    /// A service for a test of what asks for one: it lives under `home`,
    /// every system command it runs succeeds, and nothing is started.
    #[cfg(test)]
    pub(crate) fn pretend(home: &Path) -> Self {
        Self::pretend_for(&QUEUE, home)
    }

    /// [`Agent::pretend`] for `service`.
    #[cfg(test)]
    pub(crate) fn pretend_for(service: &'static Service, home: &Path) -> Self {
        Self {
            service,
            home: home.to_path_buf(),
            program: PathBuf::from("/usr/local/bin/kobo"),
            config: None,
            kind: Kind::Launchd,
            run: Box::new(|_, _| true),
        }
    }

    /// The file that describes the service to the system.
    fn file(&self) -> Option<PathBuf> {
        match self.kind {
            Kind::Launchd => Some(
                self.home
                    .join("Library")
                    .join("LaunchAgents")
                    .join(format!("{}.plist", self.service.label)),
            ),
            Kind::Systemd => Some(
                self.home
                    .join(".config")
                    .join("systemd")
                    .join("user")
                    .join(self.service.unit),
            ),
            Kind::None => None,
        }
    }

    /// Where the service's own words go. Only arrivals and refusals are
    /// said, so the file grows by a few lines on a day something was sent.
    fn log(&self) -> PathBuf {
        self.state_root().join(self.service.log)
    }

    fn state_root(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(|| self.home.join(".config").join("kobo"))
    }

    /// Whether the owner turned the service off, which no default undoes.
    #[must_use]
    pub fn turned_off(&self) -> bool {
        self.state_root().join(self.service.off_mark).is_file()
    }

    /// Sets the service up the first time what it serves is set up, unless
    /// the owner turned it off. Returns what it now is when it was set up.
    ///
    /// On by default because the owners this is for do not know there is a
    /// service to turn on, and a reader that only gets its books or its
    /// pages while a window is open looks broken to them. A service already
    /// on is left as it is, so this never restarts one.
    ///
    /// # Errors
    ///
    /// As [`Agent::set`] when the system refuses it.
    pub fn on_by_default(&self) -> Result<Option<Background>, String> {
        if self.turned_off() || self.state() != Background::Off {
            return Ok(None);
        }
        self.set(true).map(Some)
    }

    /// The launch agent, as the property list launchd reads.
    ///
    /// Kept alive and started at login, as a background process, which is
    /// the class the system gives the least of everything to. The path is
    /// set because a launch agent starts with almost none, and the watcher
    /// runs `ssh`.
    fn plist(&self) -> String {
        let mut environment = format!(
            "\t\t<key>PATH</key>\n\t\t<string>{}</string>\n",
            "/usr/bin:/bin:/usr/sbin:/sbin"
        );
        if let Some(config) = &self.config {
            let _ = write!(
                environment,
                "\t\t<key>{}</key>\n\t\t<string>{}</string>\n",
                self.service.config_variable,
                xml(&config.display().to_string())
            );
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\t<string>{label}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\t\t<string>{program}</string>\n{arguments}\t</array>\n\
             \t<key>EnvironmentVariables</key>\n\t<dict>\n{environment}\t</dict>\n\
             \t<key>RunAtLoad</key>\n\t<true/>\n\
             \t<key>KeepAlive</key>\n\t<{keep_alive}/>\n\
             \t<key>ProcessType</key>\n\t<string>Background</string>\n\
             \t<key>StandardOutPath</key>\n\t<string>{log}</string>\n\
             \t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n\
             </dict>\n\
             </plist>\n",
            keep_alive = self.service != &WEB,
            label = self.service.label,
            program = xml(&self.program.display().to_string()),
            arguments = self
                .service
                .arguments
                .iter()
                .fold(String::new(), |mut list, argument| {
                    let _ = writeln!(list, "\t\t<string>{argument}</string>");
                    list
                }),
            log = xml(&self.log().display().to_string()),
        )
    }

    /// The same service as a systemd user unit.
    fn unit(&self) -> String {
        let environment = self.config.as_ref().map_or_else(String::new, |config| {
            format!(
                "Environment=\"{}={}\"\n",
                self.service.config_variable,
                config.display()
            )
        });
        format!(
            "[Unit]\n\
             Description={}\n\
             After=network-online.target\n\
             \n\
             [Service]\n\
             ExecStart=\"{}\" {}\n\
             {environment}\
             Restart=on-failure\n\
             RestartSec=30\n\
             \n\
             [Install]\n\
             WantedBy=default.target\n",
            self.service.description,
            self.program.display(),
            self.service.arguments.join(" ")
        )
    }

    /// The launchd domain this person's agents live in.
    fn domain() -> String {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|uid| !uid.is_empty() && uid.bytes().all(|byte| byte.is_ascii_digit()))
            .unwrap_or_else(|| "501".to_owned());
        format!("gui/{uid}")
    }

    /// Whether the service is set up. The file is the answer: it is what
    /// starts the watcher at the next login whatever is running now.
    #[must_use]
    pub fn state(&self) -> Background {
        match self.file() {
            Some(file) if file.is_file() => Background::On,
            Some(_) => Background::Off,
            None => Background::Unsupported(format!(
                "{} is set up on a Mac and on Linux with systemd. Here, {}.",
                capitalised(self.service.name),
                self.service.instead
            )),
        }
    }

    /// Registers a service that is on, and runs a release folder's own kobo,
    /// again with the program this one would register, and says whether it
    /// did.
    ///
    /// `kobo update` runs this with the new release, through `kobo clip
    /// refresh`. A service set up before services ran the installer's
    /// launcher names the release that set it up, and the system went on
    /// starting that release after every update. Registered again, it is
    /// stopped and started on the release now selected. A service that is
    /// off stays off, one that already runs this program is not touched, and
    /// one that runs a kobo from somewhere else, such as a copy built from
    /// source, is the owner's choice and is left as it is. The folder the
    /// service watches is kept, whatever folder the update was run with.
    ///
    /// # Errors
    ///
    /// When the service file cannot be written, or the system will not start
    /// the service again. The file is then taken away, as turning it on takes
    /// it away, so the owner is not told it is on when it is not.
    pub fn refresh(&mut self) -> Result<bool, String> {
        let Some(text) = self.file().and_then(|file| fs::read_to_string(file).ok()) else {
            return Ok(false);
        };
        let Some((program, config)) = self.registered(&text) else {
            return Ok(false);
        };
        if program == self.program || !self.is_release_beside_launcher(&program) {
            return Ok(false);
        }
        self.config = config;
        self.set(true)?;
        // Enabling a unit that is already running leaves the old release
        // running, so it is restarted to start the new one.
        if self.kind == Kind::Systemd {
            (self.run)("systemctl", &["--user", "restart", self.service.unit]);
        }
        Ok(true)
    }

    /// The program a written service runs, and the folder it was told to
    /// keep its state in, when it names one.
    fn registered(&self, text: &str) -> Option<(PathBuf, Option<PathBuf>)> {
        let between = |text: &str, after: &str, open: &str, close: &str| {
            let rest = &text[text.find(after)? + after.len()..];
            let rest = &rest[rest.find(open)? + open.len()..];
            Some(rest[..rest.find(close)?].to_owned())
        };
        match self.kind {
            Kind::Launchd => {
                let tag = |key: &str| {
                    between(text, key, "<string>", "</string>").map(|found| unxml(&found))
                };
                Some((
                    PathBuf::from(tag("<key>ProgramArguments</key>")?),
                    tag(&format!("<key>{}</key>", self.service.config_variable)).map(PathBuf::from),
                ))
            }
            Kind::Systemd => Some((
                PathBuf::from(between(
                    text,
                    "ExecStart=",
                    "\"",
                    &format!("\" {}", self.service.arguments.join(" ")),
                )?),
                between(
                    text,
                    &format!("Environment=\"{}=", self.service.config_variable),
                    "",
                    "\"\n",
                )
                .map(PathBuf::from),
            )),
            Kind::None => None,
        }
    }

    /// Whether `program` is a release's own kobo in the installation whose
    /// launcher this service would now run: `hosts/<release>/kobo` beside
    /// the `launcher` folder.
    fn is_release_beside_launcher(&self, program: &Path) -> bool {
        let launcher = self.program.parent();
        let hosts = program.parent().and_then(Path::parent);
        launcher.is_some_and(|folder| folder.ends_with("launcher"))
            && hosts.is_some_and(|folder| folder.ends_with("hosts"))
            && launcher.and_then(Path::parent) == hosts.and_then(Path::parent)
    }

    /// Whether the watcher is running now, as the system tells it.
    pub(crate) fn running(&self) -> bool {
        match self.kind {
            Kind::Launchd => (self.run)(
                "launchctl",
                &[
                    "print",
                    &format!("{}/{}", Self::domain(), self.service.label),
                ],
            ),
            Kind::Systemd => (self.run)(
                "systemctl",
                &["--user", "--quiet", "is-active", self.service.unit],
            ),
            Kind::None => false,
        }
    }

    /// Schedule the web service for the next login. Do not unload a
    /// live process here: it may be writing to a reader.
    pub(crate) fn web_at_login(&self, on: bool) -> Result<(), String> {
        let file = self.file().ok_or("This system has no login service.")?;
        if self.kind == Kind::Launchd {
            if on {
                if let Some(parent) = self.log().parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                return write_service(&file, &self.plist());
            }
            return take_away(&file);
        }
        if on {
            for path in std::iter::once(&self.program).chain(self.config.iter()) {
                if path
                    .to_string_lossy()
                    .contains(['"', '\\', '\n', '\r', '%', '$'])
                {
                    return Err("This path cannot be used in a systemd service.".into());
                }
            }
            write_service(&file, &self.unit())?;
        } else if !file.exists() {
            return Ok(());
        }
        let verb = if on { "enable" } else { "disable" };
        if !(self.run)("systemctl", &["--user", verb, self.service.unit]) {
            if on {
                take_away(&file)?;
            }
            return Err(format!("systemd could not {verb} Cobalt at login."));
        }
        if !on {
            take_away(&file)?;
        }
        (self.run)("systemctl", &["--user", "daemon-reload"]);
        Ok(())
    }

    /// Turns the service on or off, and returns what it now is.
    ///
    /// Turning it on when it is on starts it afresh with the file written
    /// again, which is what somebody does after moving the kobo command and
    /// is how the service learns where it went.
    pub fn set(&self, on: bool) -> Result<Background, String> {
        let Some(file) = self.file() else {
            return Ok(self.state());
        };
        // Every caller of this is the owner choosing, or a service that was
        // on being set up again, so off is remembered and on forgets it.
        let mark = self.state_root().join(self.service.off_mark);
        if on {
            take_away(&mark)?;
        } else {
            write_service(&mark, "turned off by the owner\n")?;
        }
        let shown = file.display();
        let label = self.service.label;
        let unit = self.service.unit;
        let (name, instead) = (self.service.name, self.service.instead);
        match (self.kind, on) {
            (Kind::Launchd, true) => {
                let domain = Self::domain();
                // launchd opens the log and does not make the folder it is in.
                if let Some(folder) = self.log().parent() {
                    let _ = fs::create_dir_all(folder);
                }
                write_service(&file, &self.plist())?;
                // Out first, so that a service already loaded takes the new
                // file. That fails when none was loaded, which is fine.
                (self.run)("launchctl", &["bootout", &format!("{domain}/{label}")]);
                if !(self.run)("launchctl", &["bootstrap", &domain, &shown.to_string()]) {
                    let _ = fs::remove_file(&file);
                    return Err(format!(
                        "The system would not start {name} (launchctl bootstrap failed). \
                         Instead, {instead}."
                    ));
                }
            }
            (Kind::Launchd, false) => {
                (self.run)(
                    "launchctl",
                    &["bootout", &format!("{}/{label}", Self::domain())],
                );
                take_away(&file)?;
            }
            (Kind::Systemd, true) => {
                write_service(&file, &self.unit())?;
                (self.run)("systemctl", &["--user", "daemon-reload"]);
                if !(self.run)("systemctl", &["--user", "enable", "--now", unit]) {
                    let _ = fs::remove_file(&file);
                    return Err(format!(
                        "systemd would not start {name} (systemctl --user enable failed). \
                         Instead, {instead}."
                    ));
                }
            }
            (Kind::Systemd, false) => {
                (self.run)("systemctl", &["--user", "disable", "--now", unit]);
                take_away(&file)?;
                (self.run)("systemctl", &["--user", "daemon-reload"]);
            }
            (Kind::None, _) => {}
        }
        Ok(self.state())
    }
}

/// The program the service runs: the installer's launcher when this kobo
/// is an installed release, else this program.
///
/// A release's own folder holds the kobo of that release for good. A
/// service registered with it ran that release after every update, and
/// nothing started it again, so it went on sending as the old kobo knew how
/// while the newer one was the one the owner had. The launcher starts
/// whichever release is selected each time the service starts.
fn lasting_program(exe: std::io::Result<PathBuf>) -> PathBuf {
    exe.map_or_else(
        |_| PathBuf::from("kobo"),
        |exe| crate::clip_install::lasting_command(&exe),
    )
}

/// Writes the file that describes the service, making its folder first: a
/// Mac that has never had a launch agent has no folder for one.
fn write_service(file: &Path, text: &str) -> Result<(), String> {
    file.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(file, text))
        .map_err(|error| format!("could not write {}: {error}", file.display()))
}

fn take_away(file: &Path) -> Result<(), String> {
    match fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not remove {}: {error}", file.display())),
    }
}

/// `text` with its first letter made a capital, to begin a sentence.
fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// `text` as it is written inside a property list's string.
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A property list's string as the text it stands for.
fn unxml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Sets up background sending the first time something is sent, or
/// Sidekick is set up, unless the owner turned it off. Says whether it was
/// set up now.
///
/// What waits for the reader used to go only while a window was open or
/// after somebody ran `kobo queue background on`, which the owners this is
/// for never would: they send a book, close the lid, and expect it on the
/// reader in the morning. `kobo queue background off` is remembered, and
/// nothing sets the service up again after it.
///
/// Under test this does nothing, so no test can write a real login item.
pub(crate) fn watch_by_default() -> bool {
    #[cfg(test)]
    {
        false
    }
    #[cfg(not(test))]
    {
        matches!(Agent::here().on_by_default(), Ok(Some(_)))
    }
}

/// `kobo queue background`.
fn background(arguments: &[String]) -> Result<(), String> {
    let agent = Agent::here();
    let wanted = match arguments {
        [word] if word == "on" => Some(true),
        [word] if word == "off" => Some(false),
        [] => None,
        [word] if word == "status" => None,
        _ => return Err(USAGE.to_owned()),
    };
    let state = match wanted {
        Some(on) => {
            if let Background::Unsupported(why) = agent.state() {
                return Err(console::unsupported(why));
            }
            agent.set(on)?
        }
        None => agent.state(),
    };
    match state {
        Background::On => {
            println!(
                "Background sending is on{}. What waits for your Kobo goes when the reader is \
                 next on Wi-Fi, from the moment you log in.",
                if agent.running() {
                    " and running"
                } else {
                    ", and starts when you next log in"
                }
            );
            if wanted.is_some() {
                println!(
                    "It runs {} queue watch. If you move the kobo command, run kobo queue \
                     background on again.",
                    agent.program.display()
                );
            }
        }
        Background::Off => println!(
            "Background sending is off. What waits for your Kobo goes with kobo queue send, \
             or while the Cobalt window is open."
        ),
        Background::Unsupported(why) => println!("{why}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    fn waiting(id: &str, held: Held, reader: Option<&str>) -> Waiting {
        Waiting {
            id: id.to_owned(),
            title: id.to_owned(),
            file_name: format!("{id}.epub"),
            held,
            reader: reader.map(str::to_owned),
            ..Waiting::default()
        }
    }

    fn reader(nickname: &str, serial: &str, addresses: &[&str]) -> SavedReader {
        SavedReader {
            nickname: nickname.to_owned(),
            serial: serial.to_owned(),
            addresses: addresses
                .iter()
                .map(|&address| address.to_owned())
                .collect(),
            tailscale: None,
            paired: true,
        }
    }

    fn two_readers() -> Store {
        Store {
            readers: vec![
                reader("kobo", "N111", &["192.168.1.20"]),
                reader("study", "N222", &["192.168.1.30"]),
            ],
        }
    }

    #[test]
    fn a_book_for_a_named_reader_goes_only_there_and_an_article_to_the_saved_one() {
        let queue = [
            waiting("article", Held::Article, None),
            waiting("novel", Held::Book, Some("N222")),
        ];
        let stops = stops(&queue, &two_readers(), Some("kobo"));
        let told: Vec<_> = stops
            .iter()
            .map(|stop| (stop.reader.nickname.as_str(), stop.unnamed))
            .collect();
        assert_eq!(told, [("kobo", true), ("study", false)]);
    }

    #[test]
    fn a_forgotten_reader_does_not_send_the_watcher_to_the_default() {
        let mut store = two_readers();
        let mut queue = vec![waiting("novel", Held::Book, Some("N999"))];
        assert!(stops(&queue, &store, Some("kobo")).is_empty());
        assert!(still_waiting(&queue, &store, None, false).contains(MISSING_DESTINATION));
        assert!(line(1, &queue[0], &store, 0).contains("reader no longer saved"));
        let home = scratch("listing-forgotten");
        let listed = listing(&queue, &store, &Agent::here(), &home);
        assert_eq!(listed["waiting"][0]["reader_missing"], true);
        let _ = fs::remove_dir_all(home);

        queue.push(waiting("article", Held::Article, None));
        assert!(!all_destinations_missing(&queue, &store));
        let planned = stops(&queue, &store, Some("kobo"));
        assert_eq!(planned.len(), 1);
        assert!(planned[0].unnamed);
        store.readers.push(reader("again", "N999", &[]));
        let planned = stops(&queue, &store, Some("kobo"));
        assert_eq!(planned.len(), 2);
        assert_eq!(planned[0].reader.nickname, "again");
        assert!(!planned[0].unnamed);
    }

    #[test]
    fn with_two_readers_and_none_the_default_an_article_waits_to_be_told_where() {
        let queue = [waiting("article", Held::Article, None)];
        assert!(stops(&queue, &two_readers(), None).is_empty());
    }

    /// A network in which the machines in `awake` answer a knock and say
    /// who they are, and which counts what it was asked.
    struct World {
        awake: Vec<(&'static str, &'static str)>,
        subnet: Option<&'static str>,
        logins: RefCell<Vec<String>>,
        sweeps: RefCell<usize>,
    }

    impl World {
        fn new(awake: &[(&'static str, &'static str)], subnet: Option<&'static str>) -> Self {
            Self {
                awake: awake.to_vec(),
                subnet,
                logins: RefCell::new(Vec::new()),
                sweeps: RefCell::new(0),
            }
        }

        fn find(&self, reader: &SavedReader, memory: &mut Memory, now: Instant) -> Option<String> {
            find(
                reader,
                memory,
                &Net {
                    knock: &|host| self.awake.iter().any(|(address, _)| *address == host),
                    serial: &|host| {
                        self.logins.borrow_mut().push(host.to_owned());
                        self.awake
                            .iter()
                            .find(|(address, _)| *address == host)
                            .map(|(_, serial)| (*serial).to_owned())
                    },
                    subnet: &|| self.subnet.map(str::to_owned),
                    sweep: &|_| {
                        *self.sweeps.borrow_mut() += 1;
                        self.awake
                            .iter()
                            .map(|(address, _)| (*address).to_owned())
                            .collect()
                    },
                },
                now,
            )
        }
    }

    #[test]
    fn a_reader_reachable_only_over_the_tailnet_still_gets_what_waits_for_it() {
        // Away from home: nothing answers on the home network, and this
        // computer is on some other network the reader was never seen on.
        let world = World::new(&[("100.70.1.2", "N111")], Some("10.0.0"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        let routes = with_tunnel(&kobo, Some("100.70.1.2".to_owned()));
        assert_eq!(routes.addresses, ["100.70.1.2", "192.168.1.20"]);
        assert_eq!(
            world.find(&routes, &mut Memory::default(), Instant::now()),
            Some("100.70.1.2".to_owned())
        );
        // Without the route it is not found, and no network is swept.
        assert_eq!(
            world.find(&kobo, &mut Memory::default(), Instant::now()),
            None
        );
        assert_eq!(*world.sweeps.borrow(), 0);
    }

    #[test]
    fn a_reader_asleep_costs_knocks_and_never_a_login() {
        let world = World::new(&[], Some("192.168.1"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        assert_eq!(
            world.find(&kobo, &mut Memory::default(), Instant::now()),
            None
        );
        assert!(world.logins.borrow().is_empty(), "nothing answered a knock");
    }

    #[test]
    fn a_reader_that_woke_on_a_new_address_is_found_by_its_serial() {
        let world = World::new(&[("192.168.1.77", "N111")], Some("192.168.1"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        assert_eq!(
            world
                .find(&kobo, &mut Memory::default(), Instant::now())
                .as_deref(),
            Some("192.168.1.77")
        );
    }

    #[test]
    fn another_kobo_at_the_readers_old_address_is_never_taken_for_it() {
        let world = World::new(&[("192.168.1.20", "N222")], Some("192.168.1"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        let mut memory = Memory::default();
        let now = Instant::now();
        assert_eq!(world.find(&kobo, &mut memory, now), None);
        assert_eq!(world.find(&kobo, &mut memory, now + LOOK_EVERY), None);
        assert_eq!(
            *world.logins.borrow(),
            ["192.168.1.20"],
            "a machine that was not the reader is asked who it is once, not at every look"
        );
    }

    #[test]
    fn a_reader_met_while_another_was_looked_for_is_still_found_in_the_same_look() {
        // The study's Kobo sleeps, and the one in the hall has taken the
        // address it was last seen at.
        let world = World::new(&[("192.168.1.20", "N222")], Some("192.168.1"));
        let study = reader("study", "N111", &["192.168.1.20"]);
        let hall = reader("hall", "N222", &["192.168.1.30"]);
        let mut memory = Memory::default();
        let now = Instant::now();
        assert_eq!(world.find(&study, &mut memory, now), None);
        assert_eq!(
            world.find(&hall, &mut memory, now).as_deref(),
            Some("192.168.1.20"),
            "the hall's Kobo said who it was, and was passed over for not being the study's"
        );
        assert_eq!(
            world.find(&study, &mut memory, now + LOOK_EVERY),
            None,
            "it is still not the study's"
        );
        assert_eq!(
            *world.logins.borrow(),
            ["192.168.1.20", "192.168.1.20"],
            "asked once for each reader it might have been, and not again for the study's"
        );
    }

    #[test]
    fn a_network_the_reader_was_never_on_is_not_swept() {
        let world = World::new(&[("10.0.0.5", "N111")], Some("10.0.0"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        assert_eq!(
            world.find(&kobo, &mut Memory::default(), Instant::now()),
            None
        );
        assert_eq!(*world.sweeps.borrow(), 0);
    }

    #[test]
    fn the_home_network_is_swept_no_more_often_than_every_two_minutes() {
        let world = World::new(&[], Some("192.168.1"));
        let kobo = reader("kobo", "N111", &["192.168.1.20"]);
        let mut memory = Memory::default();
        let now = Instant::now();
        for look in 0..5 {
            world.find(&kobo, &mut memory, now + LOOK_EVERY * look);
        }
        assert_eq!(*world.sweeps.borrow(), 2, "at 0 s and at 120 s");
    }

    fn words(input: &[&str]) -> Vec<String> {
        input.iter().map(|&word| word.to_owned()).collect()
    }

    #[test]
    fn a_verb_it_does_not_know_and_a_remove_that_names_nothing_are_usage_mistakes() {
        for line in [
            &["empty"][..],
            &["remove"],
            &["watch", "--forever"],
            &["background", "sometimes"],
            &["folder", "--every", "hour"],
            &["list", "--yaml"],
            &["send", "everything"],
        ] {
            let error = command(&words(line)).expect_err("a mistake");
            assert_eq!(
                console::category_of(&error),
                console::EXIT_USAGE,
                "{line:?}: {error}"
            );
        }
    }

    #[test]
    fn every_verb_in_the_usage_is_one_the_command_takes_and_is_explained() {
        for verb in ["list", "send", "remove", "watch", "background", "folder"] {
            assert!(USAGE.contains(&format!("kobo queue {verb}")) || verb == "list");
            assert!(
                USAGE.contains(&format!("\n  {verb} ")),
                "{verb} is in the usage and never explained"
            );
        }
    }

    #[test]
    fn a_second_watcher_stands_aside_only_while_the_first_keeps_looking() {
        let seen = Seen::parse("pid = 41\nlooked = 1000\nreached = 900\nreader = kobo\n");
        assert!(seen.another_is_watching(42, 1030));
        assert!(!seen.another_is_watching(41, 1030), "it is this one");
        assert!(
            !seen.another_is_watching(42, 1000 + VOUCHED_FOR.as_secs()),
            "the first one stopped"
        );
        assert_eq!(Seen::parse(&seen.render()), seen);
    }

    #[test]
    fn ages_are_said_in_the_roughest_words_that_are_still_true() {
        let now = 1_000_000;
        let ago = |seconds: u64| age_words(now - seconds, now);
        assert_eq!(ago(20), "just now");
        assert_eq!(ago(120), "2 minutes ago");
        assert_eq!(ago(59 * 60), "59 minutes ago");
        assert_eq!(ago(3_600), "1 hour ago");
        assert_eq!(ago(3 * 3_600), "3 hours ago");
        assert_eq!(ago(23 * 3_600), "23 hours ago");
        assert_eq!(ago(26 * 3_600), "1 day ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
        assert_eq!(age_words(now + 50, now), "just now", "a clock set back");
    }

    #[test]
    fn a_line_of_the_list_names_the_reader_a_book_is_for() {
        let mut novel = waiting("1700000000000-1-0", Held::Book, Some("N222"));
        novel.file_name = "Middlemarch.epub".to_owned();
        novel.bytes = 1_300_000;
        let said = line(2, &novel, &two_readers(), 1_700_000_000 + 7_200);
        assert_eq!(
            said,
            "  2  Middlemarch.epub\n       book, 1.2 MB, for \"study\", 2 hours ago"
        );
    }

    #[test]
    fn files_for_an_app_are_listed_by_what_they_are_with_why_the_reader_would_not_take_them() {
        let mut photos = waiting("1700000000000-1-0", Held::App, Some("N222"));
        photos.title = "2 photos for Frame".to_owned();
        photos.bytes = 4_096;
        photos.app = Some(delivery::AppSend {
            app: "frame".to_owned(),
            verb: "push".to_owned(),
            refused: Some("Frame is not installed on this reader.".to_owned()),
            ..delivery::AppSend::default()
        });
        assert_eq!(
            line(1, &photos, &two_readers(), 1_700_000_000 + 60),
            "  1  2 photos for Frame\n       4 KB, for \"study\", just now, not taken: \
             Frame is not installed on this reader."
        );
        let home = scratch("listing-app");
        let listed = listing(
            &[photos, waiting("1700000000001-1-0", Held::Book, None)],
            &two_readers(),
            &Agent::here(),
            &home,
        );
        assert_eq!(listed["waiting"][0]["app"], "frame");
        assert_eq!(
            listed["waiting"][0]["refused"],
            "Frame is not installed on this reader."
        );
        assert!(listed["waiting"][1].get("app").is_none());
        let _ = fs::remove_dir_all(&home);
    }

    fn agent(kind: Kind, home: &Path, ran: &Arc<Mutex<Vec<String>>>) -> Agent {
        let ran = Arc::clone(ran);
        Agent {
            service: &QUEUE,
            home: home.to_path_buf(),
            program: PathBuf::from("/Users/a & b/bin/kobo"),
            config: None,
            kind,
            run: Box::new(move |program, arguments| {
                ran.lock()
                    .expect("the list")
                    .push(format!("{program} {}", arguments.join(" ")));
                true
            }),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("kobo-queue-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    #[test]
    fn web_login_leaves_a_live_companion_alone_and_respects_stop() {
        for kind in [Kind::Launchd, Kind::Systemd] {
            let home = scratch("web-login");
            let ran = Arc::new(Mutex::new(Vec::new()));
            let web = Agent {
                service: &WEB,
                ..agent(kind, &home, &ran)
            };
            web.web_at_login(true).expect("enable");
            let text = fs::read_to_string(web.file().unwrap()).unwrap();
            if kind == Kind::Launchd {
                assert!(text.contains("<key>KeepAlive</key>\n\t<false/>"));
                assert!(text.contains("<string>--serve</string>"));
            } else {
                assert!(text.contains("daemon --serve"));
                assert!(text.contains("Restart=on-failure"));
            }
            web.web_at_login(false).expect("disable");
            assert_eq!(web.state(), Background::Off);
            assert!(!ran
                .lock()
                .unwrap()
                .iter()
                .any(|cmd| cmd.contains("--now") || cmd.contains("bootout")));
            let _ = fs::remove_dir_all(home);
        }
    }

    #[test]
    fn turning_background_sending_on_writes_the_agent_and_loads_it() {
        let home = scratch("launchd-on");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let agent = agent(Kind::Launchd, &home, &ran);
        assert_eq!(agent.state(), Background::Off);
        assert_eq!(agent.set(true), Ok(Background::On));
        let plist = fs::read_to_string(home.join(format!("Library/LaunchAgents/{LABEL}.plist")))
            .expect("the agent");
        assert!(plist.contains("<string>/Users/a &amp; b/bin/kobo</string>"));
        assert!(plist.contains("<string>queue</string>\n\t\t<string>watch</string>"));
        assert!(plist.contains("<key>KeepAlive</key>\n\t<true/>"));
        let ran = ran.lock().expect("the list").clone();
        assert!(ran[0].starts_with("launchctl bootout gui/"), "{ran:?}");
        assert!(ran[1].starts_with("launchctl bootstrap gui/"), "{ran:?}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn turning_it_off_unloads_the_agent_and_leaves_no_file_to_start_it_again() {
        let home = scratch("launchd-off");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let agent = agent(Kind::Launchd, &home, &ran);
        agent.set(true).expect("on");
        assert_eq!(agent.set(false), Ok(Background::Off));
        assert!(!home
            .join(format!("Library/LaunchAgents/{LABEL}.plist"))
            .exists());
        assert_eq!(agent.set(false), Ok(Background::Off), "off twice is off");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn an_agent_the_system_refuses_is_not_left_claiming_to_be_on() {
        let home = scratch("launchd-refused");
        let agent = Agent {
            run: Box::new(|_, arguments| arguments.first() != Some(&"bootstrap")),
            ..agent(Kind::Launchd, &home, &Arc::new(Mutex::new(Vec::new())))
        };
        assert!(agent.set(true).is_err());
        assert_eq!(agent.state(), Background::Off);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn the_systemd_unit_runs_the_watcher_and_carries_a_moved_config_folder() {
        let home = scratch("systemd");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let agent = Agent {
            config: Some(PathBuf::from("/srv/kobo")),
            ..agent(Kind::Systemd, &home, &ran)
        };
        assert_eq!(agent.set(true), Ok(Background::On));
        let unit = fs::read_to_string(home.join(".config/systemd/user/cobalt-queue.service"))
            .expect("the unit");
        assert!(unit.contains("ExecStart=\"/Users/a & b/bin/kobo\" queue watch"));
        assert!(unit.contains("Environment=\"KOBO_CONFIG_DIR=/srv/kobo\""));
        assert!(ran
            .lock()
            .expect("the list")
            .contains(&"systemctl --user enable --now cobalt-queue.service".to_owned()));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_system_with_no_service_of_its_own_says_what_to_run_instead() {
        let home = scratch("none");
        let agent = agent(Kind::None, &home, &Arc::new(Mutex::new(Vec::new())));
        let Background::Unsupported(why) = agent.state() else {
            panic!("there is no service here");
        };
        assert!(why.contains("kobo queue watch"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn the_sidekick_keeper_is_its_own_login_item_running_kobo_sidekick_keep() {
        let home = scratch("sidekick-agent");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let keeper = Agent {
            service: &SIDEKICK,
            ..agent(Kind::Launchd, &home, &ran)
        };
        assert_eq!(keeper.set(true), Ok(Background::On));
        let plist = fs::read_to_string(
            home.join("Library/LaunchAgents/io.github.bandarlabs.cobalt.sidekick.plist"),
        )
        .expect("the agent");
        assert!(plist.contains("<string>sidekick</string>\n\t\t<string>keep</string>"));
        assert!(plist.contains("sidekick/keep.log"));
        // The queue's own agent is a different file, untouched.
        assert_eq!(
            Agent {
                service: &QUEUE,
                ..agent(Kind::Launchd, &home, &ran)
            }
            .state(),
            Background::Off
        );
        let systemd = Agent {
            service: &SIDEKICK,
            config: Some(PathBuf::from("/srv/kobo")),
            ..agent(Kind::Systemd, &home, &ran)
        };
        assert_eq!(systemd.set(true), Ok(Background::On));
        let unit = fs::read_to_string(home.join(".config/systemd/user/cobalt-sidekick.service"))
            .expect("the unit");
        assert!(unit.contains("ExecStart=\"/Users/a & b/bin/kobo\" sidekick keep"));
        assert!(unit.contains("Environment=\"KOBO_SIDEKICK_CONFIG_DIR=/srv/kobo\""));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_login_item_the_owner_turned_off_is_never_set_up_again_by_default() {
        let home = scratch("off-remembered");
        let ran = Arc::new(Mutex::new(Vec::new()));
        for service in [&QUEUE, &SIDEKICK] {
            let agent = Agent {
                service,
                ..agent(Kind::Launchd, &home, &ran)
            };
            assert_eq!(agent.on_by_default(), Ok(Some(Background::On)));
            assert_eq!(agent.on_by_default(), Ok(None), "already on is left alone");
            agent.set(false).expect("off");
            assert!(agent.turned_off());
            assert_eq!(agent.on_by_default(), Ok(None));
            assert_eq!(agent.state(), Background::Off);
            // Turning it on by name forgets the off.
            agent.set(true).expect("on");
            assert!(!agent.turned_off());
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_system_with_no_login_items_names_the_one_command_to_keep_running() {
        let home = scratch("no-login-items");
        let ran = Arc::new(Mutex::new(Vec::new()));
        for service in [&QUEUE, &SIDEKICK] {
            let agent = Agent {
                service,
                ..agent(Kind::None, &home, &ran)
            };
            let Background::Unsupported(why) = agent.state() else {
                panic!("there is no service here");
            };
            assert!(why.contains("kobo sidekick keep"), "{why}");
            assert_eq!(agent.on_by_default(), Ok(None));
        }
        assert!(ran.lock().expect("the list").is_empty());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_watch_stands_down_once_a_newer_kobo_is_selected_and_lets_go_of_the_watch() {
        let folder = scratch("watch-superseded");
        let seen = folder.join("watch");
        Seen {
            pid: Some(std::process::id()),
            looked: Some(crate::steps::now()),
            ..Seen::default()
        }
        .save(&seen);
        let ended = watch_in(
            &folder.join("queue"),
            &seen,
            || true,
            || panic!("it does not wait to be told to stop"),
            |line| panic!("it says nothing: {line}"),
            false,
        );
        assert_eq!(ended, Watched::Superseded);
        let left = Seen::load(&seen);
        assert_eq!((left.pid, left.looked), (None, None));
        assert!(!left.another_is_watching(0, crate::steps::now()));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_watch_not_replaced_by_an_update_looks_and_says_it_is_watching() {
        let folder = scratch("watch-current");
        let seen = folder.join("watch");
        let ended = watch_in(
            &folder.join("queue"),
            &seen,
            || false,
            || false,
            |_| {},
            true,
        );
        assert_eq!(ended, Watched::Stopped);
        assert_eq!(Seen::load(&seen).pid, Some(std::process::id()));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_background_service_runs_the_installers_launcher_and_not_a_release_folder() {
        let root = scratch("lasting");
        let release = root.join("hosts").join("0.3.68-beta");
        fs::create_dir_all(&release).expect("a release folder");
        let kobo = release.join("kobo");
        fs::write(&kobo, b"").expect("its kobo");
        // Built from source, or copied somewhere by hand: there is no
        // launcher, and the program itself is all there is to run.
        assert_eq!(lasting_program(Ok(kobo.clone())), kobo);
        let launcher = root.join("launcher").join("kobo");
        fs::create_dir_all(root.join("launcher")).expect("the launcher folder");
        fs::write(&launcher, b"").expect("the launcher");
        assert_eq!(lasting_program(Ok(kobo)), launcher);
        let mut agent = Agent::pretend(&root.join("home"));
        agent.program = lasting_program(Ok(release.join("kobo")));
        assert!(agent
            .plist()
            .contains(&format!("<string>{}</string>", launcher.display())));
        let _ = fs::remove_dir_all(&root);
    }

    /// An installation in `root`, with the service set up by the kobo at
    /// `registered` when one is given. Answers the service as the release
    /// that runs from the launcher would refresh it.
    fn installation(
        root: &Path,
        kind: Kind,
        registered: Option<&Path>,
        ran: &Arc<Mutex<Vec<String>>>,
    ) -> Agent {
        let home = root.join("home");
        if let Some(program) = registered {
            Agent {
                program: program.to_owned(),
                config: Some(PathBuf::from("/srv/a & b/kobo")),
                ..agent(kind, &home, &Arc::new(Mutex::new(Vec::new())))
            }
            .set(true)
            .expect("set up by the release");
        }
        Agent {
            program: root.join("launcher").join("kobo"),
            ..agent(kind, &home, ran)
        }
    }

    #[test]
    fn a_service_pinned_to_a_release_is_registered_again_with_the_launcher_once() {
        let root = scratch("refresh-launchd");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let pinned = root.join("hosts").join("0.3.66-a1b2").join("kobo");
        let mut agent = installation(&root, Kind::Launchd, Some(&pinned), &ran);
        assert_eq!(agent.refresh(), Ok(true));
        let plist = fs::read_to_string(agent.file().expect("a file")).expect("still on");
        assert!(plist.contains(&format!(
            "<string>{}</string>",
            xml(&root.join("launcher").join("kobo").display().to_string())
        )));
        assert!(
            plist.contains("<string>/srv/a &amp; b/kobo</string>"),
            "it watches the folder it was set up to"
        );
        let asked = ran.lock().expect("the list").clone();
        assert!(asked[0].starts_with("launchctl bootout gui/"), "{asked:?}");
        assert!(
            asked[1].starts_with("launchctl bootstrap gui/"),
            "{asked:?}"
        );
        assert_eq!(
            agent.refresh(),
            Ok(false),
            "a second refresh changes nothing"
        );
        assert_eq!(ran.lock().expect("the list").len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pinned_systemd_unit_is_written_again_and_restarted_on_the_new_release() {
        let root = scratch("refresh-systemd");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let pinned = root.join("hosts").join("0.3.66-a1b2").join("kobo");
        let mut agent = installation(&root, Kind::Systemd, Some(&pinned), &ran);
        assert_eq!(agent.refresh(), Ok(true));
        let unit = fs::read_to_string(agent.file().expect("a file")).expect("still on");
        assert!(unit.contains(&format!(
            "ExecStart=\"{}\" queue watch",
            root.join("launcher").join("kobo").display()
        )));
        assert!(unit.contains("Environment=\"KOBO_CONFIG_DIR=/srv/a & b/kobo\""));
        assert_eq!(
            ran.lock().expect("the list").last().map(String::as_str),
            Some("systemctl --user restart cobalt-queue.service")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_refresh_never_turns_background_sending_on() {
        let root = scratch("refresh-off");
        let ran = Arc::new(Mutex::new(Vec::new()));
        let mut agent = installation(&root, Kind::Launchd, None, &ran);
        assert_eq!(agent.refresh(), Ok(false));
        assert_eq!(agent.state(), Background::Off);
        assert!(ran.lock().expect("the list").is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_service_running_a_kobo_from_elsewhere_is_left_as_the_owner_set_it() {
        let root = scratch("refresh-elsewhere");
        let ran = Arc::new(Mutex::new(Vec::new()));
        for program in [
            PathBuf::from("/Users/a & b/src/target/release/kobo"),
            scratch("refresh-other-installation")
                .join("hosts")
                .join("0.3.66-a1b2")
                .join("kobo"),
        ] {
            let mut agent = installation(&root, Kind::Launchd, Some(&program), &ran);
            let file = agent.file().expect("a file");
            let before = fs::read_to_string(&file).expect("on");
            assert_eq!(agent.refresh(), Ok(false), "{}", program.display());
            assert_eq!(fs::read_to_string(&file).expect("still on"), before);
        }
        assert!(ran.lock().expect("the list").is_empty());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(scratch("refresh-other-installation"));
    }

    #[test]
    fn a_refresh_the_system_refuses_says_so_in_the_words_turning_it_on_uses() {
        let root = scratch("refresh-refused");
        let pinned = root.join("hosts").join("0.3.66-a1b2").join("kobo");
        let mut agent = Agent {
            run: Box::new(|_, arguments| arguments.first() != Some(&"bootstrap")),
            ..installation(
                &root,
                Kind::Launchd,
                Some(&pinned),
                &Arc::new(Mutex::new(Vec::new())),
            )
        };
        let refused = agent.refresh().expect_err("refused");
        assert!(refused.starts_with("The system would not start background sending"));
        assert_eq!(
            agent.state(),
            Background::Off,
            "never said to be on when it is not"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
