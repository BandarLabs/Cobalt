//! Single-use Qt 6 pilot. Never selected by --present or a normal release.
use kobo_hal::reader::{Reader, ReservedStatus, StatusDrain, HARDWARE_STATUS};
use kobo_profile::observation::{Observation, MAX_BYTES};
use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

pub(super) static REPORT: OnceLock<Observation> = OnceLock::new();

pub(super) fn launch() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new("/mnt/onboard/.adds/cobalt-tab");
    if fs::metadata(root.join("mode"))?.len() != 6 || fs::read(root.join("mode"))? != b"trial\n" {
        return Err("tab trial was not armed".into());
    }
    let report = root.join("report.json");
    if fs::metadata(&report)?.len() > MAX_BYTES as u64 {
        return Err("tab diagnostic is too large".into());
    }
    let previous = Observation::parse(&fs::read_to_string(report)?)?;
    // A failed attempt also consumes the trial. No automatic retries.
    File::options()
        .write(true)
        .create_new(true)
        .open(root.join("attempted"))?;
    REPORT.set(previous).map_err(|_| "already running")?;
    super::present_on_panel(Path::new("/mnt/onboard/.adds/cobalt/bin/kobo-launcher"))
}

fn fifo(firmware: &str) -> Result<&'static str, String> {
    match firmware.split('.').next() {
        Some("5") => Ok(HARDWARE_STATUS),
        Some("6") => Ok("/run/kobo/udev/fifo"),
        _ => Err("no event pipe for this firmware".into()),
    }
}

pub(super) fn prepare(reader: &Reader) -> Result<Option<ReservedStatus>, String> {
    let Some(report) = REPORT.get() else {
        return Ok(None);
    };
    let firmware = report
        .snapshot
        .identity
        .firmware_version
        .as_deref()
        .unwrap_or_default();
    let path = fifo(firmware)?;
    if kobo_hal::battery::read().is_none_or(|b| b.percent < 30) {
        return Err("charge to at least 30% before a trial".into());
    }
    // Wait for a confirmed boot. Never change the counter from Cobalt.
    let counter = Command::new("/usr/bin/bootcount-ctl")
        .arg("verify")
        .output()
        .map_err(|e| format!("read boot counter: {e}"))?;
    if !counter.status.success() || counter.stdout.trim_ascii() != b"0" {
        return Err(format!(
            "stock boot not confirmed, refusing takeover (verify returned {}, output {:?})",
            counter.status,
            String::from_utf8_lossy(&counter.stdout[..counter.stdout.len().min(64)])
        ));
    }
    Reader::find_supervisor().map_err(|e| format!("watchdog: {e}"))?;
    if reader.environment("DBUS_SESSION_BUS_ADDRESS").is_none()
        || !Path::new("/sbin/reboot").is_file()
    {
        return Err("no session bus or reboot tool".into());
    }
    StatusDrain::reserve(Path::new(path))
        .map(Some)
        .ok_or_else(|| format!("cannot reserve hardware FIFO {path}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn select_only_one_event_pipe() {
        assert_eq!(
            super::fifo("5.0.0").unwrap(),
            "/tmp/nickel-hardware-status"
        );
        assert_eq!(super::fifo("6.0.0").unwrap(), "/run/kobo/udev/fifo");
        assert!(super::fifo("4.0.0").is_err());
    }
}
