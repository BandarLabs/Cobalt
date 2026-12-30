//! What the page can ask for, each over something that already existed.
//!
//! Nothing here decides anything about a reader that the command line does
//! not already decide. Questions are answered by calling the functions the
//! commands call: which readers are mounted and what they are, what a setup
//! would change, what the signed catalog offers, which browsers are here.
//! Anything long or that talks as it goes is the command itself, run as a
//! job. The routes exist to put those in front of somebody who will never
//! open a terminal twice, not to be a second implementation of them.
//!
//! Two rules hold for every handler. A path or a name that arrives from the
//! page is never used as it is: a reader is looked up among the ones this
//! process finds for itself, a browser and an app among the ones it knows,
//! a saved reader among the ones in the store. And no handler builds a
//! command line from the page's words, only from its own fixed ones plus
//! values that have been through that lookup.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kobo_app_store::Ed25519PublicKey;
use kobo_protocol::DeviceError;
use serde_json::{json, Value};

mod anki;
mod panels;

use super::arrival;
use super::companions;
use super::http::{Malformed, Response};
use super::jobs::{self, Finish, Kind};
use super::page;
use super::server::{Request, Route, Shared};
use super::shopfront::{self, Pictures, Shopfront};
use super::surroundings::{self, Room};
use crate::apps::usb;
use crate::clip_delivery as delivery;
use crate::clip_install::{self, Browser, Os, Registration};
use crate::detect::{self, Companion};
use crate::{backup, console, queue, readers, repair, setup};

/// Which shape of answers this is.
///
/// Raised when a field a front end relies on changes meaning or goes away,
/// never for an addition. The Mac app is installed beside this command but
/// is a separate program, so the two can be different releases for as long
/// as an update takes; a front end that sees a number it was not written
/// for says so instead of drawing answers it may be misreading.
const API: u32 = 1;

/// The route the page calls as it closes.
pub const GOODBYE: &str = "/api/goodbye";

/// Every route there is.
///
/// A table rather than a `match`, so that a test can walk it and hold each
/// route to the rules for its method without anybody remembering to add the
/// new one to the test.
pub const ROUTES: &[Route] = &[
    Route {
        method: "GET",
        path: "/api/language",
        handle: web_languages,
    },
    Route {
        method: "POST",
        path: "/api/language/set",
        handle: choose_web_language,
    },
    Route {
        method: "POST",
        path: "/api/anki/downloads",
        handle: anki::change,
    },
    Route {
        method: "GET",
        path: "/logo.svg",
        handle: page::logo,
    },
    Route {
        method: "GET",
        path: "/literata.woff",
        handle: page::literata,
    },
    Route {
        method: "GET",
        path: "/atkinson.woff",
        handle: page::atkinson,
    },
    Route {
        method: "GET",
        path: "/atkinson-bold.woff",
        handle: page::atkinson_bold,
    },
    Route {
        method: "GET",
        path: "/font-licenses.txt",
        handle: page::font_licenses,
    },
    Route {
        method: "GET",
        path: "/api/commands",
        handle: panels::commands,
    },
    Route {
        method: "GET",
        path: "/recording.mjs",
        handle: page::recording,
    },
    Route {
        method: "GET",
        path: "/panels.mjs",
        handle: page::panels,
    },
    Route {
        method: "GET",
        path: "/api/accounts",
        handle: panels::accounts,
    },
    Route {
        method: "POST",
        path: "/api/deck",
        handle: panels::deck,
    },
    Route {
        method: "POST",
        path: "/api/panels/file",
        handle: panels::file,
    },
    Route {
        method: "POST",
        path: "/api/panels/run",
        handle: panels::run,
    },
    Route {
        method: "GET",
        path: "/",
        handle: page::index,
    },
    Route {
        method: "GET",
        path: "/app.css",
        handle: page::style,
    },
    Route {
        method: "GET",
        path: "/app.js",
        handle: page::script,
    },
    Route {
        method: "GET",
        path: "/logic.mjs",
        handle: page::logic,
    },
    Route {
        method: "GET",
        path: "/path.mjs",
        handle: page::path,
    },
    Route {
        method: "POST",
        path: "/api/service",
        handle: super::daemon::control,
    },
    Route {
        method: "GET",
        path: "/api/state",
        handle: state,
    },
    Route {
        method: "GET",
        path: "/api/plan",
        handle: plan,
    },
    Route {
        method: "POST",
        path: "/api/reader/install",
        handle: install_cobalt,
    },
    Route {
        method: "POST",
        path: "/api/reader/remove",
        handle: remove_cobalt,
    },
    Route {
        method: "POST",
        path: "/api/reader/eject",
        handle: eject,
    },
    Route {
        method: "GET",
        path: "/api/repair",
        handle: repair_plan,
    },
    Route {
        method: "POST",
        path: "/api/reader/repair",
        handle: repair_reader,
    },
    Route {
        method: "POST",
        path: "/api/reader/backup",
        handle: back_up_reader,
    },
    Route {
        method: "POST",
        path: "/api/reader/find",
        handle: find_reader,
    },
    Route {
        method: "POST",
        path: "/api/readers/pair",
        handle: pair_reader,
    },
    Route {
        method: "POST",
        path: "/api/reader/restore",
        handle: restore_reader,
    },
    Route {
        method: "POST",
        path: "/api/readers/find",
        handle: find_saved_readers,
    },
    Route {
        method: "POST",
        path: "/api/readers/rename",
        handle: rename_reader,
    },
    Route {
        method: "POST",
        path: "/api/readers/forget",
        handle: forget_reader,
    },
    Route {
        method: "GET",
        path: "/api/apps",
        handle: installed_apps,
    },
    Route {
        method: "POST",
        path: "/api/apps/catalog",
        handle: catalog,
    },
    Route {
        method: "POST",
        path: "/api/apps/install",
        handle: install_apps,
    },
    Route {
        method: "POST",
        path: "/api/apps/remove",
        handle: remove_app,
    },
    Route {
        method: "GET",
        path: "/api/store",
        handle: store,
    },
    Route {
        method: "GET",
        path: "/api/shot",
        handle: shot,
    },
    Route {
        method: "GET",
        path: "/api/browsers",
        handle: browsers,
    },
    Route {
        method: "POST",
        path: "/api/browsers/setup",
        handle: set_up_browser,
    },
    Route {
        method: "POST",
        path: "/api/browsers/remove",
        handle: forget_browser,
    },
    Route {
        method: "GET",
        path: "/api/send",
        handle: sending,
    },
    Route {
        method: "POST",
        path: "/api/send/file",
        handle: receive_file,
    },
    Route {
        method: "POST",
        path: "/api/send/start",
        handle: send_file,
    },
    Route {
        method: "POST",
        path: "/api/send/address",
        handle: send_address,
    },
    Route {
        method: "POST",
        path: "/api/send/queue",
        handle: send_waiting,
    },
    Route {
        method: "POST",
        path: "/api/send/forget",
        handle: forget_waiting,
    },
    Route {
        method: "POST",
        path: "/api/send/background",
        handle: set_background,
    },
    Route {
        method: "GET",
        path: "/api/dictionaries",
        handle: dictionaries,
    },
    Route {
        method: "POST",
        path: "/api/dictionaries/file",
        handle: receive_dictionary,
    },
    Route {
        method: "POST",
        path: "/api/dictionaries/install",
        handle: install_dictionary,
    },
    Route {
        method: "POST",
        path: "/api/dictionaries/remove",
        handle: remove_dictionary,
    },
    Route {
        method: "POST",
        path: "/api/update",
        handle: update,
    },
    Route {
        method: "POST",
        path: "/api/reader/check",
        handle: check_reader,
    },
    Route {
        method: "GET",
        path: "/api/reader/wifi",
        handle: reader_wifi,
    },
    Route {
        method: "POST",
        path: "/api/reader/wifi/set",
        handle: set_reader_wifi,
    },
    Route {
        method: "GET",
        path: "/api/report",
        handle: report,
    },
    Route {
        method: "POST",
        path: "/api/apps/connect",
        handle: connect_account,
    },
    Route {
        method: "GET",
        path: "/api/reader/read",
        handle: companions::read,
    },
    Route {
        method: "POST",
        path: "/api/reader/change",
        handle: companions::change,
    },
    Route {
        method: "GET",
        path: "/api/reader/picture",
        handle: companions::picture,
    },
    Route {
        method: "POST",
        path: "/api/app/file",
        handle: companions::file,
    },
    Route {
        method: "POST",
        path: "/api/drop",
        handle: companions::new_drop,
    },
    Route {
        method: "POST",
        path: "/api/app/push",
        handle: companions::push,
    },
    Route {
        method: "POST",
        path: "/api/helper",
        handle: companions::helper,
    },
    Route {
        method: "POST",
        path: "/api/musicstand/score",
        handle: companions::score,
    },
    Route {
        method: "GET",
        path: "/api/job",
        handle: job,
    },
    Route {
        method: "POST",
        path: "/api/job/stop",
        handle: stop_job,
    },
    Route {
        method: "POST",
        path: GOODBYE,
        handle: goodbye,
    },
];

/// How catalog and package bytes are fetched.
pub type Transport = Box<dyn Fn(&str, u32) -> Result<Vec<u8>, DeviceError> + Send + Sync>;

/// How a mounted reader is ejected.
pub type Eject = Box<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// How the mounted readers are found.
pub type Readers = Box<dyn Fn() -> Vec<setup::Mounted> + Send + Sync>;

/// How a volume's free space and writability are read.
pub type RoomOf = Box<dyn Fn(&Path) -> Room + Send + Sync>;

/// How the drives the system would not let this process read are found.
pub type Blocked = Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// How the Kobos on the USB bus are counted, when this system can count.
pub type Attached = Box<dyn Fn() -> Option<usize> + Send + Sync>;

/// How it is told whether this computer is on a network a reader could be
/// looked for on.
pub type Network = Box<dyn Fn() -> bool + Send + Sync>;

/// How the saved readers are looked for on this network.
pub type Locate = Box<dyn Fn() -> Vec<readers::Located> + Send + Sync>;

/// How the installed host that is selected now is read.
pub type Host = Box<dyn Fn() -> Option<crate::InstalledHost> + Send + Sync>;

/// How the diagnostic snapshot is written.
pub type Report = Box<dyn Fn() -> String + Send + Sync>;

/// What the handlers know about the computer they are running on.
///
/// Everything that reaches outside this process is a field here: where
/// readers are looked for, what is run as a child, where the catalog comes
/// from, where this person's files are. The real ones are filled in by
/// [`Machine::here`]; a test fills in folders and a fixture catalog, and the
/// handlers cannot tell the difference.
pub struct Machine {
    /// The program run for the jobs that are commands: this one.
    pub program: PathBuf,
    /// Every reader mounted now.
    pub readers: Readers,
    /// The Cobalt release this computer would install, or why it has none.
    pub release: Result<String, String>,
    /// A release folder named on the command line, passed on to setup.
    pub release_dir: Option<PathBuf>,
    /// A private folder for files on their way to a reader.
    pub scratch: PathBuf,
    pub fetch: Transport,
    /// Every app as the store shows it, with or without a reader.
    pub shopfront: Shopfront,
    /// The pictures of them kept on this computer.
    pub pictures: Pictures,
    /// How a picture that is not kept is fetched.
    pub picture: Box<shopfront::Fetch>,
    pub key: Ed25519PublicKey,
    pub eject: Eject,
    pub room: RoomOf,
    pub blocked: Blocked,
    pub attached: Attached,
    pub network: Network,
    /// Looks for every saved reader on this Wi-Fi and saves new addresses.
    pub locate: Locate,
    pub home: PathBuf,
    /// The companion's own folder: saved readers, the clip queue, the
    /// extension.
    pub config: PathBuf,
    /// Where backups of readers are kept, one folder per serial.
    pub backups: PathBuf,
    /// The service that sends what is waiting with no window open.
    pub agent: queue::Agent,
    /// The host the installer has selected. Asked each time and never
    /// kept, because an update selects another one under a server that is
    /// still running, and that change is the thing a window is waiting for.
    pub host: Host,
    /// What `kobo report` writes, without paths.
    pub report: Report,
    /// Optional suggestions for Anki packages downloaded since opt-in.
    pub anki: Mutex<anki::Watch>,
    /// Files received and not yet sent.
    pub uploads: Mutex<Uploads>,
    /// Held while a file is arriving, so that one arrives at a time. Without
    /// it the bound on what received files can cost the disk would be the
    /// number of connections, not [`MOST_UPLOADS`].
    pub receiving: Mutex<()>,
    /// Held across every call into the reader's app store.
    ///
    /// The store finishes an interrupted transaction before it answers
    /// anything, including a listing, so two requests arriving together
    /// could each start repairing the same half-finished swap. One at a
    /// time, they cannot.
    pub store: Mutex<()>,
}

/// A file the page has handed over, waiting to be sent.
#[derive(Debug)]
pub struct Upload {
    id: u64,
    /// The folder made for it, which holds only it.
    folder: PathBuf,
    /// Its name inside that folder, already made safe.
    name: String,
}

/// The files waiting, and the number the next one gets.
///
/// The number only ever goes up. A file's folder is named for it and is
/// still in use while the file is being sent, so a number given out twice
/// would hand a second file the folder a running send is reading from.
#[derive(Debug, Default)]
pub struct Uploads {
    given: u64,
    waiting: Vec<Upload>,
}

/// How many received files may wait at once.
///
/// One is the use: a file is handed over, a question about it is answered,
/// and it is sent. The few extra are for a second window or a changed mind,
/// and past them the oldest is deleted, so a page that hands over files and
/// never sends them costs the disk at most this many times the upload
/// limit, plus the one file that is arriving.
const MOST_UPLOADS: usize = 3;

/// The most apps one install may name. Above the size of the whole
/// catalog, and well below what a body at the JSON limit could carry.
const MOST_APPS: usize = 128;

impl Machine {
    /// This computer as it is.
    ///
    /// `volume` narrows the search for readers to one mounted path, as
    /// `kobo setup --volume` does. `release_dir` names the release to
    /// install instead of the one this command was installed with.
    ///
    /// # Errors
    ///
    /// When this program cannot find itself to run again, or cannot make its
    /// private folder.
    pub fn here(volume: Option<PathBuf>, release_dir: Option<PathBuf>) -> Result<Self, String> {
        let program = std::env::current_exe()
            .and_then(fs::canonicalize)
            .map_err(|error| format!("could not find this kobo command: {error}"))?;
        let (readers, blocked): (Readers, Blocked) = match volume {
            Some(volume) => {
                let named = volume.clone();
                (
                    Box::new(move || setup::read_reader(&volume).into_iter().collect()),
                    Box::new(move || surroundings::refused(std::slice::from_ref(&named))),
                )
            }
            None => (
                Box::new(setup::mounted_readers),
                Box::new(|| surroundings::refused(&surroundings::removable_volumes())),
            ),
        };
        let shopfront = Shopfront::bundled()?;
        let pictures = Pictures::open(Pictures::folder_here(), shopfront.pictures());
        let home = kobo_abi::home_directory().unwrap_or_default();
        let config = delivery::config_root();
        let anki = Mutex::new(anki::Watch::start(&home, &config));
        Ok(Self {
            program,
            readers,
            release: release_here(release_dir.as_deref()),
            release_dir,
            scratch: private_folder()?,
            fetch: Box::new(usb::published),
            shopfront,
            pictures,
            picture: Box::new(shopfront::published),
            key: usb::release_key()?,
            eject: Box::new(setup::eject),
            room: Box::new(surroundings::room),
            blocked,
            attached: Box::new(surroundings::kobos_attached),
            network: Box::new(|| crate::connect::local_subnet().is_some()),
            locate: Box::new(readers::find_all),
            home,
            config,
            backups: crate::backup::root()?,
            agent: queue::Agent::here(),
            host: Box::new(crate::installed_host),
            report: Box::new(|| crate::report::build(false)),
            anki,
            uploads: Mutex::default(),
            receiving: Mutex::default(),
            store: Mutex::default(),
        })
    }
}

/// Makes the folder received files are kept in until they are sent.
///
/// Under the system's temporary folder, named for this process, and on Unix
/// readable by this user only: what an owner sends to their reader can be a
/// private document, and the temporary folder is one other accounts on the
/// computer can list.
fn private_folder() -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join(format!("kobo-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)
        .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not make {} private: {error}", folder.display()))?;
    }
    Ok(folder)
}

/// The Cobalt release this computer would put on a reader.
///
/// The same folder `kobo setup` installs from, and the same refusals it
/// makes, read from the signed manifest alone so that the window can say
/// which release it has without unpacking it. Setup checks the package
/// itself, in full, when it runs.
fn release_here(named: Option<&Path>) -> Result<String, String> {
    let Some(directory) = named
        .map(Path::to_owned)
        .or_else(crate::managed_release_directory)
    else {
        return Err(if cfg!(windows) {
            "This Windows companion has no verified device release. Follow the Windows setup instructions to prepare the release and link this computer: https://github.com/BandarLabs/Cobalt/blob/main/docs/WINDOWS.md#link-a-kobo-installed-from-the-browser".to_owned()
        } else {
            "The Kobo installer is missing. Reinstall Cobalt from https://bandarlabs.github.io/Cobalt/ and reopen the app.".to_owned()
        });
    };
    let read = |name: &str| {
        fs::read(directory.join(name)).map_err(|error| {
            format!(
                "The Cobalt release in {} could not be read ({name}: {error}).",
                directory.display()
            )
        })
    };
    let manifest = read("cobalt-host-manifest.txt")?;
    let signature = String::from_utf8_lossy(&read("cobalt-host-manifest.txt.sig")?).into_owned();
    let manifest = crate::host_release::verify_manifest(&manifest, &signature)
        .map_err(|error| format!("Couldn’t verify the Cobalt installer. Download a fresh copy and try again. ({error})"))?;
    let channel = String::from_utf8_lossy(&read("channel")?).trim().to_owned();
    if channel != "stable" || !manifest.allows_channel("stable") {
        return Err(
            "USB setup requires a stable release. After installation, choose Beta in your Kobo’s update settings."
                .to_owned(),
        );
    }
    if !kobo_app_store::cobalt_version_at_least(env!("CARGO_PKG_VERSION"), &manifest.version) {
        return Err(format!(
            "Installer {} requires a newer Cobalt helper than {}. Run kobo update, then reopen Cobalt.",
            manifest.version,
            env!("CARGO_PKG_VERSION")
        ));
    }
    Ok(manifest.version)
}

// The preference is stored beside the saved reader list, never on a reader.
// Port numbers change every launch, so browser localStorage cannot keep it.
fn web_languages(_: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    use kobo_ui::language::Language;
    let selected = fs::read_to_string(readers::store_path().with_file_name("web-language"))
        .ok()
        .and_then(|s| Language::find(&s))
        .map(Language::tag);
    let languages = Language::all()
        .map(|l| json!({"tag":l.tag(),"name":l.name()}))
        .collect::<Vec<_>>();
    Response::ok(
        &json!({"selected":selected,"languages":languages,"catalog":include_str!("../../../../locales/web.tsv"),
                "storeCaptions":include_str!("../../../../locales/store-captions.tsv"),
                "storeCatalog":include_str!(concat!(env!("OUT_DIR"), "/store.tsv"))}),
    )
}

fn choose_web_language(_: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(e) => return e,
    };
    let Some(lang) = text(&body, "tag").and_then(kobo_ui::language::Language::find) else {
        return bad("Unknown language.");
    };
    let path = readers::store_path().with_file_name("web-language");
    let Some(directory) = path.parent() else {
        return failed("No preferences folder.");
    };
    if fs::create_dir_all(directory)
        .and_then(|()| fs::write(path, lang.tag()))
        .is_err()
    {
        return failed("Could not save this language.");
    }
    Response::ok(&json!({"tag":lang.tag()}))
}

/// A string field of a JSON body.
pub(super) fn text<'a>(body: &'a Value, field: &str) -> Option<&'a str> {
    body.get(field).and_then(Value::as_str)
}

pub(super) fn bad(message: &str) -> Response {
    Response::refusal(400, "Bad Request", "bad_request", message)
}

pub(super) fn conflict(kind: &str, message: &str) -> Response {
    Response::refusal(409, "Conflict", kind, console::display(message))
}

pub(super) fn failed(message: &str) -> Response {
    Response::refusal(
        500,
        "Internal Server Error",
        "failed",
        console::display(message),
    )
}

/// The answer when a job of the same kind is already running.
fn busy(title: &str) -> Response {
    conflict(
        "busy",
        &format!("{title} has not finished yet. Wait for it, then try again."),
    )
}

/// A failure from the reader's app store, as the status and kind that tell
/// a front end what it was.
fn store_failed(failure: &usb::Failure) -> Response {
    let (status, reason, kind) = match failure.trouble {
        usb::Trouble::Unreachable => (502, "Bad Gateway", "unreachable"),
        usb::Trouble::Integrity => (502, "Bad Gateway", "integrity"),
        usb::Trouble::Missing => (404, "Not Found", "not_found"),
        usb::Trouble::TooOld => (409, "Conflict", "refused"),
        usb::Trouble::Write => (500, "Internal Server Error", "write_failed"),
        usb::Trouble::Other => (500, "Internal Server Error", "failed"),
    };
    Response::refusal(status, reason, kind, &failure.said)
}

/// Asks a saved reader on Wi-Fi about its apps with `kobo apps`, and
/// answers with what `shape` makes of the command's JSON.
///
/// The reader is the one named, and it has to be saved here: the name is
/// put on a command line only once the store has it. The reader does the
/// fetching, the checking and the writing, so nothing here holds the store
/// lock a reader on the cable needs; a reader asked twice at once keeps its
/// own writes apart.
fn over_wifi(
    shared: &Arc<Shared>,
    named: &str,
    words: &[&str],
    question: bool,
    shape: impl FnOnce(&Value) -> Result<Value, Response>,
) -> Response {
    let name = match wifi_reader(&shared.machine, Some(named), question) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    let mut line: Vec<String> = std::iter::once("apps")
        .chain(words.iter().copied())
        .map(str::to_owned)
        .collect();
    line.extend(["--json".to_owned(), "--reader".to_owned(), name]);
    match companions::run_json(&shared.machine.program, &line).and_then(|data| shape(&data)) {
        Ok(answer) => Response::ok(&answer),
        Err(refusal) => refusal,
    }
}

/// Refuses to start writing to a card that is mounted read-only.
///
/// A reader's card comes up read-only when its filesystem was left dirty,
/// usually by a cable pulled without ejecting. Every write would fail one
/// file in, with whatever the system happens to say; this says what is
/// wrong and what clears it before anything is attempted.
fn card_takes_writes(shared: &Shared, reader: &setup::Mounted) -> Result<(), Response> {
    if (shared.machine.room)(&reader.volume).writable == Some(false) {
        return Err(conflict(
            "read_only",
            "The reader's storage is mounted read-only, so nothing can be written to it. \
             Eject it, unplug it, restart the reader and connect it again. If it comes back \
             read-only, its storage needs repairing from the reader's own settings.",
        ));
    }
    Ok(())
}

/// The mounted reader a request names.
///
/// The name is only ever compared with what this process finds mounted. A
/// path is not taken from the page and opened, because the page is the one
/// part of this program an attacker who got past every other rule would be
/// speaking through, and "write Cobalt to this folder" is not something to
/// do on its say-so.
fn named_reader(shared: &Shared, volume: Option<&str>) -> Result<setup::Mounted, Response> {
    let Some(volume) = volume else {
        return Err(bad("Name the reader to act on."));
    };
    (shared.machine.readers)()
        .into_iter()
        .find(|reader| reader.volume.to_string_lossy() == volume)
        .ok_or_else(|| {
            Response::refusal(
                404,
                "Not Found",
                "gone",
                "That reader is no longer connected. Plug it in and tap Connect on its screen.",
            )
        })
}

/// Refuses while a job is writing to a reader.
fn reader_is_free(shared: &Shared) -> Result<(), Response> {
    match shared.jobs.busy(Kind::Reader) {
        Some(title) => Err(busy(&title)),
        None => Ok(()),
    }
}

/// Starts this program again as a job.
pub(super) fn start_command(
    shared: &Arc<Shared>,
    kind: Kind,
    title: &str,
    volume: Option<&Path>,
    arguments: Vec<String>,
    directory: Option<PathBuf>,
    after: impl FnOnce() + Send + 'static,
) -> Response {
    let program = shared.machine.program.clone();
    let started = shared.jobs.start(
        kind,
        title,
        volume,
        move |job| jobs::run_child(&program, &arguments, directory.as_deref(), job),
        after,
    );
    match started {
        Ok(id) => Response::ok(&json!({ "job": id })),
        Err(title) => busy(&title),
    }
}

/// How the Cobalt on a reader compares with the release on this computer.
fn standing(on_reader: Option<&str>, release: Result<&String, &String>) -> &'static str {
    match (on_reader, release) {
        (None, _) => "absent",
        (Some(_), Err(_)) => "unknown",
        (Some(reader), Ok(release)) if reader == release => "current",
        (Some(reader), Ok(release)) if kobo_app_store::cobalt_version_at_least(release, reader) => {
            "behind"
        }
        (Some(_), Ok(_)) => "ahead",
    }
}

/// One mounted reader as the page shows it.
///
/// The serial is left out. The page has no use for it, and the command line
/// has never shown more than its first four characters, which are the model.
fn reader_json(machine: &Machine, saved: &readers::Store, reader: &setup::Mounted) -> Value {
    let identified = setup::install_profile(reader);
    let profile = identified.as_ref().map_or_else(
        |_| setup::undo_profile(reader).profile,
        |found| found.profile,
    );
    let model = profile.map_or_else(
        || format!("Kobo, model code {}", reader.model_code()),
        |profile| profile.model.to_owned(),
    );
    let installed = reader
        .volume
        .join(setup::INSTALL_FOLDER)
        .join("VERSION")
        .is_file();
    let (cobalt, cobalt_problem) = match usb::Installation::on(&reader.volume) {
        Ok(installation) => (Some(usb::installation_json(&installation)), None),
        Err(_) if !installed => (None, None),
        // The command's own sentence for this says where the reader is
        // mounted and which command to run. In a window the reader is the
        // one on screen and the way to put it right is the button under
        // the sentence, so it is said again without either.
        Err(_) => (
            None,
            Some(
                "Couldn’t identify the installed Cobalt version. Reinstall Cobalt to keep your apps and their data."
                    .to_owned(),
            ),
        ),
    };
    let version = cobalt
        .as_ref()
        .and_then(|cobalt| cobalt.get("cobalt_version"))
        .and_then(Value::as_str);
    let room = (machine.room)(&reader.volume);
    json!({
        "volume": reader.volume.to_string_lossy(),
        "model": model,
        "model_code": reader.model_code(),
        "firmware": reader.firmware,
        "supported": identified.is_ok(),
        "refusal": identified.as_ref().err(),
        "untested": identified.as_ref().ok().and_then(|found| found.untested(reader)),
        "standing": standing(version, machine.release.as_ref()),
        "cobalt": cobalt,
        "cobalt_problem": cobalt_problem,
        "free_bytes": room.free,
        "writable": room.writable,
        "saved_as": arrival::saved_as(saved, &reader.serial),
        "menu_corner": arrival::menu_corner(&reader.firmware),
        "backup": backup::latest(&machine.backups, &reader.serial).map(|latest| json!({
            "folder": latest.folder.to_string_lossy(),
            "taken": latest.taken,
            "bytes": latest.bytes,
        })),
        "repair": repair_found(reader)
            .iter()
            .map(|finding| json!({
                "kind": finding.kind(),
                "text": finding.describe(),
                "fixable": finding.fix().is_some(),
            }))
            .collect::<Vec<_>>(),
    })
}

/// What repair finds on a reader with Cobalt on it. A reader without Cobalt
/// is described by its install button already, so that finding is left out.
fn repair_found(reader: &setup::Mounted) -> Vec<repair::Finding> {
    repair::findings(&repair::probe_volume(&reader.volume))
        .into_iter()
        .filter(|finding| *finding != repair::Finding::NotInstalled)
        .collect()
}

/// `GET /api/repair`: what repair found on a reader and what it would
/// change, in the words `kobo repair --dry-run` uses.
fn repair_plan(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let volume = request.head.query("volume");
    let reader = match named_reader(shared, volume.as_deref()) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    let found = repair_found(&reader);
    let folder = backup::volume_has_owner_data(&reader.volume)
        .then(|| backup::destination(&shared.machine.backups, &reader.serial, backup::now()));
    Response::ok(&json!({
        "found": found.iter().map(|finding| finding.describe()).collect::<Vec<_>>(),
        "kinds": found.iter().map(|finding| finding.kind()).collect::<Vec<_>>(),
        "lines": repair::plan_lines(&found, folder.as_deref()),
    }))
}

/// `POST /api/reader/repair`: runs `kobo repair` with its confirmation
/// already given, which was the owner pressing Repair under the plan.
fn repair_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if !repair_found(&reader)
        .iter()
        .any(|finding| finding.fix().is_some())
    {
        return conflict("refused", "Nothing on this reader is for repair to change.");
    }
    if let Err(refusal) = card_takes_writes(shared, &reader) {
        return refusal;
    }
    start_command(
        shared,
        Kind::Reader,
        "Repairing Cobalt",
        Some(&reader.volume),
        vec![
            "repair".to_owned(),
            "--yes".to_owned(),
            "--non-interactive".to_owned(),
            "--volume".to_owned(),
            reader.volume.to_string_lossy().into_owned(),
        ],
        None,
        || {},
    )
}

/// `POST /api/reader/backup`: copies the reader's Cobalt data to this
/// computer with `kobo backup`. Read-only on the reader.
fn back_up_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if !backup::volume_has_owner_data(&reader.volume) {
        return conflict("refused", "This reader has no Cobalt data to back up yet.");
    }
    start_command(
        shared,
        Kind::Reader,
        "Backing up the reader",
        Some(&reader.volume),
        vec![
            "backup".to_owned(),
            "--volume".to_owned(),
            reader.volume.to_string_lossy().into_owned(),
            "--out".to_owned(),
            backup::reader_folder(&shared.machine.backups, &reader.serial)
                .to_string_lossy()
                .into_owned(),
        ],
        None,
        || {},
    )
}

/// The readers saved on this computer. A store that cannot be read is an
/// empty one here: every route that would write to it reads it again and
/// says so.
fn saved_readers(machine: &Machine) -> readers::Store {
    readers::Store::load(&machine.config.join("readers")).unwrap_or_default()
}

/// Every job, each install and search with where it has got to.
///
/// That is in the state, and not only in the job's own report, so that a
/// window opened in the middle of an install knows which step to show from
/// the first thing it reads.
fn jobs_json(shared: &Shared) -> Vec<Value> {
    shared
        .jobs
        .summaries()
        .into_iter()
        .map(|summary| {
            let job = summary["id"].as_u64().and_then(|id| shared.jobs.find(id));
            job.map_or(summary.clone(), |job| with_arrival(&job, summary))
        })
        .collect()
}

/// Adds where an install or a search has got to, for a job that is one.
fn with_arrival(job: &jobs::Job, mut answer: Value) -> Value {
    if arrival::follows(&job.title) {
        let whole = job.report(0);
        answer["setup"] = arrival::progress(
            whole["text"].as_str().unwrap_or_default(),
            whole["running"] == true,
            whole["ok"].as_bool(),
        );
    }
    answer
}

/// `GET /api/state`: everything the page shows without being asked, which
/// it reads every couple of seconds to notice a reader arriving or leaving.
fn state(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    let machine = &shared.machine;
    let mounted = (machine.readers)();
    let saved = saved_readers(machine);
    let readers: Vec<Value> = mounted
        .iter()
        .map(|reader| reader_json(machine, &saved, reader))
        .collect();
    Response::ok(&json!({
        "api": API,
        "daemon": shared.daemon.load(std::sync::atomic::Ordering::SeqCst),
        "computer": {
            "kobo": env!("CARGO_PKG_VERSION"),
            "os": if cfg!(target_os = "macos") {
                "macos"
            } else if cfg!(windows) {
                "windows"
            } else {
                "linux"
            },
            "release": machine.release.as_ref().ok(),
            "release_problem": machine.release.as_ref().err(),
            "ejects": cfg!(target_os = "macos"),
            "convert_pdf": crate::pdf::extraction_helper(&machine.program).is_some(),
            "mirror_ocr": cfg!(all(target_os = "macos", target_arch = "aarch64")),
            "upload_limit": shared.limits.upload,
            "network": (machine.network)(),
            "update": (machine.host)().map(|host| json!({
                "channel": host.channel,
                "installed": host.version,
                "app": host.app.map(|app| app.to_string_lossy().into_owned()),
                "running": host.running,
            })),
        },
        "saved": arrival::saved(&saved, &mounted),
        "awaiting": arrival::awaiting(&machine.config).is_some(),
        "attached": (machine.attached)(),
        "blocked": (machine.blocked)()
            .iter()
            .map(|volume| volume.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        "readers": readers,
        "jobs": jobs_json(shared),
    }))
}

/// `GET /api/plan`: what installing or removing Cobalt would change on a
/// reader, in the words `kobo setup --dry-run` uses, before anything is
/// asked to happen.
fn plan(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let volume = request.head.query("volume");
    let reader = match named_reader(shared, volume.as_deref()) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    let undo = request.head.query("undo").is_some_and(|value| value == "1");
    let mut words = vec![
        "--dry-run".to_owned(),
        "--volume".to_owned(),
        reader.volume.to_string_lossy().into_owned(),
    ];
    if undo {
        words.push("--undo".to_owned());
    }
    let options = match crate::parse_setup(&words) {
        Ok(options) => options,
        Err(error) => return failed(&error),
    };
    let identified = if undo {
        Ok(setup::undo_profile(&reader))
    } else {
        setup::install_profile(&reader)
    };
    let identified = match identified {
        Ok(identified) => identified,
        Err(reason) => return conflict("refused", &reason),
    };
    let mut lines = joined(&crate::dry_run_plan(&options, &reader));
    if backup::volume_has_owner_data(&reader.volume) {
        let folder = backup::destination(&shared.machine.backups, &reader.serial, backup::now());
        lines.insert(0, repair::backup_line(&folder));
    }
    Response::ok(&json!({
        "undo": undo,
        "lines": lines,
        "release": shared.machine.release.as_ref().ok(),
        "untested": identified.untested(&reader).filter(|_| !undo),
    }))
}

/// The plan as one entry per change.
///
/// The plan is wrapped for a terminal, with a continued line indented under
/// the one it continues. The page wraps for itself, so the pieces are put
/// back together here.
fn joined(plan: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in plan.lines() {
        match lines.last_mut() {
            Some(previous) if line.starts_with(' ') => {
                previous.push(' ');
                previous.push_str(line.trim());
            }
            _ => lines.push(line.trim().to_owned()),
        }
    }
    lines
}

/// `POST /api/reader/install`: installs Cobalt, or updates it, by running
/// `kobo setup` with its confirmation already given. The confirmation was
/// the page showing the plan and the owner pressing the button under it.
fn install_cobalt(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(reason) = setup::install_profile(&reader) {
        return conflict("refused", &reason);
    }
    if let Err(problem) = &shared.machine.release {
        return conflict("refused", problem);
    }
    if let Err(refusal) = card_takes_writes(shared, &reader) {
        return refusal;
    }
    let mut arguments = vec![
        "setup".to_owned(),
        "--yes".to_owned(),
        "--non-interactive".to_owned(),
        "--volume".to_owned(),
        reader.volume.to_string_lossy().into_owned(),
    ];
    if let Some(directory) = &shared.machine.release_dir {
        arguments.push("--release-dir".to_owned());
        arguments.push(directory.to_string_lossy().into_owned());
    }
    // Named for what the owner will see happen. Setup does the same thing in
    // all three cases; it is the reader that differs.
    let title = match usb::Installation::on(&reader.volume) {
        Ok(installation) if Ok(&installation.version) == shared.machine.release.as_ref() => {
            "Installing Cobalt again"
        }
        Ok(_) => "Updating Cobalt",
        Err(_) => "Installing Cobalt",
    };
    start_command(
        shared,
        Kind::Reader,
        title,
        Some(&reader.volume),
        arguments,
        None,
        || {},
    )
}

/// `POST /api/reader/find`: looks again, over Wi-Fi, for the reader that
/// was set up from this computer and has not been saved.
///
/// Setup looks for five minutes after an install and then gives up, and
/// until now its last word was a command to type. This is that wait again,
/// with the saving and the locking that follow it, as a job the window can
/// start from a button. It takes no reader's name from the request: which
/// reader is waiting is read from what setup itself recorded.
fn find_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    if let Err(refusal) = request.json() {
        return refusal;
    }
    if arrival::awaiting(&shared.machine.config).is_none() {
        return conflict(
            "refused",
            "No reader set up from this computer is waiting to be found. Plug the reader in \
             and install Cobalt on it from here first.",
        );
    }
    start_command(
        shared,
        Kind::Reader,
        arrival::FINDING,
        None,
        vec!["ui".to_owned(), "--find-reader".to_owned()],
        None,
        || {},
    )
}

/// Pair only the address the owner confirmed. Discovery belongs to Find Readers.
fn pair_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let name = text(&body, "name").unwrap_or_default();
    if let Some(problem) = arrival::name_problem(name) {
        return bad(problem);
    }
    let Some(address) = text(&body, "address")
        .and_then(|value| value.parse::<std::net::Ipv4Addr>().ok())
        .filter(|ip| {
            ip.is_private()
                || ip.is_link_local()
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        })
    else {
        return bad("Enter the Kobo’s local Wi-Fi or Tailscale IPv4 address.");
    };
    if body["confirmed"] != true {
        return bad("Confirm the reader name and address first.");
    }
    start_command(
        shared,
        Kind::Reader,
        "Saving a reader",
        None,
        vec![
            "pair".into(),
            name.into(),
            "--device".into(),
            address.to_string(),
        ],
        None,
        || {},
    )
}

/// The owner can preview a specific backup on either transport. Never
/// accept the CLI's option to skip making a safety copy.
fn restore_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let mut line = vec!["restore".to_owned(), "--non-interactive".into()];
    let (option, title) = match text(&body, "action") {
        Some("preview") => ("--dry-run", "Previewing restore"),
        Some("restore") if body["confirmed"] == true => ("--yes", "Restoring backup"),
        _ => return bad("Choose Preview or confirm the restore."),
    };
    line.push(option.to_owned());
    if body.get("folder").is_some_and(|value| !value.is_string()) {
        return bad("Choose a backup folder or leave it blank for the latest backup.");
    }
    if let Some(folder) = text(&body, "folder").filter(|value| !value.is_empty()) {
        let path = match companions::owner_folder(folder) {
            Ok(path) => path,
            Err(refusal) => return refusal,
        };
        line.extend(["--from".into(), path.display().to_string()]);
    }
    let (kind, volume) = match (text(&body, "volume"), text(&body, "reader")) {
        (Some(mount), None) => {
            let reader = match named_reader(shared, Some(mount)) {
                Ok(reader) => reader,
                Err(refusal) => return refusal,
            };
            if let Err(refusal) = card_takes_writes(shared, &reader) {
                return refusal;
            }
            line.extend(["--volume".into(), reader.volume.display().to_string()]);
            (Kind::Reader, Some(reader.volume))
        }
        (None, Some(name)) if !name.is_empty() => {
            let name = match reader_named(&shared.machine, Some(name), false) {
                Ok(name) => name,
                Err(refusal) => return refusal,
            };
            line.extend(["--reader".into(), name]);
            (Kind::Send, None)
        }
        _ => return bad("Select one saved or mounted reader."),
    };
    start_command(shared, kind, title, volume.as_deref(), line, None, || {})
}

/// `POST /api/readers/find`: looks for every saved reader on this Wi-Fi.
///
/// A reader takes a new address from the router whenever it pleases, and
/// the window only ever looked at the cable, so a reader on the next desk
/// read as no reader at all. This is the search every command already makes
/// before it acts on a reader by name, asked for all of them at once, and it
/// saves any address that changed. It takes a few seconds and changes
/// nothing on a reader. Each reader found comes with its battery, read in
/// the login that found it, which is the only time this computer can know
/// it: nothing on a reader's disk says it.
fn find_saved_readers(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    if let Err(refusal) = request.json() {
        return refusal;
    }
    let machine = &shared.machine;
    let found: Vec<Value> = (machine.locate)()
        .iter()
        .map(readers::Located::json)
        .collect();
    let saved = arrival::saved(&saved_readers(machine), &(machine.readers)());
    Response::ok(&json!({ "found": found, "saved": saved }))
}

/// `POST /api/readers/rename`: gives a saved reader another name.
fn rename_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let (Some(name), Some(to)) = (text(&body, "name"), text(&body, "to")) else {
        return bad("Name the reader and the name to give it.");
    };
    if let Some(problem) = arrival::name_problem(to) {
        return bad(problem);
    }
    saved_answer(shared, arrival::rename(&shared.machine.config, name, to))
}

/// `POST /api/readers/forget`: takes a reader out of the ones saved on this
/// computer, and changes nothing on the reader.
fn forget_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Some(name) = text(&body, "name") else {
        return bad("Name the reader to forget.");
    };
    saved_answer(shared, arrival::forget(&shared.machine.config, name))
}

/// The saved readers as they now stand, or why they were not changed.
fn saved_answer(shared: &Shared, changed: Result<(), Option<String>>) -> Response {
    match changed {
        Ok(()) => {
            let machine = &shared.machine;
            let saved = arrival::saved(&saved_readers(machine), &(machine.readers)());
            Response::ok(&json!({ "saved": saved }))
        }
        Err(None) => Response::refusal(
            404,
            "Not Found",
            "not_found",
            "No reader is saved under that name.",
        ),
        Err(Some(reason)) => conflict("refused", &reason),
    }
}

/// `POST /api/reader/remove`: takes Cobalt off the reader with
/// `kobo setup --undo`.
fn remove_cobalt(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = card_takes_writes(shared, &reader) {
        return refusal;
    }
    let arguments = vec![
        "setup".to_owned(),
        "--undo".to_owned(),
        "--yes".to_owned(),
        "--non-interactive".to_owned(),
        "--volume".to_owned(),
        reader.volume.to_string_lossy().into_owned(),
    ];
    start_command(
        shared,
        Kind::Reader,
        "Removing Cobalt",
        Some(&reader.volume),
        arguments,
        None,
        || {},
    )
}

/// `POST /api/reader/eject`.
fn eject(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = reader_is_free(shared) {
        return refusal;
    }
    match (shared.machine.eject)(&reader.volume) {
        Ok(()) => Response::ok(&json!({ "ejected": true })),
        Err(error) => failed(&super::reasons::eject(&error)),
    }
}

/// The installation on the reader a request names, with the store held.
///
/// `writes` says whether the answer will write to the card, so that a card
/// mounted read-only is refused with its own sentence instead of with
/// whatever the first failed write happens to say.
fn with_installation(
    shared: &Arc<Shared>,
    volume: Option<&str>,
    writes: bool,
    answer: impl FnOnce(&usb::Installation) -> Result<Value, usb::Failure>,
) -> Response {
    let reader = match named_reader(shared, volume) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = reader_is_free(shared) {
        return refusal;
    }
    if writes {
        if let Err(refusal) = card_takes_writes(shared, &reader) {
            return refusal;
        }
    }
    let installation = match usb::Installation::on(&reader.volume) {
        Ok(installation) => installation,
        Err(error) => return conflict("no_cobalt", &error),
    };
    let Ok(_held) = shared.machine.store.lock() else {
        return failed("the reader's app store is in use");
    };
    match answer(&installation) {
        Ok(mut value) => {
            value["reader"] = usb::installation_json(&installation);
            Response::ok(&value)
        }
        Err(failure) => store_failed(&failure),
    }
}

/// What installing an app needs beyond its own bytes: the staged manifest
/// and signature beside the binary, and the directory entries for all
/// three. Generous, because being told something fits and then watching it
/// fail is worse than being told it does not.
const ROOM_TO_SPARE: u64 = 256 * 1024;

/// The apps as a front end lists them, each with how large it is once
/// installed and whether the reader has room for it, where either is known.
fn apps_json(
    machine: &Machine,
    installation: &usb::Installation,
    apps: &[kobo_protocol::AppInfo],
) -> Value {
    let sizes = installation.sizes(&machine.key);
    let free = (machine.room)(&installation.volume).free;
    json!({
        "apps": apps
            .iter()
            .map(|app| {
                let mut entry = usb::app_json(installation, app);
                let bytes = sizes.get(&app.id).copied();
                entry["bytes"] = json!(bytes);
                entry["fits"] = json!(bytes
                    .zip(free)
                    .map(|(bytes, free)| bytes.saturating_add(ROOM_TO_SPARE) <= free));
                entry
            })
            .collect::<Vec<_>>(),
    })
}

/// A size as an owner reads it, in the decimal units a reader's own
/// storage screen uses.
fn megabytes(bytes: u64) -> String {
    #[allow(
        clippy::cast_precision_loss,
        reason = "a size shown to one decimal place of a megabyte"
    )]
    let megabytes = bytes as f64 / 1_000_000.0;
    format!("{megabytes:.1} MB")
}

/// `GET /api/apps`: the apps on the reader, from the volume alone.
///
/// This is the one question whose answer can involve a write. The store
/// finishes a swap that was interrupted before it lists anything, exactly
/// as the reader does at its next start, and there is no way to ask it not
/// to. It changes nothing an owner chose and is the same whoever asks.
fn installed_apps(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    if let Some(reader) = request.head.query("reader") {
        return over_wifi(shared, &reader, &["installed"], true, |data| {
            // Only a reader whose Cobalt can be asked gives the details. An
            // older one still names its apps, which is not enough to offer
            // an update against, and installing on it would be refused.
            let entries = data.get("entries").ok_or_else(|| {
                conflict(
                    "too_old",
                    "The Cobalt on this reader is too old to change its apps over Wi-Fi. \
                     Update it from the reader's Settings, or plug the reader in.",
                )
            })?;
            Ok(json!({ "apps": entries, "reader": data.get("reader") }))
        });
    }
    let volume = request.head.query("volume");
    with_installation(shared, volume.as_deref(), false, |installation| {
        let apps = installation.installed(&shared.machine.key)?;
        Ok(apps_json(&shared.machine, installation, &apps))
    })
}

/// `POST /api/apps/catalog`: fetches and verifies the published catalog for
/// the reader's channel. A `POST` because the verified catalog is left on
/// the reader as its Store's own cache.
fn catalog(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    if let Some(reader) = text(&body, "reader") {
        return over_wifi(shared, reader, &["available"], false, |data| {
            Ok(json!({ "apps": data.get("apps"), "reader": data.get("reader") }))
        });
    }
    with_installation(shared, text(&body, "volume"), true, |installation| {
        let machine = &shared.machine;
        let apps = installation.available(&machine.key, |url, most| (machine.fetch)(url, most))?;
        Ok(apps_json(machine, installation, &apps))
    })
}

/// `POST /api/apps/install`: installs or updates the apps named, as a job,
/// one after another, each through the store's verified transaction.
fn install_apps(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let ids: Option<Vec<String>> = body.get("ids").and_then(Value::as_array).and_then(|ids| {
        ids.iter()
            .map(|id| {
                id.as_str()
                    .filter(|id| kobo_protocol::valid_app_id(id))
                    .map(str::to_owned)
            })
            .collect()
    });
    let Some(ids) = ids.filter(|ids| !ids.is_empty() && ids.len() <= MOST_APPS) else {
        return bad("Name the apps to install by their ids.");
    };
    let title = if ids.len() == 1 {
        "Installing an app"
    } else {
        "Installing apps"
    };
    // Over Wi-Fi the reader does the work and this runs the command that
    // asks it to, as a job, so the window follows it as it follows one on
    // the cable.
    if let Some(reader) = text(&body, "reader") {
        let name = match wifi_reader(&shared.machine, Some(reader), false) {
            Ok(name) => name,
            Err(refusal) => return refusal,
        };
        let mut line = vec!["apps".to_owned(), "install".to_owned()];
        line.extend(ids);
        line.extend(["--reader".to_owned(), name]);
        return start_command(shared, Kind::Reader, title, None, line, None, || {});
    }
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = card_takes_writes(shared, &reader) {
        return refusal;
    }
    let installation = match usb::Installation::on(&reader.volume) {
        Ok(installation) => installation,
        Err(error) => return conflict("no_cobalt", &error),
    };
    let working = Arc::clone(shared);
    let started = shared.jobs.start(
        Kind::Reader,
        title,
        Some(&reader.volume),
        move |job| install_each(&working.machine, &installation, &ids, job),
        || {},
    );
    match started {
        Ok(id) => Response::ok(&json!({ "job": id })),
        Err(title) => busy(&title),
    }
}

/// The work of an app install: the catalog once, then each app in turn. One
/// that fails is said and counted and the rest still run.
fn install_each(
    machine: &Machine,
    installation: &usb::Installation,
    ids: &[String],
    job: &jobs::Job,
) -> Finish {
    job.identify("apps");
    let failed = Finish {
        ok: false,
        code: None,
    };
    let Ok(_held) = machine.store.lock() else {
        job.say("The reader's app store is in use.\n");
        return failed;
    };
    let fetch = |url: &str, most: u32| (machine.fetch)(url, most);
    job.say("Fetching the signed app catalog.\n");
    let apps = match installation.available(&machine.key, fetch) {
        Ok(apps) => apps,
        Err(error) => {
            job.say(&format!("{error}\n"));
            return failed;
        }
    };
    let sizes = installation.sizes(&machine.key);
    let mut failures = 0;
    for id in ids {
        let Some(app) = apps.iter().find(|app| app.id == *id) else {
            failures += 1;
            job.say(&format!("The catalog has no app with the id {id}.\n"));
            continue;
        };
        // Asked afresh for each app, since the one before it took room.
        let free = (machine.room)(&installation.volume).free;
        if let Some((bytes, free)) = sizes.get(id).copied().zip(free) {
            if bytes.saturating_add(ROOM_TO_SPARE) > free {
                failures += 1;
                job.say(&format!(
                    "{} needs {} and the reader has {} free. Remove something from the \
                     reader and try again.\n",
                    app.title,
                    megabytes(bytes),
                    megabytes(free)
                ));
                continue;
            }
        }
        job.say(&format!(
            "Fetching and checking {} {}.\n",
            app.title, app.version
        ));
        match installation.install(app, &machine.key, fetch) {
            Ok(outcome) => job.say(&format!("{}\n", outcome.sentence(&app.title))),
            Err(error) => {
                failures += 1;
                job.say(&format!("{error}\n"));
            }
        }
    }
    Finish {
        ok: failures == 0,
        code: None,
    }
}

/// `GET /api/store`: every app as a store shows it, in the website's
/// groups, from what this command was built with.
///
/// It asks nothing of a reader or the network, so the store can be read on
/// a computer that has neither. What a particular reader has, and what the
/// signed catalog offers it today, are the two routes above; a front end
/// lays those over this by app id.
fn store(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(shared.machine.shopfront.answer())
}

/// `GET /api/shot`: one of the pictures the store lists, by the name it is
/// listed under.
///
/// A name is looked up among the listed ones before it is used for
/// anything, so what this fetches and what it reads from disk are chosen
/// from a list built into this command and never composed from the
/// request. It is a question that can write: a picture fetched for the
/// first time is kept in this computer's cache folder. Nothing an owner
/// chose changes by it and nothing on a reader does.
fn shot(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let machine = &shared.machine;
    let Some(name) = request
        .head
        .query("name")
        .filter(|name| machine.shopfront.shows(name))
    else {
        return Response::refusal(
            404,
            "Not Found",
            "not_found",
            "The store lists no picture by that name.",
        );
    };
    match machine.pictures.get(&name, &*machine.picture) {
        Some(picture) => Response::picture(&picture),
        None => Response::refusal(
            502,
            "Bad Gateway",
            "unreachable",
            "The picture could not be fetched. Check this computer's internet connection.",
        ),
    }
}

/// `POST /api/apps/remove`: removes one app and answers with what is left.
fn remove_app(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Some(id) = text(&body, "id").filter(|id| kobo_protocol::valid_app_id(id)) else {
        return bad("Name the app to remove by its id.");
    };
    if let Some(reader) = text(&body, "reader") {
        return over_wifi(shared, reader, &["remove", id], false, |data| {
            Ok(json!({
                "apps": data.get("apps"),
                "removed": data.get("removed"),
                "reader": data.get("reader"),
            }))
        });
    }
    with_installation(shared, text(&body, "volume"), true, |installation| {
        let key = &shared.machine.key;
        let before = installation.installed(key)?;
        let app = before
            .iter()
            .find(|app| app.id == id)
            .ok_or_else(|| usb::Failure {
                trouble: usb::Trouble::Missing,
                said: format!("{id} is not installed on this reader."),
            })?;
        installation.remove(&app.id, key)?;
        let mut answer = apps_json(&shared.machine, installation, &installation.installed(key)?);
        answer["removed"] = json!({ "id": app.id, "title": app.title });
        Ok(answer)
    })
}

/// The browsers on this computer that Send to Kobo can be set up in.
///
/// A browser counts as here when the folder it keeps its profiles in
/// exists, which is the test `kobo clip install --all` uses.
fn browsers_here(machine: &Machine) -> Vec<Browser> {
    let os = Os::current();
    let local = std::env::var_os("LOCALAPPDATA").map_or_else(PathBuf::new, PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map_or_else(PathBuf::new, PathBuf::from);
    Browser::ALL
        .into_iter()
        .filter(|browser| os == Os::Mac || *browser != Browser::Safari)
        .filter(|browser| {
            let folder =
                clip_install::profile_folder(*browser, os, &machine.home, &local, &roaming);
            !folder.as_os_str().is_empty() && folder.exists()
        })
        .collect()
}

/// Whether Send to Kobo has been set up for `browser`: whether the file
/// that browser reads to find `kobo` is where setting it up puts it.
fn is_set_up(machine: &Machine, browser: Browser) -> bool {
    match clip_install::registration(browser, Os::current(), &machine.home, &machine.config) {
        Some(Registration::File(path)) => path.is_file(),
        Some(Registration::Registry { manifest, .. }) => manifest.is_file(),
        None => clip_install::safari_service(&machine.home).exists(),
    }
}

/// Each browser here, whether it is set up, and whether the extension in it
/// has reached `kobo`, which is the step the browser's own window takes and
/// the only sign that it was taken.
fn browsers_json(machine: &Machine) -> Value {
    let extension = machine.config.join("clip").join("extension");
    let here = browsers_here(machine);
    let set_up: Vec<Browser> = here
        .iter()
        .copied()
        .filter(|browser| is_set_up(machine, *browser))
        .collect();
    let found: Vec<Value> = here
        .into_iter()
        .map(|browser| {
            json!({
                "id": browser.id(),
                "title": browser.title(),
                "set_up": set_up.contains(&browser),
                "contacted": set_up.contains(&browser)
                    && clip_install::contacted(&machine.config, browser, &set_up),
                "step": clip_install::steps(browser, Os::current(), &extension),
            })
        })
        .collect();
    json!({ "browsers": found })
}

/// `GET /api/browsers`.
fn browsers(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(&browsers_json(&shared.machine))
}

/// Runs `kobo clip install` or `uninstall` for one browser and answers with
/// what it said and how the browsers stand afterwards.
///
/// Run and waited for rather than made a job: it writes a few small files
/// and is done in well under a second.
fn clip_command(shared: &Arc<Shared>, request: &mut Request<'_>, verb: &str) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let machine = &shared.machine;
    let Some(browser) = text(&body, "browser")
        .and_then(Browser::named)
        .filter(|browser| browsers_here(machine).contains(browser))
    else {
        return bad("That browser was not found on this computer.");
    };
    let output = crate::console::background_command(&machine.program)
        .args(["clip", verb, "--browser", browser.id()])
        .stdin(std::process::Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return failed(&format!("Couldn’t start the Cobalt helper. {error}")),
    };
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        return failed(&super::reasons::browser(
            browser.title(),
            verb == "install",
            &said,
        ));
    }
    let mut answer = browsers_json(machine);
    answer["said"] = Value::String(said);
    Response::ok(&answer)
}

/// `POST /api/browsers/setup`.
fn set_up_browser(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    clip_command(shared, request, "install")
}

/// `POST /api/browsers/remove`.
fn forget_browser(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    clip_command(shared, request, "uninstall")
}

/// Where the things that wait for a reader are kept.
fn queue_of(machine: &Machine) -> PathBuf {
    machine.config.join("clip").join("queue")
}

/// Where a send can go, what is waiting to, and whether it goes by itself.
///
/// What is waiting is the answer `kobo queue list --json` gives, made by
/// the function that makes it there, with the saved readers beside it.
fn send_answer(machine: &Machine) -> Value {
    let saved = readers::Store::load(&machine.config.join("readers")).unwrap_or_default();
    let mut answer = queue::listing(
        &delivery::waiting(&queue_of(machine)),
        &saved,
        &machine.agent,
        &machine.config,
    );
    answer["readers"] = saved
        .readers
        .iter()
        .map(|reader| json!({ "name": reader.nickname, "paired": reader.paired }))
        .collect();
    // What was sent, and what could not be, newest first, so a send from a
    // browser that landed at once, or did not land at all, is still seen.
    answer["history"] = crate::sent_history::history_json(&crate::sent_history::recent(
        &queue_of(machine),
        crate::sent_history::HISTORY_SHOWN,
    ));
    // The last thing the keeper of the Sync helper did while this window
    // was open, said once by the window.
    answer["helper"] = crate::sidekick::keep::heard_json();
    answer
}

/// `GET /api/send`: where a send can go and what is waiting to.
fn sending(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(&send_answer(&shared.machine))
}

/// `POST /api/send/forget`: takes one waiting thing out of the queue
/// without sending it, as `kobo queue remove` does.
///
/// The thing is named by the id the listing gave, and only an id that is in
/// the queue now is acted on, so what arrives from the page is never a path.
fn forget_waiting(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let machine = &shared.machine;
    let queue = queue_of(machine);
    let Some(id) = text(&body, "id") else {
        return bad("Name what to remove.");
    };
    if !delivery::waiting(&queue).iter().any(|entry| entry.id == id) {
        // Sent or removed since the list was drawn. The list is what was
        // asked for, and the fresh one shows it gone.
        return Response::ok(&send_answer(machine));
    }
    match delivery::remove(&queue, id) {
        Ok(_) => Response::ok(&send_answer(machine)),
        Err(why) => conflict("busy", &why),
    }
}

/// `POST /api/send/background`: turns sending with no window open on or
/// off, as `kobo queue background on` and `off` do.
fn set_background(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Some(on) = body.get("on").and_then(Value::as_bool) else {
        return bad("Say whether background sending is to be on.");
    };
    let machine = &shared.machine;
    if let queue::Background::Unsupported(why) = machine.agent.state() {
        return Response::refusal(422, "Unprocessable Content", "unsupported", &why);
    }
    match machine.agent.set(on) {
        Ok(_) => Response::ok(&send_answer(machine)),
        Err(why) => failed(&why),
    }
}

/// A file name that is safe to create in a folder and to pass to a command.
///
/// What the page sends is what the owner's file is called, which can be
/// anything. Only the last component is kept, so the name cannot climb out
/// of its folder. Characters a file name cannot hold on some system become
/// underscores. A leading dash would be read by `kobo send` as an option and
/// a leading dot would hide the file, so neither survives. The extension is
/// kept whole when the rest is shortened, because the extension is how the
/// file is matched to the app that opens it.
pub(super) fn safe_name(offered: &str) -> String {
    let last = offered.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches(['-', '.']).trim();
    if cleaned.is_empty() {
        return "file".to_owned();
    }
    let (stem, extension) = match cleaned.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && extension.chars().count() <= 12 => {
            (stem, Some(extension))
        }
        _ => (cleaned, None),
    };
    let stem: String = stem.chars().take(96).collect();
    match extension {
        Some(extension) => format!("{stem}.{extension}"),
        None => stem,
    }
}

fn companion_json(companion: Companion) -> Value {
    json!({
        "name": companion.name(),
        "title": companion.title(),
        "purpose": companion.purpose(),
        "replaces": companion.replaces(),
    })
}

/// `POST /api/send/file`: receives a file and says which app opens it.
///
/// The bytes go straight to a file in a folder of their own. Which app
/// takes the file is then decided the way `kobo send` decides it, and the
/// two questions a terminal would be asked are sent back as data instead:
/// which app, when more than one opens this kind of file, and whether to
/// replace, when the app keeps one thing at a time.
fn receive_file(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let machine = &shared.machine;
    let Ok(_receiving) = machine.receiving.lock() else {
        return failed("another file is still arriving");
    };
    let (upload, bytes) = match receive(machine, request) {
        Ok(received) => received,
        Err(refusal) => return refusal,
    };
    offer_upload(machine, upload, bytes)
}

fn can_convert_pdf(machine: &Machine, name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        && crate::pdf::extraction_helper(&machine.program).is_some()
}

fn offer_upload(machine: &Machine, upload: Upload, bytes: u64) -> Response {
    let mut answer = json!({ "upload": upload.id, "name": upload.name, "bytes": bytes });
    match detect::choose(&detect::candidates(&upload.folder.join(&upload.name)), None) {
        Ok(companion) => {
            answer["app"] = companion_json(companion);
            if companion == Companion::Books
                && kobo_policy::audio_library::Kind::from_name(&upload.name).is_some()
            {
                answer["app"]["title"] = json!("Audiobooks");
                answer["app"]["purpose"] = json!("audio files to listen to");
            }
            if companion == Companion::Flashcards
                && crate::flashcards::replaces_every_deck(&upload.name)
            {
                answer["app"]["replaces"] = json!("collection of decks");
            }
        }
        Err(detect::ChooseError::Ambiguous(offered)) => {
            answer["choices"] = offered.into_iter().map(companion_json).collect();
            answer["can_convert"] = json!(can_convert_pdf(machine, &upload.name));
        }
        Err(detect::ChooseError::Message(why)) => {
            let _ = fs::remove_dir_all(&upload.folder);
            return Response::refusal(
                422,
                "Unprocessable Content",
                "unsupported_file",
                console::display(&why),
            );
        }
    }
    keep(machine, upload);
    Response::ok(&answer)
}

/// Writes the body of a request to a file in a folder of its own, under the
/// name the page gave once that has been made safe, and says how large it
/// was. The caller holds `receiving`, so one file arrives at a time.
fn receive(machine: &Machine, request: &mut Request<'_>) -> Result<(Upload, u64), Response> {
    let name = safe_name(&request.head.query("name").unwrap_or_default());
    store_upload(machine, name, |file| request.save(file))
}

fn store_upload(
    machine: &Machine,
    name: String,
    save: impl FnOnce(&mut fs::File) -> Result<u64, Malformed>,
) -> Result<(Upload, u64), Response> {
    let id = {
        let Ok(mut uploads) = machine.uploads.lock() else {
            return Err(failed("the received files could not be listed"));
        };
        uploads.given += 1;
        uploads.given
    };
    let folder = machine.scratch.join(format!("file-{id}"));
    let received = fs::create_dir_all(&folder)
        .and_then(|()| fs::File::create(folder.join(&name)))
        .map_err(|_| Malformed::Incomplete)
        .and_then(|mut file| save(&mut file));
    match received {
        Ok(bytes) => Ok((Upload { id, folder, name }, bytes)),
        Err(why) => {
            let _ = fs::remove_dir_all(&folder);
            Err(Response::malformed(why))
        }
    }
}

/// Keeps a received file until it is asked for by its number.
///
/// Only now, with the new file whole and wanted, does an old one make way
/// for it. A file that was refused must not cost the owner one they were
/// about to send.
fn keep(machine: &Machine, upload: Upload) {
    if let Ok(mut uploads) = machine.uploads.lock() {
        uploads.waiting.push(upload);
        while uploads.waiting.len() > MOST_UPLOADS {
            let oldest = uploads.waiting.remove(0);
            let _ = fs::remove_dir_all(oldest.folder);
        }
    }
}

/// Takes the received file a request names by its number, so that it is
/// used once and by one job.
fn take(machine: &Machine, body: &Value) -> Result<Upload, Response> {
    let wanted = body.get("upload").and_then(Value::as_u64);
    machine
        .uploads
        .lock()
        .ok()
        .and_then(|mut uploads| {
            let position = uploads
                .waiting
                .iter()
                .position(|upload| Some(upload.id) == wanted)?;
            Some(uploads.waiting.remove(position))
        })
        .ok_or_else(|| {
            Response::refusal(
                404,
                "Not Found",
                "not_found",
                "That file is no longer here. Choose it again.",
            )
        })
}

/// The saved reader a request names, as the flags that send to it.
///
/// No name is the reader `kobo setup` saved, which needs no flag. A name
/// has to be one in the store, so that what follows `--reader` on the
/// command line is always something this computer already wrote down.
fn reader_flags(machine: &Machine, body: &Value) -> Result<Vec<String>, Response> {
    let Some(name) = text(body, "reader").filter(|name| !name.is_empty()) else {
        return Ok(Vec::new());
    };
    let saved = readers::Store::load(&machine.config.join("readers")).unwrap_or_default();
    if saved.find(name).is_none() {
        return Err(bad("No reader is saved under that name."));
    }
    Ok(vec!["--reader".to_owned(), name.to_owned()])
}

/// Optional file and article delivery flags default to immediate sending
/// for existing clients. Refuse invalid options instead of silently sending now.
fn send_flag(body: &Value, key: &str) -> Result<bool, Response> {
    match body.get(key) {
        None => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(bad("Choose whether to enable this sending option.")),
    }
}

fn book_options(machine: &Machine, body: &Value, upload: &Upload) -> Result<Vec<String>, Response> {
    let later = send_flag(body, "later")?;
    let convert = send_flag(body, "as_epub")?;
    let resend = send_flag(body, "resend")?;
    if resend && later {
        return Err(bad("Choose Send to check the reader again."));
    }
    if !later && !convert && !resend {
        return Ok(Vec::new());
    }

    let choices = detect::candidates(&upload.folder.join(&upload.name));
    if !choices.contains(&Companion::Books)
        || text(body, "to").is_some_and(|app| app != "books")
        || (choices.len() > 1 && text(body, "to").is_none())
        || body["replace"] == true
    {
        return Err(bad("Choose Books to use these sending options."));
    }

    let mut flags = Vec::new();
    if convert {
        if !can_convert_pdf(machine, &upload.name) {
            return Err(bad(
                "Choose a PDF and install Cobalt for Mac to convert it.",
            ));
        }
        flags.push("--as-epub".to_owned());
    }
    if later {
        flags.push("--later".to_owned());
    }
    if resend {
        flags.push("--resend".to_owned());
    }
    Ok(flags)
}

/// `POST /api/send/start`: sends a received file with `kobo send`.
///
/// The command runs in the file's own folder and is given the bare name, so
/// that what it says is "Sent Winter.cbz to Panels" and not the path of a
/// temporary folder. The file is deleted when the command ends, whichever
/// way it ends.
fn send_file(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let machine = &shared.machine;
    let mut arguments = vec!["send".to_owned()];
    if let Some(app) = text(&body, "to") {
        let Some(companion) = Companion::ALL
            .into_iter()
            .find(|companion| companion.name() == app)
        else {
            return bad("No app by that name takes files.");
        };
        arguments.push("--to".to_owned());
        arguments.push(companion.name().to_owned());
    }
    if body.get("replace").and_then(Value::as_bool) == Some(true) {
        arguments.push("--replace".to_owned());
    }
    match reader_flags(machine, &body) {
        Ok(flags) => arguments.extend(flags),
        Err(refusal) => return refusal,
    }
    if let Some(title) = shared.jobs.busy(Kind::Send) {
        return busy(&title);
    }
    let upload = match take(machine, &body) {
        Ok(upload) => upload,
        Err(refusal) => return refusal,
    };
    match book_options(machine, &body, &upload) {
        Ok(options) => arguments.extend(options),
        Err(refusal) => {
            keep(machine, upload);
            return refusal;
        }
    }
    if crate::flashcards::replaces_every_deck(&upload.name) && body["replace"] != true {
        keep(machine, upload);
        return bad("Confirm replacing every deck on the reader first.");
    }
    // The name lost any leading dash when the file was received, so it
    // cannot be read as an option wherever on the line it stands.
    arguments.insert(1, upload.name.clone());
    let folder = upload.folder.clone();
    start_command(
        shared,
        Kind::Send,
        &format!("Sending {}", upload.name),
        None,
        arguments,
        Some(upload.folder),
        move || {
            let _ = fs::remove_dir_all(folder);
        },
    )
}

/// An address `kobo clip` can be handed.
///
/// Only the two schemes a web page has. The scheme check is also what makes
/// the address safe as an argument: nothing that begins `http` can be read
/// as an option. Spaces and control characters are refused rather than
/// escaped, because a pasted address that contains them is two things or a
/// mistake.
fn web_address(offered: &str) -> Option<&str> {
    let address = offered.trim();
    let has_scheme = ["http://", "https://"].iter().any(|scheme| {
        address
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            && address.len() > scheme.len()
    });
    (has_scheme
        && address.len() <= 2048
        && !address
            .chars()
            .any(|character| character.is_whitespace() || character.is_control()))
    .then_some(address)
}

/// `POST /api/send/address`: sends a web article with `kobo clip`.
fn send_address(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Some(address) = text(&body, "url").and_then(web_address) else {
        return bad("Enter a web address that starts with http:// or https://.");
    };
    let mut arguments = vec!["clip".to_owned(), address.to_owned()];
    match body.get("pictures") {
        None => {}
        Some(value) if value == "grey" => {}
        Some(value) if value == "colour" => arguments.push("--colour".to_owned()),
        Some(value) if value == "none" => arguments.push("--no-pictures".to_owned()),
        Some(_) => return bad("Choose grey, colour or no pictures."),
    }
    match send_flag(&body, "later") {
        Ok(true) => arguments.push("--later".to_owned()),
        Ok(false) => {}
        Err(refusal) => return refusal,
    }
    match reader_flags(&shared.machine, &body) {
        Ok(flags) => arguments.extend(flags),
        Err(refusal) => return refusal,
    }
    start_command(
        shared,
        Kind::Send,
        "Sending an article",
        None,
        arguments,
        None,
        || {},
    )
}

/// `POST /api/send/queue`: sends what is waiting with `kobo queue send`.
fn send_waiting(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let mut arguments = vec!["queue".to_owned(), "send".to_owned()];
    match reader_flags(&shared.machine, &body) {
        Ok(flags) => arguments.extend(flags),
        Err(refusal) => return refusal,
    }
    start_command(
        shared,
        Kind::Send,
        "Sending what is waiting",
        None,
        arguments,
        None,
        || {},
    )
}

/// The dictionaries on a mounted reader and how much of what the reader
/// loads they take, as a front end lists them.
fn dictionaries_json(reader: &setup::Mounted) -> Result<Value, Response> {
    crate::dict::on_volume(&reader.volume)
        .map(|shelved| crate::dict::shelved_json(&shelved))
        .map_err(|why| failed(&why))
}

/// The same for a saved reader that is running Cobalt, on Wi-Fi or on the
/// cable link: `kobo dict list --json --reader NAME`, which asks the reader.
///
/// A mounted reader is read from its card because its Cobalt is not running
/// to be asked. This is the other half, so the dictionaries of a reader are
/// in the window whichever way it is connected. The name has to be one the
/// store holds before it is put on a command line.
fn dictionaries_of_saved(shared: &Shared, name: &str) -> Result<Value, Response> {
    let line = ["dict", "list", "--json", "--reader", name].map(str::to_owned);
    companions::run_json(&shared.machine.program, &line)
}

/// `GET /api/dictionaries`: the dictionaries on a reader. With `volume`, a
/// reader on the cable, as `kobo dict list --volume` reads them from the
/// card. With `reader`, a saved reader that is running Cobalt, as `kobo dict
/// list --reader` asks it.
fn dictionaries(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let listed = if let Some(named) = request.head.query("reader") {
        wifi_reader(&shared.machine, Some(&named), true)
            .and_then(|name| dictionaries_of_saved(shared, &name))
    } else {
        let volume = request.head.query("volume");
        named_reader(shared, volume.as_deref()).and_then(|reader| dictionaries_json(&reader))
    };
    match listed {
        Ok(answer) => Response::ok(&answer),
        Err(refusal) => refusal,
    }
}

/// `POST /api/dictionaries/file`: receives a dictionary to install.
///
/// One file is what a page can hand over, so it is one of the two kinds
/// that are whole in one file: a Cobalt dictionary, or a zipped one in the
/// `StarDict` format. An `.ifo` alone is refused here with what to do
/// about it, because the command would look for the two files that belong
/// beside it and find a folder with nothing else in it.
fn receive_dictionary(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let machine = &shared.machine;
    let offered = safe_name(&request.head.query("name").unwrap_or_default());
    let kind = Path::new(&offered)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(kind.as_str(), "tsv" | "zip") {
        let why = if matches!(kind.as_str(), "ifo" | "idx" | "dict" | "dz") {
            "A StarDict dictionary is several files that belong together. Put its .ifo, .idx \
             and .dict files in one .zip and choose the zip."
        } else {
            "That is not a dictionary Cobalt can install. Choose a .tsv file, or a StarDict \
             dictionary in a .zip."
        };
        return Response::refusal(422, "Unprocessable Content", "unsupported_file", why);
    }
    let Ok(_receiving) = machine.receiving.lock() else {
        return failed("another file is still arriving");
    };
    match receive(machine, request) {
        Ok((upload, bytes)) => {
            let answer = json!({ "upload": upload.id, "name": upload.name, "bytes": bytes });
            keep(machine, upload);
            Response::ok(&answer)
        }
        Err(refusal) => refusal,
    }
}

/// `POST /api/dictionaries/install`: installs a received dictionary on a
/// mounted reader with `kobo dict install --volume`, which converts it,
/// reads the result back, and refuses one that would not fit beside what
/// is there before it writes anything.
fn install_dictionary(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    // A saved reader that is running Cobalt, or one mounted on the cable.
    let (place, volume) = if let Some(named) = text(&body, "reader") {
        match wifi_reader(&shared.machine, Some(named), false) {
            Ok(name) => (["--reader".to_owned(), name], None),
            Err(refusal) => return refusal,
        }
    } else {
        let reader = match named_reader(shared, text(&body, "volume")) {
            Ok(reader) => reader,
            Err(refusal) => return refusal,
        };
        if let Err(refusal) = card_takes_writes(shared, &reader) {
            return refusal;
        }
        let path = reader.volume.to_string_lossy().into_owned();
        (["--volume".to_owned(), path], Some(reader.volume))
    };
    if let Some(title) = shared.jobs.busy(Kind::Reader) {
        return busy(&title);
    }
    let upload = match take(&shared.machine, &body) {
        Ok(upload) => upload,
        Err(refusal) => return refusal,
    };
    let folder = upload.folder.clone();
    let mut line = vec!["dict".to_owned(), "install".to_owned(), upload.name];
    line.extend(place);
    start_command(
        shared,
        Kind::Reader,
        "Installing a dictionary",
        volume.as_deref(),
        line,
        Some(upload.folder),
        move || {
            let _ = fs::remove_dir_all(folder);
        },
    )
}

/// `POST /api/dictionaries/remove`: removes one dictionary from a mounted
/// reader with `kobo dict remove --volume` and answers with what is left.
///
/// The name has to be one the reader's own listing gives, so what follows
/// `remove` on the command line is never the page's word for something.
fn remove_dictionary(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    if let Some(named) = text(&body, "reader") {
        return remove_dictionary_of_saved(shared, named, text(&body, "name"));
    }
    let reader = match named_reader(shared, text(&body, "volume")) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = reader_is_free(shared).and_then(|()| card_takes_writes(shared, &reader)) {
        return refusal;
    }
    let listed = match crate::dict::on_volume(&reader.volume) {
        Ok(listed) => listed,
        Err(why) => return failed(&why),
    };
    let Some(shelf) = text(&body, "name")
        .and_then(|name| listed.iter().find(|shelf| shelf.name == name))
        .filter(|shelf| !shelf.name.starts_with('-'))
    else {
        return no_such_dictionary();
    };
    let output = crate::console::background_command(&shared.machine.program)
        .args(["dict", "remove", &shelf.name, "--volume"])
        .arg(&reader.volume)
        .stdin(std::process::Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => match dictionaries_json(&reader) {
            Ok(mut answer) => {
                answer["removed"] = json!(shelf.name);
                Response::ok(&answer)
            }
            Err(refusal) => refusal,
        },
        Ok(output) => failed(&format!(
            "{} could not be removed. {}",
            shelf.name,
            console::display(String::from_utf8_lossy(&output.stderr).trim())
        )),
        Err(error) => failed(&format!("Couldn’t start the Cobalt helper. {error}")),
    }
}

fn no_such_dictionary() -> Response {
    Response::refusal(
        404,
        "Not Found",
        "not_found",
        "No dictionary by that name is on this reader.",
    )
}

/// [`remove_dictionary`] for a saved reader that is running Cobalt.
///
/// The same rule about the name holds: it has to be one the reader's own
/// listing gives, asked for here before anything is removed, so the word
/// after `remove` on the command line is never the page's.
fn remove_dictionary_of_saved(shared: &Arc<Shared>, named: &str, wanted: Option<&str>) -> Response {
    let name = match wifi_reader(&shared.machine, Some(named), false) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = reader_is_free(shared) {
        return refusal;
    }
    let listed = match dictionaries_of_saved(shared, &name) {
        Ok(listed) => listed,
        Err(refusal) => return refusal,
    };
    let Some(shelf) = wanted
        .filter(|wanted| !wanted.starts_with('-'))
        .filter(|wanted| {
            listed["dictionaries"]
                .as_array()
                .is_some_and(|shelves| shelves.iter().any(|shelf| shelf["name"] == **wanted))
        })
    else {
        return no_such_dictionary();
    };
    let line = ["dict", "remove", shelf, "--reader", &name].map(str::to_owned);
    if let Err(refusal) = companions::run_change(&shared.machine.program, &line) {
        return refusal;
    }
    match dictionaries_of_saved(shared, &name) {
        Ok(mut answer) => {
            answer["removed"] = json!(shelf);
            Response::ok(&answer)
        }
        Err(refusal) => refusal,
    }
}

/// What the job that updates this computer is called.
const UPDATING: &str = "Updating Cobalt on this computer";

/// `POST /api/update`: updates the kobo command, and the Mac app installed
/// beside it, with `kobo update`.
///
/// The channel is the one the selected host came from and is never taken
/// from the page: a window has no business moving an installation from
/// beta to stable, or back, as a side effect of a button that says Update.
/// The command that is running keeps running afterwards. The installer
/// selects the new host beside it, and the state says so from then on.
fn update(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    if let Err(refusal) = request.json() {
        return refusal;
    }
    let Some(host) = (shared.machine.host)() else {
        return conflict(
            "refused",
            "This copy can’t update itself. Install Cobalt from https://bandarlabs.github.io/Cobalt/ to enable updates.",
        );
    };
    if !host.running {
        return conflict(
            "refused",
            &format!(
                "Cobalt {} is installed. Reopen Cobalt to use the new version.",
                host.version
            ),
        );
    }
    start_command(
        shared,
        Kind::Computer,
        UPDATING,
        None,
        vec!["update".to_owned(), "--channel".to_owned(), host.channel],
        None,
        || {},
    )
}

/// How long a check waits for the reader to answer. Long enough for a
/// reader that was woken a moment ago to rejoin Wi-Fi, and short enough
/// that an owner watching a bar is told before they have given up on it.
const CHECK_SECONDS: u32 = 20;

/// `POST /api/reader/check`: asks a saved reader to answer over Wi-Fi with
/// `kobo wait`, which opens a shell on it and writes nothing.
///
/// It is the one question an owner has when nothing they send arrives, and
/// the command that answers it needs nothing but ssh. `kobo doctor` reads
/// far more, and builds what it uploads from a source checkout, which a
/// copy put here by the installer does not have. With one reader saved the
/// request need not name it; the name on the line is always one from the
/// store.
fn check_reader(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let saved = saved_readers(&shared.machine);
    let named = text(&body, "reader").filter(|name| !name.is_empty());
    let name = match (named, saved.readers.as_slice()) {
        (Some(name), _) => match saved.find(name) {
            Some(reader) => reader.nickname.clone(),
            None => return bad("No reader is saved under that name."),
        },
        (None, [only]) => only.nickname.clone(),
        (None, []) => {
            return conflict(
                "refused",
                "No reader is saved on this computer, so there is none to check. Installing \
                 Cobalt from Reader saves one.",
            )
        }
        (None, _) => return bad("Name the reader to check."),
    };
    start_command(
        shared,
        Kind::Send,
        "Checking the reader",
        None,
        vec![
            "wait".to_owned(),
            "--reader".to_owned(),
            name,
            "--timeout".to_owned(),
            CHECK_SECONDS.to_string(),
        ],
        None,
        || {},
    )
}

/// The saved reader a Wi-Fi question or change is for, by the same rule
/// [`check_reader`] uses: the one named, which has to be in the store, or the
/// only one there is.
///
/// A question with no reader to put it to is answered as not found, the way
/// every question here answers something that is not there. A change is
/// refused as a check is.
pub(super) fn reader_named(
    machine: &Machine,
    named: Option<&str>,
    question: bool,
) -> Result<String, Response> {
    wifi_reader(machine, named, question)
}

fn wifi_reader(machine: &Machine, named: Option<&str>, question: bool) -> Result<String, Response> {
    let saved = saved_readers(machine);
    let not_found = |message: &str| Response::refusal(404, "Not Found", "not_found", message);
    match (
        named.filter(|name| !name.is_empty()),
        saved.readers.as_slice(),
    ) {
        (Some(name), _) => match saved.find(name) {
            Some(reader) => Ok(reader.nickname.clone()),
            None if question => Err(not_found("No reader is saved under that name.")),
            None => Err(bad("No reader is saved under that name.")),
        },
        (None, [only]) => Ok(only.nickname.clone()),
        (None, []) => {
            let message = "No reader is saved on this computer, so there is none to ask. \
                           Installing Cobalt from Reader saves one.";
            Err(if question {
                not_found(message)
            } else {
                conflict("refused", message)
            })
        }
        (None, _) => Err(bad("Name the reader.")),
    }
}

/// Runs `kobo session` for a saved reader and waits for it, answering what
/// it printed or the refusal that says why it could not.
fn session_command(machine: &Machine, name: &str, flags: &[&str]) -> Result<String, Response> {
    let output = crate::console::background_command(&machine.program)
        .args(["session", "--reader", name])
        .args(flags)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| failed(&format!("Couldn’t start the Cobalt helper. {error}")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // The command's own category for a reader it could not reach, which is
    // the trouble an owner can do something about.
    if output.status.code() == Some(i32::from(console::EXIT_TARGET)) {
        return Err(Response::refusal(
            502,
            "Bad Gateway",
            "unreachable",
            super::reasons::SILENT,
        ));
    }
    Err(failed(&format!(
        "The reader's Wi-Fi setting could not be read or changed. {}",
        console::display(String::from_utf8_lossy(&output.stderr).trim())
    )))
}

/// The Wi-Fi setting as `kobo session --status` reports it.
///
/// `unset` and `false` are both off, because a reader with no setting keeps
/// its own default, and that default lets Wi-Fi go. Anything the status could
/// not read is null rather than a guess the window would draw as fact.
fn wifi_json(said: &str) -> Value {
    let line = |name: &str| {
        said.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':').map(str::trim))
    };
    let on = match line("ForceWifiOn") {
        Some(value) if value.eq_ignore_ascii_case("true") => json!(true),
        Some(value) if value.eq_ignore_ascii_case("false") || value == "unset" => json!(false),
        _ => Value::Null,
    };
    let pending_restart = match line("ForceWifiOn_pending_restart") {
        Some("yes") => json!(true),
        Some("no") => json!(false),
        _ => Value::Null,
    };
    json!({
        "on": on,
        "supported": line("ForceWifiOn_supported") == Some("yes"),
        "pending_restart": pending_restart,
    })
}

/// `GET /api/reader/wifi`: whether a saved reader keeps Wi-Fi on while it
/// is awake, from what `kobo session --status` reads on it. Reading it
/// changes nothing, on the reader or here.
fn reader_wifi(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let named = request.head.query("reader");
    let name = match wifi_reader(&shared.machine, named.as_deref(), true) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    match session_command(&shared.machine, &name, &["--status"]) {
        Ok(said) => Response::ok(&wifi_json(&said)),
        Err(refusal) => refusal,
    }
}

/// `POST /api/reader/wifi/set`: turns Wi-Fi always on or off on a saved reader
/// with `kobo session --wifi-always-on`, then answers as the question does.
///
/// It is exactly the command, so it deletes the record an older setup kept
/// and the owner's choice is never put back by a later session. It does not
/// restart the reader. Cobalt reads the setting each time the reader would
/// sleep, and the Kobo reader at its next start, which `pending_restart`
/// says is still to come.
fn set_reader_wifi(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Some(on) = body.get("on").and_then(Value::as_bool) else {
        return bad("Say whether Wi-Fi stays on, as true or false.");
    };
    let name = match wifi_reader(&shared.machine, text(&body, "reader"), false) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    let switch = if on { "on" } else { "off" };
    if let Err(refusal) = session_command(&shared.machine, &name, &["--wifi-always-on", switch]) {
        return refusal;
    }
    match session_command(&shared.machine, &name, &["--status"]) {
        Ok(said) => Response::ok(&wifi_json(&said)),
        Err(refusal) => refusal,
    }
}

/// `GET /api/report`: the snapshot `kobo report` writes for a helper, as
/// text for the front end to save wherever the owner says.
///
/// Without paths, which is the command's own default: the report is made
/// to be sent to somebody else, and a file name can say more about its
/// owner than a version number ever does.
fn report(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(&json!({ "text": (shared.machine.report)() }))
}

/// The longest token or password taken from the page: the longest the
/// command will read. One it would refuse is refused here, where the form
/// can say so, and not after it has been handed over.
const MOST_TOKEN: usize = kobo_protocol::MAX_APP_SECRET_BYTES;

/// `POST /api/apps/connect`: connects an account app with `kobo connect`,
/// which checks the token against its server before anything reaches the
/// reader.
///
/// The token goes to the command on its standard input and nowhere else.
/// It is not put on the command line, where every process on the computer
/// could read it, and nothing the job says repeats it. The app is one from
/// the command's own table, the server has been through the rule the
/// command applies to a typed address, and the reader is one from the store.
fn connect_account(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    if text(&body, "app") == Some("readlater") {
        return panels::wallabag(shared, &body);
    }
    let Some(account) = text(&body, "app").and_then(|app| {
        crate::account::ACCOUNTS
            .iter()
            .find(|account| account.app == app)
    }) else {
        return bad("That app has no account to connect from here.");
    };
    let form = account.form();
    let mut arguments = vec!["connect".to_owned(), account.app.to_owned()];
    if form.asks_server {
        match account.server(text(&body, "server").unwrap_or_default()) {
            Ok(server) => {
                arguments.push("--server".to_owned());
                arguments.push(server);
            }
            Err(why) => return bad(&why),
        }
    }
    if form.asks_username {
        let Some(username) = text(&body, "username").map(str::trim).filter(|username| {
            !username.is_empty()
                && !username.contains(':')
                && !username.chars().any(char::is_control)
        }) else {
            return bad("Enter the username, without a colon.");
        };
        arguments.push("--username".to_owned());
        arguments.push(username.to_owned());
    }
    let what = if form.asks_username {
        "password"
    } else {
        "token"
    };
    let token = text(&body, "token").map(str::trim).unwrap_or_default();
    if token.len() > MOST_TOKEN {
        return bad(&format!(
            "The {what} must be {MOST_TOKEN} characters or fewer."
        ));
    }
    if token.is_empty() || token.chars().any(char::is_control) {
        return bad(&format!("Enter the {what}."));
    }
    arguments.push("--stdin".to_owned());
    match reader_flags(&shared.machine, &body) {
        Ok(flags) => arguments.extend(flags),
        Err(refusal) => return refusal,
    }
    with_input(
        shared,
        &format!("Connecting {}", account.title),
        arguments,
        token.to_owned(),
    )
}

fn with_input(
    shared: &Arc<Shared>,
    title: &str,
    arguments: Vec<String>,
    input: String,
) -> Response {
    let program = shared.machine.program.clone();
    let started = shared.jobs.start(
        Kind::Send,
        title,
        None,
        move |job| jobs::run_child_given(&program, &arguments, None, Some(&input), job),
        || {},
    );
    match started {
        Ok(id) => Response::ok(&json!({ "job": id })),
        Err(title) => busy(&title),
    }
}

/// `GET /api/job`: how a job is going and what it has said since `from`.
fn job(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let id = request
        .head
        .query("id")
        .and_then(|id| id.parse::<u64>().ok());
    let from = request
        .head
        .query("from")
        .and_then(|from| from.parse::<usize>().ok())
        .unwrap_or(0);
    match id.and_then(|id| shared.jobs.find(id)) {
        Some(job) => Response::ok(&with_arrival(&job, job.report(from))),
        None => Response::refusal(
            404,
            "Not Found",
            "not_found",
            "That job is not remembered any more.",
        ),
    }
}

/// Stop a test question or resumable OCR download by its current job id.
fn stop_job(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(id) = body["id"].as_u64() else {
        return bad("Choose a running job.");
    };
    if shared.jobs.find(id).is_some_and(|job| job.request_stop()) {
        Response::ok(&json!({ "stopping": true }))
    } else {
        conflict(
            "not_stoppable",
            "That job can’t be stopped or has finished.",
        )
    }
}

/// `POST /api/goodbye`: the page is closing. The server notes it and waits
/// a moment to see whether it comes back, which a reload does.
fn goodbye(_: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(&json!({}))
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
