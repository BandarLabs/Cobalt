//! Applies a published update to the installation on the book partition.
//!
//! The archive a release publishes is the same `KoboRoot.tgz` a person would
//! copy over USB, and every path in it lives under the installation folder on
//! the FAT32 book partition. Nothing here writes anywhere else, which is what
//! makes an update safe to apply on a running reader: the worst possible
//! outcome is a broken folder that the previous copy, kept beside it, undoes.
//!
//! The sequence is deliberate. The archive is fetched whole and verified
//! against its published digest before a single byte lands on disk. It is
//! then unpacked next to the installation, not over it, and only a complete
//! unpack is swapped in. Owner data is held outside all three versioned trees
//! while a durable direction journal makes every rename restartable.
//!
//! The swap waits for the next start. The runtime that downloads a release is
//! still running when the download finishes, and it starts every application
//! from the files on disk each time one is opened. Swapping straight away left
//! an old runtime starting new applications, and when the release changed the
//! protocol it refused every one of them: on a real Clara, 0.3.31 updating
//! itself to 0.3.32 mid-session left each app opened afterwards on its launch
//! splash until Cobalt was closed. A staged release is complete and verified
//! beside the installation, and it becomes the installation in the moment
//! before anything is launched, when nothing is running from either tree.

#[cfg(feature = "device-write")]
use crate::blackbox::trace;
use kobo_protocol::DeviceError;
use kobo_ui::on_home::Newer;
use std::sync::OnceLock;

/// Where the trace goes when there is no device to write one on.
///
/// `install` is built for the host too, so that the unpacking and the
/// directory transaction can be tested off a reader. The blackbox is the
/// reader's own log and is not built there, so the calls become nothing rather
/// than the tests losing the code path that emits them.
#[cfg(not(feature = "device-write"))]
fn trace(_event: &str) {}

/// The one line an owner can be asked for after an update would not install.
///
/// The blackbox is off unless `KOBO_BLACKBOX=1`, and nothing sets it, so
/// tracing an update failure records it for a developer who already knew to
/// turn it on and for nobody else. That is how a reader came to refuse an
/// update while leaving no account of it anywhere: not in its own log, not
/// over SSH, and not on screen beyond a shared sentence that named the wrong
/// part of the system.
///
/// This is written whether or not anything is enabled, and only when an update
/// has actually failed, so it costs one write on an occasion that is already
/// exceptional. It sits with the owner's state rather than in the installation,
/// so replacing Cobalt does not erase the reason the last replacement failed.
///
/// Best-effort throughout: a reader that cannot write this still gets the
/// error it was going to get, because failing to record a failure is not worth
/// turning into a second one.
fn record_failure(adds: &Path, reason: &str) {
    // Only ever written beside an installation that already exists. A failed
    // update must leave a tree that has no Cobalt in it exactly as it found
    // it, which is what `a_download_that_does_not_match_its_digest_writes_nothing`
    // asserts: bytes that were not what they were promised to be do not get to
    // create directories. On a reader this changes nothing, because a reader
    // that is updating has an installation by definition.
    let cobalt = adds.join("cobalt");
    if !cobalt.is_dir() {
        return;
    }
    let record = failure_record(&cobalt);
    if record
        .parent()
        .is_some_and(|state| fs::create_dir_all(state).is_err())
    {
        return;
    }
    let _ignored = fs::write(record, format!("{reason}\n"));
}

/// Where the reason the last update failed is kept, in the installation at
/// `cobalt`.
///
/// Named in one expression, as the runtime's other records are, so that the
/// test which reads these sources for names kept under the state folder
/// finds this one too.
fn failure_record(cobalt: &Path) -> std::path::PathBuf {
    cobalt.join("state").join("last-update-error")
}
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path};

/// Where an update may write, as recorded inside the archive. The same
/// invariant the packager enforces on the way in is enforced again here on
/// the way out, so a doctored archive cannot reach the rest of the device.
const PREFIX: &str = "mnt/onboard/.adds/cobalt";

/// The folder that holds the installation, the staging copy and the previous
/// copy on a real reader.
#[cfg(feature = "device-write")]
const ADDS: &str = "/mnt/onboard/.adds";

/// The most compressed bytes a release is allowed to be.
///
/// This said "the real artifact is a few megabytes" and allowed 32 MiB on that
/// basis. The artifact stopped being a few megabytes when the Syncthing engine
/// joined the package: 0.3.7 is 31.0 MiB compressed, which is 92.5% of that
/// ceiling, so the release after it would have been refused by arithmetic
/// alone. A refusal here surfaces as `TaskError::TooLarge`, which the caller
/// maps to `DeviceError::InvalidInput` and the reader shows as "the address or
/// credentials are invalid" -- an answer that sends whoever reads it looking at
/// their network rather than at the size of the download.
///
/// Set from the measured artifact rather than a round number, with room for it
/// to roughly double before anyone has to think about this again.
#[cfg(feature = "device-write")]
const ARCHIVE_LIMIT: u32 = 64 * 1024 * 1024;

/// The most the archive may expand to. The staging copy is written beside the
/// installation it will replace, so the unpacked tree is held to a size that
/// a book partition can be expected to have room for twice.
///
/// Deliberately not raised alongside the ceiling above. 0.3.7 expands to
/// 63.0 MiB against this 128 MiB, so this is not what refuses a release today.
/// `install` no longer holds the expanded tar in memory, which was the first
/// reason for this number, but readers on older releases still do, and they
/// have to take the same archive. The payload is the thing to make smaller,
/// not this number.
const EXPANDED_LIMIT: u32 = 128 * 1024 * 1024;

/// One tar header or payload block.
const BLOCK: usize = 512;

/// Applies a release an application asked for, once the runtime has checked
/// it against the signed manifest itself.
///
/// [`apply`] trusts its caller to have done that, which the background check
/// has. A request from the settings screen arrives as an address and a digest
/// and nothing else, so it comes through here instead. A refusal is recorded
/// like any other failed update: a release that will not verify is the one an
/// owner most needs to be able to report.
///
/// # Errors
///
/// As [`crate::autoupdate::vouched`], then as [`apply`].
#[cfg(feature = "device-write")]
pub fn apply_requested(url: &str, sha256: &str) -> Result<(), DeviceError> {
    crate::autoupdate::vouched(url, sha256).inspect_err(|error| {
        let reason = format!("the release's signed manifest does not vouch for it: {error}");
        trace(&format!("platform update: {reason}"));
        record_failure(Path::new(ADDS), &reason);
    })?;
    apply(url, sha256)
}

/// Downloads a release archive, verifies it, and stages it for the next start.
///
/// # Errors
///
/// [`DeviceError::Integrity`] when the download does not match `sha256`,
/// transport errors translated as the audio streamer translates them, and
/// [`DeviceError::Backend`] when the book partition refuses a write.
#[cfg(feature = "device-write")]
pub fn apply(url: &str, sha256: &str) -> Result<(), DeviceError> {
    // The background check compares what is published with the version this
    // process was built as, and that stays the old one until Cobalt restarts,
    // so the same release looks new at every check of a long session. Each
    // one used to download it again, tens of megabytes on a reader's Wi-Fi,
    // and swap it in a second time, which retired the release just installed
    // as the "previous" copy and threw away the one an owner could go back to.
    if already_staged(Path::new(ADDS), sha256) {
        trace("platform update: that release is already staged for the next start");
        return Ok(());
    }
    // Traced before it is returned, because the reply an owner sees is one of
    // seven shared codes and several failures here map to the same one. An
    // update that could not be downloaded and an update whose archive would
    // not expand were the same sentence on screen and nothing whatever in the
    // log, which is the position this project was actually in: a reader that
    // refused to update left no trace on the device, none over SSH, and told
    // its owner that "the address or credentials are invalid" about a download
    // that involves neither.
    let archive = kobo_net::fetch(url, ARCHIVE_LIMIT).map_err(|error| {
        let (reason, mapped) = match error {
            kobo_protocol::TaskError::Offline | kobo_protocol::TaskError::Unreachable => (
                "the release host could not be reached".to_owned(),
                DeviceError::Unreachable,
            ),
            kobo_protocol::TaskError::TimedOut => {
                ("the download timed out".to_owned(), DeviceError::TimedOut)
            }
            kobo_protocol::TaskError::NotFound => (
                "the release host does not have that archive".to_owned(),
                DeviceError::NotFound,
            ),
            kobo_protocol::TaskError::TooLarge => (
                format!("the archive is larger than the {ARCHIVE_LIMIT} byte ceiling"),
                DeviceError::InvalidInput,
            ),
            kobo_protocol::TaskError::Denied => (
                "the release host refused the download".to_owned(),
                DeviceError::InvalidInput,
            ),
            kobo_protocol::TaskError::NoCredential | kobo_protocol::TaskError::Unauthorized => (
                "the release host asked for credentials".to_owned(),
                DeviceError::Authentication,
            ),
            kobo_protocol::TaskError::RateLimited(_) => (
                "the release host is rate limiting this reader".to_owned(),
                DeviceError::Unreachable,
            ),
        };
        trace(&format!("platform update: download failed: {reason}"));
        record_failure(Path::new(ADDS), &format!("download failed: {reason}"));
        mapped
    })?;
    trace(&format!(
        "platform update: downloaded {} bytes, unpacking",
        archive.len()
    ));
    install(&archive, sha256, Path::new(ADDS)).inspect_err(|error| {
        trace(&format!("platform update: install failed: {error}"));
    })?;
    if let Some(version) = version_of(url) {
        note_newer(Newer::Ready(version.to_owned()));
    }
    Ok(())
}

/// A newer Cobalt, for Home to say. Kept for as long as this process runs:
/// one that is staged takes over at the next start, and one that is only
/// published is found again by the next check.
static NEWER: std::sync::Mutex<Option<Newer>> = std::sync::Mutex::new(None);

pub fn newer() -> Option<Newer> {
    NEWER.lock().ok()?.clone()
}

pub fn note_newer(found: Newer) {
    if let Ok(mut newer) = NEWER.lock() {
        // What is already here is further along than what is published.
        if !matches!(
            (&*newer, &found),
            (Some(Newer::Ready(_)), Newer::Published(_))
        ) {
            *newer = Some(found);
        }
    }
}

/// The version a release's address names, which is the folder it is in.
fn version_of(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("/releases/download/")?;
    let (tag, _) = rest.split_once('/')?;
    tag.trim_start_matches("beta-").strip_prefix('v')
}

/// Verifies `archive` against `sha256` and stages it under `adds`.
///
/// The staging copy is written to `adds/cobalt.next` and marked staged only
/// after every member has been written and synced, so the mark is the proof
/// that the tree beside it is whole. [`settle_before_launch`] renames it into
/// place at the next start, and the copy it replaces is kept at
/// `adds/cobalt.prev` so a bad release can be undone by hand.
fn install(archive: &[u8], sha256: &str, adds: &Path) -> Result<(), DeviceError> {
    if kobo_net::sha256::hex_digest(archive) != sha256 {
        let reason = format!(
            "the {} downloaded bytes do not match the published digest",
            archive.len()
        );
        trace(&format!("platform update: {reason}"));
        record_failure(adds, &reason);
        return Err(DeviceError::Integrity);
    }
    // The digest matched, so these bytes are exactly what was published. A
    // failure past this point means the release itself is malformed, which is
    // an input problem, not a transport or a disk problem.
    //
    // It is expanded twice, once to find that all of it can be and how long
    // it is, and once to write it out. Expanded whole it is several times the
    // archive's size, and it used to be held that way beside the archive,
    // with the decompressor doubling its buffer to get there, on a device
    // with a single core and half a gigabyte of memory. The first pass is
    // what keeps a malformed release from touching the staging folder at all.
    let length = kobo_net::gzip::expanded_length(archive, EXPANDED_LIMIT).map_err(|_| {
        let reason = format!(
            "could not expand the {} byte archive, ceiling {EXPANDED_LIMIT}",
            archive.len()
        );
        trace(&format!("platform update: {reason}"));
        record_failure(adds, &reason);
        DeviceError::InvalidInput
    })?;
    trace(&format!(
        "platform update: expanded to {length} bytes, writing staging copy"
    ));
    let tar = kobo_net::gzip::Expander::new(archive, EXPANDED_LIMIT)
        .map_err(|_| DeviceError::InvalidInput)?;
    ensure_launch_bootstrap(adds)?;
    recover_interrupted_update(adds)?;
    let staging = adds.join("cobalt.next");
    discard_staging(&staging)?;
    let unpacked = unpack(tar, length, &staging);
    if unpacked.is_err() {
        // A half-written staging folder is not left behind to be mistaken
        // for progress by the next attempt.
        let _ignored = fs::remove_dir_all(&staging);
    }
    unpacked?;
    if !complete_launch_chain(&staging) {
        let _ignored = fs::remove_dir_all(&staging);
        return Err(DeviceError::InvalidInput);
    }
    if has_owner_folders(&staging) {
        let _ignored = fs::remove_dir_all(&staging);
        return Err(DeviceError::Backend);
    }

    atomic_file(
        &staging,
        STAGED_MARK,
        STAGED_MARK_TEMPORARY,
        format!("{sha256}\n").as_bytes(),
        0o644,
    )
}

/// Whether the release published as `sha256` is already staged and whole.
fn already_staged(adds: &Path, sha256: &str) -> bool {
    let staging = adds.join("cobalt.next");
    fs::read_to_string(staging.join(STAGED_MARK)).is_ok_and(|mark| mark == format!("{sha256}\n"))
        && complete_launch_chain(&staging)
}

/// Removes a staging tree, its mark first.
///
/// Removing a folder is many writes, and a reader can lose power between any
/// two. If the mark outlived the files around it, the next start would take a
/// half-deleted tree for a staged release. With the mark gone first, whatever
/// is left is only debris that the next download clears.
fn discard_staging(staging: &Path) -> Result<(), DeviceError> {
    if !staging.exists() {
        return Ok(());
    }
    match fs::remove_file(staging.join(STAGED_MARK)) {
        Ok(()) => sync_directory(staging)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(DeviceError::Backend),
    }
    fs::remove_dir_all(staging).map_err(|_| DeviceError::Backend)
}

/// Finishes whatever the last session left for this start to do, before
/// anything is launched, and says whether the installation changed under it.
///
/// An interrupted transaction is completed first, as it always has been. Then
/// a staged release, if there is one, becomes the installation. `true` means
/// the files this process was started from are no longer the installation,
/// and the caller has to start again from the one now in place rather than go
/// on as the old runtime with new applications around it.
///
/// It is `true` only for that. A staged release that could not be put in
/// place is rolled back, and a transaction found half done may be finished
/// by going back as well as by going on. Either leaves the runtime this
/// process is in the installation, and starting it again would buy nothing
/// and risk a start that fails: the caller has no way on if the installation
/// will not start a second time. So the answer is read off the disk. The
/// runtime's own file is looked at before and after, and moving a tree away
/// and back leaves it the file it was, where a new release brings another.
///
/// A staged release that cannot be put in place is discarded rather than
/// retried, so a release that fails here costs one start and not every one
/// after it. The reason is kept where [`record_failure`] keeps the others.
///
/// # Errors
///
/// [`DeviceError::Backend`] when an interrupted transaction cannot be read or
/// completed, which leaves the installation for the launch bootstrap to judge.
pub fn settle_before_launch(adds: &Path) -> Result<bool, DeviceError> {
    settle_with(adds, &mut |_| Ok(()))
}

/// [`settle_before_launch`], with a fault a test can put in the way of the
/// staged release as it is put in place.
fn settle_with(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<bool, DeviceError> {
    let interrupted = read_direction(adds)?.is_some();
    let started_from = runtime_in_place(adds);
    recover_interrupted_update(adds)?;
    let opened = open_staged_release(adds, step);
    // A promotion carries the mark into the installation with the tree it
    // marked, whether it ran just now or was finished by recovery, and there
    // it vouches for nothing.
    let _ignored = fs::remove_file(adds.join("cobalt").join(STAGED_MARK));
    Ok((opened || interrupted) && runtime_replaced(adds, started_from))
}

/// Which file the installation's runtime is, for telling later whether it is
/// still that file. `None` when there is none.
#[cfg(unix)]
fn runtime_in_place(adds: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let runtime = fs::symlink_metadata(adds.join("cobalt/bin/kobod")).ok()?;
    Some((runtime.dev(), runtime.ino()))
}

/// Whether the installation's runtime is a different file from the one
/// `started_from` names.
///
/// The process asking is running from that file, which keeps it what it is
/// for as long as the process lives, on the reader's FAT partition too.
#[cfg(unix)]
fn runtime_replaced(adds: &Path, started_from: Option<(u64, u64)>) -> bool {
    runtime_in_place(adds) != started_from
}

// A system with no such thing as which file a path names has only whether
// the trees were moved to go on, which is what the caller is told there.
#[cfg(not(unix))]
fn runtime_in_place(_adds: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(not(unix))]
fn runtime_replaced(_adds: &Path, _started_from: Option<(u64, u64)>) -> bool {
    true
}

/// Puts a staged release in place, and says whether the trees were moved in
/// trying, which is not yet whether the installation is a different one.
fn open_staged_release(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> bool {
    let staging = adds.join("cobalt.next");
    if !staging.join(STAGED_MARK).is_file() {
        return false;
    }
    if !complete_launch_chain(&staging) || has_owner_folders(&staging) {
        let reason = "the staged release was not whole when Cobalt started, so it was discarded";
        trace(&format!("platform update: {reason}"));
        record_failure(adds, reason);
        let _ignored = discard_staging(&staging);
        return false;
    }
    match swap_with_fault(adds, &staging, step) {
        Ok(()) => trace("platform update: the staged release is now the installation"),
        Err(error) => {
            let reason = format!("the staged release could not be put in place: {error}");
            trace(&format!("platform update: {reason}"));
            record_failure(adds, &reason);
            // A transaction still open means the rollback did not finish
            // either, and the trees are the next start's to recover. Pulling
            // one of them out from under the journal would leave it guessing.
            if matches!(read_direction(adds), Ok(None)) {
                let _ignored = discard_staging(&staging);
            }
        }
    }
    true
}

/// Whether a release has what the launch chain starts, each part a plain
/// file and the two programs marked as programs.
///
/// The reader's book partition is FAT, which keeps no mode for a file, so
/// the marks seen here are whatever the partition was mounted to show for
/// every file on it. That is not a second, stricter demand on a staged
/// release: the launch bootstrap asks the same of the installation before
/// every start, with `-x` in a shell, and the kernel asks it again when the
/// runtime is run. A partition mounted so that this fails for a staged
/// release is one no installed release starts from either.
fn complete_launch_chain(release: &Path) -> bool {
    regular_file(&release.join("start.sh"), false)
        && regular_file(&release.join("bin/kobod"), true)
        && regular_file(&release.join("bin/kobo-launcher"), true)
}

fn regular_file(path: &Path, executable: bool) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file() {
        return false;
    }
    !executable || is_executable(&metadata)
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    true
}

/// Writes every member of the `length` bytes of `tar` under `staging`,
/// refusing anything that is not a plain file or folder inside the
/// installation prefix.
fn unpack(tar: impl Read, length: usize, staging: &Path) -> Result<(), DeviceError> {
    unpack_with_bootstrap(tar, length, staging, true)
}

/// `allow_bootstrap = false` is the exact path policy used by f49b32c: every
/// regular file had to be below `cobalt/`. Tests use it to prove that release
/// fails closed before the old updater reaches its swap.
///
/// The standalone launcher is permitted rather than required, because the two
/// updaters in the field want opposite things from the same archive and only
/// one release can be the latest one. Readers on 0.3.0 to 0.3.5 refuse any
/// archive carrying the launcher beside `cobalt/`, and every release since
/// 0.3.9 has carried it, so those readers have had no update they could
/// install since the sixth of September. Readers from 0.3.9 on refused an
/// archive without it, which left nothing that both families would take. This
/// side of that is now a choice rather than a demand: what the launcher must
/// be if it is there has not changed, and neither has the refusal of anything
/// else outside the installation prefix.
///
/// Nothing is lost by accepting an archive without it. `ensure_launch_bootstrap`
/// writes the launcher from the bytes built into this binary before any
/// directory can move, so the member was only ever a second copy of what the
/// updater already installs itself.
fn unpack_with_bootstrap(
    tar: impl Read,
    length: usize,
    staging: &Path,
    allow_bootstrap: bool,
) -> Result<(), DeviceError> {
    let mut tar = Members { tar, at: 0 };
    let mut members = 0usize;
    let mut launch_bootstrap = false;
    let mut offset = 0usize;
    let mut block = [0u8; BLOCK];
    while offset + BLOCK <= length {
        tar.skip_to(offset)?;
        tar.fill(&mut block)?;
        let block = &block;
        if block.iter().all(|&byte| byte == 0) {
            break;
        }
        verify_checksum(block)?;
        let path = read_string(&block[0..100]);
        let size = read_octal(&block[124..136])?;
        let size = usize::try_from(size).map_err(|_| DeviceError::InvalidInput)?;
        let kind = block[156];
        let standalone_bootstrap = path == LAUNCH_BOOTSTRAP_ARCHIVE_PATH;
        let relative = match installed_path(&path) {
            Some(relative) => relative,
            None if allow_bootstrap && standalone_bootstrap && kind == b'0' => Path::new(""),
            // A general-purpose packager describes the folders above the
            // install root too. They already exist on a reader and nothing
            // is written for them, but they are not grounds to refuse the
            // release either.
            None if kind == b'5' && names_folder_above_prefix(&path) => {
                offset += BLOCK;
                continue;
            }
            None => return Err(DeviceError::InvalidInput),
        };
        let payload = match kind {
            b'5' => 0,
            b'0' => size,
            // A symbolic link, a hard link or a device node has no business
            // in this archive, and unpacked as root they are exactly the
            // members an attacker would want.
            _ => return Err(DeviceError::InvalidInput),
        };
        let end = offset
            .checked_add(BLOCK)
            .and_then(|start| start.checked_add(payload))
            .ok_or(DeviceError::InvalidInput)?;
        if end > length {
            return Err(DeviceError::InvalidInput);
        }
        if standalone_bootstrap {
            let expected = launch_bootstrap_content().as_bytes();
            if launch_bootstrap || payload != expected.len() {
                return Err(DeviceError::InvalidInput);
            }
            let mut sent = vec![0; payload];
            tar.fill(&mut sent)?;
            if sent != expected {
                return Err(DeviceError::InvalidInput);
            }
            launch_bootstrap = true;
            members += 1;
            offset = end.div_ceil(BLOCK) * BLOCK;
            continue;
        }
        let destination = staging.join(relative);
        if kind == b'5' {
            fs::create_dir_all(&destination).map_err(|_| DeviceError::Backend)?;
        } else {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|_| DeviceError::Backend)?;
            }
            let mut file = fs::File::create(&destination).map_err(|_| DeviceError::Backend)?;
            tar.write_out(payload, &mut file)?;
            set_mode(&destination, &block[100..108]);
        }
        members += 1;
        offset = end.div_ceil(BLOCK) * BLOCK;
    }
    if members == 0 {
        return Err(DeviceError::InvalidInput);
    }
    sync_tree(staging)?;
    Ok(())
}

/// An archive read from its beginning to its end, keeping count of where.
struct Members<R> {
    tar: R,
    at: usize,
}

impl<R: Read> Members<R> {
    /// Fills `out` with what comes next. Nothing is asked for past the length
    /// the archive was measured at, so running short means it is malformed.
    fn fill(&mut self, out: &mut [u8]) -> Result<(), DeviceError> {
        self.tar
            .read_exact(out)
            .map_err(|_| DeviceError::InvalidInput)?;
        self.at += out.len();
        Ok(())
    }

    /// Steps over the padding between one member and the next.
    fn skip_to(&mut self, offset: usize) -> Result<(), DeviceError> {
        let mut padding = [0; BLOCK];
        while self.at < offset {
            let step = (offset - self.at).min(BLOCK);
            self.fill(&mut padding[..step])?;
        }
        Ok(())
    }

    /// Copies the next `size` bytes to `file`, a piece at a time.
    fn write_out(&mut self, size: usize, file: &mut fs::File) -> Result<(), DeviceError> {
        let mut piece = vec![0; size.min(64 * 1024)];
        let mut left = size;
        while left > 0 {
            let step = left.min(piece.len());
            self.fill(&mut piece[..step])?;
            file.write_all(&piece[..step])
                .map_err(|_| DeviceError::Backend)?;
            left -= step;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TransactionStep {
    SetForward,
    HoldOwner(&'static str),
    RemovePrevious,
    RetireCurrent,
    PromoteStaging,
    RestoreOwner(&'static str),
    SetRollback,
    RollbackOwner(&'static str),
    RollbackNew,
    RollbackPrevious,
    RemoveHolder,
    ClearJournal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TransactionFailure {
    Backend,
    #[allow(dead_code, reason = "constructed by fault-injection tests")]
    Interrupted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Direction {
    Forward,
    Rollback,
}

const OWNER_HOLDER: &str = "cobalt.owner";
const JOURNAL: &str = ".cobalt-update-transaction";
const JOURNAL_TEMPORARY: &str = ".cobalt-update-transaction.new";
/// Inside the staging tree rather than beside it, so that anything which
/// deletes or rewrites `cobalt.next`, the computer's `kobo setup` included,
/// takes the mark with it and cannot leave it vouching for different files.
const STAGED_MARK: &str = ".staged-release";
const STAGED_MARK_TEMPORARY: &str = ".staged-release.new";
const LAUNCH_BOOTSTRAP: &str = "cobalt-launch.sh";
const LAUNCH_BOOTSTRAP_TEMPORARY: &str = "cobalt-launch.sh.new";
const LAUNCH_BOOTSTRAP_CONTENT: &str = include_str!("../../../assets/cobalt-launch.sh");

/// The launch bootstrap the device receives, always with LF line endings.
/// The embedded asset inherits the host checkout's endings: a Windows
/// checkout with `core.autocrlf` rewrites it to CRLF, and the reader's
/// `/bin/sh` refuses CR bytes.
fn launch_bootstrap_content() -> &'static str {
    static NORMALIZED: OnceLock<String> = OnceLock::new();
    NORMALIZED.get_or_init(|| LAUNCH_BOOTSTRAP_CONTENT.replace('\r', ""))
}
const LAUNCH_BOOTSTRAP_ARCHIVE_PATH: &str = "mnt/onboard/.adds/cobalt-launch.sh";
const NICKELMENU_CONFIGS: [&str; 2] = ["nm/cobalt", "nm/menu"];
const OLD_LAUNCH_PATH: &str = "/mnt/onboard/.adds/cobalt/start.sh";
const STABLE_LAUNCH_PATH: &str = "/mnt/onboard/.adds/cobalt-launch.sh";

/// Retires the current installation and moves the staged one into place.
///
/// Owner folders are first moved to a transaction holder beside every
/// versioned tree. A durable direction marker makes each following rename
/// restartable, including when power disappears between two owner folders.
///
/// `step` is called at each boundary and is where tests inject a power loss
/// or a refused write. An interruption deliberately skips in-process
/// rollback: the next normal startup must recover the durable state on disk.
fn swap_with_fault(
    adds: &Path,
    staging: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), DeviceError> {
    if staging != adds.join("cobalt.next") {
        return Err(DeviceError::InvalidInput);
    }
    if let Err(error) = write_direction(adds, Direction::Forward, step) {
        return Err(device_error(error));
    }
    match recover_forward(adds, step) {
        Ok(()) => Ok(()),
        Err(TransactionFailure::Interrupted) => Err(DeviceError::Backend),
        Err(TransactionFailure::Backend) => {
            write_direction(adds, Direction::Rollback, step).map_err(device_error)?;
            recover_rollback(adds, step).map_err(device_error)?;
            Err(DeviceError::Backend)
        }
    }
}

fn recover_forward(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    let current = adds.join("cobalt");
    let staging = adds.join("cobalt.next");
    let previous = adds.join("cobalt.prev");
    let holder = adds.join(OWNER_HOLDER);

    // No staging name means promotion already happened. Never collect from
    // current in that topology: those are the owner folders being restored.
    if !staging.exists() {
        restore_owner_folders(&holder, &current, TransactionStep::RestoreOwner, step)?;
        remove_empty_holder(adds, step)?;
        clear_journal(adds, step)?;
        return Ok(());
    }

    private_holder(&holder)?;
    if current.exists() {
        move_owner_folders(&current, &holder, TransactionStep::HoldOwner, step)?;
    }
    if previous.exists() && current.exists() {
        step(TransactionStep::RemovePrevious)?;
        remove_durable(&previous)?;
    }
    if current.exists() {
        step(TransactionStep::RetireCurrent)?;
        rename_durable(&current, &previous)?;
    }
    step(TransactionStep::PromoteStaging)?;
    rename_durable(&staging, &current)?;
    restore_owner_folders(&holder, &current, TransactionStep::RestoreOwner, step)?;
    remove_empty_holder(adds, step)?;
    clear_journal(adds, step)?;
    Ok(())
}

fn recover_rollback(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    let current = adds.join("cobalt");
    let staging = adds.join("cobalt.next");
    let previous = adds.join("cobalt.prev");
    let holder = adds.join(OWNER_HOLDER);

    if !previous.exists() && !staging.exists() {
        // A first installation has no older tree to restore. Finishing the
        // verified installation is the only rollback that leaves a launcher.
        write_direction(adds, Direction::Forward, step)?;
        return recover_forward(adds, step);
    }

    if !staging.exists() && current.exists() {
        private_holder(&holder)?;
        move_owner_folders(&current, &holder, TransactionStep::RollbackOwner, step)?;
        step(TransactionStep::RollbackNew)?;
        rename_durable(&current, &staging)?;
    }
    if !current.exists() {
        if !previous.exists() {
            return Err(TransactionFailure::Backend);
        }
        step(TransactionStep::RollbackPrevious)?;
        rename_durable(&previous, &current)?;
    }
    restore_owner_folders(&holder, &current, TransactionStep::RollbackOwner, step)?;
    remove_empty_holder(adds, step)?;
    clear_journal(adds, step)?;
    Ok(())
}

/// Recovers a durable OTA transaction before a runtime is allowed to launch.
///
/// This is called both before applying an update and by normal daemon startup.
pub fn recover_at_startup(adds: &Path) -> Result<(), DeviceError> {
    recover_interrupted_update(adds)
}

/// Recovers owner data from interrupted current/next/prev states before a
/// retry may discard staging or an old rollback tree.
fn recover_interrupted_update(adds: &Path) -> Result<(), DeviceError> {
    if !adds.exists() {
        return Ok(());
    }
    if let Some(direction) = read_direction(adds)? {
        let mut uninterrupted = |_| Ok(());
        return match direction {
            Direction::Forward => recover_forward(adds, &mut uninterrupted),
            Direction::Rollback => recover_rollback(adds, &mut uninterrupted),
        }
        .map_err(device_error);
    }
    // Before the restore below, which refuses a folder the installation
    // already has: Sync recreates its empty folders, so a stranded `sync` in
    // `cobalt.prev` would otherwise stop every start.
    rescue_stranded_owner_folders(adds);
    keep_a_quarantine_slot_free(adds);

    // Pre-journal releases may have died after promotion and while moving
    // owner folders. Recover those layouts once, without deleting either side
    // of an ambiguous conflict.
    let current = adds.join("cobalt");
    let staging = adds.join("cobalt.next");
    let previous = adds.join("cobalt.prev");
    let holder = adds.join(OWNER_HOLDER);
    if !current.exists() && previous.exists() {
        rename_durable(&previous, &current).map_err(device_error)?;
    }
    if current.exists() {
        let mut uninterrupted = |_| Ok(());
        restore_owner_folders(
            &holder,
            &current,
            TransactionStep::RollbackOwner,
            &mut uninterrupted,
        )
        .map_err(device_error)?;
        restore_owner_folders(
            &previous,
            &current,
            TransactionStep::RestoreOwner,
            &mut uninterrupted,
        )
        .map_err(device_error)?;
        restore_owner_folders(
            &staging,
            &current,
            TransactionStep::RestoreOwner,
            &mut uninterrupted,
        )
        .map_err(device_error)?;
        remove_empty_holder(adds, &mut uninterrupted).map_err(device_error)?;
    } else if has_owner_folders(&staging) || has_owner_folders(&holder) {
        return Err(DeviceError::Backend);
    }
    Ok(())
}

fn has_owner_folders(path: &Path) -> bool {
    OWNER_FOLDERS
        .iter()
        .any(|folder| path.join(folder).exists())
}

/// What the owner put on the reader, as opposed to what a release ships:
/// installed trust roots, secrets, application state and application data,
/// dictionaries and Sync's folders. A release archive never carries these
/// folders, so an update carries them forward or the reader forgets
/// everything it was trusted with.
const OWNER_FOLDERS: [&str; 8] = [
    "secrets",
    "trust",
    "state",
    "data",
    "apps",
    "store",
    "dictionaries",
    "sync",
];

/// Owner folders that the launch bootstrap, and releases before 0.3.51, do
/// not know are the owner's.
///
/// `kobo dict` writes `dictionaries` and Sync writes `sync`, both inside the
/// installation, and the list above was six folders long until then. Every
/// update those releases ran left the two behind in the tree it retired to
/// `cobalt.prev`, and the update after that deleted `cobalt.prev` with them
/// in it. The launch bootstrap still names only the six, and must: its bytes
/// are pinned, because installed releases refuse an archive whose bootstrap
/// differs from theirs. So an update the bootstrap promotes leaves the two in
/// `cobalt.prev` too, and [`rescue_stranded_owner_folders`] brings them back
/// at the next start.
const LATE_OWNER_FOLDERS: [&str; 2] = ["dictionaries", "sync"];

/// Where folders that could not be merged back are kept, numbered from zero.
/// The same prefix `kobo setup --undo` uses, so an owner looking for their
/// data finds one kind of folder, and nothing in Cobalt ever deletes one.
const RECOVERY_PREFIX: &str = "cobalt.recovery.";

/// The slots the launch bootstrap moves an installation that will not start
/// into, `cobalt.unusable.0` to `.7`. It takes the first free one, and when
/// all of them are taken it deletes the installation instead.
const QUARANTINE_SLOTS: usize = 8;

/// The installations a start can have retired, newest kind first: the one an
/// update replaced, then the ones the launch bootstrap set aside because they
/// would not start, including the unnumbered name older releases used.
fn retired_installations(adds: &Path) -> Vec<std::path::PathBuf> {
    let mut retired = vec![adds.join("cobalt.prev"), adds.join("cobalt.unusable")];
    retired.extend((0..QUARANTINE_SLOTS).map(|slot| adds.join(format!("cobalt.unusable.{slot}"))));
    retired.retain(|path| is_plain_directory(path));
    retired
}

/// Brings dictionaries and Sync's files back from retired installations.
///
/// The launch bootstrap carries only the six folders it names into the
/// installation it promotes, so the two it does not name stay in whatever it
/// retired: `cobalt.prev` after an update, or a `cobalt.unusable.N` slot when
/// the installation would not start.
///
/// Runs only when no update is half done, so it can never race the holder a
/// transaction is restoring from. Everything the current installation lacks is
/// moved back file by file; where both have a file, the current one is newer
/// and stays. Whatever is left over goes to a `cobalt.recovery.N` folder, so
/// no retired installation holds anything of the owner's by the time it is
/// deleted. Best effort by design: a failure here is traced and the session
/// starts anyway, because a reader that will not open is worse than a
/// dictionary that is still waiting where it was.
fn rescue_stranded_owner_folders(adds: &Path) {
    let current = adds.join("cobalt");
    if !is_plain_directory(&current) {
        return;
    }
    for retired in retired_installations(adds) {
        let name = retired
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for folder in LATE_OWNER_FOLDERS {
            let source = retired.join(folder);
            if !is_plain_directory(&source) {
                continue;
            }
            let moved = merge_missing(&source, &current.join(folder));
            if moved > 0 {
                trace(&format!(
                    "platform update: brought {moved} item(s) of {folder} back from {name}"
                ));
            }
            if source.exists() {
                match set_aside(adds, folder, &source) {
                    Ok(kept) => trace(&format!(
                        "platform update: kept what was left of {folder} in {}",
                        kept.display()
                    )),
                    Err(error) => trace(&format!(
                        "platform update: {folder} is still in {name}: {error}"
                    )),
                }
            }
        }
        let _ignored = sync_directory(&retired);
    }
    let _ignored = sync_directory(&current);
}

/// Keeps one quarantine slot free for the launch bootstrap.
///
/// With every slot taken, the bootstrap deletes an installation that will not
/// start rather than set it aside, and the bootstrap's bytes are pinned, so it
/// would delete dictionaries and Sync's folders with it. Freeing a slot here,
/// at a start that did launch, means it never has to. The oldest slot goes,
/// after every owner folder in it is moved to a `cobalt.recovery.N` folder;
/// if any of them cannot be moved, the slot stays and nothing is deleted.
fn keep_a_quarantine_slot_free(adds: &Path) {
    let slots: Vec<_> = (0..QUARANTINE_SLOTS)
        .map(|slot| adds.join(format!("cobalt.unusable.{slot}")))
        .collect();
    if slots.iter().any(|slot| fs::symlink_metadata(slot).is_err()) {
        return;
    }
    let oldest = slots
        .iter()
        .filter(|slot| is_plain_directory(slot))
        .min_by_key(|slot| {
            fs::metadata(slot)
                .and_then(|metadata| metadata.modified())
                .ok()
        });
    let Some(oldest) = oldest else {
        return;
    };
    for folder in OWNER_FOLDERS {
        let source = oldest.join(folder);
        if fs::symlink_metadata(&source).is_err() {
            continue;
        }
        if let Err(error) = set_aside(adds, folder, &source) {
            trace(&format!(
                "platform update: {folder} in {} could not be kept, so the slot stays: {error}",
                oldest.display()
            ));
            return;
        }
    }
    match fs::remove_dir_all(oldest) {
        Ok(()) => trace(&format!("platform update: freed {}", oldest.display())),
        Err(error) => trace(&format!(
            "platform update: {} could not be freed: {error}",
            oldest.display()
        )),
    }
    let _ignored = sync_directory(adds);
}

fn is_plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
}

/// Moves into `to` everything under `from` that `to` does not have, and
/// removes the directories it empties. Returns how many entries were moved.
/// Symbolic links are never followed or moved; they stay where they are and
/// travel with the leftovers.
fn merge_missing(from: &Path, to: &Path) -> usize {
    let Ok(metadata) = fs::symlink_metadata(from) else {
        return 0;
    };
    if metadata.file_type().is_symlink() {
        return 0;
    }
    if !to.exists() && fs::symlink_metadata(to).is_err() {
        if let Some(parent) = to.parent() {
            if fs::create_dir_all(parent).is_err() {
                return 0;
            }
        }
        return usize::from(fs::rename(from, to).is_ok());
    }
    if !(metadata.is_dir() && is_plain_directory(to)) {
        return 0;
    }
    let Ok(entries) = fs::read_dir(from) else {
        return 0;
    };
    let mut moved = 0;
    for entry in entries.flatten() {
        moved += merge_missing(&entry.path(), &to.join(entry.file_name()));
    }
    let _ignored = fs::remove_dir(from);
    moved
}

/// Moves a leftover folder to the first free `cobalt.recovery.N`.
fn set_aside(adds: &Path, folder: &str, source: &Path) -> std::io::Result<std::path::PathBuf> {
    for number in 0..1000 {
        let recovery = adds.join(format!("{RECOVERY_PREFIX}{number}"));
        let destination = recovery.join(folder);
        if destination.exists() || fs::symlink_metadata(&destination).is_ok() {
            continue;
        }
        if recovery.exists() && !is_plain_directory(&recovery) {
            continue;
        }
        fs::create_dir_all(&recovery)?;
        fs::rename(source, &destination)?;
        return Ok(destination);
    }
    Err(std::io::Error::other("every recovery folder name is taken"))
}

fn move_owner_folders(
    from: &Path,
    to: &Path,
    operation: fn(&'static str) -> TransactionStep,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    for folder in OWNER_FOLDERS {
        let source = from.join(folder);
        if !source.exists() {
            continue;
        }
        let destination = to.join(folder);
        if destination.exists() {
            return Err(TransactionFailure::Backend);
        }
        step(operation(folder))?;
        rename_durable(&source, &destination)?;
    }
    Ok(())
}

fn restore_owner_folders(
    from: &Path,
    to: &Path,
    operation: fn(&'static str) -> TransactionStep,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    if !from.exists() {
        return Ok(());
    }
    if !to.exists() {
        return Err(TransactionFailure::Backend);
    }
    for folder in OWNER_FOLDERS {
        let source = from.join(folder);
        if !source.exists() {
            continue;
        }
        let destination = to.join(folder);
        if destination.exists() {
            return Err(TransactionFailure::Backend);
        }
        step(operation(folder))?;
        rename_durable(&source, &destination)?;
    }
    Ok(())
}

fn private_holder(holder: &Path) -> Result<(), TransactionFailure> {
    match fs::symlink_metadata(holder) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(holder).map_err(|_| TransactionFailure::Backend)?;
            sync_directory(holder.parent().ok_or(TransactionFailure::Backend)?)
                .map_err(|_| TransactionFailure::Backend)
        }
        Ok(_) | Err(_) => Err(TransactionFailure::Backend),
    }
}

fn remove_empty_holder(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    let holder = adds.join(OWNER_HOLDER);
    if !holder.exists() {
        return Ok(());
    }
    if fs::read_dir(&holder)
        .map_err(|_| TransactionFailure::Backend)?
        .next()
        .is_some()
    {
        return Err(TransactionFailure::Backend);
    }
    step(TransactionStep::RemoveHolder)?;
    fs::remove_dir(&holder).map_err(|_| TransactionFailure::Backend)?;
    sync_directory(adds).map_err(|_| TransactionFailure::Backend)
}

fn rename_durable(from: &Path, to: &Path) -> Result<(), TransactionFailure> {
    fs::rename(from, to).map_err(|_| TransactionFailure::Backend)?;
    let from_parent = from.parent().ok_or(TransactionFailure::Backend)?;
    let to_parent = to.parent().ok_or(TransactionFailure::Backend)?;
    sync_directory(from_parent).map_err(|_| TransactionFailure::Backend)?;
    if to_parent != from_parent {
        sync_directory(to_parent).map_err(|_| TransactionFailure::Backend)?;
    }
    Ok(())
}

fn remove_durable(path: &Path) -> Result<(), TransactionFailure> {
    fs::remove_dir_all(path).map_err(|_| TransactionFailure::Backend)?;
    sync_directory(path.parent().ok_or(TransactionFailure::Backend)?)
        .map_err(|_| TransactionFailure::Backend)
}

/// Installs the launch path before any versioned directory can move.
///
/// The bootstrap is on the book partition beside `cobalt`, so it survives
/// every current/next/previous rename and performs no root-filesystem writes.
/// The CLI-owned NickelMenu entry is migrated only after the bootstrap is
/// durable, leaving either the old runnable path or the new stable one after
/// an interruption.
fn ensure_launch_bootstrap(adds: &Path) -> Result<(), DeviceError> {
    fs::create_dir_all(adds).map_err(|_| DeviceError::Backend)?;
    atomic_file(
        adds,
        LAUNCH_BOOTSTRAP,
        LAUNCH_BOOTSTRAP_TEMPORARY,
        launch_bootstrap_content().as_bytes(),
        0o755,
    )?;

    let nickelmenu = adds.join("nm");
    match fs::symlink_metadata(&nickelmenu) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(_) | Err(_) => return Err(DeviceError::Backend),
    }
    for relative in NICKELMENU_CONFIGS {
        migrate_nickelmenu_file(adds, relative)?;
    }
    Ok(())
}

fn migrate_nickelmenu_file(adds: &Path, relative: &str) -> Result<(), DeviceError> {
    let config = adds.join(relative);
    let metadata = match fs::symlink_metadata(&config) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(DeviceError::Backend),
    };
    if !metadata.file_type().is_file() {
        return Err(DeviceError::Backend);
    }
    let original = fs::read_to_string(&config).map_err(|_| DeviceError::Backend)?;
    let replacement = migrate_nickelmenu_lines(&original);
    if replacement == original {
        return Ok(());
    }
    let parent = config.parent().ok_or(DeviceError::Backend)?;
    let name = config
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or(DeviceError::Backend)?;
    let temporary = format!("{name}.new");
    atomic_file(parent, name, &temporary, replacement.as_bytes(), 0o644)
}

fn migrate_nickelmenu_lines(original: &str) -> String {
    let mut migrated = String::with_capacity(original.len());
    for line in original.split_inclusive('\n') {
        let without_newline = line.strip_suffix('\n').unwrap_or(line);
        let body = without_newline
            .strip_suffix('\r')
            .unwrap_or(without_newline);
        if body.split_whitespace().eq([
            "menu_item",
            ":main",
            ":Cobalt",
            ":cmd_spawn",
            ":quiet:/mnt/onboard/.adds/cobalt/start.sh",
        ]) {
            migrated.push_str(&line.replacen(OLD_LAUNCH_PATH, STABLE_LAUNCH_PATH, 1));
        } else {
            migrated.push_str(line);
        }
    }
    migrated
}

fn atomic_file(
    parent: &Path,
    name: &str,
    temporary_name: &str,
    bytes: &[u8],
    mode: u32,
) -> Result<(), DeviceError> {
    let temporary = parent.join(temporary_name);
    let destination = parent.join(name);
    match fs::symlink_metadata(&temporary) {
        Ok(metadata) if metadata.file_type().is_file() || metadata.file_type().is_symlink() => {
            fs::remove_file(&temporary).map_err(|_| DeviceError::Backend)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => return Err(DeviceError::Backend),
    }
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        set_file_mode(&temporary, mode)?;
        file.sync_all()?;
        fs::rename(&temporary, &destination)?;
        kobo_protocol::durability::sync_directory(parent)
    })();
    if result.is_err() {
        let _ignored = fs::remove_file(&temporary);
    }
    result.map_err(|_| DeviceError::Backend)
}

#[cfg(unix)]
fn set_file_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Windows has no mode bits; the signature matches the Unix arm so callers
/// read the same on both.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_file_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

fn write_direction(
    adds: &Path,
    direction: Direction,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    step(match direction {
        Direction::Forward => TransactionStep::SetForward,
        Direction::Rollback => TransactionStep::SetRollback,
    })?;
    let temporary = adds.join(JOURNAL_TEMPORARY);
    let journal = adds.join(JOURNAL);
    if temporary.exists() {
        fs::remove_file(&temporary).map_err(|_| TransactionFailure::Backend)?;
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|_| TransactionFailure::Backend)?;
    file.write_all(match direction {
        Direction::Forward => b"forward\n",
        Direction::Rollback => b"rollback\n",
    })
    .map_err(|_| TransactionFailure::Backend)?;
    file.sync_all().map_err(|_| TransactionFailure::Backend)?;
    fs::rename(&temporary, &journal).map_err(|_| TransactionFailure::Backend)?;
    sync_directory(adds).map_err(|_| TransactionFailure::Backend)
}

fn read_direction(adds: &Path) -> Result<Option<Direction>, DeviceError> {
    let journal = adds.join(JOURNAL);
    let contents = match fs::read(&journal) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DeviceError::Backend),
    };
    match contents.as_slice() {
        b"forward\n" => Ok(Some(Direction::Forward)),
        b"rollback\n" => Ok(Some(Direction::Rollback)),
        _ => Err(DeviceError::Backend),
    }
}

fn clear_journal(
    adds: &Path,
    step: &mut impl FnMut(TransactionStep) -> Result<(), TransactionFailure>,
) -> Result<(), TransactionFailure> {
    step(TransactionStep::ClearJournal)?;
    match fs::remove_file(adds.join(JOURNAL)) {
        Ok(()) => sync_directory(adds).map_err(|_| TransactionFailure::Backend),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(TransactionFailure::Backend),
    }
}

fn sync_directory(path: &Path) -> Result<(), DeviceError> {
    kobo_protocol::durability::sync_directory(path).map_err(|_| DeviceError::Backend)
}

fn sync_tree(path: &Path) -> Result<(), DeviceError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| DeviceError::Backend)?;
    if metadata.file_type().is_symlink() {
        return Err(DeviceError::Backend);
    }
    if metadata.is_file() {
        return kobo_protocol::durability::sync_file(path).map_err(|_| DeviceError::Backend);
    }
    for entry in fs::read_dir(path).map_err(|_| DeviceError::Backend)? {
        sync_tree(&entry.map_err(|_| DeviceError::Backend)?.path())?;
    }
    sync_directory(path)
}

fn device_error(_: TransactionFailure) -> DeviceError {
    DeviceError::Backend
}

/// Returns the path relative to the installation folder, or `None` for a
/// member that names anything outside it.
fn installed_path(path: &str) -> Option<&Path> {
    let rest = path.strip_prefix(PREFIX)?;
    // "cobalt-else/…" also survives the prefix strip; only the folder itself
    // or something inside it may pass.
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    let candidate = Path::new(rest.trim_start_matches('/'));
    // The prefix guarantees where the member claims to live; this guarantees
    // it cannot climb back out of it.
    if candidate
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        Some(candidate)
    } else {
        None
    }
}

/// Returns whether `path` names one of the folders the installation prefix
/// sits inside, such as `mnt/` or `mnt/onboard/.adds/`.
fn names_folder_above_prefix(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    !trimmed.is_empty()
        && PREFIX
            .strip_prefix(trimmed)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Applies the executable bits a member carries, where the filesystem has
/// them to apply. The book partition is FAT32 and has none, so failure here
/// is the expected case on a reader and is not reported. Only the plain
/// permission bits are taken: setuid, setgid and the sticky bit are nothing
/// an application archive has any business carrying.
fn set_mode(path: &Path, field: &[u8]) {
    #[cfg(unix)]
    if let Ok(mode) = read_octal(field) {
        use std::os::unix::fs::PermissionsExt;
        let mode = u32::try_from(mode & 0o777).unwrap_or(0o644);
        let _ignored = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, field);
}

fn verify_checksum(block: &[u8]) -> Result<(), DeviceError> {
    let stated = read_octal(&block[148..156])?;
    let computed: u64 = block
        .iter()
        .enumerate()
        .map(|(index, &byte)| {
            if (148..156).contains(&index) {
                u64::from(b' ')
            } else {
                u64::from(byte)
            }
        })
        .sum();
    if computed == stated {
        Ok(())
    } else {
        Err(DeviceError::InvalidInput)
    }
}

fn read_string(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn read_octal(field: &[u8]) -> Result<u64, DeviceError> {
    let text = read_string(field);
    let digits = text.trim_matches(|character: char| character == ' ' || character == '\0');
    if digits.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(digits, 8).map_err(|_| DeviceError::InvalidInput)
}

#[cfg(test)]
mod tests {
    use super::{
        already_staged, ensure_launch_bootstrap, install, recover_at_startup,
        recover_interrupted_update, settle_before_launch, JOURNAL, LATE_OWNER_FOLDERS,
        OWNER_FOLDERS, PREFIX, STAGED_MARK,
    };
    #[cfg(unix)]
    use super::{settle_with, swap_with_fault, TransactionFailure, TransactionStep};
    use kobo_protocol::DeviceError;
    use std::fs;
    #[cfg(unix)]
    use std::process::Command;

    /// A tar member for the archives these tests publish.
    struct Member<'a> {
        path: String,
        kind: u8,
        payload: &'a [u8],
        mode: u32,
    }

    fn folder(path: &str) -> Member<'static> {
        Member {
            path: format!("{PREFIX}/{path}"),
            kind: b'5',
            payload: &[],
            mode: 0o755,
        }
    }

    fn file<'a>(path: &str, payload: &'a [u8]) -> Member<'a> {
        Member {
            path: format!("{PREFIX}/{path}"),
            kind: b'0',
            payload,
            mode: 0o755,
        }
    }

    fn file_mode<'a>(path: &str, payload: &'a [u8], mode: u32) -> Member<'a> {
        Member {
            path: format!("{PREFIX}/{path}"),
            kind: b'0',
            payload,
            mode,
        }
    }

    #[test]
    fn the_launch_bootstrap_has_lf_endings() {
        assert!(!super::launch_bootstrap_content().contains('\r'));
    }

    /// Every installed release refuses an archive whose launch bootstrap is not
    /// byte for byte the one it was built with, and a release on a reader cannot
    /// be changed after the fact. So a release that edits the bootstrap cannot
    /// be installed from Settings by any reader already in the field: 0.3.51 and
    /// 0.3.52 added two folder names to it and every 0.3.50 reader answered
    /// "What came back could not be used". The bytes are therefore pinned. What
    /// the bootstrap would have done belongs in kobod, which each release may
    /// change freely, as `rescue_stranded_owner_folders` does for the folders
    /// the bootstrap does not name.
    #[test]
    fn the_launch_bootstrap_is_the_one_every_installed_release_accepts() {
        assert_eq!(
            kobo_net::sha256::hex_digest(super::launch_bootstrap_content().as_bytes()),
            "c712e4d60205d09acbf203619661fa4c3e18d6076f97751702a4d286902087cc",
            "assets/cobalt-launch.sh changed; readers already installed will refuse this release"
        );
    }

    fn launch_bootstrap() -> Member<'static> {
        Member {
            path: super::LAUNCH_BOOTSTRAP_ARCHIVE_PATH.to_owned(),
            kind: b'0',
            payload: super::launch_bootstrap_content().as_bytes(),
            mode: 0o755,
        }
    }

    fn tar(members: &[Member<'_>]) -> Vec<u8> {
        let mut archive = Vec::new();
        for member in members {
            let mut block = [0u8; 512];
            block[..member.path.len()].copy_from_slice(member.path.as_bytes());
            let mode = format!("{:07o}", member.mode);
            block[100..107].copy_from_slice(mode.as_bytes());
            let size = format!("{:011o}", member.payload.len());
            block[124..135].copy_from_slice(size.as_bytes());
            block[156] = member.kind;
            block[148..156].copy_from_slice(b"        ");
            let sum: u64 = block.iter().map(|&byte| u64::from(byte)).sum();
            let checksum = format!("{sum:06o}\0 ");
            block[148..156].copy_from_slice(checksum.as_bytes());
            archive.extend_from_slice(&block);
            archive.extend_from_slice(member.payload);
            let padding = member.payload.len().div_ceil(512) * 512 - member.payload.len();
            archive.extend(std::iter::repeat_n(0u8, padding));
        }
        archive.extend(std::iter::repeat_n(0u8, 1024));
        archive
    }

    /// Wraps bytes in a gzip container using stored deflate blocks, which is
    /// all the tests need and keeps them free of a compressor.
    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut container = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        let mut chunks = bytes.chunks(0xffff).peekable();
        while let Some(chunk) = chunks.next() {
            let length = u16::try_from(chunk.len()).expect("chunked to fit");
            container.push(u8::from(chunks.peek().is_none()));
            container.extend_from_slice(&length.to_le_bytes());
            container.extend_from_slice(&(!length).to_le_bytes());
            container.extend_from_slice(chunk);
        }
        // The reader stops at the final deflate block, so the trailer only
        // has to be present.
        container.extend_from_slice(&[0u8; 8]);
        container
    }

    fn published(members: &[Member<'_>]) -> (Vec<u8>, String) {
        let mut complete = Vec::with_capacity(members.len() + 1);
        complete.push(launch_bootstrap());
        complete.extend(members.iter().map(|member| Member {
            path: member.path.clone(),
            kind: member.kind,
            payload: member.payload,
            mode: member.mode,
        }));
        let archive = gzip(&tar(&complete));
        let digest = kobo_net::sha256::hex_digest(&archive);
        (archive, digest)
    }

    /// An archive in the layout every release before 0.3.9 shipped: the
    /// installation and nothing beside it.
    fn published_in_the_old_layout(members: &[Member<'_>]) -> (Vec<u8>, String) {
        let archive = gzip(&tar(members));
        let digest = kobo_net::sha256::hex_digest(&archive);
        (archive, digest)
    }

    fn launch_files(start: &[u8]) -> Vec<Member<'_>> {
        vec![
            folder("bin"),
            file("start.sh", start),
            file("bin/kobod", b"daemon"),
            file("bin/kobo-launcher", b"launcher"),
        ]
    }

    #[test]
    fn a_refused_update_leaves_an_account_of_itself_the_owner_can_be_asked_for() {
        // The reason used to go only to the blackbox, which is off unless
        // KOBO_BLACKBOX=1 and nothing sets it, so a reader that refused an
        // update recorded nothing an owner could be asked for and nothing a
        // maintainer could read without a cable and a staged key. This asserts
        // the account survives on its own, with the blackbox exactly as absent
        // as it is on a reader nobody has configured.
        let adds = scratch("records-why-it-refused");
        // A reader that is updating has an installation already; the account
        // is written beside it and never conjured next to nothing.
        fs::create_dir_all(adds.join("cobalt")).expect("an installed Cobalt");
        let digest_of_something_else = "0".repeat(64);
        let error = install(b"not a gzip archive", &digest_of_something_else, &adds)
            .expect_err("an archive that is not what it was promised to be");
        assert_eq!(error, DeviceError::Integrity);

        let recorded = fs::read_to_string(adds.join("cobalt/state/last-update-error"))
            .expect("the reason the update was refused");
        assert!(
            recorded.contains("do not match the published digest"),
            "recorded reason does not say what happened: {recorded}"
        );
        // The owner's state, not the installation, so replacing Cobalt does
        // not erase the reason the last replacement failed.
        assert!(adds.join("cobalt/state").is_dir());
    }

    /// What an owner sees across one update: the release is staged during a
    /// session and becomes the installation when Cobalt next starts.
    fn install_and_start(
        archive: &[u8],
        digest: &str,
        adds: &std::path::Path,
    ) -> Result<(), DeviceError> {
        install(archive, digest, adds)?;
        settle_before_launch(adds).map(|_| ())
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let folder = std::env::current_dir()
            .expect("working directory")
            .join("target")
            .join(format!("kobod-update-{name}-{}", std::process::id()));
        let _ignored = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("scratch folder");
        folder
    }

    #[test]
    fn a_verified_archive_is_unpacked_and_swapped_in() {
        let adds = scratch("swap");
        let mut members = launch_files(b"#!/bin/sh\n");
        members.push(folder(""));
        let (archive, digest) = published(&members);
        install_and_start(&archive, &digest, &adds).expect("install succeeds");
        let read = |path: &str| fs::read(adds.join("cobalt").join(path)).expect("installed file");
        assert_eq!(read("bin/kobod"), b"daemon");
        assert_eq!(read("start.sh"), b"#!/bin/sh\n");
        assert!(!adds.join("cobalt.next").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// The bug this staging exists for: a runtime that kept running after its
    /// own files were replaced started the new release's applications, and
    /// refused every one of them when the protocol had moved on. Until the
    /// next start, the installation has to stay the one that is running.
    #[test]
    fn an_update_waits_beside_the_installation_until_the_next_start() {
        let adds = scratch("staged");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        let (archive, digest) = published(&launch_files(b"new"));

        install(&archive, &digest, &adds).expect("staging succeeds");

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("running release"),
            "old",
            "the update replaced the files the running runtime starts apps from"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.next").join(STAGED_MARK)).expect("mark"),
            format!("{digest}\n")
        );
        assert!(!adds.join("cobalt.prev").exists());

        assert_eq!(settle_before_launch(&adds), Ok(true));

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new release"),
            b"new"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.prev/release")).expect("kept release"),
            "old"
        );
        assert!(!adds.join("cobalt.next").exists());
        assert!(
            !adds.join("cobalt").join(STAGED_MARK).exists(),
            "the mark came along into the installation"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// A start with nothing staged must say so, or every launch would start
    /// itself a second time for nothing.
    #[test]
    fn a_start_with_nothing_staged_moves_nothing() {
        let adds = scratch("nothing-staged");
        complete_release(&adds.join("cobalt"), "old").expect("running release");

        assert_eq!(settle_before_launch(&adds), Ok(false));

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("running release"),
            "old"
        );
        assert!(!adds.join("cobalt.prev").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// The background check keeps finding the same release newer than the
    /// running build until Cobalt restarts. Staging it again would download
    /// it again each time; once it was swapped in, it would also have retired
    /// the new release as the previous copy and lost the old one.
    #[test]
    fn a_release_already_staged_is_recognised_and_a_different_one_is_not() {
        let adds = scratch("already-staged");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        let (archive, digest) = published(&launch_files(b"new"));
        assert!(!already_staged(&adds, &digest));

        install(&archive, &digest, &adds).expect("staging succeeds");

        assert!(already_staged(&adds, &digest));
        let other = kobo_net::sha256::hex_digest(b"another release");
        assert!(!already_staged(&adds, &other));
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// Two releases can arrive before Cobalt restarts. The later one is what
    /// starts, and the copy kept for going back is still the one that was
    /// running, not the release nobody ever ran.
    #[test]
    fn a_later_release_replaces_a_staged_one_and_the_running_one_is_kept() {
        let adds = scratch("restaged");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        let (first, first_digest) = published(&launch_files(b"first"));
        let (second, second_digest) = published(&launch_files(b"second"));

        install(&first, &first_digest, &adds).expect("first staging");
        install(&second, &second_digest, &adds).expect("second staging");
        assert!(!already_staged(&adds, &first_digest));

        assert_eq!(settle_before_launch(&adds), Ok(true));

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new release"),
            b"second"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.prev/release")).expect("kept release"),
            "old"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// The book partition is a USB drive to anyone with a cable, and a mark
    /// only proves the tree was whole when it was written. A staged release
    /// that has lost part of its launch chain since is thrown away and the
    /// running one starts, rather than a start that cannot finish.
    #[test]
    fn a_staged_release_that_lost_files_is_discarded_and_the_installation_starts() {
        let adds = scratch("staged-damaged");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        let (archive, digest) = published(&launch_files(b"new"));
        install(&archive, &digest, &adds).expect("staging succeeds");
        fs::remove_file(adds.join("cobalt.next/bin/kobod")).expect("damage the staging");

        assert_eq!(settle_before_launch(&adds), Ok(false));

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("running release"),
            "old"
        );
        assert!(!adds.join("cobalt.next").exists());
        assert!(!adds.join("cobalt.prev").exists());
        assert!(
            fs::read_to_string(adds.join("cobalt/state/last-update-error"))
                .expect("an account of the discarded release")
                .contains("discarded"),
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// Staging that lost power before its mark was written is debris, not a
    /// release. It is left for the next download to clear, never started.
    #[test]
    fn staging_without_a_mark_is_never_started() {
        let adds = scratch("unmarked");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        complete_release(&adds.join("cobalt.next"), "half").expect("unmarked staging");

        assert_eq!(settle_before_launch(&adds), Ok(false));

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("running release"),
            "old"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// A promotion that lost power halfway is finished by the next start, the
    /// same as before staging. That start was made from the old files, so it
    /// has to say the installation changed under it.
    #[cfg(unix)]
    #[test]
    fn a_start_that_finishes_an_interrupted_promotion_says_the_installation_changed() {
        let adds = scratch("interrupted-promotion");
        complete_release(&adds.join("cobalt"), "old").expect("running release");
        let (archive, digest) = published(&launch_files(b"new"));
        install(&archive, &digest, &adds).expect("staging succeeds");
        let interrupted = swap_with_fault(&adds, &adds.join("cobalt.next"), &mut |step| {
            if step == TransactionStep::PromoteStaging {
                Err(TransactionFailure::Interrupted)
            } else {
                Ok(())
            }
        });
        assert_eq!(interrupted, Err(DeviceError::Backend));
        assert!(adds.join(JOURNAL).exists());

        assert_eq!(settle_before_launch(&adds), Ok(true));

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new release"),
            b"new"
        );
        assert!(!adds.join(JOURNAL).exists());
        assert!(!adds.join("cobalt").join(STAGED_MARK).exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    /// A start that tried a staged release and had to put the old one back
    /// is running the installation, and a start that found a promotion half
    /// done and undid it is too. Neither may be told the installation
    /// changed: the caller would start it a second time for nothing, and
    /// has no way on if that start fails.
    #[cfg(unix)]
    #[test]
    fn a_release_that_could_not_be_put_in_place_does_not_send_the_start_round_again() {
        let refused_at = |refused: TransactionStep| {
            move |step: TransactionStep| {
                if step == refused {
                    Err(TransactionFailure::Backend)
                } else {
                    Ok(())
                }
            }
        };
        // Refused before the staged tree is moved, and after: once the new
        // tree is in place and an owner folder will not go back into it.
        for (name, refused) in [
            ("refused-promotion", TransactionStep::PromoteStaging),
            ("refused-owner", TransactionStep::RestoreOwner("state")),
        ] {
            let adds = transaction_fixture(name);
            fs::write(adds.join("cobalt.next").join(STAGED_MARK), "digest\n").expect("mark");
            let runtime = fs::read(adds.join("cobalt/bin/kobod")).expect("the runtime in place");

            assert_eq!(
                settle_with(&adds, &mut refused_at(refused)),
                Ok(false),
                "{name}"
            );

            assert_eq!(
                fs::read_to_string(adds.join("cobalt/release")).expect("the installation"),
                "old",
                "{name}"
            );
            assert_eq!(
                fs::read(adds.join("cobalt/bin/kobod")).expect("the runtime"),
                runtime
            );
            assert!(!adds.join(JOURNAL).exists(), "{name}");
            assert!(!adds.join("cobalt.next").exists(), "{name}");
            assert_owner_data(&adds, "old");
            assert!(
                fs::read_to_string(adds.join("cobalt/state/last-update-error"))
                    .expect("an account of the release that was not put in place")
                    .contains("could not be put in place"),
                "{name}"
            );
            let _ignored = fs::remove_dir_all(&adds);
        }

        let adds = transaction_fixture("undone-promotion");
        let interrupted = swap_with_fault(&adds, &adds.join("cobalt.next"), &mut |step| {
            if step == TransactionStep::PromoteStaging {
                Err(TransactionFailure::Backend)
            } else if step == TransactionStep::RollbackPrevious {
                Err(TransactionFailure::Interrupted)
            } else {
                Ok(())
            }
        });
        assert_eq!(interrupted, Err(DeviceError::Backend));
        assert!(
            adds.join(JOURNAL).exists(),
            "a rollback cut short is left open"
        );
        // The launch bootstrap puts a whole release in place before the
        // runtime is started, which is the tree this start is running from.
        if !adds.join("cobalt").exists() {
            fs::rename(adds.join("cobalt.prev"), adds.join("cobalt")).expect("bootstrap");
        }

        assert_eq!(settle_before_launch(&adds), Ok(false));

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("the installation"),
            "old"
        );
        assert!(!adds.join(JOURNAL).exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[cfg(unix)]
    #[test]
    fn incomplete_launch_chain_is_rejected_before_owner_transaction() {
        let cases = [
            vec![
                file("bin/kobod", b"daemon"),
                file("bin/kobo-launcher", b"launcher"),
            ],
            vec![
                file("start.sh", b"start"),
                file("bin/kobo-launcher", b"launcher"),
            ],
            vec![file("start.sh", b"start"), file("bin/kobod", b"daemon")],
            vec![
                file("start.sh", b"start"),
                file_mode("bin/kobod", b"daemon", 0o644),
                file("bin/kobo-launcher", b"launcher"),
            ],
            vec![
                file("start.sh", b"start"),
                file("bin/kobod", b"daemon"),
                file_mode("bin/kobo-launcher", b"launcher", 0o644),
            ],
        ];
        for (index, members) in cases.iter().enumerate() {
            let adds = scratch(&format!("incomplete-launch-{index}"));
            complete_release(&adds.join("cobalt"), "old").expect("current release");
            fs::create_dir_all(adds.join("cobalt/secrets")).expect("owner folder");
            fs::write(adds.join("cobalt/secrets/token"), "kept").expect("owner data");
            let (archive, digest) = published(members);

            assert_eq!(
                install(&archive, &digest, &adds),
                Err(DeviceError::InvalidInput)
            );
            assert_eq!(
                fs::read_to_string(adds.join("cobalt/secrets/token")).expect("owner data"),
                "kept"
            );
            assert!(!adds.join("cobalt.prev").exists());
            assert!(!adds.join("cobalt.next").exists());
            assert!(!adds.join("cobalt.owner").exists());
            assert!(!adds.join(JOURNAL).exists());
            let _ignored = fs::remove_dir_all(adds);
        }
    }

    #[test]
    fn f49b32c_updater_rejects_bootstrap_release_before_swap() {
        let adds = scratch("pre-bootstrap-gate");
        let current = adds.join("cobalt");
        complete_release(&current, "old").expect("old release");
        let members = [folder("bin"), file("bin/new", b"new")];
        let (archive, _) = published(&members);
        let tar = kobo_net::gzip::expand(&archive, super::EXPANDED_LIMIT).expect("published gzip");
        let staging = adds.join("cobalt.next");

        // This is the f49b32c order: fully unpack and validate, remove failed
        // staging, and only then (on success) call swap. It cannot recognize
        // the new standalone member, so the existing release remains active.
        let result = super::unpack_with_bootstrap(tar.as_slice(), tar.len(), &staging, false);
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }

        assert_eq!(result, Err(DeviceError::InvalidInput));
        assert_eq!(
            fs::read_to_string(current.join("release")).expect("active marker"),
            "old"
        );
        assert!(!staging.exists());
        assert!(!adds.join("cobalt.prev").exists());
        assert!(!adds.join(super::JOURNAL).exists());
        assert!(!adds.join("cobalt-launch.sh").exists());
        fs::remove_dir_all(adds).expect("cleanup");
    }

    #[test]
    fn the_old_layout_is_one_the_stranded_updaters_accept() {
        // The other half of unbreaking those readers, and the half this code
        // cannot fix by changing itself: what is published has to be something
        // their updater takes. `allow_bootstrap = false` is their exact path
        // policy, and this is the archive shape a bridge release would carry.
        let adds = scratch("stranded-accepts");
        let members = launch_files(b"new");
        let (archive, _) = published_in_the_old_layout(&members);
        let tar = kobo_net::gzip::expand(&archive, super::EXPANDED_LIMIT).expect("published gzip");
        let staging = adds.join("cobalt.next");

        super::unpack_with_bootstrap(tar.as_slice(), tar.len(), &staging, false)
            .expect("the policy on 0.3.0 to 0.3.5 takes a release without the launcher");

        assert_eq!(
            fs::read(staging.join("start.sh")).expect("unpacked release"),
            b"new"
        );
        fs::remove_dir_all(adds).expect("cleanup");
    }

    #[test]
    fn a_release_packaged_the_way_they_were_before_the_launcher_still_installs() {
        // The readers that cannot take any current release are the ones whose
        // updaters refuse an archive carrying the launcher. Unbreaking them
        // means publishing one in the older layout, and this is the half of
        // that which has to be true first: a reader running this code takes
        // an archive without the member, and still ends up with the launcher,
        // because the updater writes it rather than unpacking it.
        let adds = scratch("old-layout");
        fs::create_dir_all(adds.join("cobalt")).expect("current installation");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current file");
        let members = launch_files(b"new");
        let (archive, digest) = published_in_the_old_layout(&members);

        install_and_start(&archive, &digest, &adds)
            .expect("an archive without the launcher installs");

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new file"),
            b"new"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt-launch.sh")).expect("launcher"),
            super::launch_bootstrap_content()
        );
        fs::remove_dir_all(adds).expect("cleanup");
    }

    #[test]
    fn a_launcher_that_is_not_the_one_this_release_carries_is_still_refused() {
        // Permitting the member is not trusting it. An archive may say it
        // carries the launcher only by carrying exactly the bytes this binary
        // would have written there itself.
        let adds = scratch("altered-launcher");
        fs::create_dir_all(adds.join("cobalt")).expect("current installation");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current file");
        let mut members = vec![Member {
            path: super::LAUNCH_BOOTSTRAP_ARCHIVE_PATH.to_owned(),
            kind: b'0',
            payload: b"#!/bin/sh\nrm -rf /\n",
            mode: 0o755,
        }];
        members.extend(launch_files(b"new"));
        let (archive, digest) = published_in_the_old_layout(&members);

        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("active file"),
            b"old"
        );
        assert!(!adds.join("cobalt.next").exists());
        fs::remove_dir_all(adds).expect("cleanup");
    }

    #[test]
    fn anything_else_beside_the_installation_is_still_refused() {
        // The launcher is the one member allowed to live outside the
        // installation, and it is allowed by its exact path. A file next to it
        // is the shape this policy exists to refuse.
        let adds = scratch("sibling-file");
        fs::create_dir_all(adds.join("cobalt")).expect("current installation");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current file");
        let mut members = vec![Member {
            path: "mnt/onboard/.adds/cobalt-other.sh".to_owned(),
            kind: b'0',
            payload: b"anything",
            mode: 0o755,
        }];
        members.extend(launch_files(b"new"));
        let (archive, digest) = published(&members);

        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );

        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("active file"),
            b"old"
        );
        assert!(!adds.join("cobalt.next").exists());
        fs::remove_dir_all(adds).expect("cleanup");
    }

    #[test]
    fn the_replaced_installation_is_kept_beside_the_new_one() {
        let adds = scratch("previous");
        fs::create_dir_all(adds.join("cobalt")).expect("current installation");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current file");
        let members = launch_files(b"new");
        let (archive, digest) = published(&members);
        install_and_start(&archive, &digest, &adds).expect("install succeeds");
        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new file"),
            b"new"
        );
        assert_eq!(
            fs::read(adds.join("cobalt.prev/start.sh")).expect("kept file"),
            b"old"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn the_owners_folders_survive_an_update() {
        let adds = scratch("carry");
        fs::create_dir_all(adds.join("cobalt/trust")).expect("current trust");
        fs::write(adds.join("cobalt/trust/sidekick.pem"), b"PEM").expect("trust root");
        fs::create_dir_all(adds.join("cobalt/secrets")).expect("current secrets");
        fs::write(adds.join("cobalt/secrets/hn"), b"token").expect("secret");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current file");
        let members = launch_files(b"new");
        let (archive, digest) = published(&members);
        install_and_start(&archive, &digest, &adds).expect("install succeeds");
        // The release replaced its own files and carried the owner's.
        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("new file"),
            b"new"
        );
        assert_eq!(
            fs::read(adds.join("cobalt/trust/sidekick.pem")).expect("carried trust root"),
            b"PEM"
        );
        assert_eq!(
            fs::read(adds.join("cobalt/secrets/hn")).expect("carried secret"),
            b"token"
        );
        assert!(!adds.join("cobalt.prev/trust").exists());
        assert!(!adds.join("cobalt.prev/secrets").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn ota_installs_the_stable_bootstrap_before_migrating_nickelmenu() {
        let adds = scratch("launch-bootstrap");
        fs::create_dir_all(adds.join("nm")).expect("NickelMenu folder");
        fs::write(
            adds.join("nm/cobalt"),
            "menu_item :main :Cobalt :cmd_spawn :quiet:/mnt/onboard/.adds/cobalt/start.sh\n",
        )
        .expect("legacy Cobalt entry");
        fs::write(
            adds.join("nm/menu"),
            "unrelated /mnt/onboard/.adds/cobalt/start.sh\nmenu_item :main :Cobalt :cmd_spawn :quiet:/mnt/onboard/.adds/cobalt/start.sh\r\n",
        )
        .expect("legacy shared menu");

        ensure_launch_bootstrap(&adds).expect("install stable bootstrap");

        assert_eq!(
            fs::read_to_string(adds.join("cobalt-launch.sh")).expect("bootstrap"),
            super::launch_bootstrap_content()
        );
        let config = fs::read_to_string(adds.join("nm/cobalt")).expect("migrated entry");
        assert!(config.contains(super::STABLE_LAUNCH_PATH), "{config}");
        assert!(!config.contains(super::OLD_LAUNCH_PATH), "{config}");
        assert_eq!(
            fs::read_to_string(adds.join("nm/menu")).expect("migrated shared menu"),
            "unrelated /mnt/onboard/.adds/cobalt/start.sh\nmenu_item :main :Cobalt :cmd_spawn :quiet:/mnt/onboard/.adds/cobalt-launch.sh\r\n"
        );
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn ota_refuses_symlinked_nickelmenu_config() {
        use std::os::unix::fs::symlink;

        let adds = scratch("nickelmenu-symlink");
        fs::create_dir_all(adds.join("nm")).expect("NickelMenu folder");
        fs::write(adds.join("victim"), "unchanged").expect("victim");
        symlink(adds.join("victim"), adds.join("nm/menu")).expect("config symlink");

        assert_eq!(ensure_launch_bootstrap(&adds), Err(DeviceError::Backend));
        assert_eq!(
            fs::read_to_string(adds.join("victim")).expect("victim"),
            "unchanged"
        );
        let _ignored = fs::remove_dir_all(adds);
    }

    /// A reader updated by a release that did not know dictionaries and Sync
    /// were the owner's: both left in `cobalt.prev`, and Sync's empty folders
    /// recreated in the installation, one of them already holding a newer file.
    fn stranded_fixture(name: &str) -> std::path::PathBuf {
        let adds = scratch(name);
        let current = adds.join("cobalt");
        let previous = adds.join("cobalt.prev");
        complete_release(&current, "new").expect("current release");
        complete_release(&previous, "old").expect("retired release");
        fs::create_dir_all(previous.join("dictionaries")).expect("stranded dictionaries");
        fs::write(previous.join("dictionaries/en.tsv"), "word\tmeaning\n").expect("dictionary");
        fs::create_dir_all(previous.join("sync/out")).expect("stranded sync");
        fs::write(previous.join("sync/out/note.txt"), "not yet sent").expect("outgoing");
        fs::write(previous.join("sync/out/shared.txt"), "older").expect("older copy");
        fs::create_dir_all(current.join("sync/out")).expect("recreated sync");
        fs::write(current.join("sync/out/shared.txt"), "newer").expect("newer copy");
        adds
    }

    #[test]
    fn dictionaries_and_sync_left_in_the_retired_installation_come_back_at_startup() {
        let adds = stranded_fixture("stranded-rescue");
        recover_interrupted_update(&adds).expect("startup recovery");
        let current = adds.join("cobalt");
        assert_eq!(
            fs::read_to_string(current.join("dictionaries/en.tsv")).expect("dictionary back"),
            "word\tmeaning\n"
        );
        assert_eq!(
            fs::read_to_string(current.join("sync/out/note.txt")).expect("outgoing back"),
            "not yet sent"
        );
        let _ = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_newer_file_wins_and_the_older_copy_is_kept_in_a_recovery_folder_not_deleted() {
        let adds = stranded_fixture("stranded-conflict");
        recover_interrupted_update(&adds).expect("startup recovery");
        assert_eq!(
            fs::read_to_string(adds.join("cobalt/sync/out/shared.txt")).expect("newer kept"),
            "newer"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.recovery.0/sync/out/shared.txt"))
                .expect("older kept aside"),
            "older"
        );
        for folder in LATE_OWNER_FOLDERS {
            assert!(
                !adds.join("cobalt.prev").join(folder).exists(),
                "{folder} must not be left where the next update deletes it"
            );
        }
        let _ = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_startup_with_nothing_stranded_changes_nothing_and_leaves_no_recovery_folder() {
        let adds = scratch("stranded-none");
        complete_release(&adds.join("cobalt"), "new").expect("current release");
        complete_release(&adds.join("cobalt.prev"), "old").expect("retired release");
        recover_interrupted_update(&adds).expect("startup recovery");
        assert!(!adds.join("cobalt.recovery.0").exists());
        let _ = fs::remove_dir_all(adds);
    }

    #[test]
    fn an_update_carries_dictionaries_and_sync_into_the_new_installation() {
        let adds = transaction_fixture("late-owner-carried");
        fs::write(adds.join("cobalt.next").join(STAGED_MARK), b"").expect("staged mark");
        settle_before_launch(&adds).expect("settle the staged release");
        for folder in LATE_OWNER_FOLDERS {
            assert_eq!(
                fs::read_to_string(adds.join("cobalt").join(folder).join("kept"))
                    .expect("carried forward"),
                folder
            );
            assert!(!adds.join("cobalt.prev").join(folder).exists());
        }
        let _ = fs::remove_dir_all(adds);
    }

    fn transaction_fixture(name: &str) -> std::path::PathBuf {
        let adds = scratch(name);
        let current = adds.join("cobalt");
        let staging = adds.join("cobalt.next");
        complete_release(&current, "old").expect("old release");
        complete_release(&staging, "new").expect("new release");
        complete_release(&adds.join("cobalt.prev"), "older").expect("older release");
        for folder in OWNER_FOLDERS {
            fs::create_dir_all(current.join(folder)).expect("owner folder");
            fs::write(current.join(folder).join("kept"), folder).expect("owner data");
        }
        ensure_launch_bootstrap(&adds).expect("stable launch bootstrap");
        adds
    }

    fn start_script(release: &str) -> String {
        format!(
            "#!/bin/sh\n# release {release}\nbase=${{0%/start.sh}}\nexec \"$base/bin/kobod\" --present \"$base/bin/kobo-launcher\"\n"
        )
    }

    fn complete_release(path: &std::path::Path, release: &str) -> std::io::Result<()> {
        fs::create_dir_all(path.join("bin"))?;
        fs::write(path.join("release"), release)?;
        fs::write(path.join("start.sh"), start_script(release))?;
        write_program(
            &path.join("bin/kobod"),
            b"#!/bin/sh\n[ \"$1\" = --present ] || exit 70\n[ \"$2\" = \"${0%/kobod}/kobo-launcher\" ] || exit 71\n[ -x \"$2\" ] || exit 72\nexec \"$2\"\n",
        )?;
        write_program(
            &path.join("bin/kobo-launcher"),
            format!("#!/bin/sh\nprintf '%s' '{release}' > \"$COBALT_TEST_LAUNCHED\"\n").as_bytes(),
        )
    }

    /// The launch chain execs these two, so on Unix they are written through
    /// [`crate::test_programs`], which keeps them from being busy when run.
    #[cfg(unix)]
    fn write_program(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
        crate::test_programs::write(path, contents, 0o755)
    }

    #[cfg(not(unix))]
    fn write_program(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
        fs::write(path, contents)
    }

    /// Runs the launch chain for real. The chain being exercised is the
    /// device's sh script trio (start.sh -> kobod -> kobo-launcher), so the
    /// tests built on it are Unix-only; on Windows the candidate selection
    /// and recovery logic above the scripts is what runs.
    #[cfg(unix)]
    fn assert_launchable(adds: &std::path::Path) {
        let launched = adds.join("launched-release");
        let status = Command::new("/bin/sh")
            .arg(adds.join("cobalt-launch.sh"))
            .env("COBALT_ADDS", adds)
            .env("COBALT_TEST_LAUNCHED", &launched)
            .status()
            .expect("run stable bootstrap");
        assert!(status.success(), "stable bootstrap could not start Cobalt");
        assert!(
            matches!(
                fs::read_to_string(&launched).as_deref(),
                Ok("old" | "new" | "older")
            ),
            "the complete start.sh -> kobod -> kobo-launcher chain did not run"
        );
        fs::remove_file(launched).expect("remove launch marker");
    }

    #[cfg(unix)]
    #[test]
    fn bootstrap_quarantines_unusable_current_and_promotes_exact_candidate() {
        let adds = scratch("quarantine-current");
        fs::create_dir_all(adds.join("cobalt/broken")).expect("unusable current");
        fs::write(adds.join("cobalt/broken/kept"), "broken").expect("unusable payload");
        complete_release(&adds.join("cobalt.prev"), "old").expect("complete previous");
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        assert_launchable(&adds);

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("promoted release"),
            "old"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.unusable.0/broken/kept"))
                .expect("quarantined payload"),
            "broken"
        );
        assert!(!adds.join("cobalt.prev").exists());
        assert!(!adds.join("cobalt/cobalt.prev").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn bootstrap_finishes_promotion_after_crash_following_quarantine() {
        let adds = scratch("quarantine-interruption");
        fs::create_dir_all(adds.join("cobalt.unusable.0")).expect("prior quarantine rename");
        fs::write(adds.join("cobalt.unusable.0/kept"), "broken").expect("quarantine payload");
        complete_release(&adds.join("cobalt.next"), "new").expect("complete staging");
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        assert_launchable(&adds);

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("promoted release"),
            "new"
        );
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.unusable.0/kept")).expect("quarantine payload"),
            "broken"
        );
        assert!(!adds.join("cobalt.next").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn bootstrap_ignores_incomplete_candidate_and_selects_complete_one() {
        let adds = scratch("incomplete-candidate");
        fs::create_dir_all(adds.join("cobalt.prev/bin")).expect("incomplete previous");
        fs::write(adds.join("cobalt.prev/start.sh"), "#!/bin/sh\n").expect("partial start");
        complete_release(&adds.join("cobalt.next"), "new").expect("complete staging");
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        assert_launchable(&adds);

        assert_eq!(
            fs::read_to_string(adds.join("cobalt/release")).expect("promoted release"),
            "new"
        );
        assert!(adds.join("cobalt.prev").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn bootstrap_fails_closed_without_a_complete_candidate() {
        let adds = scratch("no-candidate");
        fs::create_dir_all(adds.join("cobalt")).expect("unusable current");
        fs::write(adds.join("cobalt/kept"), "current").expect("current payload");
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        let status = Command::new("/bin/sh")
            .arg(adds.join("cobalt-launch.sh"))
            .env("COBALT_ADDS", &adds)
            .env("COBALT_TEST_LAUNCHED", adds.join("launched-release"))
            .status()
            .expect("run stable bootstrap");

        assert!(!status.success());
        assert_eq!(
            fs::read_to_string(adds.join("cobalt/kept")).expect("current payload"),
            "current"
        );
        assert!(!adds.join("launched-release").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn old_quarantines_never_block_candidate_and_current_owner_data_is_restored() {
        let adds = scratch("bounded-quarantine");
        for folder in OWNER_FOLDERS {
            fs::create_dir_all(adds.join("cobalt").join(folder)).expect("owner folder");
            fs::write(adds.join("cobalt").join(folder).join("kept"), folder).expect("owner data");
        }
        fs::write(adds.join("cobalt/broken"), "managed").expect("broken current");
        complete_release(&adds.join("cobalt.prev"), "old").expect("candidate");
        fs::create_dir_all(adds.join("cobalt.unusable")).expect("legacy quarantine");
        fs::write(adds.join("cobalt.unusable/kept"), "legacy").expect("legacy payload");
        for suffix in 0..8 {
            let quarantine = adds.join(format!("cobalt.unusable.{suffix}"));
            fs::create_dir_all(&quarantine).expect("old quarantine");
            fs::write(quarantine.join("kept"), format!("old-{suffix}")).expect("old payload");
        }
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        assert_launchable(&adds);

        // With every slot taken the bootstrap deletes the installation, and it
        // carries only the folders it names. A start that launched frees a
        // slot first (`keep_a_quarantine_slot_free`), so a reader does not get
        // here with dictionaries or Sync's folders still inside.
        for folder in OWNER_FOLDERS
            .iter()
            .filter(|folder| !LATE_OWNER_FOLDERS.contains(folder))
        {
            assert_eq!(
                fs::read_to_string(adds.join("cobalt").join(folder).join("kept"))
                    .expect("restored owner data"),
                *folder
            );
        }
        assert!(!adds.join("cobalt.owner").exists());
        for suffix in 0..8 {
            assert_eq!(
                fs::read_to_string(adds.join(format!("cobalt.unusable.{suffix}/kept")))
                    .expect("old quarantine"),
                format!("old-{suffix}")
            );
        }
        assert_eq!(
            fs::read_to_string(adds.join("cobalt.unusable/kept")).expect("legacy quarantine"),
            "legacy"
        );
        let _ignored = fs::remove_dir_all(adds);
    }

    #[cfg(unix)]
    #[test]
    fn dictionaries_in_an_installation_set_aside_at_launch_come_back_at_the_next_start() {
        let adds = scratch("quarantined-dictionaries");
        for folder in OWNER_FOLDERS {
            fs::create_dir_all(adds.join("cobalt").join(folder)).expect("owner folder");
            fs::write(adds.join("cobalt").join(folder).join("kept"), folder).expect("owner data");
        }
        fs::write(adds.join("cobalt/broken"), "managed").expect("broken current");
        complete_release(&adds.join("cobalt.prev"), "old").expect("candidate");
        ensure_launch_bootstrap(&adds).expect("bootstrap");

        assert_launchable(&adds);
        assert!(adds.join("cobalt.unusable.0/dictionaries/kept").exists());

        recover_at_startup(&adds).expect("start");
        for folder in OWNER_FOLDERS {
            assert_eq!(
                fs::read_to_string(adds.join("cobalt").join(folder).join("kept"))
                    .expect("owner data back in the installation"),
                folder
            );
        }
        let _ignored = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_start_frees_one_quarantine_slot_and_keeps_the_owner_data_that_was_in_it() {
        let adds = scratch("full-quarantine");
        complete_release(&adds.join("cobalt"), "new").expect("current");
        fs::create_dir_all(adds.join("cobalt/dictionaries")).expect("current dictionaries");
        fs::write(adds.join("cobalt/dictionaries/words.tsv"), "current").expect("current words");
        for slot in 0..8 {
            let quarantine = adds.join(format!("cobalt.unusable.{slot}"));
            for folder in ["dictionaries", "state"] {
                fs::create_dir_all(quarantine.join(folder)).expect("owner folder");
            }
            fs::write(
                quarantine.join("dictionaries/words.tsv"),
                format!("slot {slot}"),
            )
            .expect("quarantined words");
            fs::write(quarantine.join("state/kept"), format!("slot {slot}")).expect("state");
        }

        recover_at_startup(&adds).expect("start");

        let freed: Vec<usize> = (0..8)
            .filter(|slot| !adds.join(format!("cobalt.unusable.{slot}")).exists())
            .collect();
        assert_eq!(freed.len(), 1, "one slot is free for the bootstrap");
        let recovered = |file: &str| -> Vec<String> {
            let mut found: Vec<String> = (0..32)
                .filter_map(|n| {
                    fs::read_to_string(adds.join(format!("cobalt.recovery.{n}/{file}"))).ok()
                })
                .collect();
            found.sort();
            found
        };
        assert_eq!(
            recovered("dictionaries/words.tsv"),
            (0..8)
                .map(|slot| format!("slot {slot}"))
                .collect::<Vec<_>>(),
            "every quarantined dictionary is kept, and the installation's own wins"
        );
        assert_eq!(recovered("state/kept"), vec![format!("slot {}", freed[0])]);
        assert_eq!(
            fs::read_to_string(adds.join("cobalt/dictionaries/words.tsv")).expect("current words"),
            "current"
        );
        let _ignored = fs::remove_dir_all(adds);
    }

    fn assert_owner_data(adds: &std::path::Path, release: &str) {
        let start = fs::read_to_string(adds.join("cobalt/start.sh")).expect("active release");
        assert!(
            start.contains(&format!("# release {release}")),
            "expected {release}, found {start:?}"
        );
        for folder in OWNER_FOLDERS {
            assert_eq!(
                fs::read_to_string(adds.join("cobalt").join(folder).join("kept"))
                    .expect("active owner data"),
                folder,
                "{folder} was lost or attached to the wrong release"
            );
            for inactive in ["cobalt.next", "cobalt.prev", "cobalt.owner"] {
                assert!(
                    !adds.join(inactive).join(folder).exists(),
                    "{folder} remained split into {inactive}"
                );
            }
        }
        assert!(!adds.join(JOURNAL).exists(), "journal was not cleared");
    }

    #[cfg(unix)]
    #[test]
    fn stable_bootstrap_launches_and_startup_recovers_every_forward_boundary() {
        let trace_root = transaction_fixture("forward-trace");
        let mut boundaries = Vec::new();
        swap_with_fault(&trace_root, &trace_root.join("cobalt.next"), &mut |step| {
            boundaries.push(step);
            Ok(())
        })
        .expect("trace transaction");
        assert_owner_data(&trace_root, "new");
        let _ignored = fs::remove_dir_all(trace_root);

        for (failure, boundary) in boundaries.iter().copied().enumerate() {
            let adds = transaction_fixture(&format!("forward-boundary-{failure}"));
            let mut seen = 0usize;
            assert_eq!(
                swap_with_fault(&adds, &adds.join("cobalt.next"), &mut |step| {
                    assert_eq!(
                        step, boundaries[seen],
                        "transaction changed before {boundary:?}"
                    );
                    let interrupt = seen == failure;
                    seen += 1;
                    if interrupt {
                        Err(TransactionFailure::Interrupted)
                    } else {
                        Ok(())
                    }
                }),
                Err(DeviceError::Backend),
                "boundary {boundary:?} did not interrupt"
            );
            assert_launchable(&adds);
            recover_interrupted_update(&adds).expect("normal startup recovery");
            if boundary == TransactionStep::SetForward {
                assert_owner_data(&adds, "old");
            } else {
                assert_owner_data(&adds, "new");
            }
            let _ignored = fs::remove_dir_all(adds);
        }
    }

    #[cfg(unix)]
    #[test]
    fn stable_bootstrap_launches_and_startup_recovers_every_rollback_boundary() {
        let trace_root = transaction_fixture("rollback-trace");
        let mut rollback = false;
        let mut rollback_boundaries = Vec::new();
        assert_eq!(
            swap_with_fault(&trace_root, &trace_root.join("cobalt.next"), &mut |step| {
                if step == TransactionStep::RestoreOwner("secrets") && !rollback {
                    return Err(TransactionFailure::Backend);
                }
                if step == TransactionStep::SetRollback {
                    rollback = true;
                }
                if rollback {
                    rollback_boundaries.push(step);
                }
                Ok(())
            }),
            Err(DeviceError::Backend)
        );
        assert_owner_data(&trace_root, "old");
        let _ignored = fs::remove_dir_all(trace_root);

        for (failure, boundary) in rollback_boundaries.iter().copied().enumerate() {
            let adds = transaction_fixture(&format!("rollback-boundary-{failure}"));
            let mut rollback = false;
            let mut seen = 0usize;
            assert_eq!(
                swap_with_fault(&adds, &adds.join("cobalt.next"), &mut |step| {
                    if step == TransactionStep::RestoreOwner("secrets") && !rollback {
                        return Err(TransactionFailure::Backend);
                    }
                    if step == TransactionStep::SetRollback {
                        rollback = true;
                    }
                    if rollback {
                        let interrupt = seen == failure;
                        seen += 1;
                        if interrupt {
                            return Err(TransactionFailure::Interrupted);
                        }
                    }
                    Ok(())
                }),
                Err(DeviceError::Backend),
                "rollback boundary {boundary:?} did not interrupt"
            );
            assert_launchable(&adds);
            recover_interrupted_update(&adds).expect("normal startup rollback recovery");
            if boundary == TransactionStep::SetRollback {
                assert_owner_data(&adds, "new");
            } else {
                assert_owner_data(&adds, "old");
            }
            let _ignored = fs::remove_dir_all(adds);
        }
    }

    #[test]
    fn retry_restores_a_retired_installation_before_discarding_staging() {
        let adds = scratch("recover-retired");
        fs::create_dir_all(adds.join("cobalt.prev/state")).expect("retired state");
        fs::write(adds.join("cobalt.prev/state/session"), b"kept").expect("state");
        fs::write(adds.join("cobalt.prev/start.sh"), b"old").expect("old release");
        fs::create_dir_all(adds.join("cobalt.next")).expect("staging");
        fs::write(adds.join("cobalt.next/start.sh"), b"new").expect("new release");

        recover_interrupted_update(&adds).expect("recover interrupted retirement");

        assert_eq!(
            fs::read(adds.join("cobalt/state/session")).expect("active state"),
            b"kept"
        );
        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("active release"),
            b"old"
        );
        assert!(adds.join("cobalt.next").exists());
        assert!(!adds.join("cobalt.prev").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn retry_finishes_owner_transfer_after_promotion() {
        let adds = scratch("recover-promoted");
        fs::create_dir_all(adds.join("cobalt")).expect("new release");
        fs::write(adds.join("cobalt/start.sh"), b"new").expect("new file");
        fs::create_dir_all(adds.join("cobalt.prev/state")).expect("retired state");
        fs::write(adds.join("cobalt.prev/state/session"), b"kept").expect("state");

        recover_interrupted_update(&adds).expect("finish owner transfer");

        assert_eq!(
            fs::read(adds.join("cobalt/state/session")).expect("active state"),
            b"kept"
        );
        assert!(!adds.join("cobalt.prev/state").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn retry_finishes_a_partially_completed_owner_transfer() {
        let adds = scratch("recover-partial-owner");
        fs::create_dir_all(adds.join("cobalt/state")).expect("moved state");
        fs::write(adds.join("cobalt/state/session"), b"state").expect("state");
        fs::create_dir_all(adds.join("cobalt.prev/data")).expect("retired data");
        fs::write(adds.join("cobalt.prev/data/cache"), b"data").expect("data");

        recover_interrupted_update(&adds).expect("finish partial transfer");

        assert_eq!(
            fs::read(adds.join("cobalt/state/session")).expect("state remains"),
            b"state"
        );
        assert_eq!(
            fs::read(adds.join("cobalt/data/cache")).expect("data restored"),
            b"data"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn retry_recovers_owner_data_from_legacy_staging_before_cleanup() {
        let adds = scratch("recover-staged-owner");
        fs::create_dir_all(adds.join("cobalt")).expect("active release");
        fs::create_dir_all(adds.join("cobalt.next/store")).expect("staged store");
        fs::write(adds.join("cobalt.next/store/catalog"), b"kept").expect("store");

        recover_interrupted_update(&adds).expect("recover staged owner data");

        assert_eq!(
            fs::read(adds.join("cobalt/store/catalog")).expect("active store"),
            b"kept"
        );
        assert!(!adds.join("cobalt.next/store").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn owner_data_without_a_recoverable_installation_is_never_deleted() {
        let adds = scratch("recover-orphaned-owner");
        fs::create_dir_all(adds.join("cobalt.next/secrets")).expect("staged secrets");
        fs::write(adds.join("cobalt.next/secrets/token"), b"kept").expect("secret");

        assert_eq!(recover_interrupted_update(&adds), Err(DeviceError::Backend));
        assert_eq!(
            fs::read(adds.join("cobalt.next/secrets/token")).expect("preserved secret"),
            b"kept"
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_release_cannot_replace_an_owner_folder_or_report_success() {
        let adds = scratch("owner-conflict");
        fs::create_dir_all(adds.join("cobalt/secrets")).expect("current secrets");
        fs::write(adds.join("cobalt/secrets/token"), b"kept").expect("secret");
        fs::write(adds.join("cobalt/start.sh"), b"old").expect("current release");
        let mut members = launch_files(b"new");
        members.push(folder("secrets"));
        let (archive, digest) = published(&members);
        assert_eq!(install(&archive, &digest, &adds), Err(DeviceError::Backend));
        assert_eq!(
            fs::read(adds.join("cobalt/secrets/token")).expect("current secret"),
            b"kept"
        );
        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("current release"),
            b"old"
        );
        assert!(!adds.join("cobalt.prev").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_download_that_does_not_match_its_digest_writes_nothing() {
        let adds = scratch("digest");
        let (archive, _) = published(&[file("start.sh", b"payload")]);
        let wrong = kobo_net::sha256::hex_digest(b"something else");
        assert_eq!(
            install(&archive, &wrong, &adds),
            Err(DeviceError::Integrity)
        );
        assert!(!adds.join("cobalt").exists());
        assert!(!adds.join("cobalt.next").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn the_folders_above_the_prefix_are_tolerated_but_never_written() {
        let adds = scratch("above");
        // The shape `kobo package` used to publish: every ancestor folder
        // described before the payload.
        let above = |path: &str| Member {
            path: path.to_owned(),
            kind: b'5',
            payload: &[],
            mode: 0o755,
        };
        let mut members = vec![
            above("mnt/"),
            above("mnt/onboard/"),
            above("mnt/onboard/.adds/"),
            folder(""),
        ];
        members.extend(launch_files(b"#!/bin/sh\n"));
        let (archive, digest) = published(&members);
        install_and_start(&archive, &digest, &adds).expect("install succeeds");
        assert_eq!(
            fs::read(adds.join("cobalt/start.sh")).expect("installed file"),
            b"#!/bin/sh\n"
        );
        // Tolerated means skipped: nothing above the prefix appears in the
        // staging area or beside it.
        assert!(!adds.join("mnt").exists());
        assert!(!adds.join("onboard").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_file_above_the_prefix_is_still_refused() {
        let adds = scratch("above-file");
        let stray = Member {
            path: "mnt/onboard/.adds/".to_owned(),
            kind: b'0',
            payload: b"tampered",
            mode: 0o755,
        };
        let (archive, digest) = published(&[file("start.sh", b"fine"), stray]);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        assert!(!adds.join("cobalt").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    fn unpack_all(tar: &[u8], staging: &std::path::Path) -> Result<(), DeviceError> {
        super::unpack(tar, tar.len(), staging)
    }

    #[test]
    fn files_of_every_size_are_written_whole_from_an_archive_that_is_never_held_whole() {
        // Around a tar block and around the piece the unpacking copies by.
        let sizes = [0, 1, 511, 512, 513, 65_535, 65_536, 65_537, 200_001];
        let bytes = (0..200_001_u32)
            .map(|number| (number.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect::<Vec<_>>();
        let names = sizes.map(|size| format!("share/{size}.bin"));
        let mut members = sizes
            .iter()
            .zip(&names)
            .map(|(&size, name)| file_mode(name, &bytes[..size], 0o644))
            .collect::<Vec<_>>();
        members.push(file("bin/kobod", b"runtime"));
        members.push(file("bin/kobo-launcher", b"launcher"));
        members.push(file("start.sh", b"release"));
        let (archive, digest) = published(&members);
        let adds = scratch("sizes");
        assert_eq!(install(&archive, &digest, &adds), Ok(()));
        for (size, name) in sizes.into_iter().zip(&names) {
            assert_eq!(
                fs::read(adds.join("cobalt.next").join(name)).expect("a staged file"),
                &bytes[..size],
                "{name}"
            );
        }
        let _ignored = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_member_longer_than_the_archive_is_refused_before_any_of_it_is_written() {
        let adds = scratch("short-tar");
        let whole = tar(&[file("start.sh", b"release"), file("bin/kobod", &[7; 5_000])]);
        let staging = adds.join("cobalt.next");
        assert_eq!(
            unpack_all(&whole[..512 * 3 + 4_999], &staging),
            Err(DeviceError::InvalidInput)
        );
        assert!(staging.join("start.sh").is_file());
        assert!(!staging.join("bin/kobod").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_release_that_cannot_be_expanded_leaves_an_earlier_staging_copy_alone() {
        // Whole up to its last deflate block, so the fault is only found
        // after most of the tree has been read past.
        let adds = scratch("broken-stream");
        let payload = vec![7; 100_000];
        let (archive, _) = published(&[file("start.sh", b"release"), file("large", &payload)]);
        let archive = &archive[..archive.len() - 4_000];
        fs::create_dir_all(adds.join("cobalt.next")).expect("an earlier copy");
        fs::write(adds.join("cobalt.next/earlier"), b"kept").expect("an earlier file");
        assert_eq!(
            install(archive, &kobo_net::sha256::hex_digest(archive), &adds),
            Err(DeviceError::InvalidInput)
        );
        assert!(adds.join("cobalt.next/earlier").is_file());
        assert!(!adds.join("cobalt.next/start.sh").exists());
        let _ignored = fs::remove_dir_all(adds);
    }

    #[test]
    fn a_standalone_bootstrap_member_has_to_be_the_exact_regular_file() {
        // An archive without the member is a release in the layout that
        // shipped before 0.3.9, and is installed rather than refused. An
        // archive that claims to carry the launcher has to carry that file
        // and no other.
        for members in [
            vec![
                Member {
                    path: super::LAUNCH_BOOTSTRAP_ARCHIVE_PATH.to_owned(),
                    kind: b'0',
                    payload: b"tampered",
                    mode: 0o755,
                },
                file("start.sh", b"release"),
            ],
            vec![
                Member {
                    path: super::LAUNCH_BOOTSTRAP_ARCHIVE_PATH.to_owned(),
                    kind: b'2',
                    payload: &[],
                    mode: 0o755,
                },
                file("start.sh", b"release"),
            ],
        ] {
            let adds = scratch("bootstrap-member");
            assert_eq!(
                unpack_all(&tar(&members), &adds.join("cobalt.next")),
                Err(DeviceError::InvalidInput)
            );
            let _ignored = fs::remove_dir_all(adds);
        }
    }

    #[test]
    fn a_member_outside_the_installation_prefix_is_refused() {
        let adds = scratch("outside");
        let stray = Member {
            path: "mnt/onboard/.kobo/Kobo/Kobo eReader.conf".to_owned(),
            kind: b'0',
            payload: b"tampered",
            mode: 0o755,
        };
        let (archive, digest) = published(&[file("start.sh", b"fine"), stray]);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        assert!(!adds.join("cobalt").exists());
        assert!(!adds.join("cobalt.next").exists());
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_member_that_climbs_out_with_dot_dot_is_refused() {
        let adds = scratch("climb");
        let climbing = Member {
            path: format!("{PREFIX}/../escape"),
            kind: b'0',
            payload: b"tampered",
            mode: 0o755,
        };
        let (archive, digest) = published(&[climbing]);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_symbolic_link_is_refused() {
        let adds = scratch("symlink");
        let link = Member {
            path: format!("{PREFIX}/link"),
            kind: b'2',
            payload: &[],
            mode: 0o755,
        };
        let (archive, digest) = published(&[link]);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn a_sibling_folder_sharing_the_prefix_spelling_is_refused() {
        let adds = scratch("sibling");
        let sibling = Member {
            path: format!("{PREFIX}-else/file"),
            kind: b'0',
            payload: b"tampered",
            mode: 0o755,
        };
        let (archive, digest) = published(&[sibling]);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        let _ignored = fs::remove_dir_all(&adds);
    }

    #[test]
    fn an_empty_archive_is_refused() {
        let adds = scratch("empty");
        let archive = gzip(&[0u8; 1024]);
        let digest = kobo_net::sha256::hex_digest(&archive);
        assert_eq!(
            install(&archive, &digest, &adds),
            Err(DeviceError::InvalidInput)
        );
        let _ignored = fs::remove_dir_all(&adds);
    }
}
