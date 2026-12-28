//! `kobo clip`: a web article made into a book and sent to the reader.
//!
//! The page is read the way a browser's reader mode reads it and written as
//! an EPUB the reader opens like any other book. It goes to the reader's
//! Articles shelf over the connection `kobo send` uses, or waits on this
//! computer while the reader is asleep; `--out` saves it to a folder
//! instead. The browser extension and the Safari service reach the same code
//! through `native-host` and `install`.

use super::clip_delivery as delivery;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const USAGE: &str = "\
usage: kobo clip URL [--sim | --device IP | --reader NAME] [--colour] [--no-pictures]
       kobo clip PAGE.html --url URL [same options]
       kobo clip URL --out FILE.epub|FOLDER
       kobo clip URL --later
       kobo clip sync [--sim | --device IP | --reader NAME] [--saved-only] [--json]
       kobo clip install --browser chrome|edge|brave|chromium|firefox|safari | --all
       kobo clip uninstall [--browser NAME | --all]

Makes a web article into an EPUB, as a browser's reader mode shows it: the
text, headings, lists, tables, code, and figures with their captions, with
the menus, advertisements, share buttons and cookie notices left out. The
story starts on the first page, under its headline with the site, the
author and the date, and ends with a link back to the page. Pictures are
fitted to the reader's screen and turned grey; --colour keeps their colour,
and --no-pictures leaves them out. An arXiv abstract page becomes a book of
the paper itself where arXiv serves the paper as a web page, and of the
abstract with a note where it does not.

The book goes to your Kobo's Articles shelf, the saved reader unless a
target is named. A reader that is asleep or away gets it later: it waits on
this computer and goes over the next time the reader is on Wi-Fi, if
background sending is on (kobo queue background on) or Cobalt is open. Sync
on the reader's Articles shelf fetches it too, and so does the next clip that
finds the reader awake. --later keeps it waiting without trying now. --out
saves it to a file or folder on this computer instead and sends nothing.
A page clipped again replaces the copy the reader has, under the same name,
when anything in it changed, and leaves it alone when nothing did.

kobo clip sync sends what is waiting now, books kept by kobo send among it.
--saved-only sends only to a reader saved on this computer that proves it is
that reader with the key it was saved with, which is how Sync on the reader
is answered; --json prints the result as one line for a program.
kobo queue lists what is waiting and removes what was sent by mistake.

install adds Send to Kobo to a browser's toolbar and right-click menu, and
uninstall takes it away again.";

struct Request {
    source: Source,
    out: Option<PathBuf>,
    /// Keep it for the reader rather than saving it to a folder.
    later: bool,
    options: kobo_article::Options,
}

/// The largest article that goes to the reader: what the runtime hands
/// Books in one answer. Books opens larger books a range at a time, but an
/// article is opened the moment it lands, so it is kept to the size that
/// opens at once, and that a reader on an older Cobalt can open at all.
/// Pictures past it are left out with a note.
const READER_BOOK_BYTES: usize = kobo_protocol::MAX_LIBRARY_DOCUMENT_BYTES;

pub(crate) enum Source {
    File {
        path: PathBuf,
        url: String,
    },
    /// A page a browser already rendered, as the extension sends it.
    Html {
        html: String,
        url: String,
    },
    /// What the owner selected on a page. It is the whole of what they asked
    /// for, so no paper is looked for behind the page it came from.
    Selection {
        html: String,
        url: String,
    },
    Address(String),
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    match arguments
        .split_first()
        .map(|(verb, rest)| (verb.as_str(), rest))
    {
        Some(("sync", rest)) => return sync(rest),
        Some(("native-host", _)) => return super::clip_host::run(),
        Some(("install", rest)) => return super::clip_install::install(rest),
        Some(("uninstall", rest)) => return super::clip_install::uninstall(rest),
        // Not in the usage: `kobo update` runs it with the new release.
        Some(("refresh", _)) => return super::clip_install::refresh_installed().map(|_| ()),
        // Not in the usage: the Sidekick helper runs it when Export to
        // Reader in Browse asks this computer for the book.
        Some(("for-browse", rest)) => return for_browse(rest),
        _ => {}
    }
    let notify = arguments.iter().any(|word| word == "--notify");
    if notify {
        // Only the Safari service passes --notify. A service installed by an
        // earlier release keeps that release's script until it is written
        // again, so it is brought up to this one for the next time.
        let _ = super::clip_install::refresh_safari_service();
    }
    let arguments: Vec<String> = arguments
        .iter()
        .filter(|word| *word != "--notify")
        .cloned()
        .collect();
    let result = clip(&arguments);
    if notify {
        // The Safari service has no terminal to print to, so the outcome is
        // a notification instead.
        let said = match &result {
            Ok(said) => said.clone(),
            Err(error) => format!(
                "Could not send to your Kobo. {}",
                super::console::display(error)
            ),
        };
        notify_on_this_computer(&said);
    }
    result.map(|_| ())
}

/// Clips, then saves, keeps or sends, and returns the line that says which.
fn clip(arguments: &[String]) -> Result<String, String> {
    let (target, rest) = super::targets::TargetArgs::parse(arguments)?;
    let mut request = parse(&rest)?;
    if request.out.is_some() && !target.is_empty() {
        return Err(
            "--out saves the book in a folder on this computer; leave out --sim, --device and --reader"
                .to_owned(),
        );
    }
    if !target.is_empty() {
        // A wrong target is said before anything is fetched.
        target.resolve()?;
    }
    if request.out.is_none() {
        request.options.max_book_bytes = READER_BOOK_BYTES;
    }
    // A wrong --out is said before anything is fetched too.
    let folder = request
        .out
        .as_deref()
        .map(|out| destination(Some(out)))
        .transpose()?;
    let clipping = make(&request.source, &request.options).inspect_err(|why| {
        if folder.is_none() {
            note_failed(&request.source, why);
        }
    })?;
    let pictures = match clipping.pictures {
        1 => "1 picture".to_owned(),
        count => format!("{count} pictures"),
    };
    let said = if let Some(folder) = folder {
        let path = publish(&folder, &clipping.file_name, &clipping.epub)?;
        format!(
            "Saved {} ({pictures}, {})",
            path.display(),
            size(clipping.epub.len())
        )
    } else {
        let article = article_of(&clipping, Some(request.source.page()));
        let queue = delivery::queue_folder();
        let serial = named_serial(&target)?;
        let landing = if request.later {
            delivery::enqueue(&queue, &article, serial.as_deref())?;
            delivery::Landing::Waiting { why: String::new() }
        } else {
            delivery::send_now(&queue, &article, reader_for(&target), serial.as_deref())?
        };
        match landing {
            delivery::Landing::Landed {
                also,
                already,
                updated,
                ..
            } => {
                let mut said = if already {
                    format!("Already on your Kobo: {}.", clipping.title)
                } else if updated {
                    format!(
                        "Updated on your Kobo: {} ({pictures}, {}).",
                        clipping.title,
                        size(clipping.epub.len())
                    )
                } else {
                    format!(
                        "Landed on your Kobo: {} ({pictures}, {}).",
                        clipping.title,
                        size(clipping.epub.len())
                    )
                };
                if also > 0 {
                    said.push_str(&format!(" {also} more that had been waiting went with it."));
                }
                said
            }
            delivery::Landing::Waiting { why } => format!(
                "Waiting for your Kobo: {}. {why}{}{}",
                clipping.title,
                if why.is_empty() { "" } else { " " },
                super::books::GOES_LATER
            ),
        }
    };
    println!("{said}");
    for note in &clipping.notes {
        println!("{note}");
    }
    Ok(said)
}

/// `kobo clip for-browse URL --out FILE [--colour]`: the book Export to
/// Reader in Browse asked the Sidekick helper for, written where the helper
/// reads it back.
///
/// Made exactly as a clip for the reader is, with the same size limit, so
/// pictures past it are left out with a note rather than the whole book
/// refused. Nothing is queued or noted in the history: the reader asked and
/// is waiting for the answer, and makes the book itself if this fails.
fn for_browse(arguments: &[String]) -> Result<(), String> {
    let request = parse(arguments)?;
    let (Source::Address(_), Some(out), false) = (&request.source, &request.out, request.later)
    else {
        return Err("kobo clip for-browse takes a web address and --out FILE".to_owned());
    };
    let options = kobo_article::Options {
        max_book_bytes: READER_BOOK_BYTES,
        ..request.options
    };
    let clipping = make_with(&request.source, &options, true)?;
    fs::write(out, &clipping.epub).map_err(|error| format!("{}: {error}", out.display()))
}

/// The clipped book as the queue and the reader take it, with the page it
/// came from.
pub(crate) fn article_of(
    clipping: &kobo_article::Clipping,
    url: Option<&str>,
) -> delivery::Article {
    delivery::Article {
        title: clipping.title.clone(),
        site: clipping.site.clone(),
        file_name: clipping.file_name.clone(),
        epub: clipping.epub.clone(),
        url: url.map(str::to_owned),
    }
}

impl Source {
    /// The page this source came from.
    pub(crate) fn page(&self) -> &str {
        match self {
            Self::Address(address) => address,
            Self::File { url, .. } | Self::Html { url, .. } | Self::Selection { url, .. } => url,
        }
    }
}

/// Writes a page that could not be made into a book, or not sent, into the
/// history, so the Send page says what became of it where the browser said
/// nothing.
pub(crate) fn note_failed(source: &Source, why: &str) {
    use super::sent_history::{record, Entry, Outcome};
    let page = source.page();
    let mut failed = Entry::now(
        &super::sent_history::host_and_path(page),
        "article",
        Outcome::Failed,
    );
    failed.url = Some(page.to_owned());
    failed.note = Some(why.to_owned());
    record(&delivery::queue_folder(), &failed);
}

/// Reads the page and makes the book.
pub(crate) fn make(
    source: &Source,
    options: &kobo_article::Options,
) -> Result<kobo_article::Clipping, String> {
    make_with(source, options, false)
}

fn make_with(
    source: &Source,
    options: &kobo_article::Options,
    for_browse: bool,
) -> Result<kobo_article::Clipping, String> {
    let fetch: &dyn kobo_article::Fetch = if for_browse {
        &kobo_article::PublicWeb
    } else {
        &kobo_article::Web
    };
    match source {
        Source::File { path, url } => {
            let bytes = read_page(path)?;
            let html = kobo_article::page_text(&bytes).map_err(|refusal| refusal.to_string())?;
            kobo_article::clip(&html, url, fetch, options)
        }
        Source::Html { html, url } => kobo_article::clip_rendered(html, url, fetch, options),
        Source::Selection { html, url } => kobo_article::clip_selection(html, url, fetch, options),
        Source::Address(address) => {
            eprintln!("Fetching {address}");
            // Read against wherever the address redirected to, so the page's
            // pictures and links resolve as they did in the browser.
            match kobo_article::clip_address(address, fetch, options) {
                Err(refusal) if a_browser_may_help(&refusal) => {
                    match page_in_a_browser(address, for_browse) {
                        None => Err(refusal),
                        Some(Err(why)) => {
                            eprintln!("The page could not be loaded as a browser would: {why}");
                            Err(refusal)
                        }
                        Some(Ok((html, page))) => {
                            kobo_article::clip_rendered(&html, &page, fetch, options)
                        }
                    }
                }
                Ok(downloaded) if is_thin(&downloaded) => {
                    match page_in_a_browser(address, for_browse) {
                        Some(Ok((html, page))) => Ok(fuller(
                            downloaded,
                            kobo_article::clip_rendered(&html, &page, fetch, options).ok(),
                        )),
                        _ => Ok(downloaded),
                    }
                }
                answer => answer,
            }
        }
    }
    .map_err(|refusal| said_of(&refusal))
}

/// Whether a browser might get the article where a download did not.
///
/// A page that fills itself in with scripts arrives as an empty frame, so
/// it reads as no article, or as one that is mostly menus. A check for
/// people, or a site that refuses or fails anything that is not a browser,
/// is the same page kept from a download. A metered site may send a
/// download the opening of its story and fill in the rest with its script
/// for a reader it lets in, so a story behind a paywall is asked for again
/// too. A computer that is offline, or an address that is not a web page, a
/// browser cannot help with.
fn a_browser_may_help(refusal: &kobo_article::Refusal) -> bool {
    use kobo_article::Refusal;
    match refusal {
        Refusal::NotAnArticle | Refusal::MostlyLeftOut | Refusal::Blocked | Refusal::Paywalled => {
            true
        }
        Refusal::Unreachable(why) => !why.contains("offline"),
        _ => false,
    }
}

/// The fewest letters a downloaded article may hold before the browser is
/// asked for the page as well: about two short paragraphs.
///
/// A page that fills itself in with scripts can still hand a download a
/// little text: a stand-in, a teaser, the first paragraph of a story whose
/// rest arrives later. The extractor finds that and makes a book of it, and
/// nothing in the book says the rest is missing. A real article is nearly
/// always longer than this, so a shorter one is checked against the page a
/// browser shows, which costs a few seconds and only for short pages.
const THIN_LETTERS: usize = 600;

/// Whether a downloaded article is short enough to be checked against the
/// page a browser shows, by [`THIN_LETTERS`].
fn is_thin(clipping: &kobo_article::Clipping) -> bool {
    clipping.letters < THIN_LETTERS
}

/// The book of the two that holds more of the article: the browser's when
/// it holds clearly more, so a page that merely loads slower in a browser
/// does not swap one book for an equal one, and the download's otherwise.
fn fuller(
    downloaded: kobo_article::Clipping,
    rendered: Option<kobo_article::Clipping>,
) -> kobo_article::Clipping {
    match rendered {
        Some(rendered) if rendered.letters > downloaded.letters + downloaded.letters / 2 => {
            rendered
        }
        _ => downloaded,
    }
}

/// How long the page is given to load in the browser, beyond the app's own
/// thirty seconds, before it is given up.
const BROWSER_SECONDS: u64 = 45;

/// The page as this computer's own browser engine shows it, and the address
/// it ended at, when there is a browser to ask.
///
/// On a Mac that is the Cobalt app installed beside this program, which
/// loads the page in `WebKit` with nothing shown and nothing kept. Elsewhere,
/// or with no app, there is none, and the download's own answer stands.
fn page_in_a_browser(address: &str, for_browse: bool) -> Option<Result<(String, String), String>> {
    let reader = page_reader(for_browse)?;
    eprintln!("Loading it the way a browser would");
    let out = std::env::temp_dir().join(format!("kobo-page-{}.html", std::process::id()));
    let _ = fs::remove_file(&out);
    let answer = run_page_reader(&reader, address, &out).and_then(|said| {
        let (ended_at, status) = page_reader_answer(&said);
        match status {
            Some(code) if is_missing(code) => Err(format!(
                "the site answers that there is no page at this address ({code})"
            )),
            _ => Ok(ended_at),
        }
    });
    let page = answer.and_then(|ended_at| {
        let bytes =
            fs::read(&out).map_err(|error| format!("its page could not be read: {error}"))?;
        let html = String::from_utf8_lossy(&bytes).into_owned();
        let ended_at = if ended_at.is_empty() {
            address.to_owned()
        } else {
            ended_at
        };
        Ok((html, ended_at))
    });
    let _ = fs::remove_file(&out);
    Some(page)
}

/// The address a page ended at and the HTTP status it came with, from what
/// the page reader printed: the address on its first line, and `status N`
/// on a later one. An app from before the status was printed says only the
/// address, and its page is taken as it always was.
fn page_reader_answer(said: &str) -> (String, Option<u16>) {
    let mut lines = said.lines().map(str::trim);
    let ended_at = lines.next().unwrap_or_default().to_owned();
    let status = lines.find_map(|line| line.strip_prefix("status ")?.trim().parse().ok());
    (ended_at, status)
}

/// Whether a status says the page is not there: not found, or gone for good.
///
/// A browser draws the site's own "page not found" page as readily as an
/// article, and that page has a headline and a paragraph, so it was cut into
/// a book that said only that the page was missing. Other errors are left
/// alone: a site that refuses anything but a browser, or that sends its
/// check for people with an error status, still has the article behind it.
fn is_missing(status: u16) -> bool {
    matches!(status, 404 | 410)
}

/// The program that loads a page as a browser would, when there is one.
fn page_reader(for_browse: bool) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KOBO_PAGE_READER") {
        return Some(PathBuf::from(path));
    }
    // Only Sidekick supplies a browser with a public-only proxy.
    if for_browse || !cfg!(target_os = "macos") {
        return None;
    }
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = program.parent()?.join("Cobalt.app/Contents/MacOS/Cobalt");
    app.is_file().then_some(app)
}

/// Runs the page reader and answers the address the page ended at.
fn run_page_reader(reader: &Path, address: &str, out: &Path) -> Result<String, String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    let mut child = Command::new(reader)
        .arg("--read-page")
        .arg(address)
        .arg("--out")
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("the app could not be started: {error}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(BROWSER_SECONDS);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the page took too long to load".to_owned());
            }
            Err(error) => return Err(format!("the app stopped answering: {error}")),
        }
    };
    let mut said = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut said);
    }
    if status.success() {
        return Ok(said.trim().to_owned());
    }
    let mut why = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut why);
    }
    let why = why.trim();
    Err(if why.is_empty() {
        "the page did not load".to_owned()
    } else {
        why.to_owned()
    })
}

/// A refusal in the clipper's words, with the way forward when there is one.
///
/// A link to a PDF or to a book is nothing to cut an article out of, but
/// whoever pasted it still wants it on the reader, and `kobo send` takes the
/// file as it is. Saying only what the link was not left them to find that
/// out.
fn said_of(refusal: &kobo_article::Refusal) -> String {
    use kobo_article::Refusal;
    match refusal {
        Refusal::NotAWebPage("a PDF" | "an archive") => {
            format!("{refusal} Save the file, then send it with kobo send FILE.")
        }
        // A browser that shows the page can send what it shows, which no
        // download here could get: a subscriber's browser shows the whole
        // of a story behind a paywall.
        Refusal::Blocked | Refusal::NotAnArticle | Refusal::Paywalled => format!(
            "{refusal} Open the full article in your browser, then use the Send to Kobo extension."
        ),
        _ => refusal.to_string(),
    }
}

/// Options for a book that goes to the reader.
pub(crate) fn reader_options() -> kobo_article::Options {
    kobo_article::Options {
        max_book_bytes: READER_BOOK_BYTES,
        ..kobo_article::Options::default()
    }
}

/// Said when there is no reader to send to at all.
const NO_READER: &str =
    "No reader is saved on this computer yet. Run kobo setup with the reader plugged in.";

/// The reader to send to, found without waiting for it to be woken: a
/// reader that is asleep is the article waiting for later, not a minute of
/// someone looking at a browser notification.
/// The serial of the saved reader `--reader` named, which a clip that has
/// to wait is kept for.
///
/// Only a saved name has one without asking the reader. An address or the
/// simulator is a reader for this invocation only, and a clip with no
/// target goes to whichever reader syncs next, as it always has.
fn named_serial(target: &super::targets::TargetArgs) -> Result<Option<String>, String> {
    if target.is_empty() {
        return Ok(None);
    }
    let super::targets::Target::Nickname(name) = target.resolve()? else {
        return Ok(None);
    };
    let store = super::readers::Store::load(&super::readers::store_path())?;
    Ok(store.find(&name).map(|saved| saved.serial.clone()))
}

pub(crate) fn reader_for(target: &super::targets::TargetArgs) -> Result<delivery::Reader, String> {
    use super::targets::{DefaultReader, Target};
    let saved = |name: &str| {
        super::targets::resolve_nickname_now(name)
            .map(delivery::Reader::Device)
            .map_err(|error| {
                if error.contains("No reader is saved") {
                    super::console::display(&error).to_string()
                } else {
                    delivery::AWAY.to_owned()
                }
            })
    };
    if !target.is_empty() {
        return match target.resolve()? {
            Target::Simulator => Ok(delivery::Reader::Simulator),
            Target::Address(host) if super::valid_device_host(&host) => {
                Ok(delivery::Reader::Device(host))
            }
            Target::Address(host) => Err(format!("{host:?} is not an address this can reach")),
            Target::Nickname(name) => saved(&name),
        };
    }
    match super::targets::configured() {
        Ok(DefaultReader::Address(address)) => Ok(delivery::Reader::Device(address)),
        Ok(DefaultReader::Nickname(name)) => saved(&name),
        Err(_) => Err(NO_READER.to_owned()),
    }
}

/// A notification on this computer, for the Safari service. macOS only, and
/// quiet if it cannot be shown: the article itself is already decided.
fn notify_on_this_computer(said: &str) {
    if cfg!(target_os = "macos") {
        // Passed as arguments, so no character of a title is read as script.
        let _ = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "Send to Kobo",
                said,
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// How long one sync keeps sending. Sync on the reader waits for the answer,
/// and the runtime gives a request three minutes.
const SYNC_PATIENCE: std::time::Duration = std::time::Duration::from_secs(100);

/// `kobo clip sync`: sends what is waiting to a reader.
///
/// `--json` prints one line instead of sentences. It is how the Sidekick
/// helper runs this for Sync on the reader, and hands the line to Books.
fn sync(arguments: &[String]) -> Result<(), String> {
    let (target, rest) = super::targets::TargetArgs::parse(arguments)?;
    let mut json = false;
    let mut saved_only = false;
    for flag in &rest {
        match flag.as_str() {
            "--json" if !json => json = true,
            "--saved-only" if !saved_only => saved_only = true,
            _ => return Err(USAGE.to_owned()),
        }
    }
    let reader = match target.resolve()? {
        super::targets::Target::Simulator => delivery::Reader::Simulator,
        super::targets::Target::Address(host) => {
            if !super::valid_device_host(&host) {
                return Err(format!("{host:?} is not an address this can reach"));
            }
            delivery::Reader::Device(host)
        }
        super::targets::Target::Nickname(name) => {
            delivery::Reader::Device(super::targets::resolve_nickname(&name)?)
        }
    };
    let report = match sync_to(&reader, saved_only) {
        Err(problem) if !json => return Err(problem),
        Err(problem) => delivery::Report {
            waiting: delivery::waiting(&delivery::queue_folder()).len(),
            problem: Some(problem),
            ..delivery::Report::default()
        },
        Ok(report) => report,
    };
    if json {
        println!("{}", report.to_json());
        return Ok(());
    }
    if let Some(detail) = &report.detail {
        eprintln!("{detail}");
    }
    let owed = report.waiting.saturating_sub(report.elsewhere);
    if report.delivered.is_empty() && owed == 0 {
        println!("Nothing is waiting to go to {}.", reader.label());
        return Ok(());
    }
    if !report.delivered.is_empty() {
        println!("Landed on your Kobo: {}.", report.landed_words());
        for title in &report.delivered {
            println!("  {title}");
        }
    }
    if owed > 0 {
        let short = if report.unconfirmed > 0 {
            delivery::UNCONFIRMED
        } else {
            "There was not the time for the larger books in one sync; kobo queue send takes \
             as long as they need."
        };
        let reason = report.problem.as_deref().unwrap_or(short);
        return Err(format!(
            "{owed} still waiting for {}. {reason}",
            reader.label()
        ));
    }
    Ok(())
}

/// Sends what is waiting to `reader`, which with `saved_only` has to prove
/// that it is one saved on this computer.
///
/// # Errors
///
/// When it does not, in words for the owner. Nothing was sent then.
pub(crate) fn sync_to(
    reader: &delivery::Reader,
    saved_only: bool,
) -> Result<delivery::Report, String> {
    let queue = delivery::queue_folder();
    // A book kept for one reader must not land on another. The reader is
    // asked who it is only when something waiting is particular about that,
    // so a queue of articles, which go to whichever reader is named, costs
    // the same one connection it always has.
    let serial = match reader {
        delivery::Reader::Device(host)
            if saved_only
                || delivery::waiting(&queue)
                    .iter()
                    .any(|entry| entry.reader.is_some()) =>
        {
            super::targets::probe_serial(host)
        }
        _ => None,
    };
    if saved_only {
        if let delivery::Reader::Device(host) = reader {
            saved_reader_proven(host, serial.as_deref())?;
        }
    }
    Ok(delivery::sync_for(
        &queue,
        reader,
        SYNC_PATIENCE,
        delivery::Addressed {
            serial: serial.as_deref(),
            unnamed: true,
            again: false,
        },
    ))
}

/// Whether the reader at `host`, which said `serial` and proved it with its
/// key, is one saved on this computer, or what to say when it is not.
///
/// This is how the Sidekick helper answers Sync on a reader. The question
/// came with the pairing code, which every reader paired with this computer
/// holds; the code says the asker was paired, not that the address it asked
/// from is still that reader by the time the articles go. The serial is read
/// over SSH held to the saved reader's key, so what is sent goes to a reader
/// this computer saved and to no other Kobo on the network.
fn saved_reader_proven(host: &str, serial: Option<&str>) -> Result<(), String> {
    let path = super::readers::store_path();
    let _held = super::readers::changing();
    let mut store = super::readers::Store::load(&path).unwrap_or_default();
    match serial {
        Some(serial) if store.readers.iter().any(|reader| reader.serial == serial) => {
            // Where it asked from is where it is now. Over a tailnet that is
            // its tailnet address, which is how sending reaches it away from
            // home, so it is kept beside the others.
            store.remember(serial, host, None);
            let _ = store.save(&path);
            Ok(())
        }
        Some(_) => Err(format!(
            "The Kobo at {host} is not a reader saved on this computer, so nothing was sent to \
             it. Save it with kobo pair to send to it."
        )),
        None => Err(super::reader_keys::refusal_at(host).unwrap_or_else(|| {
            format!(
                "The reader at {host} did not say who it is, so nothing was sent to it. Try Sync \
                 again."
            )
        })),
    }
}

fn parse(arguments: &[String]) -> Result<Request, String> {
    let mut source = None;
    let mut url = None;
    let mut out = None;
    let mut later = false;
    let mut options = kobo_article::Options::default();
    let mut rest = arguments.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "--url" => url = Some(rest.next().ok_or("--url takes the page's address")?.clone()),
            "--out" => {
                out = Some(PathBuf::from(
                    rest.next().ok_or("--out takes a file or folder")?,
                ));
            }
            "--later" => later = true,
            "--colour" | "--color" => options.colour = true,
            "--no-pictures" => options.pictures = false,
            flag if flag.starts_with("--") => {
                return Err(format!(
                    "Unknown clip option {flag:?}. Run 'kobo clip --help' for details."
                ));
            }
            _ if source.is_none() => source = Some(word.clone()),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let source = source.ok_or_else(|| USAGE.to_owned())?;
    if later && out.is_some() {
        return Err(
            "--later keeps the book for the reader and --out saves it to a folder; choose one"
                .to_owned(),
        );
    }
    let source = if kobo_article::address::is_web_address(&source) {
        if url.is_some() {
            return Err(
                "--url is for a saved page; an address to fetch is already the page's address"
                    .to_owned(),
            );
        }
        Source::Address(source)
    } else {
        let url = url.ok_or_else(|| {
            format!(
                "{source} is a saved page, so kobo clip needs the address it came from: \
                 add --url https://..."
            )
        })?;
        if !kobo_article::address::is_web_address(&url) {
            return Err(format!(
                "{url} is not a web address. Give one starting with https://."
            ));
        }
        Source::File {
            path: PathBuf::from(source),
            url,
        }
    };
    Ok(Request {
        source,
        out,
        later,
        options,
    })
}

fn read_page(path: &Path) -> Result<Vec<u8>, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if metadata.is_dir() {
        return Err(format!("{} is a folder, not a saved page", path.display()));
    }
    let limit = kobo_article::MAX_PAGE_BYTES as u64;
    if metadata.len() > limit {
        return Err(kobo_article::Refusal::PageTooLarge {
            bytes: usize::try_from(metadata.len()).unwrap_or(usize::MAX),
            limit: kobo_article::MAX_PAGE_BYTES,
        }
        .to_string());
    }
    fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// Where the book goes.
#[derive(Debug, PartialEq, Eq)]
enum Destination {
    /// A file `--out` named, which the owner asked to have replaced.
    Named(PathBuf),
    /// A name made from the title in this folder, which never replaces
    /// anything, because two articles can share a title.
    Fresh(PathBuf),
}

fn destination(out: Option<&Path>) -> Result<Destination, String> {
    match out {
        Some(path) if !path.is_dir() => {
            if path
                .extension()
                .is_none_or(|extension| !extension.eq_ignore_ascii_case("epub"))
            {
                return Err(format!(
                    "{} should end in .epub, or name a folder",
                    path.display()
                ));
            }
            Ok(Destination::Named(path.to_path_buf()))
        }
        folder => Ok(Destination::Fresh(
            folder.map_or_else(|| PathBuf::from("."), Path::to_path_buf),
        )),
    }
}

/// How many numbered names are tried before saying the folder is full of
/// books with this title.
const MAX_NUMBERED: u32 = 9_999;

fn publish(destination: &Destination, file_name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    match destination {
        Destination::Named(path) => {
            write_atomically(path, bytes)?;
            Ok(path.clone())
        }
        Destination::Fresh(folder) => publish_fresh(folder, file_name, bytes, MAX_NUMBERED),
    }
}

/// A temporary name no other clip, in this process or another, is using.
fn temporary_in(folder: &Path) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    folder.join(format!(".kobo-clip-{}-{number}.part", std::process::id()))
}

/// Saves under the title's name, or the first numbered name after it that
/// is free, without ever replacing a file.
///
/// The book is written in full under a temporary name first and then linked
/// to its name, which fails rather than replaces when a file is already
/// there: so a second clip with the same title, even one running at the same
/// moment, takes the next number instead of overwriting the first. A folder
/// that cannot hold links, such as a FAT card, gets the file created only if
/// the name is free.
fn publish_fresh(
    folder: &Path,
    file_name: &str,
    bytes: &[u8],
    numbered: u32,
) -> Result<PathBuf, String> {
    let stem = file_name.strip_suffix(".epub").unwrap_or(file_name);
    let names = std::iter::once(file_name.to_owned())
        .chain((2..=numbered.saturating_add(1)).map(|number| format!("{stem} ({number}).epub")));
    let temporary = temporary_in(folder);
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(format!("cannot write in {}: {error}", folder.display()));
    }
    let mut result = None;
    for name in names {
        let path = folder.join(&name);
        match link_or_create(&temporary, &path, bytes) {
            Ok(()) => {
                result = Some(Ok(path));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                result = Some(Err(format!("cannot write {}: {error}", path.display())));
                break;
            }
        }
    }
    let _ = fs::remove_file(&temporary);
    result.unwrap_or_else(|| {
        Err(format!(
            "{} already holds {file_name} and {numbered} numbered copies of it; \
             name the book with --out",
            folder.display()
        ))
    })
}

/// Gives the finished book its name, failing with `AlreadyExists` if the
/// name is taken.
fn link_or_create(temporary: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::hard_link(temporary, path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            // No links here. Creating the file only when it is new keeps the
            // promise not to replace anything; a failed write is taken back.
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            let written = file.write_all(bytes).and_then(|()| file.sync_all());
            if written.is_err() {
                let _ = fs::remove_file(path);
            }
            written
        }
        other => other,
    }
}

/// Writes beside the destination and renames, so a failed write never
/// leaves half a book where a whole one was.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = temporary_in(folder);
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, path)) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("cannot write {}: {error}", path.display()));
    }
    Ok(())
}

fn size(bytes: usize) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        let tenths = bytes * 10 / (1024 * 1024);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_reader_answer_is_read_with_and_without_a_status() {
        assert_eq!(
            super::page_reader_answer("https://example.org/a\nstatus 404\n"),
            ("https://example.org/a".to_owned(), Some(404))
        );
        assert_eq!(
            super::page_reader_answer("https://example.org/a\n"),
            ("https://example.org/a".to_owned(), None)
        );
        assert_eq!(super::page_reader_answer(""), (String::new(), None));
    }

    #[test]
    fn only_not_found_and_gone_count_as_a_missing_page() {
        assert!(super::is_missing(404));
        assert!(super::is_missing(410));
        for code in [200, 301, 403, 429, 503] {
            assert!(!super::is_missing(code), "{code}");
        }
    }

    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_link_to_a_pdf_or_a_book_is_refused_with_the_command_that_sends_the_file() {
        for what in ["a PDF", "an archive"] {
            let said = said_of(&kobo_article::Refusal::NotAWebPage(what));
            assert!(said.contains(what), "{said}");
            assert!(said.ends_with("kobo send FILE."), "{said}");
        }
        // A picture is not something Books opens, so nothing is promised.
        let said = said_of(&kobo_article::Refusal::NotAWebPage("a picture"));
        assert!(!said.contains("kobo send"), "{said}");
    }

    #[test]
    fn a_saved_page_needs_the_address_it_came_from() {
        let Err(said) = parse(&words("page.html")) else {
            panic!("a saved page without an address was accepted");
        };
        assert!(said.contains("--url"), "{said}");
        let request = parse(&words("page.html --url https://example.org/a --colour"))
            .expect("a saved page with its address");
        assert!(request.options.colour);
        assert!(matches!(request.source, Source::File { .. }));
    }

    #[test]
    fn an_address_is_fetched_and_takes_no_second_address() {
        let request = parse(&words("https://example.org/a --no-pictures")).expect("an address");
        assert!(!request.options.pictures);
        assert!(matches!(request.source, Source::Address(_)));
        assert!(parse(&words("https://example.org/a --url https://example.org/b")).is_err());
    }

    #[test]
    fn a_book_for_browse_is_made_only_from_an_address_into_a_named_file() {
        for asked in [
            "https://example.org/a",
            "page.html --url https://example.org/a --out a.epub",
            "https://example.org/a --later",
        ] {
            let Err(said) = for_browse(&words(asked)) else {
                panic!("{asked} was accepted");
            };
            assert!(said.contains("for-browse"), "{said}");
        }
    }

    #[test]
    fn later_keeps_the_book_for_the_reader_and_cannot_also_save_it() {
        let request = parse(&words("https://example.org/a --later")).expect("later");
        assert!(request.later);
        assert!(parse(&words("https://example.org/a --later --out a.epub")).is_err());
    }

    #[test]
    fn an_unknown_flag_is_named_back() {
        let Err(said) = parse(&words("https://example.org/a --kindle")) else {
            panic!("an unknown flag was accepted");
        };
        assert!(
            said.starts_with("Unknown clip option \"--kindle\""),
            "{said}"
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-clip-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    #[test]
    fn a_book_named_after_its_title_never_replaces_an_earlier_one() {
        let folder = scratch("again");
        let fresh = destination(Some(&folder)).expect("a destination");
        let first = publish(&fresh, "Tides.epub", b"one").expect("saved");
        let second = publish(&fresh, "Tides.epub", b"two").expect("saved");
        assert_eq!(first, folder.join("Tides.epub"));
        assert_eq!(second, folder.join("Tides (2).epub"));
        assert_eq!(fs::read(&first).expect("kept"), b"one");
        assert_eq!(fs::read(&second).expect("kept"), b"two");
        let left: Vec<_> = fs::read_dir(&folder).expect("listed").collect();
        assert_eq!(left.len(), 2, "no temporary file is left behind");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn clips_of_the_same_title_at_the_same_moment_each_keep_their_own_book() {
        let folder = scratch("together");
        let saved: Vec<PathBuf> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8u8)
                .map(|index| {
                    let folder = folder.clone();
                    scope.spawn(move || {
                        publish(&Destination::Fresh(folder), "Tides.epub", &[index; 64])
                            .expect("saved")
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("joined"))
                .collect()
        });
        let distinct: std::collections::BTreeSet<_> = saved.iter().collect();
        assert_eq!(distinct.len(), 8, "{saved:?}");
        let mut contents: Vec<u8> = saved
            .iter()
            .map(|path| fs::read(path).expect("kept")[0])
            .collect();
        contents.sort_unstable();
        assert_eq!(contents, (0..8).collect::<Vec<u8>>());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_folder_full_of_the_title_says_so_instead_of_replacing_a_book() {
        let folder = scratch("full");
        for name in ["Tides.epub", "Tides (2).epub", "Tides (3).epub"] {
            fs::write(folder.join(name), b"kept").expect("written");
        }
        let said = publish_fresh(&folder, "Tides.epub", b"new", 2).expect_err("full");
        assert!(said.contains("name the book with --out"), "{said}");
        for name in ["Tides.epub", "Tides (2).epub", "Tides (3).epub"] {
            assert_eq!(fs::read(folder.join(name)).expect("kept"), b"kept");
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_named_book_is_replaced_as_asked() {
        let folder = scratch("named");
        let path = folder.join("Mine.epub");
        fs::write(&path, b"old").expect("written");
        let named = destination(Some(&path)).expect("a destination");
        assert_eq!(publish(&named, "Tides.epub", b"new").expect("saved"), path);
        assert_eq!(fs::read(&path).expect("read"), b"new");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_named_destination_must_be_an_epub() {
        assert!(destination(Some(Path::new("out.txt"))).is_err());
        assert_eq!(
            destination(Some(Path::new("out.EPUB"))).expect("an epub"),
            Destination::Named(PathBuf::from("out.EPUB"))
        );
    }

    fn clipping(title: &str, letters: usize) -> kobo_article::Clipping {
        kobo_article::Clipping {
            title: title.to_owned(),
            site: None,
            file_name: format!("{title}.epub"),
            epub: Vec::new(),
            pictures: 0,
            letters,
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_short_download_is_checked_against_the_browser_and_a_long_one_is_not() {
        assert!(is_thin(&clipping("stand-in", 1)));
        assert!(is_thin(&clipping("teaser", THIN_LETTERS - 1)));
        assert!(!is_thin(&clipping("story", THIN_LETTERS)));
    }

    #[test]
    fn the_browser_book_is_kept_only_when_it_holds_clearly_more() {
        let kept = |downloaded: usize, rendered: Option<usize>| {
            fuller(
                clipping("downloaded", downloaded),
                rendered.map(|letters| clipping("rendered", letters)),
            )
            .title
        };
        // The page that sent one invisible letter for a whole essay.
        assert_eq!(kept(1, Some(6_800)), "rendered");
        assert_eq!(kept(400, Some(601)), "rendered");
        // A browser that saw the same short post, or a little more of it.
        assert_eq!(kept(400, Some(400)), "downloaded");
        assert_eq!(kept(400, Some(600)), "downloaded");
        // A browser that could not make a book at all.
        assert_eq!(kept(400, None), "downloaded");
    }
}
