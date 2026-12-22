//! Flashcards commands delegate to the separately distributed host importer.
//! The CLI does not link Anki or reinterpret collection contents.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const USAGE: &str = concat!(
    "usage: kobo flashcards preview COLLECTION.cobfc --out PREVIEW.html [--card NUMBER]\n\
                     \x20      kobo flashcards import DECK.apkg --merge COLLECTION.cobfc [--merge-into EXISTING.cobfc]\n\
                     \x20      kobo flashcards import COLLECTION.colpkg --replace COLLECTION.cobfc\n\
                     \x20      kobo flashcards verify COLLECTION.cobfc\n\
                     \x20      kobo flashcards add DECK.apkg ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo flashcards add COLLECTION.colpkg --replace ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo flashcards push COLLECTION.cobfc ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo flashcards stage COLLECTION.cobfc --kobo-root MOUNT\n\
                     \x20      kobo flashcards export-review-log --kobo-root MOUNT OUTPUT.ndjson\n\
                     \x20      kobo flashcards status\n\
                     \x20      kobo flashcards formats\n\
                     \x20      kobo flashcards --licenses\n\n\
                     Uses the signed flashcards-import helper installed beside kobo. Source builds may also use PATH.\n\
                     add puts an Anki deck into the collection on the reader over Wi-Fi in one step: it reads\n\
                     the collection the reader has, adds the deck, and sends the result. kobo send DECK.apkg\n\
                     and Import Deck in the Cobalt window do the same. A .colpkg or collection.apkg is a whole Anki collection\n\
                     and replaces every deck on the reader, so it needs --replace.\n\
                     Import prepares a local bundle. Push sends it over Wi-Fi; stage copies it to a reader plugged in over USB.\n\
                     The reader holds one collection: add puts decks into it, as import --merge-into does here.\n\
                     Grades on the reader are kept when a collection is sent again.\n",
    crate::targets::saved_reader_note!(),
);

/// The one collection the reader studies, beside the grades it keeps.
const BUNDLE: &str = "collection.cobfc";
const REVIEW_LOG: &str = "cobalt-review-log.ndjson";
const DEVICE_DATA: &str = "/mnt/onboard/.adds/cobalt/data/flashcards";
const MAX_BUNDLE: u64 = u32::MAX as u64;
/// The first bytes of every collection `import` writes.
const MAGIC: &[u8] = b"CBFLASH\0";

fn helper() -> PathBuf {
    if let Some(path) = std::env::var_os("KOBO_FLASHCARDS_IMPORT") {
        return PathBuf::from(path);
    }
    if let Ok(executable) = std::env::current_exe() {
        let sibling =
            executable.with_file_name(format!("flashcards-import{}", std::env::consts::EXE_SUFFIX));
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("flashcards-import")
}

fn helper_arguments(arguments: &[String]) -> Result<Vec<String>, String> {
    let values = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    match values.as_slice() {
        ["status"] => Ok(vec!["--version".to_owned()]),
        ["formats"] => Ok(vec!["--formats".to_owned()]),
        ["--licenses" | "--notice"]
        | ["preview", _, "--out", _]
        | ["preview", _, "--out", _, "--card", _]
        | ["verify", _]
        | ["stage", _, "--kobo-root", _]
        | ["export-review-log", "--kobo-root", _, _]
        | ["import", _, "--merge" | "--replace", _]
        | ["import", _, "--merge", _, "--merge-into", _] => Ok(arguments.to_vec()),
        // Preserve the earlier APKG spelling, without silently replacing a collection.
        ["import", input, "--out", output]
            if Path::new(input)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("apkg")) =>
        {
            Ok(vec![
                "import".into(),
                (*input).into(),
                "--merge".into(),
                (*output).into(),
            ])
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn run_helper(path: &Path, arguments: &[String]) -> Result<(), String> {
    let status = Command::new(path).args(arguments).status().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "The Flashcards importer is not installed or is missing from this host installation. Run 'kobo update' to restore the signed helper, or follow the source-build instructions in apps/flashcards/README.md. No import or transfer was started.".to_owned()
        } else {
            format!("Could not start the Flashcards importer: {error}")
        }
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("The Flashcards importer did not complete ({status}). Review its message above before retrying."))
    }
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    if arguments.first().map(String::as_str) == Some("push") {
        return push(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("add") {
        return add(&arguments[1..]);
    }
    let path = helper();
    let forwarded = helper_arguments(arguments)?;
    if arguments == ["status"] {
        println!("Helper: {}", path.display());
        run_helper(&path, &forwarded)?;
        return run_helper(&path, &["--notice".to_owned()]);
    }
    run_helper(&path, &forwarded)
}

#[derive(Debug, Eq, PartialEq)]
enum Target {
    Sim,
    Device(String),
}

fn parse_push(arguments: &[String]) -> Result<(&str, Target), String> {
    let mut file = None;
    let mut target = None;
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        if argument == "--sim" {
            if target.replace(Target::Sim).is_some() {
                return Err(USAGE.to_owned());
            }
            index += 1;
        } else if super::is_device_flag(argument) {
            let host = arguments.get(index + 1).ok_or_else(|| USAGE.to_owned())?;
            if !super::valid_device_host(host) {
                return Err("device host contains unsupported characters".to_owned());
            }
            if target.replace(Target::Device(host.clone())).is_some() {
                return Err(USAGE.to_owned());
            }
            index += 2;
        } else if argument.starts_with('-') || file.replace(argument).is_some() {
            return Err(USAGE.to_owned());
        } else {
            index += 1;
        }
    }
    match (file, target) {
        (Some(file), Some(target)) => Ok((file, target)),
        _ => Err(USAGE.to_owned()),
    }
}

/// Reads a collection and refuses anything that is not one before it goes
/// anywhere: an Anki package sent as it is would only fail on the reader,
/// where the owner can do nothing about it.
fn read_collection(path: &Path) -> Result<Vec<u8>, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    if metadata.len() > MAX_BUNDLE {
        return Err(format!(
            "{} exceeds the reader’s 32-bit file offset range (4 GiB).",
            path.display()
        ));
    }
    let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    if !bytes.starts_with(MAGIC) {
        let anki = Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("apkg") || extension.eq_ignore_ascii_case("colpkg")
            });
        return Err(if anki {
            format!(
                "{} is an Anki package. Import it first, then push the collection:\n  kobo flashcards import {} --merge collection.cobfc\n  kobo flashcards push collection.cobfc",
                path.display(),
                path.display()
            )
        } else {
            format!(
                "{} is not a Flashcards collection. Make one with kobo flashcards import.",
                path.display()
            )
        });
    }
    Ok(bytes)
}

/// Sends a collection over Wi-Fi, or into the simulator, in place of the
/// one the reader has. The reader studies one collection, so adding a deck
/// happens on the computer with `import --merge-into`; the grades the reader
/// has recorded live in their own file and are never touched.
fn push(arguments: &[String]) -> Result<(), String> {
    let (file, target) = parse_push(arguments)?;
    let bytes = read_collection(Path::new(file))?;
    let (size, grades) = deliver(&target, file, bytes)?;
    println!("Sent {file} to Flashcards.");
    println!(
        "On the reader: one collection of {}, and {} kept in its review log.",
        megabytes(size),
        match grades {
            1 => "1 grade".to_owned(),
            count => format!("{count} grades"),
        }
    );
    println!("Open Flashcards on your Kobo to choose decks and start a review.");
    Ok(())
}

fn import_notice(file: &str) -> String {
    let title = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Collection");
    serde_json::json!({
        "kind": "flashcards",
        "app": "flashcards",
        "heading": "Flashcards updated",
        "title": title.chars().take(100).collect::<String>(),
        "source": "Open Flashcards to choose decks",
    })
    .to_string()
}

fn deliver(target: &Target, file: &str, bytes: Vec<u8>) -> Result<(u64, usize), String> {
    let notice = import_notice(file);
    match target {
        Target::Sim => {
            let inbox = kobo_sim::simulated_notices_folder().join("inbox");
            fs::create_dir_all(&inbox).map_err(|e| format!("create notices inbox: {e}"))?;
            let report = push_local(&kobo_sim::simulated_data_root("flashcards"), &bytes)?;
            super::clip_delivery::announce(&inbox, "flashcards", &notice, "collection")?;
            Ok(report)
        }
        Target::Device(host) => push_remote(host, bytes, &notice),
    }
}

fn push_local(root: &Path, bytes: &[u8]) -> Result<(u64, usize), String> {
    fs::create_dir_all(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    let partial = root.join(format!(".{BUNDLE}.{}.writing", std::process::id()));
    fs::write(&partial, bytes).map_err(|error| format!("write {}: {error}", partial.display()))?;
    fs::rename(&partial, root.join(BUNDLE)).map_err(|error| {
        let _ = fs::remove_file(&partial);
        format!("publish {BUNDLE}: {error}")
    })?;
    let grades = fs::read(root.join(REVIEW_LOG))
        .map(|log| log.split(|byte| *byte == b'\n').skip(1).count())
        .unwrap_or(0);
    Ok((bytes.len() as u64, grades))
}

fn push_remote(host: &str, bytes: Vec<u8>, notice: &str) -> Result<(u64, usize), String> {
    let expected = bytes.len();
    let script = transfer_script(&bytes, notice, "INSERT_COLLECTION");
    // A large collection takes a while to cross Wi-Fi as base64.
    let timeout = super::REMOTE_COMMAND_TIMEOUT
        + Duration::from_secs(u64::try_from(bytes.len() / 200_000).unwrap_or(u64::MAX));
    let output = super::run_remote_shell_fed(
        &format!("root@{host}"),
        move |stdin| {
            let (header, footer) = script
                .split_once("INSERT_COLLECTION")
                .expect("collection placeholder");
            stdin.write_all(header.as_bytes())?;
            // Multiples of three keep intermediate chunks free of padding.
            for chunk in bytes.chunks(192 * 1024) {
                stdin.write_all(super::base64_encode(chunk).as_bytes())?;
                stdin.write_all(b"\n")?;
            }
            stdin.write_all(footer.as_bytes())
        },
        timeout,
    )
    .map_err(super::unreachable_device)?;
    if !output.status.success() {
        return Err(format!(
            "the reader refused the collection: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    transfer_report(&String::from_utf8_lossy(&output.stdout), expected)
}

fn transfer_report(report: &str, expected: usize) -> Result<(u64, usize), String> {
    let field = |name: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|value| value.trim().parse::<u64>().ok())
            .ok_or_else(|| "The reader did not confirm the Flashcards transfer.".to_owned())
    };
    let size = field("collection ")?;
    if usize::try_from(size) != Ok(expected) {
        return Err("The Flashcards collection on the reader has the wrong size.".to_owned());
    }
    Ok((
        size,
        usize::try_from(field("grades ")?).unwrap_or(usize::MAX),
    ))
}

#[cfg(test)]
fn push_script(bytes: &[u8], notice: &str) -> String {
    transfer_script(bytes, notice, &super::base64_encode(bytes))
}

fn transfer_script(bytes: &[u8], notice: &str, encoded: &str) -> String {
    let indexed = bytes.get(8..10) == Some(&5u16.to_le_bytes()[..]);
    let count = bytes.len();
    let digest = kobo_net::sha256::hex_digest(bytes);
    let inbox = super::clip_delivery::DEVICE_INBOX;
    let notice = super::base64_encode(notice.as_bytes());
    format!(
        r#"set -eu
root='{DEVICE_DATA}'
inbox='{inbox}'
if {indexed}; then
  manifest="$root/../../apps/flashcards/manifest.json"
  version=$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([0-9.]*\)".*/\1/p' "$manifest" 2>/dev/null | head -1)
  if ! echo "$version" | awk -F. 'NF==3 && ($1+0>0 || $2+0>2 || ($2+0==2 && $3+0>=23)) {{ ok=1 }} END {{ exit !ok }}'; then
    echo "Update Flashcards on your reader to version 0.2.23 or newer before importing this collection." >&2
    exit 1
  fi
fi
mkdir -p "$root" "$inbox"
partial="$root/.{BUNDLE}.$$.writing"
record="$inbox/.flashcards-$$.writing"
trap 'rm -f "$partial" "$record"' EXIT HUP INT TERM
base64 -d > "$partial" <<'KOBO_FLASHCARDS'
{encoded}
KOBO_FLASHCARDS
test "$(wc -c < "$partial")" = '{count}'
set -- $(sha256sum "$partial"); test "$1" = '{digest}'
chmod 600 "$partial"
printf '%s' '{notice}' | base64 -d > "$record"
mv -f "$partial" "$root/{BUNDLE}"
mv "$record" "$inbox/flashcards-$(date +%s)-$$.json"
sync
printf 'collection %s\n' "$(wc -c < "$root/{BUNDLE}")"
if test -f "$root/{REVIEW_LOG}"; then printf 'grades %s\n' "$(wc -l < "$root/{REVIEW_LOG}")"; else printf 'grades 0\n'; fi
"#
    )
}

/// The two kinds of Anki file a reader's collection can be made from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Package {
    /// Decks, added to what the reader already studies.
    Deck,
    /// A whole collection, in place of what the reader studies.
    Collection,
}

impl Package {
    fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("collection.apkg"))
        {
            Some(Self::Collection)
        } else if extension.eq_ignore_ascii_case("apkg") {
            Some(Self::Deck)
        } else if extension.eq_ignore_ascii_case("colpkg") {
            Some(Self::Collection)
        } else {
            None
        }
    }
}

/// Whether sending `file` replaces every deck on the reader, which is what
/// a whole Anki collection does.
pub(crate) fn replaces_every_deck(file: &str) -> bool {
    Package::of(Path::new(file)) == Some(Package::Collection)
}

/// What a window or a script is told, in place of the question a terminal
/// is asked, before a whole collection takes the place of every deck.
pub(crate) fn replacing_said(file: &str) -> String {
    format!(
        "{file} is a whole Anki collection, and sending it replaces every deck on the reader. \
         The grades the reader has recorded are kept. To add decks instead, export them from \
         Anki as .apkg files and send those."
    )
}

/// Asks before a whole collection replaces every deck on the reader.
///
/// A terminal is asked. A window or a script has nobody to answer, and is
/// told what would happen in words, without the commands a terminal would
/// use; `--replace` on the command line is how a script says yes.
pub(crate) fn replacing_is_agreed(file: &str) -> Result<bool, String> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        eprintln!("Add --replace to send it anyway.");
        return Err(crate::console::unsupported(replacing_said(file)));
    }
    print!("{} Replace them? [y/N] ", replacing_said(file));
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|error| format!("read the answer: {error}"))?;
    if super::confirmation_answer(&answer) {
        Ok(true)
    } else {
        println!("Nothing was sent.");
        Ok(false)
    }
}

/// Puts an Anki file into the collection the reader studies, in one step.
///
/// The reader holds one collection, and the importer only ever writes a
/// whole one. So adding a deck used to be three commands and a USB cable,
/// and `kobo send` and the window's Import Deck turned every deck away with
/// those commands as the error. Here the collection the reader has is read
/// back over Wi-Fi, the deck is merged into it on this computer, and the
/// result goes back the way `push` sends one. The grades live in their own
/// file on the reader and are never touched.
fn add(arguments: &[String]) -> Result<(), String> {
    let replace = arguments.iter().any(|argument| argument == "--replace");
    let rest = arguments
        .iter()
        .filter(|argument| *argument != "--replace")
        .cloned()
        .collect::<Vec<_>>();
    let (file, target) = parse_push(&rest)?;
    let deck = Path::new(file);
    let package = Package::of(deck).ok_or_else(|| {
        format!("{file} is not an Anki deck. Flashcards takes .apkg decks and .colpkg collections.")
    })?;
    if package == Package::Collection && !replace {
        return Err(crate::console::usage(format!(
            "{}\n  kobo flashcards add {file} --replace",
            replacing_said(file)
        )));
    }
    if !deck.is_file() {
        return Err(format!("{file} is not a file on this computer."));
    }
    let work = std::env::temp_dir().join(format!("kobo-flashcards-add-{}", std::process::id()));
    fs::create_dir_all(&work).map_err(|error| format!("create {}: {error}", work.display()))?;
    let added = add_through(deck, file, package, &target, &work);
    let _ = fs::remove_dir_all(&work);
    let (size, grades, merged) = added?;
    println!(
        "On the reader: one collection of {}, and {} kept in its review log.",
        megabytes(size),
        match grades {
            1 => "1 grade".to_owned(),
            count => format!("{count} grades"),
        }
    );
    if let Some(merged) = merged {
        println!("{merged}");
    }
    println!("Open Flashcards on your Kobo to choose decks and start a review.");
    Ok(())
}

fn add_through(
    deck: &Path,
    file: &str,
    package: Package,
    target: &Target,
    work: &Path,
) -> Result<(u64, usize, Option<String>), String> {
    let existing = match package {
        Package::Deck => match target {
            Target::Sim => read_local(&kobo_sim::simulated_data_root("flashcards").join(BUNDLE))?,
            Target::Device(host) => read_remote(host)?,
        },
        Package::Collection => None,
    };
    let existing = match existing {
        Some(bytes) => {
            let path = work.join("on-the-reader.cobfc");
            fs::write(&path, bytes)
                .map_err(|error| format!("write {}: {error}", path.display()))?;
            Some(path)
        }
        None => None,
    };
    let made = work.join(BUNDLE);
    let arguments = import_arguments(deck, package, &made, existing.as_deref());
    let merged = run_import(&helper(), &arguments, file)?;
    let bytes = read_collection(&made)?;
    let (size, grades) = deliver(target, file, bytes)?;
    Ok((size, grades, merged))
}

/// The importer's arguments: a deck merged into the reader's collection
/// when it has one, or a whole collection made new.
fn import_arguments(
    deck: &Path,
    package: Package,
    made: &Path,
    existing: Option<&Path>,
) -> Vec<String> {
    let mut arguments = vec![
        "import".to_owned(),
        deck.display().to_string(),
        match package {
            Package::Deck => "--merge".to_owned(),
            Package::Collection => "--replace".to_owned(),
        },
        made.display().to_string(),
    ];
    if let (Package::Deck, Some(existing)) = (package, existing) {
        arguments.push("--merge-into".to_owned());
        arguments.push(existing.display().to_string());
    }
    arguments
}

/// Runs the importer with its words kept, so that what it refused is said
/// as the owner would put it rather than as the importer's own report, and
/// what a merge left as the reader had it can be said once the deck is sent.
fn run_import(path: &Path, arguments: &[String], file: &str) -> Result<Option<String>, String> {
    let output = Command::new(path).args(arguments).output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "The Flashcards importer is not installed or is missing from this host installation. Run 'kobo update' to restore the signed helper. Nothing was sent.".to_owned()
        } else {
            format!("Could not start the Flashcards importer: {error}")
        }
    })?;
    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines = stdout
            .lines()
            .filter(|line| line.starts_with("Flashcards: ") || line.starts_with("Study note: "))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        lines.extend(merge_said(&stdout));
        return Ok((!lines.is_empty()).then(|| lines.join("\n")));
    }
    Err(import_refusal(
        file,
        &String::from_utf8_lossy(&output.stderr),
        &String::from_utf8_lossy(&output.stdout),
    ))
}

fn import_refusal(file: &str, stderr: &str, stdout: &str) -> String {
    if stderr.contains("identifier conflict") {
        return format!(
            "The cards in {file} are already in the collection on the reader, so nothing was sent."
        );
    }
    if stderr.contains("bundle has too many or too-large media")
        || stderr.contains("rendered media payload")
        || stderr.contains("bundle exceeds")
    {
        return "The combined collection is too large for this Kobo. Export a smaller subdeck in Anki and try again. Your Kobo is unchanged.".to_owned();
    }
    let said = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("it stopped without saying why");
    let said = said
        .trim_start_matches("flashcards-import: ")
        .trim_start_matches("unsupported package: ")
        .trim_end_matches('.');
    let name = Path::new(file)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(file);
    format!("Couldn’t import {name}. {said}. Nothing was sent.")
}

/// The importer's one line on what a merge left as the reader had it or
/// renumbered, as a sentence. Cards already on the reader are the common
/// case, and without it a deck sent twice would look like it went missing.
fn merge_said(stdout: &str) -> Option<String> {
    let said = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("merged: "))?;
    let mut letters = said.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// The collection the simulator holds, when it holds one.
fn read_local(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => checked_existing(bytes).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

/// The collection the reader holds, read back over Wi-Fi, when it holds one.
fn read_remote(host: &str) -> Result<Option<Vec<u8>>, String> {
    // Reading an existing indexed collection can take several minutes over Wi-Fi.
    let timeout = super::REMOTE_COMMAND_TIMEOUT + Duration::from_secs(3600);
    let output = super::run_remote_shell(&format!("root@{host}"), &read_script(), timeout)
        .map_err(super::unreachable_device)?;
    if !output.status.success() {
        return Err(format!(
            "the reader would not give its collection back: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    parse_read(&String::from_utf8_lossy(&output.stdout))
}

fn read_script() -> String {
    format!(
        "set -eu\nf='{DEVICE_DATA}/{BUNDLE}'\nif test -f \"$f\"; then\n  test \"$(wc -c < \"$f\")\" -le {MAX_BUNDLE}\n  printf 'present\\n'\n  base64 < \"$f\"\nelse\n  printf 'absent\\n'\nfi\n"
    )
}

fn parse_read(said: &str) -> Result<Option<Vec<u8>>, String> {
    let (first, rest) = said.split_once('\n').unwrap_or((said, ""));
    match first.trim() {
        "absent" => Ok(None),
        "present" => {
            let bytes = super::frame::base64_decode(rest).map_err(|_| {
                "the collection on the reader came back damaged, so nothing was sent. Try again."
                    .to_owned()
            })?;
            checked_existing(bytes).map(Some)
        }
        _ => Err(
            "the reader did not say whether it has a collection, so nothing was sent.".to_owned(),
        ),
    }
}

/// A collection that is not one is not merged into: the deck would go to
/// the reader on top of something it cannot open.
fn checked_existing(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.starts_with(MAGIC) {
        Ok(bytes)
    } else {
        Err("The collection on the reader cannot be read, so the deck was not added to it. Sending a whole Anki collection (.colpkg) starts it again.".to_owned())
    }
}

fn megabytes(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        #[allow(
            clippy::cast_precision_loss,
            reason = "32-bit shelf lengths are exact in f64"
        )]
        let megabytes = bytes as f64 / (1024.0 * 1024.0);
        format!("{megabytes:.1} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn merge_preserves_paths_and_existing_collection_arguments() {
        let values = args(&[
            "import",
            "deck with spaces.apkg",
            "--merge",
            "new.cobfc",
            "--merge-into",
            "existing.cobfc",
        ]);
        assert_eq!(helper_arguments(&values).unwrap(), values);
    }

    #[test]
    fn legacy_output_spelling_never_implies_collection_replacement() {
        assert_eq!(
            helper_arguments(&args(&["import", "deck.apkg", "--out", "deck.cobfc"])).unwrap(),
            args(&["import", "deck.apkg", "--merge", "deck.cobfc"])
        );
        assert!(helper_arguments(&args(&[
            "import",
            "collection.colpkg",
            "--out",
            "deck.cobfc"
        ]))
        .is_err());
    }

    #[test]
    fn missing_helper_has_actionable_guidance() {
        let error = run_helper(
            Path::new("/nonexistent-cobalt-test/flashcards-import"),
            &args(&["--notice"]),
        )
        .unwrap_err();
        assert!(error.contains("not installed"));
        assert!(error.contains("No import or transfer was started"));
    }

    #[test]
    fn push_takes_one_collection_and_one_reader_in_any_order() {
        assert_eq!(
            parse_push(&args(&["deck.cobfc", "--sim"])).unwrap(),
            ("deck.cobfc", Target::Sim)
        );
        assert_eq!(
            parse_push(&args(&["--device", "10.0.0.2", "deck.cobfc"])).unwrap(),
            ("deck.cobfc", Target::Device("10.0.0.2".to_owned()))
        );
        assert!(parse_push(&args(&["deck.cobfc"])).is_err());
        assert!(parse_push(&args(&["a.cobfc", "b.cobfc", "--sim"])).is_err());
        assert!(parse_push(&args(&["deck.cobfc", "--sim", "--device", "10.0.0.2"])).is_err());
    }

    #[test]
    fn an_anki_package_is_turned_away_with_the_import_command() {
        let root = std::env::temp_dir().join(format!("flashcards-push-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let package = root.join("Spanish.apkg");
        fs::write(&package, b"PK\x03\x04").unwrap();
        let error = read_collection(&package).unwrap_err();
        assert!(error.contains("kobo flashcards import"), "{error}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_push_replaces_the_collection_and_keeps_the_grades() {
        let root = std::env::temp_dir().join(format!("flashcards-sim-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(REVIEW_LOG), b"{}\n{}\n").unwrap();
        fs::write(root.join(BUNDLE), b"CBFLASH\0old").unwrap();
        let (size, grades) = push_local(&root, b"CBFLASH\0newer").unwrap();
        assert_eq!((size, grades), (13, 2));
        assert_eq!(fs::read(root.join(BUNDLE)).unwrap(), b"CBFLASH\0newer");
        assert_eq!(fs::read(root.join(REVIEW_LOG)).unwrap(), b"{}\n{}\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_successful_shell_exit_without_a_complete_transfer_report_is_not_delivery() {
        assert!(transfer_report("", 10).is_err());
        assert!(transfer_report("collection 9\ngrades 1\n", 10).is_err());
        assert_eq!(
            transfer_report("collection 10\ngrades 1\n", 10),
            Ok((10, 1))
        );
    }

    #[test]
    fn the_device_script_checks_the_bytes_and_leaves_the_review_log_alone() {
        let notice = import_notice("/tmp/Reader's Spanish.apkg");
        let record: serde_json::Value = serde_json::from_str(&notice).unwrap();
        assert_eq!(record["app"], "flashcards");
        assert_eq!(record["title"], "Reader's Spanish");
        let script = push_script(b"CBFLASH\0bundle", &notice);
        assert!(!script.contains("Reader's Spanish"));
        assert!(
            script.find(r#"mv -f "$partial""#).unwrap() < script.find(r#"mv "$record""#).unwrap()
        );
        assert!(script.contains("sha256sum"));
        assert!(script.contains("mv -f \"$partial\" \"$root/collection.cobfc\""));
        assert!(!script.contains("rm -f \"$root/cobalt-review-log"));
        assert!(script.contains("wc -l < \"$root/cobalt-review-log.ndjson\""));
    }

    #[test]
    fn a_deck_is_merged_into_the_readers_collection_and_a_collection_replaces_it() {
        let made = Path::new("work").join("collection.cobfc");
        let existing = Path::new("work").join("on-the-reader.cobfc");
        assert_eq!(
            import_arguments(Path::new("Art.apkg"), Package::Deck, &made, Some(&existing)),
            args(&[
                "import",
                "Art.apkg",
                "--merge",
                &made.display().to_string(),
                "--merge-into",
                &existing.display().to_string(),
            ])
        );
        assert_eq!(
            import_arguments(Path::new("Art.apkg"), Package::Deck, &made, None),
            args(&["import", "Art.apkg", "--merge", &made.display().to_string()])
        );
        assert_eq!(
            import_arguments(
                Path::new("All.colpkg"),
                Package::Collection,
                &made,
                Some(&existing)
            ),
            args(&[
                "import",
                "All.colpkg",
                "--replace",
                &made.display().to_string()
            ])
        );
    }

    #[test]
    fn a_whole_collection_is_not_sent_without_replace() {
        let error = add(&args(&["All.colpkg", "--sim"])).unwrap_err();
        assert!(error.contains("replaces every deck"), "{error}");
        assert!(replaces_every_deck("All.COLPKG"));
        assert!(replaces_every_deck("/tmp/Collection.apkg"));
        assert!(!replaces_every_deck("Art.apkg"));
        assert!(add(&args(&["notes.txt", "--sim"])).is_err());
    }

    #[test]
    fn the_reader_says_whether_it_has_a_collection_before_sending_it() {
        assert_eq!(parse_read("absent\n").unwrap(), None);
        let encoded = super::super::base64_encode(b"CBFLASH\0bundle");
        assert_eq!(
            parse_read(&format!("present\n{encoded}\n")).unwrap(),
            Some(b"CBFLASH\0bundle".to_vec())
        );
        let damaged = super::super::base64_encode(b"PK\x03\x04");
        assert!(parse_read(&format!("present\n{damaged}\n")).is_err());
        assert!(parse_read("").is_err());
        let script = read_script();
        assert!(script.contains("/mnt/onboard/.adds/cobalt/data/flashcards/collection.cobfc"));
        assert!(script.contains("base64 <"));
    }

    #[test]
    fn a_deck_already_on_the_reader_is_said_plainly_and_other_refusals_keep_the_importers_reason() {
        let already = import_refusal(
            "Art.apkg",
            "error: invalid package: APKG card identifier conflict: existing cards are never overwritten or deduplicated\n",
            "",
        );
        assert_eq!(
            already,
            "The cards in Art.apkg are already in the collection on the reader, so nothing was sent."
        );
        let other = import_refusal("Art.apkg", "error: not a zip archive\n\n", "");
        assert!(other.contains("not a zip archive"), "{other}");
        assert!(!other.contains("kobo "), "{other}");
    }

    /// The whole step against a folder standing in for the reader, with a
    /// stand-in importer that records what it was asked and writes a
    /// collection.
    #[cfg(unix)]
    #[test]
    fn adding_a_deck_merges_it_into_the_collection_already_there_and_keeps_the_grades() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("flashcards-add-{}", std::process::id()));
        let reader = root.join("reader");
        let work = root.join("work");
        fs::create_dir_all(&reader).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(reader.join(BUNDLE), b"CBFLASH\0old").unwrap();
        fs::write(reader.join(REVIEW_LOG), b"{}\n{}\n").unwrap();
        let asked = root.join("asked");
        let importer = root.join("flashcards-import");
        fs::write(
            &importer,
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\nprintf 'CBFLASH\\0merged' > \"$4\"\necho 'merged: 3 cards were already on the reader and left as they were.'\n",
                asked.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&importer, fs::Permissions::from_mode(0o755)).unwrap();
        let deck = root.join("Art.apkg");
        fs::write(&deck, b"PK\x03\x04").unwrap();

        let existing = read_local(&reader.join(BUNDLE)).unwrap().unwrap();
        let on_reader = work.join("on-the-reader.cobfc");
        fs::write(&on_reader, existing).unwrap();
        let made = work.join(BUNDLE);
        let merged = run_import(
            &importer,
            &import_arguments(&deck, Package::Deck, &made, Some(&on_reader)),
            "Art.apkg",
        )
        .unwrap();
        assert_eq!(
            merged.as_deref(),
            Some("3 cards were already on the reader and left as they were.")
        );
        let (_, grades) = push_local(&reader, &read_collection(&made).unwrap()).unwrap();

        let asked = fs::read_to_string(asked).unwrap();
        assert!(asked.contains("--merge-into"), "{asked}");
        assert_eq!(fs::read(reader.join(BUNDLE)).unwrap(), b"CBFLASH\0merged");
        assert_eq!(grades, 2);
        assert!(read_local(&root.join("nothing-here")).unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn what_a_merge_left_as_the_reader_had_it_is_one_sentence_and_absent_when_it_left_nothing() {
        let stdout = "imported apkg: 3 notes\nbundle sha256: abc\nmerged: the reader's settings were kept for 1 deck options preset that shares an id with the reader's.\n";
        assert_eq!(
            merge_said(stdout).as_deref(),
            Some("The reader's settings were kept for 1 deck options preset that shares an id with the reader's.")
        );
        assert_eq!(
            merge_said("imported apkg: 3 notes\nbundle sha256: abc\n"),
            None
        );
    }

    #[test]
    fn status_uses_the_helpers_own_version() {
        assert_eq!(
            helper_arguments(&args(&["status"])).unwrap(),
            args(&["--version"])
        );
    }
}
