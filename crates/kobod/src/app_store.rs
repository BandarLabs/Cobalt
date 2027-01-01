//! Runtime-owned public application catalog and atomic app transactions.
#![allow(dead_code)]

use kobo_app_store::{
    parse_installable_bundle, verify, Catalog, DetachedSignature, Ed25519PublicKey, Manifest,
};
use kobo_protocol::{AppInfo, DeviceError, RemoteInstallOutcome, UpdateChannel};
use kobo_ui::Glyph;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

// Each channel publishes two signed catalogs. This runtime reads the one that
// names every application's own mark, `kobo_app_store::CATALOG_FILE`. The
// other, `kobo_app_store::EARLIER_CATALOG_FILE`, is what runtimes up to 0.3.33
// read; this one reads it only when the channel has no newer file, which is a
// channel last published before there were two.
pub const CATALOG_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog-v2.json";
pub const CATALOG_SIGNATURE_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog-v2.json.sig";
pub const BETA_CATALOG_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog-beta/cobalt-app-catalog-v2.json";
pub const BETA_CATALOG_SIGNATURE_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog-beta/cobalt-app-catalog-v2.json.sig";
pub const EARLIER_CATALOG_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog.json";
pub const EARLIER_CATALOG_SIGNATURE_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog.json.sig";
pub const EARLIER_BETA_CATALOG_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog-beta/cobalt-app-catalog.json";
pub const EARLIER_BETA_CATALOG_SIGNATURE_URL: &str =
    "https://github.com/BandarLabs/Cobalt/releases/download/app-catalog-beta/cobalt-app-catalog.json.sig";

const CATALOG_LIMIT: u32 = 512 * 1024;
const SIGNATURE_LIMIT: u32 = 1024;
const UNINSTALLED_SUFFIX: &str = "uninstalled";

struct BuiltinApp {
    id: &'static str,
    title: &'static str,
    label: &'static str,
    summary: &'static str,
    version: &'static str,
    glyph: Glyph,
    capabilities: &'static [&'static str],
}

const MANAGED_BUILTINS: &[BuiltinApp] = &[
    BuiltinApp {
        id: "audiobook",
        title: "Audiobook Studio",
        label: "Audiobooks",
        summary: "Research, narrate and play an original audiobook about any topic.",
        version: "1.0.0",
        glyph: Glyph::Headphones,
        // `bluetooth-control` is here because the player this application
        // opens is `kobo_sdk::audio::AudioPlayer`, and the Clara BW has no
        // speaker: when no audio device is connected, Play shows the
        // component's own picker, which scans, pairs and connects. Those are
        // `bluetooth-control` requests made on the application's behalf, so
        // declaring only `bluetooth-audio` left Play refused the moment a
        // reader had nothing paired -- which is every reader, the first time.
        capabilities: &["network", "audio", "bluetooth-audio", "bluetooth-control"],
    },
    BuiltinApp {
        id: "brief",
        title: "Daily Brief",
        label: "Daily Brief",
        summary: "Read a daily news brief.",
        version: "1.0.0",
        glyph: Glyph::Sunrise,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: kobo_protocol::WEB_BROWSER,
        title: "Browse",
        label: "Browse",
        summary: "Read web pages and follow links.",
        version: "0.1.0",
        glyph: Glyph::Globe,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "chat",
        title: "Chat",
        label: "Chat",
        summary: "Ask a question and read the answer.",
        version: "1.0.0",
        glyph: Glyph::Chat,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "gallery",
        title: "Components",
        label: "Components",
        summary: "See every Cobalt UI component on the device.",
        version: "1.0.0",
        glyph: Glyph::Chart,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "gutenbird",
        title: "Gutenbird",
        label: "Gutenbird",
        summary: "Read free books from Project Gutenberg.",
        version: "1.0.0",
        glyph: Glyph::BookDownload,
        capabilities: &["network", "frontlight-control"],
    },
    BuiltinApp {
        id: "hn",
        title: "Hacker News",
        label: "Hacker News",
        summary: "Read Hacker News stories and comments.",
        version: "1.0.0",
        glyph: Glyph::News,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "magnet",
        title: "Magnet",
        label: "Magnet",
        summary: "Find the reader's hall sensor with a magnet.",
        version: "1.0.0",
        glyph: Glyph::Magnet,
        capabilities: &["cover-sensor"],
    },
    BuiltinApp {
        id: "rss",
        title: "Feeds",
        label: "Feeds",
        summary: "Follow feeds and read their articles.",
        version: "1.0.0",
        glyph: Glyph::Rss,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "sidekick",
        title: "Sidekick",
        label: "Sidekick",
        summary: "Approve or deny what your coding agents ask to run.",
        version: "1.0.0",
        glyph: Glyph::Key,
        capabilities: &["network"],
    },
    BuiltinApp {
        id: "tictactoe",
        title: "Tic-tac-toe",
        label: "Tic-tac-toe",
        summary: "Play tic-tac-toe with two players.",
        version: "1.0.0",
        glyph: Glyph::NoughtsCrosses,
        capabilities: &[],
    },
    BuiltinApp {
        id: "todo",
        title: "Todo",
        label: "Todo",
        summary: "Keep a to-do list.",
        version: "1.0.0",
        glyph: Glyph::Checklist,
        capabilities: &[],
    },
];

const SYSTEM_APPS: &[BuiltinApp] = &[
    BuiltinApp {
        id: "books",
        title: "Books",
        label: "Books",
        summary: "The documents already on this device.",
        version: env!("CARGO_PKG_VERSION"),
        glyph: Glyph::Book,
        // The network is for Sync on the Articles shelf, which asks the
        // computer paired with this reader for articles waiting there.
        capabilities: &["library", "network"],
    },
    BuiltinApp {
        id: "settings",
        title: "Settings",
        label: "Settings",
        summary: "Connect Wi-Fi, manage hardware and update the Cobalt platform.",
        version: env!("CARGO_PKG_VERSION"),
        glyph: Glyph::Settings,
        capabilities: &[
            "network",
            "battery-read",
            "frontlight-control",
            "bluetooth-control",
            "wifi-control",
        ],
    },
    BuiltinApp {
        id: "terminal",
        title: "Terminal",
        label: "Terminal",
        summary: "A shell on the panel, with keys that send rather than collect.",
        version: env!("CARGO_PKG_VERSION"),
        glyph: Glyph::Terminal,
        capabilities: &["shell"],
    },
];

/// Downloads, verifies, and atomically caches one channel's catalog.
///
/// # Errors
///
/// Returns a bounded device error when fetching, verification, parsing, or
/// cache activation fails.
pub fn refresh(root: &Path, channel: UpdateChannel) -> Result<Vec<AppInfo>, DeviceError> {
    let key = public_key()?;
    refresh_channel_with(root, channel, &key, |url, maximum| {
        kobo_net::fetch(url, maximum).map_err(network_error)
    })
}

/// Reads the last verified catalog for one channel.
///
/// # Errors
///
/// Returns a bounded device error when the cache or an installed package is
/// absent, malformed, or cannot be read.
pub fn catalog(root: &Path, channel: UpdateChannel) -> Result<Vec<AppInfo>, DeviceError> {
    let key = public_key()?;
    catalog_using(root, channel, &key)
}

/// Reads a verified catalog with an explicit host-fixture trust key.
/// Device callers use [`catalog`] and its built-in release key.
///
/// # Errors
/// Returns a bounded error for an invalid cache or installation.
pub fn catalog_using(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
) -> Result<Vec<AppInfo>, DeviceError> {
    match read_channel_catalog(root, channel, key) {
        Ok(catalog) => catalog_info(root, &catalog, key),
        Err(DeviceError::NotFound) => local_catalog_info(root, key),
        Err(error) => Err(error),
    }
}

/// How many bytes each application in the cached catalog occupies once it is
/// installed, by id.
///
/// The listing the Store draws from carries no sizes, because the panel has
/// never needed one: the reader installs and finds out. A computer about to
/// write to a mounted reader can do better and say beforehand that something
/// will not fit, and the size it needs is the binary's, which the signed
/// manifest in the catalog already states.
///
/// # Errors
///
/// As [`catalog_using`], except that a channel with no cached catalog is an
/// error here: there is nothing to read sizes from.
pub fn catalog_sizes_using(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
) -> Result<Vec<(String, u64)>, DeviceError> {
    Ok(read_channel_catalog(root, channel, key)?
        .entries()
        .iter()
        .map(|entry| {
            (
                entry.manifest().id().to_owned(),
                entry.manifest().binary_bytes(),
            )
        })
        .collect())
}

/// [`catalog_sizes_using`] with Cobalt's built-in release key, for the
/// reader answering a computer that asked over Wi-Fi.
///
/// # Errors
///
/// As [`catalog_sizes_using`].
pub fn catalog_sizes(
    root: &Path,
    channel: UpdateChannel,
) -> Result<Vec<(String, u64)>, DeviceError> {
    catalog_sizes_using(root, channel, &public_key()?)
}

/// Lists every installed Store application whose signed manifest verifies.
///
/// This is what the launcher draws its first screen from, so it checks the
/// signature, the canonical manifest and the binary's length, and leaves the
/// binary's bytes to launch, which hashes exactly what it runs. Hashing every
/// installed binary here held the launcher's first frame behind megabytes of
/// reads and hashing on a single core, and did it twice, on every start and
/// every return to the launcher.
///
/// # Errors
///
/// Returns a bounded device error when installed metadata cannot be verified.
pub fn installed(root: &Path) -> Result<Vec<AppInfo>, DeviceError> {
    let key = public_key()?;
    installed_with_key(root, &key, Check::Listing)
}

/// Lists installed applications using an explicitly supplied trust key.
///
/// This is intended for isolated host fixtures. Device code should use
/// [`installed`], which always selects Cobalt's built-in release key.
///
/// # Errors
///
/// Returns a bounded device error when installed metadata cannot be verified.
pub fn installed_using(root: &Path, key: &Ed25519PublicKey) -> Result<Vec<AppInfo>, DeviceError> {
    installed_with_key(root, key, Check::Listing)
}

/// How much of an installed package to verify before believing it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Check {
    /// Signature, canonical manifest and binary bytes. Launch relies on it,
    /// and so does every install decision: a binary that no longer matches
    /// its manifest must not be taken for the installed version, or the
    /// install meant to repair it would be skipped as already done.
    Full,
    /// Signature, canonical manifest and binary length, for showing what is
    /// installed. Nothing is run on the strength of it.
    Listing,
}

fn installed_with_key(
    root: &Path,
    key: &Ed25519PublicKey,
    check: Check,
) -> Result<Vec<AppInfo>, DeviceError> {
    let mut entries = installed_manifests_checked(root, key, check)?
        .into_iter()
        .map(|manifest| manifest_info(&manifest, Some(manifest.version())))
        .collect::<Vec<_>>();
    let installed_ids = entries
        .iter()
        .map(|entry| entry.id.clone())
        .collect::<BTreeSet<_>>();
    for app in MANAGED_BUILTINS {
        if !installed_ids.contains(app.id) && builtin_is_installed(root, app.id)? {
            entries.push(builtin_info(app));
        }
    }
    sort_info(&mut entries);
    Ok(entries)
}

/// Installs or updates one application from a verified channel cache.
///
/// # Errors
///
/// Returns a bounded device error when the identity, catalog, package,
/// signature, digest, or atomic transaction is invalid.
pub fn install(root: &Path, id: &str, channel: UpdateChannel) -> Result<(), DeviceError> {
    Download::default().install(root, id, channel)
}

/// Allocated before waiting for the write lock, so a queued install has
/// its own cancellation and can never report another transfer's progress.
#[derive(Default)]
pub struct Download {
    arrived: AtomicU32,
    total: AtomicU32,
    stopped: AtomicBool,
}

/// How many parts an application comes in. Each is asked for on its own, so
/// this is how often the bar on the page can move, and more would spend the
/// time asking.
const PIECES: u32 = 8;
/// The least there is any use in asking for on its own.
const LEAST_PIECE: u32 = 256 * 1024;

impl Download {
    /// Installs one package with an independent stop flag.
    ///
    /// # Errors
    ///
    /// Returns a device error if stopped or if fetching, verification or installation fails.
    pub fn install(
        &self,
        root: &Path,
        id: &str,
        channel: UpdateChannel,
    ) -> Result<(), DeviceError> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(network_error(kobo_protocol::TaskError::TimedOut));
        }
        install_channel_with(root, id, channel, &public_key()?, |url, size| {
            let parts = self.in_pieces(size, |offset, most| {
                kobo_net::fetch_from_controlled(
                    url,
                    offset,
                    most,
                    None,
                    &[],
                    kobo_net::RequestOptions::default(),
                    &self.stopped,
                )
            });
            self.finish_download(parts, || {
                kobo_net::fetch_controlled(url, size, &self.stopped)
            })
            .map_err(network_error)
        })
    }

    // A server may only support whole files. Stop applies to both transports,
    // including a successful last read racing the cancellation.
    fn finish_download(
        &self,
        parts: Result<Vec<u8>, kobo_protocol::TaskError>,
        whole: impl FnOnce() -> Result<Vec<u8>, kobo_protocol::TaskError>,
    ) -> Result<Vec<u8>, kobo_protocol::TaskError> {
        let result = match parts {
            Err(_) if !self.stopped.load(Ordering::SeqCst) => whole(),
            other => other,
        };
        if self.stopped.load(Ordering::SeqCst) {
            Err(kobo_protocol::TaskError::TimedOut)
        } else {
            result
        }
    }

    /// How much of the application on its way is here, of how much.
    #[must_use]
    pub fn arrived(&self) -> (u32, u32) {
        let of = self.total.load(Ordering::SeqCst);
        (self.arrived.load(Ordering::SeqCst).min(of), of)
    }

    /// Gives up the download that is running. One that is complete is installed.
    pub fn stop_install(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// Fetches `size` bytes a piece at a time and says after each how far it is.
    fn in_pieces(
        &self,
        size: u32,
        mut fetch: impl FnMut(u32, u32) -> Result<Vec<u8>, kobo_protocol::TaskError>,
    ) -> Result<Vec<u8>, kobo_protocol::TaskError> {
        let piece = size.div_ceil(PIECES).max(LEAST_PIECE);
        self.total.store(size, Ordering::SeqCst);
        let mut package = Vec::new();
        loop {
            let here = u32::try_from(package.len()).unwrap_or(size).min(size);
            self.arrived.store(here, Ordering::SeqCst);
            if here == size {
                return Ok(package);
            }
            if self.stopped.load(Ordering::SeqCst) {
                return Err(kobo_protocol::TaskError::TimedOut);
            }
            let more = fetch(here, piece.min(size - here))?;
            if more.is_empty() {
                return Err(kobo_protocol::TaskError::Unreachable);
            }
            package.extend_from_slice(&more);
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteInstallPlan {
    pub outcome: RemoteInstallOutcome,
    pub install: bool,
}

/// Plans a browser-requested install after refreshing its signed catalog.
///
/// # Errors
///
/// Returns a bounded device error when the catalog cannot be fetched,
/// verified, parsed, or cached.
pub fn prepare_remote_install(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
) -> Result<RemoteInstallPlan, DeviceError> {
    let key = public_key()?;
    prepare_remote_install_channel_with(root, id, channel, &key, |url, maximum| {
        kobo_net::fetch(url, maximum).map_err(network_error)
    })
}

#[cfg(test)]
fn prepare_remote_install_with(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<RemoteInstallPlan, DeviceError> {
    prepare_remote_install_channel_with(root, id, UpdateChannel::Stable, key, fetch)
}

fn prepare_remote_install_channel_with(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    mut fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<RemoteInstallPlan, DeviceError> {
    if !kobo_protocol::valid_app_id(id) || kobo_app_store::is_public_reserved_app_id(id) {
        return Err(DeviceError::InvalidInput);
    }
    let (json, signature) = fetch_catalog(channel, &mut fetch)?;
    let catalog = verify_catalog(&json, &signature, key)?;
    write_channel_catalog_cache(root, channel, &json, &signature)?;
    let Some(entry) = catalog
        .entries()
        .iter()
        .find(|entry| entry.manifest().id() == id)
    else {
        return Ok(RemoteInstallPlan {
            outcome: RemoteInstallOutcome::Unavailable { id: id.to_owned() },
            install: false,
        });
    };
    if !kobo_app_store::cobalt_version_at_least(
        env!("CARGO_PKG_VERSION"),
        entry.manifest().minimum_cobalt_version(),
    ) {
        return Ok(RemoteInstallPlan {
            outcome: RemoteInstallOutcome::RequiresCobalt {
                id: id.to_owned(),
                minimum_cobalt_version: entry.manifest().minimum_cobalt_version().to_owned(),
            },
            install: false,
        });
    }

    let current = installed_version(root, id, key)?;
    if current.as_deref() == Some(entry.manifest().version()) {
        let included = managed_builtin(id).is_some()
            && builtin_is_installed(root, id)?
            && !safe_directory(&apps_root(root).join(id))?;
        return Ok(RemoteInstallPlan {
            outcome: if included {
                RemoteInstallOutcome::Included { id: id.to_owned() }
            } else {
                RemoteInstallOutcome::AlreadyInstalled { id: id.to_owned() }
            },
            install: false,
        });
    }
    if current.is_some() && !manifest_info(entry.manifest(), current.as_deref()).has_update() {
        return Ok(RemoteInstallPlan {
            outcome: RemoteInstallOutcome::AlreadyInstalled { id: id.to_owned() },
            install: false,
        });
    }
    Ok(RemoteInstallPlan {
        outcome: if current.is_some() {
            RemoteInstallOutcome::Updated { id: id.to_owned() }
        } else {
            RemoteInstallOutcome::Installed { id: id.to_owned() }
        },
        install: true,
    })
}

/// Plans the same signed-catalog install used by browser links, with an
/// explicit transport and trust key for an isolated acceptance fixture.
///
/// # Errors
///
/// Returns a bounded device error when the fixture transport, catalog
/// verification, parsing, or cache activation fails.
pub fn prepare_remote_install_using(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<RemoteInstallPlan, DeviceError> {
    prepare_remote_install_channel_with(root, id, channel, key, fetch)
}

#[must_use]
pub fn manages_builtin(id: &str) -> bool {
    managed_builtin(id).is_some()
}

#[must_use]
pub fn builtin_declared(id: &str) -> Option<kobo_policy::Declared> {
    let app = managed_builtin(id)?;
    kobo_policy::Declared::parse(app.capabilities.iter().copied()).ok()
}

/// The name the launcher sets under the tile of an application that ships
/// with the platform, for anything else of the runtime's that has to name a
/// running application the way its owner knows it.
#[must_use]
pub fn builtin_label(id: &str) -> Option<&'static str> {
    MANAGED_BUILTINS
        .iter()
        .chain(SYSTEM_APPS)
        .find(|app| app.id == id)
        .map(|app| app.label)
}

/// Atomically removes one installed package while preserving application data.
///
/// What an application keeps off the card is not kept. The key to it goes
/// here, and the reader clears the place itself.
///
/// # Errors
///
/// Returns a bounded device error for an invalid identity, missing package,
/// unsafe filesystem object, or failed transaction.
pub fn uninstall(root: &Path, id: &str) -> Result<(), DeviceError> {
    uninstall_using(root, id, &public_key()?)
}

/// Removes an application using an explicitly supplied trust key.
///
/// Application state is intentionally outside the installed package
/// directory and is not removed.
///
/// # Errors
///
/// Returns a bounded device error for an invalid identity, missing package,
/// failed verification, unsafe filesystem object, or failed transaction.
pub fn uninstall_using(root: &Path, id: &str, key: &Ed25519PublicKey) -> Result<(), DeviceError> {
    if !kobo_protocol::valid_app_id(id) || kobo_app_store::is_public_reserved_app_id(id) {
        return Err(DeviceError::InvalidInput);
    }
    recover_interrupted_transaction(root, id, key)?;
    let apps = apps_root(root);
    let current = apps.join(id);
    let has_current = safe_directory(&current)?;
    let has_builtin = managed_builtin(id).is_some() && builtin_is_installed(root, id)?;
    if !has_current && !has_builtin {
        return Err(DeviceError::NotFound);
    }
    fs::create_dir_all(&apps).map_err(|_| DeviceError::Backend)?;
    sync_directory(root)?;
    // First, so that no removal is ever finished with the mark left behind.
    // One that fails after this has signed somebody out, which can be put
    // right by signing in.
    remove_private_marks(root, id)?;
    remove_directory(&apps.join(format!("{id}.prev")))?;
    let removed = apps.join(format!("{id}.removed"));
    remove_directory(&removed)?;
    let tombstone = apps.join(format!("{id}.{UNINSTALLED_SUFFIX}"));
    remove_file(&tombstone)?;
    if has_current {
        rename_synced(&current, &removed, &apps)?;
    }
    if write_synced(&tombstone, b"committed\n")
        .and_then(|()| sync_directory(&apps))
        .is_err()
    {
        let _ignored = remove_file(&tombstone);
        if has_current {
            let _ignored = rename_synced(&removed, &current, &apps);
        }
        return Err(DeviceError::Backend);
    }
    // USB, Wi-Fi and the reader all commit removal here. A reinstall
    // should ask before keeping the reader awake again.
    crate::awake::removed(root, id);
    // The absence of the current directory is now the durable commit. Cleanup
    // can be retried later and must never roll a partially deleted app back.
    let _ignored = remove_directory(&removed);
    Ok(())
}

/// Resolves an application binary after verifying its installed package.
///
/// # Errors
///
/// Returns a description when the identity is invalid, package is absent, or
/// installed metadata, signature, or binary bytes fail verification.
pub fn resolve(root: &Path, id: &str) -> Result<PathBuf, String> {
    let key = public_key().map_err(|error| format!("read app signing key: {error:?}"))?;
    resolve_using(root, id, &key)
}

/// Resolves a launchable application, preferring a verified Store package and
/// otherwise selecting a platform-owned built-in.
///
/// A committed uninstall tombstone always wins over the built-in fallback.
///
/// # Errors
///
/// Returns a description when the identity is invalid, a Store package fails
/// verification, the application was removed, or no executable exists.
pub fn resolve_launch(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !kobo_protocol::valid_app_id(id) || id == "kobod" {
        return Err(format!("{id:?} is not a valid application identity"));
    }
    let key = public_key().map_err(|error| format!("read app signing key: {error:?}"))?;
    if !kobo_app_store::is_public_reserved_app_id(id) {
        recover_interrupted_transaction(root, id, &key)
            .map_err(|error| format!("recover application {id}: {error:?}"))?;
        if is_uninstalled(root, id)
            .map_err(|error| format!("read application {id} state: {error:?}"))?
        {
            return Err(format!("no application named {id} is installed"));
        }
        let directory = apps_root(root).join(id);
        if safe_directory(&directory)
            .map_err(|error| format!("read application {id}: {error:?}"))?
        {
            let manifest = read_installed_or_kept(root, &directory, id, &key)
                .map_err(|error| format!("installed application {id} is invalid: {error:?}"))?;
            return Ok(app_binary(root, manifest.id()));
        }
    }
    let builtin = builtin_binary(root, id);
    if safe_regular_file(&builtin)
        .map_err(|error| format!("read built-in application {id}: {error:?}"))?
    {
        return Ok(builtin);
    }
    Err(format!("no application named {id} is installed"))
}

/// Resolves and re-verifies an installed application with an explicit key.
///
/// # Errors
///
/// Returns a description when the identity is invalid, package is absent, or
/// installed metadata, signature, or binary bytes fail verification.
pub fn resolve_using(root: &Path, id: &str, key: &Ed25519PublicKey) -> Result<PathBuf, String> {
    resolve_checked(root, id, key, Check::Full)
}

/// Picks the binary to open, checking only what the listing checks.
///
/// For the runtime's own launches, which never run the path this returns:
/// they hand it to [`admit`], which reads the binary once and verifies those
/// bytes before they go into the jail. Verifying them here as well was a
/// second full read and hash of every binary opened.
///
/// # Errors
///
/// As [`resolve`], except that a binary of the right length with the wrong
/// bytes is left for [`admit`] to refuse.
pub fn resolve_listed(root: &Path, id: &str) -> Result<PathBuf, String> {
    let key = public_key().map_err(|error| format!("read app signing key: {error:?}"))?;
    resolve_checked(root, id, &key, Check::Listing)
}

fn resolve_checked(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
    check: Check,
) -> Result<PathBuf, String> {
    if !kobo_protocol::valid_app_id(id) {
        return Err(format!("{id:?} is not a valid application identity"));
    }
    recover_interrupted_transaction(root, id, key)
        .map_err(|error| format!("recover application {id}: {error:?}"))?;
    if is_uninstalled(root, id)
        .map_err(|error| format!("read application {id} state: {error:?}"))?
    {
        return Err(format!("no application named {id} is installed"));
    }
    let directory = apps_root(root).join(id);
    if safe_directory(&directory).map_err(|error| format!("read application {id}: {error:?}"))? {
        let manifest = match check {
            Check::Full => read_installed_or_kept(root, &directory, id, key),
            Check::Listing => read_listed_manifest(&directory, id, key),
        }
        .map_err(|error| format!("installed application {id} is invalid: {error:?}"))?;
        return Ok(app_binary(root, manifest.id()));
    }
    let builtin = builtin_binary(root, id);
    if managed_builtin(id).is_some() && builtin.is_file() {
        return Ok(builtin);
    }
    Err(format!("no application named {id} is installed"))
}

/// An installed Store application, verified from the bytes that will run.
pub struct Admitted {
    /// The capabilities its signed manifest declares, and nothing more.
    pub declared: kobo_policy::Declared,
    /// The name the launcher sets under its tile, from the same manifest.
    pub label: String,
}

/// Checks the signed application while copying it into a fresh, private
/// jail. Only the caller can make the staged file executable, after success.
/// Host runs without a jail pass no destination.
///
/// # Errors
///
/// Fails if the application cannot be verified or staged.
pub fn admit(root: &Path, id: &str, stage: Option<&Path>) -> Result<Admitted, String> {
    let key = public_key().map_err(|error| format!("read app signing key: {error:?}"))?;
    admit_using(root, id, &key, stage)
}

enum AdmissionError {
    Installed(DeviceError),
    Sandbox(std::io::Error),
}

/// Browse is about 50 MB. Reading into a Vec held a second copy of the
/// entire program while writing it into the memory-backed jail.
fn stage_binary(
    path: &Path,
    manifest: &Manifest,
    stage: Option<&Path>,
) -> Result<(), AdmissionError> {
    use std::io::Read as _;
    use AdmissionError::{Installed, Sandbox};
    let source = |err| Installed(installed_component_read_error(&err));
    let mut input = fs::File::open(path).map_err(source)?;
    let mut output = stage.map(fs::File::create).transpose().map_err(Sandbox)?;
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut left = manifest.binary_bytes();
    let mut buffer = [0; 8192];
    while left > 0 {
        let count = usize::try_from(left)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let chunk = &mut buffer[..count];
        input.read_exact(chunk).map_err(source)?;
        digest.update(chunk);
        if let Some(file) = &mut output {
            file.write_all(chunk).map_err(Sandbox)?;
        }
        left -= count as u64;
    }
    if input.read(&mut buffer[..1]).map_err(source)? != 0
        || kobo_net::sha256::hex(&digest.finish()) != manifest.binary_sha256().as_str()
    {
        return Err(Installed(DeviceError::Integrity));
    }
    Ok(())
}

fn admit_using(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
    stage: Option<&Path>,
) -> Result<Admitted, String> {
    if !kobo_protocol::valid_app_id(id) || kobo_app_store::is_public_reserved_app_id(id) {
        return Err(format!("{id:?} is not an installable application identity"));
    }
    recover_interrupted_transaction(root, id, key)
        .map_err(|error| format!("recover application {id}: {error:?}"))?;
    let directory = apps_root(root).join(id);
    if !safe_directory(&directory).map_err(|error| format!("read application {id}: {error:?}"))? {
        return Err(format!("no application named {id} is installed"));
    }
    let invalid = |error| match error {
        AdmissionError::Installed(error) => {
            format!("installed application {id} is invalid: {error:?}")
        }
        AdmissionError::Sandbox(error) => format!("write {id} into sandbox: {error}"),
    };
    let read = || -> Result<Admitted, AdmissionError> {
        let manifest =
            read_signed_manifest(&directory, id, key).map_err(AdmissionError::Installed)?;
        stage_binary(&app_binary(root, id), &manifest, stage)?;
        Ok(Admitted {
            declared: manifest.declared_capabilities().clone(),
            label: manifest.short_label().to_owned(),
        })
    };
    match read() {
        Ok(admitted) => Ok(admitted),
        // A full jail is no reason to roll back a working installation.
        Err(error @ AdmissionError::Sandbox(_)) => Err(invalid(error)),
        // The bytes are wrong under the right length, or would not be read
        // at all, neither of which recovery looks for. The version an update
        // kept is run instead when it verifies, so a binary that rotted on
        // the card costs the owner one version and not the application. With
        // no such copy the first failure is what is reported.
        Err(failure) => {
            let restored = {
                let _alone = swapping(root, Making::Find);
                restore_kept_copy(root, id, key)
            };
            match restored {
                Ok(true) => read().map_err(invalid),
                _ => Err(invalid(failure)),
            }
        }
    }
}

#[cfg(test)]
fn refresh_with(
    root: &Path,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<Vec<AppInfo>, DeviceError> {
    refresh_channel_with(root, UpdateChannel::Stable, key, fetch)
}

fn refresh_channel_with(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<Vec<AppInfo>, DeviceError> {
    refresh_using_fault(root, channel, key, fetch, None)
}

/// A host-injected write failure, applied only after normal verification.
/// Real filesystem failures continue to use the same bounded backend error.
#[derive(Clone, Copy, Debug)]
pub enum AppWriteFault {
    NoRoom,
}

/// The normal refresh transaction with an explicit host-fixture write fault.
///
/// # Errors
/// As [`refresh_using`]; a write fault preserves the previous verified cache.
pub fn refresh_using_fault(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    mut fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
    fault: Option<AppWriteFault>,
) -> Result<Vec<AppInfo>, DeviceError> {
    let (json, signature) = fetch_catalog(channel, &mut fetch)?;
    let catalog = verify_catalog(&json, &signature, key)?;
    if fault.is_some() {
        return Err(DeviceError::Backend);
    }
    write_channel_catalog_cache(root, channel, &json, &signature)?;
    catalog_info(root, &catalog, key)
}

/// Fetches and atomically caches a signed catalog through an explicit
/// transport and trust key. This is the runtime path used by mock acceptance
/// runs; it does not weaken or replace device trust.
///
/// # Errors
///
/// Returns a bounded device error when fetching, verification, parsing, or
/// cache activation fails.
pub fn refresh_using(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<Vec<AppInfo>, DeviceError> {
    refresh_channel_with(root, channel, key, fetch)
}

#[cfg(test)]
fn install_with(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<(), DeviceError> {
    install_channel_with(root, id, UpdateChannel::Stable, key, fetch)
}

fn install_channel_with(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<(), DeviceError> {
    install_using_fault(root, id, channel, key, fetch, None)
}

/// The normal install transaction with an explicit host-fixture write fault.
///
/// # Errors
/// As [`install_using`]. Verification precedes injection; an injected fault
/// never activates the candidate or removes the current installation.
pub fn install_using_fault(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
    fault: Option<AppWriteFault>,
) -> Result<(), DeviceError> {
    install_transaction(
        root,
        id,
        channel,
        key,
        env!("CARGO_PKG_VERSION"),
        fetch,
        fault,
    )
}

/// The install transaction, for a package that will run under
/// `cobalt_version`.
///
/// Every caller on the reader passes this build's own version, because this
/// build is the Cobalt that will start the package. The version is a
/// parameter only so that [`install_onto_using`] can answer for a Cobalt it
/// is not.
fn install_transaction(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    cobalt_version: &str,
    mut fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
    fault: Option<AppWriteFault>,
) -> Result<(), DeviceError> {
    if !kobo_protocol::valid_app_id(id) || kobo_app_store::is_public_reserved_app_id(id) {
        return Err(DeviceError::InvalidInput);
    }
    recover_interrupted_transaction(root, id, key)?;
    let catalog = read_channel_catalog(root, channel, key)?;
    let entry = catalog
        .entries()
        .iter()
        .find(|entry| entry.manifest().id() == id)
        .ok_or(DeviceError::NotFound)?;
    if !kobo_app_store::cobalt_version_at_least(
        cobalt_version,
        entry.manifest().minimum_cobalt_version(),
    ) {
        return Err(DeviceError::InvalidInput);
    }
    if let Some(installed) = installed_version(root, id, key)? {
        let candidate = manifest_info(entry.manifest(), Some(&installed));
        if installed != entry.manifest().version() && !candidate.has_update() {
            return Ok(());
        }
    }
    let maximum = u32::try_from(entry.package_bytes()).map_err(|_| DeviceError::InvalidInput)?;
    let package = fetch(entry.package_url(), maximum)?;
    if package.len() as u64 != entry.package_bytes()
        || kobo_net::sha256::hex_digest(&package) != entry.package_sha256().as_str()
    {
        return Err(DeviceError::Integrity);
    }
    let bundle = parse_installable_bundle(&package, key).map_err(|_| DeviceError::Integrity)?;
    // The entry is the bundle's own manifest, or the same manifest with the
    // stand-in glyph when the entry came from the earlier catalog.
    if !bundle.manifest().is_offered_as(entry.manifest()) {
        return Err(DeviceError::Integrity);
    }
    if fault.is_some() {
        return Err(DeviceError::Backend);
    }
    stage_and_swap(root, bundle.manifest(), bundle.signature(), bundle.binary())
}

/// Installs through the runtime's verified package transaction using an
/// explicit fixture transport and trust key.
///
/// # Errors
///
/// Returns a bounded device error when the identity, catalog, package,
/// signature, digest, or atomic transaction is invalid.
pub fn install_using(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<(), DeviceError> {
    install_channel_with(root, id, channel, key, fetch)
}

/// Installs into a Cobalt installation that is not the one running this
/// code, such as a reader's book partition mounted on a computer.
///
/// [`install_using`] asks whether this build is new enough for the package,
/// which is the right question on the reader, where this build is what will
/// start it. A computer writing to a mounted reader is usually a different
/// release from the one on the volume, and answering with its own version
/// gets it wrong in both directions: an older computer refuses a package the
/// reader can run, and a newer one installs a package the reader cannot.
/// `cobalt_version` is the release the package will run under, read from the
/// installation itself. Every other check is the one [`install_using`] makes.
///
/// # Errors
///
/// As [`install_using`], with [`DeviceError::InvalidInput`] when the package
/// needs a newer Cobalt than `cobalt_version`.
pub fn install_onto_using(
    root: &Path,
    id: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    cobalt_version: &str,
    fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<(), DeviceError> {
    install_transaction(root, id, channel, key, cobalt_version, fetch, None)
}

/// Fetches a channel's catalog and its signature.
///
/// Only a missing catalog sends the fetch to the earlier file. Any other
/// failure, and a catalog whose signature is missing, is the newer file's
/// failure, because answering it with a different file would hide a broken
/// publication behind one that looks fine.
fn fetch_catalog(
    channel: UpdateChannel,
    fetch: &mut impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
) -> Result<(Vec<u8>, Vec<u8>), DeviceError> {
    let source = catalog_source(channel);
    let (json, signature_url) = match fetch(source.url, CATALOG_LIMIT) {
        Ok(json) => (json, source.signature_url),
        Err(DeviceError::NotFound) => (
            fetch(source.earlier_url, CATALOG_LIMIT)?,
            source.earlier_signature_url,
        ),
        Err(error) => return Err(error),
    };
    let signature = fetch(signature_url, SIGNATURE_LIMIT)?;
    Ok((json, signature))
}

fn verify_catalog(
    json: &[u8],
    signature: &[u8],
    key: &Ed25519PublicKey,
) -> Result<Catalog, DeviceError> {
    let signature = std::str::from_utf8(signature)
        .map_err(|_| DeviceError::Integrity)?
        .trim_end_matches(['\r', '\n']);
    let signature = DetachedSignature::from_hex(signature).map_err(|_| DeviceError::Integrity)?;
    verify(json, &signature, key).map_err(|_| DeviceError::Integrity)?;
    let catalog = Catalog::parse_installable(json).map_err(|_| DeviceError::InvalidInput)?;
    if catalog.to_canonical_bytes() != json {
        return Err(DeviceError::Integrity);
    }
    Ok(catalog)
}

#[cfg(test)]
fn read_cached_catalog(root: &Path, key: &Ed25519PublicKey) -> Result<Catalog, DeviceError> {
    read_channel_catalog(root, UpdateChannel::Stable, key)
}

fn read_channel_catalog(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
) -> Result<Catalog, DeviceError> {
    let _alone = catalog_swapping(root, Making::Find);
    recover_channel_catalog_cache(root, channel, key)?;
    let cache = catalog_cache(root, channel);
    read_catalog_directory(&cache, key)
}

fn read_catalog_directory(
    directory: &Path,
    key: &Ed25519PublicKey,
) -> Result<Catalog, DeviceError> {
    let json = fs::read(directory.join("catalog.json")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            DeviceError::NotFound
        } else {
            DeviceError::Backend
        }
    })?;
    let signature =
        fs::read(directory.join("catalog.json.sig")).map_err(|_| DeviceError::Integrity)?;
    verify_catalog(&json, &signature, key)
}

fn catalog_info(
    root: &Path,
    catalog: &Catalog,
    key: &Ed25519PublicKey,
) -> Result<Vec<AppInfo>, DeviceError> {
    let installed = installed_with_key(root, key, Check::Listing)?;
    let mut entries = catalog
        .entries()
        .iter()
        .map(|entry| {
            let version = installed
                .iter()
                .find(|installed| installed.id == entry.manifest().id())
                .and_then(|installed| installed.installed_version.as_deref());
            manifest_info(entry.manifest(), version)
        })
        .collect::<Vec<_>>();
    for installed in installed {
        if !catalog
            .entries()
            .iter()
            .any(|entry| entry.manifest().id() == installed.id)
        {
            entries.push(installed);
        }
    }
    entries.extend(system_info(root)?);
    sort_info(&mut entries);
    Ok(entries)
}

fn local_catalog_info(root: &Path, _key: &Ed25519PublicKey) -> Result<Vec<AppInfo>, DeviceError> {
    let mut entries = installed(root)?;
    entries.extend(system_info(root)?);
    sort_info(&mut entries);
    Ok(entries)
}

fn system_info(root: &Path) -> Result<Vec<AppInfo>, DeviceError> {
    SYSTEM_APPS
        .iter()
        .filter_map(
            |app| match safe_regular_file(&builtin_binary(root, app.id)) {
                Ok(true) => Some(Ok(builtin_info(app))),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            },
        )
        .collect()
}

fn builtin_info(app: &BuiltinApp) -> AppInfo {
    AppInfo {
        id: app.id.to_owned(),
        title: app.title.to_owned(),
        label: app.label.to_owned(),
        summary: app.summary.to_owned(),
        version: app.version.to_owned(),
        minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
        glyph: app.glyph,
        capabilities: app
            .capabilities
            .iter()
            .map(|capability| (*capability).to_owned())
            .collect(),
        installed_version: Some(app.version.to_owned()),
    }
}

fn managed_builtin(id: &str) -> Option<&'static BuiltinApp> {
    MANAGED_BUILTINS.iter().find(|app| app.id == id)
}

fn builtin_is_installed(root: &Path, id: &str) -> Result<bool, DeviceError> {
    Ok(!is_uninstalled(root, id)? && safe_regular_file(&builtin_binary(root, id))?)
}

/// Whether the owner removed `id` and has not installed it again. A card that
/// cannot be read counts as one where nothing was removed.
#[must_use]
pub fn is_removed(root: &Path, id: &str) -> bool {
    is_uninstalled(root, id).unwrap_or(false)
}

/// Takes away the key to what `id` keeps off the card.
///
/// Whoever removes an application may be a computer with the card mounted,
/// which reaches this key and not what it opens. Without it that is shut for
/// good, and the reader clears it later. See [`kobo_policy::private`].
fn remove_private_marks(root: &Path, id: &str) -> Result<(), DeviceError> {
    kobo_policy::private::remove_marks(&root.join("state").join(id))
        .map_err(|_| DeviceError::Backend)
}

fn is_uninstalled(root: &Path, id: &str) -> Result<bool, DeviceError> {
    safe_regular_file(&apps_root(root).join(format!("{id}.{UNINSTALLED_SUFFIX}")))
}

fn manifest_info(manifest: &Manifest, installed_version: Option<&str>) -> AppInfo {
    AppInfo {
        id: manifest.id().to_owned(),
        title: manifest.display_name().to_owned(),
        label: manifest.short_label().to_owned(),
        summary: manifest.summary().to_owned(),
        version: manifest.version().to_owned(),
        minimum_cobalt_version: manifest.minimum_cobalt_version().to_owned(),
        glyph: launcher_glyph(manifest.glyph()),
        capabilities: manifest.capabilities().map(str::to_owned).collect(),
        installed_version: installed_version.map(str::to_owned),
    }
}

fn sort_info(entries: &mut [AppInfo]) {
    entries.sort_by(|left, right| {
        left.title
            .to_ascii_lowercase()
            .cmp(&right.title.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
}

#[cfg(test)]
fn installed_manifests(root: &Path, key: &Ed25519PublicKey) -> Result<Vec<Manifest>, DeviceError> {
    installed_manifests_checked(root, key, Check::Full)
}

fn installed_manifests_checked(
    root: &Path,
    key: &Ed25519PublicKey,
    check: Check,
) -> Result<Vec<Manifest>, DeviceError> {
    let apps = apps_root(root);
    let directory = match fs::read_dir(&apps) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(DeviceError::Backend),
    };
    let mut ids = BTreeSet::new();
    for entry in directory {
        let entry = entry.map_err(|_| DeviceError::Backend)?;
        let name = entry.file_name();
        let Some(id) = name.to_str() else {
            continue;
        };
        if kobo_protocol::valid_app_id(id) {
            ids.insert(id.to_owned());
        } else if let Some(id) = id
            .strip_suffix(".removed")
            .or_else(|| id.strip_suffix(".prev"))
            .filter(|id| kobo_protocol::valid_app_id(id))
        {
            ids.insert(id.to_owned());
        }
    }
    let mut manifests = Vec::new();
    for id in ids {
        match installed_manifest_checked(root, &id, key, check) {
            Ok(manifest) => manifests.push(manifest),
            Err(DeviceError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(manifests)
}

#[cfg(test)]
fn installed_manifest(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Manifest, DeviceError> {
    installed_manifest_checked(root, id, key, Check::Full)
}

/// The version an install of `id` would replace, verified as fully as launch
/// verifies it, or nothing when `id` is not installed.
///
/// Only `id` is read. Listing every installed application here read and
/// hashed each one's binary to find one version, about 108 MB with the whole
/// catalog installed, and a batch of background updates did it again for
/// every package while the reader waited for the panel to answer.
fn installed_version(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Option<String>, DeviceError> {
    match installed_manifest_checked(root, id, key, Check::Full) {
        Ok(manifest) => Ok(Some(manifest.version().to_owned())),
        Err(DeviceError::NotFound) => match managed_builtin(id) {
            Some(app) if builtin_is_installed(root, id)? => Ok(Some(app.version.to_owned())),
            _ => Ok(None),
        },
        Err(error) => Err(error),
    }
}

/// The version of an installed application, or `None` when it is absent, was
/// taken off, or cannot be read.
///
/// Asked in the middle of a tap, so the binary is measured and not hashed.
/// Nothing is run on the strength of the answer: an application it leads to
/// is verified in full as it opens.
#[must_use]
pub fn installed_version_of(root: &Path, id: &str) -> Option<String> {
    installed_version_using(root, id, &public_key().ok()?)
}

/// What an installed application is called under its icon, or `None` when it
/// is not on the reader. As cheap as [`installed_version_of`], and asked on
/// the way to sleep, where every application's signature would be too much.
#[must_use]
pub fn installed_label_of(root: &Path, id: &str) -> Option<String> {
    let key = public_key().ok()?;
    resolve_checked(root, id, &key, Check::Listing).ok()?;
    match installed_manifest_checked(root, id, &key, Check::Listing) {
        Ok(manifest) => Some(manifest.short_label().to_owned()),
        Err(DeviceError::NotFound) => builtin_label(id).map(str::to_owned),
        Err(_) => None,
    }
}

fn installed_version_using(root: &Path, id: &str, key: &Ed25519PublicKey) -> Option<String> {
    resolve_checked(root, id, key, Check::Listing).ok()?;
    match installed_manifest_checked(root, id, key, Check::Listing) {
        Ok(manifest) => Some(manifest.version().to_owned()),
        Err(DeviceError::NotFound) => managed_builtin(id).map(|app| app.version.to_owned()),
        Err(_) => None,
    }
}

fn installed_manifest_checked(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
    check: Check,
) -> Result<Manifest, DeviceError> {
    if !kobo_protocol::valid_app_id(id) || kobo_app_store::is_public_reserved_app_id(id) {
        return Err(DeviceError::InvalidInput);
    }
    recover_interrupted_transaction(root, id, key)?;
    let directory = apps_root(root).join(id);
    if !safe_directory(&directory)? {
        return Err(DeviceError::NotFound);
    }
    match check {
        Check::Full => read_installed_or_kept(root, &directory, id, key),
        Check::Listing => read_listed_manifest(&directory, id, key),
    }
}

fn read_installed_manifest(
    directory: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Manifest, DeviceError> {
    let manifest = read_signed_manifest(directory, id, key)?;
    let binary = fs::read(directory.join("bin").join(format!("kobo-{id}")))
        .map_err(|error| installed_component_read_error(&error))?;
    if !binary_matches(&manifest, &binary) {
        return Err(DeviceError::Integrity);
    }
    Ok(manifest)
}

/// The signed manifest, with the binary only measured, never read.
///
/// The length is checked because it costs one `lstat` and still catches a
/// missing, truncated or replaced binary before the launcher offers it. The
/// bytes are not: launch reads and hashes them anyway, right before it runs
/// them.
fn read_listed_manifest(
    directory: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Manifest, DeviceError> {
    let manifest = read_signed_manifest(directory, id, key)?;
    let binary = fs::symlink_metadata(directory.join("bin").join(format!("kobo-{id}")))
        .map_err(|error| installed_component_read_error(&error))?;
    if !binary.is_file() || binary.len() != manifest.binary_bytes() {
        return Err(DeviceError::Integrity);
    }
    Ok(manifest)
}

fn binary_matches(manifest: &Manifest, binary: &[u8]) -> bool {
    binary.len() as u64 == manifest.binary_bytes()
        && kobo_net::sha256::hex_digest(binary) == manifest.binary_sha256().as_str()
}

/// A manifest that has been checked, with everything the check was of.
struct Checked {
    key: Ed25519PublicKey,
    bytes: Vec<u8>,
    signature: DetachedSignature,
    manifest: Manifest,
}

/// The manifest each application was last found to have.
///
/// A manifest is read from the card every time it is asked for, and believed
/// without being parsed and verified again only when the bytes, the signature
/// and the key are the very ones that passed before. Those give one answer
/// however often they are asked. The launcher's list is every application on
/// the reader, asked for on each return to it and twice over for one that has
/// ever been updated, and working it all out again took a fifth of a second.
static CHECKED: std::sync::Mutex<BTreeMap<String, Checked>> =
    std::sync::Mutex::new(BTreeMap::new());

fn checked_manifests() -> std::sync::MutexGuard<'static, BTreeMap<String, Checked>> {
    CHECKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn read_signed_manifest(
    directory: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Manifest, DeviceError> {
    let bytes = fs::read(directory.join("manifest.json")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            DeviceError::NotFound
        } else {
            DeviceError::Backend
        }
    })?;
    let before = checked_manifests()
        .get(id)
        .filter(|checked| checked.key == *key && checked.bytes == bytes)
        .map(|checked| (checked.signature, checked.manifest.clone()));
    let (passed, manifest) = match before {
        Some((signature, manifest)) => (Some(signature), manifest),
        None => (
            None,
            Manifest::parse_installable(&bytes).map_err(|_| DeviceError::Integrity)?,
        ),
    };
    if passed.is_none() && (manifest.id() != id || manifest.to_canonical_bytes() != bytes) {
        return Err(DeviceError::Integrity);
    }
    let signature = fs::read_to_string(directory.join("manifest.json.sig"))
        .map_err(|error| installed_component_read_error(&error))?;
    let signature =
        DetachedSignature::from_hex(signature.trim()).map_err(|_| DeviceError::Integrity)?;
    if passed != Some(signature) {
        verify(&bytes, &signature, key).map_err(|_| DeviceError::Integrity)?;
        checked_manifests().insert(
            id.to_owned(),
            Checked {
                key: *key,
                bytes,
                signature,
                manifest: manifest.clone(),
            },
        );
    }
    Ok(manifest)
}

fn installed_component_read_error(error: &std::io::Error) -> DeviceError {
    match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData => DeviceError::Integrity,
        _ => DeviceError::Backend,
    }
}

/// Held across the moment an install swaps the new version in, and across
/// any look at whether a swap was interrupted.
///
/// An install renames the live folder away and then renames the new one
/// into its place, and between the two the live folder is missing, which is
/// exactly what an interrupted install looks like. Installs used to run on
/// the session's loop, so nothing else could look in that moment. A
/// background update now runs beside the loop, and a launcher listing its
/// applications just then would have taken the swap for an interrupted one
/// and put the old version back over the new.
///
/// The session is not the only program that swaps: a computer installing an
/// app over Wi-Fi starts another on the reader. So the same moment is also
/// held across processes, by the kernel's lock on a file beside the catalog.
///
/// Only a swap makes that file. A look for an interrupted swap locks it when
/// it is there and goes on without it when it is not, because a listing
/// must leave the card exactly as it found it, and with no file there has
/// never been a swap from another process to wait for. [`writing`] makes it
/// before any install begins, so it is always there by the time one swaps.
static SWAPPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn swapping(root: &Path, making: Making) -> Held {
    let mutex = SWAPPING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Held {
        file: across_processes(root, SWAP_LOCK, making),
        _mutex: Some(mutex),
    }
}

/// Whether taking a lock may make its file, which is a write to the card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Making {
    /// Something is about to be written anyway.
    Make,
    /// Only something is being read, or put back as it was.
    Find,
}

/// Exclusive use of something on the reader, for as long as it is kept: by
/// the threads of this process, and by every other process that asks.
///
/// The file is released before the mutex, so a thread of this process that
/// was waiting on the mutex never finds the file still locked by the thread
/// it waited for.
pub struct Held {
    file: Option<fs::File>,
    _mutex: Option<std::sync::MutexGuard<'static, ()>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        drop(self.file.take());
    }
}

const SWAP_LOCK: &str = "swap.lock";
const CATALOG_LOCK: &str = "catalog.lock";
const WRITES_LOCK: &str = "writes.lock";

/// The kernel's lock on one file beside the catalog, or nothing.
///
/// Nothing when the file cannot be made or locked: a card mounted read-only
/// on a computer, a filesystem that keeps no locks, or Windows. Each of those
/// has one writer at most, which is the only case where going on without the
/// lock is the same as having it.
fn across_processes(root: &Path, name: &str, making: Making) -> Option<fs::File> {
    let directory = cache_root(root);
    if making == Making::Make {
        fs::create_dir_all(&directory).ok()?;
    }
    let file = fs::OpenOptions::new()
        .create(making == Making::Make)
        .truncate(false)
        .write(true)
        .open(directory.join(name))
        .ok()?;
    kobo_abi::lock_exclusive(&file).ok()?;
    Some(file)
}

/// Held by whatever writes to the installed applications, from the first
/// check to the last rename, so that two writers never work on one app's
/// staged copy at once.
///
/// The session holds it for each install and removal it makes, and so does
/// `kobod --apps` when a computer asks over Wi-Fi. A listing does not take
/// it, so the launcher is never held behind a download.
#[must_use]
pub fn writing(root: &Path) -> Held {
    // The two swaps' files are made now, before anything is fetched, so a
    // listing that starts while this writer swaps finds a lock to wait on.
    for name in [SWAP_LOCK, CATALOG_LOCK] {
        drop(make_lock_file(root, name));
    }
    Held {
        file: across_processes(root, WRITES_LOCK, Making::Make),
        _mutex: None,
    }
}

fn make_lock_file(root: &Path, name: &str) -> Option<fs::File> {
    let directory = cache_root(root);
    fs::create_dir_all(&directory).ok()?;
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(name))
        .ok()
}

fn recover_interrupted_transaction(
    root: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<(), DeviceError> {
    let _alone = swapping(root, Making::Find);
    let apps = apps_root(root);
    let current = apps.join(id);
    let removed = apps.join(format!("{id}.removed"));
    let tombstone = apps.join(format!("{id}.{UNINSTALLED_SUFFIX}"));
    if safe_regular_file(&tombstone)? {
        if safe_directory(&current)? && read_installed_manifest(&current, id, key).is_ok() {
            remove_file(&tombstone)?;
            remove_directory(&removed)?;
            return Ok(());
        }
        remove_directory(&current)?;
        remove_directory(&removed)?;
        remove_directory(&apps.join(format!("{id}.prev")))?;
        return Ok(());
    }
    // With nothing to recover from there is nothing to decide, so the live
    // folder is not verified here. This ran on every listing and every
    // launch, and verifying the live folder means hashing its whole binary,
    // only for the caller to verify it again a moment later.
    if !safe_directory(&removed)? && !safe_directory(&apps.join(format!("{id}.prev")))? {
        return Ok(());
    }
    // A kept copy beside the live folder is the ordinary state of every
    // application that has been updated, not a sign of trouble: an update
    // leaves the version it replaced there until the next one. What an
    // interrupted install or removal leaves is a live folder that is missing,
    // because both rename it away whole and neither writes into it. So a live
    // folder with its signed manifest and a binary of the signed length is a
    // finished transaction, and it is measured, not read. Hashing it here
    // read every updated application's whole binary each time the launcher
    // came back to the panel, on the one thread that also answers touches.
    // A binary whose bytes have changed under the right length is still
    // caught, by the callers that are about to run it or replace it.
    if safe_directory(&current)? && read_listed_manifest(&current, id, key).is_ok() {
        return Ok(());
    }
    restore_kept_copy(root, id, key).map(|_| ())
}

/// Puts a kept copy back in place of the live folder, when one verifies.
///
/// The copy is hashed in full first, since it is about to be believed over
/// what is installed. Answers whether a copy was restored.
fn restore_kept_copy(root: &Path, id: &str, key: &Ed25519PublicKey) -> Result<bool, DeviceError> {
    let apps = apps_root(root);
    let current = apps.join(id);
    for suffix in ["removed", "prev"] {
        let candidate = apps.join(format!("{id}.{suffix}"));
        if safe_directory(&candidate)? && read_installed_manifest(&candidate, id, key).is_ok() {
            remove_directory(&current)?;
            rename_synced(&candidate, &current, &apps)?;
            for stale_suffix in ["removed", "prev"] {
                remove_directory(&apps.join(format!("{id}.{stale_suffix}")))?;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// The live package's manifest with its binary read and hashed, falling back
/// to a kept copy when the live one fails.
///
/// Recovery only measures the live binary, so this is where one whose bytes
/// no longer match is found. The copy an update kept is then worth one more
/// look before the application is called broken, which is what recovery did
/// when it hashed everything itself.
fn read_installed_or_kept(
    root: &Path,
    directory: &Path,
    id: &str,
    key: &Ed25519PublicKey,
) -> Result<Manifest, DeviceError> {
    match read_installed_manifest(directory, id, key) {
        Ok(manifest) => Ok(manifest),
        // Whatever went wrong, wrong bytes or a card that would not give
        // them up, a kept copy that verifies is better than the failure.
        // With none, the failure is the answer.
        Err(failure) => {
            let restored = {
                let _alone = swapping(root, Making::Find);
                restore_kept_copy(root, id, key)
            };
            match restored {
                Ok(true) => read_installed_manifest(directory, id, key),
                _ => Err(failure),
            }
        }
    }
}

fn stage_and_swap(
    root: &Path,
    manifest: &Manifest,
    signature: DetachedSignature,
    binary: &[u8],
) -> Result<(), DeviceError> {
    let apps = apps_root(root);
    fs::create_dir_all(&apps).map_err(|_| DeviceError::Backend)?;
    sync_directory(root)?;
    let current = apps.join(manifest.id());
    let staging = apps.join(format!("{}.next", manifest.id()));
    let previous = apps.join(format!("{}.prev", manifest.id()));
    remove_directory(&staging)?;
    fs::create_dir_all(staging.join("bin")).map_err(|_| DeviceError::Backend)?;
    write_synced(
        &staging.join("manifest.json"),
        &manifest.to_canonical_bytes(),
    )?;
    write_synced(
        &staging.join("manifest.json.sig"),
        format!("{signature}\n").as_bytes(),
    )?;
    let binary_path = staging.join("bin").join(format!("kobo-{}", manifest.id()));
    write_synced(&binary_path, binary)?;
    set_executable(&binary_path)?;
    sync_file(&binary_path)?;
    sync_directory(&staging.join("bin"))?;
    sync_directory(&staging)?;
    sync_directory(&apps)?;
    // From here until the new version is in place the live folder may be
    // missing, so nothing looks for an interrupted swap meanwhile.
    let _alone = swapping(root, Making::Make);
    remove_directory(&previous)?;
    let retired = if safe_directory(&current)? {
        rename_synced(&current, &previous, &apps)?;
        true
    } else {
        false
    };
    if fs::rename(&staging, &current).is_err() {
        if retired {
            let _ignored = rename_synced(&previous, &current, &apps);
        }
        let _ignored = fs::remove_dir_all(&staging);
        return Err(DeviceError::Backend);
    }
    sync_directory(&apps)?;
    // An application that was still running when it was removed can have put
    // its mark back. Installed again, it begins with nothing.
    if is_uninstalled(root, manifest.id())? {
        remove_private_marks(root, manifest.id())?;
    }
    remove_file(&apps.join(format!("{}.{UNINSTALLED_SUFFIX}", manifest.id())))?;
    Ok(())
}

#[cfg(test)]
fn write_catalog_cache(root: &Path, json: &[u8], signature: &[u8]) -> Result<(), DeviceError> {
    write_channel_catalog_cache(root, UpdateChannel::Stable, json, signature)
}

/// Held while a fetched catalog is swapped in, and while the saved one is
/// read.
///
/// The swap goes through one fixed folder beside the saved catalog and
/// leaves the saved one missing for a moment, and a read first repairs a
/// swap that looks interrupted. A refresh is fetched beside the session's
/// loop, by the Store and by the background check alike, so two of them can
/// arrive together, and a read can fall between a swap's two renames. Only
/// the writing is held: the fetch that came before it waits on the network
/// and holds nothing.
///
/// A refresh asked for by a computer over Wi-Fi runs in a process of its
/// own, so this is held across processes too.
static CATALOG_SWAPPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn catalog_swapping(root: &Path, making: Making) -> Held {
    let mutex = CATALOG_SWAPPING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Held {
        file: across_processes(root, CATALOG_LOCK, making),
        _mutex: Some(mutex),
    }
}

fn write_channel_catalog_cache(
    root: &Path,
    channel: UpdateChannel,
    json: &[u8],
    signature: &[u8],
) -> Result<(), DeviceError> {
    let _alone = catalog_swapping(root, Making::Make);
    let store = cache_root(root);
    fs::create_dir_all(&store).map_err(|_| DeviceError::Backend)?;
    sync_directory(root)?;
    let source = catalog_source(channel);
    let current = catalog_cache(root, channel);
    let next = store.join(format!("{}.next", source.cache_name));
    let previous = store.join(format!("{}.prev", source.cache_name));
    remove_directory(&next)?;
    fs::create_dir(&next).map_err(|_| DeviceError::Backend)?;
    if write_synced(&next.join("catalog.json"), json).is_err()
        || write_synced(&next.join("catalog.json.sig"), signature).is_err()
        || sync_directory(&next).is_err()
        || sync_directory(&store).is_err()
    {
        let _ignored = fs::remove_dir_all(&next);
        return Err(DeviceError::Backend);
    }
    remove_directory(&previous)?;
    let retired = if safe_directory(&current)? {
        rename_synced(&current, &previous, &store)?;
        true
    } else {
        false
    };
    if fs::rename(&next, &current).is_err() {
        if retired {
            let _ignored = rename_synced(&previous, &current, &store);
        }
        return Err(DeviceError::Backend);
    }
    sync_directory(&store)?;
    Ok(())
}

fn recover_channel_catalog_cache(
    root: &Path,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
) -> Result<(), DeviceError> {
    let source = catalog_source(channel);
    let current = catalog_cache(root, channel);
    if safe_directory(&current)? && read_catalog_directory(&current, key).is_ok() {
        return Ok(());
    }
    let previous = cache_root(root).join(format!("{}.prev", source.cache_name));
    if safe_directory(&previous)? && read_catalog_directory(&previous, key).is_ok() {
        remove_directory(&current)?;
        rename_synced(&previous, &current, &cache_root(root))?;
    }
    Ok(())
}

fn safe_directory(path: &Path) -> Result<bool, DeviceError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_dir() && !metadata.file_type().is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(DeviceError::Backend),
    }
}

fn safe_regular_file(path: &Path) -> Result<bool, DeviceError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_file() && !metadata.file_type().is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(DeviceError::Backend),
    }
}

fn remove_directory(path: &Path) -> Result<(), DeviceError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            fs::remove_dir_all(path).map_err(|_| DeviceError::Backend)?;
            if let Some(parent) = path.parent() {
                sync_directory(parent)?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => return Err(DeviceError::Backend),
    }
    Ok(())
}

fn remove_file(path: &Path) -> Result<(), DeviceError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && !metadata.file_type().is_symlink() => {
            fs::remove_file(path).map_err(|_| DeviceError::Backend)?;
            if let Some(parent) = path.parent() {
                sync_directory(parent)?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => return Err(DeviceError::Backend),
    }
    Ok(())
}

fn write_synced(path: &Path, contents: &[u8]) -> Result<(), DeviceError> {
    let mut file = fs::File::create(path).map_err(|_| DeviceError::Backend)?;
    file.write_all(contents).map_err(|_| DeviceError::Backend)?;
    file.sync_all().map_err(|_| DeviceError::Backend)
}

fn sync_file(path: &Path) -> Result<(), DeviceError> {
    kobo_protocol::durability::sync_file(path).map_err(|_| DeviceError::Backend)
}

fn sync_directory(path: &Path) -> Result<(), DeviceError> {
    kobo_protocol::durability::sync_directory(path).map_err(|_| DeviceError::Backend)
}

fn rename_synced(source: &Path, destination: &Path, parent: &Path) -> Result<(), DeviceError> {
    fs::rename(source, destination).map_err(|_| DeviceError::Backend)?;
    sync_directory(parent)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), DeviceError> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)
        .map_err(|_| DeviceError::Backend)?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).map_err(|_| DeviceError::Backend)
}

/// Windows has no executable bit to set. The signature matches the Unix arm
/// so the one caller reads the same on both.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_executable(_path: &Path) -> Result<(), DeviceError> {
    Ok(())
}

fn public_key() -> Result<Ed25519PublicKey, DeviceError> {
    Ed25519PublicKey::from_hex(kobo_app_store::PUBLIC_RELEASE_KEY_HEX)
        .map_err(|_| DeviceError::Backend)
}

fn apps_root(root: &Path) -> PathBuf {
    root.join("apps")
}

fn cache_root(root: &Path) -> PathBuf {
    root.join("store")
}

fn catalog_cache(root: &Path, channel: UpdateChannel) -> PathBuf {
    cache_root(root).join(catalog_source(channel).cache_name)
}

#[derive(Clone, Copy)]
struct CatalogSource {
    url: &'static str,
    signature_url: &'static str,
    earlier_url: &'static str,
    earlier_signature_url: &'static str,
    cache_name: &'static str,
}

const fn catalog_source(channel: UpdateChannel) -> CatalogSource {
    match channel {
        UpdateChannel::Stable => CatalogSource {
            url: CATALOG_URL,
            signature_url: CATALOG_SIGNATURE_URL,
            earlier_url: EARLIER_CATALOG_URL,
            earlier_signature_url: EARLIER_CATALOG_SIGNATURE_URL,
            cache_name: "catalog",
        },
        UpdateChannel::Beta => CatalogSource {
            url: BETA_CATALOG_URL,
            signature_url: BETA_CATALOG_SIGNATURE_URL,
            earlier_url: EARLIER_BETA_CATALOG_URL,
            earlier_signature_url: EARLIER_BETA_CATALOG_SIGNATURE_URL,
            cache_name: "catalog-beta",
        },
    }
}

fn app_binary(root: &Path, id: &str) -> PathBuf {
    apps_root(root)
        .join(id)
        .join("bin")
        .join(format!("kobo-{id}"))
}

fn builtin_binary(root: &Path, id: &str) -> PathBuf {
    root.join("bin").join(format!("kobo-{id}"))
}

/// Whether `path` is the program of `id` as Cobalt or the Store put it
/// there, and not one started from somewhere else for a trial.
///
/// One from the Store has its signature checked before it starts, whichever
/// file in its folder is named. One that came with Cobalt is known by its
/// place, which only an update of Cobalt writes to.
#[must_use]
pub fn is_shipped(root: &Path, id: &str, path: &Path) -> bool {
    path.starts_with(apps_root(root).join(id)) || path == builtin_binary(root, id)
}

fn network_error(error: kobo_protocol::TaskError) -> DeviceError {
    match error {
        kobo_protocol::TaskError::Offline | kobo_protocol::TaskError::Unreachable => {
            DeviceError::Unreachable
        }
        kobo_protocol::TaskError::TimedOut => DeviceError::TimedOut,
        kobo_protocol::TaskError::NotFound => DeviceError::NotFound,
        kobo_protocol::TaskError::TooLarge | kobo_protocol::TaskError::Denied => {
            DeviceError::InvalidInput
        }
        kobo_protocol::TaskError::NoCredential | kobo_protocol::TaskError::Unauthorized => {
            DeviceError::Authentication
        }
        kobo_protocol::TaskError::RateLimited(_) => DeviceError::Unreachable,
    }
}

/// The picture the launcher and the Store draw for a manifest's glyph name.
///
/// A name this runtime does not know is drawn as the generic application mark
/// rather than refused. Refusing it is what runtimes up to 0.3.33 did, and it
/// cost the owner the whole Store over one entry's picture, which is why no
/// glyph can be added to the catalog while those runtimes still read it.
fn launcher_glyph(name: &str) -> Glyph {
    glyph(name).unwrap_or(Glyph::App)
}

fn glyph(name: &str) -> Option<Glyph> {
    Some(match name {
        "app" => Glyph::App,
        "book" => Glyph::Book,
        "note" => Glyph::Note,
        "clock" => Glyph::Clock,
        "settings" => Glyph::Settings,
        "folder" => Glyph::Folder,
        "chart" => Glyph::Chart,
        "search" => Glyph::Search,
        "wifi" => Glyph::Wifi,
        "battery" => Glyph::Battery,
        "reader" => Glyph::Reader,
        "power" => Glyph::Power,
        "grid" => Glyph::Grid,
        "circle" => Glyph::Circle,
        "check" => Glyph::Check,
        "terminal" => Glyph::Terminal,
        "chat" => Glyph::Chat,
        "news" => Glyph::News,
        "rss" => Glyph::Rss,
        "light" => Glyph::Light,
        "close" => Glyph::Close,
        "download" => Glyph::Download,
        "bookmark" => Glyph::Bookmark,
        "heart" => Glyph::Heart,
        "filter" => Glyph::Filter,
        "person" => Glyph::Person,
        "tag" => Glyph::Tag,
        "globe" => Glyph::Globe,
        "refresh" => Glyph::Refresh,
        "more" => Glyph::More,
        "bluetooth" => Glyph::Bluetooth,
        "key" => Glyph::Key,
        "magnet" => Glyph::Magnet,
        "play" => Glyph::Play,
        "pause" => Glyph::Pause,
        "rewind30" => Glyph::Rewind30,
        "forward30" => Glyph::Forward30,
        "volume-down" => Glyph::VolumeDown,
        "volume-up" => Glyph::VolumeUp,
        "more-vertical" => Glyph::MoreVertical,
        "trash" => Glyph::Trash,
        "previous" => Glyph::Previous,
        "next" => Glyph::Next,
        "plus" => Glyph::Plus,
        "headphones" => Glyph::Headphones,
        "minus" => Glyph::Minus,
        "chess-white-king" => Glyph::ChessWhiteKing,
        "chess-white-queen" => Glyph::ChessWhiteQueen,
        "chess-white-rook" => Glyph::ChessWhiteRook,
        "chess-white-bishop" => Glyph::ChessWhiteBishop,
        "chess-white-knight" => Glyph::ChessWhiteKnight,
        "chess-white-pawn" => Glyph::ChessWhitePawn,
        "chess-black-king" => Glyph::ChessBlackKing,
        "chess-black-queen" => Glyph::ChessBlackQueen,
        "chess-black-rook" => Glyph::ChessBlackRook,
        "chess-black-bishop" => Glyph::ChessBlackBishop,
        "chess-black-knight" => Glyph::ChessBlackKnight,
        "chess-black-pawn" => Glyph::ChessBlackPawn,
        "crossword-grid" => Glyph::CrosswordGrid,
        "cell-grid" => Glyph::CellGrid,
        "letter-check" => Glyph::LetterCheck,
        "noughts-crosses" => Glyph::NoughtsCrosses,
        "clued-grid" => Glyph::CluedGrid,
        "puzzle" => Glyph::Puzzle,
        "remote" => Glyph::Remote,
        "dice" => Glyph::Dice,
        "board-pieces" => Glyph::BoardPieces,
        "question" => Glyph::Question,
        "swords" => Glyph::Swords,
        "map" => Glyph::Map,
        "books" => Glyph::Books,
        "book-download" => Glyph::BookDownload,
        "stack" => Glyph::Stack,
        "flask" => Glyph::Flask,
        "paperclip" => Glyph::Paperclip,
        "cards" => Glyph::Cards,
        "yarn" => Glyph::Yarn,
        "music" => Glyph::Music,
        "lock" => Glyph::Lock,
        "quote" => Glyph::Quote,
        "feather" => Glyph::Feather,
        "binoculars" => Glyph::Binoculars,
        "mail" => Glyph::Mail,
        "calendar-check" => Glyph::CalendarCheck,
        "checklist" => Glyph::Checklist,
        "house" => Glyph::House,
        "cutlery" => Glyph::Cutlery,
        "comic-panels" => Glyph::ComicPanels,
        "inbox" => Glyph::Inbox,
        "photo" => Glyph::Photo,
        "keyboard" => Glyph::Keyboard,
        "sunrise" => Glyph::Sunrise,
        "screens" => Glyph::Screens,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_app_store::{
        build_bundle, derive_public_key, sign, CatalogEntry, CatalogEntryInput, ManifestInput,
    };

    fn root() -> PathBuf {
        // The test name reads well in a path, but its `::` separators are
        // illegal in Windows file names; dashes keep it readable everywhere.
        let name = std::thread::current()
            .name()
            .unwrap_or("test")
            .replace(':', "-");
        let root =
            std::env::temp_dir().join(format!("cobalt-app-store-{}-{name}", std::process::id()));
        let _ignored = fs::remove_dir_all(&root);
        root
    }

    // The lock is the kernel's, and a second open of the same file is a
    // second holder to it, which is what a process started over SSH is to
    // the session. Two threads with a file each stand in for the two.
    #[cfg(unix)]
    #[test]
    fn a_second_writer_waits_until_the_first_has_let_go() {
        let root = root();
        let first = writing(&root);
        assert!(first.file.is_some(), "the lock file could not be locked");
        let (said, heard) = std::sync::mpsc::channel();
        let second_root = root.clone();
        let second = std::thread::spawn(move || {
            let held = writing(&second_root);
            said.send(held.file.is_some()).expect("send");
        });
        assert!(heard
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err());
        drop(first);
        assert_eq!(
            heard.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true)
        );
        second.join().expect("second writer");
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn listing_the_apps_writes_no_lock_file_to_a_card_that_has_none() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release_for(&seed, "todo", "1.0.0");
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "todo", &key, |_, _| Ok(package.clone())).expect("install");
        for name in [SWAP_LOCK, CATALOG_LOCK, WRITES_LOCK] {
            let _ignored = fs::remove_file(cache_root(&root).join(name));
        }
        assert_eq!(installed_using(&root, &key).expect("listing").len(), 1);
        catalog_using(&root, UpdateChannel::Stable, &key).expect("catalog");
        for name in [SWAP_LOCK, CATALOG_LOCK, WRITES_LOCK] {
            assert!(!cache_root(&root).join(name).exists(), "{name}");
        }
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn a_card_that_cannot_be_written_goes_on_without_the_lock() {
        let root = root();
        fs::create_dir_all(&root).expect("root");
        // A file where the store's folder would be is what a card mounted
        // read-only amounts to here: the lock file cannot be made.
        fs::write(root.join("store"), b"not a folder").expect("blocker");
        assert!(writing(&root).file.is_none());
        let _ignored = fs::remove_dir_all(root);
    }

    fn release(seed: &[u8; 32]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        release_for(seed, "word-count", "1.0.0")
    }

    fn release_for(seed: &[u8; 32], id: &str, version: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        release_for_minimum(seed, id, version, env!("CARGO_PKG_VERSION"))
    }

    fn release_for_minimum(
        seed: &[u8; 32],
        id: &str,
        version: &str,
        minimum_cobalt_version: &str,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        release_marked(seed, id, version, minimum_cobalt_version, "note")
    }

    fn release_marked(
        seed: &[u8; 32],
        id: &str,
        version: &str,
        minimum_cobalt_version: &str,
        glyph: &str,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        release_asking(seed, id, version, minimum_cobalt_version, glyph, &[])
    }

    fn release_asking(
        seed: &[u8; 32],
        id: &str,
        version: &str,
        minimum_cobalt_version: &str,
        glyph: &str,
        capabilities: &[&str],
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let binary = if id == "multi-chunk" {
            vec![42; 2 * 8192 + 31]
        } else {
            format!("{id} app binary").into_bytes()
        };
        let manifest = Manifest::new(
            ManifestInput {
                id: id.to_owned(),
                display_name: format!("{id} application"),
                short_label: id.to_owned(),
                summary: format!("The {id} test application."),
                version: version.to_owned(),
                minimum_cobalt_version: minimum_cobalt_version.to_owned(),
                glyph: glyph.to_owned(),
                capabilities: capabilities.iter().map(|&name| name.to_owned()).collect(),
                binary_sha256: kobo_net::sha256::hex_digest(&binary),
                binary_bytes: binary.len() as u64,
            },
            kobo_app_store::public_reserved_app_ids(),
        )
        .expect("manifest");
        let package = build_bundle(&manifest, &binary, seed).expect("bundle");
        let catalog = Catalog::new(vec![CatalogEntry::new(CatalogEntryInput {
            manifest,
            package_url: format!("https://example.test/{id}.cobalt-app"),
            package_sha256: kobo_net::sha256::hex_digest(&package),
            package_bytes: package.len() as u64,
        })
        .expect("entry")])
        .expect("catalog");
        let json = catalog.to_canonical_bytes();
        let signature = format!("{}\n", sign(&json, seed).expect("signature")).into_bytes();
        (json, signature, package)
    }

    /// An app that starts using a control it always showed has to ask for one
    /// more permission. The people who already have it must be able to take
    /// that update, and must still have what they saved.
    #[test]
    fn an_update_that_asks_for_one_more_permission_installs_and_keeps_what_was_saved() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let publish = |version: &str, capabilities: &[&str]| {
            let (json, signature, package) =
                release_asking(&seed, "shelf", version, "0.3.34", "note", capabilities);
            refresh_with(&root, &key, |url, _| {
                Ok(if url == CATALOG_URL {
                    json.clone()
                } else {
                    signature.clone()
                })
            })
            .expect("refresh");
            package
        };
        let first = publish("1.0.0", &["network"]);
        install_with(&root, "shelf", &key, |_, _| Ok(first.clone())).expect("install");
        let state = root.join("state/shelf");
        fs::create_dir_all(&state).expect("state directory");
        fs::write(state.join("place-7"), b"at 12\nlight 0\n").expect("saved place");

        let next = publish("1.0.1", &["network", "frontlight-control"]);
        // A download that breaks off leaves the version people already have.
        assert!(install_with(&root, "shelf", &key, |_, _| Ok(next[..20].to_vec())).is_err());
        let kept = admit_using(&root, "shelf", &key, Some(&root.join("staged")))
            .expect("the old version still opens");
        assert!(!kept
            .declared
            .holds(kobo_policy::Capability::FrontlightControl));

        install_with(&root, "shelf", &key, |_, _| Ok(next.clone())).expect("update");
        let updated = admit_using(&root, "shelf", &key, Some(&root.join("staged")))
            .expect("the new version opens");
        assert!(updated.declared.holds(kobo_policy::Capability::Network));
        assert!(updated
            .declared
            .holds(kobo_policy::Capability::FrontlightControl));
        assert_eq!(
            fs::read(state.join("place-7")).expect("saved place"),
            b"at 12\nlight 0\n"
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn removing_an_app_takes_its_private_marks_and_an_update_leaves_them() {
        // Browse ships with Cobalt and is updated by the Store, so it is
        // removed, updated and installed again as an app of both kinds is.
        let root = root();
        let id = kobo_protocol::WEB_BROWSER;
        fs::create_dir_all(root.join("bin")).expect("built-in directory");
        fs::write(builtin_binary(&root, id), b"built-in").expect("built-in Browse");
        let state = root.join("state").join(id);
        fs::create_dir_all(&state).expect("state");
        fs::write(state.join("history"), b"pages").expect("other state");
        let mark = state.join(".private-browser");
        let trial = state.join(".private-browser-development");
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let install_version = |version: &str| {
            let (json, signature, package) = release_for(&seed, id, version);
            refresh_with(&root, &key, |url, _| {
                if url == CATALOG_URL {
                    Ok(json.clone())
                } else {
                    Ok(signature.clone())
                }
            })
            .expect("refresh");
            install_with(&root, id, &key, |_, _| Ok(package.clone())).expect("install");
        };

        fs::write(&mark, [1; 32]).expect("mark");
        fs::write(&trial, [2; 32]).expect("mark of a trial");
        install_version("1.1.0");
        assert!(mark.is_file(), "an update signed somebody out");

        // The same call a computer makes on a mounted card.
        uninstall_using(&root, id, &key).expect("uninstall");
        assert!(!mark.exists(), "removed, and the mark still stands");
        assert!(
            !trial.exists(),
            "removed, and the trial's mark still stands"
        );
        assert!(is_removed(&root, id));
        assert_eq!(fs::read(state.join("history")).expect("state"), b"pages");

        fs::write(&mark, [3; 32]).expect("a save by the copy still running");
        install_version("1.2.0");
        assert!(!mark.exists(), "installed again with what was there before");
        assert!(!is_removed(&root, id));
        fs::remove_dir_all(root).expect("remove test root");
    }

    #[test]
    fn bundled_apps_update_uninstall_and_reinstall_in_place() {
        let root = root();
        fs::create_dir_all(root.join("bin")).expect("built-in directory");
        fs::write(builtin_binary(&root, "todo"), b"built-in todo").expect("built-in Todo");

        let initial = installed(&root).expect("initial installed apps");
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].id, "todo");
        assert_eq!(initial[0].installed_version.as_deref(), Some("1.0.0"));
        assert_eq!(
            resolve(&root, "todo").expect("resolve built-in"),
            builtin_binary(&root, "todo")
        );
        assert_eq!(
            resolve_launch(&root, "todo").expect("launch built-in"),
            builtin_binary(&root, "todo")
        );

        uninstall(&root, "todo").expect("uninstall built-in");
        assert!(installed(&root).expect("removed apps").is_empty());
        assert!(resolve(&root, "todo").is_err());
        assert!(resolve_launch(&root, "todo").is_err());

        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release_for(&seed, "todo", "1.1.0");
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh update");
        install_with(&root, "todo", &key, |_, _| Ok(package.clone())).expect("reinstall");
        let installed = installed_manifests(&root, &key).expect("reinstalled manifest");
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].version(), "1.1.0");
        assert!(!is_uninstalled(&root, "todo").expect("tombstone state"));

        let (json, signature, package) = release_for(&seed, "todo", "1.2.0");
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh second update");
        install_with(&root, "todo", &key, |_, _| Ok(package.clone())).expect("update in place");
        let installed = installed_manifests(&root, &key).expect("updated manifest");
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].version(), "1.2.0");
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn bundled_apps_use_the_same_capabilities_as_their_store_manifests() {
        assert!(builtin_declared("todo")
            .expect("Todo declaration")
            .is_empty());
        let audiobook = builtin_declared("audiobook").expect("Audiobook declaration");
        assert!(audiobook.holds(kobo_policy::Capability::Network));
        assert!(audiobook.holds(kobo_policy::Capability::Audio));
        assert!(audiobook.holds(kobo_policy::Capability::BluetoothAudio));
        // The player is `kobo_sdk::audio::AudioPlayer`, and on a device with
        // no speaker its picker scans, pairs and connects when nothing is
        // connected yet. Those are `bluetooth-control` requests, so an
        // application that shows that player and does not declare it has a
        // Play button that is refused for every reader who has not already
        // paired something -- which is every reader, once.
        assert!(audiobook.holds(kobo_policy::Capability::BluetoothControl));
        assert!(builtin_declared("terminal").is_none());
    }

    #[test]
    fn refresh_install_list_resolve_and_uninstall_are_complete() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        let fetched = |url: &str, _: u32| match url {
            CATALOG_URL => Ok(json.clone()),
            CATALOG_SIGNATURE_URL => Ok(signature.clone()),
            "https://example.test/word-count.cobalt-app" => Ok(package.clone()),
            _ => Err(DeviceError::NotFound),
        };
        let listed = refresh_with(&root, &key, fetched).expect("refresh");
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].is_installed());
        install_with(&root, "word-count", &key, |url, _| {
            if url.ends_with(".cobalt-app") {
                Ok(package.clone())
            } else {
                Err(DeviceError::NotFound)
            }
        })
        .expect("install");
        assert_eq!(
            installed_manifests(&root, &key).expect("installed").len(),
            1
        );
        assert!(app_binary(&root, "word-count").is_file());
        // What decides whether a tapped link may open here.
        let version = |root: &Path| installed_version_using(root, "word-count", &key);
        let installed = version(&root).expect("a version");
        assert_eq!(
            Some(installed),
            installed_version(&root, "word-count", &key).expect("installed")
        );
        assert_eq!(
            installed_version_using(&root, "never-installed", &key),
            None
        );
        crate::awake::agree(&root, "word-count", "Word Count").expect("remember");
        crate::awake::agree(&root, "frame", "Frame").expect("other app");
        uninstall_using(&root, "word-count", &key).expect("uninstall over USB");
        let agreed = crate::awake::agreed(&root);
        assert_eq!(agreed.len(), 1);
        assert_eq!(agreed[0].id, "frame");
        assert_eq!(version(&root), None);
        assert!(installed_manifests(&root, &key)
            .expect("installed")
            .is_empty());
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("reinstall");
        assert_eq!(
            installed_manifests(&root, &key).expect("reinstalled").len(),
            1
        );
        assert!(!apps_root(&root)
            .join(format!("word-count.{UNINSTALLED_SUFFIX}"))
            .exists());
        let _ignored = fs::remove_dir_all(root);
    }

    /// The catalog `json` signed by `seed`, rebuilt as runtimes up to 0.3.33
    /// are given it, with `glyph` in place of every entry's own.
    fn signed_with_glyph(seed: &[u8; 32], json: &[u8], glyph: &str) -> (Vec<u8>, Vec<u8>) {
        let catalog = Catalog::parse_installable(json).expect("catalog");
        let entries = catalog
            .entries()
            .iter()
            .map(|entry| {
                let manifest = entry.manifest();
                CatalogEntry::new(CatalogEntryInput {
                    manifest: Manifest::new(
                        ManifestInput {
                            id: manifest.id().to_owned(),
                            display_name: manifest.display_name().to_owned(),
                            short_label: manifest.short_label().to_owned(),
                            summary: manifest.summary().to_owned(),
                            version: manifest.version().to_owned(),
                            minimum_cobalt_version: manifest.minimum_cobalt_version().to_owned(),
                            glyph: glyph.to_owned(),
                            capabilities: manifest.capabilities().map(str::to_owned).collect(),
                            binary_sha256: manifest.binary_sha256().to_string(),
                            binary_bytes: manifest.binary_bytes(),
                        },
                        kobo_app_store::public_reserved_app_ids(),
                    )
                    .expect("manifest"),
                    package_url: entry.package_url().to_owned(),
                    package_sha256: entry.package_sha256().to_string(),
                    package_bytes: entry.package_bytes(),
                })
                .expect("entry")
            })
            .collect();
        let json = Catalog::new(entries).expect("catalog").to_canonical_bytes();
        let signature = format!("{}\n", sign(&json, seed).expect("signature")).into_bytes();
        (json, signature)
    }

    /// A channel last published before there were two catalogs has only the
    /// earlier one, and a reader on this runtime still gets its Store.
    #[test]
    fn a_channel_without_the_newer_catalog_is_read_from_the_earlier_one() {
        let root = root();
        let seed = [12_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        let mut asked = Vec::new();
        let listed = refresh_with(&root, &key, |url: &str, _: u32| {
            asked.push(url.to_owned());
            match url {
                EARLIER_CATALOG_URL => Ok(json.clone()),
                EARLIER_CATALOG_SIGNATURE_URL => Ok(signature.clone()),
                _ => Err(DeviceError::NotFound),
            }
        })
        .expect("refresh");
        assert_eq!(
            asked,
            [
                CATALOG_URL,
                EARLIER_CATALOG_URL,
                EARLIER_CATALOG_SIGNATURE_URL
            ]
        );
        assert_eq!(listed.len(), 1);
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        assert_eq!(installed_using(&root, &key).expect("installed").len(), 1);
        let _ignored = fs::remove_dir_all(root);
    }

    /// Only a missing catalog is answered with the earlier file. A newer
    /// catalog that times out, or that arrives without its signature, is a
    /// failed publication or a failed network, and the earlier file would
    /// paper over either.
    #[test]
    fn the_earlier_catalog_is_not_read_when_the_newer_one_fails_any_other_way() {
        let root = root();
        let seed = [13_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, _) = release(&seed);
        let earlier = |url: &str| match url {
            EARLIER_CATALOG_URL => Some(Ok(json.clone())),
            EARLIER_CATALOG_SIGNATURE_URL => Some(Ok(signature.clone())),
            _ => None,
        };
        let timed_out = refresh_with(&root, &key, |url: &str, _: u32| {
            earlier(url).unwrap_or(Err(DeviceError::TimedOut))
        });
        assert_eq!(timed_out, Err(DeviceError::TimedOut));
        let unsigned = refresh_with(&root, &key, |url: &str, _: u32| match url {
            CATALOG_URL => Ok(json.clone()),
            _ => earlier(url).unwrap_or(Err(DeviceError::NotFound)),
        });
        assert_eq!(unsigned, Err(DeviceError::NotFound));
        let _ignored = fs::remove_dir_all(root);
    }

    /// The earlier catalog offers a marked application under the glyph it
    /// wore before, while its bundle is signed with the mark. That one
    /// difference is allowed and no other.
    #[test]
    fn an_application_installs_from_the_earlier_catalog_under_its_stand_in_glyph() {
        for (offered, installs) in [("circle", true), ("grid", false), ("dice", true)] {
            let root = root();
            let seed = [14_u8; 32];
            let key = derive_public_key(&seed).expect("key");
            let (json, _, package) = release_marked(
                &seed,
                "backgammon",
                "0.1.17",
                env!("CARGO_PKG_VERSION"),
                "dice",
            );
            let (earlier, earlier_signature) = signed_with_glyph(&seed, &json, offered);
            let listed = refresh_with(&root, &key, |url: &str, _: u32| match url {
                EARLIER_CATALOG_URL => Ok(earlier.clone()),
                EARLIER_CATALOG_SIGNATURE_URL => Ok(earlier_signature.clone()),
                _ => Err(DeviceError::NotFound),
            })
            .expect("refresh");
            assert_eq!(listed[0].glyph, launcher_glyph(offered));
            let installed = install_with(&root, "backgammon", &key, |_, _| Ok(package.clone()));
            if installs {
                installed.expect("install");
                let apps = installed_using(&root, &key).expect("installed apps");
                let app = apps.iter().find(|app| app.id == "backgammon").expect("app");
                assert_eq!(
                    app.glyph,
                    Glyph::Dice,
                    "the installed manifest is the bundle's"
                );
            } else {
                assert_eq!(
                    installed,
                    Err(DeviceError::Integrity),
                    "offered as {offered}"
                );
            }
            let _ignored = fs::remove_dir_all(root);
        }
    }

    /// Every mark the publisher accepts is one this runtime draws, and the
    /// glyph the earlier catalog shows in its place is the one a frame below
    /// protocol 18 carries in its place, so an application looks the same to
    /// an older reader whichever way the picture reaches it.
    #[test]
    fn each_mark_stands_in_as_the_same_glyph_in_the_earlier_catalog_and_on_the_wire() {
        use kobo_protocol::{decode, encode, Frame, Message, QUIET_TYPE_VERSION};
        use kobo_ui::{ActionId, Node, NodeId, Screen, Tile, TileShape};
        let below_eighteen = |glyph: Glyph| {
            let frame = Frame {
                version: QUIET_TYPE_VERSION,
                request_id: 1,
                message: Message::SetScreen(Screen::new(
                    1,
                    vec![Node::TileGrid {
                        id: NodeId(1),
                        tiles: vec![Tile::new(ActionId(1), "App", glyph)],
                        shape: TileShape::Square,
                    }],
                )),
            };
            let Message::SetScreen(screen) = decode(&encode(&frame).expect("encodes"))
                .expect("decodes")
                .message
            else {
                panic!("expected a screen");
            };
            let [Node::TileGrid { tiles, .. }] = screen.nodes.as_slice() else {
                panic!("expected one tile grid");
            };
            tiles[0].glyph
        };
        let mut marks = 0;
        for name in kobo_app_store::mark_names() {
            let drawn = glyph(name).unwrap_or_else(|| panic!("{name} is published but not drawn"));
            let earlier = kobo_app_store::earlier_glyph(name).expect("stand-in");
            let wire = below_eighteen(drawn);
            // Two marks were glyphs before protocol 18 and travel as
            // themselves; every other one has to stand in identically.
            if wire != drawn {
                marks += 1;
                assert_eq!(glyph(earlier), Some(wire), "{name}");
            }
        }
        assert_eq!(marks, 35);
    }

    /// A glyph name this runtime has never heard of costs the application its
    /// picture rather than costing the owner the Store, which is what a
    /// runtime that refused it would do to every reader the day a later
    /// release gave some application a new mark.
    #[test]
    fn an_application_whose_glyph_this_runtime_cannot_draw_is_listed_and_installed_as_an_app() {
        for (name, drawn) in [("a-later-mark", Glyph::App), ("dice", Glyph::Dice)] {
            let root = root();
            let seed = [11_u8; 32];
            let key = derive_public_key(&seed).expect("key");
            let (json, signature, package) = release_marked(
                &seed,
                "backgammon",
                "0.1.17",
                env!("CARGO_PKG_VERSION"),
                name,
            );
            let listed = refresh_with(&root, &key, |url: &str, _: u32| match url {
                CATALOG_URL => Ok(json.clone()),
                CATALOG_SIGNATURE_URL => Ok(signature.clone()),
                _ => Err(DeviceError::NotFound),
            })
            .expect("refresh");
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].glyph, drawn);
            install_with(&root, "backgammon", &key, |_, _| Ok(package.clone())).expect("install");
            let installed = installed_using(&root, &key).expect("installed apps");
            let entry = installed
                .iter()
                .find(|app| app.id == "backgammon")
                .expect("installed backgammon");
            assert_eq!(entry.glyph, drawn);
            let _ignored = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn an_installed_manifest_without_its_binary_fails_closed() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");

        assert_eq!(
            resolve_using(&root, "word-count", &key).expect("resolve Store app"),
            app_binary(&root, "word-count")
        );
        assert!(!builtin_binary(&root, "word-count").exists());
        fs::remove_file(app_binary(&root, "word-count")).expect("remove installed binary");

        for check in [Check::Full, Check::Listing] {
            assert!(matches!(
                installed_with_key(&root, &key, check),
                Err(DeviceError::Integrity)
            ));
        }
        assert!(resolve_using(&root, "word-count", &key)
            .expect_err("missing binary must not resolve")
            .contains("invalid"));
        assert_eq!(
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())),
            Err(DeviceError::Integrity)
        );

        uninstall_using(&root, "word-count", &key).expect("remove corrupt installation");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone()))
            .expect("clean reinstall");
        assert!(app_binary(&root, "word-count").is_file());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn remote_install_plans_distinguish_new_updated_current_and_included_apps() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        let plan = prepare_remote_install_with(&root, "word-count", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("new plan");
        assert_eq!(
            plan,
            RemoteInstallPlan {
                outcome: RemoteInstallOutcome::Installed {
                    id: "word-count".to_owned()
                },
                install: true
            }
        );
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        let plan = prepare_remote_install_with(&root, "word-count", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("current plan");
        assert_eq!(
            plan.outcome,
            RemoteInstallOutcome::AlreadyInstalled {
                id: "word-count".to_owned()
            }
        );
        assert!(!plan.install);

        let (updated_json, updated_signature, _) = release_for(&seed, "word-count", "1.1.0");
        let plan = prepare_remote_install_with(&root, "word-count", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(updated_json.clone())
            } else {
                Ok(updated_signature.clone())
            }
        })
        .expect("update plan");
        assert_eq!(
            plan.outcome,
            RemoteInstallOutcome::Updated {
                id: "word-count".to_owned()
            }
        );
        assert!(plan.install);

        let included_root = root.with_extension("included");
        let _ignored = fs::remove_dir_all(&included_root);
        fs::create_dir_all(included_root.join("bin")).expect("built-in directory");
        fs::write(builtin_binary(&included_root, "todo"), b"built-in todo").expect("built-in Todo");
        let (included_json, included_signature, _) = release_for(&seed, "todo", "1.0.0");
        let plan = prepare_remote_install_with(&included_root, "todo", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(included_json.clone())
            } else {
                Ok(included_signature.clone())
            }
        })
        .expect("included plan");
        assert_eq!(
            plan.outcome,
            RemoteInstallOutcome::Included {
                id: "todo".to_owned()
            }
        );
        assert!(!plan.install);
        let _ignored = fs::remove_dir_all(root);
        let _ignored = fs::remove_dir_all(included_root);
    }

    #[test]
    fn an_installed_app_absent_from_the_signed_catalog_is_unavailable() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");

        let (other_json, other_signature, _) = release_for(&seed, "notes", "1.0.0");
        let plan = prepare_remote_install_with(&root, "word-count", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(other_json.clone())
            } else {
                Ok(other_signature.clone())
            }
        })
        .expect("unavailable plan");
        assert_eq!(
            plan.outcome,
            RemoteInstallOutcome::Unavailable {
                id: "word-count".to_owned()
            }
        );
        assert!(!plan.install);
        let installed =
            installed_with_key(&root, &key, Check::Full).expect("installed app remains");
        assert!(installed.iter().any(|app| app.id == "word-count"));
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn a_remote_app_requiring_newer_cobalt_reports_the_required_version() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, _) = release_for_minimum(&seed, "word-count", "1.0.0", "999.0.0");
        let plan = prepare_remote_install_with(&root, "word-count", &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("compatibility plan");
        assert_eq!(
            plan.outcome,
            RemoteInstallOutcome::RequiresCobalt {
                id: "word-count".to_owned(),
                minimum_cobalt_version: "999.0.0".to_owned(),
            }
        );
        assert!(!plan.install);
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn the_cached_catalog_says_how_large_each_application_is_and_nothing_without_one() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        assert_eq!(
            catalog_sizes_using(&root, UpdateChannel::Stable, &key),
            Err(DeviceError::NotFound)
        );
        let (json, signature, _) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        assert_eq!(
            catalog_sizes_using(&root, UpdateChannel::Stable, &key).expect("sizes"),
            [(
                "word-count".to_owned(),
                "word-count app binary".len() as u64
            )]
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn an_install_onto_another_cobalt_is_judged_by_that_cobalt_and_not_this_build() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) =
            release_for_minimum(&seed, "word-count", "1.0.0", "999.0.0");
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");

        // This build is older than the package asks for, and so is a reader
        // on 998; neither may take it.
        assert_eq!(
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())),
            Err(DeviceError::InvalidInput)
        );
        assert_eq!(
            install_onto_using(
                &root,
                "word-count",
                UpdateChannel::Stable,
                &key,
                "998.9.9",
                |_, _| Ok(package.clone())
            ),
            Err(DeviceError::InvalidInput)
        );
        assert!(installed_manifests(&root, &key)
            .expect("nothing installed")
            .is_empty());

        // A reader that is new enough takes it, whatever this build is.
        install_onto_using(
            &root,
            "word-count",
            UpdateChannel::Stable,
            &key,
            "999.0.0",
            |_, _| Ok(package.clone()),
        )
        .expect("install onto a newer Cobalt");
        assert_eq!(
            installed_manifests(&root, &key).expect("installed")[0].version(),
            "1.0.0"
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn a_bad_refresh_never_replaces_the_last_verified_catalog() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, _) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("first refresh");
        assert_eq!(
            refresh_with(&root, &key, |url, _| {
                if url == CATALOG_URL {
                    Ok(json.clone())
                } else {
                    Ok(b"0".repeat(128))
                }
            }),
            Err(DeviceError::Integrity)
        );
        assert_eq!(
            catalog_info(
                &root,
                &read_cached_catalog(&root, &key).expect("cache"),
                &key,
            )
            .expect("listing")
            .len(),
            1
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn stable_and_beta_catalogs_have_separate_urls_and_verified_caches() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (stable_json, stable_signature, _) = release_for(&seed, "word-count", "1.0.0");
        let (beta_json, beta_signature, _) = release_for(&seed, "word-count", "2.0.0");

        refresh_channel_with(&root, UpdateChannel::Stable, &key, |url, _| match url {
            CATALOG_URL => Ok(stable_json.clone()),
            CATALOG_SIGNATURE_URL => Ok(stable_signature.clone()),
            _ => Err(DeviceError::NotFound),
        })
        .expect("stable refresh");
        refresh_channel_with(&root, UpdateChannel::Beta, &key, |url, _| match url {
            BETA_CATALOG_URL => Ok(beta_json.clone()),
            BETA_CATALOG_SIGNATURE_URL => Ok(beta_signature.clone()),
            _ => Err(DeviceError::NotFound),
        })
        .expect("beta refresh");

        assert_eq!(
            read_channel_catalog(&root, UpdateChannel::Stable, &key)
                .expect("stable cache")
                .entries()[0]
                .manifest()
                .version(),
            "1.0.0"
        );
        assert_eq!(
            read_channel_catalog(&root, UpdateChannel::Beta, &key)
                .expect("beta cache")
                .entries()[0]
                .manifest()
                .version(),
            "2.0.0"
        );
        assert!(catalog_cache(&root, UpdateChannel::Stable).is_dir());
        assert!(catalog_cache(&root, UpdateChannel::Beta).is_dir());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn opting_out_of_beta_never_downgrades_an_installed_app() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (stable_json, stable_signature, stable_package) =
            release_for(&seed, "word-count", "1.0.0");
        let (beta_json, beta_signature, beta_package) = release_for(&seed, "word-count", "2.0.0");
        refresh_channel_with(&root, UpdateChannel::Beta, &key, |url, _| {
            if url == BETA_CATALOG_URL {
                Ok(beta_json.clone())
            } else {
                Ok(beta_signature.clone())
            }
        })
        .expect("beta refresh");
        install_channel_with(&root, "word-count", UpdateChannel::Beta, &key, |_, _| {
            Ok(beta_package.clone())
        })
        .expect("beta install");
        refresh_channel_with(&root, UpdateChannel::Stable, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(stable_json.clone())
            } else {
                Ok(stable_signature.clone())
            }
        })
        .expect("stable refresh");

        let stable_listing = catalog_info(
            &root,
            &read_channel_catalog(&root, UpdateChannel::Stable, &key).expect("stable cache"),
            &key,
        )
        .expect("stable listing");
        let entry = stable_listing
            .iter()
            .find(|entry| entry.id == "word-count")
            .expect("word-count");
        assert_eq!(entry.installed_version.as_deref(), Some("2.0.0"));
        assert!(!entry.has_update());

        install_channel_with(&root, "word-count", UpdateChannel::Stable, &key, |_, _| {
            Ok(stable_package.clone())
        })
        .expect("stable install is a no-op");
        assert_eq!(
            installed_manifest(&root, "word-count", &key)
                .expect("installed beta remains")
                .version(),
            "2.0.0"
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn interrupted_install_and_uninstall_renames_recover_the_working_copy() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");

        let apps = apps_root(&root);
        fs::rename(apps.join("word-count"), apps.join("word-count.prev"))
            .expect("interrupt install");
        assert_eq!(
            installed_manifests(&root, &key)
                .expect("recover install")
                .len(),
            1
        );
        assert!(apps.join("word-count").is_dir());

        fs::rename(apps.join("word-count"), apps.join("word-count.removed"))
            .expect("interrupt uninstall");
        assert_eq!(
            installed_manifests(&root, &key)
                .expect("recover uninstall")
                .len(),
            1
        );
        assert!(apps.join("word-count").is_dir());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn the_listing_measures_the_binary_and_leaves_its_bytes_to_launch() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        let binary_path = app_binary(&root, "word-count");
        let mut binary = fs::read(&binary_path).expect("binary");

        // Same length, different bytes: still listed, refused where it would
        // run, and refused as the installed version an install would skip.
        binary[0] ^= 1;
        fs::write(&binary_path, &binary).expect("flip one byte");
        let listed = installed_using(&root, &key).expect("listing reads only the length");
        assert!(listed.iter().any(|app| app.id == "word-count"));
        assert!(resolve_using(&root, "word-count", &key).is_err());
        assert_eq!(
            installed_with_key(&root, &key, Check::Full),
            Err(DeviceError::Integrity)
        );

        // A different length is caught without reading a byte.
        binary.pop();
        fs::write(&binary_path, &binary).expect("truncate");
        assert_eq!(installed_using(&root, &key), Err(DeviceError::Integrity));
        let _ignored = fs::remove_dir_all(root);
    }

    /// The copy an update keeps sits beside every application that has been
    /// updated, so it cannot be what sends a listing off to read binaries.
    #[test]
    fn an_updated_application_is_listed_without_its_binary_being_read() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let apps = apps_root(&root);
        assert!(apps.join("word-count.prev").is_dir());

        // Broken in the one way only reading the bytes would find. A listing
        // that hashed the binary would put the kept copy back in its place.
        let binary_path = app_binary(&root, "word-count");
        let mut binary = fs::read(&binary_path).expect("binary");
        binary[0] ^= 1;
        fs::write(&binary_path, &binary).expect("flip one byte");

        let listed = installed_using(&root, &key).expect("listing reads only the length");
        assert!(listed.iter().any(|app| app.id == "word-count"));
        assert!(apps.join("word-count.prev").is_dir());
        assert_eq!(fs::read(&binary_path).expect("binary"), binary);
        let _ignored = fs::remove_dir_all(root);
    }

    /// Launch hashes what it runs, so launch is where a binary that changed
    /// under the right length is found, and the kept copy is run instead.
    #[test]
    fn an_updated_application_whose_bytes_changed_is_opened_from_the_kept_copy() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let binary_path = app_binary(&root, "word-count");
        let whole = fs::read(&binary_path).expect("binary");
        // An unwritable destination must leave the good update and its
        // fallback in place.
        assert!(admit_using(&root, "word-count", &key, Some(&root)).is_err());
        assert!(apps_root(&root).join("word-count.prev").is_dir());
        let mut broken = whole.clone();
        broken[0] ^= 1;
        fs::write(&binary_path, &broken).expect("flip one byte");

        admit_using(&root, "word-count", &key, Some(&root.join("staged")))
            .expect("the kept copy is admitted");
        assert_eq!(
            fs::read(root.join("staged")).expect("staged program"),
            whole
        );
        assert!(!apps_root(&root).join("word-count.prev").exists());

        // With no copy kept there is nothing to fall back on, and the broken
        // binary is refused as it always was.
        fs::write(&binary_path, &broken).expect("flip one byte again");
        assert!(
            admit_using(&root, "word-count", &key, Some(&root.join("staged")))
                .err()
                .is_some_and(|why| why.contains("invalid"))
        );
        let _ignored = fs::remove_dir_all(root);
    }

    /// A binary that cannot be read at all is as much a reason to fall back
    /// as one whose bytes are wrong.
    #[cfg(unix)]
    #[test]
    fn an_updated_application_that_cannot_be_read_is_opened_from_the_kept_copy() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let binary_path = app_binary(&root, "word-count");
        let whole = fs::read(&binary_path).expect("binary");

        // A folder where the binary should be has no length recovery would
        // accept, so stand in for a failed read with a file of the right
        // length that this process may not open.
        fs::set_permissions(&binary_path, fs::Permissions::from_mode(0o000)).expect("lock");
        if fs::read(&binary_path).is_ok() {
            // Root reads through any mode, and then there is no failure here
            // to fall back from.
            let _ignored = fs::remove_dir_all(root);
            return;
        }

        admit_using(&root, "word-count", &key, Some(&root.join("staged")))
            .expect("the kept copy is admitted");
        assert_eq!(
            fs::read(root.join("staged")).expect("staged program"),
            whole
        );
        assert_eq!(
            installed_manifest(&root, "word-count", &key)
                .expect("the restored copy verifies")
                .version(),
            "1.0.0"
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn a_kept_earlier_copy_leaves_the_listing_to_measure_and_launch_to_roll_back() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        // Installed twice, so the first copy is kept beside the live one, as
        // every update leaves it.
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let apps = apps_root(&root);
        assert!(apps.join("word-count.prev").is_dir());
        let binary_path = app_binary(&root, "word-count");
        let mut binary = fs::read(&binary_path).expect("binary");
        binary[0] ^= 1;
        fs::write(&binary_path, &binary).expect("flip one byte");

        // The listing judges the live copy by its length, as it does every
        // other, so it neither reads the bytes nor swaps the copies.
        let listed = installed_using(&root, &key).expect("listing");
        assert!(listed.iter().any(|app| app.id == "word-count"));
        assert!(apps.join("word-count.prev").is_dir());
        assert_eq!(fs::read(&binary_path).expect("still live"), binary);

        // Launch reads them, finds the damage and puts the earlier copy back.
        assert!(resolve_using(&root, "word-count", &key).is_ok());
        assert_ne!(fs::read(&binary_path).expect("restored"), binary);
        assert!(!apps.join("word-count.prev").exists());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn an_install_reads_only_the_application_it_replaces() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let refresh_from = |json: &[u8], signature: &[u8]| {
            refresh_with(&root, &key, |url, _| {
                if url == CATALOG_URL {
                    Ok(json.to_vec())
                } else {
                    Ok(signature.to_vec())
                }
            })
            .expect("refresh");
        };
        let (json, signature, package) = release_for(&seed, "other", "1.0.0");
        refresh_from(&json, &signature);
        install_with(&root, "other", &key, |_, _| Ok(package.clone())).expect("install other");

        // A binary the install has no business reading, broken in a way only
        // hashing it would find.
        let binary_path = app_binary(&root, "other");
        let mut binary = fs::read(&binary_path).expect("binary");
        binary[0] ^= 1;
        fs::write(&binary_path, &binary).expect("flip one byte");
        assert_eq!(
            installed_with_key(&root, &key, Check::Full),
            Err(DeviceError::Integrity)
        );

        let (json, signature, package) = release(&seed);
        refresh_from(&json, &signature);
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone()))
            .expect("installing one app never reads another");
        assert_eq!(
            installed_manifest(&root, "word-count", &key)
                .expect("installed")
                .version(),
            "1.0.0"
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn admission_stages_only_the_bytes_it_verified() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release_for(&seed, "multi-chunk", "1.0.0");
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "multi-chunk", &key, |_, _| Ok(package.clone())).expect("install");
        let binary_path = app_binary(&root, "multi-chunk");
        let installed = fs::read(&binary_path).expect("binary");
        let manifest = installed_manifest(&root, "multi-chunk", &key).expect("manifest");

        let admitted =
            admit_using(&root, "multi-chunk", &key, Some(&root.join("staged"))).expect("admit");
        assert_eq!(
            fs::read(root.join("staged")).expect("staged program"),
            installed
        );
        assert_eq!(&admitted.declared, manifest.declared_capabilities());

        for wrong in [
            &installed[..installed.len() - 1],
            &[&installed[..], b"x"].concat(),
        ] {
            fs::write(&binary_path, wrong).expect("wrong size");
            assert!(admit_using(&root, "multi-chunk", &key, None).is_err());
        }
        let mut tampered = installed;
        tampered[8192] ^= 1;
        fs::write(&binary_path, tampered).expect("tamper binary");
        assert!(
            admit_using(&root, "multi-chunk", &key, Some(&root.join("staged")))
                .err()
                .is_some_and(|error| error.contains("invalid"))
        );
        assert!(admit_using(&root, "store", &key, Some(&root.join("staged"))).is_err());
        let _ignored = fs::remove_dir_all(root);
    }

    /// Having passed once excuses the same bytes, signature and key, and
    /// nothing else.
    #[test]
    fn a_manifest_that_passed_is_checked_again_when_anything_about_it_changes() {
        let root = root();
        let seed = [11_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        let directory = apps_root(&root).join("word-count");
        let read = |key: &Ed25519PublicKey| read_signed_manifest(&directory, "word-count", key);
        let passed = read(&key).expect("a good manifest");
        assert_eq!(read(&key), Ok(passed.clone()));

        for name in ["manifest.json", "manifest.json.sig"] {
            let path = directory.join(name);
            let good = fs::read(&path).expect("read");
            let mut changed = good.clone();
            let last = changed
                .iter()
                .rposition(u8::is_ascii_digit)
                .expect("a digit");
            changed[last] = if changed[last] == b'1' { b'2' } else { b'1' };
            fs::write(&path, changed).expect("change it");
            assert_eq!(read(&key), Err(DeviceError::Integrity), "{name}");
            fs::write(&path, good).expect("put it back");
            assert_eq!(read(&key), Ok(passed.clone()), "{name}");
        }
        let other = derive_public_key(&[12_u8; 32]).expect("key");
        assert_eq!(read(&other), Err(DeviceError::Integrity));
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn installed_manifest_signature_and_binary_are_verified_every_time() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        let install = || {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        };
        let clean_reinstall = || {
            uninstall_using(&root, "word-count", &key).expect("remove corrupt installation");
            install();
        };

        install();
        let directory = apps_root(&root).join("word-count");
        let manifest_path = directory.join("manifest.json");
        let mut manifest = fs::read(&manifest_path).expect("manifest");
        let version = manifest
            .windows(5)
            .position(|window| window == b"1.0.0")
            .expect("version");
        manifest[version + 4] = b'1';
        fs::write(&manifest_path, manifest).expect("tamper manifest");
        assert_eq!(
            read_installed_manifest(&directory, "word-count", &key),
            Err(DeviceError::Integrity)
        );

        clean_reinstall();
        let signature_path = directory.join("manifest.json.sig");
        let mut manifest_signature = fs::read(&signature_path).expect("signature");
        manifest_signature[0] = if manifest_signature[0] == b'0' {
            b'1'
        } else {
            b'0'
        };
        fs::write(&signature_path, manifest_signature).expect("tamper signature");
        assert_eq!(
            read_installed_manifest(&directory, "word-count", &key),
            Err(DeviceError::Integrity)
        );

        clean_reinstall();
        let binary_path = app_binary(&root, "word-count");
        let mut binary = fs::read(&binary_path).expect("binary");
        binary[0] ^= 1;
        fs::write(binary_path, binary).expect("tamper binary");
        assert_eq!(
            read_installed_manifest(&directory, "word-count", &key),
            Err(DeviceError::Integrity)
        );
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_current_app_recovers_only_from_a_verified_previous_copy() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let apps = apps_root(&root);
        fs::write(
            apps.join("word-count").join("manifest.json.sig"),
            b"invalid",
        )
        .expect("corrupt current");
        assert_eq!(
            installed_manifest(&root, "word-count", &key)
                .expect("recover")
                .version(),
            "1.0.0"
        );
        assert!(!apps.join("word-count.prev").exists());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn interrupted_catalog_write_recovers_the_last_verified_pair() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, _) = release(&seed);
        write_catalog_cache(&root, &json, &signature).expect("cache");
        let store = cache_root(&root);
        fs::rename(
            catalog_cache(&root, UpdateChannel::Stable),
            store.join("catalog.prev"),
        )
        .expect("retire cache");
        fs::create_dir(store.join("catalog.next")).expect("stage cache");
        fs::write(store.join("catalog.next/catalog.json"), b"incomplete").expect("partial cache");

        assert_eq!(
            read_cached_catalog(&root, &key)
                .expect("recover cache")
                .entries()
                .len(),
            1
        );
        assert!(catalog_cache(&root, UpdateChannel::Stable)
            .join("catalog.json.sig")
            .is_file());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn committed_uninstall_never_restores_a_retired_copy() {
        let root = root();
        let seed = [9_u8; 32];
        let key = derive_public_key(&seed).expect("key");
        let (json, signature, package) = release(&seed);
        refresh_with(&root, &key, |url, _| {
            if url == CATALOG_URL {
                Ok(json.clone())
            } else {
                Ok(signature.clone())
            }
        })
        .expect("refresh");
        for _ in 0..2 {
            install_with(&root, "word-count", &key, |_, _| Ok(package.clone())).expect("install");
        }
        let apps = apps_root(&root);
        remove_directory(&apps.join("word-count.prev")).expect("retire previous");
        fs::rename(apps.join("word-count"), apps.join("word-count.removed"))
            .expect("begin uninstall");
        fs::write(
            apps.join(format!("word-count.{UNINSTALLED_SUFFIX}")),
            b"committed\n",
        )
        .expect("commit uninstall");

        assert!(installed_manifests(&root, &key)
            .expect("recover committed uninstall")
            .is_empty());
        assert!(!apps.join("word-count").exists());
        assert!(!apps.join("word-count.prev").exists());
        assert!(apps
            .join(format!("word-count.{UNINSTALLED_SUFFIX}"))
            .is_file());
        let _ignored = fs::remove_dir_all(root);
    }

    #[test]
    fn unknown_glyphs_and_incompatible_versions_are_refused() {
        assert_eq!(glyph("not-a-glyph"), None);
        assert_eq!(launcher_glyph("not-a-glyph"), Glyph::App);
        assert!(kobo_app_store::cobalt_version_at_least("0.2.0", "0.1.9"));
        assert!(!kobo_app_store::cobalt_version_at_least("0.1.8", "0.1.9"));
        assert!(!kobo_app_store::cobalt_version_at_least("nightly", "0.1.9"));
    }

    #[test]
    fn cancelling_a_queued_install_leaves_the_running_update_alone() {
        let background = Download::default();
        let queued = Download::default();
        let running = background.in_pieces(LEAST_PIECE + 1, |offset, size| {
            if offset > 0 {
                assert_eq!(queued.arrived(), (0, 0));
                queued.stop_install();
                assert_eq!(background.arrived(), (offset, LEAST_PIECE + 1));
            }
            Ok(vec![0; size as usize])
        });
        assert!(running.is_ok());
        assert!(queued
            .in_pieces(1, |_, _| panic!("queued work must not start"))
            .is_err());
    }
    #[test]
    fn an_application_comes_in_pieces_that_can_be_counted_and_stopped() {
        let size = PIECES * LEAST_PIECE + 10;
        let whole: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
        let part =
            |offset: u32, most: u32| whole[offset as usize..(offset + most) as usize].to_vec();
        {
            let download = Download::default();
            let mut seen = Vec::new();
            let package = download.in_pieces(size, |offset, most| {
                assert_eq!(download.arrived(), (offset, size));
                seen.push(offset);
                Ok(part(offset, most))
            });
            assert_eq!(package, Ok(whole.clone()));
            assert_eq!(seen.len(), PIECES as usize);
            assert_eq!(download.arrived(), (size, size));
        }

        {
            let download = Download::default();
            let mut asked = 0;
            let package = download.in_pieces(size, |offset, most| {
                asked += 1;
                download.stop_install();
                Ok(part(offset, most))
            });
            assert!(package.is_err());
            assert_eq!(asked, 1, "nothing is asked for once it is given up");
        }
        let download = Download::default();
        assert!(download.in_pieces(size, |_, _| Ok(Vec::new())).is_err());
        let small = download.in_pieces(5, |_, most| Ok(vec![1; most as usize]));
        assert_eq!(small, Ok(vec![1; 5]), "a stop is not kept for the next");
        let refused = Err(kobo_protocol::TaskError::Unreachable);
        let cancelled = download.finish_download(refused, || {
            download.stop_install();
            Ok(vec![1; 5])
        });
        assert_eq!(cancelled, Err(kobo_protocol::TaskError::TimedOut));
        assert!(download
            .finish_download(Ok(vec![1]), || panic!("no retry"))
            .is_err());
    }
}
