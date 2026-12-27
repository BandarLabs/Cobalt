//! Getting a clipped article onto the reader, now or when it is next awake.
//!
//! An article lands in the card's `Articles` folder, where Books and the
//! stock reader both find books, and a notice record follows it into the
//! runtime's inbox so the reader says it arrived. Both travel over the same
//! SSH session `kobo send` uses; the simulator gets the same two files in its
//! own folders.
//!
//! A reader that is asleep or away is the usual case, not an error, so an
//! article that cannot be delivered waits in a queue on this computer. The
//! queue is a folder of EPUBs, each with a small record beside it, and is
//! emptied by `kobo clip sync`, by the next clip, and by Sync on the reader,
//! which asks the Sidekick helper to run the same sync back to it.
//!
//! A book sent with `kobo send` waits in the same queue, for the same
//! reason: whoever drops a novel on the window at their desk is not going to
//! walk to the reader and wake it first. It is kept as the file it was and
//! goes to the card's `Books` folder by the copy [`super::books`] makes, so
//! the queue decides only when a thing goes and never how. `kobo queue`
//! lists, sends and removes what waits, and `kobo queue watch` sends it by
//! itself when the reader next answers.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The folder on the card articles are delivered to. Books recognises an
/// article by it, and the runtime deletes only inside it.
pub const ARTICLES: &str = "Articles";

/// The folder on the card a sent book or document is delivered to.
///
/// Its own folder rather than the card's root or `Articles`: Books files
/// whatever is in `Articles` on the articles shelf, where a novel would sit
/// among clippings and be offered for deletion with them, and a folder named
/// for what it holds is where an owner looking over USB expects to find the
/// books they sent.
pub const BOOKS: &str = "Books";

/// Where the runtime reads notice records from, on the reader.
pub(crate) const DEVICE_INBOX: &str = "/mnt/onboard/.adds/cobalt/state/notices/inbox";
const DEVICE_ARTICLES: &str = "/mnt/onboard/Articles";

/// How long one article's copy may take. A book is at most a few megabytes
/// over the reader's Wi-Fi.
const COPY_PATIENCE: Duration = Duration::from_secs(120);

/// The least time worth starting a copy with. Less than this and the copy
/// would most likely be cut off, leaving the article for the next sync
/// anyway.
const LEAST_COPY: Duration = Duration::from_secs(10);

/// The longest one sync may send for, which is also the longest a claim on
/// the queue is held. A connection that has gone quiet must not hold the
/// queue for ever, and a library's worth of books is a cable's job anyway.
const LONGEST_SYNC: Duration = Duration::from_secs(2 * 60 * 60);

/// How long past its own patience a claim is still honoured. A copy is cut
/// off at the patience, but closing the connection and writing the history
/// take a little longer, and a claim let go a moment early is a book sent
/// twice.
const CLAIM_MARGIN: Duration = Duration::from_secs(5 * 60);

/// How long a claim from a companion that wrote no expiry into it is
/// honoured. Such a companion may still be running a batch as long as
/// [`LONGEST_SYNC`], for instance the old watcher left running through an
/// update, so its claim is trusted for that long and not for less.
const UNMARKED_CLAIM: Duration = Duration::from_secs(2 * 60 * 60 + 5 * 60);

/// An article ready to go to a reader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Article {
    pub title: String,
    /// The site it came from, which the notice names under the title.
    pub site: Option<String>,
    /// The file name it is saved under, before any number a clash adds.
    pub file_name: String,
    pub epub: Vec<u8>,
    /// The page it was made from, kept so the history can link back to it.
    pub url: Option<String>,
}

/// What a thing in the queue is, which decides the folder it lands in on
/// the card and the copy that puts it there.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Held {
    /// A clipped web page, bound for `Articles`.
    #[default]
    Article,
    /// A book or a document the owner sent, bound for `Books`.
    Book,
    /// Files for one of the other apps, such as photos for Frame, delivered
    /// later by the same command that would have sent them at once.
    App,
}

impl Held {
    /// The word a record names it by. A record that says nothing is an
    /// article, because every record written before books could wait was.
    pub fn word(self) -> &'static str {
        match self {
            Self::Article => "article",
            Self::Book => "book",
            Self::App => "app",
        }
    }

    fn from_word(word: Option<&str>) -> Option<Self> {
        match word {
            None | Some("article") => Some(Self::Article),
            Some("book") => Some(Self::Book),
            Some("app") => Some(Self::App),
            // Written by a newer companion. Left where it is for that one to
            // send, and never guessed at.
            Some(_) => None,
        }
    }

    /// What its file in the queue ends in. A book keeps a suffix of its own,
    /// so a companion from before books could wait finds a record with no
    /// EPUB beside it and passes over it, where one named `.epub` would be
    /// sent to the articles shelf whatever it was.
    ///
    /// What an app is sent is a folder, because one send can be a dozen
    /// photos or a score of many pages, and the command that delivers it
    /// reads them where they lie.
    fn suffix(self) -> &'static str {
        match self {
            Self::Article => ".epub",
            Self::Book => ".book",
            Self::App => ".parcel",
        }
    }
}

/// One thing taken out of the queue to be sent: what its record says and
/// the bytes of its file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parcel {
    pub title: String,
    pub site: Option<String>,
    pub url: Option<String>,
    pub file_name: String,
    pub held: Held,
    pub bytes: Vec<u8>,
    /// For an app, the command that delivers it, without the reader: the
    /// files are read from the queue by that command rather than held here.
    pub(crate) line: Vec<String>,
}

impl Parcel {
    fn into_article(self) -> Article {
        Article {
            title: self.title,
            site: self.site,
            file_name: self.file_name,
            epub: self.bytes,
            url: self.url,
        }
    }
}

/// Where an article goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reader {
    Simulator,
    Device(String),
}

impl Reader {
    /// The reader a target names, in words for the owner.
    pub fn label(&self) -> String {
        match self {
            Self::Simulator => "the simulator".to_owned(),
            Self::Device(host) => format!("the reader at {host}"),
        }
    }
}

/// What a reader did with an article it was sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Saved {
    /// Saved under this name and announced.
    New(String),
    /// The reader had an older copy under this name, and it was replaced with
    /// this one and announced again.
    ///
    /// A page changes after it is first clipped, and the clipper gets better
    /// at reading pages, so sending one again is a request for the copy as it
    /// is now. Keeping the old one, as the reader once did, left the owner no
    /// way to get the new one short of deleting the old by hand. The name is
    /// kept, so the shelf and anything else that knows the file by its path
    /// still finds it.
    Updated(String),
    /// The reader already had exactly this, under this name, so nothing was
    /// saved or announced.
    Already(String),
}

impl Saved {
    /// Whether something was written to the reader, a new file or a newer
    /// copy over an old one.
    #[must_use]
    pub fn wrote(&self) -> bool {
        !matches!(self, Self::Already(_))
    }
}

/// Why an article did not land.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Missed {
    /// Nothing answered: the reader is asleep, away or off Wi-Fi. The
    /// article waits and goes next time.
    Away(String),
    /// The reader answered and would not take it, such as a full card.
    Refused(String),
}

/// Copies one article to `reader` and announces it there.
///
/// Returns the name it was saved under on the reader. An article the reader
/// already has, found by the identifier every clip of one page carries, is
/// replaced in place under the name it had. Anything else takes the title's
/// file name or the first numbered one free, so an article never replaces a
/// different one that happens to share its title.
///
/// The copy is given at most `patience`, so a sync with a deadline ends by
/// it rather than one copy past it.
pub fn deliver(reader: &Reader, article: &Article, patience: Duration) -> Result<Saved, Missed> {
    match reader {
        Reader::Simulator => deliver_to_folders(
            &kobo_sim::simulated_library_root(),
            &kobo_sim::simulated_notices_folder().join("inbox"),
            article,
        )
        .map_err(Missed::Refused),
        Reader::Device(host) => deliver_to_device(host, article, patience.min(COPY_PATIENCE)),
    }
}

/// The simulator's half: the card and the inbox are folders here.
pub(crate) fn deliver_to_folders(
    card: &Path,
    inbox: &Path,
    article: &Article,
) -> Result<Saved, String> {
    let folder = card.join(ARTICLES);
    fs::create_dir_all(&folder)
        .and_then(|()| fs::create_dir_all(inbox))
        .map_err(|error| format!("could not make the articles folder: {error}"))?;
    if let Some(mark) = identity_of(&article.epub) {
        // In name order, the order the reader's shell lists them in, so the
        // simulator replaces the same copy the reader would.
        let mut books: Vec<(PathBuf, Vec<u8>)> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "epub")
            })
            .filter_map(|path| {
                let bytes = fs::read(&path).ok()?;
                Some((path, bytes))
            })
            .collect();
        books.sort_by(|one, other| one.0.cmp(&other.0));
        let mut held: Vec<&(PathBuf, Vec<u8>)> = books
            .iter()
            .filter(|(_, bytes)| contains(bytes, mark.as_bytes()))
            .collect();
        let name_of = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        if let Some((same, _)) = held.iter().find(|(_, bytes)| *bytes == article.epub) {
            return Ok(Saved::Already(name_of(same)));
        }
        if held.is_empty() {
            if let Some(former) = former_identity(&article.epub) {
                held = books
                    .iter()
                    .filter(|(_, bytes)| former.iter().all(|mark| contains(bytes, mark.as_bytes())))
                    .collect();
            }
        }
        if let Some((older, _)) = held.first() {
            replace(older, &article.epub, "article")?;
            let name = name_of(older);
            announce(inbox, "clip", &notice(article, &name), "article")?;
            return Ok(Saved::Updated(name));
        }
    }
    let name = place(
        &folder,
        stem_of(&article.file_name),
        ".epub",
        &article.epub,
        "article",
    )?;
    announce(inbox, "clip", &notice(article, &name), "article")?;
    Ok(Saved::New(name))
}

/// Saves `bytes` in `folder` as `stem` and `suffix`, or under the first
/// numbered name that is free, and returns the name it took.
///
/// Written under a hidden name first, so nothing that lists the folder ever
/// shows half a file, and then linked rather than renamed, because a link
/// fails on a name that is taken where a rename would replace it. That is
/// what makes "never replaces a different file of the same name" hold even
/// when two sends finish at the same moment. `what` is the thing being saved,
/// for the sentence a failure is reported in.
pub(crate) fn place(
    folder: &Path,
    stem: &str,
    suffix: &str,
    bytes: &[u8],
    what: &str,
) -> Result<String, String> {
    let partial = folder.join(format!(".{}.writing", unique()));
    fs::write(&partial, bytes).map_err(|error| {
        let _ = fs::remove_file(&partial);
        format!("could not write the {what}: {error}")
    })?;
    let mut number = 1;
    let name = loop {
        let name = numbered(stem, number, suffix);
        match fs::hard_link(&partial, folder.join(&name)) {
            Ok(()) => break name,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => {
                let _ = fs::remove_file(&partial);
                return Err(format!("could not save the {what}: {error}"));
            }
        }
    };
    let _ = fs::remove_file(&partial);
    Ok(name)
}

/// Puts `bytes` in place of the file at `path`, which keeps its name.
///
/// Written under a hidden name beside it and renamed over it, so anything
/// reading the folder sees the old file or the new one and never half of
/// either. `what` is the thing being saved, for the sentence a failure is
/// reported in.
pub(crate) fn replace(path: &Path, bytes: &[u8], what: &str) -> Result<(), String> {
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    let partial = folder.join(format!(".{}.writing", unique()));
    fs::write(&partial, bytes)
        .and_then(|()| fs::rename(&partial, path))
        .map_err(|error| {
            let _ = fs::remove_file(&partial);
            format!("could not replace the {what}: {error}")
        })
}

/// Drops a notice record into `inbox`, so the reader says `what` arrived.
///
/// The runtime takes any finished `.json` it finds there, so the record is
/// written under a hidden name and moved, and only after the file it
/// announces is in place: a notice for something not yet on the card would
/// open nothing. `tag` starts the record's name and says which command wrote
/// it to anybody looking in the folder.
pub(crate) fn announce(inbox: &Path, tag: &str, record: &str, what: &str) -> Result<(), String> {
    let waiting = inbox.join(format!(".{}.writing", unique()));
    fs::write(&waiting, record)
        .and_then(|()| fs::rename(&waiting, inbox.join(format!("{tag}-{}.json", unique()))))
        .map_err(|error| {
            let _ = fs::remove_file(&waiting);
            format!("saved the {what} but could not announce it: {error}")
        })
}

/// What a clipped book is known by, as its package writes it.
///
/// Every clip of one article carries the same identifier, made from the
/// address it lives at, and every clip of one passage from it another, made
/// from the address and the passage. The book is stored uncompressed, so the
/// identifier can be looked for in the bytes of the books already on a
/// reader without opening any of them. Returned with the brackets either
/// side, so one identifier is never found inside a longer one. `None` for a
/// book that has none to look for.
fn identity_of(epub: &[u8]) -> Option<String> {
    const OPENING: &[u8] = b"<dc:identifier id=\"bookid\">";
    let start = epub
        .windows(OPENING.len())
        .position(|window| window == OPENING)?
        + OPENING.len();
    let rest = epub.get(start..)?;
    let end = rest.iter().take(512).position(|byte| *byte == b'<')?;
    let identifier = std::str::from_utf8(&rest[..end]).ok()?;
    let plain = identifier.strip_prefix("urn:cobalt:").is_some_and(|slug| {
        !slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    });
    plain.then(|| format!(">{identifier}<"))
}

/// What an article sent before books were known by their whole address is
/// recognised by: the identifier it was given then, and the address it says
/// it came from, which must both be in it.
///
/// The old identifier alone is shared by addresses that differ only in
/// their punctuation, so a book for `/a/b` must not be taken for the one for
/// `/a-b`. The address is looked for as the package writes it, inside its
/// element, so a longer address is never taken for a shorter one.
///
/// Only a whole article has a former self. A passage was known by its page's
/// address too, and cannot be told from the article that way, so an article
/// sent again may replace a passage an older version sent, once. A passage
/// sent now has no former self, and never replaces anything but its own copy.
fn former_identity(epub: &[u8]) -> Option<[String; 2]> {
    const OPENING: &[u8] = b"<dc:source>";
    identity_of(epub)?.strip_prefix(">urn:cobalt:article-")?;
    let start = epub
        .windows(OPENING.len())
        .position(|window| window == OPENING)?
        + OPENING.len();
    let rest = epub.get(start..)?;
    let end = rest.iter().take(4096).position(|byte| *byte == b'<')?;
    let written = std::str::from_utf8(&rest[..end]).ok()?;
    // A line break would make several patterns of one for the reader's grep.
    if written.is_empty() || written.contains(['\n', '\r']) {
        return None;
    }
    let source = written
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    Some([
        format!(">{}<", kobo_doc::epub::source_identifier(&source)),
        format!("<dc:source>{written}</dc:source>"),
    ])
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn deliver_to_device(host: &str, article: &Article, patience: Duration) -> Result<Saved, Missed> {
    let output =
        super::run_remote_shell(&format!("root@{host}"), &device_script(article), patience)
            .map_err(Missed::Away)?;
    taken(host, &output, "article")
}

/// What the reader at `host` did with `what`, from what its script said.
///
/// The script's last word is the only thing believed: `saved=` once the file
/// and its notice are both in place, `updated=` once a newer copy and its
/// notice have replaced an older one, `already=` when it found exactly this
/// copy there. Anything else is a miss, and which kind decides whether trying
/// again later can help.
pub(crate) fn taken(
    host: &str,
    output: &super::RemoteShellOutput,
    what: &str,
) -> Result<Saved, Missed> {
    let said = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        if let Some(name) = said.lines().find_map(|line| line.strip_prefix("saved=")) {
            return Ok(Saved::New(name.to_owned()));
        }
        if let Some(name) = said.lines().find_map(|line| line.strip_prefix("updated=")) {
            return Ok(Saved::Updated(name.to_owned()));
        }
        if let Some(name) = said.lines().find_map(|line| line.strip_prefix("already=")) {
            return Ok(Saved::Already(name.to_owned()));
        }
    }
    let error = super::remote_shell_error(
        format!("the reader at {host} did not take the {what}"),
        &output.stdout,
        &output.stderr,
    );
    // ssh keeps 255 for its own failures: nothing on the reader ran.
    if output.status.code() == Some(255) {
        Err(Missed::Away(error))
    } else {
        Err(Missed::Refused(error))
    }
}

/// The script that saves an article on the reader and announces it.
///
/// Every value travels base64 encoded in a quoted here-document or argument,
/// so no byte of a title is ever read by the reader's shell. The book is
/// written under a hidden name and moved into place, so Books never lists
/// half of one, and the notice follows only once the book is there.
///
/// A copy already on the shelf, archived or not, is found by its identifier
/// first. One with exactly these bytes, found by its hash, means there is
/// nothing to write. Otherwise the first copy in name order is replaced in
/// place and keeps its name, and any older duplicates beside it are left
/// alone, because they are the owner's files and not this script's to take.
/// When no copy carries the identifier, one an older version sent is looked
/// for by what it was known by then, as [`former_identity`] says.
pub(crate) fn device_script(article: &Article) -> String {
    let mark = super::base64_encode(identity_of(&article.epub).unwrap_or_default().as_bytes());
    let [former, whence] = former_identity(&article.epub).unwrap_or_default();
    let (before, after) = notice_halves(article);
    format!(
        "{opening}\
         mark=$(printf '%s' '{mark}' | base64 -d)\n\
         former=$(printf '%s' '{former}' | base64 -d)\n\
         whence=$(printf '%s' '{whence}' | base64 -d)\n\
         digest='{digest}'\n\
         older=''\n\
         if [ -n \"$mark\" ]; then\n\
         for held in \"$dir\"/*.epub; do\n\
         [ -f \"$held\" ] && grep -qF -- \"$mark\" \"$held\" || continue\n\
         set -- $(sha256sum < \"$held\")\n\
         if [ \"$1\" = \"$digest\" ]; then printf 'already=%s\\n' \"${{held##*/}}\"; exit 0; fi\n\
         [ -n \"$older\" ] || older=\"$held\"\n\
         done\n\
         fi\n\
         if [ -z \"$older\" ] && [ -n \"$former\" ]; then\n\
         for held in \"$dir\"/*.epub; do\n\
         [ -f \"$held\" ] && grep -qF -- \"$former\" \"$held\" && grep -qF -- \"$whence\" \"$held\" || continue\n\
         older=\"$held\"; break\n\
         done\n\
         fi\n\
         partial=\"$dir/.clip-$$.writing\"\n\
         base64 -d > \"$partial\" <<'KOBO_ARTICLE'\n\
         {epub}\n\
         KOBO_ARTICLE\n\
         if [ -n \"$older\" ]; then\n\
         {replacing}\
         else\n\
         {settling}\
         fi\n\
         {announcing}",
        opening = opening_script(DEVICE_ARTICLES, stem_of(&article.file_name)),
        former = super::base64_encode(former.as_bytes()),
        whence = super::base64_encode(whence.as_bytes()),
        digest = crate::sha256::hex_digest(&article.epub),
        epub = super::base64_encode(&article.epub),
        replacing = REPLACING_SCRIPT,
        settling = settling_script(".epub"),
        announcing = announcing_script("clip", &before, &after),
    )
}

/// The lines that move a finished `$partial` over the file at `$older`,
/// leaving its name in `$name` and `updated` in `$said`.
///
/// A rename over a file replaces it in one step, so Books lists the old copy
/// or the new one, whole, at every moment. The partial is taken away again if the
/// move fails, so a failed update leaves the card as it was.
pub(crate) const REPLACING_SCRIPT: &str = "name=\"${older##*/}\"\n\
     if ! mv -f \"$partial\" \"$older\"; then rm -f \"$partial\"; exit 1; fi\n\
     sync\n\
     said=updated\n";

/// How a script that saves into `dir` on the reader begins: the folder and
/// the inbox made, and `$stem` holding the name to save under.
///
/// The stem is the one value an owner or a web page chose, so it travels
/// base64 encoded and is only ever used inside double quotes.
pub(crate) fn opening_script(dir: &str, stem: &str) -> String {
    format!(
        "set -eu\n\
         umask 022\n\
         dir='{dir}'\n\
         inbox='{DEVICE_INBOX}'\n\
         mkdir -p \"$dir\" \"$inbox\"\n\
         stem=$(printf '%s' '{stem}' | base64 -d)\n",
        stem = super::base64_encode(stem.as_bytes()),
    )
}

/// The lines that move a finished `$partial` into `$dir` as `$stem` and
/// `suffix`, or under the first numbered name that is free, leaving the name
/// it took in `$name` and `saved` in `$said`.
///
/// Looking for a free name and then moving onto it leaves a moment between
/// the two, and two sends that finish in it both find the same name free:
/// the second move replaces the first book and both report it saved. The
/// card has no links to fail on a taken name, as [`place`] relies on, so the
/// name is taken first instead. With `set -C` the shell creates the file
/// only if nothing has that name, in one step, and whoever loses goes on to
/// the next number. The empty file holds the name until the move replaces
/// it, and is taken away again if the move fails.
///
/// A name that cannot be created and is not there either is one the card
/// refuses, and no number would change that, so the script stops and says
/// so. The claim runs in a subshell because a shell is allowed to end the
/// whole script when a redirection on `:` fails.
///
/// `suffix` is written into the script as it is, so it is only ever one of
/// the few this program knows, never part of a name somebody typed.
pub(crate) fn settling_script(suffix: &str) -> String {
    format!(
        "name=\"$stem{suffix}\"\n\
         n=2\n\
         until ( set -C; : > \"$dir/$name\" ) 2>/dev/null; do\n\
         if [ ! -e \"$dir/$name\" ]; then echo \"the card would not take the name $name\" >&2; exit 1; fi\n\
         name=\"$stem ($n){suffix}\"; n=$((n + 1))\n\
         done\n\
         if ! mv -f \"$partial\" \"$dir/$name\"; then rm -f \"$dir/$name\"; exit 1; fi\n\
         sync\n\
         said=saved\n"
    )
}

/// The lines that announce `$name` and report it as `$said`, which end a
/// script. `$said` is `saved` for a new file and `updated` for one that
/// replaced an older copy, set by whichever of the two moves put it there.
///
/// `before` and `after` are the notice record either side of the name, which
/// only the reader knows once it has found a free one. The record is moved
/// into the inbox whole, as the file it announces was moved into its folder.
pub(crate) fn announcing_script(tag: &str, before: &str, after: &str) -> String {
    format!(
        "record=\"$inbox/.{tag}-$$.writing\"\n\
         {{ printf '%s' '{before}' | base64 -d; printf '%s' \"$name\"; printf '%s' '{after}' | base64 -d; }} > \"$record\"\n\
         mv \"$record\" \"$inbox/{tag}-$(date +%s)-$$.json\"\n\
         sync\n\
         printf '%s=%s\\n' \"$said\" \"$name\"\n",
        before = super::base64_encode(before.as_bytes()),
        after = super::base64_encode(after.as_bytes()),
    )
}

/// The notice record for an article saved as `name`.
fn notice(article: &Article, name: &str) -> String {
    let (before, after) = notice_halves(article);
    format!("{before}{name}{after}")
}

/// The notice record either side of the file name, which only the reader
/// knows once it has found a free one.
///
/// The name is put in raw: a clipped file name never holds a quote, a
/// backslash or a control character, the only things JSON would escape.
fn notice_halves(article: &Article) -> (String, String) {
    let mut record = kobo_json::ObjectBuilder::new()
        .set("kind", "article")
        .set("title", article.title.as_str())
        .set("app", "books");
    if let Some(site) = article.site.as_deref().filter(|site| !site.is_empty()) {
        record = record.set("source", site);
    }
    around_the_name(&record.build(), ARTICLES)
}

/// A notice `record` split where the path of a file saved in `folder` goes:
/// everything up to the file's name, and what closes the record after it.
pub(crate) fn around_the_name(record: &kobo_json::Value, folder: &str) -> (String, String) {
    let mut before = record.to_json();
    before.pop();
    before.push_str(&format!(",\"path\":\"{folder}/"));
    (before, "\"}".to_owned())
}

fn stem_of(file_name: &str) -> &str {
    file_name.strip_suffix(".epub").unwrap_or(file_name)
}

fn numbered(stem: &str, number: u32, suffix: &str) -> String {
    if number <= 1 {
        format!("{stem}{suffix}")
    } else {
        format!("{stem} ({number}){suffix}")
    }
}

/// A name no other write from this computer is using at the same moment.
fn unique() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    format!(
        "{millis}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// `~/.config/kobo`, or `KOBO_CONFIG_DIR`, where the companion keeps its
/// state.
pub fn config_root() -> PathBuf {
    if let Some(folder) = std::env::var_os("KOBO_CONFIG_DIR") {
        return PathBuf::from(folder);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .unwrap_or_default();
    PathBuf::from(home).join(".config").join("kobo")
}

/// Where articles wait for their reader.
pub fn queue_folder() -> PathBuf {
    config_root().join("clip").join("queue")
}

/// The most that may wait for a reader at once, in bytes.
///
/// A book in the queue is a second copy of a file the owner already has, and
/// nothing empties the queue but a reader coming back. Past a couple of
/// gigabytes it is a library being moved, which a cable does in minutes and
/// Wi-Fi does in an evening, and a disk quietly filled by a folder nobody
/// looks in is worse than being told so.
pub const MOST_WAITING_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// One thing in the queue.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Waiting {
    /// The name both its files share in the queue.
    pub id: String,
    pub title: String,
    pub site: Option<String>,
    pub file_name: String,
    pub held: Held,
    /// The size of its file, for whoever is deciding whether to keep it.
    pub bytes: u64,
    /// The serial of the saved reader it was sent to, when one was named.
    /// Without one it goes to whichever reader the queue is next sent to,
    /// which is what an article has always done.
    pub reader: Option<String>,
    /// The SHA-256 of a book, so the same file sent twice waits once.
    pub(crate) digest: Option<String>,
    /// The page an article was made from.
    pub url: Option<String>,
    /// The version of the kobo that put it in the queue. None for one kept
    /// before queued things said so.
    pub(crate) written_by: Option<String>,
    /// For files kept for an app: which app, and how it is sent there.
    pub app: Option<AppSend>,
}

/// How files kept for an app are sent once the reader is back: the app's
/// own command, with the options the owner chose when they sent them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppSend {
    /// The command, such as `frame`.
    pub app: String,
    /// Its verb, such as `push`.
    pub verb: String,
    /// The options the send was made with, such as `--album Summer`.
    pub options: Vec<String>,
    /// What a removal takes off the reader, by the app's own ids.
    pub names: Vec<String>,
    /// A folder of the owner's that is read where it is when the reader is
    /// back, rather than a copy kept in the queue.
    pub path: Option<String>,
    /// Whether the folder in the queue is handed over whole, as one
    /// argument, rather than each thing in it as one.
    pub whole: bool,
    /// Why the reader would not take it the last time it was tried. Kept
    /// so that the owner can see it, and so that the watcher does not try
    /// the same refusal every half minute while the reader is awake.
    pub refused: Option<String>,
}

impl Waiting {
    /// Whether the reader would not take it the last time it was tried.
    #[must_use]
    pub fn was_refused(&self) -> bool {
        self.app.as_ref().is_some_and(|send| send.refused.is_some())
    }

    /// When it joined the queue, in seconds since 1970. Its name begins with
    /// the moment it was made, so there is no second clock to disagree.
    #[must_use]
    pub fn since(&self) -> u64 {
        let millis: u128 = self
            .id
            .split('-')
            .next()
            .and_then(|stamp| stamp.parse().ok())
            .unwrap_or(0);
        u64::try_from(millis / 1000).unwrap_or(0)
    }

    pub(crate) fn file(&self, queue: &Path) -> PathBuf {
        queue.join(format!("{}{}", self.id, self.held.suffix()))
    }

    fn record(&self) -> String {
        let mut record = kobo_json::ObjectBuilder::new()
            .set("title", self.title.as_str())
            .set("file_name", self.file_name.as_str());
        if let Some(site) = &self.site {
            record = record.set("site", site.as_str());
        }
        // An article says nothing, as articles kept before there were
        // other kinds said nothing.
        if self.held != Held::Article {
            record = record.set("kind", self.held.word());
        }
        if let Some(reader) = &self.reader {
            record = record.set("reader", reader.as_str());
        }
        if let Some(digest) = &self.digest {
            record = record.set("sha256", digest.as_str());
        }
        if let Some(url) = &self.url {
            record = record.set("url", url.as_str());
        }
        if let Some(version) = &self.written_by {
            record = record.set("written_by", version.as_str());
        }
        if let Some(send) = &self.app {
            record = record
                .set("app", send.app.as_str())
                .set("verb", send.verb.as_str())
                .set("options", send.options.clone());
            if !send.names.is_empty() {
                record = record.set("names", send.names.clone());
            }
            if let Some(path) = &send.path {
                record = record.set("path", path.as_str());
            }
            if send.whole {
                record = record.set("whole", true);
            }
            if let Some(refused) = &send.refused {
                record = record.set("refused", refused.as_str());
            }
        }
        record.build().to_json()
    }
}

/// Puts an article in the queue, for the saved reader whose serial is
/// `reader`, or for whichever reader syncs next when it is `None`.
///
/// The book is written first and its record second, and the queue reads
/// only records, so an article half written when the computer went to sleep
/// is never sent.
///
/// The reader is kept because `--later` with a named reader is a promise
/// about where the article lands. Queued without it, the article was handed
/// to the first reader that synced, which in a house with two readers is
/// often the other one, and nothing said so.
pub fn enqueue(queue: &Path, article: &Article, reader: Option<&str>) -> Result<Waiting, String> {
    make_private_folder(queue)
        .map_err(|error| format!("could not make the queue at {}: {error}", queue.display()))?;
    crate::queue::watch_by_default();
    let waiting = Waiting {
        id: unique(),
        title: article.title.clone(),
        site: article.site.clone(),
        file_name: article.file_name.clone(),
        held: Held::Article,
        bytes: u64::try_from(article.epub.len()).unwrap_or(u64::MAX),
        reader: reader.map(str::to_owned),
        digest: None,
        // The queue keeps the address as the history does: the query the
        // page may need, never a login or a fragment.
        url: article
            .url
            .as_deref()
            .map(crate::sent_history::kept_address),
        written_by: Some(VERSION.to_owned()),
        app: None,
    };
    write_whole(&waiting.file(queue), &article.epub)?;
    write_whole(
        &queue.join(format!("{}.json", waiting.id)),
        waiting.record().as_bytes(),
    )?;
    Ok(waiting)
}

/// A book to keep for a reader: the file as it is on this computer, and
/// what the reader will be told about it.
#[derive(Clone, Copy, Debug)]
pub struct KeptBook<'a> {
    /// The file to keep a copy of.
    pub source: &'a Path,
    /// What Books lists it as: its name without the suffix.
    pub title: &'a str,
    /// The name it asks for on the card.
    pub file_name: &'a str,
    pub bytes: u64,
    pub digest: &'a str,
    /// The serial of the saved reader it is for, when one was named.
    pub reader: Option<&'a str>,
}

/// What became of a book that was to wait.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Kept {
    New(Waiting),
    /// The same file was already waiting for the same reader.
    Already(Waiting),
}

/// Puts a book in the queue, as a copy of the file it was sent from.
///
/// A copy, because whoever sent it is free to move or delete the original
/// the moment the send answers, and a queue of paths would then hold
/// promises it could not keep. The copy is made by the file system and not
/// through memory: where the disk can share the blocks of two files, as a
/// Mac's does, a book of any size is kept at once and costs no room until
/// one of the two changes.
///
/// The same file for the same reader waits once. Dropping a book on the
/// window twice is a doubt about whether the first one took, not a wish for
/// two.
pub fn enqueue_book(queue: &Path, book: KeptBook<'_>) -> Result<Kept, String> {
    make_private_folder(queue)
        .map_err(|error| format!("could not make the queue at {}: {error}", queue.display()))?;
    crate::queue::watch_by_default();
    let held = waiting(queue);
    if let Some(same) = held.iter().find(|waiting| {
        waiting.held == Held::Book
            && waiting.digest.as_deref() == Some(book.digest)
            && waiting.reader.as_deref() == book.reader
    }) {
        return Ok(Kept::Already(same.clone()));
    }
    let kept: u64 = held.iter().map(|waiting| waiting.bytes).sum();
    if kept.saturating_add(book.bytes) > MOST_WAITING_BYTES {
        return Err(crate::console::unsupported(format!(
            "{} is waiting for your Kobo already, and {} more would pass the {} that may \
             wait at once. Wake the reader and run kobo queue send, or copy the file over USB.",
            crate::books::size_words(kept),
            crate::books::size_words(book.bytes),
            crate::books::size_words(MOST_WAITING_BYTES)
        )));
    }
    let waiting = Waiting {
        id: unique(),
        title: book.title.to_owned(),
        site: None,
        file_name: book.file_name.to_owned(),
        held: Held::Book,
        bytes: book.bytes,
        reader: book.reader.map(str::to_owned),
        digest: Some(book.digest.to_owned()),
        url: None,
        written_by: Some(VERSION.to_owned()),
        app: None,
    };
    let file = waiting.file(queue);
    let partial = file.with_extension("writing");
    fs::copy(book.source, &partial)
        .and_then(|_| close_to_others(&partial))
        .and_then(|()| fs::rename(&partial, &file))
        .map_err(|error| {
            let _ = fs::remove_file(&partial);
            format!(
                "could not keep {} for the reader: {error}",
                book.source.display()
            )
        })?;
    write_whole(
        &queue.join(format!("{}.json", waiting.id)),
        waiting.record().as_bytes(),
    )?;
    Ok(Kept::New(waiting))
}

fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let partial = path.with_extension("writing");
    let written = create_private(&partial)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, path));
    written.map_err(|error| {
        let _ = fs::remove_file(&partial);
        format!("could not write {}: {error}", path.display())
    })
}

/// What is waiting, oldest first.
pub fn waiting(queue: &Path) -> Vec<Waiting> {
    let Ok(entries) = fs::read_dir(queue) else {
        return Vec::new();
    };
    let mut found: Vec<Waiting> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(".json")?.to_owned();
            let record = kobo_json::parse(&fs::read_to_string(entry.path()).ok()?).ok()?;
            let text = |key: &str| {
                record
                    .get(key)
                    .and_then(kobo_json::Value::as_str)
                    .map(str::to_owned)
            };
            let mut waiting = Waiting {
                id,
                title: text("title")?,
                site: text("site"),
                file_name: text("file_name")?,
                held: Held::from_word(text("kind").as_deref())?,
                bytes: 0,
                reader: text("reader"),
                digest: text("sha256"),
                url: text("url"),
                written_by: text("written_by"),
                app: None,
            };
            if waiting.held == Held::App {
                // An app send whose record cannot say how to send it is
                // one a newer kobo wrote in a way this one does not read.
                waiting.app = Some(AppSend {
                    app: text("app")?,
                    verb: text("verb")?,
                    options: record
                        .get("options")
                        .and_then(kobo_json::Value::as_array)?
                        .iter()
                        .map(|option| option.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()?,
                    names: match record.get("names") {
                        None => Vec::new(),
                        Some(names) => names
                            .as_array()?
                            .iter()
                            .map(|name| name.as_str().map(str::to_owned))
                            .collect::<Option<Vec<_>>>()?,
                    },
                    path: text("path"),
                    whole: record.get("whole").and_then(kobo_json::Value::as_bool) == Some(true),
                    refused: text("refused"),
                });
                // Its files are a folder, counted whole; a folder of the
                // owner's read where it is costs the queue nothing.
                let folder = waiting.file(queue);
                if !fs::metadata(&folder).ok()?.is_dir() {
                    return None;
                }
                waiting.bytes = folder_bytes(&folder);
                return Some(waiting);
            }
            // A record without its file is a write that never finished, or
            // one whose file somebody took away; either way there is
            // nothing to send.
            waiting.bytes = fs::metadata(waiting.file(queue))
                .ok()
                .filter(fs::Metadata::is_file)?
                .len();
            Some(waiting)
        })
        .collect();
    found.sort_by_key(|waiting| queue_order(&waiting.id));
    found
}

/// Where an item stands in the queue: when it was queued, then by which
/// process, then which of that process's items it was, all as numbers.
///
/// Compared as text, the count put the tenth item of a millisecond before the
/// ninth, so two articles sent together could arrive the other way round.
fn queue_order(id: &str) -> (u128, u128, u128, String) {
    let mut parts = id.split('-').map(|part| part.parse().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        id.to_owned(),
    )
}

/// How many bytes the files under `folder` hold, its folders included, and
/// never following a link out of it.
pub(crate) fn folder_bytes(folder: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_bytes(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
            _ => 0,
        })
        .sum()
}

fn load(queue: &Path, waiting: &Waiting) -> std::io::Result<Parcel> {
    Ok(Parcel {
        title: waiting.title.clone(),
        site: waiting.site.clone(),
        url: waiting.url.clone(),
        file_name: waiting.file_name.clone(),
        held: waiting.held,
        bytes: fs::read(waiting.file(queue))?,
        line: Vec::new(),
    })
}

fn forget(queue: &Path, waiting: &Waiting) {
    // The record goes first: without it the file is never sent again.
    let _ = fs::remove_file(queue.join(format!("{}.json", waiting.id)));
    if waiting.held == Held::App {
        let _ = fs::remove_dir_all(waiting.file(queue));
    } else {
        let _ = fs::remove_file(waiting.file(queue));
    }
}

/// Writes down why the reader would not take what was kept for an app.
fn note_refused(queue: &Path, waiting: &Waiting, why: &str) {
    let mut noted = waiting.clone();
    if let Some(send) = noted.app.as_mut() {
        send.refused = Some(why.to_owned());
    }
    let _ = write_whole(
        &queue.join(format!("{}.json", waiting.id)),
        noted.record().as_bytes(),
    );
}

/// Files for an app to keep for a reader: what the queue lists them as,
/// how they will be sent, and how they are put in the queue's folder.
pub struct KeptForApp<'a> {
    /// What the queue lists them as, such as "12 photos for Frame".
    pub title: &'a str,
    pub send: AppSend,
    /// How many bytes they will take in the queue, for the cap.
    pub bytes: u64,
    /// The serial of the saved reader they are for. An app send always
    /// names one, because files meant for one reader's Frame have no
    /// business on another's.
    pub reader: &'a str,
    /// Puts the files in the folder it is given.
    pub fill: &'a dyn Fn(&Path) -> Result<(), String>,
}

/// Puts files for an app in the queue.
///
/// The folder is filled under another name and moved into place, and the
/// record is written last, so a queue read half way through a copy finds
/// nothing to send rather than half the photos.
pub fn enqueue_app(queue: &Path, kept: &KeptForApp<'_>) -> Result<Waiting, String> {
    make_private_folder(queue)
        .map_err(|error| format!("could not make the queue at {}: {error}", queue.display()))?;
    crate::queue::watch_by_default();
    let held: u64 = waiting(queue).iter().map(|waiting| waiting.bytes).sum();
    if held.saturating_add(kept.bytes) > MOST_WAITING_BYTES {
        return Err(crate::console::unsupported(format!(
            "{} is waiting for your Kobo already, and {} more would pass the {} that may \
             wait at once. Wake the reader and run kobo queue send.",
            crate::books::size_words(held),
            crate::books::size_words(kept.bytes),
            crate::books::size_words(MOST_WAITING_BYTES)
        )));
    }
    let mut waiting = Waiting {
        id: unique(),
        title: kept.title.to_owned(),
        site: None,
        file_name: kept.title.to_owned(),
        held: Held::App,
        bytes: kept.bytes,
        reader: Some(kept.reader.to_owned()),
        digest: None,
        url: None,
        written_by: Some(VERSION.to_owned()),
        app: Some(kept.send.clone()),
    };
    let folder = waiting.file(queue);
    let partial = folder.with_extension("writing");
    let _ = fs::remove_dir_all(&partial);
    make_private_folder(&partial)
        .map_err(|error| format!("could not keep the files for the reader: {error}"))?;
    if let Err(error) = (kept.fill)(&partial).and_then(|()| {
        fs::rename(&partial, &folder)
            .map_err(|error| format!("could not keep the files for the reader: {error}"))
    }) {
        let _ = fs::remove_dir_all(&partial);
        return Err(error);
    }
    waiting.bytes = folder_bytes(&folder);
    write_whole(
        &queue.join(format!("{}.json", waiting.id)),
        waiting.record().as_bytes(),
    )
    .inspect_err(|_| {
        let _ = fs::remove_dir_all(&folder);
    })?;
    Ok(waiting)
}

/// Takes one thing out of the queue without sending it, and says whether it
/// was there.
///
/// Refused while a delivery is under way: the thing being removed may be the
/// one half way to the reader, and taking its file from under the copy would
/// leave the reader with a book this computer says it never sent.
pub fn remove(queue: &Path, id: &str) -> Result<bool, String> {
    // Taking two files away is a moment's work; a minute is plenty.
    let Some(_claim) = Claim::take(queue, Duration::from_secs(60)) else {
        return Err(
            "A delivery to your Kobo is under way. Remove it when that has finished.".to_owned(),
        );
    };
    let Some(found) = waiting(queue).into_iter().find(|waiting| waiting.id == id) else {
        return Ok(false);
    };
    forget(queue, &found);
    Ok(true)
}

/// What a sync did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Report {
    /// The titles that landed, in the order they went, counting a newer copy
    /// that replaced an older one: the reader has something it did not have,
    /// and Books lists the card again for it.
    pub delivered: Vec<String>,
    /// How many of those were books and not articles.
    pub books: usize,
    /// Which of those were files for an app, by the title the queue gave
    /// them.
    pub apps: Vec<String>,
    /// The queue entries that replaced an older copy on the reader. Each is
    /// in `delivered` as well.
    pub updated: Vec<String>,
    /// The queue entries the reader already had, which were let go.
    pub already: Vec<String>,
    /// How many are still waiting.
    pub waiting: usize,
    /// How many of those are waiting for a different reader than this one,
    /// or for a newer kobo than this one, neither of which is a problem or
    /// reported as one.
    pub elsewhere: usize,
    /// How many of those were sent to a reader by name and waited because
    /// this reader was not asked who it is. It may be the very reader they
    /// are for, so they are owed here and not counted as elsewhere.
    pub unconfirmed: usize,
    /// Why some were not delivered, in words for the owner.
    pub problem: Option<String>,
    /// What the connection itself said, for `kobo clip sync` to print under
    /// the sentence when someone needs to see why.
    pub detail: Option<String>,
}

impl Report {
    /// The one line `kobo clip sync --json` prints, which the Sidekick helper
    /// hands to Books as it is.
    ///
    /// Counts and one sentence, never the titles, so the line stays a few
    /// hundred bytes however many articles went: Books reads at most 16 KiB
    /// of an answer, and would take a long list for a failed request.
    ///
    /// `delivered` counts articles alone, because the shelf that asked is
    /// the articles shelf and says the number back as articles. Books that
    /// went in the same sync are counted beside it, where a Books that knows
    /// to look can find them and one that does not is not misled.
    pub fn to_json(&self) -> String {
        let articles = self
            .delivered
            .len()
            .saturating_sub(self.books + self.apps.len());
        let mut reply = kobo_json::ObjectBuilder::new()
            .set("delivered", u32::try_from(articles).unwrap_or(u32::MAX))
            .set("waiting", u32::try_from(self.waiting).unwrap_or(u32::MAX));
        if self.books > 0 {
            reply = reply.set("books", u32::try_from(self.books).unwrap_or(u32::MAX));
        }
        if let Some(problem) = &self.problem {
            reply = reply.set("problem", problem.as_str());
        }
        reply.build().to_json()
    }

    /// What landed, counted in words: "2 articles and 1 book".
    #[must_use]
    pub fn landed_words(&self) -> String {
        let articles = self
            .delivered
            .len()
            .saturating_sub(self.books + self.apps.len());
        with_apps(things_word(articles, self.books), &self.apps)
    }
}

/// This kobo's version, as each thing it puts in the queue records it.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether this kobo may send `entry` at all, whichever reader it reaches.
///
/// A window that stays open through an update keeps running the kobo it
/// came with, and both it and the newer kobo the update put in place work the
/// same queue. The older one sends a thing as its own version knows how, and
/// that is not always what the newer one promised when it kept it. An older
/// window once took a batch of articles kept to replace the copies on the
/// reader, found those copies there, and let every one of them go as already
/// delivered, so none arrived. A thing kept by a newer kobo is left for one
/// that knows what it meant. A version that does not read is newer than any
/// this kobo knows of. Things kept before records said who kept them are
/// sent as they always were.
fn sendable_here(entry: &Waiting) -> bool {
    entry
        .written_by
        .as_deref()
        .is_none_or(|writer| kobo_app_store::cobalt_version_at_least(VERSION, writer))
}

/// Which of the things waiting a sync may take.
///
/// A thing sent to a named reader goes only to that one. With two readers in
/// a house, a novel sent to the one in the study must not land on whichever
/// happens to wake first. A thing sent to no reader in particular, which is
/// every article, goes to the reader the owner would have meant: the one
/// they name when they send the queue, or the saved one when it goes by
/// itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Addressed<'a> {
    /// The serial of the reader being sent to, when it is known. Without it
    /// this reader could be any of them, so it takes only what was sent to
    /// no reader by name.
    pub serial: Option<&'a str>,
    /// Whether this reader also takes what was sent to no reader by name.
    pub unnamed: bool,
    /// Whether files an app's reader once refused are tried again. Only
    /// when the owner asks, with `kobo queue send`: the watcher trying the
    /// same refusal every half minute would spend the reader's radio on
    /// an answer that has not changed.
    pub again: bool,
}

impl Addressed<'_> {
    /// A reader nobody asked who it is: it takes everything that was sent to
    /// no reader by name. Only the tests send this way now, since a clip
    /// names the reader it was sent to whenever the owner named one.
    #[cfg(test)]
    pub const UNASKED: Self = Self {
        serial: None,
        unnamed: true,
        again: false,
    };

    fn takes(self, entry: &Waiting) -> bool {
        match (entry.reader.as_deref(), self.serial) {
            (None, _) => self.unnamed,
            // A book for the reader in the study, sent to whichever reader
            // an article was going to, would land on the wrong one and then
            // be forgotten here, so nobody would ever find the mistake. It
            // waits for a send that knows which reader it has reached.
            (Some(_), None) => false,
            (Some(wanted), Some(this)) => wanted == this,
        }
    }
}

/// Why a book sent to one reader by name was not sent to the one reached.
pub const UNCONFIRMED: &str =
    "Books sent to a particular reader wait for it, and this one could not be asked which reader it is.";

/// Whether a sync given `patience`, with `time_left` of it, leaves `entry`
/// for a sync with more time.
///
/// A book that could not finish in the time left at the slowest speed worth
/// waiting for is not started. Cut off half way it would have spent the
/// reader's radio and the rest of this sync on nothing, and a sync with the
/// time for it is the one that should carry it.
///
/// Files for an app that could not finish that way even in the longest sync
/// there is would never be started at all, and the queue took them. Their
/// app shapes them before they go, as Frame makes a photo the size of the
/// screen, so they often need far less, and a sync with that longest time
/// tries them with all it has.
fn leaves_for_later(entry: &Waiting, patience: Duration, time_left: Duration) -> bool {
    if beyond_any_sync(entry) {
        patience < LONGEST_SYNC
    } else {
        entry.held != Held::Article && crate::books::copy_time(entry.bytes) > time_left
    }
}

/// Whether `entry` is files for an app too large to finish in the longest
/// sync at the slowest speed worth waiting for.
fn beyond_any_sync(entry: &Waiting) -> bool {
    entry.held == Held::App && crate::books::copy_time(entry.bytes) > LONGEST_SYNC
}

/// What files for an app that did not finish in the longest sync are kept
/// with, for the owner to read.
const TOO_MANY_AT_ONCE: &str = "They did not finish going over in the two hours a sync \
     may take. Remove them with kobo queue remove and send fewer at a time.";

/// Sends one app's files with the app's own command, and says whether they
/// went (`Some(true)`), were refused and stay for the owner (`Some(false)`),
/// or found the reader gone, which ends the sync (`None`).
///
/// Files refused before are tried again only when `again` says the owner
/// asked, with `kobo queue send`. Files beyond any sync that run out of
/// time are kept the same way, with [`TOO_MANY_AT_ONCE`]: tried again at
/// every look, they would hold the reader's radio for two hours at a time
/// and never arrive.
fn sync_app(
    queue: &Path,
    entry: &Waiting,
    (time_left, again, beyond_any_sync): (Duration, bool, bool),
    send: &mut impl FnMut(&Parcel, Duration) -> Result<Saved, Missed>,
    report: &mut Report,
) -> Option<bool> {
    if entry.was_refused() && !again {
        return Some(false);
    }
    let parcel = match crate::app_sends::parcel(queue, entry) {
        Ok(parcel) => parcel,
        Err(why) => {
            note_refused(queue, entry, &why);
            report.problem = Some(format!("Your Kobo did not get {}.", entry.title));
            report.detail = Some(why);
            return Some(false);
        }
    };
    match send(&parcel, time_left) {
        Ok(_) => {
            forget(queue, entry);
            note_sent(queue, entry, None);
            report.delivered.push(entry.title.clone());
            report.apps.push(entry.title.clone());
            Some(true)
        }
        Err(Missed::Away(reason)) if beyond_any_sync && reason == crate::app_sends::RAN_OUT => {
            note_refused(queue, entry, TOO_MANY_AT_ONCE);
            report.problem = Some(format!("Your Kobo did not get {}.", entry.title));
            report.detail = Some(TOO_MANY_AT_ONCE.to_owned());
            Some(false)
        }
        Err(Missed::Away(reason)) => {
            report.problem = Some(AWAY.to_owned());
            report.detail = Some(reason);
            None
        }
        Err(Missed::Refused(reason)) => {
            note_refused(queue, entry, &reason);
            report.problem = Some(format!("Your Kobo would not take {}.", entry.title));
            report.detail = Some(reason);
            Some(false)
        }
    }
}

/// Sends what is waiting and addressed to `reader`, articles first and each
/// kind oldest first, until `patience` runs out or the reader stops
/// answering. Each copy gets only the time left, so the sync, and its claim
/// on the queue, end within `patience`.
///
/// Only one sync works the queue at a time, so a clip arriving while Sync on
/// the reader is under way cannot send the same article twice. A second one
/// reports what is waiting and leaves it to the first.
pub fn sync_for(
    queue: &Path,
    reader: &Reader,
    patience: Duration,
    addressed: Addressed<'_>,
) -> Report {
    sync_only(queue, patience, addressed, |parcel, left| {
        deliver_parcel(reader, parcel, left)
    })
}

/// How long sending all of `waiting` may take: each thing's own allowance,
/// one after another, and never more than two hours.
///
/// For a sync nobody is waiting on. The reader's Sync button and a clip
/// from a browser have someone watching and a short limit of their own; the
/// watcher and `kobo queue send` have a queue to empty, and a limit that
/// only stops a connection gone quiet from holding the queue for ever.
#[must_use]
pub fn patience_for_all(waiting: &[Waiting]) -> Duration {
    let whole: Duration = waiting
        .iter()
        .map(|entry| match entry.held {
            Held::Article => COPY_PATIENCE,
            Held::Book => crate::books::patience_for(entry.bytes),
            Held::App => crate::app_sends::patience_for(entry.bytes),
        })
        .sum();
    whole.clamp(COPY_PATIENCE, LONGEST_SYNC)
}

/// Copies one thing from the queue to `reader`, by the copy its kind uses.
fn deliver_parcel(reader: &Reader, parcel: &Parcel, patience: Duration) -> Result<Saved, Missed> {
    match parcel.held {
        Held::Article => deliver(reader, &parcel.clone().into_article(), patience),
        Held::Book => crate::books::deliver_kept(reader, parcel, patience),
        Held::App => crate::app_sends::deliver(reader, parcel, patience),
    }
}

#[cfg(test)]
pub(crate) fn sync_with(
    queue: &Path,
    patience: Duration,
    send: impl FnMut(&Parcel, Duration) -> Result<Saved, Missed>,
) -> Report {
    sync_only(queue, patience, Addressed::UNASKED, send)
}

/// The order a sync sends in: articles before books, and each oldest first.
///
/// An article is a few megabytes and somebody clipped it to read tonight; a
/// book can be hundreds. Sent in the order they were queued, one large book
/// at the head would spend the whole of a short sync, such as the one the
/// reader's own Sync button gets, and the articles behind it would wait for
/// a longer one that may be a day away.
///
/// Files for apps go among the books, in the order they were sent, because
/// that order can matter to them: photos sent to replace an album and then
/// a few more added to it have to arrive the same way round.
fn in_sending_order(mut queued: Vec<Waiting>) -> Vec<Waiting> {
    queued.sort_by_key(|waiting| waiting.held != Held::Article);
    queued
}

pub(crate) fn sync_only(
    queue: &Path,
    patience: Duration,
    addressed: Addressed<'_>,
    mut send: impl FnMut(&Parcel, Duration) -> Result<Saved, Missed>,
) -> Report {
    let Some(_claim) = Claim::take(queue, patience.saturating_add(CLAIM_MARGIN)) else {
        return Report {
            waiting: waiting(queue).len(),
            problem: Some("Another delivery from this computer is under way.".to_owned()),
            ..Report::default()
        };
    };
    let started = Instant::now();
    let mut report = Report::default();
    let queued = in_sending_order(waiting(queue));
    let mut left = queued.len();
    for entry in &queued {
        if !sendable_here(entry) {
            report.elsewhere += 1;
            continue;
        }
        if !addressed.takes(entry) {
            if entry.reader.is_some() && addressed.serial.is_none() {
                report.unconfirmed += 1;
            } else {
                report.elsewhere += 1;
            }
            continue;
        }
        let time_left = patience.saturating_sub(started.elapsed());
        if time_left < LEAST_COPY {
            break;
        }
        if leaves_for_later(entry, patience, time_left) {
            continue;
        }
        if entry.held == Held::App {
            let timing = (time_left, addressed.again, beyond_any_sync(entry));
            let Some(went) = sync_app(queue, entry, timing, &mut send, &mut report) else {
                break;
            };
            left -= usize::from(went);
            continue;
        }
        let parcel = match load(queue, entry) {
            Ok(parcel) => parcel,
            // A record without its file cannot ever be sent.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                forget(queue, entry);
                left -= 1;
                continue;
            }
            // Anything else may pass, such as a disk that is busy or a file
            // another program has open, and the kept copy is the only one
            // there may be. Forgotten here, it would be gone while the
            // owner was told the queue was sent.
            Err(error) => {
                report.problem = Some(format!(
                    "{} waiting for your Kobo could not be read on this computer, and is kept.",
                    match entry.held {
                        Held::Article => "An article",
                        Held::Book | Held::App => "A book",
                    }
                ));
                report.detail = Some(format!("{}: {error}", entry.file(queue).display()));
                continue;
            }
        };
        match send(&parcel, time_left) {
            Ok(saved @ (Saved::New(_) | Saved::Updated(_))) => {
                forget(queue, entry);
                left -= 1;
                let updated = matches!(saved, Saved::Updated(_));
                note_sent(
                    queue,
                    entry,
                    updated.then_some("It was updated on your Kobo."),
                );
                report.delivered.push(entry.title.clone());
                report.books += usize::from(entry.held == Held::Book);
                if updated {
                    report.updated.push(entry.id.clone());
                }
            }
            // Not an arrival, so not counted as one.
            Ok(Saved::Already(_)) => {
                forget(queue, entry);
                left -= 1;
                note_sent(queue, entry, Some("It was already on your Kobo."));
                report.already.push(entry.id.clone());
            }
            Err(Missed::Away(reason)) => {
                report.problem = Some(AWAY.to_owned());
                report.detail = Some(reason);
                break;
            }
            // A refusal is about this one, such as a book too large for the
            // card's space; the rest may still fit.
            Err(Missed::Refused(reason)) => {
                report.problem = Some(format!(
                    "Your Kobo would not take {}.",
                    match entry.held {
                        Held::Article => "an article",
                        Held::Book | Held::App => "a book",
                    }
                ));
                report.detail = Some(reason);
            }
        }
    }
    report.waiting = left;
    report
}

/// What a reader that did not answer is, to its owner.
pub const AWAY: &str = "Your Kobo did not answer. It may be asleep or away from Wi-Fi.";

/// How long a clip keeps sending before it leaves the rest for later. The
/// owner, or a browser notification, is waiting on it.
const SEND_PATIENCE: Duration = Duration::from_secs(60);

/// Writes a landing into the history the Send page shows.
fn note_sent(queue: &Path, entry: &Waiting, note: Option<&str>) {
    use crate::sent_history::{record, Entry, Outcome};
    let mut sent = Entry::now(&entry.title, entry.held.word(), Outcome::Sent);
    sent.url.clone_from(&entry.url);
    sent.site.clone_from(&entry.site);
    sent.note = note.map(str::to_owned);
    record(queue, &sent);
}

/// Where one clip ended up.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Landing {
    /// On the reader. `also` counts articles that had been waiting and went
    /// with it. `already` is an article the reader had exactly as it is, so
    /// nothing was written. `updated` is one the reader had an older copy of,
    /// which this clip replaced.
    Landed {
        reader: String,
        also: usize,
        already: bool,
        updated: bool,
    },
    /// Kept on this computer for the next sync, and why.
    Waiting { why: String },
}

/// Sends an article now if the reader can be reached, and keeps it for
/// later if not.
///
/// The article joins the queue first and the queue is then sent, oldest
/// first, so anything clipped while the reader was asleep goes with it.
/// `reader` is the reader to send to, or why there is none to try.
///
/// `serial` is the saved reader the owner named, when they named one. The
/// article waits for that reader alone if it is asleep, and the send now
/// also takes whatever else was kept for it.
pub fn send_now(
    queue: &Path,
    article: &Article,
    reader: Result<Reader, String>,
    serial: Option<&str>,
) -> Result<Landing, String> {
    send_with(queue, article, reader, serial, deliver_parcel)
}

pub(crate) fn send_with(
    queue: &Path,
    article: &Article,
    reader: Result<Reader, String>,
    serial: Option<&str>,
    mut send: impl FnMut(&Reader, &Parcel, Duration) -> Result<Saved, Missed>,
) -> Result<Landing, String> {
    let kept = enqueue(queue, article, serial)?;
    let reader = match reader {
        Ok(reader) => reader,
        Err(why) => return Ok(Landing::Waiting { why }),
    };
    let addressed = Addressed {
        serial,
        unnamed: true,
        again: false,
    };
    let report = sync_only(queue, SEND_PATIENCE, addressed, |parcel, left| {
        send(&reader, parcel, left)
    });
    if waiting(queue).iter().any(|entry| entry.id == kept.id) {
        return Ok(Landing::Waiting {
            why: report.problem.unwrap_or_else(|| AWAY.to_owned()),
        });
    }
    let already = report.already.contains(&kept.id);
    Ok(Landing::Landed {
        reader: reader.label(),
        also: report.delivered.len().saturating_sub(usize::from(!already)),
        already,
        updated: report.updated.contains(&kept.id),
    })
}

/// The queue's claim, held by one sync at a time and let go when dropped.
///
/// The claim is a folder, because making a folder either succeeds or finds
/// one already there in a single step on every file system this runs on.
/// Inside it is a token naming the process, a name no other claim has, and
/// the moment the claim may be taken over. That moment comes from the
/// holder's own patience: a batch of books may rightly take two hours, and a
/// fixed limit shorter than that let a second sync take the queue half way
/// through and send the same books again, or let a removal take a book's
/// file from under its copy.
struct Claim {
    marker: PathBuf,
    id: String,
}

/// The claim folder's name in the queue.
const MARKER: &str = ".delivering";

/// The token's name inside the claim folder.
const TOKEN: &str = "owner";

/// Held for the moment a stale claim is taken away. Two processes can find
/// the same stale claim at once, and without this the second could take
/// away the fresh claim the first had just made in its place.
const BREAKING: &str = ".delivering-breaking";

impl Claim {
    /// Claims the queue for `hold`, or says it is held.
    fn take(queue: &Path, hold: Duration) -> Option<Self> {
        let _ = make_private_folder(queue);
        let marker = queue.join(MARKER);
        if let Some(claim) = Self::make(&marker, hold) {
            return Some(claim);
        }
        if !claim_is_stale(&marker) {
            return None;
        }
        // Looked at again under the guard, which a holder letting its claim
        // go also takes, so neither a claim made in the meantime nor one
        // being let go is ever the one removed.
        guarded(queue, || {
            if claim_is_stale(&marker) {
                let _ = fs::remove_file(marker.join(TOKEN));
                let _ = fs::remove_dir(&marker);
                Self::make(&marker, hold)
            } else {
                None
            }
        })
        .flatten()
    }

    /// Makes the claim folder and writes the token into it, or finds the
    /// folder already made.
    fn make(marker: &Path, hold: Duration) -> Option<Self> {
        fs::create_dir(marker).ok()?;
        let id = format!(
            "{}-{:016x}",
            unique(),
            std::hash::BuildHasher::hash_one(
                &std::collections::hash_map::RandomState::new(),
                unique()
            )
        );
        let token = format!(
            "pid={}\nid={id}\nexpires={}\n",
            std::process::id(),
            seconds_now().saturating_add(hold.as_secs())
        );
        // A claim nobody can tell is ours is let go at once: holding it,
        // this process could never let it go again.
        if fs::write(marker.join(TOKEN), token).is_err() {
            let _ = fs::remove_file(marker.join(TOKEN));
            let _ = fs::remove_dir(marker);
            return None;
        }
        Some(Self {
            marker: marker.to_owned(),
            id,
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // A claim kept past its expiry may have been taken over, and the
        // folder is then the new holder's to let go, not this one's. The look
        // and the removal happen under the guard a takeover holds, so a
        // takeover cannot land between them.
        let Some(queue) = self.marker.parent() else {
            return;
        };
        let marker = &self.marker;
        let id = &self.id;
        guarded(queue, || {
            if claim_token(marker).is_some_and(|held| &held.id == id) {
                let _ = fs::remove_file(marker.join(TOKEN));
                let _ = fs::remove_dir(marker);
            }
        });
    }
}

/// Runs `work` while holding the queue's takeover guard, waiting a few
/// seconds for it at most, and answers `None` when it could not be had.
///
/// The guard is held for a moment only, so one older than a minute was left
/// by a process that stopped while holding it, and is cleared.
fn guarded<T>(queue: &Path, work: impl FnOnce() -> T) -> Option<T> {
    let breaking = queue.join(BREAKING);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while fs::create_dir(&breaking).is_err() {
        if age_of(&breaking).is_some_and(|age| age > Duration::from_secs(60)) {
            let _ = fs::remove_dir(&breaking);
            continue;
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = work();
    let _ = fs::remove_dir(&breaking);
    Some(done)
}

/// What a claim's token says: whose it is, by its name and the process
/// that made it, and the moment it may be taken over.
struct Token {
    id: String,
    expires: u64,
    pid: Option<u32>,
}

/// The token in a claim, when it has one that reads.
fn claim_token(marker: &Path) -> Option<Token> {
    let text = fs::read_to_string(marker.join(TOKEN)).ok()?;
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    Some(Token {
        id: value("id")?.to_owned(),
        expires: value("expires")?.parse().ok()?,
        pid: value("pid").and_then(|pid| pid.parse().ok()),
    })
}

/// Whether the claim at `marker` may be taken over.
///
/// A claim is held for as long as its holder's sync could rightly take, which
/// can be hours. A holder that has stopped, because the window it ran in was
/// quit half way through a send, can never let its claim go, and waiting out
/// those hours blocked every send from every other companion. So a claim
/// whose process is gone from this computer is taken at once, and the expiry
/// is left for the holders that cannot be asked about.
///
/// A claim with no token that reads was made by a companion from before
/// claims carried one, or is being made this moment, and is honoured for as
/// long as the longest sync could still be running.
fn claim_is_stale(marker: &Path) -> bool {
    match claim_token(marker) {
        Some(token) => seconds_now() > token.expires || token.pid.is_some_and(process_is_gone),
        None => age_of(marker).is_some_and(|age| age > UNMARKED_CLAIM),
    }
}

/// Whether no process with this number is running on this computer.
///
/// The kernel is asked through `kill -0`, which sends nothing. Only its plain
/// "no such process" counts as gone: a process another account runs refuses
/// the signal and is still running, and a `kill` that could not be started
/// says nothing either way. In every case but the first the claim waits for
/// its expiry, because taking a running holder's claim sends what it is
/// sending a second time, and waiting only costs time.
#[cfg(unix)]
fn process_is_gone(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .output()
        .is_ok_and(|asked| {
            !asked.status.success()
                && String::from_utf8_lossy(&asked.stderr).contains("No such process")
        })
}

/// Where there is no `kill` to ask, every holder is taken to be running and
/// its claim is honoured until its expiry, as it was before processes were
/// asked about at all.
#[cfg(not(unix))]
fn process_is_gone(_pid: u32) -> bool {
    false
}

fn age_of(path: &Path) -> Option<Duration> {
    fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Makes `folder` and the folders above it, readable by this computer's
/// owner alone where the file system can say so.
///
/// The queue holds the pages somebody read and the books they keep, and on
/// a computer with more than one account that is nobody else's business.
/// A folder an older companion made open to everyone is closed too.
pub(crate) fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let permissions = fs::metadata(folder)?.permissions();
        if permissions.mode() & 0o077 != 0 {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(folder)
    }
}

/// Makes a file that was copied, and so took the permissions of its source,
/// readable by this computer's owner alone where the file system can say so.
///
/// Elsewhere there is nothing to do, and the result stays so callers read
/// the same on every system.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn close_to_others(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Opens `path` to be written from the start, made readable by this
/// computer's owner alone where the file system can say so, for the same
/// reason as [`make_private_folder`].
pub(crate) fn create_private(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// "1 article", "2 articles".
pub fn articles_word(count: usize) -> String {
    if count == 1 {
        "1 article".to_owned()
    } else {
        format!("{count} articles")
    }
}

/// "1 book", "2 books".
pub fn books_word(count: usize) -> String {
    if count == 1 {
        "1 book".to_owned()
    } else {
        format!("{count} books")
    }
}

/// So many articles and so many books, in the words a person would count
/// them in: whichever there are none of is left out, and nothing at all is
/// "nothing".
pub fn things_word(articles: usize, books: usize) -> String {
    match (articles, books) {
        (0, 0) => "nothing".to_owned(),
        (_, 0) => articles_word(articles),
        (0, _) => books_word(books),
        _ => format!("{} and {}", articles_word(articles), books_word(books)),
    }
}

/// [`things_word`], with what went to apps after it: by its title when
/// there is one, such as "12 photos for Frame", and counted when there are
/// more.
pub fn with_apps(things: String, apps: &[String]) -> String {
    let apps = match apps {
        [] => return things,
        [one] => one.clone(),
        several => format!("{} sends for apps", several.len()),
    };
    if things == "nothing" {
        apps
    } else {
        format!("{things} and {apps}")
    }
}

/// [`things_word`] for what is waiting.
pub fn waiting_words(waiting: &[Waiting]) -> String {
    let books = waiting
        .iter()
        .filter(|waiting| waiting.held == Held::Book)
        .count();
    let apps: Vec<String> = waiting
        .iter()
        .filter(|waiting| waiting.held == Held::App)
        .map(|waiting| waiting.title.clone())
        .collect();
    with_apps(
        things_word(waiting.len() - books - apps.len(), books),
        &apps,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-clip-delivery-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    fn article(title: &str) -> Article {
        Article {
            title: title.to_owned(),
            site: Some("example.org".to_owned()),
            file_name: kobo_article::book::file_name(title),
            epub: format!("book of {title}").into_bytes(),
            url: Some(format!("https://example.org/{title}")),
        }
    }

    #[test]
    fn an_article_lands_in_the_articles_folder_and_is_announced_after() {
        let card = scratch("land-card");
        let inbox = card.join("inbox");
        let name = new(deliver_to_folders(
            &card,
            &inbox,
            &article("How the river \"ran\""),
        ));
        assert_eq!(name, "How the river ran.epub");
        assert_eq!(
            fs::read(card.join("Articles").join(&name)).expect("saved"),
            b"book of How the river \"ran\""
        );
        let records: Vec<_> = fs::read_dir(&inbox)
            .expect("the inbox")
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(records.len(), 1, "one record and nothing half written");
        assert_eq!(
            records[0].extension().and_then(|e| e.to_str()),
            Some("json")
        );
        let record =
            kobo_json::parse(&fs::read_to_string(&records[0]).expect("read")).expect("valid");
        assert_eq!(
            record.get("title").and_then(kobo_json::Value::as_str),
            Some("How the river \"ran\"")
        );
        assert_eq!(
            record.get("path").and_then(kobo_json::Value::as_str),
            Some("Articles/How the river ran.epub")
        );
        assert_eq!(
            record.get("source").and_then(kobo_json::Value::as_str),
            Some("example.org")
        );
        assert_eq!(
            record.get("app").and_then(kobo_json::Value::as_str),
            Some("books")
        );
        let _ = fs::remove_dir_all(&card);
    }

    fn new(saved: Result<Saved, String>) -> String {
        match saved {
            Ok(Saved::New(name)) => name,
            other => panic!("not saved: {other:?}"),
        }
    }

    /// A book with the identifier a clip of `address` carries.
    fn clipped(title: &str, address: &str) -> Article {
        let slug: String = address
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Article {
            epub: format!(
                "PK..<dc:identifier id=\"bookid\">urn:cobalt:{slug}</dc:identifier>..{title}"
            )
            .into_bytes(),
            ..article(title)
        }
    }

    /// A later clip of the same page, as a page edited since or a better
    /// clipper makes it: the same identifier with more in the book.
    fn reclipped(title: &str, address: &str) -> Article {
        let mut article = clipped(title, address);
        article
            .epub
            .extend_from_slice(b"..a paragraph the first clip missed");
        article
    }

    fn inbox_count(inbox: &Path) -> usize {
        fs::read_dir(inbox).expect("the inbox").count()
    }

    #[test]
    fn the_same_article_clipped_again_unchanged_is_not_a_second_copy() {
        let card = scratch("same-card");
        let inbox = card.join("inbox");
        let first = new(deliver_to_folders(
            &card,
            &inbox,
            &clipped("Electronic paper", "en-wikipedia-org-wiki-electronic-paper"),
        ));
        let again = deliver_to_folders(
            &card,
            &inbox,
            &clipped("Electronic paper", "en-wikipedia-org-wiki-electronic-paper"),
        );
        assert_eq!(again, Ok(Saved::Already(first.clone())));
        // One identifier inside a longer one is a different article.
        let longer = new(deliver_to_folders(
            &card,
            &inbox,
            &clipped(
                "Electronic paper",
                "en-wikipedia-org-wiki-electronic-paper-display",
            ),
        ));
        assert_eq!(longer, "Electronic paper (2).epub");
        let announced = fs::read_dir(&inbox).expect("the inbox").count();
        assert_eq!(
            announced, 2,
            "the copy the reader had was not announced again"
        );
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn an_article_clipped_again_with_new_contents_replaces_the_old_copy_under_its_name() {
        let card = scratch("updated-card");
        let inbox = card.join("inbox");
        let page = "www-lesswrong-com-posts-near-the-end";
        let first = new(deliver_to_folders(
            &card,
            &inbox,
            &clipped("Near the end", page),
        ));
        // Renamed on the card since, as an owner tidying over USB might.
        let shelf = card.join("Articles");
        fs::rename(shelf.join(&first), shelf.join("Knuth.epub")).expect("renamed");
        let newer = reclipped("Near the end", page);
        assert_eq!(
            deliver_to_folders(&card, &inbox, &newer),
            Ok(Saved::Updated("Knuth.epub".to_owned()))
        );
        assert_eq!(
            fs::read(shelf.join("Knuth.epub")).expect("replaced"),
            newer.epub
        );
        let names: Vec<String> = fs::read_dir(&shelf)
            .expect("listed")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["Knuth.epub"],
            "no second copy and nothing half written"
        );
        assert_eq!(inbox_count(&inbox), 2, "the newer copy is announced");
        // The same newer copy sent once more is already there.
        assert_eq!(
            deliver_to_folders(&card, &inbox, &newer),
            Ok(Saved::Already("Knuth.epub".to_owned()))
        );
        assert_eq!(inbox_count(&inbox), 2);
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn of_two_older_copies_the_first_by_name_is_replaced_and_the_other_is_left_alone() {
        let card = scratch("duplicates-card");
        let inbox = card.join("inbox");
        let page = "example-org-tides";
        let shelf = card.join("Articles");
        fs::create_dir_all(&shelf).expect("the shelf");
        let older = clipped("Tides", page);
        // Two copies an older companion left, the second copied by hand.
        fs::write(shelf.join("Tides.epub"), &older.epub).expect("one copy");
        fs::write(shelf.join("Tides (2).epub"), &older.epub).expect("another");
        let newer = reclipped("Tides", page);
        assert_eq!(
            deliver_to_folders(&card, &inbox, &newer),
            Ok(Saved::Updated("Tides (2).epub".to_owned())),
            "the first in name order, as the reader's shell lists them"
        );
        assert_eq!(
            fs::read(shelf.join("Tides.epub")).expect("kept"),
            older.epub
        );
        // A copy with exactly these bytes anywhere among them means there is
        // nothing to write, even when it is not the first.
        assert_eq!(
            deliver_to_folders(&card, &inbox, &older),
            Ok(Saved::Already("Tides.epub".to_owned()))
        );
        assert_eq!(inbox_count(&inbox), 1);
        let _ = fs::remove_dir_all(&card);
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_script_saves_an_article_once_replaces_a_newer_clip_and_reports_the_copy_it_had() {
        let card = scratch("script-card");
        let run = |article: &Article| {
            let script = device_script(article)
                .replace(DEVICE_ARTICLES, &card.join("Articles").to_string_lossy())
                .replace(DEVICE_INBOX, &card.join("inbox").to_string_lossy());
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .output()
                .expect("sh runs");
            assert!(output.status.success(), "{output:?}");
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        let page = "en-wikipedia-org-wiki-electronic-paper";
        assert_eq!(
            run(&clipped("Electronic paper", page)),
            "saved=Electronic paper.epub"
        );
        assert_eq!(
            run(&clipped("Electronic paper", page)),
            "already=Electronic paper.epub"
        );
        let newer = reclipped("Electronic paper", page);
        assert_eq!(run(&newer), "updated=Electronic paper.epub");
        assert_eq!(
            fs::read(card.join("Articles").join("Electronic paper.epub")).expect("replaced"),
            newer.epub
        );
        assert_eq!(run(&newer), "already=Electronic paper.epub");
        assert_eq!(
            run(&article("Electronic paper")),
            "saved=Electronic paper (2).epub"
        );
        let mut announced: Vec<String> = fs::read_dir(card.join("inbox"))
            .expect("the inbox")
            .flatten()
            .map(|entry| {
                let record = kobo_json::parse(&fs::read_to_string(entry.path()).expect("read"))
                    .expect("a whole record");
                record
                    .get("path")
                    .and_then(kobo_json::Value::as_str)
                    .expect("a path")
                    .to_owned()
            })
            .collect();
        announced.sort();
        assert_eq!(
            announced,
            [
                "Articles/Electronic paper (2).epub",
                "Articles/Electronic paper.epub",
                "Articles/Electronic paper.epub"
            ],
            "the first copy, the newer clip over it, and the different article"
        );
        let hidden = fs::read_dir(card.join("Articles"))
            .expect("listed")
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with('.'));
        assert!(!hidden, "no partial file is left behind");
        let _ = fs::remove_dir_all(&card);
    }

    #[cfg(unix)]
    #[test]
    fn sends_that_finish_together_each_keep_their_own_book() {
        let card = scratch("together-card");
        let shelf = card.join("Articles");
        fs::create_dir_all(&shelf).expect("the shelf");
        let senders: Vec<_> = (0..12)
            .map(|sender| {
                let shelf = shelf.clone();
                std::thread::spawn(move || {
                    let script = format!(
                        "set -eu\ndir='{dir}'\nstem='Tides'\n\
                         partial=\"$dir/.send-$$.writing\"\n\
                         printf '%s' 'edition {sender}' > \"$partial\"\n\
                         {settling}\
                         printf '%s' \"$name\"\n",
                        dir = shelf.to_string_lossy(),
                        settling = settling_script(".epub"),
                    );
                    let output = std::process::Command::new("sh")
                        .arg("-c")
                        .arg(script)
                        .output()
                        .expect("sh runs");
                    assert!(output.status.success(), "{output:?}");
                    String::from_utf8_lossy(&output.stdout).into_owned()
                })
            })
            .collect();
        let mut names: Vec<String> = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender finished"))
            .collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 12, "every send was told a name of its own");
        let mut editions: Vec<String> = fs::read_dir(&shelf)
            .expect("listed")
            .flatten()
            .map(|entry| fs::read_to_string(entry.path()).expect("a book"))
            .collect();
        editions.sort();
        let mut sent: Vec<String> = (0..12).map(|sender| format!("edition {sender}")).collect();
        sent.sort();
        assert_eq!(
            editions, sent,
            "no book was replaced and nothing else was left"
        );
        let _ = fs::remove_dir_all(&card);
    }

    #[cfg(unix)]
    #[test]
    fn a_name_the_card_refuses_stops_the_send_and_holds_nothing() {
        let card = scratch("refusing-card");
        let script = format!(
            "set -eu\ndir='{dir}'\nstem='Tides'\npartial=\"$dir/.send-$$.writing\"\n{settling}",
            dir = card.join("no-such-shelf").to_string_lossy(),
            settling = settling_script(".epub"),
        );
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh runs");
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("would not take the name Tides.epub"),
            "{output:?}"
        );
        let _ = fs::remove_dir_all(&card);
    }

    /// A page with an article on it, as a browser would hand it over.
    fn page(title: &str, subject: &str) -> String {
        let paragraph = format!(
            "<p>{subject} is the matter of this whole page, and the page goes on about \
             {subject} at length, sentence after sentence, so that any reader would take \
             it for an article and keep every word of it.</p>"
        );
        format!(
            "<!DOCTYPE html><html><head><title>{title}</title></head><body><article>\
             <h1>{title}</h1>{}</article></body></html>",
            paragraph.repeat(8)
        )
    }

    /// A book made as one sent from the browser is made, with nothing
    /// fetched and the same bytes for the same ask every time.
    fn from_the_browser(url: &str, title: &str, html: &str, selection: Option<&str>) -> Article {
        let mut ask = kobo_json::ObjectBuilder::new()
            .set("url", url)
            .set("title", title)
            .set("html", html);
        if let Some(selection) = selection {
            ask = ask.set("kind", "selection").set("selection", selection);
        }
        let asked = crate::clip_host::asked(ask.build().to_json().as_bytes()).expect("an ask");
        let source = crate::clip_host::source_of(&asked);
        let options = kobo_article::Options {
            pictures: false,
            modified: Some("2026-12-12T09:00:00Z".to_owned()),
            ..kobo_article::Options::default()
        };
        let clipping = crate::clip::make(&source, &options).expect("a book");
        crate::clip::article_of(&clipping, Some(source.page()))
    }

    /// A whole page, a passage of it, and a page whose address differs only
    /// in a slash, sent in the order that once left one book of the three.
    fn three_sends() -> [Article; 3] {
        let tides = page("Tides", "The pull of the moon");
        [
            from_the_browser("https://site.example/a-b", "Tides", &tides, None),
            from_the_browser(
                "https://site.example/a-b",
                "Tides",
                &tides,
                Some("<p>The pull of the moon raises the sea twice a day.</p>"),
            ),
            from_the_browser(
                "https://site.example/a/b",
                "Currents",
                &page("Currents", "The run of the current"),
                None,
            ),
        ]
    }

    #[test]
    fn a_passage_and_a_page_at_an_address_that_reads_alike_each_land_as_books_of_their_own() {
        let card = scratch("distinct-card");
        let inbox = card.join("inbox");
        let sends = three_sends();
        let landed: Vec<Result<Saved, String>> = sends
            .iter()
            .map(|article| deliver_to_folders(&card, &inbox, article))
            .collect();
        assert_eq!(
            landed,
            [
                Ok(Saved::New("Tides.epub".to_owned())),
                Ok(Saved::New("Tides (2).epub".to_owned())),
                Ok(Saved::New("Currents.epub".to_owned())),
            ]
        );
        // Each is still known for itself when it is sent again.
        assert_eq!(
            deliver_to_folders(&card, &inbox, &sends[0]),
            Ok(Saved::Already("Tides.epub".to_owned()))
        );
        assert_eq!(
            deliver_to_folders(&card, &inbox, &sends[1]),
            Ok(Saved::Already("Tides (2).epub".to_owned()))
        );
        let _ = fs::remove_dir_all(&card);
    }

    /// Runs the script that saves `article` on a reader against `card`, a
    /// folder standing in for the reader's, and says what it said.
    #[cfg(unix)]
    fn saved_by_script(card: &Path, article: &Article) -> String {
        let script = device_script(article)
            .replace(DEVICE_ARTICLES, &card.join("Articles").to_string_lossy())
            .replace(DEVICE_INBOX, &card.join("inbox").to_string_lossy());
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh runs");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_script_keeps_a_passage_and_a_page_at_an_address_that_reads_alike_apart() {
        let card = scratch("distinct-script-card");
        let run = |article: &Article| saved_by_script(&card, article);
        let sends = three_sends();
        let said: Vec<String> = sends.iter().map(run).collect();
        assert_eq!(
            said,
            [
                "saved=Tides.epub",
                "saved=Tides (2).epub",
                "saved=Currents.epub"
            ]
        );
        assert_eq!(run(&sends[1]), "already=Tides (2).epub");
        let _ = fs::remove_dir_all(&card);
    }

    /// An article as an older version made it, known by its address with
    /// the punctuation flattened.
    fn sent_before(url: &str, title: &str) -> Vec<u8> {
        kobo_doc::epub::write_publication(&kobo_doc::epub::Publication {
            title: title.to_owned(),
            author: None,
            language: "en".to_owned(),
            publisher: None,
            date: None,
            source: Some(url.to_owned()),
            identifier: None,
            modified: "2026-12-01T09:00:00Z".to_owned(),
            stylesheet: None,
            pages: vec![kobo_doc::epub::Page {
                title: title.to_owned(),
                body: "<p>As it read a week ago.</p>".to_owned(),
                ..kobo_doc::epub::Page::default()
            }],
            resources: Vec::new(),
        })
        .expect("a small book fits a zip")
    }

    /// A card holding what an older version sent from `/a/b` and `/a-b`,
    /// the first in name order being the one from the other address.
    fn card_from_before(name: &str) -> PathBuf {
        let card = scratch(name);
        let folder = card.join(ARTICLES);
        fs::create_dir_all(&folder).expect("an articles folder");
        let currents = sent_before("https://site.example/a/b", "Currents");
        fs::write(folder.join("Currents.epub"), currents).expect("an older book");
        let tides = sent_before("https://site.example/a-b", "Tides");
        fs::write(folder.join("Tides.epub"), tides).expect("an older book");
        card
    }

    #[test]
    fn an_article_an_older_version_sent_is_updated_and_one_from_an_address_that_reads_alike_is_not()
    {
        let card = card_from_before("former-card");
        let inbox = card.join("inbox");
        let currents = fs::read(card.join(ARTICLES).join("Currents.epub")).expect("a book");
        let [tides, passage, _] = three_sends();
        assert_eq!(
            deliver_to_folders(&card, &inbox, &tides),
            Ok(Saved::Updated("Tides.epub".to_owned()))
        );
        assert_eq!(
            fs::read(card.join(ARTICLES).join("Currents.epub")).expect("a book"),
            currents,
            "the book from the other address was left as it was"
        );
        assert_eq!(
            deliver_to_folders(&card, &inbox, &passage),
            Ok(Saved::New("Tides (2).epub".to_owned())),
            "a passage never stands in for the article it came from"
        );
        let _ = fs::remove_dir_all(&card);
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_script_updates_an_article_an_older_version_sent_and_only_that_one() {
        let card = card_from_before("former-script-card");
        let currents = fs::read(card.join(ARTICLES).join("Currents.epub")).expect("a book");
        let [tides, passage, _] = three_sends();
        assert_eq!(saved_by_script(&card, &tides), "updated=Tides.epub");
        assert_eq!(
            fs::read(card.join(ARTICLES).join("Currents.epub")).expect("a book"),
            currents
        );
        assert_eq!(saved_by_script(&card, &passage), "saved=Tides (2).epub");
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn a_book_without_an_identifier_has_nothing_to_look_for() {
        assert_eq!(identity_of(b"book of Tides"), None);
        assert_eq!(
            identity_of(b"<dc:identifier id=\"bookid\">urn:cobalt:a b</dc:identifier>"),
            None
        );
        assert_eq!(
            identity_of(b"<dc:identifier id=\"bookid\">urn:cobalt:tides-1</dc:identifier>")
                .as_deref(),
            Some(">urn:cobalt:tides-1<")
        );
    }

    #[test]
    fn a_sync_lets_go_of_what_the_reader_had_without_counting_it_as_arrived() {
        let queue = scratch("already-queue");
        enqueue(&queue, &article("One"), None).expect("queued");
        enqueue(&queue, &article("Two"), None).expect("queued");
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            Ok(if article.title == "One" {
                Saved::Already(article.file_name.clone())
            } else {
                Saved::New(article.file_name.clone())
            })
        });
        assert_eq!(report.delivered, ["Two"]);
        assert_eq!(report.already.len(), 1);
        assert_eq!(report.waiting, 0);
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_sync_counts_a_newer_copy_as_arrived_and_the_history_says_it_was_updated() {
        let queue = scratch("updated-queue");
        enqueue(&queue, &article("One"), None).expect("queued");
        enqueue(&queue, &article("Two"), None).expect("queued");
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            Ok(if article.title == "One" {
                Saved::Updated(article.file_name.clone())
            } else {
                Saved::Already(article.file_name.clone())
            })
        });
        assert_eq!(
            report.delivered,
            ["One"],
            "Books lists the card again for it"
        );
        assert_eq!(report.updated.len(), 1);
        assert_eq!(report.already.len(), 1);
        let notes: Vec<Option<String>> = crate::sent_history::recent(&queue, 10)
            .into_iter()
            .map(|entry| entry.note)
            .collect();
        assert_eq!(
            notes,
            [
                Some("It was already on your Kobo.".to_owned()),
                Some("It was updated on your Kobo.".to_owned())
            ]
        );
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_clip_that_replaced_an_older_copy_lands_as_updated() {
        let queue = scratch("updated-send-queue");
        let landing = send_with(
            &queue,
            &article("Tides"),
            Ok(Reader::Simulator),
            None,
            |_, parcel, _| Ok(Saved::Updated(parcel.file_name.clone())),
        )
        .expect("sent");
        assert_eq!(
            landing,
            Landing::Landed {
                reader: "the simulator".to_owned(),
                also: 0,
                already: false,
                updated: true,
            }
        );
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_second_article_with_the_same_title_takes_the_next_number() {
        let card = scratch("again-card");
        let inbox = card.join("inbox");
        let first = new(deliver_to_folders(&card, &inbox, &article("Tides")));
        let second = new(deliver_to_folders(&card, &inbox, &article("Tides")));
        assert_eq!(
            (first.as_str(), second.as_str()),
            ("Tides.epub", "Tides (2).epub")
        );
        let hidden = fs::read_dir(card.join("Articles"))
            .expect("listed")
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with('.'));
        assert!(!hidden, "no partial file is left behind");
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn the_reader_script_carries_every_value_encoded_and_announces_last() {
        let script = device_script(&article("Robert'); rm -rf /"));
        assert!(!script.contains("rm -rf"), "a title reached the shell");
        assert!(script.contains("/mnt/onboard/Articles"));
        let claimed = script
            .find("( set -C; : > \"$dir/$name\" )")
            .expect("the name is taken only if nothing has it");
        let saved = script
            .find("mv -f \"$partial\" \"$dir/$name\"")
            .expect("the book is moved into place");
        let replaced = script
            .find("mv -f \"$partial\" \"$older\"")
            .expect("a newer copy is moved over the older one");
        let announced = script.find("mv \"$record\"").expect("the notice is moved");
        assert!(claimed < saved, "the name is taken before the book moves");
        assert!(
            saved < announced && replaced < announced,
            "the notice must follow the book"
        );
    }

    #[test]
    fn the_notice_halves_make_a_valid_record_around_any_saved_name() {
        let (before, after) = notice_halves(&article("A \\ title \u{1}"));
        let record = format!("{before}A title (2).epub{after}");
        let parsed = kobo_json::parse(&record).expect("valid json");
        assert_eq!(
            parsed.get("path").and_then(kobo_json::Value::as_str),
            Some("Articles/A title (2).epub")
        );
    }

    #[test]
    fn the_queue_keeps_articles_in_the_order_they_were_clipped() {
        let queue = scratch("order");
        for title in ["First", "Second", "Third"] {
            enqueue(&queue, &article(title), None).expect("queued");
        }
        let titles: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(titles, ["First", "Second", "Third"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_book_whose_record_was_never_written_is_not_sent() {
        let queue = scratch("half");
        fs::write(queue.join("1-1-1.epub"), b"half").expect("a book alone");
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn items_queued_in_one_millisecond_keep_the_order_they_were_queued_in() {
        let mut ids = vec!["1700-42-10", "1700-42-9", "1699-42-11", "1700-41-12"];
        ids.sort_by_key(|id| queue_order(id));
        assert_eq!(ids, ["1699-42-11", "1700-41-12", "1700-42-9", "1700-42-10"]);
    }

    #[test]
    fn a_sync_sends_what_waits_and_forgets_only_what_landed() {
        let queue = scratch("sync");
        for title in ["One", "Two", "Three"] {
            enqueue(&queue, &article(title), None).expect("queued");
        }
        let mut tried = Vec::new();
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            tried.push(article.title.clone());
            if article.title == "Two" {
                Err(Missed::Away("The reader is asleep.".to_owned()))
            } else {
                Ok(Saved::New(article.file_name.clone()))
            }
        });
        assert_eq!(
            tried,
            ["One", "Two"],
            "a reader that went away is not tried again"
        );
        assert_eq!(report.delivered, ["One"]);
        assert_eq!(report.waiting, 2);
        assert_eq!(report.problem.as_deref(), Some(AWAY), "said plainly");
        assert_eq!(report.detail.as_deref(), Some("The reader is asleep."));
        let left: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(left, ["Two", "Three"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_refused_article_waits_while_the_rest_go_on() {
        let queue = scratch("refused");
        for title in ["Huge", "Small"] {
            enqueue(&queue, &article(title), None).expect("queued");
        }
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            if article.title == "Huge" {
                Err(Missed::Refused("The card is full.".to_owned()))
            } else {
                Ok(Saved::New(article.file_name.clone()))
            }
        });
        assert_eq!(report.delivered, ["Small"]);
        assert_eq!(report.waiting, 1);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn two_syncs_at_once_never_send_the_same_article_twice() {
        let queue = scratch("claim");
        enqueue(&queue, &article("Only"), None).expect("queued");
        let held = Claim::take(&queue, Duration::from_secs(60)).expect("the first claim");
        let report = sync_with(&queue, Duration::from_secs(60), |_, _| {
            panic!("a second sync sent an article while the first held the queue")
        });
        assert_eq!(report.waiting, 1);
        assert!(report.problem.is_some());
        drop(held);
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            Ok(Saved::New(article.file_name.clone()))
        });
        assert_eq!(report.delivered, ["Only"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn the_report_reads_back_as_the_json_books_expects() {
        let report = Report {
            delivered: vec!["One".to_owned(), "Two".to_owned()],
            waiting: 1,
            problem: Some("The reader is asleep.".to_owned()),
            detail: Some("ssh: connect to host 192.168.1.9 port 22: timed out".to_owned()),
            ..Report::default()
        };
        let parsed = kobo_json::parse(&report.to_json()).expect("valid");
        assert_eq!(
            parsed.get("delivered").and_then(kobo_json::Value::as_i64),
            Some(2)
        );
        assert_eq!(
            parsed.get("waiting").and_then(kobo_json::Value::as_i64),
            Some(1)
        );
        assert_eq!(
            parsed.get("problem").and_then(kobo_json::Value::as_str),
            Some("The reader is asleep.")
        );
        assert!(
            parsed.get("detail").is_none(),
            "the reader is told the sentence"
        );
    }

    #[test]
    fn the_report_stays_small_however_many_articles_went() {
        let report = Report {
            delivered: (0..2_000)
                .map(|n| format!("{n} {}", "word ".repeat(18)))
                .collect(),
            ..Report::default()
        };
        let json = report.to_json();
        assert!(json.len() < 256, "{} bytes", json.len());
        let parsed = kobo_json::parse(&json).expect("valid");
        assert_eq!(
            parsed.get("delivered").and_then(kobo_json::Value::as_i64),
            Some(2_000)
        );
        assert!(parsed.get("titles").is_none());
    }

    #[test]
    fn each_copy_gets_only_the_time_left_and_none_starts_with_too_little() {
        let queue = scratch("deadline");
        for title in ["One", "Two"] {
            enqueue(&queue, &article(title), None).expect("queued");
        }
        let mut given = Vec::new();
        let report = sync_with(&queue, Duration::from_secs(30), |article, left| {
            given.push(left);
            Ok(Saved::New(article.file_name.clone()))
        });
        assert_eq!(report.delivered, ["One", "Two"]);
        assert!(given.iter().all(|left| *left <= Duration::from_secs(30)));
        assert!(given.windows(2).all(|pair| pair[1] <= pair[0]));

        enqueue(&queue, &article("Late"), None).expect("queued");
        let report = sync_with(&queue, LEAST_COPY - Duration::from_secs(1), |_, _| {
            panic!("a copy started with less time than one takes")
        });
        assert_eq!(report.waiting, 1);
        let _ = fs::remove_dir_all(&queue);
    }

    /// A book in the queue, as `kobo send` leaves one for a reader that is
    /// away.
    fn keep_book(queue: &Path, name: &str, bytes: usize, reader: Option<&str>) -> Waiting {
        let source = queue.join(format!("source-{name}"));
        fs::create_dir_all(queue).expect("the queue");
        fs::write(&source, vec![b'b'; bytes]).expect("a book");
        let kept = enqueue_book(
            queue,
            KeptBook {
                source: &source,
                title: name.trim_end_matches(".epub"),
                file_name: name,
                bytes: bytes as u64,
                digest: name,
                reader,
            },
        )
        .expect("kept");
        fs::remove_file(&source).expect("the original goes");
        match kept {
            Kept::New(waiting) | Kept::Already(waiting) => waiting,
        }
    }

    #[test]
    fn articles_go_before_books_however_they_were_queued() {
        let queue = scratch("order-kinds");
        keep_book(&queue, "Novel.epub", 10, None);
        enqueue(&queue, &article("Clipped later"), None).expect("queued");
        let mut sent = Vec::new();
        let report = sync_with(&queue, Duration::from_secs(60), |parcel, _| {
            sent.push((parcel.title.clone(), parcel.held));
            Ok(Saved::New(parcel.file_name.clone()))
        });
        assert_eq!(
            sent,
            [
                ("Clipped later".to_owned(), Held::Article),
                ("Novel".to_owned(), Held::Book)
            ]
        );
        assert_eq!(report.books, 1);
        assert_eq!(report.landed_words(), "1 article and 1 book");
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_book_goes_only_to_the_reader_it_was_sent_to() {
        let queue = scratch("addressed");
        keep_book(&queue, "For the study.epub", 10, Some("N222"));
        enqueue(&queue, &article("For whoever reads"), None).expect("queued");
        let to_the_bedroom = Addressed {
            serial: Some("N111"),
            unnamed: true,
            again: false,
        };
        let report = sync_only(
            &queue,
            Duration::from_secs(60),
            to_the_bedroom,
            |parcel, _| Ok(Saved::New(parcel.file_name.clone())),
        );
        assert_eq!(report.delivered, ["For whoever reads"]);
        assert_eq!((report.waiting, report.elsewhere), (1, 1));
        assert_eq!(
            report.problem, None,
            "waiting for another reader is no fault"
        );

        let to_the_study = Addressed {
            serial: Some("N222"),
            unnamed: false,
            again: false,
        };
        let report = sync_only(
            &queue,
            Duration::from_secs(60),
            to_the_study,
            |parcel, _| Ok(Saved::New(parcel.file_name.clone())),
        );
        assert_eq!(report.delivered, ["For the study"]);
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn an_article_kept_for_a_named_reader_waits_for_that_reader_and_no_other() {
        let queue = scratch("article-for-the-study");
        enqueue(&queue, &article("For the study"), Some("N222")).expect("queued");
        let to_the_bedroom = Addressed {
            serial: Some("N111"),
            unnamed: true,
            again: false,
        };
        let report = sync_only(
            &queue,
            Duration::from_secs(60),
            to_the_bedroom,
            |parcel, _| Ok(Saved::New(parcel.file_name.clone())),
        );
        assert!(report.delivered.is_empty(), "{:?}", report.delivered);
        let unasked = sync_with(&queue, Duration::from_secs(60), |_, _| {
            panic!("a reader that was not asked who it is must not take it")
        });
        assert!(unasked.delivered.is_empty());

        let to_the_study = Addressed {
            serial: Some("N222"),
            unnamed: false,
            again: false,
        };
        let report = sync_only(
            &queue,
            Duration::from_secs(60),
            to_the_study,
            |parcel, _| Ok(Saved::New(parcel.file_name.clone())),
        );
        assert_eq!(report.delivered, ["For the study"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_clip_for_a_named_reader_that_is_asleep_waits_for_that_reader() {
        let queue = scratch("clip-named-asleep");
        let landing = send_with(
            &queue,
            &article("Tonight"),
            Err(AWAY.to_owned()),
            Some("N222"),
            |_, _, _| panic!("nothing should be sent while the reader is away"),
        )
        .expect("kept");
        assert!(matches!(landing, Landing::Waiting { .. }));
        let left = waiting(&queue);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].reader.as_deref(), Some("N222"));
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_named_reader_reached_now_takes_the_clip_and_the_book_kept_for_it() {
        let queue = scratch("clip-named-awake");
        keep_book(&queue, "For the study.epub", 10, Some("N222"));
        keep_book(&queue, "For the bedroom.epub", 10, Some("N111"));
        let mut sent = Vec::new();
        let landing = send_with(
            &queue,
            &article("Clipped now"),
            Ok(Reader::Device("192.168.1.9".to_owned())),
            Some("N222"),
            |_, parcel, _| {
                sent.push(parcel.title.clone());
                Ok(Saved::New(parcel.file_name.clone()))
            },
        )
        .expect("sent");
        assert_eq!(sent, ["Clipped now", "For the study"]);
        assert!(matches!(landing, Landing::Landed { .. }));
        let left: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(left, ["For the bedroom"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_reader_that_takes_only_its_own_leaves_the_articles_for_the_saved_one() {
        let queue = scratch("unnamed");
        enqueue(&queue, &article("For whoever reads"), None).expect("queued");
        let only_its_own = Addressed {
            serial: Some("N222"),
            unnamed: false,
            again: false,
        };
        let report = sync_only(&queue, Duration::from_secs(60), only_its_own, |_, _| {
            panic!("an article for nobody by name went to a reader that takes only its own")
        });
        assert_eq!((report.waiting, report.elsewhere), (1, 1));
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_book_too_large_for_the_time_left_is_not_started_and_the_rest_still_go() {
        let queue = scratch("too-large");
        // Fifty megabytes needs some six minutes at the slowest speed worth
        // waiting for, and the reader's Sync button gets a hundred seconds.
        let large = keep_book(&queue, "Atlas.pdf", 0, None);
        let record = queue.join(format!("{}.json", large.id));
        fs::OpenOptions::new()
            .write(true)
            .open(large.file(&queue))
            .and_then(|file| file.set_len(50 * 1024 * 1024))
            .expect("a large book");
        assert!(record.is_file());
        keep_book(&queue, "Novella.epub", 10, None);
        let mut sent = Vec::new();
        let report = sync_with(&queue, Duration::from_secs(100), |parcel, _| {
            sent.push(parcel.title.clone());
            Ok(Saved::New(parcel.file_name.clone()))
        });
        assert_eq!(sent, ["Novella"]);
        assert_eq!(report.waiting, 1);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_record_from_before_books_could_wait_is_still_an_article() {
        let queue = scratch("old-record");
        fs::write(queue.join("5-1-0.epub"), b"an article").expect("its book");
        fs::write(
            queue.join("5-1-0.json"),
            r#"{"title":"Tides","file_name":"Tides.epub","site":"example.org"}"#,
        )
        .expect("its record");
        let found = waiting(&queue);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].held, Held::Article);
        assert_eq!(found[0].bytes, 10);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_kind_this_companion_does_not_know_is_left_alone_and_never_guessed_at() {
        let queue = scratch("new-record");
        fs::write(queue.join("5-1-0.epub"), b"something newer").expect("its file");
        fs::write(
            queue.join("5-1-0.json"),
            r#"{"title":"Tides","file_name":"Tides.epub","kind":"audiobook"}"#,
        )
        .expect("its record");
        assert!(waiting(&queue).is_empty());
        assert!(
            queue.join("5-1-0.json").is_file(),
            "left for a companion that knows it"
        );
        let _ = fs::remove_dir_all(&queue);
    }

    /// Rewrites the record of the thing queued as `id` as if the kobo of
    /// `version` had kept it, or one from before records said.
    fn kept_by(queue: &Path, id: &str, version: Option<&str>) {
        let mut kept = waiting(queue)
            .into_iter()
            .find(|entry| entry.id == id)
            .expect("it waits");
        kept.written_by = version.map(str::to_owned);
        fs::write(queue.join(format!("{id}.json")), kept.record()).expect("its record");
    }

    #[test]
    fn everything_kept_says_which_kobo_kept_it() {
        let queue = scratch("written-by");
        enqueue(&queue, &article("Tides"), None).expect("queued");
        keep_book(&queue, "Novel.epub", 10, None);
        let found = waiting(&queue);
        assert_eq!(found.len(), 2);
        for entry in found {
            assert_eq!(entry.written_by.as_deref(), Some(VERSION));
        }
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_thing_kept_by_a_newer_kobo_is_left_in_the_queue_for_it() {
        let queue = scratch("kept-by-newer");
        let newer = enqueue(&queue, &article("Newer"), None).expect("queued");
        kept_by(&queue, &newer.id, Some("999.0.0"));
        let unread = enqueue(&queue, &article("Unread"), None).expect("queued");
        kept_by(&queue, &unread.id, Some("1.0.0-next"));
        enqueue(&queue, &article("Ours"), None).expect("queued");
        let mut tried = Vec::new();
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            tried.push(article.title.clone());
            Ok(Saved::Already(article.file_name.clone()))
        });
        assert_eq!(tried, ["Ours"], "neither was sent nor let go");
        assert_eq!((report.waiting, report.elsewhere), (2, 2));
        assert_eq!(report.problem, None, "a newer kobo will send them");
        let left: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(left, ["Newer", "Unread"]);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_thing_kept_by_this_kobo_an_older_one_or_one_from_before_is_sent() {
        let queue = scratch("kept-by-older");
        let older = enqueue(&queue, &article("Older"), None).expect("queued");
        kept_by(&queue, &older.id, Some("0.3.1"));
        let before = enqueue(&queue, &article("Before"), None).expect("queued");
        kept_by(&queue, &before.id, None);
        enqueue(&queue, &article("Ours"), None).expect("queued");
        let report = sync_with(&queue, Duration::from_secs(60), |article, _| {
            Ok(Saved::New(article.file_name.clone()))
        });
        assert_eq!(report.delivered, ["Older", "Before", "Ours"]);
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_waiting_book_is_no_epub_a_companion_from_before_would_send_as_an_article() {
        let queue = scratch("book-suffix");
        let kept = keep_book(&queue, "Novel.epub", 10, None);
        assert!(!queue.join(format!("{}.epub", kept.id)).exists());
        assert!(queue.join(format!("{}.book", kept.id)).is_file());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn removing_one_thing_takes_its_record_and_its_file_and_nothing_else() {
        let queue = scratch("remove");
        let novel = keep_book(&queue, "Novel.epub", 10, None);
        let kept = enqueue(&queue, &article("Kept"), None).expect("queued");
        assert_eq!(remove(&queue, &novel.id), Ok(true));
        assert_eq!(remove(&queue, &novel.id), Ok(false), "it was already gone");
        let left = waiting(&queue);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, kept.id);
        assert!(!novel.file(&queue).exists());
        let _ = fs::remove_dir_all(&queue);
    }

    /// Photos kept for the reader with serial `N111`, which come to `bytes`
    /// before Frame makes each the size of the screen. The file is given its
    /// length without being written, so a gigabyte takes no room on the disk.
    fn photos_for_frame(queue: &Path, bytes: u64) -> Waiting {
        enqueue_app(
            queue,
            &KeptForApp {
                title: "900 photos for Frame",
                send: AppSend {
                    app: "frame".to_owned(),
                    verb: "push".to_owned(),
                    options: Vec::new(),
                    names: Vec::new(),
                    path: None,
                    whole: false,
                    refused: None,
                },
                bytes,
                reader: "N111",
                fill: &|into: &Path| {
                    fs::File::create(into.join("harbour.png"))
                        .and_then(|file| file.set_len(bytes))
                        .map_err(|error| error.to_string())
                },
            },
        )
        .expect("kept")
    }

    const TO_N111: Addressed<'static> = Addressed {
        serial: Some("N111"),
        unnamed: false,
        again: false,
    };

    #[test]
    fn photos_too_large_for_the_slowest_copy_in_any_sync_are_still_tried_by_a_sync_with_the_most_time(
    ) {
        let queue = scratch("photo-batch");
        photos_for_frame(&queue, 1 << 30);
        assert!(
            crate::books::copy_time(1 << 30) > LONGEST_SYNC,
            "a gigabyte of photos, as the outside review sent"
        );
        let given = std::cell::RefCell::new(Vec::new());
        let send = |_: &Parcel, left: Duration| {
            given.borrow_mut().push(left);
            Ok(Saved::New(String::new()))
        };
        sync_only(&queue, SEND_PATIENCE, TO_N111, send);
        assert!(
            given.borrow().is_empty(),
            "a clip's minute was spent on photos it could not finish"
        );
        let report = sync_only(&queue, patience_for_all(&waiting(&queue)), TO_N111, send);
        let given = given.into_inner();
        let [left] = given.as_slice() else {
            panic!("tried {} times", given.len());
        };
        assert!(*left > LONGEST_SYNC - Duration::from_secs(60), "{left:?}");
        assert_eq!(report.delivered, ["900 photos for Frame"]);
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn photos_that_did_not_finish_in_the_longest_sync_wait_for_the_owner_to_send_fewer() {
        let queue = scratch("photo-batch-ran-out");
        photos_for_frame(&queue, 1 << 30);
        let report = sync_only(
            &queue,
            patience_for_all(&waiting(&queue)),
            TO_N111,
            |_, _| Err(Missed::Away(crate::app_sends::RAN_OUT.to_owned())),
        );
        assert_eq!(
            report.problem.as_deref(),
            Some("Your Kobo did not get 900 photos for Frame.")
        );
        let detail = report.detail.unwrap_or_default();
        assert!(detail.contains("send fewer at a time"), "{detail}");
        let [kept] = waiting(&queue).try_into().expect("still waiting");
        assert!(kept.was_refused(), "the watcher would try it every look");
        let mut asked = 0;
        sync_only(&queue, LONGEST_SYNC, TO_N111, |_, _| {
            asked += 1;
            Ok(Saved::New(String::new()))
        });
        assert_eq!(asked, 0, "the watcher tried it again");
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn nothing_is_removed_from_under_a_delivery() {
        let queue = scratch("remove-busy");
        let kept = enqueue(&queue, &article("On its way"), None).expect("queued");
        let delivering =
            Claim::take(&queue, Duration::from_secs(60)).expect("a delivery under way");
        assert!(remove(&queue, &kept.id).is_err());
        drop(delivering);
        assert_eq!(remove(&queue, &kept.id), Ok(true));
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn the_queue_stops_taking_books_before_it_fills_the_disk() {
        let queue = scratch("full");
        let first = keep_book(&queue, "First.epub", 10, None);
        fs::OpenOptions::new()
            .write(true)
            .open(first.file(&queue))
            .and_then(|file| file.set_len(MOST_WAITING_BYTES))
            .expect("a queue at its limit");
        let source = queue.join("one-more");
        fs::write(&source, b"one more").expect("a book");
        let refused = enqueue_book(
            &queue,
            KeptBook {
                source: &source,
                title: "One more",
                file_name: "One more.epub",
                bytes: 8,
                digest: "one-more",
                reader: None,
            },
        )
        .expect_err("past the limit");
        assert!(refused.contains("copy the file over USB"), "{refused}");
        assert_eq!(waiting(&queue).len(), 1);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn what_landed_and_what_waits_are_counted_in_the_words_a_person_would_use() {
        assert_eq!(things_word(0, 0), "nothing");
        assert_eq!(things_word(1, 0), "1 article");
        assert_eq!(things_word(0, 3), "3 books");
        assert_eq!(things_word(2, 1), "2 articles and 1 book");
    }

    #[test]
    fn the_reader_is_told_of_articles_as_articles_and_of_books_beside_them() {
        let report = Report {
            delivered: vec!["Article".to_owned(), "Novel".to_owned()],
            books: 1,
            ..Report::default()
        };
        let parsed = kobo_json::parse(&report.to_json()).expect("valid");
        assert_eq!(
            parsed.get("delivered").and_then(kobo_json::Value::as_i64),
            Some(1),
            "the articles shelf says this number back as articles"
        );
        assert_eq!(
            parsed.get("books").and_then(kobo_json::Value::as_i64),
            Some(1)
        );
    }

    #[test]
    fn a_clip_lands_with_what_was_waiting_and_the_queue_is_left_empty() {
        let queue = scratch("send-landed");
        enqueue(&queue, &article("Earlier"), None).expect("queued");
        let mut sent = Vec::new();
        let landing = send_with(
            &queue,
            &article("Now"),
            Ok(Reader::Device("192.168.1.9".to_owned())),
            None,
            |_, article, _| {
                sent.push(article.title.clone());
                Ok(Saved::New(article.file_name.clone()))
            },
        )
        .expect("sent");
        assert_eq!(sent, ["Earlier", "Now"], "oldest first");
        assert_eq!(
            landing,
            Landing::Landed {
                reader: "the reader at 192.168.1.9".to_owned(),
                also: 1,
                already: false,
                updated: false,
            }
        );
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_clip_for_a_reader_that_is_asleep_waits_and_says_so_plainly() {
        let queue = scratch("send-asleep");
        let landing = send_with(
            &queue,
            &article("Now"),
            Ok(Reader::Device("192.168.1.9".to_owned())),
            None,
            |_, _, _| Err(Missed::Away("ssh: connect to host: timed out".to_owned())),
        )
        .expect("kept");
        assert_eq!(
            landing,
            Landing::Waiting {
                why: AWAY.to_owned()
            }
        );
        assert_eq!(waiting(&queue).len(), 1);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_clip_with_no_reader_to_try_is_kept_with_the_reason() {
        let queue = scratch("send-none");
        let landing = send_with(
            &queue,
            &article("Now"),
            Err("No reader is saved.".to_owned()),
            None,
            |_, _, _| panic!("nothing should be sent without a reader"),
        )
        .expect("kept");
        assert_eq!(
            landing,
            Landing::Waiting {
                why: "No reader is saved.".to_owned()
            }
        );
        assert_eq!(waiting(&queue).len(), 1);
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_book_addressed_to_one_reader_is_not_sent_with_an_article_to_another() {
        let queue = scratch("article-carries-book");
        keep_book(&queue, "For the study.epub", 10, Some("N222"));
        let mut sent = Vec::new();
        let landing = send_with(
            &queue,
            &article("Clipped now"),
            Ok(Reader::Device("192.168.1.9".to_owned())),
            None,
            |_, parcel, _| {
                sent.push(parcel.title.clone());
                Ok(Saved::New(parcel.file_name.clone()))
            },
        )
        .expect("sent");
        assert_eq!(sent, ["Clipped now"]);
        assert!(matches!(landing, Landing::Landed { also: 0, .. }));
        let left: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(
            left,
            ["For the study"],
            "kept for the reader it was sent to"
        );
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_book_for_a_named_reader_waits_when_the_reader_reached_could_not_be_asked() {
        let queue = scratch("unconfirmed");
        keep_book(&queue, "For the study.epub", 10, Some("N222"));
        enqueue(&queue, &article("For whoever reads"), None).expect("queued");
        let report = sync_only(
            &queue,
            Duration::from_secs(60),
            Addressed::UNASKED,
            |parcel, _| Ok(Saved::New(parcel.file_name.clone())),
        );
        assert_eq!(report.delivered, ["For whoever reads"]);
        assert_eq!(
            (report.waiting, report.elsewhere, report.unconfirmed),
            (1, 0, 1),
            "it may be this very reader's book, so it is owed and not elsewhere"
        );
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_kept_copy_that_cannot_be_read_for_now_is_kept_and_the_owner_is_told() {
        let queue = scratch("unreadable");
        enqueue(&queue, &article("One"), None).expect("queued");
        let second = enqueue(&queue, &article("Two"), None).expect("queued");
        let file = second.file(&queue);
        let report = sync_with(&queue, Duration::from_secs(60), |parcel, _| {
            if parcel.title == "One" {
                // Something in the way of reading the next one, which is
                // there but cannot be read as a file for now.
                fs::remove_file(&file).expect("its file goes");
                fs::create_dir(&file).expect("in its place");
            }
            Ok(Saved::New(parcel.file_name.clone()))
        });
        fs::remove_dir(&file).expect("out of the way again");
        fs::write(&file, b"an article").expect("readable again");
        assert_eq!(report.delivered, ["One"]);
        assert_eq!(report.waiting, 1);
        let problem = report.problem.expect("the owner is told");
        assert!(problem.contains("could not be read"), "{problem}");
        assert!(report.detail.is_some());
        let left: Vec<_> = waiting(&queue).into_iter().map(|w| w.title).collect();
        assert_eq!(left, ["Two"], "its record was kept");
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_claim_taken_over_after_its_expiry_is_not_let_go_by_its_first_holder() {
        let queue = scratch("claim-taken-over");
        let first = Claim::take(&queue, Duration::from_secs(60)).expect("the first claim");
        // The first holder ran past the time it asked for.
        fs::write(
            first.marker.join(TOKEN),
            format!("pid=1\nid={}\nexpires=1\n", first.id),
        )
        .expect("an expired token");
        let second = Claim::take(&queue, Duration::from_secs(60)).expect("taken over");
        drop(first);
        assert!(
            queue.join(MARKER).is_dir(),
            "the second claim is still held"
        );
        assert!(
            Claim::take(&queue, Duration::from_secs(60)).is_none(),
            "nobody else may take it while the second holds it"
        );
        drop(second);
        assert!(!queue.join(MARKER).exists());
        assert!(Claim::take(&queue, Duration::from_secs(60)).is_some());
        let _ = fs::remove_dir_all(&queue);
    }

    /// Leaves a claim on `queue` as process `pid` would have made it, held
    /// for an hour from now.
    fn claim_owned_by(queue: &Path, pid: u32) {
        let marker = queue.join(MARKER);
        fs::create_dir(&marker).expect("a claim folder");
        fs::write(
            marker.join(TOKEN),
            format!(
                "pid={pid}\nid=elsewhere\nexpires={}\n",
                seconds_now() + 3600
            ),
        )
        .expect("its token");
    }

    #[test]
    fn a_claim_whose_owner_is_still_running_is_honoured_until_its_expiry() {
        let queue = scratch("claim-owner-running");
        claim_owned_by(&queue, std::process::id());
        assert!(Claim::take(&queue, Duration::from_secs(60)).is_none());
        let kept = enqueue(&queue, &article("On its way"), None).expect("queued");
        assert!(remove(&queue, &kept.id).is_err());
        let _ = fs::remove_dir_all(&queue);
    }

    #[cfg(unix)]
    #[test]
    fn a_claim_whose_owner_has_exited_is_taken_at_once() {
        let queue = scratch("claim-owner-exited");
        let mut gone = std::process::Command::new("true")
            .spawn()
            .expect("a process to outlive");
        let pid = gone.id();
        gone.wait().expect("it exited");
        claim_owned_by(&queue, pid);
        let taken = Claim::take(&queue, Duration::from_secs(60)).expect("taken over");
        assert_eq!(
            claim_token(&taken.marker).and_then(|token| token.pid),
            Some(std::process::id())
        );
        drop(taken);
        assert!(!queue.join(MARKER).exists());
        let _ = fs::remove_dir_all(&queue);
    }

    #[cfg(unix)]
    #[test]
    fn a_claim_held_by_a_process_this_account_cannot_signal_is_still_honoured() {
        // The first process runs as the system and refuses an ordinary
        // account's signal, which says it is running, not that it is gone.
        let queue = scratch("claim-owner-other-account");
        claim_owned_by(&queue, 1);
        assert!(Claim::take(&queue, Duration::from_secs(60)).is_none());
        let _ = fs::remove_dir_all(&queue);
    }

    /// Sets a file's or a folder's modified time `ago` into the past.
    #[cfg(unix)]
    fn backdate(path: &Path, ago: Duration) {
        fs::File::open(path)
            .and_then(|file| file.set_modified(SystemTime::now() - ago))
            .expect("backdated");
    }

    #[cfg(unix)]
    #[test]
    fn a_claim_is_honoured_until_its_own_expiry_however_old_its_folder() {
        let queue = scratch("claim-long-batch");
        let batch = Claim::take(&queue, Duration::from_secs(3 * 60 * 60)).expect("a long batch");
        backdate(&batch.marker, Duration::from_secs(20 * 60));
        assert!(
            Claim::take(&queue, Duration::from_secs(60)).is_none(),
            "a batch twenty minutes into its hours is still running"
        );
        let kept = enqueue(&queue, &article("On its way"), None).expect("queued");
        assert!(remove(&queue, &kept.id).is_err());
        drop(batch);
        let _ = fs::remove_dir_all(&queue);
    }

    #[cfg(unix)]
    #[test]
    fn a_claim_from_a_companion_before_tokens_is_honoured_for_the_longest_sync() {
        let queue = scratch("claim-unmarked");
        let marker = queue.join(MARKER);
        fs::create_dir(&marker).expect("an older companion's claim");
        backdate(&marker, Duration::from_secs(20 * 60));
        assert!(Claim::take(&queue, Duration::from_secs(60)).is_none());
        backdate(&marker, Duration::from_secs(3 * 60 * 60));
        let taken = Claim::take(&queue, Duration::from_secs(60)).expect("long given up");
        drop(taken);
        assert!(!marker.exists());
        let _ = fs::remove_dir_all(&queue);
    }

    #[cfg(unix)]
    #[test]
    fn the_queue_and_what_waits_in_it_are_readable_by_the_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).expect("there").permissions().mode() & 0o777;
        let queue = scratch("private");
        fs::set_permissions(&queue, fs::Permissions::from_mode(0o755)).expect("left open");
        let kept = enqueue(&queue, &article("Private"), None).expect("queued");
        assert_eq!(mode(&queue), 0o700);
        assert_eq!(mode(&kept.file(&queue)), 0o600);
        assert_eq!(mode(&queue.join(format!("{}.json", kept.id))), 0o600);
        let book = keep_book(&queue, "Diary.epub", 10, None);
        assert_eq!(mode(&book.file(&queue)), 0o600, "not the source's own");
        let _ = fs::remove_dir_all(&queue);
    }

    #[test]
    fn a_queued_article_keeps_its_query_but_never_a_login_or_a_fragment() {
        let queue = scratch("queued-address");
        let mut sent = article("Tides");
        sent.url = Some("https://me:secret@example.org/tides?id=4#token=abc".to_owned());
        let kept = enqueue(&queue, &sent, None).expect("queued");
        let record = fs::read_to_string(queue.join(format!("{}.json", kept.id))).expect("record");
        assert!(record.contains("example.org/tides?id=4"), "{record}");
        assert!(!record.contains("secret"), "{record}");
        assert!(!record.contains("token=abc"), "{record}");
        let _ = fs::remove_dir_all(&queue);
    }
}
