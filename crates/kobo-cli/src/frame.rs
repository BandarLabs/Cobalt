//! Owner-attended Frame shelf management over the already-paired SSH channel.

use kobo_frame_host::{
    decode_digest_map, decode_fit_map, encode_digest_map, encode_fit_map, prepare_for_panel, Fit,
    Manifest, Panel, Photo, Push, DIGEST_MANIFEST, FIT_MANIFEST, MANIFEST, MAX_FRAME_CAPACITY,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const ROOT: &str = "/mnt/onboard/.adds/cobalt/data/frame";
const KOBOD: &str = "/mnt/onboard/.adds/cobalt/bin/kobod";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const USAGE: &str = concat!(
    "usage: kobo frame preview INPUT --out DIRECTORY [--profile PROFILE]\n\
                     \x20      kobo frame init ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo frame push INPUT ",
    crate::targets::target_choice!(),
    " [--fit crop|pad] [--album NAME] [--replace]\n\
                     \x20      kobo frame plan INPUT ",
    crate::targets::target_choice!(),
    " [--fit crop|pad] [--album NAME] [--replace]\n\
                     \x20      kobo frame restore ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo frame ls ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo frame rm ID... ",
    crate::targets::target_choice!(),
    "\n\n\
     push adds the photos to Frame. Only --replace takes photos the reader\n\
     has off it, keeping only the photos sent, and a push that takes any\n\
     off says how many and why. plan says what a push would do.\n\
     ls lists the photos on the reader; with --json, each with its size.\n\
     rm takes the named photos off, by the ids ls gives.\n\
     restore puts back the shelf as it was before the last push or rm.\n",
    crate::targets::saved_reader_note!(),
    crate::app_sends::waits_note!(),
);

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Device(String),
    Sim,
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    match arguments.first().map(String::as_str) {
        Some("preview") => super::frame_preview::command(&arguments[1..]),
        Some("init") => init(&arguments[1..]),
        Some("push") => push(&arguments[1..], false),
        Some("plan") => push(&arguments[1..], true),
        Some("restore") => restore(&arguments[1..]),
        Some("ls") => list(&arguments[1..]),
        Some("rm") => remove(&arguments[1..]),
        _ => Err(USAGE.to_owned()),
    }
}

fn init(arguments: &[String]) -> Result<(), String> {
    match parse_target(arguments)? {
        Target::Device(host) => {
            let output = remote(
                &host,
                &format!(
                    "set -eu\nmkdir -p '{ROOT}'\nchmod 700 '{ROOT}'\nsync\nprintf 'Frame shelf ready; transfers use this owner-attended SSH connection.\\n'\n"
                ),
            )?;
            print!("{}", String::from_utf8_lossy(&output.stdout));
        }
        Target::Sim => {
            let root = sim_root();
            fs::create_dir_all(&root)
                .map_err(|error| format!("create Frame simulator shelf: {error}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
                    .map_err(|error| format!("protect Frame simulator shelf: {error}"))?;
            }
            println!(
                "Frame shelf ready at {}; transfers stay on this computer.",
                root.display()
            );
        }
    }
    Ok(())
}

fn push(arguments: &[String], plan_only: bool) -> Result<(), String> {
    let PushOptions {
        input,
        target,
        fit,
        delete,
        album,
    } = parse_push(arguments)?;
    let (existing, panel) = match &target {
        Target::Device(host) => (read_manifest(host)?, reader_panel(host)?),
        Target::Sim => (read_local_manifest()?, sim_panel()),
    };
    let (shelf, lost) = on_shelf(&existing, &shelf_sizes(&target, &existing)?);
    let mut push = prepare_for_panel(Path::new(input), fit, &shelf, delete, panel)?;
    if let Some(album) = album {
        for prepared in &mut push.photos {
            album.clone_into(&mut prepared.photo.album);
            if let Some(photo) = push
                .manifest
                .photos
                .iter_mut()
                .find(|photo| photo.id == prepared.photo.id)
            {
                album.clone_into(&mut photo.album);
            }
        }
    }
    keeps_the_shelf(&shelf, &push, delete)?;
    let fits = merged_fits(&target, &push, fit)?;
    let digests = merged_digests(&target, &push)?;
    // A re-sent photo has the same content ID and filename it had before
    // it went missing. Cleanup runs after publication on both targets.
    let lost: Vec<_> = lost
        .into_iter()
        .filter(|old| !push.manifest.photos.iter().any(|photo| photo.id == old.id))
        .collect();
    print_lost(&lost);
    print_plan(&push);
    if let Some(said) = removal_words(push.removed.len(), lost.len()) {
        println!("{said}");
    }
    // An empty file left behind for a lost photo is cleared with the rest.
    push.removed.extend(lost);
    if plan_only {
        println!("Plan only. No photos were transferred or removed.");
        return Ok(());
    }
    match &target {
        Target::Device(host) => {
            enforce_capacity(host, &push)?;
            if push.manifest != existing {
                let script = format!(
                    "set -eu\nroot='{ROOT}'\n{}",
                    super::frame_recovery::save_script(&shelf)
                );
                remote(host, &script)?;
            }
            transfer(host, &push, &fits, &digests)?;
            let actual = read_manifest(host)?;
            let ids = push
                .manifest
                .photos
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>();
            verify_published(&push, &actual, &frame_sizes(host, &ids)?)?;
        }
        Target::Sim => {
            enforce_local_capacity(&push)?;
            if push.manifest != existing {
                super::frame_recovery::save(&sim_root(), &shelf)?;
            }
            publish_local(&push, &fits, &digests)?;
            let actual = read_local_manifest()?;
            let ids = push
                .manifest
                .photos
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>();
            verify_published(&push, &actual, &local_sizes(&ids)?)?;
        }
    }
    println!(
        "Frame transfer verified: {} new, {} removed.",
        push.photos
            .iter()
            .filter(|photo| photo.png.is_some())
            .count(),
        push.removed.len()
    );
    print!("{}", on_the_reader(&push.manifest));
    Ok(())
}

/// Byte sizes of the listed photos that still have a file on the shelf.
fn shelf_sizes(target: &Target, manifest: &Manifest) -> Result<BTreeMap<String, usize>, String> {
    let ids = manifest
        .photos
        .iter()
        .map(|photo| photo.id.as_str())
        .collect::<Vec<_>>();
    match target {
        Target::Device(host) => frame_sizes(host, &ids),
        Target::Sim => local_present_sizes(&ids),
    }
}

/// A listed photo whose file is gone or empty can be neither shown nor kept
/// for undo. Planning against the photos that are really there lets a push
/// send such a photo again and lets `rm` drop the entry, so the shelf the
/// app asks the owner to repair can be repaired.
fn on_shelf(existing: &Manifest, sizes: &BTreeMap<String, usize>) -> (Manifest, Vec<Photo>) {
    let (present, lost) = existing
        .photos
        .iter()
        .cloned()
        .partition(|photo| sizes.get(&photo.id).is_some_and(|size| *size > 0));
    (Manifest { photos: present }, lost)
}

/// Refuses a push that would take a photo off the reader nobody asked to
/// take off.
///
/// Only `--replace` removes photos the reader still has. A push without it
/// once left Frame holding the eighteen photos just sent and none of the
/// seven it had before, and whatever the cause, the owner lost photos they
/// had not chosen to lose. This is the last word before anything is
/// written: every photo on the shelf is still listed afterwards, or nothing
/// is sent.
fn keeps_the_shelf(shelf: &Manifest, push: &Push, delete: bool) -> Result<(), String> {
    if delete {
        return Ok(());
    }
    let dropped = shelf
        .photos
        .iter()
        .filter(|photo| !push.manifest.photos.iter().any(|kept| kept.id == photo.id))
        .count();
    if dropped == 0 {
        return Ok(());
    }
    Err(format!(
        "This push would have taken {dropped} {} off Frame without --replace, so nothing was \
         sent. The photos on the reader are unchanged.",
        if dropped == 1 { "photo" } else { "photos" }
    ))
}

/// How many photos a push takes off the reader, and why, when it takes any.
///
/// Said whenever it happens, because a photo gone from Frame is the one
/// result of a push the owner cannot see by looking at what was sent.
fn removal_words(replaced: usize, lost: usize) -> Option<String> {
    let photos = |count: usize| {
        if count == 1 {
            "1 photo".to_owned()
        } else {
            format!("{count} photos")
        }
    };
    let mut reasons = Vec::new();
    if replaced > 0 {
        reasons.push(format!(
            "{} not in this push, because --replace keeps only the photos sent",
            photos(replaced)
        ));
    }
    if lost > 0 {
        reasons.push(format!(
            "{} whose files are missing or empty on the reader",
            photos(lost)
        ));
    }
    if reasons.is_empty() {
        return None;
    }
    Some(format!(
        "Removing {} from Frame: {}.",
        photos(replaced + lost),
        reasons.join(", and ")
    ))
}

fn print_lost(lost: &[Photo]) {
    for photo in lost {
        println!(
            "  Missing on the reader, dropped from the list: {} / {}",
            photo.album, photo.name
        );
    }
}

/// What the frame now holds, album by album, so a push ends by saying what
/// the reader will show rather than only what moved.
fn on_the_reader(manifest: &Manifest) -> String {
    let mut albums: BTreeMap<&str, usize> = BTreeMap::new();
    for photo in &manifest.photos {
        *albums.entry(photo.album.as_str()).or_default() += 1;
    }
    let photos = manifest.photos.len();
    let mut text = format!(
        "Now on the reader: {photos} photo{} in {} album{}.\n",
        if photos == 1 { "" } else { "s" },
        albums.len(),
        if albums.len() == 1 { "" } else { "s" }
    );
    for (album, count) in albums {
        let _ = writeln!(text, "  {album}: {count}");
    }
    text
}

fn verify_published(
    push: &Push,
    actual: &Manifest,
    sizes: &BTreeMap<String, usize>,
) -> Result<(), String> {
    if actual != &push.manifest {
        return Err("Frame verification found a different shelf. Run `kobo frame ls` with the same target to inspect it before retrying.".into());
    }
    for photo in &actual.photos {
        let size = sizes.get(&photo.id).copied().unwrap_or(0);
        if size == 0 {
            return Err(format!("Frame verification found a missing or empty photo: {}. The transfer is not verified.", photo.name));
        }
        if let Some(png) = push
            .photos
            .iter()
            .find(|p| p.photo.id == photo.id)
            .and_then(|p| p.png.as_ref())
        {
            if size != png.len() {
                return Err(format!("Frame verification found an incomplete photo: {}. The transfer is not verified.", photo.name));
            }
        }
    }
    Ok(())
}

fn reader_panel(host: &str) -> Result<Panel, String> {
    let output = remote(
        host,
        &format!("set -eu\n'{KOBOD}' | sed -n 's/^profile: //p'\n"),
    )?;
    let profile_id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let profile = kobo_profile::SUPPORTED_PROFILES
        .iter()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| format!("Frame cannot identify the reader profile {profile_id:?}"))?;
    Ok(Panel {
        width: profile.width,
        height: profile.height,
        colour: profile.colour_panel,
    })
}

fn list(arguments: &[String]) -> Result<(), String> {
    let (as_json, arguments) = super::take_json(arguments);
    let manifest = match parse_target(&arguments)? {
        Target::Device(host) => read_manifest(&host)?,
        Target::Sim => read_local_manifest()?,
    };
    if as_json {
        // The size of each photo's file on the reader goes with it, so the
        // window can keep a small copy of each by name and size and ask for
        // a photo again only when it has changed.
        let target = parse_target(&arguments)?;
        let sizes = shelf_sizes(&target, &manifest).unwrap_or_default();
        let photos: Vec<serde_json::Value> = manifest
            .photos
            .iter()
            .map(|photo| {
                serde_json::json!({
                    "id": photo.id,
                    "taken": photo.taken,
                    "album": photo.album,
                    "name": photo.name,
                    "bytes": sizes.get(&photo.id),
                })
            })
            .collect();
        crate::console::Console::print_json("frame ls", &serde_json::json!({ "photos": photos }));
        return Ok(());
    }
    if manifest.photos.is_empty() {
        println!("Frame shelf is empty.");
        return Ok(());
    }
    for photo in manifest.photos {
        println!(
            "{}\t{}\t{}\t{}",
            photo.id, photo.taken, photo.album, photo.name
        );
    }
    Ok(())
}

/// `kobo frame rm ID...`: takes the named photos off Frame in one change.
///
/// Several at once are one list written and one shelf saved for `restore`,
/// so taking ten photos off is undone by one restore, as the owner who chose
/// ten in the window would expect. A photo already gone is passed over and
/// said, because a removal that arrives after the photo went by some other
/// way has nothing left to do and is not a failure.
fn remove(arguments: &[String]) -> Result<(), String> {
    let (ids, target) = parse_remove(arguments)?;
    let existing = match &target {
        Target::Device(host) => read_manifest(host)?,
        Target::Sim => read_local_manifest()?,
    };
    let (shelf, lost) = on_shelf(&existing, &shelf_sizes(&target, &existing)?);
    let (here, gone): (Vec<&String>, Vec<&String>) = ids
        .iter()
        .partition(|id| existing.photos.iter().any(|photo| &&photo.id == id));
    for id in &gone {
        println!("Frame has no photo {id}, so there is nothing to remove for it.");
    }
    if here.is_empty() {
        return Ok(());
    }
    let chosen = |photo: &Photo| here.iter().any(|id| **id == photo.id);
    let mut manifest = shelf.clone();
    manifest.photos.retain(|photo| !chosen(photo));
    let push = Push {
        manifest,
        photos: Vec::new(),
        removed: existing
            .photos
            .iter()
            .filter(|photo| chosen(photo) || lost.contains(photo))
            .cloned()
            .collect(),
    };
    print_lost(&lost);
    if let Some(said) = removal_words(0, lost.len()) {
        println!("{said}");
    }
    let mut fits = match &target {
        Target::Device(host) => read_fit_map(host)?,
        Target::Sim => read_local_fit_map()?,
    };
    let mut digests = match &target {
        Target::Device(host) => read_digest_map(host)?,
        Target::Sim => read_local_digest_map()?,
    };
    for id in &here {
        fits.remove(*id);
        digests.remove(*id);
    }
    match target {
        Target::Device(host) => {
            remote(
                &host,
                &format!(
                    "set -eu\nroot='{ROOT}'\n{}",
                    super::frame_recovery::save_script(&shelf)
                ),
            )?;
            transfer(&host, &push, &fits, &digests)?;
        }
        Target::Sim => {
            super::frame_recovery::save(&sim_root(), &shelf)?;
            publish_local(&push, &fits, &digests)?;
        }
    }
    println!(
        "Removed {} from Frame. Use `kobo frame restore` with the same target to undo.",
        match here.as_slice() {
            [one] => format!("photo {one}"),
            several => format!("{} photos", several.len()),
        }
    );
    Ok(())
}

fn restore(arguments: &[String]) -> Result<(), String> {
    let count = match parse_target(arguments)? {
        Target::Sim => super::frame_recovery::restore(&sim_root())?,
        Target::Device(host) => {
            let current = read_manifest(&host)?;
            let selection = super::frame_recovery::select_script();
            let output = remote(
                &host,
                &format!("set -eu\nroot='{ROOT}'\n{selection}base64 \"$backup/{MANIFEST}\"\n"),
            )?;
            let previous =
                Manifest::decode(&base64_decode(&String::from_utf8_lossy(&output.stdout))?)?;
            let mut script = format!(
                "set -eu\nroot='{ROOT}'\n{}",
                super::frame_recovery::restore_script(&previous)
            );
            for photo in &current.photos {
                if !previous.photos.iter().any(|p| p.id == photo.id) {
                    let _ = writeln!(script, "rm -f \"$root/{}.png\"", photo.id);
                }
            }
            remote(&host, &script)?;
            previous.photos.len()
        }
    };
    println!("Restored the previous Frame album: {count} photo(s).");
    Ok(())
}

#[derive(Debug, Eq, PartialEq)]
struct PushOptions<'a> {
    input: &'a str,
    target: Target,
    fit: Fit,
    delete: bool,
    album: Option<&'a str>,
}

fn print_plan(push: &Push) {
    let new = push
        .photos
        .iter()
        .filter(|photo| photo.png.is_some())
        .count();
    let reused = push.photos.len() - new;
    let bytes = push
        .photos
        .iter()
        .filter_map(|photo| photo.png.as_ref())
        .map(Vec::len)
        .sum::<usize>();
    println!(
        "{} new, {reused} already present, {} removed; {bytes} image bytes to send",
        new,
        push.removed.len()
    );
    for photo in &push.photos {
        let action = if photo.png.is_some() { "Add" } else { "Keep" };
        println!(
            "  {action}: {} / {} ({})",
            photo.photo.album, photo.photo.name, photo.photo.id
        );
    }
    for photo in &push.removed {
        println!("  Remove: {} / {} ({})", photo.album, photo.name, photo.id);
    }
}

fn parse_push(arguments: &[String]) -> Result<PushOptions<'_>, String> {
    let Some(input) = arguments.first() else {
        return Err(USAGE.to_owned());
    };
    let mut target = None;
    let mut fit = Fit::Crop;
    let mut delete = false;
    let mut album = None;
    let mut index = 1;
    while index < arguments.len() {
        match arguments[index].as_str() {
            flag if super::is_device_flag(flag) => {
                if target.is_some() {
                    return Err(USAGE.to_owned());
                }
                let host = arguments
                    .get(index + 1)
                    .ok_or_else(|| USAGE.to_owned())?
                    .as_str();
                if !super::valid_device_host(host) {
                    return Err("device host contains unsupported characters".to_owned());
                }
                target = Some(Target::Device(host.to_owned()));
                index += 2;
            }
            "--sim" => {
                if target.is_some() {
                    return Err(USAGE.to_owned());
                }
                target = Some(Target::Sim);
                index += 1;
            }
            "--fit" => {
                fit = Fit::parse(arguments.get(index + 1).ok_or_else(|| USAGE.to_owned())?)?;
                index += 2;
            }
            "--album" => {
                let name = arguments.get(index + 1).ok_or("--album needs a name")?;
                if album.is_some()
                    || name.trim().is_empty()
                    || name.chars().count() > 80
                    || name.chars().any(char::is_control)
                {
                    return Err(
                        "Album names must contain 1 to 80 characters without tabs or line breaks."
                            .into(),
                    );
                }
                album = Some(name.as_str());
                index += 2;
            }
            // `--delete` was the first name for this and still works, so a
            // script written against it keeps doing what it did.
            "--replace" | "--delete" => {
                delete = true;
                index += 1;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    let target = target.ok_or_else(|| USAGE.to_owned())?;
    Ok(PushOptions {
        input,
        target,
        fit,
        delete,
        album,
    })
}

fn parse_target(arguments: &[String]) -> Result<Target, String> {
    match arguments {
        [flag, host] if super::is_device_flag(flag) => {
            if !super::valid_device_host(host) {
                return Err("device host contains unsupported characters".to_owned());
            }
            Ok(Target::Device(host.clone()))
        }
        [flag] if flag == "--sim" => Ok(Target::Sim),
        _ => Err(USAGE.to_owned()),
    }
}

fn parse_remove(arguments: &[String]) -> Result<(Vec<String>, Target), String> {
    let at = arguments
        .iter()
        .position(|word| word == "--sim" || super::is_device_flag(word))
        .ok_or_else(|| USAGE.to_owned())?;
    let (ids, target) = arguments.split_at(at);
    if ids.is_empty() || ids.iter().any(|id| id.starts_with('-')) {
        return Err(USAGE.to_owned());
    }
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        if !unique.contains(id) {
            unique.push(id.clone());
        }
    }
    Ok((unique, parse_target(target)?))
}

fn sim_root() -> PathBuf {
    kobo_sim::simulated_data_root("frame")
}

fn sim_panel() -> Panel {
    let profile = kobo_sim::selected_profile();
    Panel {
        width: profile.width,
        height: profile.height,
        colour: profile.colour_panel,
    }
}

fn merged_fits(target: &Target, push: &Push, fit: Fit) -> Result<BTreeMap<String, Fit>, String> {
    let map = match target {
        Target::Device(host) => read_fit_map(host)?,
        Target::Sim => read_local_fit_map()?,
    };
    Ok(merge_fit_map(map, push, fit))
}

fn merge_fit_map(mut map: BTreeMap<String, Fit>, push: &Push, fit: Fit) -> BTreeMap<String, Fit> {
    for prepared in &push.photos {
        map.insert(prepared.photo.id.clone(), fit);
    }
    for photo in &push.removed {
        map.remove(&photo.id);
    }
    map.retain(|id, _| push.manifest.photos.iter().any(|photo| &photo.id == id));
    map
}

fn read_fit_map(host: &str) -> Result<BTreeMap<String, Fit>, String> {
    let output = remote(
        host,
        &format!(
            "set -eu\nif [ -f '{ROOT}/{FIT_MANIFEST}' ]; then base64 '{ROOT}/{FIT_MANIFEST}'; fi\n"
        ),
    )?;
    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(BTreeMap::new());
    }
    let bytes = base64_decode(&String::from_utf8_lossy(&output.stdout))?;
    Ok(decode_fit_map(&bytes))
}

fn read_local_fit_map() -> Result<BTreeMap<String, Fit>, String> {
    match fs::read(sim_root().join(FIT_MANIFEST)) {
        Ok(bytes) => Ok(decode_fit_map(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(format!("read Frame fit sidecar: {error}")),
    }
}

fn write_local_fit_map(map: &BTreeMap<String, Fit>) -> Result<(), String> {
    let root = sim_root();
    let dest = root.join(FIT_MANIFEST);
    let partial = root.join(format!(".{FIT_MANIFEST}.writing"));
    fs::write(&partial, encode_fit_map(map))
        .map_err(|error| format!("write Frame fit sidecar: {error}"))?;
    fs::rename(&partial, &dest).map_err(|error| format!("publish Frame fit sidecar: {error}"))
}

fn merged_digests(target: &Target, push: &Push) -> Result<BTreeMap<String, String>, String> {
    let map = match target {
        Target::Device(host) => read_digest_map(host)?,
        Target::Sim => read_local_digest_map()?,
    };
    Ok(merge_digest_map(map, push))
}

fn merge_digest_map(mut map: BTreeMap<String, String>, push: &Push) -> BTreeMap<String, String> {
    for prepared in &push.photos {
        if let Some(digest) = &prepared.shelf_digest {
            map.insert(prepared.photo.id.clone(), digest.clone());
        }
    }
    for photo in &push.removed {
        map.remove(&photo.id);
    }
    map.retain(|id, _| push.manifest.photos.iter().any(|photo| &photo.id == id));
    map
}

fn read_digest_map(host: &str) -> Result<BTreeMap<String, String>, String> {
    let output = remote(
        host,
        &format!("set -eu\nif [ -f '{ROOT}/{DIGEST_MANIFEST}' ]; then base64 '{ROOT}/{DIGEST_MANIFEST}'; fi\n"),
    )?;
    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(BTreeMap::new());
    }
    let bytes = base64_decode(&String::from_utf8_lossy(&output.stdout))?;
    Ok(decode_digest_map(&bytes))
}

fn read_local_digest_map() -> Result<BTreeMap<String, String>, String> {
    match fs::read(sim_root().join(DIGEST_MANIFEST)) {
        Ok(bytes) => Ok(decode_digest_map(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(format!("read Frame digest sidecar: {error}")),
    }
}

fn read_local_manifest() -> Result<Manifest, String> {
    let path = sim_root().join(MANIFEST);
    match fs::read(&path) {
        Ok(bytes) => Manifest::decode(&bytes)
            .map_err(|error| format!("the simulator Frame manifest is invalid: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
        Err(error) => Err(format!("read Frame simulator shelf: {error}")),
    }
}

fn publish_local(
    push: &Push,
    fits: &BTreeMap<String, Fit>,
    digests: &BTreeMap<String, String>,
) -> Result<(), String> {
    let root = sim_root();
    fs::create_dir_all(&root).map_err(|error| format!("create Frame simulator shelf: {error}"))?;
    for prepared in push.photos.iter().filter(|prepared| prepared.png.is_some()) {
        let png = prepared.png.as_ref().expect("filtered");
        let dest = root.join(format!("{}.png", prepared.photo.id));
        let partial = root.join(format!(".{}.png.writing", prepared.photo.id));
        fs::write(&partial, png)
            .map_err(|error| format!("write Frame photo {}: {error}", prepared.photo.id))?;
        fs::rename(&partial, &dest)
            .map_err(|error| format!("publish Frame photo {}: {error}", prepared.photo.id))?;
    }
    let dest = root.join(MANIFEST);
    let partial = root.join(format!(".{MANIFEST}.writing"));
    fs::write(&partial, push.manifest.encode())
        .map_err(|error| format!("write Frame manifest: {error}"))?;
    fs::rename(&partial, &dest).map_err(|error| format!("publish Frame manifest: {error}"))?;
    write_local_fit_map(fits)?;
    let digest_dest = root.join(DIGEST_MANIFEST);
    let digest_partial = root.join(format!(".{DIGEST_MANIFEST}.writing"));
    fs::write(&digest_partial, encode_digest_map(digests))
        .map_err(|error| format!("write Frame digest sidecar: {error}"))?;
    fs::rename(&digest_partial, &digest_dest)
        .map_err(|error| format!("publish Frame digest sidecar: {error}"))?;
    for photo in &push.removed {
        let _ = fs::remove_file(root.join(format!("{}.png", photo.id)));
    }
    Ok(())
}

fn enforce_local_capacity(push: &Push) -> Result<(), String> {
    let incoming = push
        .photos
        .iter()
        .filter(|prepared| prepared.png.is_some())
        .map(|prepared| prepared.photo.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let retained = push
        .manifest
        .photos
        .iter()
        .filter(|photo| !incoming.contains(photo.id.as_str()))
        .map(|photo| photo.id.as_str())
        .collect::<Vec<_>>();
    let current = local_sizes(&retained)?;
    let total = capacity_bytes(push, &current)?;
    if total > MAX_FRAME_CAPACITY {
        return Err(format!(
            "this would use {} MB for Frame photos; its capacity is {} MB",
            total / (1024 * 1024),
            MAX_FRAME_CAPACITY / (1024 * 1024)
        ));
    }
    Ok(())
}

fn local_sizes(ids: &[&str]) -> Result<BTreeMap<String, usize>, String> {
    let sizes = local_present_sizes(ids)?;
    match ids.iter().find(|id| !sizes.contains_key(**id)) {
        Some(id) => Err(format!(
            "Frame photo {id} is missing from the simulator shelf"
        )),
        None => Ok(sizes),
    }
}

fn local_present_sizes(ids: &[&str]) -> Result<BTreeMap<String, usize>, String> {
    let root = sim_root();
    let mut sizes = BTreeMap::new();
    for id in ids {
        let path = root.join(format!("{id}.png"));
        match fs::metadata(&path) {
            Ok(metadata) => {
                sizes.insert(
                    (*id).to_owned(),
                    usize::try_from(metadata.len()).map_err(|_| {
                        format!("Frame photo {id} is larger than this host can count")
                    })?,
                );
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("inspect Frame photo {id}: {error}")),
        }
    }
    Ok(sizes)
}

/// What the reader says when it has no Frame list at all, which is not the
/// same as saying nothing.
const NO_SHELF: &str = "no-shelf";

fn read_manifest(host: &str) -> Result<Manifest, String> {
    let output = remote(
        host,
        &format!(
            "set -eu\nif [ -f '{ROOT}/{MANIFEST}' ]; then base64 '{ROOT}/{MANIFEST}'; else echo {NO_SHELF}; fi\n"
        ),
    )?;
    manifest_from(&String::from_utf8_lossy(&output.stdout))
}

/// The reader's answer about its list, read.
///
/// An answer of nothing used to be taken for an empty shelf, and a push
/// planned against an empty shelf writes a list of only what it sends. So a
/// reader with no list says so in a word, and an answer that is neither
/// that nor a list is a failure to read, which changes nothing.
fn manifest_from(said: &str) -> Result<Manifest, String> {
    let said = said.trim();
    if said == NO_SHELF {
        return Ok(Manifest::default());
    }
    if said.is_empty() {
        return Err(UNREAD.to_owned());
    }
    let bytes = base64_decode(said)?;
    Manifest::decode(&bytes)
        .map_err(|error| format!("the reader's Frame manifest is invalid: {error}"))
}

/// Said when the reader's Frame shelf could not be read in full.
const UNREAD: &str = "Frame could not read which photos are on the reader, so nothing was \
                      changed. Run this again.";

fn enforce_capacity(host: &str, push: &Push) -> Result<(), String> {
    let incoming = push
        .photos
        .iter()
        .filter(|prepared| prepared.png.is_some())
        .map(|prepared| prepared.photo.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let retained = push
        .manifest
        .photos
        .iter()
        .filter(|photo| !incoming.contains(photo.id.as_str()))
        .map(|photo| photo.id.as_str())
        .collect::<Vec<_>>();
    let current = frame_sizes(host, &retained)?;
    let total = capacity_bytes(push, &current)?;
    if total > MAX_FRAME_CAPACITY {
        return Err(format!(
            "this would use {} MB for Frame photos; its capacity is {} MB",
            total / (1024 * 1024),
            MAX_FRAME_CAPACITY / (1024 * 1024)
        ));
    }
    Ok(())
}

fn capacity_bytes(push: &Push, current: &BTreeMap<String, usize>) -> Result<usize, String> {
    let incoming = push
        .photos
        .iter()
        .filter(|prepared| prepared.png.is_some())
        .map(|prepared| prepared.photo.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut retained = push
        .manifest
        .photos
        .iter()
        .filter(|photo| !incoming.contains(photo.id.as_str()))
        .map(|photo| photo.id.as_str());
    let retained_bytes = retained.try_fold(0_usize, |total, id| {
        let bytes = current
            .get(id)
            .ok_or_else(|| format!("Frame photo {id} is missing from the reader"))?;
        total
            .checked_add(*bytes)
            .ok_or_else(|| "Frame capacity calculation overflowed".to_owned())
    })?;
    let incoming_bytes = push
        .photos
        .iter()
        .filter_map(|prepared| prepared.png.as_ref())
        .try_fold(0_usize, |total, png| {
            total
                .checked_add(png.len())
                .ok_or_else(|| "Frame capacity calculation overflowed".to_owned())
        })?;
    let total = retained_bytes
        .checked_add(incoming_bytes)
        .ok_or_else(|| "Frame capacity calculation overflowed".to_owned())?;
    Ok(total)
}

fn frame_sizes(host: &str, ids: &[&str]) -> Result<BTreeMap<String, usize>, String> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let output = remote(
        host,
        &format!("set -eu\nroot='{ROOT}'\n{}", sizes_script(ids)),
    )?;
    sizes_from(&String::from_utf8_lossy(&output.stdout), ids)
}

/// The script that says the size of each photo's file under `$root`, or
/// that it has none, one line each.
fn sizes_script(ids: &[&str]) -> String {
    let mut script = String::new();
    for id in ids {
        let _ = writeln!(
            script,
            "if [ -f \"$root/{id}.png\" ]; then printf '{id}\\t%s\\n' \"$(wc -c < \"$root/{id}.png\")\"; else printf '{id}\\tmissing\\n'; fi"
        );
    }
    script
}

/// The sizes [`sizes_script`] said, for the photos that have a file.
///
/// Every photo asked about has to be answered for. A photo that went
/// unanswered, or whose size did not read as a number, used to be left out,
/// and a photo left out of the sizes is planned as lost and taken off the
/// list. So a reply that does not account for all of them is a failure to
/// read the shelf, and only a photo the reader says it has no file for is
/// lost.
fn sizes_from(said: &str, ids: &[&str]) -> Result<BTreeMap<String, usize>, String> {
    let mut sizes = BTreeMap::new();
    let mut answered = std::collections::BTreeSet::new();
    for line in said.lines() {
        let Some((id, size)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        if !ids.contains(&id) {
            continue;
        }
        match size.trim() {
            "missing" => {}
            size => {
                let Ok(size) = size.parse() else {
                    return Err(UNREAD.to_owned());
                };
                sizes.insert(id.to_owned(), size);
            }
        }
        answered.insert(id.to_owned());
    }
    if ids.iter().any(|id| !answered.contains(*id)) {
        return Err(UNREAD.to_owned());
    }
    Ok(sizes)
}

fn transfer(
    host: &str,
    push: &Push,
    fits: &BTreeMap<String, Fit>,
    digests: &BTreeMap<String, String>,
) -> Result<(), String> {
    let script = transfer_script(push, fits, digests);
    let _ = remote(host, &script)?;
    Ok(())
}

fn transfer_script(
    push: &Push,
    fits: &BTreeMap<String, Fit>,
    digests: &BTreeMap<String, String>,
) -> String {
    let mut script = format!("set -eu\nroot='{ROOT}'\nmkdir -p \"$root\"\nchmod 700 \"$root\"\n");
    for prepared in push.photos.iter().filter(|prepared| prepared.png.is_some()) {
        let png = prepared.png.as_ref().expect("filtered");
        let encoded = super::base64_encode(png);
        let _ = write!(
            script,
            "partial=\"$root/.{}.png.writing\"\nbase64 -d > \"$partial\" <<'COBALT_FRAME_PHOTO'\n{encoded}\nCOBALT_FRAME_PHOTO\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{}.png\"\n",
            prepared.photo.id, prepared.photo.id
        );
    }
    let encoded = super::base64_encode(&push.manifest.encode());
    let _ = write!(
        script,
        "partial=\"$root/.{MANIFEST}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_FRAME_MANIFEST'\n{encoded}\nCOBALT_FRAME_MANIFEST\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{MANIFEST}\"\nsync\n"
    );
    let encoded = super::base64_encode(&encode_fit_map(fits));
    let _ = write!(
        script,
        "partial=\"$root/.{FIT_MANIFEST}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_FRAME_FIT'\n{encoded}\nCOBALT_FRAME_FIT\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{FIT_MANIFEST}\"\nsync\n"
    );
    let encoded = super::base64_encode(&encode_digest_map(digests));
    let _ = write!(
        script,
        "partial=\"$root/.{DIGEST_MANIFEST}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_FRAME_DIGESTS'\n{encoded}\nCOBALT_FRAME_DIGESTS\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{DIGEST_MANIFEST}\"\nsync\n"
    );
    for photo in &push.removed {
        let _ = writeln!(script, "rm -f \"$root/{}.png\"", photo.id);
    }
    script.push_str("sync\n");
    script
}

fn remote(host: &str, script: &str) -> Result<super::RemoteShellOutput, String> {
    let output = super::run_remote_shell(&format!("root@{host}"), script, TRANSFER_TIMEOUT)
        .map_err(super::unreachable_device)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!("Frame transfer on {host} exited with {}", output.status),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ))
    }
}

pub(crate) fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let cleaned = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    if cleaned.len() % 4 != 0 {
        return Err("the reader returned malformed base64 Frame data".to_owned());
    }
    let mut decoded = Vec::with_capacity(cleaned.len() / 4 * 3);
    for group in cleaned.chunks_exact(4) {
        let first = base64_value(group[0])?;
        let second = base64_value(group[1])?;
        let third = if group[2] == b'=' {
            None
        } else {
            Some(base64_value(group[2])?)
        };
        let fourth = if group[3] == b'=' {
            None
        } else {
            Some(base64_value(group[3])?)
        };
        if third.is_none() && fourth.is_some() {
            return Err("the reader returned malformed base64 Frame data".to_owned());
        }
        decoded.push((first << 2) | (second >> 4));
        if let Some(third) = third {
            decoded.push((second << 4) | (third >> 2));
            if let Some(fourth) = fourth {
                decoded.push((third << 6) | fourth);
            }
        }
    }
    Ok(decoded)
}

fn base64_value(byte: u8) -> Result<u8, String> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err("the reader returned malformed base64 Frame data".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        base64_decode, capacity_bytes, keeps_the_shelf, manifest_from, merge_fit_map, on_shelf,
        on_the_reader, parse_push, parse_remove, parse_target, removal_words, sizes_from,
        transfer_script, Target, MANIFEST, UNREAD,
    };
    use kobo_frame_host::{Fit, Manifest, Photo, PreparedPhoto, Push, FIT_MANIFEST};
    use std::collections::BTreeMap;

    #[test]
    fn parses_explicit_deletion_and_fit() {
        let arguments = vec![
            "family".into(),
            "--fit".into(),
            "pad".into(),
            "--delete".into(),
            "--device".into(),
            "192.0.2.1".into(),
        ];
        assert_eq!(
            parse_push(&arguments).expect("parse"),
            super::PushOptions {
                input: "family",
                target: Target::Device("192.0.2.1".into()),
                fit: Fit::Pad,
                delete: true,
                album: None
            }
        );
    }

    #[test]
    fn a_push_adds_unless_it_is_asked_to_replace() {
        let adding: Vec<String> = vec!["family".into(), "--sim".into()];
        assert!(!parse_push(&adding).expect("parse").delete);
        let replacing: Vec<String> = vec!["family".into(), "--replace".into(), "--sim".into()];
        assert!(parse_push(&replacing).expect("parse").delete);
    }

    #[test]
    fn a_push_ends_by_naming_every_album_now_on_the_reader() {
        let mut summer = photo("photo-summer");
        summer.album = "Summer holiday".to_owned();
        let manifest = Manifest {
            photos: vec![photo("photo-one"), photo("photo-two"), summer],
        };
        assert_eq!(
            on_the_reader(&manifest),
            "Now on the reader: 3 photos in 2 albums.\n  Album: 2\n  Summer holiday: 1\n"
        );
    }

    #[test]
    fn album_names_are_explicit_and_cannot_break_manifest_rows() {
        let arguments = [
            "photo.png".into(),
            "--sim".into(),
            "--album".into(),
            "Summer holiday".into(),
        ];
        let options = parse_push(&arguments).unwrap();
        assert_eq!(options.album, Some("Summer holiday"));
        for invalid in ["", "bad\nname", "bad\tname"] {
            assert!(parse_push(&[
                "photo.png".into(),
                "--sim".into(),
                "--album".into(),
                invalid.into()
            ])
            .is_err());
        }
    }

    #[test]
    fn parses_simulator_target() {
        assert_eq!(
            parse_push(&["harbour.png".into(), "--sim".into()]).expect("parse"),
            super::PushOptions {
                input: "harbour.png",
                target: Target::Sim,
                fit: Fit::Crop,
                delete: false,
                album: None
            }
        );
        assert_eq!(
            parse_target(&["--sim".into()]).expect("target"),
            Target::Sim
        );
        assert_eq!(
            parse_remove(&["photo-abc".into(), "--sim".into()]).expect("remove"),
            (vec!["photo-abc".to_owned()], Target::Sim)
        );
        assert!(parse_push(&[
            "harbour.png".into(),
            "--sim".into(),
            "--device".into(),
            "192.0.2.1".into()
        ])
        .is_err());
    }

    #[test]
    fn reads_base64_emitted_by_busybox() {
        assert_eq!(base64_decode("aGVsbG8=\n").expect("decode"), b"hello");
    }

    #[test]
    fn publishes_manifest_before_deleting_unreferenced_photos() {
        let push = Push {
            manifest: Manifest::default(),
            photos: Vec::new(),
            removed: vec![Photo {
                id: "photo-old".to_owned(),
                digest: "old".to_owned(),
                taken: 1,
                album: "Album".to_owned(),
                name: "Old".to_owned(),
            }],
        };
        let fits = BTreeMap::from([("photo-kept".to_owned(), Fit::Pad)]);
        let digests = BTreeMap::from([("photo-kept".to_owned(), "a".repeat(64))]);
        let script = transfer_script(&push, &fits, &digests);
        let publish = script
            .find(&format!("mv -f \"$partial\" \"$root/{MANIFEST}\""))
            .expect("manifest publication");
        let deletion = script
            .find("rm -f \"$root/photo-old.png\"")
            .expect("old photo deletion");
        assert!(publish < deletion);
        let fit = script
            .find(&format!("mv -f \"$partial\" \"$root/{FIT_MANIFEST}\""))
            .expect("fit sidecar publication");
        assert!(publish < fit && fit < deletion);
    }

    #[test]
    fn merged_fits_track_the_push_and_prune_the_departed() {
        let existing = BTreeMap::from([
            ("photo-stay".to_owned(), Fit::Crop),
            ("photo-gone".to_owned(), Fit::Pad),
        ]);
        let mut prepared = photo("photo-new");
        prepared.id = "photo-new".to_owned();
        let push = Push {
            manifest: Manifest {
                photos: vec![photo("photo-stay"), prepared.clone()],
            },
            photos: vec![PreparedPhoto {
                photo: prepared,
                png: Some(vec![1]),
                shelf_digest: Some("a".repeat(64)),
            }],
            removed: vec![photo("photo-gone")],
        };
        let merged = merge_fit_map(existing, &push, Fit::Pad);
        assert_eq!(
            merged,
            BTreeMap::from([
                ("photo-stay".to_owned(), Fit::Crop),
                ("photo-new".to_owned(), Fit::Pad),
            ])
        );
    }

    #[test]
    fn capacity_counts_retained_photos_not_present_in_the_new_input() {
        let old = photo("photo-old");
        let new = photo("photo-new");
        let push = Push {
            manifest: Manifest {
                photos: vec![old.clone(), new.clone()],
            },
            photos: vec![PreparedPhoto {
                photo: new,
                png: Some(vec![0_u8; 32]),
                shelf_digest: None,
            }],
            removed: Vec::new(),
        };
        let current = BTreeMap::from([(old.id, 64)]);
        assert_eq!(capacity_bytes(&push, &current).expect("capacity"), 96);
    }

    #[test]
    fn publication_verification_refuses_changed_missing_and_truncated_photos() {
        let item = photo("photo-new");
        let push = Push {
            manifest: Manifest {
                photos: vec![item.clone()],
            },
            photos: vec![PreparedPhoto {
                photo: item.clone(),
                png: Some(vec![1; 32]),
                shelf_digest: None,
            }],
            removed: vec![],
        };
        let sizes = BTreeMap::from([(item.id.clone(), 32)]);
        assert!(super::verify_published(&push, &push.manifest, &sizes).is_ok());
        assert!(super::verify_published(&push, &Manifest::default(), &sizes).is_err());
        for size in [0, 31, 33] {
            assert!(super::verify_published(
                &push,
                &push.manifest,
                &BTreeMap::from([(item.id.clone(), size)])
            )
            .is_err());
        }
        assert!(super::verify_published(&push, &push.manifest, &BTreeMap::new()).is_err());
    }

    #[test]
    fn a_photo_whose_file_is_gone_or_empty_is_left_out_of_the_shelf_a_push_plans_against() {
        let existing = Manifest {
            photos: vec![
                photo("photo-kept"),
                photo("photo-gone"),
                photo("photo-empty"),
            ],
        };
        let sizes = BTreeMap::from([("photo-kept".to_owned(), 10), ("photo-empty".to_owned(), 0)]);
        let (shelf, lost) = on_shelf(&existing, &sizes);
        assert_eq!(shelf.photos, vec![photo("photo-kept")]);
        assert_eq!(lost, vec![photo("photo-gone"), photo("photo-empty")]);
    }

    #[test]
    fn a_size_the_reader_did_not_answer_for_is_a_failure_to_read_and_never_a_lost_photo() {
        let ids = ["photo-a", "photo-b"];
        assert_eq!(
            sizes_from("photo-a\t970549\nphoto-b\tmissing\n", &ids),
            Ok(BTreeMap::from([("photo-a".to_owned(), 970_549)]))
        );
        // Padded the way some wc builds pad a lone count.
        assert_eq!(
            sizes_from("photo-a\t  970549\nphoto-b\t 12\n", &ids),
            Ok(BTreeMap::from([
                ("photo-a".to_owned(), 970_549),
                ("photo-b".to_owned(), 12)
            ]))
        );
        for unanswered in ["", "photo-a\t970549\n", "photo-a\t970549\nphoto-b\tsoon\n"] {
            assert_eq!(
                sizes_from(unanswered, &ids),
                Err(UNREAD.to_owned()),
                "{unanswered:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_size_script_accounts_for_every_photo_whether_or_not_its_file_is_there() {
        let root = std::env::temp_dir().join(format!("frame-sizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("photo-a.png"), [7_u8; 970]).unwrap();
        let ids = ["photo-a", "photo-b"];
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("set -eu\nroot=$1\n{}", super::sizes_script(&ids)))
            .arg("frame-test")
            .arg(&root)
            .output()
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(output.status.success());
        assert_eq!(
            sizes_from(&String::from_utf8_lossy(&output.stdout), &ids),
            Ok(BTreeMap::from([("photo-a".to_owned(), 970)]))
        );
    }

    #[test]
    fn a_reader_with_no_list_says_so_and_an_empty_answer_is_not_taken_for_an_empty_shelf() {
        assert_eq!(manifest_from("no-shelf\n"), Ok(Manifest::default()));
        assert_eq!(manifest_from(""), Err(UNREAD.to_owned()));
        assert_eq!(manifest_from(" \n"), Err(UNREAD.to_owned()));
    }

    #[test]
    fn a_push_without_replace_that_would_drop_a_photo_on_the_reader_sends_nothing() {
        let shelf = Manifest {
            photos: (1..=7).map(|n| photo(&format!("photo-old-{n}"))).collect(),
        };
        let sent: Vec<Photo> = (1..=18).map(|n| photo(&format!("photo-new-{n}"))).collect();
        let only_the_new = Push {
            manifest: Manifest {
                photos: sent.clone(),
            },
            photos: Vec::new(),
            removed: Vec::new(),
        };
        let error = keeps_the_shelf(&shelf, &only_the_new, false).expect_err("refused");
        assert!(error.contains("7 photos"), "{error}");
        assert!(error.contains("nothing was sent"), "{error}");
        // Replacing is the one way photos on the reader go.
        assert!(keeps_the_shelf(&shelf, &only_the_new, true).is_ok());
        let both = Push {
            manifest: Manifest {
                photos: shelf.photos.iter().cloned().chain(sent).collect(),
            },
            photos: Vec::new(),
            removed: Vec::new(),
        };
        assert!(keeps_the_shelf(&shelf, &both, false).is_ok());
    }

    #[test]
    fn a_push_that_adds_photos_from_the_window_keeps_every_photo_already_on_the_reader() {
        // The panel's own push: a folder of photos, an album, crop, and no
        // --replace. Planned against a shelf of seven, it must list all
        // seven afterwards beside what it sends.
        let folder = std::env::temp_dir().join(format!("frame-adds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for n in 0..3_u8 {
            let mut image = image::RgbImage::new(40, 30);
            image
                .pixels_mut()
                .for_each(|pixel| *pixel = image::Rgb([n * 60, 90, 200]));
            image.save(folder.join(format!("new-{n}.png"))).unwrap();
        }
        let arguments: Vec<String> = [
            folder.display().to_string().as_str(),
            "--fit",
            "crop",
            "--album",
            "11 December 2026",
            "--sim",
        ]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
        let options = parse_push(&arguments).expect("parse");
        assert!(!options.delete);
        let shelf = Manifest {
            photos: (1..=7).map(|n| photo(&format!("photo-old-{n}"))).collect(),
        };
        let push = kobo_frame_host::prepare_for_panel(
            &folder,
            options.fit,
            &shelf,
            options.delete,
            kobo_frame_host::DEFAULT_PANEL,
        )
        .expect("prepared");
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(push.removed.is_empty());
        assert_eq!(push.manifest.photos.len(), 10);
        assert!(keeps_the_shelf(&shelf, &push, options.delete).is_ok());
    }

    #[test]
    fn a_push_that_removes_photos_says_how_many_and_why() {
        assert_eq!(removal_words(0, 0), None);
        assert_eq!(
            removal_words(7, 0).as_deref(),
            Some(
                "Removing 7 photos from Frame: 7 photos not in this push, because --replace \
                 keeps only the photos sent."
            )
        );
        assert_eq!(
            removal_words(2, 1).as_deref(),
            Some(
                "Removing 3 photos from Frame: 2 photos not in this push, because --replace \
                 keeps only the photos sent, and 1 photo whose files are missing or empty on \
                 the reader."
            )
        );
    }

    #[test]
    fn several_photos_are_removed_by_one_command_and_each_is_named_once() {
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parse_remove(&words(&[
                "photo-a",
                "photo-b",
                "photo-a",
                "--device",
                "192.0.2.1"
            ])),
            Ok((
                words(&["photo-a", "photo-b"]),
                Target::Device("192.0.2.1".into())
            ))
        );
        assert!(parse_remove(&words(&["--sim"])).is_err());
        assert!(parse_remove(&words(&["photo-a"])).is_err());
        assert!(parse_remove(&words(&["photo-a", "--fit", "--sim"])).is_err());
        assert!(parse_remove(&words(&["photo-a", "--sim", "extra"])).is_err());
    }

    #[test]
    fn help_succeeds() {
        super::command(&["--help".into()]).expect("help");
    }

    fn photo(id: &str) -> Photo {
        Photo {
            id: id.to_owned(),
            digest: id.to_owned(),
            taken: 1,
            album: "Album".to_owned(),
            name: id.to_owned(),
        }
    }
}
