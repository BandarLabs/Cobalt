//! `kobo stats`: the picture of what has been read, saved on this computer.
//!
//! Books keeps the numbers in its own store on the reader, and this reads
//! them over the connection setup made and draws the picture here, with the
//! same code Books draws it with. Nothing has to be tapped on the reader.
//!
//! The last numbers of each saved reader are kept beside the readers
//! themselves, because a reader is asleep most of the day and what was read
//! by yesterday evening is still worth a picture. A picture made from them
//! says from when it is.

use crate::targets::{self, Target};
use crate::{console, exports, readers};
use kobo_policy::clock::Snapshot;
use kobo_reading_stats::{Stats, Unread, HEIGHT, KEY, MOST_BYTES, WIDTH};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

const USAGE: &str = concat!(
    "Save the picture of your reading stats from Books.\n\n",
    "usage: kobo stats ",
    targets::target_choice!(),
    " --out FILE.png [--kept] [--json]\n\n",
    "The picture has the days you read on this year, and totals for books and\n",
    "articles. It names nothing you read. It is the one Export PNG makes in\n",
    "Books > Reading stats, and nothing has to be tapped on the reader.\n\n",
    "  --reader NAME   A saved reader.\n",
    "  --device IP     A reader at this address.\n",
    "  --sim           The simulator on this computer.\n",
    "  --out FILE.png  Where the picture goes. An existing file is not replaced.\n",
    "  --kept          Use the last numbers received, without asking the reader.\n",
    "  --json          Print the numbers. --out can then be left out.\n\n",
    "When the reader is asleep or away, the last numbers received from it are\n",
    "used, with the date they are from. If there are none, wake the reader and\n",
    "open Cobalt. If it has none to give, open Books once.\n",
    targets::saved_reader_note!(),
);

const NONE_YET: &str =
    "There are no reading stats on the reader yet. Open Books on it once, then try again. \
     If that does not help, update Cobalt on the reader.";
const NEWER: &str =
    "The reading stats are from a newer version of Cobalt. Run kobo update, then try again.";
const DAMAGED: &str =
    "The reading stats on the reader could not be read. Open Books on it once, then try again.";

/// Asked of the reader. `printf` first, so that a reader with no record can
/// be told apart from one that did not answer.
const SCRIPT: &str = "set -e
r=/mnt/onboard/.adds/cobalt
for p in /mnt/onboard/.adds \"$r\" \"$r/state\" \"$r/state/books\"; do
    test ! -L \"$p\" || exit 1
done
f=\"$r/state/books/";

struct Asked {
    target: Target,
    out: Option<PathBuf>,
    kept: bool,
    json: bool,
}

/// The numbers, and when they were read from the reader.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Received {
    stats: Stats,
    /// Seconds since 1970.
    at: u64,
    /// Whether they are the ones kept from an earlier time, because the
    /// reader was not asked or did not answer.
    kept: bool,
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    let asked = parse(arguments)?;
    // Before the reader is asked: it can take a minute to answer, and the
    // name would be refused after it all the same.
    if let Some(out) = &asked.out {
        free(out)?;
    }
    let received = received(&asked)?;
    let png = asked.out.as_ref().map(|_| draw(&received)).transpose()?;
    if let (Some(out), Some(png)) = (&asked.out, &png) {
        write_new(out, png)?;
    }
    if asked.json {
        console::Console::print_json("stats", &json(&received, asked.out.as_deref()));
        return Ok(());
    }
    if let Some(out) = &asked.out {
        println!("Saved {}", out.display());
    }
    if received.kept {
        println!("These are the stats from {}.", day(&received));
    }
    Ok(())
}

fn parse(arguments: &[String]) -> Result<Asked, String> {
    let (json, rest) = super::take_json(arguments);
    let (target, rest) = targets::TargetArgs::parse(&rest)?;
    let (mut out, mut kept) = (None, false);
    let mut rest = rest.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--out" if out.is_none() => {
                let path = rest
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| console::usage("--out takes a file name"))?;
                out = Some(PathBuf::from(path));
            }
            "--kept" if !kept => kept = true,
            other => {
                return Err(console::usage(format!(
                    "kobo stats does not take {other}. See kobo stats --help."
                )))
            }
        }
    }
    if out.is_none() && !json {
        return Err(console::usage(
            "Say where the picture goes with --out FILE.png.",
        ));
    }
    let target = target.resolve()?;
    if matches!(&target, Target::Address(host) if !super::valid_device_host(host)) {
        return Err(console::usage("That is not a valid reader address."));
    }
    if kept && target == Target::Simulator {
        return Err(console::usage(
            "--kept is for a reader. The simulator is on this computer already.",
        ));
    }
    Ok(Asked {
        target,
        out,
        kept,
        json,
    })
}

fn received(asked: &Asked) -> Result<Received, String> {
    let now = now();
    let host = match &asked.target {
        Target::Simulator => {
            let record = simulated(&kobo_sim::simulated_state_root("books"))?;
            return Ok(Received {
                stats: decoded(record.as_deref())?,
                at: now,
                kept: false,
            });
        }
        Target::Address(host) => Some(host.clone()),
        Target::Nickname(_) => None,
    };
    let saved = saved_reader(&asked.target)?;
    let copy = saved.as_ref().map(|reader| kept_file(&reader.serial));
    let name = saved.as_ref().map(|reader| reader.nickname.clone());
    if asked.kept {
        return copy.as_deref().map_or(Ok(None), kept)?.ok_or_else(|| {
            console::target(
                "There are no stats from this reader on this computer yet. \
                 Run kobo stats without --kept while the reader is awake.",
            )
        });
    }
    let have = copy.as_deref().is_some_and(Path::exists);
    receive(copy.as_deref(), now, || {
        let host = match (host, &name) {
            (Some(host), _) => host,
            // With numbers to fall back on there is no need for anybody to
            // get up and wake the reader. Without, there is.
            (None, Some(name)) if have => targets::resolve_nickname_now(name)?,
            (None, Some(name)) => targets::resolve_nickname(name)?,
            (None, None) => return Err(targets::not_answering(None, false)),
        };
        ask(&host).map_err(|()| targets::not_answering(name.as_deref(), false))
    })
}

/// The numbers from the reader when it answers `ask`, kept in `copy` for the
/// time it does not, and from `copy` when it does not.
fn receive(
    copy: Option<&Path>,
    now: u64,
    ask: impl FnOnce() -> Result<Option<Vec<u8>>, String>,
) -> Result<Received, String> {
    let record = match ask() {
        Ok(record) => record,
        // Somebody else's reader at a known address is not a reader that is
        // away, and the owner has to hear of it.
        Err(error) if crate::reader_keys::is_refusal(&error) => return Err(error),
        Err(error) => {
            return match copy.map_or(Ok(None), kept)? {
                Some(earlier) => Ok(earlier),
                None => Err(error),
            };
        }
    };
    let stats = decoded(record.as_deref())?;
    if let (Some(copy), Some(record)) = (copy, record) {
        // The numbers are here whether or not they can also be kept.
        if let Err(error) = keep(copy, now, &record) {
            console::Console::progress(&format!(
                "These stats could not be kept on this computer: {error}"
            ));
        }
    }
    Ok(Received {
        stats,
        at: now,
        kept: false,
    })
}

fn decoded(record: Option<&[u8]>) -> Result<Stats, String> {
    match record.map(Stats::decode) {
        None => Err(NONE_YET.to_owned()),
        Some(Ok(stats)) => Ok(stats),
        Some(Err(Unread::Newer)) => Err(NEWER.to_owned()),
        Some(Err(Unread::Damaged)) => Err(DAMAGED.to_owned()),
    }
}

/// The record at `host`, or `None` from a reader that has none yet.
fn ask(host: &str) -> Result<Option<Vec<u8>>, ()> {
    let said = exports::receive_script(host, script(), MOST_BYTES + 16).map_err(|_| ())?;
    answer(&said)
}

fn script() -> String {
    format!(
        "{SCRIPT}{KEY}\"\ntest ! -L \"$f\" || exit 1\n\
         if test -f \"$f\"; then printf 'record\\n'; head -c {} \"$f\"; else printf 'none\\n'; fi\n",
        MOST_BYTES + 1
    )
}

fn answer(said: &[u8]) -> Result<Option<Vec<u8>>, ()> {
    if said == b"none\n" {
        return Ok(None);
    }
    said.strip_prefix(b"record\n")
        .map(|record| Some(record.to_vec()))
        .ok_or(())
}

fn simulated(state: &Path) -> Result<Option<Vec<u8>>, String> {
    let path = state.join(KEY);
    if !path.exists() {
        return Ok(None);
    }
    exports::bounded_file(&path, MOST_BYTES)
        .map(Some)
        .map_err(|_| DAMAGED.to_owned())
}

/// The saved reader `target` names, by name or by an address it is known at.
/// An address nobody saved is still asked, and nothing is kept for it.
fn saved_reader(target: &Target) -> Result<Option<readers::SavedReader>, String> {
    let store = readers::Store::load(&readers::store_path())?;
    match target {
        Target::Simulator => Ok(None),
        Target::Nickname(name) => store
            .find(name)
            .cloned()
            .map(Some)
            .ok_or_else(|| console::target(format!("No reader is saved as \"{name}\"."))),
        Target::Address(host) => Ok(store
            .readers
            .iter()
            .find(|reader| reader.addresses.contains(host))
            .cloned()),
    }
}

/// Where the last numbers of the reader with this serial are kept.
fn kept_file(serial: &str) -> PathBuf {
    crate::clip_delivery::config_root()
        .join("reading-stats")
        .join(exports::filename(serial, "reader"))
}

/// The record as it was received, under a line with the time it was.
fn keep(path: &Path, at: u64, record: &[u8]) -> Result<(), String> {
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    crate::clip_delivery::make_private_folder(folder).map_err(|error| error.to_string())?;
    let mut bytes = format!("received {at}\n").into_bytes();
    bytes.extend_from_slice(record);
    crate::clip_delivery::replace(path, &bytes, "reading stats")
}

/// What was kept, or `None` when there is nothing there to use.
fn kept(path: &Path) -> Result<Option<Received>, String> {
    let Ok(bytes) = exports::bounded_file(path, MOST_BYTES + 64) else {
        return Ok(None);
    };
    let read = || {
        let end = bytes.iter().position(|byte| *byte == b'\n')?;
        let at = std::str::from_utf8(&bytes[..end]).ok()?;
        Some((
            at.strip_prefix("received ")?.parse::<u64>().ok()?,
            &bytes[end + 1..],
        ))
    };
    let Some((at, record)) = read() else {
        return Ok(None);
    };
    match Stats::decode(record) {
        Ok(stats) => Ok(Some(Received {
            stats,
            at,
            kept: true,
        })),
        Err(Unread::Newer) => Err(NEWER.to_owned()),
        Err(Unread::Damaged) => Ok(None),
    }
}

/// The picture, as Books would have drawn it when these numbers were read.
fn draw(received: &Received) -> Result<Vec<u8>, String> {
    // This command draws with no type until it is asked to. The faces are
    // the ones built into Cobalt, on the reader and here.
    kobo_text::install(kobo_ui::DisplayMetrics::for_panel(
        i32::try_from(WIDTH).unwrap_or(i32::MAX),
        i32::try_from(HEIGHT).unwrap_or(i32::MAX),
        300,
        kobo_ui::TextScale::default(),
    ))
    .map_err(|error| format!("The picture could not be drawn: {error}"))?;
    on_its_day(received)
        .png()
        .ok_or_else(|| "The picture could not be drawn.".to_owned())
}

fn on_its_day(received: &Received) -> Stats {
    received
        .stats
        .clone()
        .at(i64::try_from(received.at).unwrap_or(i64::MAX / 2))
}

/// The day these numbers were read, where the reader is.
fn day(received: &Received) -> String {
    Snapshot {
        unix_millis: received.at.saturating_mul(1000),
        monotonic_millis: 0,
        utc_offset_minutes: received.stats.offset_minutes,
    }
    .date()
    .map_or_else(|| "an earlier day".to_owned(), |date| date.to_string())
}

fn json(received: &Received, out: Option<&Path>) -> serde_json::Value {
    let stats = on_its_day(received);
    serde_json::json!({
        "received": received.at,
        "kept": received.kept,
        "books": stats.books,
        "opened": stats.opened,
        "finished": stats.finished,
        "bookmarks": stats.bookmarks,
        "highlights": stats.highlights,
        "notes": stats.notes,
        "pages": stats.pages,
        "articles_read": stats.articles_read,
        "articles_unread": stats.unread,
        "words": stats.words,
        "year": stats.year.as_ref().map(|year| year.year),
        "days_read": stats.year.as_ref().map(kobo_reading_stats::Year::days_read),
        "days_in_a_row": stats.in_a_row(),
        "file": out.map(|out| out.display().to_string()),
    })
}

/// Refuses a name that is taken. Nothing here replaces a file.
fn free(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!(
            "{} is already there. Choose another name.",
            path.display()
        ));
    }
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                format!("{} is already there. Choose another name.", path.display())
            } else {
                format!("The picture could not be saved: {error}")
            }
        })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            // Half a picture opens as a broken one, under the name asked for.
            let _ = fs::remove_file(path);
            format!("The picture could not be saved: {error}")
        })
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
#[path = "reading_stats_tests.rs"]
mod tests;
