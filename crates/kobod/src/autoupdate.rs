//! Background updates the runtime performs on its own.
//!
//! Two switches, both on until the owner turns one off: the platform keeps
//! itself current, and installed applications keep themselves current. The
//! switches live in a small file under the runtime's state directory rather
//! than in memory, because the choice belongs to the owner and has to outlive
//! every session and every update.
//!
//! Everything here is deliberately quiet. Checking is done from a background
//! thread; applying is done by the panel loop when nobody has touched the
//! screen for a while. A failure leaves a line in the journal and nothing on
//! the panel: a reader who wants to watch an update happen has the settings
//! screen, which is exactly what it is for.
//!
//! A failure is also never the end of it. A release is looked for in two
//! places before a check counts as failed, and a check or an install that did
//! fail is tried again soon, on [`Schedule`]'s terms, not at the next
//! ordinary check hours later.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kobo_app_store::published::{self, Published};
use kobo_protocol::{DeviceError, TaskError, UpdateChannel};

/// The listing of releases, asked when the addresses in
/// [`kobo_app_store::published`] did not lead to one. That module says why it
/// is no longer the first or the only place to look. The settings screen
/// looks in the same two places in the same order, so the two cannot disagree
/// about what "newest" means.
const STABLE_RELEASES: &str = "https://api.github.com/repos/BandarLabs/Cobalt/releases/latest";
/// The newest releases, rather than all of them.
///
/// GitHub cannot be asked for prereleases alone, so the newest beta has to be
/// picked out of a listing that also carries the stable ones. Asking for every
/// release meant a reply that grew with the project: at thirty-four releases it
/// was 880 KB, against a ceiling of one megabyte on the readers that shipped
/// before this, and the failure at the ceiling is silent -- an update check
/// that finds nothing looks exactly like a reader that is up to date.
///
/// Twenty is chosen against how releases actually appear. Betas are the most
/// frequent tag here, so the newest one has never been far from the top; the
/// case this gives up on is twenty consecutive releases without a single beta,
/// by which time nobody is waiting on a beta anyway.
const BETA_RELEASES: &str = "https://api.github.com/repos/BandarLabs/Cobalt/releases?per_page=20";

/// The most a release listing is allowed to be.
///
/// "A few kilobytes" describes the stable reply, which is one release. The beta
/// reply is every release this repository has ever published, because the
/// newest prerelease cannot be found without looking past the stable ones, and
/// each carries its full asset list: 29 releases already answer 680 KiB, two
/// thirds of the 1 MiB this used to allow, and every release adds about 23 KiB.
///
/// The ceiling would therefore have been reached by ordinary publishing, and a
/// listing refused here is indistinguishable from having no update: the caller
/// discards the error with `.ok()?`, so beta readers would simply have stopped
/// being offered updates, with nothing said about why.
const RELEASE_LIMIT: u32 = 8 * 1024 * 1024;

const MANIFEST_LIMIT: u32 = 64 * 1024;
const SIGNATURE_LIMIT: u32 = 1024;

/// The file holding the owner's two choices, under `root/state`.
const STATE_FILE: &str = "auto-update";

/// The owner's standing choices about background updates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences {
    /// Whether the platform replaces itself when a newer release is published.
    pub cobalt: bool,
    /// Whether installed applications are replaced when the catalog moves on.
    pub apps: bool,
    /// Which platform and application release streams are consulted.
    pub channel: UpdateChannel,
}

impl Default for Preferences {
    /// Both on. A reader who never opens the settings screen still gets
    /// fixes, which is the point of publishing them.
    fn default() -> Self {
        Self {
            cobalt: true,
            apps: true,
            channel: UpdateChannel::Stable,
        }
    }
}

/// Everything the checker found that is newer than what is installed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    /// The channel this plan was resolved from.
    pub channel: UpdateChannel,
    /// Catalog applications whose installed version is no longer current.
    pub apps: Vec<String>,
    /// A newer platform release, verified digest and all, or nothing.
    pub platform: Option<PlatformUpdate>,
    /// The owner asked for this check, from a computer. A platform release
    /// found by it is installed even with the standing switch off: the
    /// switch says what the reader does unasked.
    pub asked: bool,
}

impl Plan {
    /// Whether there is anything to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty() && self.platform.is_none()
    }

    /// Whether there is anything to do while the application `showing` is on
    /// the panel, which is never replaced under whoever is using it.
    #[must_use]
    pub fn can_go_on(&self, showing: Option<&str>) -> bool {
        self.platform.is_some() || self.apps.iter().any(|id| Some(id.as_str()) != showing)
    }

    /// Takes the next application to update, leaving the one `showing` in
    /// the plan for when it has been left. Dropped from the plan, an
    /// application its owner always has open was never updated at all.
    pub fn next_app(&mut self, showing: Option<&str>) -> Option<String> {
        let next = self
            .apps
            .iter()
            .position(|id| Some(id.as_str()) != showing)?;
        Some(self.apps.remove(next))
    }
}

/// One installable platform release with the digest that vouches for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformUpdate {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

/// Reads the owner's choices. A missing or unreadable file is the default,
/// not an error: the file only exists once somebody has turned something off
/// or on again, and before that the answer is "both on".
#[must_use]
pub fn preferences(root: &Path) -> Preferences {
    fs::read_to_string(state_file(root))
        .ok()
        .map_or_else(Preferences::default, |text| parse(&text))
}

/// Records the owner's choices so they survive restarts and updates.
///
/// # Errors
///
/// [`DeviceError::Backend`] when the book partition refuses the write.
pub fn set_preferences(root: &Path, chosen: Preferences) -> Result<(), DeviceError> {
    let path = state_file(root);
    let parent = path.parent().ok_or(DeviceError::Backend)?;
    fs::create_dir_all(parent).map_err(|_| DeviceError::Backend)?;
    // Written beside and renamed over, so a power cut mid-write leaves the
    // old choices rather than half a file.
    let next = path.with_extension("next");
    let mut file = fs::File::create(&next).map_err(|_| DeviceError::Backend)?;
    file.write_all(render(chosen).as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|_| DeviceError::Backend)?;
    fs::rename(&next, &path).map_err(|_| DeviceError::Backend)?;
    // The rename is a directory entry, so the directory is synced too, or a
    // power cut could forget a choice the file itself already kept.
    kobo_protocol::durability::sync_directory(parent).map_err(|_| DeviceError::Backend)
}

/// When the next unasked check is due.
///
/// The ordinary wait is [`Schedule::EVERY`]. After a check that could not be
/// made, or an install that failed, the next one comes much sooner, and later
/// each time it goes on failing: a server having a bad minute is asked again
/// in a minute, and a package that will never install is not downloaded all
/// day on somebody's battery.
///
/// Times are counted from when the reader started and include the time it
/// slept. Counted awake, six hours took a week on a reader used an hour a
/// day.
#[derive(Debug)]
pub struct Schedule {
    due: Duration,
    /// Failures since the last time everything went through.
    misses: usize,
    /// Something found by the last check could not be installed.
    install_failed: bool,
}

impl Schedule {
    /// How long after a session starts the first check runs. Late enough that
    /// bringing the network up and drawing the launcher are not competing
    /// with it.
    const FIRST: Duration = Duration::from_secs(120);
    /// How long after a check that went through the next one runs.
    const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
    /// How long after each failure in a row the next check runs.
    const AGAIN: [Duration; 5] = [
        Duration::from_secs(60),
        Duration::from_secs(5 * 60),
        Duration::from_secs(15 * 60),
        Duration::from_secs(60 * 60),
        Duration::from_secs(3 * 60 * 60),
    ];
    /// How long a due check waits for Wi-Fi before it is tried regardless. A
    /// reader whose radio cannot be made out still gets its updates.
    const WITHOUT_WIFI: Duration = Duration::from_secs(30 * 60);

    #[must_use]
    pub const fn starting(now: Duration) -> Self {
        Self {
            due: now.saturating_add(Self::FIRST),
            misses: 0,
            install_failed: false,
        }
    }

    /// Whether to check now. A check that is due while Wi-Fi is off runs as
    /// soon as it is back.
    #[must_use]
    pub fn is_due(&self, now: Duration, online: impl FnOnce() -> bool) -> bool {
        now >= self.due && (now >= self.due.saturating_add(Self::WITHOUT_WIFI) || online())
    }

    /// A check has been made. `complete` is whether everything it looked for
    /// could be read.
    pub fn checked(&mut self, now: Duration, complete: bool) {
        if !complete {
            self.miss(now);
            return;
        }
        // One check after a failed install finds the same thing again, which
        // says nothing about whether it will install this time.
        if !std::mem::take(&mut self.install_failed) {
            self.misses = 0;
        }
        self.due = now.saturating_add(Self::EVERY);
    }

    /// Something the last check found could not be installed. The next check
    /// finds it again and it is tried again.
    pub fn could_not_install(&mut self, now: Duration) {
        // Several packages of one check failing is one failure: they were
        // tried within seconds, over the same network.
        if !self.install_failed {
            self.install_failed = true;
            self.miss(now);
        }
    }

    fn miss(&mut self, now: Duration) {
        let wait = Self::AGAIN.get(self.misses).copied().unwrap_or(Self::EVERY);
        self.misses = self.misses.saturating_add(1);
        self.due = now.saturating_add(wait);
    }
}

/// The version of a newer Cobalt, where the owner has it not update itself.
/// A feed that cannot be read says nothing, and is read again another day.
#[must_use]
pub fn published_since(installed: &str, channel: UpdateChannel) -> Option<String> {
    platform_update(installed, channel)
        .ok()
        .flatten()
        .map(|update| update.version)
}

/// Asks the catalog and the release feed what is newer than what is running,
/// and says whether both could be read.
///
/// Only the sections the owner left on are consulted. A section that could
/// not be read is empty, and the other one goes ahead without it.
#[must_use]
pub fn plan(root: &Path, chosen: Preferences, installed: &str) -> (Plan, Vec<&'static str>) {
    plan_with(
        chosen,
        || stale_apps(root, chosen.channel),
        || platform_update(installed, chosen.channel),
    )
}

fn plan_with(
    chosen: Preferences,
    apps: impl FnOnce() -> Result<Vec<String>, &'static str>,
    platform: impl FnOnce() -> Result<Option<PlatformUpdate>, &'static str>,
) -> (Plan, Vec<&'static str>) {
    let mut unread = Vec::new();
    let apps = if chosen.apps { apps() } else { Ok(Vec::new()) };
    let apps = apps.unwrap_or_else(|why| {
        unread.push(why);
        Vec::new()
    });
    let platform = if chosen.cobalt { platform() } else { Ok(None) };
    let platform = platform.unwrap_or_else(|why| {
        unread.push(why);
        None
    });
    let plan = Plan {
        channel: chosen.channel,
        apps,
        platform,
        asked: false,
    };
    (plan, unread)
}

/// The folder under `root/state` holding a file for each ask that the
/// running session check now, named for the ask.
const ASKS: &str = "update-ask";
/// The folder under `root/state` where the session leaves what the check
/// found, in a file named for the ask it answers.
const ANSWERS: &str = "update-answer";

fn asks_folder(root: &Path) -> PathBuf {
    root.join("state").join(ASKS)
}

fn answers_folder(root: &Path) -> PathBuf {
    root.join("state").join(ANSWERS)
}

/// What a check that was asked for found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer {
    /// Nothing newer than this version is published on the channel.
    Current(String),
    /// This version is published and will be installed.
    Found(String),
    /// The check could not be made, and why.
    Failed(String),
}

impl Answer {
    /// The one line the answer is kept as.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Self::Current(version) => format!("current {version}"),
            Self::Found(version) => format!("found {version}"),
            Self::Failed(why) => format!("failed {}", why.replace(['\n', '\r'], " ")),
        }
    }

    /// Reads [`Answer::line`] back. Anything else is no answer.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        let (kind, rest) = line.trim().split_once(' ')?;
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }
        match kind {
            "current" => Some(Self::Current(rest.to_owned())),
            "found" => Some(Self::Found(rest.to_owned())),
            "failed" => Some(Self::Failed(rest.to_owned())),
            _ => None,
        }
    }
}

/// Asks the running session to check for a newer Cobalt now, and returns
/// the name the ask goes by.
///
/// The session looks for newer software a little after it starts and every
/// few hours from then on, which is right for a reader left to itself and
/// is a long wait for an owner who has just read that a release is out. A
/// computer cannot reach into the session, and should not install anything
/// itself: the session is the one place that knows whether the panel is in
/// use, and the one writer the staged release has. So the ask is a file the
/// session's own checker looks for, and everything after it is the path
/// every background update already takes.
///
/// Each ask has a file of its own, named for it, and so does its answer.
/// They are kept in two folders rather than beside the runtime's other
/// records, whose names are each kept from applications, so the names an ask
/// makes up can never be an application's. An
/// asker that gave up after the session took its ask leaves that check
/// running, and with one shared answer file the owner's retry would read
/// the answer to the ask before it, and say an update was found before its
/// own question had even been seen. With a name each, an answer is only
/// ever read by the ask it answers, and taking back an ask can only take
/// back one's own.
///
/// # Errors
///
/// [`DeviceError::Backend`] when the book partition refuses the write.
pub fn ask(root: &Path) -> Result<String, DeviceError> {
    let folder = asks_folder(root);
    fs::create_dir_all(&folder).map_err(|_| DeviceError::Backend)?;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = format!("{}-{since}", std::process::id());
    fs::write(folder.join(&name), b"").map_err(|_| DeviceError::Backend)?;
    Ok(name)
}

/// Takes back an ask nobody answered, with any answer that came too late
/// for it, so a session started later does not act on a question from
/// before it.
pub fn withdraw(root: &Path, name: &str) {
    let _ = fs::remove_file(asks_folder(root).join(name));
    let _ = fs::remove_file(answers_folder(root).join(name));
}

/// Takes back every ask and answer there is, for a session that is just
/// starting: whoever asked before it gave up waiting, and a session should
/// not open by installing something on the word of a file it found.
pub fn withdraw_all(root: &Path) {
    for folder in [asks_folder(root), answers_folder(root)] {
        // A file in a folder's place cannot hold asks, and would refuse
        // every one made after it.
        if folder.is_file() {
            let _ = fs::remove_file(&folder);
        }
        let _ = fs::remove_dir_all(&folder);
    }
}

/// The asks waiting for a check, by name, each taken so it is answered
/// once. Several askers at once are all answered by the one check.
#[must_use]
pub fn take_asks(root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(asks_folder(root)) else {
        return Vec::new();
    };
    let mut taken = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // A name is made by `ask` and becomes part of a path, so anything
        // else is not an ask of ours to answer.
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-')
        {
            continue;
        }
        if fs::remove_file(entry.path()).is_ok() {
            taken.push(name);
        }
    }
    taken
}

/// Leaves what an asked-for check found where [`answered`] reads it for the
/// ask `name`. Written beside and renamed over, so half an answer is never
/// read.
pub fn answer(root: &Path, name: &str, answer: &Answer) {
    let folder = answers_folder(root);
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    let path = folder.join(name);
    let next = folder.join(format!("{name}.next"));
    if fs::write(&next, format!("{}\n", answer.line())).is_ok() {
        let _ = fs::rename(&next, &path);
    }
}

/// The answer to the ask `name`, once the session has left one. Read once:
/// the file goes with it.
#[must_use]
pub fn answered(root: &Path, name: &str) -> Option<Answer> {
    let path = answers_folder(root).join(name);
    let answer = fs::read_to_string(&path)
        .ok()
        .and_then(|line| Answer::parse(&line))?;
    let _ = fs::remove_file(path);
    Some(answer)
}

/// [`plan`] for a check the owner asked for, with what to tell them.
///
/// Unlike the unasked check, this one says when it could not be made. There
/// a failure is an empty plan and another try a little later, with nobody
/// to tell. Here somebody is waiting, and "nothing newer" said about a
/// release list that could not be read is the wrong answer in the one case
/// they asked to be sure. The platform is looked for whatever the standing
/// switch says. Applications come along only if their switch is on.
#[must_use]
pub fn asked_plan(root: &Path, chosen: Preferences, installed: &str) -> (Plan, Answer) {
    asked_plan_with(
        chosen,
        installed,
        || stale_apps(root, chosen.channel),
        || platform_update(installed, chosen.channel),
    )
}

fn asked_plan_with(
    chosen: Preferences,
    installed: &str,
    apps: impl FnOnce() -> Result<Vec<String>, &'static str>,
    platform: impl FnOnce() -> Result<Option<PlatformUpdate>, &'static str>,
) -> (Plan, Answer) {
    let (platform, answer) = match platform() {
        Ok(Some(update)) => {
            let answer = Answer::Found(update.version.clone());
            (Some(update), answer)
        }
        Ok(None) => (None, Answer::Current(installed.to_owned())),
        Err(why) => (None, Answer::Failed(why.to_owned())),
    };
    let plan = Plan {
        channel: chosen.channel,
        apps: if chosen.apps {
            apps().unwrap_or_default()
        } else {
            Vec::new()
        },
        platform,
        asked: true,
    };
    (plan, answer)
}

fn state_file(root: &Path) -> PathBuf {
    root.join("state").join(STATE_FILE)
}

/// One `name=on|off` line per switch. Anything unrecognised is ignored and
/// anything missing is on, so a file written by a newer build still reads.
fn parse(text: &str) -> Preferences {
    let mut chosen = Preferences::default();
    for line in text.lines() {
        match line.trim() {
            "cobalt=off" => chosen.cobalt = false,
            "cobalt=on" => chosen.cobalt = true,
            "apps=off" => chosen.apps = false,
            "apps=on" => chosen.apps = true,
            "channel=stable" => chosen.channel = UpdateChannel::Stable,
            "channel=beta" => chosen.channel = UpdateChannel::Beta,
            _ => {}
        }
    }
    chosen
}

fn render(chosen: Preferences) -> String {
    format!(
        "cobalt={}\napps={}\nchannel={}\n",
        if chosen.cobalt { "on" } else { "off" },
        if chosen.apps { "on" } else { "off" },
        match chosen.channel {
            UpdateChannel::Stable => "stable",
            UpdateChannel::Beta => "beta",
        }
    )
}

/// Catalog applications that are installed at one version while the catalog
/// publishes another. The refresh both fetches and verifies the catalog, so
/// an identity that cannot be vouched for never reaches the list.
fn stale_apps(root: &Path, channel: UpdateChannel) -> Result<Vec<String>, &'static str> {
    crate::app_store::refresh(root, channel)
        .map(|entries| {
            entries
                .into_iter()
                .filter(kobo_protocol::AppInfo::has_update)
                .map(|entry| entry.id)
                .collect()
        })
        .map_err(|_| "the list of apps could not be read")
}

/// Why no release could be offered, for the journal and for an owner who
/// asked.
const UNREAD: &str = "the list of releases could not be read";
const UNVOUCHED: &str = "the newest release could not be verified";

/// The newest release on `channel` when it is newer than `installed`, with
/// its signed manifest verified, and why not when that could not be found
/// out. All-or-nothing on purpose: unsigned metadata is not an update.
fn platform_update(
    installed: &str,
    channel: UpdateChannel,
) -> Result<Option<PlatformUpdate>, &'static str> {
    platform_update_with(installed, channel, kobo_net::fetch)
}

/// [`platform_update`] over a given way of fetching.
///
/// Everything from finding the release to checking its signature is done
/// again the second way when any of it fails the first, not only the finding:
/// a feed can name a release whose files are not up yet, and the listing
/// passes over a release without its files.
fn platform_update_with(
    installed: &str,
    channel: UpdateChannel,
    mut fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, TaskError>,
) -> Result<Option<PlatformUpdate>, &'static str> {
    newest_published(channel, &mut fetch)
        .and_then(|release| offered(release, installed, &mut fetch))
        .or_else(|_| {
            newest_listed(channel, &mut fetch)
                .and_then(|release| offered(release, installed, &mut fetch))
        })
}

/// The newest release, from the pages releases are downloaded from.
fn newest_published(
    channel: UpdateChannel,
    fetch: &mut impl FnMut(&str, u32) -> Result<Vec<u8>, TaskError>,
) -> Result<Published, &'static str> {
    match channel {
        // Read for its version alone. It is fetched again from the release's
        // own folder and checked there with its signature: another release
        // published between the two reads would otherwise leave a manifest
        // and a signature that do not belong together.
        UpdateChannel::Stable => {
            let manifest =
                fetch(published::NEWEST_STABLE_MANIFEST, MANIFEST_LIMIT).map_err(|_| UNREAD)?;
            let manifest = kobo_app_store::ReleaseManifest::parse(&manifest).map_err(|_| UNREAD)?;
            Published::at(published::STABLE_TAG, &manifest.version).ok_or(UNREAD)
        }
        UpdateChannel::Beta => {
            let feed = fetch(published::RELEASE_FEED, published::RELEASE_FEED_LIMIT)
                .map_err(|_| UNREAD)?;
            published::newest_beta(&String::from_utf8_lossy(&feed))
                .map(|(release, _)| release)
                .ok_or(UNREAD)
        }
    }
}

/// The newest release, from the JSON listing.
fn newest_listed(
    channel: UpdateChannel,
    fetch: &mut impl FnMut(&str, u32) -> Result<Vec<u8>, TaskError>,
) -> Result<Published, &'static str> {
    let endpoint = match channel {
        UpdateChannel::Stable => STABLE_RELEASES,
        UpdateChannel::Beta => BETA_RELEASES,
    };
    let body = fetch(endpoint, RELEASE_LIMIT).map_err(|_| UNREAD)?;
    let body = String::from_utf8(body).map_err(|_| UNREAD)?;
    match channel {
        UpdateChannel::Stable => release_from(&body),
        UpdateChannel::Beta => beta_release_from(&body),
    }
    .ok_or(UNREAD)
}

/// `release` as an update to install, once its signature has been checked, or
/// nothing when it is not newer than `installed`.
fn offered(
    release: Published,
    installed: &str,
    fetch: &mut impl FnMut(&str, u32) -> Result<Vec<u8>, TaskError>,
) -> Result<Option<PlatformUpdate>, &'static str> {
    if !newer(&release.version, installed) {
        return Ok(None);
    }
    let manifest = fetch(&release.manifest, MANIFEST_LIMIT).map_err(|_| UNVOUCHED)?;
    let signature = fetch(&release.signature, SIGNATURE_LIMIT).map_err(|_| UNVOUCHED)?;
    let signature = String::from_utf8(signature).map_err(|_| UNVOUCHED)?;
    let manifest =
        kobo_app_store::verify_release_manifest(&manifest, &signature).map_err(|_| UNVOUCHED)?;
    platform_from_manifest(release, &manifest)
        .map(Some)
        .ok_or(UNVOUCHED)
}

fn platform_from_manifest(
    release: Published,
    manifest: &kobo_app_store::ReleaseManifest,
) -> Option<PlatformUpdate> {
    if manifest.version != release.version {
        return None;
    }
    let device = manifest.device()?;
    if device.name != archive_file(&release.version) {
        return None;
    }
    Some(PlatformUpdate {
        version: release.version,
        url: release.archive,
        sha256: device.sha256.clone(),
    })
}

/// Checks a release somebody else chose against this project's signature.
///
/// The settings screen names the archive and the digest it wants installed,
/// and it does verify the signed manifest before asking. But it is an
/// application: it runs in a jail, reads replies off the network, and the
/// runtime that acts on its word replaces the whole installation as root. A
/// digest only proves the bytes are the ones that were asked for, so the
/// request alone would let whatever spoke for Settings choose both. The
/// runtime therefore reads the manifest and its signature itself, from beside
/// the archive in the same release, and installs only what they name.
///
/// This says a release is one the project published. Which release to ask
/// for, and whether it is newer, stays the settings screen's decision.
///
/// # Errors
///
/// [`DeviceError::InvalidInput`] for an address with no release beside it,
/// the transport errors when the metadata cannot be fetched, and
/// [`DeviceError::Integrity`] when the signature does not verify or the
/// manifest names a different archive or digest.
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
pub fn vouched(url: &str, sha256: &str) -> Result<(), DeviceError> {
    let beside = signed_metadata_beside(url).ok_or(DeviceError::InvalidInput)?;
    let manifest = kobo_net::fetch(&beside.manifest, MANIFEST_LIMIT).map_err(metadata_error)?;
    let signature = kobo_net::fetch(&beside.signature, SIGNATURE_LIMIT).map_err(metadata_error)?;
    let signature = String::from_utf8(signature).map_err(|_| DeviceError::Integrity)?;
    let manifest = kobo_app_store::verify_release_manifest(&manifest, &signature)
        .map_err(|_| DeviceError::Integrity)?;
    if manifest_names(&manifest, beside.archive, sha256) {
        Ok(())
    } else {
        Err(DeviceError::Integrity)
    }
}

/// A release that publishes no signed metadata is refused as unverifiable
/// rather than reported as missing, because "not found" on the settings
/// screen would read as a network fault and invite another try.
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
fn metadata_error(error: kobo_protocol::TaskError) -> DeviceError {
    match error {
        kobo_protocol::TaskError::Offline
        | kobo_protocol::TaskError::Unreachable
        | kobo_protocol::TaskError::RateLimited(_) => DeviceError::Unreachable,
        kobo_protocol::TaskError::TimedOut => DeviceError::TimedOut,
        _ => DeviceError::Integrity,
    }
}

/// The signed manifest and signature published beside an archive.
#[derive(Debug, Eq, PartialEq)]
struct Beside<'a> {
    archive: &'a str,
    manifest: String,
    signature: String,
}

/// Where a release keeps its signed metadata, given where it keeps its archive.
///
/// Every file of one release is served from one folder, which is how the
/// settings screen and the background check both come to hold three addresses
/// that differ only in their last component. Deriving the other two here,
/// rather than taking them from the request, is the point: an address the
/// requester supplied could name a manifest this project signed for some
/// other release.
fn signed_metadata_beside(url: &str) -> Option<Beside<'_>> {
    if !valid_release_url(url) || url.contains(['?', '#']) {
        return None;
    }
    let (folder, archive) = url.rsplit_once('/')?;
    // "https://host" splits at the scheme's own slashes, which would put the
    // metadata on a host named after the archive.
    if archive.is_empty() || folder.len() <= "https://".len() {
        return None;
    }
    Some(Beside {
        archive,
        manifest: format!("{folder}/cobalt-host-manifest.txt"),
        signature: format!("{folder}/cobalt-host-manifest.txt.sig"),
    })
}

/// Whether a verified manifest names exactly this archive under this digest.
///
/// The file name is checked against the manifest's own version as well as its
/// device entry, the same two comparisons the background check makes, so a
/// manifest cannot vouch for an archive published under another version's
/// name.
fn manifest_names(manifest: &kobo_app_store::ReleaseManifest, archive: &str, sha256: &str) -> bool {
    manifest.device().is_some_and(|device| {
        device.name == archive
            && archive == archive_file(&manifest.version)
            && device.sha256 == sha256
    })
}

/// Reads the GitHub "latest release" reply down to the version, the archive
/// URL and the digest URL this device needs.
fn release_from(body: &str) -> Option<Published> {
    let value = kobo_json::parse(body).ok()?;
    release_value(&value, "v", false)
}

/// Selects the highest valid beta prerelease, independent of GitHub's reply
/// order. Drafts, stable releases and malformed beta entries are skipped.
fn beta_release_from(body: &str) -> Option<Published> {
    let value = kobo_json::parse(body).ok()?;
    value
        .as_array()?
        .iter()
        .filter_map(|release| release_value(release, "beta-v", true))
        .max_by_key(|release| numbers(&release.version))
}

fn release_value(
    value: &kobo_json::Value,
    tag_prefix: &str,
    require_prerelease: bool,
) -> Option<Published> {
    if value
        .get("draft")
        .and_then(kobo_json::Value::as_bool)
        .unwrap_or(false)
        || value
            .get("prerelease")
            .and_then(kobo_json::Value::as_bool)
            .unwrap_or(false)
            != require_prerelease
    {
        return None;
    }
    let tag = value.get("tag_name").and_then(kobo_json::Value::as_str)?;
    let version = tag.strip_prefix(tag_prefix)?.to_owned();
    numbers(&version)?;
    let assets = value.get("assets").and_then(kobo_json::Value::as_array)?;
    let url_of = |name: &str| {
        assets
            .iter()
            .find(|asset| asset.get("name").and_then(kobo_json::Value::as_str) == Some(name))
            .and_then(|asset| asset.get("browser_download_url"))
            .and_then(kobo_json::Value::as_str)
            .filter(|url| valid_release_url(url))
            .map(str::to_owned)
    };
    let archive = url_of(&archive_file(&version))?;
    let manifest = url_of("cobalt-host-manifest.txt")?;
    let signature = url_of("cobalt-host-manifest.txt.sig")?;
    Some(Published {
        version,
        archive,
        manifest,
        signature,
    })
}

fn valid_release_url(url: &str) -> bool {
    url.starts_with("https://") && url.len() <= kobo_protocol::MAX_URL_LEN
}

fn archive_file(version: &str) -> String {
    format!("cobalt-{version}-KoboRoot.tgz")
}

/// Strictly newer, so the same version and anything unparseable both answer
/// no and nothing is replaced on a guess.
fn newer(latest: &str, installed: &str) -> bool {
    match (numbers(latest), numbers(installed)) {
        (Some(latest), Some(installed)) => latest > installed,
        _ => false,
    }
}

fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(str::parse::<u64>);
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) => Some((major, minor, patch)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        beta_release_from, manifest_names, newer, parse, plan_with, platform_from_manifest,
        platform_update_with, preferences, release_from, render, set_preferences,
        signed_metadata_beside, Plan, PlatformUpdate, Preferences, Schedule,
    };
    use kobo_app_store::published::{NEWEST_STABLE_MANIFEST, RELEASE_FEED};
    use kobo_protocol::{TaskError, UpdateChannel};
    use std::fs;
    use std::time::Duration;

    /// The feed and the signed manifest of the release it leads to, as they
    /// were served on 25 December 2026.
    const FEED: &[u8] = include_bytes!("../../kobo-app-store/tests/releases/releases.atom");
    const MANIFEST: &[u8] =
        include_bytes!("../../kobo-app-store/tests/releases/manifest-0.3.86.txt");
    const SIGNATURE: &[u8] =
        include_bytes!("../../kobo-app-store/tests/releases/manifest-0.3.86.txt.sig");
    const BETA_FOLDER: &str = "https://github.com/BandarLabs/Cobalt/releases/download/beta-v0.3.86";
    const STABLE_FOLDER: &str = "https://github.com/BandarLabs/Cobalt/releases/download/v0.3.86";

    /// The JSON listing's entry for a release in `folder`.
    fn listed(folder: &str, prerelease: bool) -> String {
        let tag = folder.rsplit('/').next().expect("a tag");
        let asset =
            |name: &str| format!(r#"{{"name":"{name}","browser_download_url":"{folder}/{name}"}}"#);
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":{prerelease},"assets":[{},{},{}]}}"#,
            asset("cobalt-0.3.86-KoboRoot.tgz"),
            asset("cobalt-host-manifest.txt"),
            asset("cobalt-host-manifest.txt.sig"),
        )
    }

    /// What is served at `url` when everything works.
    fn served(url: &str) -> Result<Vec<u8>, TaskError> {
        match url {
            RELEASE_FEED => Ok(FEED.to_vec()),
            NEWEST_STABLE_MANIFEST => Ok(MANIFEST.to_vec()),
            super::STABLE_RELEASES => Ok(listed(STABLE_FOLDER, false).into_bytes()),
            super::BETA_RELEASES => Ok(format!("[{}]", listed(BETA_FOLDER, true)).into_bytes()),
            _ => match url.rsplit_once('/') {
                Some((STABLE_FOLDER | BETA_FOLDER, "cobalt-host-manifest.txt")) => {
                    Ok(MANIFEST.to_vec())
                }
                Some((STABLE_FOLDER | BETA_FOLDER, "cobalt-host-manifest.txt.sig")) => {
                    Ok(SIGNATURE.to_vec())
                }
                _ => Err(TaskError::NotFound),
            },
        }
    }

    /// Whether an address is on the listing, which allows only so many
    /// requests an hour from one home.
    fn on_the_listing(url: &str) -> bool {
        url.starts_with("https://api.github.com/")
    }

    #[test]
    fn an_update_is_found_without_the_listing_and_without_asking_it() {
        for (channel, folder) in [
            (UpdateChannel::Stable, STABLE_FOLDER),
            (UpdateChannel::Beta, BETA_FOLDER),
        ] {
            let found = platform_update_with("0.3.85", channel, |url, _| {
                assert!(!on_the_listing(url), "{url}");
                served(url)
            });
            assert_eq!(
                found,
                Ok(Some(PlatformUpdate {
                    version: "0.3.86".to_owned(),
                    url: format!("{folder}/cobalt-0.3.86-KoboRoot.tgz"),
                    sha256: "af3b650a69a0bd2dae52680d63fd04f3a1872b000d30142894eadfdebb5a9f90"
                        .to_owned(),
                }))
            );
            let current = platform_update_with("0.3.86", channel, |url, _| served(url));
            assert_eq!(current, Ok(None));
        }
    }

    #[test]
    fn an_update_is_still_found_when_the_first_way_fails_at_any_point() {
        for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
            // The first three fetches are the first way's: where the release
            // is, its manifest, its signature.
            for failing in 0..3 {
                for failure in [
                    Err(TaskError::Unreachable),
                    Err(TaskError::NotFound),
                    Ok(b"<html>Sign in to Hotel Wi-Fi</html>".to_vec()),
                ] {
                    let mut fetches = 0;
                    let found = platform_update_with("0.3.85", channel, |url, _| {
                        fetches += 1;
                        if fetches == failing + 1 {
                            failure.clone()
                        } else {
                            served(url)
                        }
                    });
                    let version = found.map(|update| update.map(|update| update.version));
                    assert_eq!(
                        version,
                        Ok(Some("0.3.86".to_owned())),
                        "{channel:?}, fetch {failing}, {failure:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_check_fails_only_when_neither_way_works_and_then_says_so() {
        for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
            let found =
                platform_update_with("0.3.85", channel, |_, _| Err(TaskError::RateLimited(3600)));
            assert_eq!(found, Err(super::UNREAD));
            // Found both ways, and signed by nobody.
            let found = platform_update_with("0.3.85", channel, |url, _| {
                if url.ends_with("manifest.txt.sig") {
                    Ok("0".repeat(128).into_bytes())
                } else {
                    served(url)
                }
            });
            assert_eq!(found, Err(super::UNVOUCHED));
        }
    }

    #[test]
    fn a_section_that_cannot_be_read_does_not_hold_up_the_other() {
        let (plan, unread) = plan_with(
            Preferences::default(),
            || Err("no list of apps"),
            || Ok(Some(release("9.9.9"))),
        );
        assert_eq!(plan.platform, Some(release("9.9.9")));
        assert_eq!(unread, ["no list of apps"]);
        let (plan, unread) = plan_with(
            Preferences::default(),
            || Ok(vec!["todo".to_owned()]),
            || Err("no list of releases"),
        );
        assert_eq!(plan.apps, ["todo"]);
        assert_eq!(unread, ["no list of releases"]);
    }

    #[test]
    fn an_application_on_the_panel_keeps_its_place_in_the_plan_until_it_is_left() {
        let mut plan = Plan {
            channel: UpdateChannel::Beta,
            apps: vec!["draft".to_owned(), "hn".to_owned()],
            platform: None,
            asked: false,
        };
        assert_eq!(plan.next_app(Some("draft")), Some("hn".to_owned()));
        assert_eq!(plan.next_app(Some("draft")), None);
        assert!(!plan.is_empty());
        assert!(!plan.can_go_on(Some("draft")), "nothing to begin yet");
        assert!(plan.can_go_on(Some("launcher")));
        assert_eq!(plan.next_app(Some("launcher")), Some("draft".to_owned()));
        assert!(plan.is_empty());
    }

    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(60 * 60);

    /// How long after `now` the next check runs, with Wi-Fi on.
    fn next(schedule: &Schedule, now: Duration) -> Duration {
        let mut wait = Duration::ZERO;
        while !schedule.is_due(now + wait, || true) {
            wait += Duration::from_secs(5);
        }
        wait
    }

    #[test]
    fn a_failed_check_is_made_again_in_a_minute_and_then_less_and_less_often() {
        let mut now = 9 * HOUR;
        let mut schedule = Schedule::starting(now);
        assert_eq!(next(&schedule, now), 2 * MINUTE);
        for wait in [
            MINUTE,
            5 * MINUTE,
            15 * MINUTE,
            HOUR,
            3 * HOUR,
            6 * HOUR,
            6 * HOUR,
        ] {
            schedule.checked(now, false);
            assert_eq!(next(&schedule, now), wait);
            now += wait;
        }
        schedule.checked(now, true);
        assert_eq!(next(&schedule, now), 6 * HOUR);
        schedule.checked(now, false);
        assert_eq!(next(&schedule, now), MINUTE, "a new failure starts over");
    }

    #[test]
    fn a_package_that_never_installs_is_not_downloaded_over_and_over() {
        let mut now = HOUR;
        let mut schedule = Schedule::starting(now);
        let mut waits = Vec::new();
        for _ in 0..7 {
            // The check goes through every time and what it finds never
            // installs.
            schedule.checked(now, true);
            now += MINUTE;
            schedule.could_not_install(now);
            schedule.could_not_install(now);
            waits.push(next(&schedule, now));
            now += waits[waits.len() - 1];
        }
        assert_eq!(
            waits,
            [
                MINUTE,
                5 * MINUTE,
                15 * MINUTE,
                HOUR,
                3 * HOUR,
                6 * HOUR,
                6 * HOUR
            ]
        );
        // It installs, and the check after that finds nothing wrong.
        schedule.checked(now, true);
        now += 6 * HOUR;
        schedule.checked(now, true);
        schedule.could_not_install(now);
        assert_eq!(next(&schedule, now), MINUTE);
    }

    #[test]
    fn a_check_due_without_wifi_runs_the_moment_it_is_back() {
        let schedule = Schedule::starting(Duration::ZERO);
        assert!(!schedule.is_due(MINUTE, || panic!("not due, so not asked")));
        assert!(!schedule.is_due(20 * MINUTE, || false));
        assert!(schedule.is_due(20 * MINUTE, || true));
        // A radio that cannot be made out does not end updates.
        assert!(schedule.is_due(32 * MINUTE, || false));
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobod-update-ask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a scratch folder");
        root
    }

    fn release(version: &str) -> PlatformUpdate {
        PlatformUpdate {
            version: version.to_owned(),
            url: "https://example.test/cobalt.tgz".to_owned(),
            sha256: "a".repeat(64),
        }
    }

    #[test]
    fn an_ask_is_taken_once_and_its_answer_is_read_back_by_whoever_asked() {
        use super::{answer, answered, ask, take_asks, withdraw, Answer};
        let root = scratch("once");
        assert!(take_asks(&root).is_empty(), "nothing was asked");
        let asked = ask(&root).expect("asked");
        assert_eq!(answered(&root, &asked), None);
        assert_eq!(take_asks(&root), vec![asked.clone()]);
        assert!(take_asks(&root).is_empty(), "an ask is answered once");
        answer(&root, &asked, &Answer::Found("0.3.74".to_owned()));
        assert_eq!(
            answered(&root, &asked),
            Some(Answer::Found("0.3.74".to_owned()))
        );
        assert_eq!(answered(&root, &asked), None, "an answer is read once");
        // An ask nobody took is not left for a later session.
        let asked = ask(&root).expect("asked");
        withdraw(&root, &asked);
        assert!(take_asks(&root).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_answer_to_one_ask_is_never_read_as_the_answer_to_another() {
        use super::{answer, answered, ask, take_asks, withdraw, Answer};
        let root = scratch("two");
        let first = ask(&root).expect("asked");
        assert_eq!(take_asks(&root), vec![first.clone()]);
        // The first asker gave up while its check was still running, and
        // asked again.
        withdraw(&root, &first);
        let second = ask(&root).expect("asked");
        assert_ne!(first, second);
        answer(&root, &first, &Answer::Found("0.3.74".to_owned()));
        assert_eq!(answered(&root, &second), None);
        // Withdrawing the first did not take back the second.
        assert_eq!(take_asks(&root), vec![second]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_session_starting_takes_back_every_ask_and_answer_it_finds() {
        use super::{answer, ask, take_asks, withdraw_all, Answer};
        let root = scratch("start");
        let first = ask(&root).expect("asked");
        answer(&root, &first, &Answer::Current("0.3.73".to_owned()));
        ask(&root).expect("asked");
        withdraw_all(&root);
        assert!(take_asks(&root).is_empty());
        assert!(!root.join("state/update-ask").exists());
        assert!(!root.join("state/update-answer").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn every_answer_is_one_line_that_reads_back_as_itself() {
        use super::Answer;
        for answer in [
            Answer::Current("0.3.73".to_owned()),
            Answer::Found("0.3.74".to_owned()),
            Answer::Failed("the list of releases could not be read".to_owned()),
        ] {
            let line = answer.line();
            assert!(!line.contains('\n'));
            assert_eq!(Answer::parse(&line), Some(answer));
        }
        assert_eq!(
            Answer::Failed("two\nlines".to_owned()).line(),
            "failed two lines"
        );
        for not_an_answer in ["", "found", "found ", "installed 0.3.74", "usage: kobod"] {
            assert_eq!(Answer::parse(not_an_answer), None, "{not_an_answer:?}");
        }
    }

    #[test]
    fn a_check_that_was_asked_for_looks_for_cobalt_even_with_its_switch_off() {
        use super::{asked_plan_with, Answer};
        let chosen = Preferences {
            cobalt: false,
            apps: false,
            channel: UpdateChannel::Stable,
        };
        let mut app_checks = 0;
        let (plan, answer) = asked_plan_with(
            chosen,
            "0.3.73",
            || {
                app_checks += 1;
                Ok(vec!["todo".to_owned()])
            },
            || Ok(Some(release("0.3.74"))),
        );
        assert_eq!(answer, Answer::Found("0.3.74".to_owned()));
        assert_eq!(plan.platform, Some(release("0.3.74")));
        assert!(plan.asked);
        // The owner asked about Cobalt. Applications keep to their switch.
        assert_eq!(app_checks, 0);
        assert!(plan.apps.is_empty());
    }

    #[test]
    fn a_check_that_could_not_be_made_says_so_and_is_not_called_up_to_date() {
        use super::{asked_plan_with, Answer};
        let chosen = Preferences::default();
        let (plan, answer) = asked_plan_with(
            chosen,
            "0.3.73",
            || Ok(Vec::new()),
            || Err("the list of releases could not be read"),
        );
        assert_eq!(
            answer,
            Answer::Failed("the list of releases could not be read".to_owned())
        );
        assert!(plan.is_empty());
        let (plan, answer) = asked_plan_with(chosen, "0.3.73", || Ok(Vec::new()), || Ok(None));
        assert_eq!(answer, Answer::Current("0.3.73".to_owned()));
        assert!(plan.is_empty());
    }

    #[test]
    fn a_check_nobody_asked_for_is_never_marked_as_asked() {
        let (plan, _) = plan_with(
            Preferences::default(),
            || Ok(Vec::new()),
            || Ok(Some(release("9.9.9"))),
        );
        assert!(!plan.asked);
    }

    #[test]
    fn a_reader_who_chose_nothing_gets_both_updates() {
        let chosen = Preferences::default();
        assert!(chosen.cobalt);
        assert!(chosen.apps);
        assert_eq!(chosen.channel, UpdateChannel::Stable);
    }

    #[test]
    fn choices_survive_being_written_and_read_back() {
        for cobalt in [false, true] {
            for apps in [false, true] {
                for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
                    let chosen = Preferences {
                        cobalt,
                        apps,
                        channel,
                    };
                    assert_eq!(parse(&render(chosen)), chosen);
                }
            }
        }
    }

    #[test]
    fn a_file_a_newer_build_wrote_still_reads() {
        // Unknown lines are ignored and missing lines mean on, so a file with
        // switches this build has never heard of is not a reason to fail.
        let chosen = parse("cobalt=off\ndictionaries=off\n");
        assert!(!chosen.cobalt);
        assert!(chosen.apps);
        assert_eq!(chosen.channel, UpdateChannel::Stable);
    }

    #[test]
    fn legacy_and_malformed_channel_values_remain_stable() {
        assert_eq!(
            parse("cobalt=off\napps=off\n").channel,
            UpdateChannel::Stable
        );
        assert_eq!(
            parse("channel=nightly\ncobalt=off\n").channel,
            UpdateChannel::Stable
        );
        assert_eq!(
            parse("channel=beta\nfuture=value\n").channel,
            UpdateChannel::Beta
        );
    }

    #[test]
    fn a_missing_file_is_the_default_and_a_write_makes_it_stick() {
        let root = std::env::temp_dir().join(format!("cobalt-auto-update-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&root);
        assert_eq!(preferences(&root), Preferences::default());
        let chosen = Preferences {
            cobalt: false,
            apps: true,
            channel: UpdateChannel::Beta,
        };
        set_preferences(&root, chosen).expect("write choices");
        assert_eq!(preferences(&root), chosen);
        let _ignored = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn returning_to_stable_changes_only_persisted_preferences() {
        let root =
            std::env::temp_dir().join(format!("cobalt-stable-channel-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("apps/example")).expect("app");
        fs::create_dir_all(root.join("secrets")).expect("secrets");
        fs::write(root.join("apps/example/state"), b"app state").expect("app state");
        fs::write(root.join("secrets/service"), b"secret").expect("secret");
        let beta = Preferences {
            cobalt: true,
            apps: true,
            channel: UpdateChannel::Beta,
        };
        set_preferences(&root, beta).expect("choose beta");
        set_preferences(
            &root,
            Preferences {
                channel: UpdateChannel::Stable,
                ..beta
            },
        )
        .expect("return stable");
        assert_eq!(preferences(&root).channel, UpdateChannel::Stable);
        assert_eq!(
            fs::read(root.join("apps/example/state")).expect("app state"),
            b"app state"
        );
        assert_eq!(
            fs::read(root.join("secrets/service")).expect("secret"),
            b"secret"
        );
        let _ignored = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_strictly_newer_triple_counts() {
        assert!(newer("0.4.0", "0.3.0"));
        assert!(!newer("0.3.0", "0.3.0"));
        assert!(!newer("0.2.9", "0.3.0"));
        assert!(!newer("0.4", "0.3.0"));
        assert!(!newer("0.4.0", "unknown"));
    }

    #[test]
    fn a_release_is_read_down_to_its_signed_metadata() {
        let body = r#"{
            "tag_name": "v0.4.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "cobalt-0.4.0-KoboRoot.tgz",
                 "browser_download_url": "https://example.test/cobalt-0.4.0-KoboRoot.tgz"},
                {"name": "cobalt-host-manifest.txt",
                 "browser_download_url": "https://example.test/manifest"},
                {"name": "cobalt-host-manifest.txt.sig",
                 "browser_download_url": "https://example.test/manifest.sig"}
            ]
        }"#;
        let release = release_from(body).expect("release");
        assert_eq!(release.version, "0.4.0");
        assert_eq!(
            release.archive,
            "https://example.test/cobalt-0.4.0-KoboRoot.tgz"
        );
        assert_eq!(release.manifest, "https://example.test/manifest");
        assert_eq!(release.signature, "https://example.test/manifest.sig");
    }

    #[test]
    fn a_release_missing_either_asset_offers_nothing() {
        assert!(release_from(r#"{"tag_name": "v0.4.0", "assets": []}"#).is_none());
        assert!(release_from(r#"{"assets": []}"#).is_none());
        assert!(
            release_from(r#"{"tag_name":"beta-v0.4.0","prerelease":true,"assets":[]}"#).is_none()
        );
    }

    #[test]
    fn beta_feed_selects_the_highest_valid_prerelease() {
        let body = r#"[
          {"tag_name":"beta-v0.4.0","draft":false,"prerelease":true,"assets":[
            {"name":"cobalt-0.4.0-KoboRoot.tgz","browser_download_url":"https://example.test/0.4.0.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/0.4.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/0.4.0.sig"}]},
          {"tag_name":"beta-v0.6.0","draft":true,"prerelease":true,"assets":[
            {"name":"cobalt-0.6.0-KoboRoot.tgz","browser_download_url":"https://example.test/0.6.0.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/0.6.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/0.6.0.sig"}]},
          {"tag_name":"v0.7.0","draft":false,"prerelease":false,"assets":[]},
          {"tag_name":"beta-v0.8.0","draft":false,"prerelease":true,"assets":[
            {"name":"KoboRoot.tgz","browser_download_url":"https://example.test/wrong.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/0.8.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/0.8.0.sig"}]},
          {"tag_name":"beta-v0.5.0","draft":false,"prerelease":true,"assets":[
            {"name":"cobalt-0.5.0-KoboRoot.tgz","browser_download_url":"https://example.test/0.5.0.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/0.5.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/0.5.0.sig"}]}
        ]"#;
        let release = beta_release_from(body).expect("beta release");
        assert_eq!(release.version, "0.5.0");
        assert_eq!(release.archive, "https://example.test/0.5.0.tgz");
        assert_eq!(release.manifest, "https://example.test/0.5.0.manifest");
    }

    #[test]
    fn malformed_and_non_beta_feeds_offer_nothing() {
        assert!(beta_release_from("not json").is_none());
        assert!(beta_release_from(r#"{"tag_name":"beta-v0.4.0"}"#).is_none());
        assert!(beta_release_from(
            r#"[{"tag_name":"beta-vnext","draft":false,"prerelease":true,"assets":[]}]"#
        )
        .is_none());
        assert!(beta_release_from(
            r#"[{"tag_name":"beta-v0.4.0","draft":false,"prerelease":false,"assets":[]}]"#
        )
        .is_none());
    }

    #[test]
    fn signed_metadata_binds_the_beta_platform_digest() {
        let release = super::Published {
            version: "0.4.0".to_owned(),
            archive: "https://example.test/0.4.0.tgz".to_owned(),
            manifest: "https://example.test/0.4.0.manifest".to_owned(),
            signature: "https://example.test/0.4.0.sig".to_owned(),
        };
        let manifest = kobo_app_store::ReleaseManifest {
            version: "0.4.0".to_owned(),
            channels: vec!["stable".to_owned(), "beta".to_owned()],
            source: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            assets: vec![kobo_app_store::ReleaseAsset {
                kind: "device".to_owned(),
                platform: None,
                name: "cobalt-0.4.0-KoboRoot.tgz".to_owned(),
                bytes: 123,
                sha256: "a".repeat(64),
            }],
        };
        assert_eq!(
            platform_from_manifest(release.clone(), &manifest),
            Some(PlatformUpdate {
                version: "0.4.0".to_owned(),
                url: "https://example.test/0.4.0.tgz".to_owned(),
                sha256: "a".repeat(64),
            })
        );
        let mut wrong = manifest;
        wrong.version = "0.4.1".to_owned();
        assert!(platform_from_manifest(release, &wrong).is_none());
    }

    fn signed_manifest(
        version: &str,
        archive: &str,
        sha256: &str,
    ) -> kobo_app_store::ReleaseManifest {
        kobo_app_store::ReleaseManifest {
            version: version.to_owned(),
            channels: vec!["stable".to_owned(), "beta".to_owned()],
            source: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            assets: vec![kobo_app_store::ReleaseAsset {
                kind: "device".to_owned(),
                platform: None,
                name: archive.to_owned(),
                bytes: 123,
                sha256: sha256.to_owned(),
            }],
        }
    }

    #[test]
    fn a_requested_release_is_checked_against_the_metadata_published_beside_it() {
        let beside = signed_metadata_beside(
            "https://github.com/BandarLabs/Cobalt/releases/download/v0.4.0/cobalt-0.4.0-KoboRoot.tgz",
        )
        .expect("a release address");
        assert_eq!(beside.archive, "cobalt-0.4.0-KoboRoot.tgz");
        assert_eq!(
            beside.manifest,
            "https://github.com/BandarLabs/Cobalt/releases/download/v0.4.0/cobalt-host-manifest.txt"
        );
        assert_eq!(
            beside.signature,
            "https://github.com/BandarLabs/Cobalt/releases/download/v0.4.0/cobalt-host-manifest.txt.sig"
        );
    }

    #[test]
    fn an_address_with_no_release_folder_has_no_metadata_to_check() {
        // Each of these would otherwise put the manifest somewhere the
        // requester chose: on a host named after the archive, behind a query
        // the server interprets, or over a transport nothing authenticates.
        for url in [
            "https://cobalt-0.4.0-KoboRoot.tgz",
            "https://example.test/",
            "https://example.test/cobalt-0.4.0-KoboRoot.tgz?manifest=elsewhere",
            "https://example.test/release/cobalt-0.4.0-KoboRoot.tgz#fragment",
            "http://example.test/release/cobalt-0.4.0-KoboRoot.tgz",
            "",
        ] {
            assert_eq!(signed_metadata_beside(url), None, "{url:?}");
        }
    }

    #[test]
    fn a_signed_manifest_vouches_only_for_the_archive_and_digest_it_names() {
        let digest = "a".repeat(64);
        let manifest = signed_manifest("0.4.0", "cobalt-0.4.0-KoboRoot.tgz", &digest);
        assert!(manifest_names(
            &manifest,
            "cobalt-0.4.0-KoboRoot.tgz",
            &digest
        ));
        // The bytes a requester would rather have installed.
        assert!(!manifest_names(
            &manifest,
            "cobalt-0.4.0-KoboRoot.tgz",
            &"b".repeat(64)
        ));
        // Another file from the same folder.
        assert!(!manifest_names(
            &manifest,
            "cobalt-0.3.9-KoboRoot.tgz",
            &digest
        ));
        // A manifest whose device entry carries another version's name vouches
        // for neither version.
        let renamed = signed_manifest("0.4.0", "cobalt-0.3.9-KoboRoot.tgz", &digest);
        assert!(!manifest_names(
            &renamed,
            "cobalt-0.3.9-KoboRoot.tgz",
            &digest
        ));
        // A manifest with no device package vouches for no archive at all.
        let mut hostless = manifest;
        hostless.assets.clear();
        assert!(!manifest_names(
            &hostless,
            "cobalt-0.4.0-KoboRoot.tgz",
            &digest
        ));
    }

    #[test]
    fn the_update_switches_are_kept_under_a_name_no_application_can_take() {
        let name = super::state_file(std::path::Path::new(""));
        let name = name
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a name");
        assert!(kobo_app_store::is_public_reserved_app_id(name), "{name}");
    }

    #[test]
    fn update_plan_checks_only_enabled_sections_in_every_channel() {
        for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
            for cobalt in [false, true] {
                for apps in [false, true] {
                    let mut app_checks = 0;
                    let mut platform_checks = 0;
                    let chosen = Preferences {
                        cobalt,
                        apps,
                        channel,
                    };
                    let (plan, unread) = plan_with(
                        chosen,
                        || {
                            app_checks += 1;
                            Ok(vec!["todo".to_owned()])
                        },
                        || {
                            platform_checks += 1;
                            Ok(Some(release("9.9.9")))
                        },
                    );
                    assert!(unread.is_empty());
                    assert_eq!(app_checks, usize::from(apps));
                    assert_eq!(platform_checks, usize::from(cobalt));
                    assert_eq!(plan.channel, channel);
                    assert_eq!(plan.apps.is_empty(), !apps);
                    assert_eq!(plan.platform.is_none(), !cobalt);
                }
            }
        }
    }
}
