//! `kobo apps` for a reader on Wi-Fi: list, install, update and remove apps
//! without the cable.
//!
//! Over USB this computer runs the Store's transaction itself, against the
//! card mounted here. Over Wi-Fi there is no card to mount, and a second
//! installer that copied files in over SSH would be a second set of rules
//! for what may run on the reader. So this asks the reader to do it, with
//! `kobod --apps`: the reader fetches the signed catalog for its own
//! channel, checks it and each package against the key built into its own
//! Cobalt, and swaps the app in with the transaction its Store uses. The
//! only things that travel from here are a verb and an app id. The login is
//! the one `kobo pair` and `kobo setup` saved, the same one sending a book
//! uses.
//!
//! A reader whose Cobalt predates `kobod --apps` answers with its usage.
//! That is said as what it is, a Cobalt to update, and `installed` still
//! answers from what the reader's shell can see, which every release has.

use std::fmt::Write as _;
use std::time::Duration;

use kobo_protocol::AppInfo;
use serde_json::{json, Value};

use super::usb::{self, Outcome};
use crate::console::{self, Console};

/// Where the reader keeps everything Cobalt owns.
const ROOT: &str = crate::connect::INSTALL_DIRECTORY;

/// Long enough for a reader that has just woken to answer, short enough
/// that a window asking it is not left waiting on one that will not.
const ASK_TIMEOUT: Duration = Duration::from_secs(45);

/// A catalog is fetched by the reader over its own Wi-Fi, which on a Clara
/// is slower than this computer's by some way.
const CATALOG_TIMEOUT: Duration = Duration::from_secs(120);

/// A package of several megabytes, fetched and hashed on a single core.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// What installing an app needs beyond its own bytes, as the window counts
/// it for a reader on a cable.
const ROOM_TO_SPARE: u64 = 256 * 1024;

/// What the reader's shell is asked when its Cobalt cannot answer
/// `kobod --apps`.
///
/// An app installed from the Store has its program at
/// `apps/ID/bin/kobo-ID`. An app that comes with Cobalt has it at
/// `bin/kobo-ID`, and a marker `apps/ID.uninstalled` when the owner removed
/// it. Each is printed as `app ID`, and the release as `version X`, so the
/// answer is read line by line with nothing left to interpretation.
fn script() -> String {
    format!(
        "root={ROOT}\n\
         [ -f \"$root/VERSION\" ] || {{ echo none; exit 0; }}\n\
         echo \"version $(cat \"$root/VERSION\")\"\n\
         for program in \"$root\"/apps/*/bin/kobo-*; do\n\
         \x20 [ -f \"$program\" ] || continue\n\
         \x20 id=${{program##*/kobo-}}\n\
         \x20 [ \"$program\" = \"$root/apps/$id/bin/kobo-$id\" ] && echo \"app $id\"\n\
         done\n\
         for program in \"$root\"/bin/kobo-*; do\n\
         \x20 [ -f \"$program\" ] || continue\n\
         \x20 id=${{program##*/kobo-}}\n\
         \x20 [ -e \"$root/apps/$id.uninstalled\" ] || echo \"app $id\"\n\
         done\n"
    )
}

/// What the reader's shell said, read.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Installed {
    /// The Cobalt release on the reader, or nothing when Cobalt is not there.
    pub version: Option<String>,
    /// Every app id it has, sorted, each once.
    pub apps: Vec<String>,
}

/// Reads the answer to [`script`], keeping only ids an app could have, so a
/// stray file on the card cannot put a name on a window.
pub fn read(said: &str) -> Installed {
    let mut installed = Installed::default();
    for line in said.lines() {
        if let Some(version) = line.strip_prefix("version ") {
            let version = version.trim();
            if !version.is_empty() && !version.chars().any(char::is_control) {
                installed.version = Some(version.to_owned());
            }
        } else if let Some(id) = line.strip_prefix("app ") {
            if kobo_protocol::valid_app_id(id) {
                installed.apps.push(id.to_owned());
            }
        }
    }
    installed.apps.sort();
    installed.apps.dedup();
    installed
}

/// The answer as `--json` prints it from the shell alone. The window's app
/// panels read `cobalt_version` and `apps`, a list of ids, and every answer
/// to `installed` over Wi-Fi keeps those two as they are.
pub fn installed_json(installed: &Installed) -> Value {
    json!({
        "cobalt_version": installed.version,
        "apps": installed.apps,
    })
}

/// Whether this command line asks a reader over Wi-Fi rather than one on the
/// cable. `--reader NAME` has become `--device ADDRESS` by the time it gets
/// here.
pub fn wanted(verb: &str, arguments: &[String]) -> bool {
    usb::handles(verb)
        && arguments
            .iter()
            .any(|argument| crate::is_device_flag(argument))
}

/// The saved reader to ask when a line names no reader and none is on the
/// cable, as the line with `--device ADDRESS` added to it.
///
/// A reader on the cable always wins, because that is what these verbs did
/// before they worked over Wi-Fi and what somebody who just plugged one in
/// means. With nothing plugged in, the reader `kobo pair` or `kobo setup`
/// saved is the one asked, as every other command that acts on a reader
/// does, and the line says which.
pub fn default_target(arguments: &[String]) -> Option<Vec<String>> {
    let settled = arguments.iter().any(|argument| {
        crate::is_device_flag(argument) || matches!(argument.as_str(), "--volume" | "-v")
    });
    if settled || !crate::setup::mounted_readers().is_empty() {
        return None;
    }
    let address = match crate::targets::configured_default()? {
        crate::targets::DefaultReader::Address(address) => {
            eprintln!(
                "Nothing is plugged in, so using the reader at {address} ({}).",
                crate::targets::READER_VARIABLE
            );
            address
        }
        crate::targets::DefaultReader::Nickname(name) => {
            let address = crate::targets::resolve_nickname(&name).ok()?;
            if crate::cable::is_host(&address) {
                // Plugged in and running Cobalt, so not showing as a drive
                // and reached down the cable link. "Nothing is plugged in"
                // would be untrue of it.
                eprintln!("Using your saved reader \"{name}\" on the cable.");
            } else {
                eprintln!(
                    "Nothing is plugged in, so using your saved reader \"{name}\" at {address}."
                );
            }
            address
        }
    };
    let mut line = arguments.to_vec();
    line.push("--device".to_owned());
    line.push(address);
    Some(line)
}

/// How a command line asked.
#[derive(Debug, Default, Eq, PartialEq)]
struct Options {
    host: String,
    json: bool,
    names: Vec<String>,
}

fn parse(verb: &str, arguments: &[String]) -> Result<Options, String> {
    let mut host = None;
    let mut options = Options::default();
    let mut words = arguments.iter();
    let spelled = || {
        console::usage(format!(
            "kobo apps {verb} {}--reader NAME | --device IP [--json]",
            match verb {
                "install" => "APP... ",
                "remove" => "APP ",
                _ => "",
            }
        ))
    };
    while let Some(word) = words.next() {
        match word.as_str() {
            flag if crate::is_device_flag(flag) && host.is_none() => {
                let value = words
                    .next()
                    .ok_or_else(|| console::usage("--device takes a host"))?;
                if !crate::valid_device_host(value) {
                    return Err(console::usage(
                        "device host contains unsupported characters",
                    ));
                }
                host = Some(value.clone());
            }
            "--json" => options.json = true,
            flag if flag.starts_with('-') => return Err(spelled()),
            name => options.names.push(name.to_owned()),
        }
    }
    let wrong = match verb {
        "install" | "remove" => options.names.is_empty(),
        _ => !options.names.is_empty(),
    };
    if wrong {
        return Err(spelled());
    }
    options.host = host.ok_or_else(|| console::usage("--device takes a host"))?;
    Ok(options)
}

/// What one `kobod --apps` call came back with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Said {
    stdout: String,
    stderr: String,
}

/// What the reader's answer comes to.
#[derive(Clone, Debug, PartialEq)]
enum Answer {
    /// It did what was asked, and this is what it said.
    Done(Value),
    /// It did not, for a reason of this kind, in its own words.
    Refused { trouble: String, error: String },
    /// Its Cobalt is from before `kobod --apps`.
    Older,
    /// It has no Cobalt on it to ask.
    Missing,
}

fn answer(said: &Said) -> Answer {
    let last = said
        .stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .and_then(|line| serde_json::from_str::<Value>(line).ok());
    if let Some(value) = last {
        return match value.get("trouble").and_then(Value::as_str) {
            Some(trouble) => Answer::Refused {
                trouble: trouble.to_owned(),
                error: value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            None => Answer::Done(value),
        };
    }
    if said.stderr.contains("usage: kobod") {
        return Answer::Older;
    }
    if said.stderr.contains("kobod: not found") || said.stderr.contains("No such file") {
        return Answer::Missing;
    }
    Answer::Refused {
        trouble: "other".to_owned(),
        error: said.stderr.trim().to_owned(),
    }
}

/// The reader's own words as a sentence: a capital and a full stop.
fn sentence(words: &str) -> String {
    let words = words.trim().trim_end_matches('.');
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        format!("{}{}.", first.to_uppercase(), letters.as_str())
    })
}

/// What a refusal says to the owner. The kinds that have something to do
/// about them say it; the rest are the reader's own words.
fn refusal(host: &str, trouble: &str, error: &str) -> String {
    let place = crate::cable::place(host);
    match trouble {
        "unreachable" => format!(
            "The reader {place} could not reach the app catalog. Check that its Wi-Fi \
             reaches the internet, and try again."
        ),
        "integrity" => "What the reader downloaded does not match its published signature \
                        and digest, so nothing was changed. Try again; if it keeps happening, \
                        report it."
            .to_owned(),
        "too_old" => format!(
            "{} Update Cobalt on the reader first, from its Settings.",
            sentence(error)
        ),
        "write" => format!(
            "{} Check that the reader has free space, and try again.",
            sentence(error)
        ),
        _ => sentence(error),
    }
}

/// Asks the reader at `host` one `kobod --apps` question, over the saved
/// login, and reads its answer.
fn ask(host: &str, words: &[&str], timeout: Duration) -> Result<Answer, String> {
    let place = crate::cable::place(host);
    // Every word is a fixed verb or an id `valid_app_id` let through, so
    // none of them can be anything but one argument to the reader's shell.
    let quoted = words
        .iter()
        .map(|word| format!("'{word}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!("exec '{ROOT}/bin/kobod' --apps {quoted}\n");
    let output = crate::panel::run_remote_shell_waking(&format!("root@{host}"), &script, timeout)
        .map_err(crate::unreachable_device)?;
    if output.status.code() == Some(255) {
        return Err(crate::unreachable_device(crate::remote_shell_error(
            format!("The reader {place} did not answer"),
            &output.stdout,
            &output.stderr,
        )));
    }
    Ok(answer(&Said {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }))
}

/// The version of the app `id` on the reader at `host`, or nothing when the
/// app is not there or the reader cannot say.
///
/// For a send that needs an app new enough to show what is being sent. A
/// reader that does not answer is left to the send itself, which says so in
/// its own words.
pub(crate) fn version_on(host: &str, id: &str) -> Option<String> {
    let answer = ask(host, &["installed"], ASK_TIMEOUT).ok()?;
    let value = done(host, answer).ok()?;
    listed(&value)
        .into_iter()
        .find(|(app, _)| app.id == id)
        .map(|(app, _)| app.installed_version.unwrap_or(app.version))
}

/// The answer to a question that must be done, or the sentence that says
/// why it is not.
fn done(host: &str, answer: Answer) -> Result<Value, String> {
    let place = crate::cable::place(host);
    match answer {
        Answer::Done(value) => Ok(value),
        Answer::Refused { trouble, error } => Err(refusal(host, &trouble, &error)),
        // Neither is a reader that could not be reached, so neither is said
        // as one: the window would tell the owner to wake a reader that
        // answered.
        Answer::Older => Err(format!(
            "The Cobalt on the reader {place} is too old to change its apps over Wi-Fi. \
             Update Cobalt from the reader's Settings, or plug the reader in and run this \
             again."
        )),
        Answer::Missing => Err(format!(
            "Cobalt is not installed on the reader {place}. Install it first: kobo setup"
        )),
    }
}

/// One app as the reader described it, in the type the cable's verbs use,
/// so the same name matching and the same sentences serve both.
fn app_from(value: &Value) -> Option<AppInfo> {
    let text = |field: &str| {
        value
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let id = text("id");
    if !kobo_protocol::valid_app_id(&id) {
        return None;
    }
    Some(AppInfo {
        title: Some(text("title"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| id.clone()),
        label: text("label"),
        summary: text("summary"),
        version: text("version"),
        minimum_cobalt_version: text("minimum_cobalt_version"),
        glyph: kobo_ui::Glyph::default(),
        capabilities: value
            .get("capabilities")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        installed_version: value
            .get("installed_version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        id,
    })
}

/// The apps in a reader's answer, each kept with what it said of it.
fn listed(value: &Value) -> Vec<(AppInfo, Value)> {
    value
        .get("apps")
        .and_then(Value::as_array)
        .map(|apps| {
            apps.iter()
                .filter_map(|entry| app_from(entry).map(|app| (app, entry.clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// The reader an answer is about, as this command prints it.
fn reader_json(host: &str, value: &Value) -> Value {
    let reader = value.get("reader").cloned().unwrap_or_else(|| json!({}));
    json!({
        "device": host,
        "cobalt_version": reader.get("cobalt_version"),
        "channel": reader.get("channel"),
        "free_bytes": reader.get("free_bytes"),
    })
}

fn cobalt_of(value: &Value) -> String {
    value
        .pointer("/reader/cobalt_version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned()
}

fn free_of(value: &Value) -> Option<u64> {
    value.pointer("/reader/free_bytes").and_then(Value::as_u64)
}

/// Whether an app of `bytes` fits in `free`, with the room an install takes
/// beside it. Unknown when either is.
fn fits(bytes: Option<u64>, free: Option<u64>) -> Option<bool> {
    bytes
        .zip(free)
        .map(|(bytes, free)| bytes.saturating_add(ROOM_TO_SPARE) <= free)
}

/// Each entry as the window reads it, with whether it fits on the card.
fn entries_json(value: &Value) -> Vec<Value> {
    let free = free_of(value);
    listed(value)
        .into_iter()
        .map(|(_, mut entry)| {
            let bytes = entry.get("bytes").and_then(Value::as_u64);
            entry["fits"] = json!(fits(bytes, free));
            entry
        })
        .collect()
}

/// What a verb produced: the text a person reads, the object a script
/// reads, and how many of the apps asked for failed.
#[derive(Debug, Default)]
struct Reply {
    text: String,
    data: Value,
    failed: usize,
}

/// `kobo apps VERB --device ADDRESS`.
///
/// # Errors
///
/// When the reader cannot be reached, cannot answer, or refuses.
pub fn command(verb: &str, arguments: &[String]) -> Result<(), String> {
    let options = parse(verb, arguments)?;
    let host = options.host.clone();
    let reply = run(verb, &options, |words, timeout| ask(&host, words, timeout))?;
    if options.json {
        Console::print_json(&format!("apps {verb}"), &reply.data);
    } else {
        print!("{}", reply.text);
    }
    let requested = reply.data["results"]
        .as_array()
        .map_or(options.names.len(), Vec::len);
    match (reply.failed, requested) {
        (0, _) => Ok(()),
        (_, 1) => Err("the app was not installed".to_owned()),
        (failed, asked) => Err(format!("{failed} of {asked} apps were not installed")),
    }
}

/// One verb, with the reader supplied, so all of it runs in a test.
fn run(
    verb: &str,
    options: &Options,
    mut ask: impl FnMut(&[&str], Duration) -> Result<Answer, String>,
) -> Result<Reply, String> {
    let host = options.host.as_str();
    match verb {
        "installed" => installed(host, &mut ask),
        "available" => {
            let value = done(host, ask(&["available"], CATALOG_TIMEOUT)?)?;
            Ok(available(host, &value))
        }
        "install" => install(host, Some(&options.names), &mut ask),
        "update-all" => install(host, None, &mut ask),
        // Joined, so `kobo apps remove music stand` works unquoted, as it
        // does over the cable.
        "remove" => remove(host, &options.names.join(" "), &mut ask),
        other => Err(console::usage(format!("kobo apps has no verb '{other}'"))),
    }
}

fn installed(
    host: &str,
    ask: &mut impl FnMut(&[&str], Duration) -> Result<Answer, String>,
) -> Result<Reply, String> {
    let place = crate::cable::place(host);
    let answer = ask(&["installed"], ASK_TIMEOUT)?;
    if answer == Answer::Older {
        return installed_from_shell(host);
    }
    let value = done(host, answer)?;
    let apps = listed(&value);
    let mut text = format!("On the reader {place} (Cobalt {}):\n\n", cobalt_of(&value));
    if apps.is_empty() {
        text.push_str("No apps are installed.\n");
    }
    for (app, _) in &apps {
        let _ = writeln!(
            text,
            "  {} ({}) {}",
            super::plain(&app.title),
            app.id,
            app.installed_version.as_deref().unwrap_or(&app.version)
        );
    }
    let _ = writeln!(
        text,
        "\nUpdates and more apps: kobo apps available --device {host}"
    );
    let data = json!({
        "cobalt_version": value.pointer("/reader/cobalt_version"),
        "apps": apps.iter().map(|(app, _)| app.id.clone()).collect::<Vec<_>>(),
        "reader": reader_json(host, &value),
        "entries": entries_json(&value),
    });
    Ok(Reply {
        text,
        data,
        failed: 0,
    })
}

/// `installed` for a reader whose Cobalt cannot answer `kobod --apps`: the
/// ids of the programs in place, with no signature checked.
fn installed_from_shell(host: &str) -> Result<Reply, String> {
    let place = crate::cable::place(host);
    let output = crate::run_remote_shell(&format!("root@{host}"), &script(), ASK_TIMEOUT)
        .map_err(crate::unreachable_device)?;
    if !output.status.success() {
        return Err(crate::unreachable_if_ssh_gave_up(
            crate::remote_shell_error(
                format!("Asking {host} for its apps exited with {}", output.status),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ));
    }
    let installed = read(&String::from_utf8_lossy(&output.stdout));
    let Some(version) = &installed.version else {
        return Err(console::target(format!(
            "Cobalt is not installed on the reader {place}. Install it first: kobo setup"
        )));
    };
    let mut text = format!("Cobalt {version}\n");
    for app in &installed.apps {
        let _ = writeln!(text, "{app}");
    }
    Ok(Reply {
        text,
        data: installed_json(&installed),
        failed: 0,
    })
}

fn runs(app: &AppInfo, cobalt: &str) -> bool {
    kobo_app_store::cobalt_version_at_least(cobalt, &app.minimum_cobalt_version)
}

fn available(host: &str, value: &Value) -> Reply {
    let place = crate::cable::place(host);
    let cobalt = cobalt_of(value);
    let channel = value
        .pointer("/reader/channel")
        .and_then(Value::as_str)
        .unwrap_or("stable");
    let mut text =
        format!("Published for the reader {place} (Cobalt {cobalt}, {channel} catalog):\n\n");
    for (app, _) in listed(value) {
        let mut line = format!("{} ({}) {}", super::plain(&app.title), app.id, app.version);
        match &app.installed_version {
            Some(installed) if app.has_update() => {
                let _ = write!(line, ", update from {installed}");
            }
            Some(installed) if *installed == app.version => line.push_str(", installed"),
            Some(installed) => {
                let _ = write!(line, ", reader has {installed}");
            }
            None => {}
        }
        if !runs(&app, &cobalt) {
            let _ = write!(
                line,
                ", needs Cobalt {} or newer",
                app.minimum_cobalt_version
            );
        }
        let _ = writeln!(text, "  {line}\n    {}", super::plain(&app.summary));
    }
    let _ = writeln!(
        text,
        "\nInstall or update one: kobo apps install APP --device {host}"
    );
    Reply {
        text,
        data: json!({
            "reader": reader_json(host, value),
            "apps": entries_json(value),
        }),
        failed: 0,
    }
}

/// What the reader said it did, as the outcome the cable's verbs report.
fn outcome_of(done: &Value, app: &AppInfo) -> Outcome {
    let version = done
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or(&app.version)
        .to_owned();
    let before = done
        .get("previous_version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match (done.get("outcome").and_then(Value::as_str), before) {
        (Some("updated"), Some(from)) => Outcome::Updated { from, to: version },
        (Some("current"), _) => Outcome::Current { version },
        _ => Outcome::Installed { version },
    }
}

/// Installs each named app in turn. One that fails is said and counted and
/// the rest still run, as over the cable.
fn install(
    host: &str,
    names: Option<&[String]>,
    ask: &mut impl FnMut(&[&str], Duration) -> Result<Answer, String>,
) -> Result<Reply, String> {
    let catalog = done(host, ask(&["available"], CATALOG_TIMEOUT)?)?;
    let cobalt = cobalt_of(&catalog);
    let apps = listed(&catalog);
    let infos: Vec<AppInfo> = apps.iter().map(|(app, _)| app.clone()).collect();
    let mut reply = Reply::default();
    let updates;
    let names = if let Some(named) = names {
        named
    } else {
        updates = usb::update_ids(&infos, |app| runs(app, &cobalt));
        if updates.is_empty() {
            reply
                .text
                .push_str("No compatible app updates available.\n");
        }
        &updates
    };
    let mut results = Vec::new();
    for name in names {
        let outcome = usb::find(&infos, name).and_then(|app| {
            if !runs(app, &cobalt) {
                return Err(format!(
                    "{} {} needs Cobalt {} or newer, and this reader has {cobalt}. Update \
                     Cobalt on the reader first, from its Settings.",
                    super::plain(&app.title),
                    app.version,
                    app.minimum_cobalt_version
                ));
            }
            let bytes = apps
                .iter()
                .find(|(listed, _)| listed.id == app.id)
                .and_then(|(_, entry)| entry.get("bytes").and_then(Value::as_u64));
            if fits(bytes, free_of(&catalog)) == Some(false) {
                return Err(format!(
                    "{} does not fit in the room left on the reader. Remove something from \
                     it and try again.",
                    super::plain(&app.title)
                ));
            }
            Console::progress(&format!(
                "Installing {} {} on the reader...",
                super::plain(&app.title),
                app.version
            ));
            let done = done(host, ask(&["install", &app.id], INSTALL_TIMEOUT)?)?;
            Ok((app, outcome_of(&done, app)))
        });
        match outcome {
            Ok((app, outcome)) => {
                let title = super::plain(&app.title);
                let _ = writeln!(reply.text, "{}", outcome.sentence(&title));
                results.push(json!({
                    "id": app.id,
                    "title": title,
                    "outcome": outcome.word(),
                    "version": app.version,
                    "previous_version": app.installed_version,
                }));
            }
            Err(error) => {
                reply.failed += 1;
                let _ = writeln!(reply.text, "{}", console::display(&error));
                results.push(json!({
                    "name": name,
                    "outcome": "failed",
                    "error": console::display(&error),
                }));
            }
        }
    }
    reply.data = json!({
        "reader": reader_json(host, &catalog),
        "results": results,
    });
    Ok(reply)
}

fn remove(
    host: &str,
    name: &str,
    ask: &mut impl FnMut(&[&str], Duration) -> Result<Answer, String>,
) -> Result<Reply, String> {
    let before = done(host, ask(&["installed"], ASK_TIMEOUT)?)?;
    let infos: Vec<AppInfo> = listed(&before).into_iter().map(|(app, _)| app).collect();
    let app = usb::find(&infos, name).map_err(|error| {
        format!("{error} kobo apps installed --device {host} lists what is on the reader.")
    })?;
    let after = done(host, ask(&["remove", &app.id], ASK_TIMEOUT)?)?;
    let title = super::plain(&app.title);
    Ok(Reply {
        text: format!(
            "Removed {title} from the reader. Its data is kept, so installing it again picks \
             up where it left off.\n"
        ),
        data: json!({
            "reader": reader_json(host, &after),
            "removed": { "id": app.id, "title": title },
            "apps": entries_json(&after),
        }),
        failed: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    }

    fn options(names: &[&str]) -> Options {
        Options {
            host: "192.0.2.4".to_owned(),
            json: true,
            names: words(names),
        }
    }

    fn reader() -> Value {
        json!({ "cobalt_version": "0.3.69", "channel": "beta", "free_bytes": 5_000_000 })
    }

    fn entry(id: &str, title: &str, version: &str, installed: Option<&str>, bytes: u64) -> Value {
        json!({
            "id": id, "title": title, "label": title, "summary": "Does a thing.",
            "version": version, "installed_version": installed,
            "update_available": installed.is_some_and(|installed| installed != version),
            "minimum_cobalt_version": "0.3.30", "runs_on_this_reader": true,
            "capabilities": [], "bytes": bytes,
        })
    }

    fn catalog() -> Answer {
        Answer::Done(json!({
            "reader": reader(),
            "apps": [
                entry("vault", "Vault", "1.2.0", Some("1.1.0"), 700_000),
                entry("musicstand", "Music Stand", "2.0.0", None, 1_000_000),
                entry("atlas", "Atlas", "1.0.0", None, 412_000_000),
            ],
        }))
    }

    #[test]
    fn the_answer_is_read_line_by_line_and_only_real_ids_are_kept() {
        let said =
            "version 0.3.64\napp frame\napp vault\napp frame\napp ../etc\napp Bad Id\nnoise\n";
        assert_eq!(
            read(said),
            Installed {
                version: Some("0.3.64".to_owned()),
                apps: vec!["frame".to_owned(), "vault".to_owned()],
            }
        );
    }

    #[test]
    fn a_reader_without_cobalt_says_so_and_lists_nothing() {
        assert_eq!(read("none\n"), Installed::default());
        assert_eq!(
            installed_json(&Installed::default()),
            json!({ "cobalt_version": null, "apps": [] })
        );
    }

    #[test]
    fn every_verb_is_asked_of_a_reader_over_wifi_when_one_is_named() {
        for verb in ["installed", "available", "install", "update-all", "remove"] {
            assert!(wanted(verb, &words(&["--device", "192.0.2.4", "--json"])));
            assert!(!wanted(verb, &words(&["--json"])));
        }
        assert!(!wanted("setup", &words(&["--device", "192.0.2.4"])));
    }

    #[test]
    fn the_shell_listing_looks_only_under_cobalts_own_folder() {
        let script = script();
        assert!(script.contains("root=/mnt/onboard/.adds/cobalt"));
        assert!(script.contains("$root/apps/$id.uninstalled"));
    }

    #[test]
    fn a_line_without_a_reader_or_with_the_wrong_number_of_apps_is_a_usage_mistake() {
        let usage = |verb: &str, line: &[&str]| {
            console::category_of(&parse(verb, &words(line)).unwrap_err()) == console::EXIT_USAGE
        };
        assert!(usage("install", &["--device", "192.0.2.4"]));
        assert!(usage("installed", &["vault", "--device", "192.0.2.4"]));
        assert!(usage("install", &["vault"]));
        assert!(usage(
            "install",
            &["vault", "--eject", "--device", "192.0.2.4"]
        ));
        assert_eq!(
            parse(
                "install",
                &words(&["music", "stand", "--device", "192.0.2.4"])
            )
            .expect("parsed")
            .names,
            words(&["music", "stand"])
        );
    }

    #[test]
    fn the_readers_answer_is_its_last_line_of_json_and_a_refusal_keeps_its_kind() {
        let done = answer(&Said {
            stdout: "noise\n{\"apps\": []}\n".to_owned(),
            stderr: String::new(),
        });
        assert_eq!(done, Answer::Done(json!({ "apps": [] })));
        let refused = answer(&Said {
            stdout: "{\"trouble\":\"integrity\",\"error\":\"could not install vault\"}\n"
                .to_owned(),
            stderr: "kobod: the apps request did not succeed\n".to_owned(),
        });
        assert_eq!(
            refused,
            Answer::Refused {
                trouble: "integrity".to_owned(),
                error: "could not install vault".to_owned()
            }
        );
    }

    #[test]
    fn a_reader_from_before_this_is_told_apart_from_one_without_cobalt() {
        let older = Said {
            stdout: String::new(),
            stderr: "kobod: usage: kobod [--sim-socket PATH --frame PATH] [--present APP]\n"
                .to_owned(),
        };
        assert_eq!(answer(&older), Answer::Older);
        let missing = Said {
            stdout: String::new(),
            stderr: "sh: exec: line 1: /mnt/onboard/.adds/cobalt/bin/kobod: not found\n".to_owned(),
        };
        assert_eq!(answer(&missing), Answer::Missing);
        let error = done("192.0.2.4", Answer::Older).unwrap_err();
        assert!(
            error.contains("too old to change its apps over Wi-Fi"),
            "{error}"
        );
    }

    #[test]
    fn installing_by_name_asks_the_reader_for_each_app_by_its_id() {
        let mut asked = Vec::new();
        let reply = run(
            "install",
            &options(&["music stand", "vault"]),
            |words, _| {
                asked.push(words.join(" "));
                Ok(match words {
                    ["available"] => catalog(),
                    ["install", "musicstand"] => Answer::Done(json!({
                        "id": "musicstand", "outcome": "installed", "version": "2.0.0",
                        "previous_version": null,
                    })),
                    ["install", "vault"] => Answer::Done(json!({
                        "id": "vault", "outcome": "updated", "version": "1.2.0",
                        "previous_version": "1.1.0",
                    })),
                    other => panic!("asked {other:?}"),
                })
            },
        )
        .expect("installed");
        assert_eq!(asked, ["available", "install musicstand", "install vault"]);
        assert_eq!(reply.failed, 0);
        assert!(reply.text.contains("Installed Music Stand 2.0.0."));
        assert!(reply.text.contains("Updated Vault from 1.1.0 to 1.2.0."));
        assert_eq!(reply.data["results"][1]["outcome"], "updated");
    }

    #[test]
    fn update_all_only_updates_installed_apps_with_a_compatible_update() {
        assert!(parse("update-all", &words(&["--device", "192.0.2.4", "vault"])).is_err());
        let reply = run("update-all", &options(&[]), |words, _| {
            Ok(match words {
                ["available"] => {
                    let Answer::Done(mut list) = catalog() else { unreachable!() };
                    let mut incompatible = entry("foo", "Foo", "2.0.0", Some("1.0.0"), 2);
                    incompatible["minimum_cobalt_version"] = json!("9.0.0");
                    list["apps"].as_array_mut().unwrap().extend([incompatible, entry("bar", "Bar", "1.0.0", Some("1.0.0"), 2)]);
                    Answer::Done(list)
                },
                ["install", "vault"] => Answer::Done(json!({
                    "id": "vault", "outcome": "updated", "version": "1.2.0", "previous_version": "1.1.0"
                })),
                other => panic!("unexpected request {other:?}"),
            })
        }).unwrap();
        assert_eq!(reply.data["results"].as_array().unwrap().len(), 1);
        assert_eq!(reply.data["results"][0]["id"], "vault");
    }

    #[test]
    fn an_app_too_large_for_the_card_is_refused_without_asking_the_reader_to_fetch_it() {
        let mut asked = Vec::new();
        let reply = run("install", &options(&["atlas"]), |words, _| {
            asked.push(words.join(" "));
            Ok(catalog())
        })
        .expect("answered");
        assert_eq!(asked, ["available"]);
        assert_eq!(reply.failed, 1);
        assert!(reply.text.contains("does not fit"), "{}", reply.text);
    }

    #[test]
    fn a_package_that_fails_its_signature_on_the_reader_is_said_and_counted() {
        let reply = run("install", &options(&["vault"]), |words, _| {
            Ok(match words {
                ["available"] => catalog(),
                _ => Answer::Refused {
                    trouble: "integrity".to_owned(),
                    error: "could not install vault: the downloaded bytes did not match".to_owned(),
                },
            })
        })
        .expect("answered");
        assert_eq!(reply.failed, 1);
        assert!(reply.text.contains("nothing was changed"), "{}", reply.text);
    }

    #[test]
    fn the_catalog_lists_each_app_with_whether_it_fits_on_the_card() {
        let reply = run("available", &options(&[]), |_, _| Ok(catalog())).expect("catalog");
        let apps = reply.data["apps"].as_array().expect("apps");
        assert_eq!(apps[0]["fits"], json!(true));
        assert_eq!(apps[2]["fits"], json!(false));
        assert_eq!(reply.data["reader"]["device"], "192.0.2.4");
        assert!(reply
            .text
            .contains("Vault (vault) 1.2.0, update from 1.1.0"));
    }

    #[test]
    fn the_wifi_listing_keeps_the_ids_the_app_panels_read_and_adds_the_details() {
        let reply = run("installed", &options(&[]), |_, _| {
            Ok(Answer::Done(json!({
                "reader": reader(),
                "apps": [entry("vault", "Vault", "1.1.0", Some("1.1.0"), 700_000)],
            })))
        })
        .expect("listing");
        assert_eq!(reply.data["cobalt_version"], "0.3.69");
        assert_eq!(reply.data["apps"], json!(["vault"]));
        assert_eq!(reply.data["entries"][0]["installed_version"], "1.1.0");
    }

    #[test]
    fn removing_by_name_finds_the_id_among_what_the_reader_has() {
        let mut asked = Vec::new();
        let reply = run("remove", &options(&["vault"]), |words, _| {
            asked.push(words.join(" "));
            Ok(match words {
                ["installed"] => Answer::Done(json!({
                    "reader": reader(),
                    "apps": [entry("vault", "Vault", "1.1.0", Some("1.1.0"), 700_000)],
                })),
                ["remove", "vault"] => Answer::Done(json!({
                    "reader": reader(), "removed": { "id": "vault", "title": "Vault" }, "apps": [],
                })),
                other => panic!("asked {other:?}"),
            })
        })
        .expect("removed");
        assert_eq!(asked, ["installed", "remove vault"]);
        assert_eq!(reply.data["removed"]["id"], "vault");
        assert!(reply.text.contains("Its data is kept"));
    }
}
