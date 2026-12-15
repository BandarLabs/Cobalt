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
//! screen for a while. A failure leaves a line in the trace and nothing on
//! the panel: a reader who wants to watch an update happen has the settings
//! screen, which is exactly what it is for.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use kobo_protocol::{DeviceError, UpdateChannel};

/// Where releases are published. The same address the settings screen asks,
/// so the two paths cannot disagree about what "newest" means.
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

/// Asks the catalog and the release feed what is newer than what is running.
///
/// Only the sections the owner left on are consulted. Network trouble yields
/// an empty section rather than an error, because the checker will simply ask
/// again later and there is nobody at the panel to tell.
#[must_use]
pub fn plan(root: &Path, chosen: Preferences, installed: &str) -> Plan {
    plan_with(
        chosen,
        || stale_apps(root, chosen.channel),
        || platform_update(installed, chosen.channel),
    )
}

fn plan_with(
    chosen: Preferences,
    apps: impl FnOnce() -> Vec<String>,
    platform: impl FnOnce() -> Option<PlatformUpdate>,
) -> Plan {
    let apps = if chosen.apps { apps() } else { Vec::new() };
    let platform = if chosen.cobalt { platform() } else { None };
    Plan {
        channel: chosen.channel,
        apps,
        platform,
        asked: false,
    }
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
/// a failure is an empty plan and another try in a few hours, with nobody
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
        || platform_update_checked(installed, chosen.channel),
    )
}

fn asked_plan_with(
    chosen: Preferences,
    installed: &str,
    apps: impl FnOnce() -> Vec<String>,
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
        apps: if chosen.apps { apps() } else { Vec::new() },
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
fn stale_apps(root: &Path, channel: UpdateChannel) -> Vec<String> {
    crate::app_store::refresh(root, channel).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .into_iter()
                .filter(kobo_protocol::AppInfo::has_update)
                .map(|entry| entry.id)
                .collect()
        },
    )
}

/// A strictly newer published release, with its signed manifest verified, or
/// nothing. All-or-nothing on purpose: unsigned metadata is not an update.
fn platform_update(installed: &str, channel: UpdateChannel) -> Option<PlatformUpdate> {
    platform_update_checked(installed, channel).ok().flatten()
}

/// The newest release on `channel` when it is newer than `installed`, and
/// why not when that could not be found out.
fn platform_update_checked(
    installed: &str,
    channel: UpdateChannel,
) -> Result<Option<PlatformUpdate>, &'static str> {
    const UNREAD: &str = "the list of releases could not be read";
    const UNVOUCHED: &str = "the newest release could not be verified";
    let endpoint = match channel {
        UpdateChannel::Stable => STABLE_RELEASES,
        UpdateChannel::Beta => BETA_RELEASES,
    };
    let body = kobo_net::fetch(endpoint, RELEASE_LIMIT).map_err(|_| UNREAD)?;
    let body = String::from_utf8(body).map_err(|_| UNREAD)?;
    let release = match channel {
        UpdateChannel::Stable => release_from(&body),
        UpdateChannel::Beta => beta_release_from(&body),
    }
    .ok_or(UNREAD)?;
    if !newer(&release.version, installed) {
        return Ok(None);
    }
    let manifest = kobo_net::fetch(&release.manifest, MANIFEST_LIMIT).map_err(|_| UNVOUCHED)?;
    let signature = kobo_net::fetch(&release.signature, SIGNATURE_LIMIT).map_err(|_| UNVOUCHED)?;
    let signature = String::from_utf8(signature).map_err(|_| UNVOUCHED)?;
    let manifest =
        kobo_app_store::verify_release_manifest(&manifest, &signature).map_err(|_| UNVOUCHED)?;
    platform_from_manifest(release, &manifest)
        .map(Some)
        .ok_or(UNVOUCHED)
}

fn platform_from_manifest(
    release: Release,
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

#[derive(Clone, Debug, Eq, PartialEq)]
struct Release {
    version: String,
    archive: String,
    manifest: String,
    signature: String,
}

/// Reads the GitHub "latest release" reply down to the version, the archive
/// URL and the digest URL this device needs.
fn release_from(body: &str) -> Option<Release> {
    let value = kobo_json::parse(body).ok()?;
    release_value(&value, "v", false)
}

/// Selects the highest valid beta prerelease, independent of GitHub's reply
/// order. Drafts, stable releases and malformed beta entries are skipped.
fn beta_release_from(body: &str) -> Option<Release> {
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
) -> Option<Release> {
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
    Some(Release {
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
        preferences, release_from, render, set_preferences, signed_metadata_beside, PlatformUpdate,
        Preferences,
    };
    use kobo_protocol::UpdateChannel;
    use std::fs;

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
                vec!["todo".to_owned()]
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
        let (plan, answer) = asked_plan_with(chosen, "0.3.73", Vec::new, || {
            Err("the list of releases could not be read")
        });
        assert_eq!(
            answer,
            Answer::Failed("the list of releases could not be read".to_owned())
        );
        assert!(plan.is_empty());
        let (plan, answer) = asked_plan_with(chosen, "0.3.73", Vec::new, || Ok(None));
        assert_eq!(answer, Answer::Current("0.3.73".to_owned()));
        assert!(plan.is_empty());
    }

    #[test]
    fn a_check_nobody_asked_for_is_never_marked_as_asked() {
        let plan = plan_with(Preferences::default(), Vec::new, || Some(release("9.9.9")));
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
        let release = super::Release {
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
                    let plan = plan_with(
                        chosen,
                        || {
                            app_checks += 1;
                            vec!["todo".to_owned()]
                        },
                        || {
                            platform_checks += 1;
                            Some(PlatformUpdate {
                                version: "9.9.9".to_owned(),
                                url: "https://example.test/cobalt.tgz".to_owned(),
                                sha256: "a".repeat(64),
                            })
                        },
                    );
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
