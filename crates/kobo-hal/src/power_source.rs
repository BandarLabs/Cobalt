//! Read-only external-power observations from the Linux power-supply ABI.
//! Unknown observations stay unknown; no device name implies a cable state.
use std::fs;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Observation {
    /// A cable supply online, or a battery that says it is charging. A
    /// battery that only says it is full counts when no cable supply can be
    /// read, and not otherwise. See [`read_from`].
    pub external: Option<bool>,
    /// A supply explicitly identified as USB reports online.
    /// This is cable power, not a claim that USB storage is mounted.
    pub usb: Option<bool>,
}

#[must_use]
pub fn read() -> Observation {
    read_from(Path::new("/sys/class/power_supply"))
}

/// Reads every supply under `root`.
///
/// A gauge at a hundred percent goes on reporting `Full` after the cable is
/// pulled, for as long as the charge stays there. Taken as external power,
/// that made a reader that had just been charged look plugged in for hours:
/// the power button and the idle timer were both refused as charging, and
/// the session ran on to its ceiling. The cable's own supply changes the
/// moment the cable does, so where one can be read it is believed and a full
/// battery adds nothing. Only a reader whose driver publishes no cable supply
/// at all still takes `Full` to mean a cable, as it always did.
#[must_use]
pub fn read_from(root: &Path) -> Observation {
    let Ok(entries) = fs::read_dir(root) else {
        return Observation::default();
    };
    let mut external = Vec::new();
    let mut usb = Vec::new();
    let mut full = false;
    let mut cable_read = false;
    for (index, entry) in entries.enumerate() {
        // A malformed fixture or driver must not turn polling into unbounded work.
        if index == 32 {
            return Observation::default();
        }
        let Ok(entry) = entry else {
            external.push(None);
            usb.push(None);
            continue;
        };
        let path = entry.path();
        match small_text(&path.join("type")).as_deref() {
            Some("Battery") => match small_text(&path.join("status")).as_deref() {
                Some("Charging") => external.push(Some(true)),
                Some("Full") => full = true,
                Some("Discharging" | "Not charging") => external.push(Some(false)),
                _ => external.push(None),
            },
            Some(kind) if kind == "USB" || kind.starts_with("USB_") => {
                let online = online(&path);
                cable_read |= online.is_some();
                external.push(online);
                usb.push(online);
            }
            Some("Mains" | "Wireless") => {
                let online = online(&path);
                cable_read |= online.is_some();
                external.push(online);
            }
            // An unreadable or unfamiliar supply cannot prove absence.
            _ => {
                external.push(None);
                usb.push(None);
            }
        }
    }
    if full {
        external.push(if cable_read { Some(false) } else { Some(true) });
    }
    Observation {
        external: any_observed(&external),
        usb: any_observed(&usb),
    }
}

fn small_text(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(65)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 64 {
        return None;
    }
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}
fn online(path: &Path) -> Option<bool> {
    match small_text(&path.join("online")).as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}
fn any_observed(values: &[Option<bool>]) -> Option<bool> {
    if values.contains(&Some(true)) {
        Some(true)
    } else if values.is_empty() || values.contains(&None) {
        None
    } else {
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attachment_and_unknown_states_do_not_depend_on_driver_names() {
        let root = std::env::temp_dir().join(format!("cobalt-power-source-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        assert_eq!(read_from(&root), Observation::default());
        let battery = root.join("first");
        fs::create_dir(&battery).unwrap();
        fs::write(battery.join("type"), "Battery\n").unwrap();
        fs::write(battery.join("status"), "Discharging\n").unwrap();
        assert_eq!(
            read_from(&root),
            Observation {
                external: Some(false),
                usb: None
            }
        );
        let port = root.join("another");
        fs::create_dir(&port).unwrap();
        fs::write(port.join("type"), "USB\n").unwrap();
        for (online, expected) in [
            ("0", Some(false)),
            ("1", Some(true)),
            ("bad", None),
            ("0", Some(false)),
            ("1", Some(true)),
        ] {
            fs::write(port.join("online"), online).unwrap();
            assert_eq!(
                read_from(&root),
                Observation {
                    external: expected,
                    usb: expected
                }
            );
        }
        fs::write(port.join("type"), "Mains\n").unwrap();
        assert_eq!(
            read_from(&root),
            Observation {
                external: Some(true),
                usb: None
            }
        );
        fs::remove_dir_all(port).unwrap();
        fs::write(battery.join("status"), "Unknown\n").unwrap();
        assert_eq!(read_from(&root), Observation::default());
        fs::write(battery.join("status"), "Full\n").unwrap();
        assert_eq!(read_from(&root).external, Some(true));
        fs::write(battery.join("type"), "B".repeat(65)).unwrap();
        assert_eq!(read_from(&root), Observation::default());
        fs::remove_dir_all(root).unwrap();
    }

    /// A full gauge says `Full` with or without a cable, so the cable's own
    /// supply is what says whether one is there.
    #[test]
    fn a_full_battery_with_the_cable_pulled_is_not_on_external_power() {
        let root =
            std::env::temp_dir().join(format!("cobalt-power-source-full-{}", std::process::id()));
        let _ignored = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let battery = root.join("battery");
        fs::create_dir(&battery).unwrap();
        fs::write(battery.join("type"), "Battery\n").unwrap();
        fs::write(battery.join("status"), "Full\n").unwrap();
        let port = root.join("usb");
        fs::create_dir(&port).unwrap();
        fs::write(port.join("type"), "USB\n").unwrap();

        fs::write(port.join("online"), "0\n").unwrap();
        assert_eq!(
            read_from(&root),
            Observation {
                external: Some(false),
                usb: Some(false)
            }
        );
        fs::write(port.join("online"), "1\n").unwrap();
        assert_eq!(
            read_from(&root),
            Observation {
                external: Some(true),
                usb: Some(true)
            }
        );
        // A cable supply that cannot be read proves nothing, and the full
        // battery is then all there is to go on.
        fs::write(port.join("online"), "bad\n").unwrap();
        assert_eq!(read_from(&root).external, Some(true));
        fs::remove_dir_all(root).unwrap();
    }
}
