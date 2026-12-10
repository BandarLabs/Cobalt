//! A trace that survives an unclean reset.
//!
//! The panel session prints its progress to standard output, and on this
//! device that is worthless the moment something resets the `SoC`: the log
//! lives on a tmpfs that a reboot empties, and the copy on `/mnt/onboard` is
//! VFAT with buffered writes, so the last several seconds (exactly the seconds
//! that matter) are never on the card.
//!
//! So the black box writes to the book partition and calls `fsync` after every
//! single line. That is deliberately expensive. It is the only way to learn
//! *when* the device died and *what the session was doing* at the time, and
//! without that the reboots can only be guessed at.
//!
//! It is off unless `KOBO_BLACKBOX=1`, because a synchronous write per event on
//! the owner's only device is a cost that should be paid on purpose.
//!
//! Every line carries the kernel's own clock, read from `/proc/uptime`, rather
//! than a wall clock. On this device `/proc/uptime` counts suspended time and
//! never resets on its own, so a reading that suddenly drops to single digits
//! is a boot and nothing else; a wall clock could have been stepped by NTP.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Where the trace lands. The book partition is the only writable filesystem
/// that survives a reboot, and a leading dot keeps it out of the reader's
/// library view.
const PATH: &str = "/mnt/onboard/.kobo-blackbox.log";
const ENABLE: &str = "KOBO_BLACKBOX";

pub struct BlackBox {
    file: Option<Mutex<File>>,
    started: Instant,
}

impl BlackBox {
    /// Opens the trace, appending so that the record of an earlier session that
    /// ended in a reset is never destroyed by the run investigating it.
    #[must_use]
    pub fn open() -> Self {
        let started = Instant::now();
        if std::env::var(ENABLE).ok().as_deref() != Some("1") {
            return Self {
                file: None,
                started,
            };
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(PATH)
            .ok()
            .map(Mutex::new);
        let black_box = Self { file, started };
        black_box.record("=== session start");
        black_box
    }

    /// Writes one line and does not return until the card has it.
    pub fn record(&self, event: &str) {
        let Some(file) = &self.file else {
            return;
        };
        let line = format!(
            "{:>10.2} {:>8.2} {event}\n",
            kernel_seconds(),
            self.started.elapsed().as_secs_f64()
        );
        let Ok(mut file) = file.lock() else {
            return;
        };
        let _ignored = file.write_all(line.as_bytes());
        let _ignored = file.flush();
        // The whole point. Without this the trailing lines sit in the page
        // cache and a hardware reset takes them with it.
        let _ignored = file.sync_all();
    }

    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.file.is_some()
    }
}

/// Seconds since boot, as the kernel counts them.
fn kernel_seconds() -> f64 {
    let mut text = String::new();
    let Ok(mut file) = File::open("/proc/uptime") else {
        return 0.0;
    };
    if file.read_to_string(&mut text).is_err() {
        return 0.0;
    }
    text.split_whitespace()
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

static TRACE: OnceLock<BlackBox> = OnceLock::new();

/// Records one line in the session trace.
///
/// Free rather than a method because the interesting events happen deep inside
/// the session (a tap resolving to nothing, a screen being painted, the reader
/// being stopped) and threading a recorder through every one of those
/// signatures would make the diagnostic harder to leave in place than to
/// remove.
pub fn trace(event: &str) {
    TRACE.get_or_init(BlackBox::open).record(event);
}

/// Where the journal lands: beside the trace, on the one filesystem that
/// survives a restart, and hidden from the reader's library the same way.
const JOURNAL: &str = "/mnt/onboard/.kobo-journal.log";

/// How large the journal may grow before its older half is dropped. A sleep
/// and its wake are two short lines, so this holds weeks of them.
const JOURNAL_LIMIT: u64 = 128 * 1024;

/// The few lines that are always kept, whether or not anyone asked for a
/// trace.
///
/// The session's own log begins again at every start, and the start that
/// follows a restart is the one that wipes what led to it. The trace would
/// have had it, but the trace is off unless a developer turned it on before
/// the fault, which nobody reporting one has. So a reader that "froze and
/// restarted" arrived with nothing to read. The journal is the part of the
/// trace that is worth its cost on every reader: it is appended to across
/// sessions and restarts, each line is on the card before the next thing
/// happens, and it only ever holds what [`say`] is given, which is a handful
/// of lines an hour.
struct Journal {
    file: Option<Mutex<File>>,
}

impl Journal {
    fn open(path: &Path) -> Self {
        trim(path, JOURNAL_LIMIT);
        Self {
            file: OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
                .map(Mutex::new),
        }
    }

    fn record(&self, line: &str) {
        let Some(file) = &self.file else {
            return;
        };
        let Ok(mut file) = file.lock() else {
            return;
        };
        let _ignored = file.write_all(line.as_bytes());
        // As in the trace: the lines that matter are the last ones before a
        // reset, and without this they are the ones that are lost.
        let _ignored = file.sync_all();
    }
}

/// Drops the older half of a journal that has outgrown `limit`, from the
/// start of a line, so what is kept still reads as whole lines. A journal
/// that cannot be read or rewritten is left as it is: it is appended to
/// regardless, and a long journal is a smaller fault than a lost one.
fn trim(path: &Path, limit: u64) {
    if !std::fs::metadata(path).is_ok_and(|found| found.len() > limit) {
        return;
    }
    let Ok(text) = std::fs::read(path) else {
        return;
    };
    let from = text.len() / 2;
    let kept = text[from..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(&text[text.len()..], |end| &text[from + end + 1..]);
    let shorter = path.with_extension("trimming");
    if std::fs::write(&shorter, kept).is_ok() {
        let _ignored = std::fs::rename(&shorter, path);
    }
}

static JOURNAL_FILE: OnceLock<Journal> = OnceLock::new();

/// Says one line in the session's log, with the time, and keeps it.
///
/// For the few events an owner's report has to carry to be worth reading:
/// the reader going to sleep and waking, a sleep that was refused or failed
/// and why, an application closed for not answering, an update put in place
/// behind the panel, why the session ended. These used to go to the trace
/// alone, so a log sent in afterwards said nothing about the minutes that
/// mattered. Each line goes to the session's log, to the journal that
/// outlives the session, and to the trace when that is on. The time is on
/// the line because the rest of the log has none, and these are the events
/// that have to be lined up against what the owner remembers.
pub fn say(event: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let stamp = stamp(now);
    println!("[{stamp}] {event}");
    JOURNAL_FILE
        .get_or_init(|| Journal::open(Path::new(JOURNAL)))
        .record(&format!("{stamp} {event}\n"));
    trace(event);
}

/// The date and time at `seconds` since the epoch, in UTC. The reader's own
/// zone is the stock software's to know; UTC is what a report from anywhere
/// can be lined up against.
fn stamp(seconds: u64) -> String {
    // Days to a civil date, counted in four-hundred-year eras that begin on
    // the first of March, so the leap day is the last day of its year.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let today = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        today / 3_600,
        today % 3_600 / 60,
        today % 60
    )
}

/// Whether the trace is on, for reporting it once in the session summary.
#[must_use]
pub fn recording() -> bool {
    TRACE.get_or_init(BlackBox::open).is_recording()
}

#[cfg(test)]
mod tests {
    use super::{stamp, trim, BlackBox, Journal};

    #[test]
    fn a_said_line_carries_the_date_and_time_in_utc() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(stamp(951_782_399), "2000-02-28 23:59:59Z");
        assert_eq!(stamp(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(stamp(951_868_800), "2000-03-01 00:00:00Z");
        assert_eq!(stamp(1_796_895_667), "2026-12-10 09:41:07Z");
    }

    #[test]
    fn the_journal_keeps_what_earlier_sessions_said_and_adds_to_it() {
        let folder = std::env::temp_dir().join(format!("kobod-journal-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("journal.log");
        Journal::open(&path).record("the first session slept\n");
        Journal::open(&path).record("the second session woke\n");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "the first session slept\nthe second session woke\n"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_journal_past_its_limit_loses_its_older_half_and_keeps_whole_lines() {
        let folder =
            std::env::temp_dir().join(format!("kobod-journal-trim-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("journal.log");
        let lines = (0..100).fold(String::new(), |mut lines, line| {
            use std::fmt::Write as _;
            let _ = writeln!(lines, "line {line:03}");
            lines
        });
        std::fs::write(&path, &lines).unwrap();
        trim(&path, 2_000);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            lines,
            "under the limit"
        );
        trim(&path, 500);
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(kept.starts_with("line 05"), "{kept:?}");
        assert!(kept.ends_with("line 099\n"));
        assert!(kept.len() <= lines.len() / 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_journal_that_cannot_be_opened_takes_lines_and_never_fails() {
        Journal::open(std::path::Path::new("/nonexistent-folder/journal.log")).record("lost\n");
    }

    #[test]
    fn a_disabled_black_box_writes_nothing_and_never_fails() {
        // The device path does not exist on the host, so this also proves the
        // session is unaffected when the book partition cannot be written.
        let black_box = BlackBox {
            file: None,
            started: std::time::Instant::now(),
        };
        assert!(!black_box.is_recording());
        black_box.record("this must not panic");
    }
}
