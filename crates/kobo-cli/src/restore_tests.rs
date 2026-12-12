//! A restore against folders shaped like a mounted reader, with a Store
//! catalog signed by a fixture key, so the round trip a real owner makes,
//! back up, lose the reader, put it back, is run whole here.

use std::collections::BTreeMap;

use kobo_app_store::{
    build_bundle, derive_public_key, sign, Catalog, CatalogEntry, CatalogEntryInput, Manifest,
    ManifestInput,
};

use super::*;

const SEED: [u8; 32] = [9; 32];

fn key() -> Ed25519PublicKey {
    derive_public_key(&SEED).expect("fixture key")
}

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("kobo-restore-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("scratch");
    path
}

/// A signed stable catalog offering `apps`, answering fetches the way the
/// published one does.
struct Published {
    answers: BTreeMap<String, Vec<u8>>,
}

impl Published {
    fn offering(apps: &[(&str, &str)]) -> Self {
        let mut answers = BTreeMap::new();
        let mut entries = Vec::new();
        for (id, version) in apps {
            let binary = format!("{id} {version} program").into_bytes();
            let manifest = Manifest::new(
                ManifestInput {
                    id: (*id).to_owned(),
                    display_name: (*id).to_owned(),
                    short_label: (*id).to_owned(),
                    summary: format!("The {id} fixture."),
                    version: (*version).to_owned(),
                    minimum_cobalt_version: "0.3.0".to_owned(),
                    glyph: "note".to_owned(),
                    capabilities: Vec::new(),
                    binary_sha256: crate::sha256::hex_digest(&binary),
                    binary_bytes: binary.len() as u64,
                },
                kobo_app_store::public_reserved_app_ids(),
            )
            .expect("manifest");
            let package = build_bundle(&manifest, &binary, &SEED).expect("bundle");
            let url = format!("https://fixtures.invalid/{id}-{version}.cobalt-app");
            entries.push(
                CatalogEntry::new(CatalogEntryInput {
                    manifest,
                    package_url: url.clone(),
                    package_sha256: crate::sha256::hex_digest(&package),
                    package_bytes: package.len() as u64,
                })
                .expect("entry"),
            );
            answers.insert(url, package);
        }
        let catalog = Catalog::new(entries).expect("catalog").to_canonical_bytes();
        let signature = format!("{}\n", sign(&catalog, &SEED).expect("signature")).into_bytes();
        answers.insert(kobod::app_store::CATALOG_URL.to_owned(), catalog);
        answers.insert(
            kobod::app_store::CATALOG_SIGNATURE_URL.to_owned(),
            signature,
        );
        Self { answers }
    }

    fn fetch(&self, url: &str, _maximum: u32) -> Result<Vec<u8>, DeviceError> {
        self.answers.get(url).cloned().ok_or(DeviceError::NotFound)
    }
}

/// A folder laid out like a reader's book partition with Cobalt 0.3.54 on
/// it. Returns the volume and the installation inside it.
fn reader(base: &Path) -> (PathBuf, PathBuf) {
    let volume = base.join("volume");
    fs::create_dir_all(volume.join(".kobo")).expect("system folder");
    fs::write(
        volume.join(".kobo/version"),
        "N249123456789,4.9.77,4.45.23640,4.9.77,4.9.77,00000000-0000-0000-0000-000000000391\n",
    )
    .expect("version file");
    let installation = volume.join(setup::INSTALL_FOLDER);
    fs::create_dir_all(&installation).expect("installation");
    fs::write(installation.join("VERSION"), "0.3.54\n").expect("VERSION");
    (volume, installation)
}

fn put(installation: &Path, path: &str, bytes: &[u8]) {
    let path = installation.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("folders");
    fs::write(path, bytes).expect("file");
}

/// A reader an owner has used: Feeds from the Store with its state, data
/// and token, an app they built themselves, a dictionaries folder with
/// nothing in it yet, a book in Sync, and a notice the runtime has taken in.
fn lived_in(installation: &Path, published: &Published) {
    kobod::app_store::refresh_using(installation, UpdateChannel::Stable, &key(), |url, most| {
        published.fetch(url, most)
    })
    .expect("catalog cached");
    kobod::app_store::install_onto_using(
        installation,
        "feeds",
        UpdateChannel::Stable,
        &key(),
        "0.3.54",
        |url, most| published.fetch(url, most),
    )
    .expect("feeds installed");
    put(
        installation,
        "apps/feeds.prev/bin/kobo-feeds",
        b"last month's feeds",
    );
    put(
        installation,
        "apps/mine/manifest.json",
        br#"{"id":"mine","version":"0.1.0","binary_sha256":"00"}"#,
    );
    put(
        installation,
        "apps/mine/manifest.json.sig",
        b"signed at home",
    );
    put(
        installation,
        "apps/mine/bin/kobo-mine",
        b"a program only I have",
    );
    put(
        installation,
        "state/feeds/read.json",
        br#"{"read":["one","two"]}"#,
    );
    put(installation, "data/feeds/articles/one.html", b"<p>one</p>");
    put(installation, "secrets/feeds.token", b"token");
    put(installation, "sync/Books/Tides.epub", &[3_u8; 5000]);
    fs::create_dir_all(installation.join("dictionaries")).expect("dictionaries");
    let notices = installation.join("state/notices");
    fs::create_dir_all(notices.join(kobod::notices::INBOX)).expect("inbox");
    fs::write(
        notices.join(kobod::notices::INBOX).join("send-1.json"),
        r#"{"kind":"book","heading":"Book arrived","title":"Bleak House","app":"books"}"#,
    )
    .expect("record");
    assert_eq!(
        kobod::notices::Notices::open(&notices).collect(1_000),
        (1, 0),
        "the runtime took the notice into its list"
    );
}

fn wipe(installation: &Path) {
    for folder in OWNER_FOLDERS {
        let _ = fs::remove_dir_all(installation.join(folder));
    }
}

#[test]
fn a_reader_backed_up_wiped_and_restored_opens_every_app_to_what_it_had() {
    let base = scratch("round-trip");
    let (volume, installation) = reader(&base);
    let published = Published::offering(&[("feeds", "1.2.0")]);
    lived_in(&installation, &published);

    let folder = base.join("backups/N249123456789/20261203T091507Z");
    let taken = backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    assert!(
        !folder.join("apps/feeds/bin").exists(),
        "the Store's program is left for the Store"
    );
    assert!(folder.join("apps/feeds/manifest.json").is_file());
    assert_eq!(
        fs::read(folder.join("apps/mine/bin/kobo-mine")).expect("kept program"),
        b"a program only I have",
        "a program nothing else could put back is copied"
    );
    assert!(!folder.join("apps/feeds.prev").exists());
    assert!(
        taken
            .notes
            .iter()
            .any(|note| note.contains("programs of 1 Store app")),
        "{:?}",
        taken.notes
    );

    wipe(&installation);
    let held = hold(&folder).expect("the backup checks out");
    assert_eq!(held.store_apps().len(), 1);
    assert_eq!(names(&held.kept_apps()), "mine");
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| published.fetch(url, most),
        &base.join("staging"),
        &BTreeMap::new(),
    )
    .expect("staged");
    assert_eq!(staged.apps, [("feeds".to_owned(), "1.2.0".to_owned())]);
    assert!(staged.missing.is_empty(), "{:?}", staged.missing);
    let writes = writes(&held, &staged, &BTreeMap::new()).expect("writes");
    let count = apply_on_volume(&installation, &writes).expect("restored");
    assert_eq!(count, writes.files.len());

    for entry in &held.entries {
        if entry.path.starts_with("apps/feeds/") {
            continue;
        }
        assert_eq!(
            fs::read(installation.join(&entry.path)).expect("restored file"),
            fs::read(folder.join(&entry.path)).expect("backed up file"),
            "{} came back as it was",
            entry.path
        );
    }
    assert!(installation.join("dictionaries").is_dir());
    assert!(!installation.join(STAGE).exists());
    assert!(!installation.join(ASIDE).exists());

    // Read again by the runtime's own code, not only compared: the Store
    // app verifies as the reader's Store would before opening it, and the
    // notice list is one the session can show.
    kobod::app_store::resolve_using(&installation, "feeds", &key())
        .expect("Feeds verifies and would open");
    let list = kobod::notices::Notices::open(&installation.join("state/notices")).list(
        &volume,
        false,
        kobod::notices::builtin_mark,
    );
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].title, "Bleak House");
    let _ = fs::remove_dir_all(base);
}

#[test]
fn a_store_app_the_reader_still_has_as_backed_up_is_neither_downloaded_nor_sent() {
    // Restoring onto the reader a backup came from is the common case, and
    // there every Store program is usually already in place. Downloading
    // them all and sending them over Wi-Fi again, where the reader takes a
    // few hundred kilobytes a second, turns a two minute restore into half
    // an hour the reader may well fall asleep in.
    let base = scratch("unchanged");
    let (volume, installation) = reader(&base);
    let published = Published::offering(&[("feeds", "1.2.0")]);
    lived_in(&installation, &published);
    put(
        &installation,
        "apps/feeds.prev/bin/kobo-feeds",
        b"the build before",
    );
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    let held = hold(&folder).expect("held");

    let on_reader = app_files_on(&installation);
    assert!(
        !on_reader
            .keys()
            .any(|path| path.starts_with("apps/feeds.prev/")),
        "the copy an update keeps aside is not part of the app: {on_reader:?}"
    );
    let mut fetched = Vec::new();
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| {
            fetched.push(url.to_owned());
            published.fetch(url, most)
        },
        &base.join("staging"),
        &on_reader,
    )
    .expect("staged");
    assert_eq!(staged.in_place, ["feeds"]);
    assert!(staged.apps.is_empty(), "nothing was installed to send");
    assert!(
        fetched.iter().all(|url| !url.contains("feeds")),
        "only the catalog was fetched, not the program: {fetched:?}"
    );
    let same = writes(&held, &staged, &on_reader).expect("writes");
    assert_eq!(same.unchanged, ["feeds"]);
    assert!(
        !same
            .files
            .iter()
            .any(|put| put.path.starts_with("apps/feeds/")),
        "nothing of an app already in place is sent"
    );
    assert!(!same.swaps.iter().any(|swap| swap == "apps/feeds"));
    assert!(
        same.swaps.iter().any(|swap| swap == "apps/mine"),
        "an app only the backup can put back still goes back"
    );
    let count = apply_on_volume(&installation, &same).expect("restored");
    assert_eq!(count, same.files.len());
    kobod::app_store::resolve_using(&installation, "feeds", &key())
        .expect("Feeds left in place still verifies and would open");

    let program = on_reader
        .keys()
        .find(|path| path.starts_with("apps/feeds/bin/"))
        .expect("the Store's program is on the reader")
        .clone();
    put(&installation, &program, b"damaged on the reader");
    let damaged_reader = app_files_on(&installation);
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| published.fetch(url, most),
        &base.join("staging-again"),
        &damaged_reader,
    )
    .expect("staged");
    assert!(staged.in_place.is_empty());
    let damaged = writes(&held, &staged, &damaged_reader).expect("writes");
    assert!(damaged.unchanged.is_empty());
    assert!(
        damaged.swaps.iter().any(|swap| swap == "apps/feeds"),
        "a program that differs by a byte is downloaded and sent again"
    );
    apply_on_volume(&installation, &damaged).expect("restored");
    kobod::app_store::resolve_using(&installation, "feeds", &key())
        .expect("Feeds sent again verifies and would open");
    let _ = fs::remove_dir_all(base);
}

#[test]
fn what_the_reader_gained_since_the_backup_is_replaced_and_its_other_apps_stay() {
    let base = scratch("replace");
    let (volume, installation) = reader(&base);
    let published = Published::offering(&[("feeds", "1.2.0")]);
    lived_in(&installation, &published);
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");

    put(&installation, "state/feeds/read.json", b"changed since");
    put(&installation, "state/feeds/new.json", b"arrived since");
    put(
        &installation,
        "apps/later/bin/kobo-later",
        b"installed since",
    );
    let held = hold(&folder).expect("held");
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| published.fetch(url, most),
        &base.join("staging"),
        &BTreeMap::new(),
    )
    .expect("staged");
    apply_on_volume(
        &installation,
        &writes(&held, &staged, &BTreeMap::new()).expect("writes"),
    )
    .expect("restored");
    assert_eq!(
        fs::read(installation.join("state/feeds/read.json")).expect("state"),
        br#"{"read":["one","two"]}"#
    );
    assert!(!installation.join("state/feeds/new.json").exists());
    assert_eq!(
        fs::read(installation.join("apps/later/bin/kobo-later")).expect("other app"),
        b"installed since",
        "an app the backup knows nothing about is not touched"
    );
    let _ = fs::remove_dir_all(base);
}

#[test]
fn a_store_app_the_store_no_longer_offers_is_said_and_its_data_still_comes_back() {
    let base = scratch("withdrawn");
    let (volume, installation) = reader(&base);
    lived_in(&installation, &Published::offering(&[("feeds", "1.2.0")]));
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    wipe(&installation);

    let held = hold(&folder).expect("held");
    let later = Published::offering(&[("other", "1.0.0")]);
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| later.fetch(url, most),
        &base.join("staging"),
        &BTreeMap::new(),
    )
    .expect("staged");
    assert!(staged.apps.is_empty());
    assert_eq!(staged.missing.len(), 1);
    assert!(staged.missing[0].contains("no longer in the stable Store"));
    apply_on_volume(
        &installation,
        &writes(&held, &staged, &BTreeMap::new()).expect("writes"),
    )
    .expect("restored");
    assert!(installation.join("state/feeds/read.json").is_file());
    assert!(!installation.join("apps/feeds").exists());
    let _ = fs::remove_dir_all(base);
}

#[test]
fn a_backup_with_a_file_that_changed_since_is_refused_before_the_reader_is_touched() {
    let base = scratch("tampered");
    let (volume, installation) = reader(&base);
    lived_in(&installation, &Published::offering(&[("feeds", "1.2.0")]));
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    fs::write(folder.join("secrets/feeds.token"), b"other").expect("tamper");
    let refused = hold(&folder).err().expect("refused");
    assert!(
        refused.contains("is not the file that was backed up"),
        "{refused}"
    );
    let _ = fs::remove_dir_all(base);
}

/// A backup of a lived-in reader whose manifest line for `path` has been
/// rewritten by `change`, or dropped when it gives nothing back.
fn backup_with_line(name: &str, path: &str, change: impl Fn(&str) -> Option<String>) -> PathBuf {
    let base = scratch(name);
    let (volume, installation) = reader(&base);
    lived_in(&installation, &Published::offering(&[("feeds", "1.2.0")]));
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    let manifest = folder.join(backup::MANIFEST);
    let text = fs::read_to_string(&manifest).expect("manifest");
    let suffix = format!("\t{path}");
    assert!(text.lines().any(|line| line.ends_with(&suffix)), "{text}");
    let rewritten: String = text
        .lines()
        .filter_map(|line| {
            if line.ends_with(&suffix) {
                change(line)
            } else {
                Some(line.to_owned())
            }
        })
        .map(|line| line + "\n")
        .collect();
    fs::write(&manifest, rewritten).expect("rewrite the manifest");
    folder
}

#[test]
fn a_manifest_row_with_a_broken_size_stops_the_restore_before_anything_changes() {
    let folder = backup_with_line("broken-size", "secrets/feeds.token", |line| {
        Some(line.replacen("\t5\t", "\t5x\t", 1))
    });
    let refused = hold(&folder).err().expect("refused");
    assert!(
        refused.contains("cannot read") && refused.contains("nothing was restored"),
        "{refused}"
    );
    let _ = fs::remove_dir_all(folder.parent().expect("base"));
}

#[test]
fn a_file_the_manifest_does_not_list_stops_the_restore_before_anything_changes() {
    let folder = backup_with_line("lost-line", "secrets/feeds.token", |_| None);
    let refused = hold(&folder).err().expect("refused");
    assert!(
        refused.contains("feeds.token is in the backup but not in its manifest"),
        "{refused}"
    );
    let _ = fs::remove_dir_all(folder.parent().expect("base"));
}

#[test]
fn a_backup_a_file_browser_has_looked_at_still_checks_out() {
    let folder = backup_with_line("looked-at", "secrets/feeds.token", |line| {
        Some(line.to_owned())
    });
    fs::write(folder.join("secrets/.DS_Store"), b"view settings").expect("leftover");
    fs::write(folder.join("secrets/._feeds.token"), b"other half").expect("leftover");
    hold(&folder).expect("the backup still checks out");
    let _ = fs::remove_dir_all(folder.parent().expect("base"));
}

#[test]
fn a_backup_from_before_programs_were_left_out_restores_every_app_as_it_was() {
    let entries = [
        "apps/feeds/bin/kobo-feeds",
        "apps/feeds/manifest.json",
        "apps/feeds.prev/bin/kobo-feeds",
        "apps/._feeds",
        "state/feeds/read.json",
    ]
    .iter()
    .map(|path| Entry {
        path: (*path).to_owned(),
        size: 1,
        sha256: String::new(),
    })
    .collect::<Vec<_>>();
    let apps = apps_from_entries(&entries);
    assert_eq!(
        apps.len(),
        1,
        "the copy from before an update is not an app"
    );
    assert_eq!(apps[0].name, "feeds");
    assert!(
        !apps[0].store,
        "a backup that holds the program puts it back"
    );
}

fn held_for_plan(apps: Vec<AppChoice>) -> Held {
    Held {
        folder: PathBuf::from("/b"),
        taken: "2026-12-03T09:15:07Z".to_owned(),
        entries: vec![Entry {
            path: "state/feeds/read.json".to_owned(),
            size: 2_000,
            sha256: String::new(),
        }],
        folders: vec!["state".to_owned(), "dictionaries".to_owned()],
        apps,
    }
}

fn app(name: &str, store: bool) -> AppChoice {
    AppChoice {
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        binary_sha256: "-".to_owned(),
        store,
    }
}

#[test]
fn the_plan_says_the_reader_is_backed_up_first_and_what_each_step_puts_back() {
    let held = held_for_plan(vec![app("feeds", true), app("mine", false)]);
    let plan = plan_lines(&held, Some(Path::new("/b/now")), UpdateChannel::Beta);
    assert_eq!(
        plan,
        [
            "would back up the reader as it is now to /b/now, so nothing on it is lost",
            "would put back state, dictionaries as they were at 2026-12-03T09:15:07Z: 1 file, 2 kB",
            "would remove from those folders what the reader has and the backup does not; the \
             backup made first keeps it",
            "would put back 1 app as it was: mine",
            "would install 1 app again from the beta Store, at the version it offers now, \
             leaving any the reader already has exactly as the Store has them: feeds",
            "would leave secrets, trust, data, store, sync as they are on the reader, because \
             the backup has nothing of them",
            "would read every restored file back on the reader",
        ]
    );
    let bare = plan_lines(&held_for_plan(Vec::new()), None, UpdateChannel::Stable);
    assert!(
        bare[1].ends_with("and keep no copy of it"),
        "without a backup first the plan says nothing is kept: {bare:?}"
    );
}

#[test]
fn the_reader_probe_reads_its_release_its_channel_and_whether_it_has_data() {
    let reader = parse_probe("version=0.3.54\npreference=channel=beta\ndata=yes\n");
    assert_eq!(reader.version, "0.3.54");
    assert_eq!(reader.channel, UpdateChannel::Beta);
    assert!(reader.has_data);
    assert!(reader.apps.is_empty(), "a reader with no apps lists none");
    let fresh = parse_probe("version=0.3.54\n");
    assert_eq!(fresh.channel, UpdateChannel::Stable);
    assert!(!fresh.has_data);
    let with_apps = parse_probe(
        "version=0.3.54\napp=ab12  apps/feeds/manifest.json\napp=cd34  apps/feeds/bin/kobo feeds\n",
    );
    assert_eq!(
        with_apps
            .apps
            .get("apps/feeds/bin/kobo feeds")
            .map(String::as_str),
        Some("cd34"),
        "a path is everything after the two spaces sha256sum puts after the digest"
    );
    assert_eq!(with_apps.apps.len(), 2);
    assert!(refusal("kobo-restore: running\n", "10.0.0.2")
        .is_some_and(|said| said.contains("Close it")));
}

/// Runs the reader's restore script with `/bin/sh` against `installation`.
#[cfg(unix)]
fn run_script(installation: &Path, writes: &Writes) -> std::process::Output {
    let mut script = Vec::new();
    feed_script(
        &mut script,
        &backup::shell_word(&installation.to_string_lossy()),
        writes,
        1,
    )
    .expect("script");
    run_fed(&script)
}

/// Runs `script` with `/bin/sh` the way the reader's shell receives it: on
/// its input, ending wherever the bytes end.
#[cfg(unix)]
fn run_fed(script: &[u8]) -> std::process::Output {
    use std::process::{Command, Stdio};
    let mut shell = Command::new("/bin/sh")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sh");
    shell
        .stdin
        .take()
        .expect("stdin")
        .write_all(script)
        .expect("fed");
    shell.wait_with_output().expect("ran")
}

#[cfg(unix)]
fn has_sha256sum() -> bool {
    std::process::Command::new("/bin/sh")
        .args(["-c", "command -v sha256sum"])
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(unix)]
#[test]
fn the_reader_probe_lists_the_same_app_files_a_plugged_in_reader_shows() {
    if !has_sha256sum() {
        return;
    }
    let base = scratch("probe");
    let (volume, installation) = reader(&base);
    lived_in(&installation, &Published::offering(&[("feeds", "1.2.0")]));
    put(
        &installation,
        "apps/feeds.prev/bin/kobo-feeds",
        b"the build before",
    );
    let script = probe_script().replace(
        "/mnt/onboard/",
        &format!("{}/", backup::shell_word(&volume.to_string_lossy())),
    );
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .output()
        .expect("sh");
    assert!(output.status.success(), "{output:?}");
    let probed = parse_probe(&String::from_utf8_lossy(&output.stdout));
    assert!(!probed.apps.is_empty());
    assert_eq!(probed.apps, app_files_on(&installation));
    let _ = fs::remove_dir_all(base);
}

#[cfg(unix)]
#[test]
fn the_reader_script_restores_every_file_and_reads_each_back() {
    if !has_sha256sum() {
        return;
    }
    let base = scratch("script");
    let (volume, installation) = reader(&base);
    let published = Published::offering(&[("feeds", "1.2.0")]);
    lived_in(&installation, &published);
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    wipe(&installation);
    put(&installation, "state/feeds/new.json", b"arrived since");

    let held = hold(&folder).expect("held");
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| published.fetch(url, most),
        &base.join("staging"),
        &BTreeMap::new(),
    )
    .expect("staged");
    let writes = writes(&held, &staged, &BTreeMap::new()).expect("writes");
    let output = run_script(&installation, &writes);
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        said.contains(&format!("kobo-restore: verified {}", writes.files.len())),
        "{said}"
    );
    assert!(!installation.join("state/feeds/new.json").exists());
    assert!(installation.join("dictionaries").is_dir());
    assert!(!installation.join(ASIDE).exists());
    kobod::app_store::resolve_using(&installation, "feeds", &key())
        .expect("Feeds verifies and would open");
    let _ = fs::remove_dir_all(base);
}

#[cfg(unix)]
#[test]
fn a_file_that_arrives_damaged_stops_the_reader_script_before_anything_changes() {
    if !has_sha256sum() {
        return;
    }
    let base = scratch("damaged");
    let (volume, installation) = reader(&base);
    lived_in(&installation, &Published::offering(&[("feeds", "1.2.0")]));
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    put(
        &installation,
        "state/feeds/read.json",
        b"what the reader has now",
    );

    let held = hold(&folder).expect("held");
    let staged = Staged {
        root: base.join("staging"),
        apps: Vec::new(),
        missing: Vec::new(),
        in_place: Vec::new(),
    };
    let mut writes = writes(&held, &staged, &BTreeMap::new()).expect("writes");
    let damaged = base.join("damaged.json");
    fs::write(&damaged, b"not what was backed up").expect("damaged");
    writes
        .files
        .iter_mut()
        .find(|put| put.path == "state/feeds/read.json")
        .expect("state file")
        .from = damaged;
    let output = run_script(&installation, &writes);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("arrived damaged"));
    assert_eq!(
        fs::read(installation.join("state/feeds/read.json")).expect("state"),
        b"what the reader has now",
        "nothing on the reader changed"
    );
    assert!(!installation.join(STAGE).exists());
    let _ = fs::remove_dir_all(base);
}

/// Every file under `installation` but the stage, with its bytes, so a test
/// can say the reader is exactly as it was.
#[cfg(unix)]
fn every_file(installation: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![installation.to_owned()];
    while let Some(folder) = pending.pop() {
        for item in fs::read_dir(&folder).expect("listing").flatten() {
            let path = item.path();
            let relative = backup::slashed(path.strip_prefix(installation).expect("inside"));
            if under(&relative, STAGE) {
                continue;
            }
            if item.file_type().expect("kind").is_dir() {
                found.insert(format!("{relative}/"), Vec::new());
                pending.push(path);
            } else {
                found.insert(relative, fs::read(&path).expect("file"));
            }
        }
    }
    found
}

/// The connection to the reader can end after any line once the files are
/// on it: after one swap, after the last, or halfway through reading them
/// back. Each of those has to leave the reader as it was, and the run after
/// it has to restore it whole.
#[cfg(unix)]
#[test]
fn a_connection_cut_anywhere_after_the_files_arrive_changes_nothing_and_the_next_run_finishes() {
    if !has_sha256sum() {
        return;
    }
    let base = scratch("cutoff");
    let (volume, installation) = reader(&base);
    let published = Published::offering(&[("feeds", "1.2.0")]);
    lived_in(&installation, &published);
    let folder = base.join("backup");
    backup::from_volume_using(&volume, &folder, &key()).expect("backup");
    put(&installation, "state/feeds/new.json", b"arrived since");
    put(&installation, "data/feeds/articles/two.html", b"<p>two</p>");
    put(&installation, "sync/Books/Later.epub", b"a later book");

    let held = hold(&folder).expect("held");
    let staged = stage(
        &held,
        "0.3.54",
        UpdateChannel::Stable,
        &key(),
        |url, most| published.fetch(url, most),
        &base.join("staging"),
        &BTreeMap::new(),
    )
    .expect("staged");
    let writes = writes(&held, &staged, &BTreeMap::new()).expect("writes");
    assert!(writes.swaps.len() >= 6, "{:?}", writes.swaps);
    let mut script = Vec::new();
    feed_script(
        &mut script,
        &backup::shell_word(&installation.to_string_lossy()),
        &writes,
        1,
    )
    .expect("script");
    let lines: Vec<&[u8]> = script.split_inclusive(|byte| *byte == b'\n').collect();
    let arrived = lines
        .iter()
        .rposition(|line| line.starts_with(b"check "))
        .expect("the last file's check")
        + 1;
    let before = every_file(&installation);
    for cut in arrived..lines.len() {
        let output = run_fed(&lines[..cut].concat());
        let last = String::from_utf8_lossy(lines[cut - 1]).into_owned();
        assert!(
            !installation.join(ASIDE).exists(),
            "cut after {last:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            every_file(&installation) == before,
            "cut after {last:?} changed the reader"
        );
    }

    let output = run_script(&installation, &writes);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!installation.join("state/feeds/new.json").exists());
    assert!(!installation.join("sync/Books/Later.epub").exists());
    assert!(!installation.join(ASIDE).exists());
    assert!(!installation.join(STAGE).exists());
    let _ = fs::remove_dir_all(base);
}
