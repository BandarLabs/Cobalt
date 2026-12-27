//! `kobod --apps`: the reader's own Store, asked by a computer over Wi-Fi.
//!
//! A computer could already change the apps on a reader plugged in by
//! cable, by running the Store's transaction against the mounted card, and
//! the reader's Store could install over Wi-Fi from the panel. A reader on
//! Wi-Fi and a computer beside it had nothing between them, so the Mac said
//! a cable was needed for something the reader does every day by itself.
//!
//! This is that something, started over the SSH login the computer already
//! has. Nothing is sent from the computer but a verb and an app id. The
//! reader fetches the signed catalog for the channel its own Settings chose,
//! checks it and the package against the key built into this program, asks
//! whether this Cobalt can run the package, and swaps it in with the same
//! transaction its Store and a browser link use. A package this refuses is
//! one the reader's Store would have refused, for the same reason, because
//! it is the same code.
//!
//! The session may be running beside this process, with its own Store or a
//! background update writing to the same folders. Both hold the store's lock
//! across processes, see [`crate::app_store::writing`], so the two never
//! write at once. An app that is open on the panel keeps running the copy
//! it was started from, which the session made when it opened it, and the
//! new version is the one that opens next time.
//!
//! The answer is one line of JSON on standard output, for success and for
//! failure alike, so the computer can tell a catalog it could not reach from
//! a package that did not verify without reading a sentence.

use std::path::Path;

use kobo_json::{ObjectBuilder, Value};
use kobo_protocol::{AppInfo, DeviceError, RemoteInstallOutcome, UpdateChannel};

use crate::app_store;

/// What `kobod --apps` takes.
pub const USAGE: &str = "usage: kobod --apps installed|available|install APP|remove APP";

/// The Cobalt this program is, which is the one that will run what it
/// installs.
const COBALT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Answers one verb for the installation at `root`, as the line to print.
///
/// # Errors
///
/// The line to print, when the verb failed. It carries the kind of failure
/// under `trouble` and the reason under `error`, and the caller prints it
/// all the same and exits with a failure.
pub fn command(root: &Path, arguments: &[String]) -> Result<String, String> {
    let channel = crate::autoupdate::preferences(root).channel;
    let answer = match arguments {
        [verb] if verb == "installed" => installed(root, channel),
        [verb] if verb == "available" => available(root, channel),
        [verb, id] if verb == "install" => checked(id).and_then(|id| install(root, channel, id)),
        [verb, id] if verb == "remove" => checked(id).and_then(|id| remove(root, channel, id)),
        _ => Err(Trouble::usage()),
    };
    answer
        .map(|value| value.to_json())
        .map_err(|trouble| trouble.json().to_json())
}

/// Why a verb did not do what it was asked, in the words the computer reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trouble {
    /// One word: `unreachable`, `integrity`, `missing`, `too_old`, `write`,
    /// `refused` or `usage`.
    pub kind: &'static str,
    pub error: String,
}

impl Trouble {
    fn usage() -> Self {
        Self {
            kind: "usage",
            error: USAGE.to_owned(),
        }
    }

    /// The Store's own error, sorted into what the computer can do about it.
    ///
    /// The runtime's errors are worded for the panel, and the computer has
    /// its own sentences for each kind, so only the kind and the runtime's
    /// short description travel.
    fn from(error: DeviceError, doing: &str) -> Self {
        let kind = match error {
            DeviceError::Unreachable | DeviceError::TimedOut => "unreachable",
            DeviceError::Integrity => "integrity",
            DeviceError::NotFound => "missing",
            DeviceError::InvalidInput => "refused",
            DeviceError::Backend | DeviceError::Authentication => "write",
        };
        Self {
            kind,
            error: format!("could not {doing}: {}", error.describe()),
        }
    }

    fn json(&self) -> Value {
        ObjectBuilder::new()
            .set("trouble", self.kind)
            .set("error", self.error.as_str())
            .build()
    }
}

/// An id an app can have, or the refusal of one it cannot. Checked here as
/// well as in the Store, so nothing else is read on the strength of it.
fn checked(id: &str) -> Result<&str, Trouble> {
    if kobo_protocol::valid_app_id(id) {
        Ok(id)
    } else {
        Err(Trouble {
            kind: "refused",
            error: "that is not an app id".to_owned(),
        })
    }
}

fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "stable",
        UpdateChannel::Beta => "beta",
    }
}

/// A count of bytes as JSON. Its exact value matters only up to the
/// megabyte, which a double holds for any card there will ever be.
#[allow(
    clippy::cast_precision_loss,
    reason = "a size shown to the nearest megabyte"
)]
fn bytes(count: u64) -> Value {
    Value::Number(count as f64)
}

fn text_or_null(value: Option<&str>) -> Value {
    value.map_or(Value::Null, Value::from)
}

/// The reader an answer is about: its Cobalt, its channel, and the room on
/// its card when that can be read.
fn reader_json(root: &Path, channel: UpdateChannel) -> Value {
    ObjectBuilder::new()
        .set("cobalt_version", COBALT_VERSION)
        .set("channel", channel_name(channel))
        .set(
            "free_bytes",
            kobo_abi::free_space(root).map_or(Value::Null, bytes),
        )
        .build()
}

/// One app as the computer lists it: the fields `kobo apps --json` gives
/// for a reader on a cable, and how large it is when the catalog says.
pub fn app_json(app: &AppInfo, size: Option<u64>) -> Value {
    ObjectBuilder::new()
        .set("id", app.id.as_str())
        .set("title", app.title.as_str())
        .set("label", app.label.as_str())
        .set("summary", app.summary.as_str())
        .set("version", app.version.as_str())
        .set(
            "installed_version",
            text_or_null(app.installed_version.as_deref()),
        )
        .set("update_available", app.has_update())
        .set(
            "minimum_cobalt_version",
            app.minimum_cobalt_version.as_str(),
        )
        .set(
            "runs_on_this_reader",
            kobo_app_store::cobalt_version_at_least(COBALT_VERSION, &app.minimum_cobalt_version),
        )
        .set("capabilities", app.capabilities.clone())
        .set("bytes", size.map_or(Value::Null, bytes))
        .build()
}

fn apps_json(apps: &[AppInfo], sizes: &[(String, u64)]) -> Value {
    Value::Array(
        apps.iter()
            .map(|app| {
                let size = sizes
                    .iter()
                    .find(|(id, _)| *id == app.id)
                    .map(|(_, size)| *size);
                app_json(app, size)
            })
            .collect(),
    )
}

/// What is installed, from the card alone. No network, and nothing is
/// written but the finish of a swap that was interrupted, which the reader
/// would make at its next listing anyway.
fn installed(root: &Path, channel: UpdateChannel) -> Result<Value, Trouble> {
    let apps = app_store::installed(root)
        .map_err(|error| Trouble::from(error, "read the apps on the reader"))?;
    let sizes = app_store::catalog_sizes(root, channel).unwrap_or_default();
    Ok(ObjectBuilder::new()
        .set("reader", reader_json(root, channel))
        .set("apps", apps_json(&apps, &sizes))
        .build())
}

/// The signed catalog for the reader's channel, fetched and checked now and
/// kept as the Store's own, each entry marked with the version the reader
/// has. Apps that are part of Cobalt are left out, as they are over a cable:
/// they come and go with the platform and no verb here can act on them.
fn available(root: &Path, channel: UpdateChannel) -> Result<Value, Trouble> {
    let mut apps = app_store::refresh(root, channel)
        .map_err(|error| Trouble::from(error, "fetch the app catalog"))?;
    apps.retain(|app| !kobo_app_store::is_public_reserved_app_id(&app.id));
    let sizes = app_store::catalog_sizes(root, channel).unwrap_or_default();
    Ok(ObjectBuilder::new()
        .set("reader", reader_json(root, channel))
        .set("apps", apps_json(&apps, &sizes))
        .build())
}

/// The version of `id` the reader has now, as its listing reads.
fn version_of(root: &Path, id: &str) -> Option<String> {
    app_store::installed(root)
        .ok()?
        .into_iter()
        .find(|app| app.id == id)
        .and_then(|app| app.installed_version)
}

/// The word an outcome is said with, which is the word `kobo apps install
/// --json` uses for it over a cable.
fn outcome_word(outcome: &RemoteInstallOutcome) -> &'static str {
    match outcome {
        RemoteInstallOutcome::Installed { .. } => "installed",
        RemoteInstallOutcome::Updated { .. } => "updated",
        RemoteInstallOutcome::AlreadyInstalled { .. } | RemoteInstallOutcome::Included { .. } => {
            "current"
        }
        RemoteInstallOutcome::Unavailable { .. } => "unavailable",
        RemoteInstallOutcome::RequiresCobalt { .. } => "too_old",
        RemoteInstallOutcome::None => "none",
    }
}

/// Installs or updates one app, deciding first exactly as a browser link
/// decides: refresh the catalog, find the app in it, ask whether this
/// Cobalt can run it and whether the copy on the card, checked byte for
/// byte, is already that version.
fn install(root: &Path, channel: UpdateChannel, id: &str) -> Result<Value, Trouble> {
    let _alone = app_store::writing(root);
    let before = version_of(root, id);
    let plan = app_store::prepare_remote_install(root, id, channel)
        .map_err(|error| Trouble::from(error, "fetch the app catalog"))?;
    match &plan.outcome {
        RemoteInstallOutcome::Unavailable { .. } => {
            return Err(Trouble {
                kind: "missing",
                error: format!("the {} catalog does not offer {id}", channel_name(channel)),
            })
        }
        RemoteInstallOutcome::RequiresCobalt {
            minimum_cobalt_version,
            ..
        } => {
            return Err(Trouble {
                kind: "too_old",
                error: format!(
                    "{id} needs Cobalt {minimum_cobalt_version} or newer, and the reader has \
                     {COBALT_VERSION}"
                ),
            })
        }
        _ => {}
    }
    if plan.install {
        app_store::install(root, id, channel)
            .map_err(|error| Trouble::from(error, &format!("install {id}")))?;
    }
    // Read back rather than assumed, so what the computer is told is what
    // the card now holds.
    let after = version_of(root, id);
    if plan.install && after.is_none() {
        return Err(Trouble {
            kind: "write",
            error: format!("{id} was written but does not read back as installed"),
        });
    }
    let title = app_store::installed(root)
        .ok()
        .and_then(|apps| apps.into_iter().find(|app| app.id == id))
        .map_or_else(|| id.to_owned(), |app| app.title);
    Ok(ObjectBuilder::new()
        .set("reader", reader_json(root, channel))
        .set("id", id)
        .set("title", title)
        .set("outcome", outcome_word(&plan.outcome))
        .set("version", text_or_null(after.as_deref()))
        .set("previous_version", text_or_null(before.as_deref()))
        .build())
}

/// Removes one app. Its data lives outside the package and stays.
fn remove(root: &Path, channel: UpdateChannel, id: &str) -> Result<Value, Trouble> {
    let _alone = app_store::writing(root);
    let title = app_store::installed(root)
        .ok()
        .and_then(|apps| apps.into_iter().find(|app| app.id == id))
        .map(|app| app.title);
    app_store::uninstall(root, id).map_err(|error| match error {
        DeviceError::NotFound => Trouble {
            kind: "missing",
            error: format!("{id} is not installed on this reader"),
        },
        DeviceError::InvalidInput => Trouble {
            kind: "refused",
            error: format!("{id} is part of Cobalt and cannot be removed on its own"),
        },
        other => Trouble::from(other, &format!("remove {id}")),
    })?;
    kobod::awake::removed(root, id);
    let left = app_store::installed(root)
        .map_err(|error| Trouble::from(error, "read the apps on the reader"))?;
    let sizes = app_store::catalog_sizes(root, channel).unwrap_or_default();
    Ok(ObjectBuilder::new()
        .set("reader", reader_json(root, channel))
        .set(
            "removed",
            ObjectBuilder::new()
                .set("id", id)
                .set("title", title.unwrap_or_else(|| id.to_owned())),
        )
        .set("apps", apps_json(&left, &sizes))
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobod-wifi-apps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch");
        root
    }

    #[test]
    fn a_verb_it_does_not_know_is_answered_with_its_usage_as_json() {
        let root = scratch("usage");
        let said = command(&root, &words(&["upgrade"])).unwrap_err();
        let value = kobo_json::parse(&said).expect("json");
        assert_eq!(value.get("trouble").and_then(Value::as_str), Some("usage"));
        assert!(value
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|error| error.contains("install APP")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_id_no_app_could_have_is_refused_before_anything_is_read() {
        let root = scratch("refused");
        for verb in ["install", "remove"] {
            let said = command(&root, &words(&[verb, "../bin"])).unwrap_err();
            let value = kobo_json::parse(&said).expect("json");
            assert_eq!(
                value.get("trouble").and_then(Value::as_str),
                Some("refused")
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_reader_with_no_apps_lists_none_and_says_which_cobalt_and_channel_it_has() {
        let root = scratch("empty");
        let said = command(&root, &words(&["installed"])).expect("listing");
        let value = kobo_json::parse(&said).expect("json");
        let reader = value.get("reader").expect("reader");
        assert_eq!(
            reader.get("cobalt_version").and_then(Value::as_str),
            Some(COBALT_VERSION)
        );
        assert_eq!(
            reader.get("channel").and_then(Value::as_str),
            Some("stable")
        );
        assert!(value
            .get("apps")
            .and_then(Value::as_array)
            .is_some_and(<[Value]>::is_empty));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn removing_an_app_that_is_not_there_is_said_to_be_missing() {
        let root = scratch("missing");
        let said = command(&root, &words(&["remove", "vault"])).unwrap_err();
        let value = kobo_json::parse(&said).expect("json");
        assert_eq!(
            value.get("trouble").and_then(Value::as_str),
            Some("missing")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_app_is_described_with_the_fields_a_cable_listing_gives() {
        let app = AppInfo {
            id: "vault".to_owned(),
            title: "Vault".to_owned(),
            label: "Vault".to_owned(),
            summary: "Keep notes.".to_owned(),
            version: "1.2.0".to_owned(),
            minimum_cobalt_version: "99.0.0".to_owned(),
            glyph: kobo_ui::Glyph::App,
            capabilities: vec!["network".to_owned()],
            installed_version: Some("1.1.0".to_owned()),
        };
        let value = app_json(&app, Some(700_000));
        assert_eq!(value.get("update_available"), Some(&Value::Bool(true)));
        assert_eq!(value.get("runs_on_this_reader"), Some(&Value::Bool(false)));
        assert_eq!(
            value.get("installed_version").and_then(Value::as_str),
            Some("1.1.0")
        );
        assert_eq!(value.get("bytes").and_then(Value::as_f64), Some(700_000.0));
        assert_eq!(
            value
                .get("capabilities")
                .and_then(Value::as_array)
                .map(<[Value]>::len),
            Some(1)
        );
    }

    #[test]
    fn every_store_error_travels_as_a_kind_the_computer_can_act_on() {
        let kind = |error| Trouble::from(error, "do it").kind;
        assert_eq!(kind(DeviceError::Unreachable), "unreachable");
        assert_eq!(kind(DeviceError::TimedOut), "unreachable");
        assert_eq!(kind(DeviceError::Integrity), "integrity");
        assert_eq!(kind(DeviceError::NotFound), "missing");
        assert_eq!(kind(DeviceError::InvalidInput), "refused");
        assert_eq!(kind(DeviceError::Backend), "write");
    }
}
