//! Host-side tests: the whole app, driven as the runtime would drive it.
//!
//! `Sim` plays the runtime: it keeps the store and the shelf in memory,
//! answers the device questions, and holds every request the app makes until
//! a test answers it, so a test says exactly what the server replied.
use super::*;
use kobo_protocol::StoreError;
use kobo_sdk::DeviceRequest as Ask;
use kobo_sdk::{
    action_id, AppRunner, Command, Credential, DisplayMetrics, Node, Screen, StoreRequest, Task,
};
use std::collections::{BTreeMap, VecDeque};

const HOST: &str = "https://books.example.com";
const TOKEN: &str = "eyJhbGciOiJIUzI1NiJ9.payload.signature";
const RIVER: &[u8] = include_bytes!("../fixtures/river.epub");

/// The Libra Colour: a colour panel a little larger than the Clara's.
const LIBRA_COLOUR: DisplayMetrics = DisplayMetrics {
    width: 1264,
    height: 1680,
    pixels_per_inch: 300,
    text_scale: kobo_ui::TextScale::Default,
};

struct Sim {
    runner: AppRunner<App>,
    metrics: DisplayMetrics,
    colour: bool,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    partial: BTreeMap<String, Vec<u8>>,
    /// What the runtime holds under the name `grimmory`.
    token: Option<String>,
    /// The servers a token was handed over for.
    handed: Vec<(String, String)>,
    /// Requests made and not yet answered.
    tasks: Vec<(kobo_sdk::TaskId, Task)>,
    screen: Option<Screen>,
    /// The text fields the app asked to open: the starting text and the hint.
    fields: Vec<(String, String)>,
    /// Where the runtime was asked to keep each secret typed on its keyboard.
    secrets: Vec<kobo_sdk::SecretTarget>,
    /// Home's two lists stay unanswered, for a test that answers them itself.
    holds_home: bool,
    /// The dictionaries Cobalt has installed.
    dictionaries: Vec<kobo_sdk::InstalledDictionary>,
}

impl Sim {
    fn new(metrics: DisplayMetrics, colour: bool) -> Self {
        Self {
            runner: AppRunner::with_metrics(App::default(), metrics).showing_colour(colour),
            metrics,
            colour,
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            partial: BTreeMap::new(),
            token: None,
            handed: Vec::new(),
            tasks: Vec::new(),
            screen: None,
            fields: Vec::new(),
            secrets: Vec::new(),
            holds_home: false,
            dictionaries: Vec::new(),
        }
    }

    /// A reader with no covers, so a test sees only the requests it cares about.
    fn plain() -> Self {
        let mut sim = Self::new(kobo_sdk::CLARA_BW_METRICS, false);
        sim.store.insert(settings::KEY.into(), b"0".to_vec());
        sim
    }

    fn with_server(mut self) -> Self {
        self.store.insert(SERVER.into(), HOST.as_bytes().to_vec());
        self
    }

    fn with_token(mut self) -> Self {
        self.token = Some(TOKEN.into());
        self
    }

    /// Same reader, same store and shelf, a fresh process.
    fn restarted(self) -> Self {
        let mut next = Self::new(self.metrics, self.colour);
        next.store = self.store;
        next.shelf = self.shelf;
        next.token = self.token;
        next
    }

    fn start(mut self) -> Self {
        let commands = self.runner.start();
        self.feed(commands);
        self
    }

    // --- The runtime's side -----------------------------------------------------

    fn feed(&mut self, commands: Vec<Command>) {
        let mut queue: VecDeque<Command> = commands.into();
        while let Some(command) = queue.pop_front() {
            let more = match command {
                Command::SetScreen(screen) => {
                    self.screen = Some(screen);
                    Vec::new()
                }
                Command::Spawn { task, work } => {
                    if matches!(&work, Task::Fetch { url, .. } if url.contains("/thumbnail")) {
                        self.runner
                            .task_outcome(task, TaskOutcome::Failed(TaskError::NotFound))
                    } else if !self.holds_home
                        && matches!(&work, Task::Fetch { url, .. } if url.contains("/api/v1/app/books/"))
                    {
                        // Nothing to say on Home, so tests of other screens need not.
                        self.runner
                            .task_outcome(task, TaskOutcome::Completed(b"[]".to_vec()))
                    } else {
                        self.tasks.push((task, work));
                        Vec::new()
                    }
                }
                Command::Cancel(id) => {
                    self.tasks.retain(|(held, _)| *held != id);
                    Vec::new()
                }
                Command::Device(request) => self.device(request),
                Command::Store(request) => self.stored(request),
                _ => Vec::new(),
            };
            queue.extend(more);
        }
    }

    fn device(&mut self, request: Ask) -> Vec<Command> {
        match request {
            Ask::CheckSecrets { .. } => self.runner.device_result(DeviceResult::Secrets {
                present: self.token.iter().map(|_| api::SECRET.to_owned()).collect(),
            }),
            Ask::SetServerSecret {
                name,
                server,
                value,
            } => {
                if name == api::SECRET {
                    self.token = Some(value.as_str().to_owned());
                }
                self.handed.push((name, server));
                self.runner.device_result(DeviceResult::Done)
            }
            Ask::TypeText {
                initial,
                hint,
                save_as,
                ..
            } => {
                self.fields.push((initial, hint));
                self.secrets.extend(save_as);
                Vec::new()
            }
            // A light at 40%, a little warm, that takes what it is set to.
            Ask::ReadFrontlight => self
                .runner
                .device_result(DeviceResult::Frontlight { percent: 40 }),
            Ask::SetFrontlight { percent } => self
                .runner
                .device_result(DeviceResult::Frontlight { percent }),
            Ask::ReadWarmth => self.runner.device_result(DeviceResult::Warmth {
                percent: 20,
                steps: 11,
            }),
            Ask::SetWarmth { percent } => self
                .runner
                .device_result(DeviceResult::Warmth { percent, steps: 11 }),
            // One small dictionary that knows every word it is asked.
            Ask::LookupWord { word, .. } => self.runner.device_result(DeviceResult::Dictionary {
                entries: vec![kobo_sdk::DictionaryEntry {
                    dictionary: "Pocket English".into(),
                    language: "en".into(),
                    headword: word.to_lowercase(),
                    definition: format!("What a {} is, in a few words.", word.to_lowercase()),
                }],
                word,
            }),
            Ask::ReadDictionaries => self.runner.device_result(DeviceResult::Dictionaries {
                installed: self.dictionaries.clone(),
            }),
            Ask::InstallDictionary { language } => {
                self.dictionaries.push(kobo_sdk::InstalledDictionary {
                    file: format!("reader-dict-{language}.cdict"),
                    name: format!("reader.dict {}", language.to_uppercase()),
                    language,
                    bytes: 14 * 1024 * 1024,
                });
                self.runner.device_result(DeviceResult::Done)
            }
            Ask::RemoveDictionary { file } => {
                self.dictionaries.retain(|installed| installed.file != file);
                self.runner.device_result(DeviceResult::Done)
            }
            _ => self.runner.device_result(DeviceResult::Done),
        }
    }

    fn stored(&mut self, request: StoreRequest) -> Vec<Command> {
        let result = match request {
            StoreRequest::Save { key, value } => {
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.store.get(&key).cloned(),
                key,
            },
            StoreRequest::Forget { key } => {
                self.store.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::List => StoreResult::Keys(self.store.keys().cloned().collect()),
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                last,
            } => {
                let blob = self.partial.entry(name.clone()).or_default();
                blob.truncate(offset as usize);
                blob.extend_from_slice(&bytes);
                let size = u32::try_from(blob.len()).unwrap();
                if last {
                    let done = self.partial.remove(&name).unwrap();
                    self.shelf.insert(name.clone(), done);
                }
                StoreResult::ShelfWritten { name, size }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                Some(blob) => {
                    let start = (offset as usize).min(blob.len());
                    let end = (start + length as usize).min(blob.len());
                    StoreResult::ShelfRead {
                        bytes: blob[start..end].to_vec(),
                        size: u32::try_from(blob.len()).unwrap(),
                        offset,
                        name,
                    }
                }
                None => StoreResult::Denied(StoreError::Missing),
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                self.partial.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            StoreRequest::ShelfList => StoreResult::Shelf(
                self.shelf
                    .iter()
                    .map(|(name, blob)| (name.clone(), u32::try_from(blob.len()).unwrap()))
                    .collect(),
            ),
        };
        self.runner.store_result(result)
    }

    // --- The owner's side ----------------------------------------------------------

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.feed(commands);
    }

    /// A finger held on the words of the page.
    fn hold_text(&mut self, name: &str, hit: kobo_sdk::TextHit) {
        let commands = self.runner.text_hold(action_id(name), hit);
        self.feed(commands);
    }

    fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.feed(commands);
    }

    /// The runtime answers the field it was asked to keep a secret from.
    fn secret_answered(&mut self, outcome: kobo_sdk::TextOutcome) {
        let commands = self.runner.answer_text(outcome);
        self.feed(commands);
    }

    fn type_text(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.feed(commands);
    }

    // --- The server's side -----------------------------------------------------------

    fn find(&self, part: &str) -> Option<usize> {
        self.tasks.iter().position(|(_, work)| match work {
            Task::Fetch { url, .. } | Task::Post { url, .. } => url.contains(part),
            _ => false,
        })
    }

    fn asked(&self, part: &str) -> bool {
        self.find(part).is_some()
    }

    fn task(&self, part: &str) -> &Task {
        match self.find(part) {
            Some(at) => &self.tasks[at].1,
            None => panic!("no request for {part}; open: {:?}", self.urls()),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.tasks
            .iter()
            .map(|(_, work)| match work {
                Task::Fetch { url, .. } | Task::Post { url, .. } => url.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn answer(&mut self, part: &str, outcome: TaskOutcome) {
        let Some(at) = self.find(part) else {
            panic!("no request for {part}; open: {:?}", self.urls());
        };
        let (id, _) = self.tasks.remove(at);
        let commands = self.runner.task_outcome(id, outcome);
        self.feed(commands);
    }

    fn reply(&mut self, part: &str, body: &str) {
        self.answer(part, TaskOutcome::Completed(body.as_bytes().to_vec()));
    }

    fn fail(&mut self, part: &str, error: TaskError) {
        self.answer(part, TaskOutcome::Failed(error));
    }

    /// Finishes the oldest nap, which is how a poll interval or a retry delay passes.
    fn nap(&mut self) {
        let at = self
            .tasks
            .iter()
            .position(|(_, work)| matches!(work, Task::Sleep { .. }))
            .expect("a nap is waiting");
        let (id, _) = self.tasks.remove(at);
        let commands = self
            .runner
            .task_outcome(id, TaskOutcome::Completed(Vec::new()));
        self.feed(commands);
    }

    // --- What is on screen -----------------------------------------------------------

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen was drawn")
    }

    fn shows(&self, text: &str) -> bool {
        format!("{:?}", self.screen()).contains(text)
    }

    #[track_caller]
    fn must_show(&self, text: &str) {
        assert!(self.shows(text), "wanted {text:?} on {:?}", self.screen());
    }

    fn code(&self) -> Option<(String, String)> {
        self.screen().nodes.iter().find_map(|node| match node {
            Node::Code {
                payload, caption, ..
            } => Some((payload.clone(), caption.clone())),
            _ => None,
        })
    }

    /// The screen has no layout error and no warning. A menu open over a list
    /// is allowed the fifth ink the panel's own popover and bar spend between them.
    #[track_caller]
    fn fits(&self, what: &str) {
        let diagnostics = self
            .screen()
            .diagnostics(&self.metrics, &kobo_sdk::Chrome::measuring(true));
        let menu = self.screen().overlay.is_some();
        let issues: Vec<_> = diagnostics
            .issues
            .iter()
            .filter(|issue| {
                !(menu && matches!(issue.kind, kobo_ui::LayoutIssueKind::ToneBudget { .. }))
            })
            .collect();
        assert!(
            issues.is_empty(),
            "{what} at {:?}: {issues:?}",
            self.metrics.text_scale,
        );
    }
}

fn url_of(task: &Task) -> &str {
    match task {
        Task::Fetch { url, .. } | Task::Post { url, .. } => url,
        other => panic!("not a request: {other:?}"),
    }
}

fn body_of(task: &Task) -> &str {
    match task {
        Task::Post { body, .. } => body,
        other => panic!("not a post: {other:?}"),
    }
}

fn credential_of(task: &Task) -> Option<&Credential> {
    match task {
        Task::Fetch { credential, .. } | Task::Post { credential, .. } => credential.as_ref(),
        other => panic!("not a request: {other:?}"),
    }
}

#[track_caller]
fn assert_bearer(task: &Task) {
    assert_eq!(
        credential_of(task),
        Some(&Credential::bearer("grimmory")),
        "{task:?}"
    );
}

// --- What the server says ----------------------------------------------------------

const CODE: &str = r#"{"deviceCode":"x3k9Qm2vT8nLp0aZx3k9Qm2vT8nLp0aZ","userCode":"ABCD-EFGH",
    "expiresIn":600,"interval":3}"#;
const APPROVED: &str =
    r#"{"status":"approved","accessToken":"eyJhbGciOiJIUzI1NiJ9.payload.signature"}"#;
const ME: &str = r#"{"username":"reader","name":"Ann Reader"}"#;
const LIBRARIES: &str = r#"[{"id":1,"name":"Fiction"},{"id":2,"name":"Comics"}]"#;
const SHELVES: &str =
    r#"[{"id":5,"name":"To read","bookCount":2},{"id":6,"name":"Favourites","bookCount":1}]"#;

fn book_json(id: u64, title: &str, kind: &str, status: &str) -> String {
    format!(
        r#"{{"id":{id},"metadata":{{"title":"{title}","authors":["Ann Author"],
        "seriesName":"Saga","seriesNumber":2,
        "description":"<p>A long walk by a river, and what it taught.</p>"}},
        "primaryFile":{{"id":{file},"bookType":"{kind}","fileSizeKb":10}},
        "readStatus":"{status}"}}"#,
        file = id * 10
    )
}

fn page_json(first: u64, count: u64, number: u32, pages: u32) -> String {
    let books: Vec<String> = (first..first + count)
        .map(|id| book_json(id, &format!("Book number {id}"), "EPUB", "UNREAD"))
        .collect();
    format!(
        r#"{{"content":[{}],"page":{{"number":{number},"size":20,"totalElements":{},"totalPages":{pages}}}}}"#,
        books.join(","),
        count * u64::from(pages)
    )
}

/// A reader that is signed in, with the first page of the library shown.
fn library() -> Sim {
    let mut sim = Sim::plain().with_server().with_token().start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 2));
    sim.tap("tab-library");
    sim
}

/// The library with book 1 opened and its details answered.
fn book_open(kind: &str) -> Sim {
    let mut sim = Sim::plain().with_server().with_token().start();
    let page = format!(
        r#"{{"content":[{}],"page":{{"number":0,"size":20,"totalElements":1,"totalPages":1}}}}"#,
        book_json(1, "A Walk by the River", kind, "UNREAD")
    );
    sim.reply("/books/page", &page);
    sim.tap("book-1");
    sim.reply(
        "/books/1?withDescription=true",
        &book_json(1, "A Walk by the River", kind, "UNREAD"),
    );
    sim
}

// --- Signing in ------------------------------------------------------------------------

#[test]
fn a_first_run_asks_for_the_server_and_then_for_a_code() {
    let mut sim = Sim::plain().start();
    assert_eq!(sim.fields.len(), 1, "the address field opens");
    assert_eq!(sim.fields[0].0, "https://");
    sim.type_text("http://books.example.com");
    assert_eq!(sim.fields.len(), 2, "a bad address comes back to be mended");
    assert!(sim.fields[1].1.contains("https://"));
    assert!(sim.tasks.is_empty());
    sim.type_text("books.example.com");
    assert_eq!(
        sim.store.get(SERVER).map(Vec::as_slice),
        Some(HOST.as_bytes())
    );
    let ask = sim.task("/api/v1/auth/device/code");
    assert_eq!(url_of(ask), format!("{HOST}/api/v1/auth/device/code"));
    assert_eq!(body_of(ask), r#"{"clientName":"Kobo"}"#);
    assert_eq!(credential_of(ask), None, "nothing to sign with yet");
}

#[test]
fn a_qr_code_signs_in_and_the_token_goes_to_the_runtime_only() {
    let mut sim = Sim::plain().with_server().start();
    sim.reply("/auth/device/code", CODE);
    let (payload, caption) = sim.code().expect("the screen carries a QR code");
    assert_eq!(payload, format!("{HOST}/device?code=ABCD-EFGH"));
    assert!(caption.len() > 5);
    sim.must_show("ABCD-EFGH");
    // The first poll comes after the interval, and it says no.
    assert!(!sim.asked("/auth/device/token"));
    sim.nap();
    let poll = sim.task("/auth/device/token");
    assert_eq!(
        body_of(poll),
        r#"{"deviceCode":"x3k9Qm2vT8nLp0aZx3k9Qm2vT8nLp0aZ"}"#
    );
    assert_eq!(credential_of(poll), None);
    sim.reply("/auth/device/token", r#"{"status":"pending"}"#);
    sim.nap();
    sim.reply("/auth/device/token", APPROVED);
    assert_eq!(
        sim.handed,
        [("grimmory".to_owned(), HOST.to_owned())],
        "the token is bound to the typed server"
    );
    assert_eq!(sim.token.as_deref(), Some(TOKEN));
    assert!(!sim.shows(TOKEN), "the token is never drawn");
    // Signed in: the library is asked for, with the credential by name.
    for part in [
        "/api/v1/users/me",
        "/api/v1/libraries",
        "/api/v1/books/page",
    ] {
        assert_bearer(sim.task(part));
    }
    let page = sim.task("/books/page");
    assert!(url_of(page).contains("sort=-addedOn"), "newest first");
    assert!(url_of(page).contains("page=0"));
    assert!(
        !sim.store.contains_key(SESSION),
        "no sign-out is remembered"
    );
}

#[test]
fn a_declined_or_expired_code_offers_a_new_one() {
    for (status, words) in [("denied", "declined"), ("expired", "expired")] {
        let mut sim = Sim::plain().with_server().start();
        sim.reply("/auth/device/code", CODE);
        sim.nap();
        sim.reply("/auth/device/token", &format!(r#"{{"status":"{status}"}}"#));
        sim.must_show(words);
        assert!(sim.code().is_none());
        sim.tap("sign-in");
        assert!(sim.asked("/auth/device/code"), "a new code is asked for");
    }
}

#[test]
fn a_refused_token_returns_to_the_qr_code() {
    let mut sim = Sim::plain().with_server().with_token().start();
    sim.fail("/users/me", TaskError::Unauthorized);
    assert!(sim.asked("/auth/device/code"));
    assert_eq!(sim.store.get(SESSION).map(Vec::as_slice), Some(&b"out"[..]));
    sim.must_show("no longer accepts");
    sim.reply("/auth/device/code", CODE);
    assert!(sim.code().is_some());
}

#[test]
fn signing_out_keeps_the_downloads_and_replaces_the_token() {
    let mut sim = library();
    sim.tap("tab-account");
    sim.tap("sign-out");
    sim.must_show("Sign out?");
    sim.tap("confirm-yes");
    assert_eq!(sim.token.as_deref(), Some(SIGNED_OUT));
    sim.must_show("signed out");
    assert_eq!(sim.store.get(SESSION).map(Vec::as_slice), Some(&b"out"[..]));
    // A restart does not sign back in on the replaced token.
    let sim = sim.restarted().start();
    assert!(sim.asked("/auth/device/code"));
}

// --- Signing in with a password --------------------------------------------------------

/// The code is on screen and the owner chooses the password instead.
fn password_prompt() -> Sim {
    let mut sim = Sim::plain().with_server().start();
    sim.reply("/auth/device/code", CODE);
    sim.must_show("Sign in with password");
    assert!(
        sim.code().is_some(),
        "the QR code is still the first way in"
    );
    sim.tap("password");
    sim
}

/// Types the username, then lets the runtime keep a password.
fn password_typed(sim: &mut Sim) {
    sim.tap("login-go");
    sim.type_text("ann");
    sim.secret_answered(kobo_sdk::TextOutcome::Saved);
}

#[test]
fn a_password_signs_in_without_the_app_ever_holding_it() {
    let mut sim = password_prompt();
    sim.must_show("Username");
    sim.must_show("Password");
    sim.must_show("Address");
    assert!(sim.code().is_none());
    assert!(
        !sim.tasks
            .iter()
            .any(|(_, work)| matches!(work, Task::Sleep { .. })),
        "the QR poll stopped"
    );
    sim.tap("login-go");
    assert_eq!(sim.fields.len(), 1, "the username field opens");
    sim.type_text("ann");
    // The password is typed on the runtime's masked keyboard, which keeps it.
    assert_eq!(
        sim.secrets,
        [kobo_sdk::SecretTarget {
            name: "grimmory-login".into(),
            server: Some(HOST.into()),
            username: Some("ann".into()),
        }]
    );
    sim.secret_answered(kobo_sdk::TextOutcome::Saved);
    let login = sim.task("/auth/device/login");
    assert_eq!(url_of(login), format!("{HOST}/api/v1/auth/device/login"));
    assert_eq!(body_of(login), r#"{"clientName":"Kobo"}"#);
    assert_eq!(
        credential_of(login),
        Some(&Credential::basic("grimmory-login"))
    );
    sim.must_show("Signing in");
    sim.reply("/auth/device/login", APPROVED);
    assert_eq!(sim.token.as_deref(), Some(TOKEN));
    assert!(
        sim.handed
            .contains(&("grimmory".to_owned(), HOST.to_owned())),
        "the token is bound to the typed server"
    );
    // The password the runtime kept is replaced by one that opens nothing.
    assert!(sim
        .handed
        .contains(&("grimmory-login".to_owned(), HOST.to_owned())));
    assert_bearer(sim.task("/api/v1/libraries"));
    assert!(!sim.shows(TOKEN));
}

#[test]
fn a_password_never_reaches_a_screen_a_store_write_or_a_request() {
    const PASSWORD: &str = "hunter2-correct-horse";
    let mut sim = password_prompt();
    sim.tap("login-go");
    sim.type_text("ann");
    // Were the runtime ever to hand a typed password back, the app ignores it.
    sim.secret_answered(kobo_sdk::TextOutcome::Typed(PASSWORD.into()));
    assert!(!sim.asked("/auth/device/login"));
    for text in [
        format!("{:?}", sim.screen()),
        format!("{:?}", sim.store),
        format!("{:?}", sim.urls()),
    ] {
        assert!(!text.contains(PASSWORD));
    }
    password_typed_again(&mut sim);
    let login = sim.task("/auth/device/login");
    assert!(!format!("{login:?}").contains(PASSWORD));
    sim.fail("/auth/device/login", TaskError::Unauthorized);
    for text in [
        format!("{:?}", sim.screen()),
        format!("{:?}", sim.store),
        format!("{:?}", sim.urls()),
    ] {
        assert!(!text.contains(PASSWORD));
    }
}

fn password_typed_again(sim: &mut Sim) {
    sim.tap("login-go");
    sim.secret_answered(kobo_sdk::TextOutcome::Saved);
}

#[test]
fn a_wrong_password_says_so_beside_the_fields_and_tries_again() {
    let mut sim = password_prompt();
    password_typed(&mut sim);
    sim.fail("/auth/device/login", TaskError::Unauthorized);
    sim.must_show("Wrong username or password");
    sim.must_show("ann");
    assert!(
        !sim.asked("/auth/device/code"),
        "not sent back to a dead end"
    );
    assert!(sim.code().is_none());
    assert_eq!(sim.token, None);
    assert!(
        sim.handed
            .contains(&("grimmory-login".to_owned(), HOST.to_owned())),
        "the wrong password is not left on the reader"
    );
    // Try again: the username stays, so only the password is asked for.
    sim.tap("login-go");
    assert_eq!(sim.secrets.len(), 2);
    sim.secret_answered(kobo_sdk::TextOutcome::Saved);
    sim.reply("/auth/device/login", APPROVED);
    assert_eq!(sim.token.as_deref(), Some(TOKEN));
}

#[test]
fn the_fields_can_be_left_for_the_qr_code() {
    let mut sim = password_prompt();
    sim.tap("qr");
    sim.reply("/auth/device/code", CODE);
    assert!(sim.code().is_some());
}

#[test]
fn back_from_the_keyboard_is_the_fields_and_back_again_is_the_code() {
    let mut sim = password_prompt();
    sim.tap("login-go");
    sim.back();
    sim.must_show("Password");
    assert!(sim.code().is_none());
    sim.back();
    sim.reply("/auth/device/code", CODE);
    assert!(sim.code().is_some());
}

#[test]
fn a_login_that_is_waiting_can_be_cancelled() {
    let mut sim = password_prompt();
    password_typed(&mut sim);
    sim.tap("cancel");
    assert!(sim.runner.app().tasks.is_empty());
    sim.must_show("Sign in");
    assert!(
        sim.handed
            .contains(&("grimmory-login".to_owned(), HOST.to_owned())),
        "the password is not left on the reader"
    );
    sim.tap("qr");
    assert!(sim.asked("/auth/device/code"));
}

#[test]
fn a_cancelled_keyboard_returns_to_the_fields() {
    let mut sim = password_prompt();
    sim.tap("login-go");
    let commands = sim.runner.cancel_text();
    sim.feed(commands);
    sim.must_show("Username");
    assert!(sim.code().is_none());
}

#[test]
fn a_refused_login_offers_both_ways_in_again() {
    let mut sim = Sim::plain().with_server().with_token().start();
    sim.fail("/users/me", TaskError::Unauthorized);
    sim.reply("/auth/device/code", CODE);
    assert!(sim.code().is_some());
    sim.must_show("Sign in with password");
    sim.tap("password");
    sim.must_show("Username");
}

#[test]
fn an_address_given_by_number_is_met_with_a_hint_about_the_hostname() {
    let mut sim = Sim::plain().start();
    sim.type_text("https://192.168.86.100:8443");
    assert_eq!(sim.fields.len(), 2, "the field comes back to be mended");
    assert!(sim.fields[1].1.contains("hostname"), "{:?}", sim.fields[1]);
    assert!(!sim.store.contains_key(SERVER));
    sim.type_text("books.example.com");
    assert!(sim.asked("/auth/device/code"));
}

// --- The library -------------------------------------------------------------------------

#[test]
fn the_library_lists_newest_first_a_page_at_a_time() {
    let mut sim = library();
    sim.must_show("Book number 1");
    // Nobody taps for more: the next page is asked for as the list is paged.
    assert!(!sim.shows("Load more"));
    sim.tap("next");
    let next = sim.task("page=1");
    assert_bearer(next);
    assert!(url_of(next).contains("size=20"));
    sim.reply("page=1", &page_json(21, 20, 1, 2));
    sim.tap("next");
    sim.tap("next");
    sim.tap("tab-library");
    assert!(sim
        .screen()
        .nodes
        .iter()
        .any(|node| matches!(node, Node::Rows { .. })));
}

#[test]
fn books_can_be_a_grid_of_covers_with_a_card_for_each_and_it_is_remembered() {
    let mut sim = library();
    sim.tap("bar-menu");
    sim.must_show("Choose a library");
    sim.must_show("Show as a grid");
    sim.tap("view");
    assert!(
        !sim.shows("Choose a library"),
        "the menu closes on a choice"
    );
    let grid = sim.screen().nodes.iter().find_map(|node| match node {
        Node::TileGrid { tiles, .. } => Some(tiles.clone()),
        _ => None,
    });
    let tiles = grid.expect("the books are tiles");
    assert!(!tiles.is_empty());
    assert!(
        tiles.iter().all(|tile| tile.picture.is_some()),
        "a book without a cover yet still has its card"
    );
    assert_eq!(sim.store.get(settings::KEY).map(|v| v[2]), Some(b'1'));
    sim.tap("bar-menu");
    assert!(sim.shows("Show as a list"));
    sim.tap("view");
    assert!(sim
        .screen()
        .nodes
        .iter()
        .any(|node| matches!(node, Node::Rows { .. })));
}

#[test]
fn the_library_is_drawn_from_the_last_visit_while_the_fresh_page_is_on_its_way() {
    let mut sim = library().restarted().start();
    sim.tap("tab-library");
    // Nothing has been answered, and the books are already there.
    assert!(
        sim.asked("/books/page"),
        "the fresh page is still asked for"
    );
    sim.must_show("Book number 1");
    sim.reply("/books/page", &page_json(30, 20, 0, 2));
    sim.must_show("Book number 30");
    assert!(!sim.shows("Book number 1\""));
}

#[test]
fn a_page_that_failed_to_come_is_not_retried_in_a_loop_and_can_be_asked_for() {
    let mut sim = library();
    sim.tap("next");
    sim.fail("page=1", TaskError::NotFound);
    assert!(!sim.asked("page=1"), "no automatic retry");
    sim.tap("more");
    assert!(sim.asked("page=1"));
}

#[test]
fn a_search_asks_the_server_and_can_be_cleared() {
    let mut sim = library();
    sim.tap("search");
    assert_eq!(sim.fields.len(), 1, "the search field opens");
    sim.type_text("river & lake");
    let query = sim.task("query=");
    assert!(
        url_of(query).contains("query=river%20%26%20lake"),
        "{}",
        url_of(query)
    );
    sim.reply("query=", &page_json(40, 1, 0, 1));
    sim.must_show("river & lake");
    sim.tap("clear-search");
    assert!(!url_of(sim.task("/books/page")).contains("query="));
}

#[test]
fn a_library_can_be_picked_from_the_libraries() {
    let mut sim = library();
    sim.tap("libraries");
    sim.must_show("Comics");
    sim.tap("lib-2");
    assert!(url_of(sim.task("/books/page")).contains("facet=library:2"));
    sim.reply("/books/page", &page_json(70, 2, 0, 1));
    sim.must_show("Comics");
}

#[test]
fn shelves_list_and_open() {
    let mut sim = library();
    sim.tap("tab-shelves");
    sim.reply("/api/v1/shelves", SHELVES);
    sim.must_show("To read");
    sim.tap("shelf-5");
    sim.reply(
        "/shelves/5/books",
        &format!(
            "[{},{}]",
            book_json(31, "On the shelf", "EPUB", "READING"),
            book_json(32, "Also here", "EPUB", "READ")
        ),
    );
    sim.must_show("On the shelf");
    sim.back();
    sim.must_show("To read");
}

// --- One book --------------------------------------------------------------------------------

#[test]
fn a_book_shows_its_facts_and_can_be_marked_read() {
    let mut sim = book_open("EPUB");
    sim.must_show("A Walk by the River");
    sim.must_show("Saga #2");
    sim.must_show("long walk by a river");
    sim.tap("status");
    sim.tap("st-read");
    let change = sim.task("/books/status");
    assert_bearer(change);
    assert_eq!(body_of(change), r#"{"bookIds":[1],"status":"READ"}"#);
    sim.reply("/books/status", "");
    sim.must_show("Marked as read");
    assert_eq!(sim.runner.app().pending.len(), 0, "the server was told");
}

#[test]
fn resetting_progress_asks_first() {
    let mut sim = book_open("EPUB");
    sim.tap("status");
    sim.tap("reset");
    sim.must_show("Reset progress?");
    sim.tap("confirm-no");
    assert!(!sim.asked("/books/reset-progress"));
    sim.tap("status");
    sim.tap("reset");
    sim.tap("confirm-yes");
    let reset = sim.task("/books/reset-progress");
    assert!(url_of(reset).ends_with("/books/reset-progress?type=BOOKLORE"));
    assert_eq!(body_of(reset), "[1]");
}

#[test]
fn a_book_that_is_not_an_epub_says_so_and_offers_no_reading() {
    let sim = book_open("PDF");
    sim.must_show("EPUB");
    assert!(!sim.shows("Read now"));
    assert!(!sim.shows("Download for offline"));
}

// --- Reading and keeping ---------------------------------------------------------------------

/// Downloads book 1 (the sample EPUB) to the shelf.
fn kept() -> Sim {
    let mut sim = book_open("EPUB");
    sim.tap("download");
    let content = sim.task("/books/1/content");
    assert_bearer(content);
    assert!(url_of(content).ends_with("/books/1/content?bookType=EPUB"));
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.must_show("saved for reading without Wi-Fi");
    assert_eq!(sim.shelf.len(), 1, "the file is on the shelf");
    assert!(sim.store.contains_key(books::KEY));
    sim
}

#[test]
fn a_book_is_read_from_the_download_even_with_no_network() {
    let sim = kept().restarted().with_token().start();
    // Nothing the app asks for is ever answered: the reader is offline.
    let mut sim = sim;
    sim.tap("tab-downloaded");
    sim.must_show("A Walk by the River");
    sim.tap("dl-1");
    assert!(
        sim.runner.app().offline.is_open(),
        "the book opened from the shelf"
    );
    sim.must_show("A Walk by the River");
    sim.tap("reader-forward");
    sim.tap("reader-forward");
    assert!(sim.runner.app().offline.is_open());
}

#[test]
fn the_downloaded_books_can_be_a_grid_of_covers_that_open_the_books_page() {
    let mut sim = kept().restarted().with_token().start();
    sim.tap("tab-downloaded");
    assert!(grids_of(&sim).is_empty(), "a list first");
    sim.tap("view");
    let tiles = tiles_of(&sim);
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].label, "A Walk by the River");
    assert_eq!(tiles[0].state, kobo_sdk::TileState::Offline);
    sim.fits("Downloaded");
    // The cover opens the book's page, where it is read or removed.
    sim.tap("book-1");
    sim.must_show("Remove from this Kobo");
    // And back is the grid again; the choice is the library's too.
    sim.back();
    assert_eq!(tiles_of(&sim).len(), 1);
    assert!(sim.runner.app().settings.grid);
}

#[test]
fn a_book_can_be_read_without_keeping_it() {
    let mut sim = book_open("EPUB");
    sim.tap("read");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    assert!(sim.runner.app().offline.is_open());
    assert!(sim.shelf.is_empty(), "nothing was written to the shelf");
}

#[test]
fn a_downloaded_book_can_be_removed() {
    let mut sim = kept();
    sim.back();
    sim.tap("tab-downloaded");
    sim.tap("menu-1");
    sim.tap("remove");
    sim.must_show("Remove this book?");
    sim.tap("confirm-yes");
    assert!(sim.shelf.is_empty());
    sim.must_show("Nothing downloaded");
}

#[test]
fn reading_progress_waits_in_a_queue_until_the_server_can_be_told() {
    let mut sim = kept().restarted().with_token().start();
    sim.tap("tab-downloaded");
    sim.tap("dl-1");
    for _ in 0..4 {
        sim.tap("reader-forward");
    }
    // Closing the book says where the reader got to; the network is down.
    sim.tap("reader-close");
    assert!(!sim.runner.app().offline.is_open());
    let send = sim.task("/books/progress");
    assert_bearer(send);
    let first = body_of(send).to_owned();
    assert!(
        first.starts_with(r#"{"bookId":1,"fileProgress":{"bookFileId":10,"progressPercent":"#),
        "{first}"
    );
    assert!(!first.contains(r#""progressPercent":0.0"#), "{first}");
    sim.fail("/books/progress", TaskError::Offline);
    sim.nap();
    sim.fail("/books/progress", TaskError::Offline);
    let waiting = sim.runner.app().pending.len();
    assert!(waiting >= 1, "the places reached are kept");
    assert!(sim.store.contains_key(pending::KEY));
    // Later, on a working network, every one goes out, in order, and no more.
    let mut sim = sim.restarted().start();
    let mut count = 0;
    while sim.asked("/books/progress") {
        if count == 0 {
            assert_eq!(body_of(sim.task("/books/progress")), first);
        }
        count += 1;
        sim.reply("/books/progress", "");
    }
    assert_eq!(count, waiting);
    assert_eq!(sim.runner.app().pending.len(), 0);
}

#[test]
fn a_full_queue_leaves_the_book_as_it_was() {
    let mut sim = Sim::plain().with_server().with_token();
    let mut queued = String::from("grimmory-changes-v1\n");
    for book in 1000..1300 {
        queued.push_str(&format!("p\t{book}\t{}\t500\n", book * 10));
    }
    sim.store
        .insert(crate::pending::KEY.into(), queued.into_bytes());
    let mut sim = sim.start();
    let page = format!(
        r#"{{"content":[{}],"page":{{"number":0,"size":20,"totalElements":1,"totalPages":1}}}}"#,
        book_json(1, "A Walk by the River", "EPUB", "READING")
    );
    sim.reply("/books/page", &page);
    sim.tap("book-1");
    sim.reply(
        "/books/1?withDescription=true",
        &book_json(1, "A Walk by the River", "EPUB", "READING"),
    );
    let reading = || Some(model::Status::Reading);
    sim.tap("reset");
    sim.tap("confirm-yes");
    sim.must_show("cannot hold more unsent changes");
    assert!(!sim.shows("Progress reset"));
    let status = |sim: &Sim| sim.runner.app().book.as_ref().map(|book| book.status);
    assert_eq!(status(&sim), reading(), "the reset was refused");
    sim.tap("status");
    sim.tap("st-read");
    sim.must_show("cannot hold more unsent changes");
    assert_eq!(status(&sim), reading(), "so was the new status");
    assert_eq!(sim.runner.app().pending.len(), 300);
}

#[test]
fn a_status_change_made_offline_survives_a_restart() {
    let mut sim = book_open("EPUB");
    sim.tap("status");
    sim.tap("st-reading");
    sim.fail("/books/status", TaskError::Offline);
    sim.nap();
    sim.fail("/books/status", TaskError::Offline);
    assert_eq!(sim.runner.app().pending.len(), 1);
    let mut sim = sim.restarted().start();
    assert_eq!(
        body_of(sim.task("/books/status")),
        r#"{"bookIds":[1],"status":"READING"}"#
    );
    sim.reply("/books/status", "");
    assert_eq!(sim.runner.app().pending.len(), 0);
}

// --- The screens fit -----------------------------------------------------------------------------

fn every_screen_fits(metrics: DisplayMetrics, colour: bool) {
    let mut sim = Sim::new(metrics, colour).with_server().with_token().start();
    sim.fits("the library while it loads");
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 2));
    sim.fits("home");
    sim.tap("tab-library");
    sim.fits("the library");
    sim.tap("bar-menu");
    sim.tap("select");
    sim.fits("the library in select mode");
    sim.tap("book-1");
    sim.fits("the library with a book ticked");
    sim.tap("view");
    sim.fits("the library grid with a book ticked");
    sim.tap("view");
    sim.tap("select-done");
    sim.tap("next");
    sim.fits("the library, a later page");
    sim.tap("tab-shelves");
    sim.fits("the shelves while they load");
    sim.reply("/api/v1/shelves", SHELVES);
    sim.fits("the shelves");
    sim.tap("shelf-5");
    sim.fits("a shelf while it loads");
    sim.reply(
        "/shelves/5/books",
        &format!(
            "[{}]",
            book_json(
                31,
                "A title that is long enough to need more than one line on a small panel",
                "EPUB",
                "READING"
            )
        ),
    );
    sim.fits("a shelf");
    sim.back();
    sim.tap("tab-account");
    sim.fits("the account");
    sim.tap("sign-out");
    sim.fits("the sign-out question");
    sim.tap("confirm-no");
    sim.tap("tab-downloaded");
    sim.fits("nothing downloaded");
    sim.tap("tab-library");
    sim.tap("book-1");
    sim.fits("a book while its details load");
    sim.reply(
        "/books/1?withDescription=true",
        &book_json(1, "A Walk by the River", "EPUB", "READING"),
    );
    sim.fits("a book");
    sim.tap("status");
    sim.fits("a book with its status menu");
    sim.back();
    sim.tap("download");
    sim.fits("a book downloading");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.fits("a book that was kept");
    sim.back();
    sim.tap("tab-downloaded");
    sim.fits("the downloaded books");
    sim.tap("menu-1");
    sim.fits("the downloaded books with a row menu");
    sim.back();
    sim.tap("tab-library");
    sim.tap("book-2");
    sim.reply(
        "/books/2?withDescription=true",
        &book_json(2, "A Scan of a Magazine", "PDF", "UNREAD"),
    );
    sim.fits("a book of a kind this reader cannot open");
    sim.back();
    sim.tap("libraries");
    sim.fits("the libraries");
}

fn signed_out_screens_fit(metrics: DisplayMetrics, colour: bool) {
    let mut sim = Sim::new(metrics, colour).with_server().start();
    sim.fits("the first code request");
    sim.reply("/auth/device/code", CODE);
    sim.fits("the QR code");
    sim.tap("password");
    sim.fits("the username and password");
    sim.tap("login-go");
    sim.fits("the username field");
    sim.type_text("ann");
    sim.fits("the password field");
    sim.secret_answered(kobo_sdk::TextOutcome::Saved);
    sim.fits("signing in");
    sim.fail("/auth/device/login", TaskError::Unauthorized);
    sim.fits("a wrong password");
    sim.tap("qr");
    sim.reply("/auth/device/code", CODE);
    sim.nap();
    sim.reply("/auth/device/token", r#"{"status":"expired"}"#);
    sim.fits("an expired code");
    sim.tap("server");
    sim.fits("the server address");
    // The field is answered, as the runtime's state is shared by what runs after.
    let commands = sim.runner.cancel_text();
    sim.feed(commands);
}

/// The signed-out screens with downloaded books, which add a fourth button.
fn signed_out_with_downloads_fits(metrics: DisplayMetrics, colour: bool) {
    let mut sim = Sim::new(metrics, colour).with_server().with_token().start();
    let page = format!(
        r#"{{"content":[{}],"page":{{"number":0,"size":20,"totalElements":1,"totalPages":1}}}}"#,
        book_json(1, "A Walk by the River", "EPUB", "UNREAD")
    );
    sim.reply("/books/page", &page);
    sim.tap("book-1");
    sim.tap("download");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    let mut sim = sim.restarted();
    sim.token = None;
    let mut sim = sim.start();
    sim.reply("/auth/device/code", CODE);
    sim.fits("the QR code with downloads");
    sim.nap();
    sim.reply("/auth/device/token", r#"{"status":"denied"}"#);
    sim.fits("a declined code with downloads");
    sim.tap("guest");
    sim.fits("the downloaded books while signed out");
}

#[test]
fn every_screen_fits_a_clara_bw_at_every_text_size() {
    for text_scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale,
            ..kobo_sdk::CLARA_BW_METRICS
        };
        every_screen_fits(metrics, false);
        signed_out_screens_fit(metrics, false);
        signed_out_with_downloads_fits(metrics, false);
    }
}

#[test]
fn every_screen_fits_a_colour_panel_at_every_text_size() {
    for text_scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale,
            ..LIBRA_COLOUR
        };
        every_screen_fits(metrics, true);
        signed_out_screens_fit(metrics, true);
        signed_out_with_downloads_fits(metrics, true);
    }
}

// --- Comics, which are read and kept in parts ---------------------------------

const GARDEN: &[u8] = include_bytes!("../../panels/assets/a-small-garden.cbz");

/// The server's cut of an eight-page comic into two parts of four.
fn cut() -> String {
    r#"{"quality":"balanced","pageCount":8,"pagesPerPart":4,"partCount":2,"rightToLeft":false}"#
        .to_owned()
}

#[test]
fn a_comic_is_read_part_by_part_from_the_server() {
    let mut sim = book_open("CBX");
    sim.tap("read");
    let ask = sim.task("/cbx/1/comic?quality=balanced");
    assert_bearer(ask);
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    let part = sim.task("/cbx/1/comic/parts/0?quality=balanced");
    assert_bearer(part);
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert!(sim.runner.app().offline.is_open());
    assert!(sim.shelf.is_empty(), "nothing was written to the shelf");
    assert_eq!(sim.runner.app().offline.comics.place(), Some((0, 8)));
    for _ in 0..3 {
        sim.tap("comic-next");
    }
    assert_eq!(sim.runner.app().offline.comics.place(), Some((3, 8)));
    // Past the end of the part, the next one is fetched.
    sim.tap("comic-next");
    assert!(sim.asked("/cbx/1/comic/parts/1?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/1?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert_eq!(sim.runner.app().offline.comics.place(), Some((4, 8)));
    // The menu numbers the page in the whole comic, not in the part.
    sim.tap("comic-controls");
    sim.must_show("Page 5 of 8");
    sim.tap("comic-read");
    // And back before the start of it, the one before lands on its last page.
    sim.tap("comic-previous");
    assert!(sim.asked("/cbx/1/comic/parts/0?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert_eq!(sim.runner.app().offline.comics.place(), Some((3, 8)));
}

#[test]
fn any_page_of_a_comic_in_parts_can_be_gone_to_and_browsed() {
    let mut sim = book_open("CBX");
    sim.tap("read");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    // Go to page offers the whole comic and opens the part that holds it.
    sim.tap("comic-controls");
    sim.tap("comic-jump");
    sim.must_show("Enter a page from 1 to 8");
    sim.tap("comic-digit-6");
    sim.tap("comic-go");
    assert!(sim.asked("/cbx/1/comic/parts/1?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/1?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert_eq!(sim.runner.app().offline.comics.place(), Some((5, 8)));
    // A page past the end is still refused.
    sim.tap("comic-controls");
    sim.tap("comic-jump");
    sim.tap("comic-digit-9");
    sim.tap("comic-go");
    sim.must_show("Choose a page from 1 to 8.");
    sim.back();
    // All pages are numbered in the whole comic, and Previous at the start
    // of this part goes to the one before it.
    sim.tap("comic-controls");
    sim.tap("comic-pages");
    sim.must_show("Page 5");
    sim.tap("comic-thumbs-previous");
    assert!(sim.asked("/cbx/1/comic/parts/0?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert_eq!(sim.runner.app().offline.comics.place(), Some((3, 8)));
}

#[test]
fn reading_right_to_left_is_kept_and_the_next_comic_opens_that_way() {
    let mut sim = book_open("CBX");
    let open = |sim: &mut Sim| {
        sim.tap("read");
        sim.reply("/cbx/1/comic?quality=balanced", &cut());
        sim.answer(
            "/cbx/1/comic/parts/0?quality=balanced",
            TaskOutcome::Completed(GARDEN.to_vec()),
        );
        assert!(sim.runner.app().offline.is_open());
    };
    open(&mut sim);
    assert_eq!(sim.runner.app().offline.comics.right_to_left(), Some(false));
    for tap in ["comic-controls", "comic-tab-1", "comic-rtl"] {
        sim.tap(tap);
    }
    let kept = kobo_comic::profile::Profiles::decode(
        sim.store
            .get(crate::comic::PROFILES_KEY)
            .expect("the profile was kept"),
    );
    assert!(kept.look().right_to_left);
    sim.tap("comic-close");
    assert!(!sim.runner.app().offline.is_open());
    open(&mut sim);
    assert_eq!(
        sim.runner.app().offline.comics.right_to_left(),
        Some(true),
        "the next comic opens the way the last was read"
    );
    // Another profile reads another way, and choosing it is kept too.
    for tap in ["comic-controls", "comic-tab-2", "comic-profile-0"] {
        sim.tap(tap);
    }
    sim.tap("comic-profile-1");
    assert_eq!(sim.runner.app().offline.comics.right_to_left(), Some(true));
    sim.tap("comic-profile-2");
    assert_eq!(sim.runner.app().offline.comics.right_to_left(), Some(false));
    let kept = kobo_comic::profile::Profiles::decode(
        sim.store.get(crate::comic::PROFILES_KEY).expect("kept"),
    );
    assert_eq!(kept.active, 2);
}

#[test]
fn the_next_part_loads_while_the_last_pages_are_read_and_opens_at_once() {
    let mut sim = book_open("CBX");
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.tap("read");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    // Nothing is fetched ahead until the reader has been still a moment.
    assert!(!sim.asked("/cbx/1/comic/parts/1?quality=balanced"));
    sim.nap();
    // Four pages to a part, so the end is already near.
    assert!(sim.asked("/cbx/1/comic/parts/1?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/1?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    for _ in 0..3 {
        sim.tap("comic-next");
    }
    sim.tap("comic-next");
    assert!(
        !sim.asked("/cbx/1/comic/parts/1?quality=balanced"),
        "the part was in hand, so it is not asked for again"
    );
    assert_eq!(sim.runner.app().offline.comics.place(), Some((4, 8)));
}

#[test]
fn the_quality_chosen_is_the_one_asked_for_and_is_remembered() {
    let mut sim = book_open("CBX");
    sim.must_show("Image quality: Balanced");
    sim.tap("quality");
    sim.must_show("Image quality: Small");
    sim.tap("read");
    assert!(sim.asked("/cbx/1/comic?quality=small"));
    assert_eq!(
        crate::settings::Settings::decode(&sim.store[crate::settings::KEY]).quality,
        crate::settings::Quality::Small
    );
}

#[test]
fn a_comic_is_downloaded_in_parts_and_read_from_the_shelf() {
    let mut sim = book_open("CBX");
    sim.tap("download");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert!(sim.runner.app().offline.progress().is_some());
    assert!(
        !sim.runner.app().offline.has(1),
        "kept only when every part is"
    );
    sim.answer(
        "/cbx/1/comic/parts/1?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    sim.must_show("saved for reading without Wi-Fi");
    assert!(sim.runner.app().offline.has(1));
    let kept = &sim.runner.app().offline.books()[0];
    assert_eq!(kept.parts().len(), 2);
    assert_eq!(kept.comic.as_ref().map(|c| c.pages), Some(8));
    // Opened from the shelf, with the network gone.
    let mut sim = sim.restarted().start();
    sim.tap("tab-downloaded");
    sim.tap("dl-1");
    assert!(sim.runner.app().offline.is_open());
    assert_eq!(sim.runner.app().offline.comics.place(), Some((0, 8)));
    for _ in 0..4 {
        sim.tap("comic-next");
    }
    assert_eq!(sim.runner.app().offline.comics.place(), Some((4, 8)));
    assert!(!sim.asked("/cbx/"), "nothing is fetched from the server");
}

#[test]
fn a_failed_part_leaves_nothing_half_kept() {
    let mut sim = book_open("CBX");
    sim.tap("download");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    sim.fail("/cbx/1/comic/parts/1?quality=balanced", TaskError::NotFound);
    assert!(!sim.runner.app().offline.has(1));
    assert!(
        sim.shelf.is_empty(),
        "the part already written was taken off: {:?}",
        sim.shelf.keys().collect::<Vec<_>>()
    );
}

// --- Home -------------------------------------------------------------------------------------

const READING_NOW: &str = r#"[{"id":107,"title":"Seven Winters","authors":["Ann Rowe"],"readStatus":"READING","readProgress":42.5,"primaryFileType":"EPUB","primaryFileId":70}]"#;
const NEWEST: &str = r#"[{"id":108,"title":"Eight Doors","authors":["Bo Lin"],"readStatus":"UNREAD","primaryFileType":"EPUB","primaryFileId":80}]"#;

/// The tile grids on the screen, those beside each other on Home included.
fn grids_of(sim: &Sim) -> Vec<Vec<kobo_sdk::Tile>> {
    let mut grids = Vec::new();
    for node in &sim.screen().nodes {
        match node {
            Node::TileGrid { tiles, .. } => grids.push(tiles.clone()),
            Node::Band { slots, .. } => {
                for slot in slots {
                    for node in &slot.nodes {
                        if let Node::TileGrid { tiles, .. } = node {
                            grids.push(tiles.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    grids
}

/// Every tile on the screen.
fn tiles_of(sim: &Sim) -> Vec<kobo_sdk::Tile> {
    let tiles: Vec<_> = grids_of(sim).into_iter().flatten().collect();
    assert!(!tiles.is_empty(), "a grid of tiles");
    tiles
}

#[test]
fn home_is_where_the_app_opens_and_shows_what_is_being_read_then_what_is_new() {
    let mut sim = Sim::plain().with_server().with_token();
    sim.holds_home = true;
    let mut sim = sim.start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 1));
    sim.reply("/app/books/continue-reading", READING_NOW);
    sim.reply("/app/books/recently-added", NEWEST);
    // One page, the parts side by side in a grid of columns: no page turns.
    sim.must_show("Continue reading");
    sim.must_show("Seven Winters");
    sim.must_show("Recently added");
    sim.must_show("Eight Doors");
    assert!(grids_of(&sim).len() >= 2, "covers in side-by-side columns");
    assert!(sim.screen().page_turns.is_none(), "Home is not paged");
    sim.fits("Home");
    // A tap opens the book, and Back comes home.
    sim.tap("book-108");
    sim.must_show("Eight Doors");
    sim.back();
    sim.must_show("Recently added");
    assert!(sim.shows("Continue reading"));
}

#[test]
fn the_light_is_set_from_the_bar_on_every_tab() {
    let mut sim = library();
    // From the icon, where the bar has room for one.
    sim.tap("tab-account");
    sim.tap("light");
    sim.must_show("Brightness 40%");
    sim.must_show("Warmth 20%");
    sim.tap("light-brighten");
    sim.must_show("Brightness 50%");
    sim.tap("light-warmer");
    sim.tap("light-warmer");
    sim.must_show("Warmth 40%");
    sim.fits("Account");
    // A tap outside closes it.
    sim.back();
    assert!(!sim.shows("Brightness 50%"));
    // From the three dots, where the bar is full.
    sim.tap("tab-home");
    sim.tap("bar-menu");
    sim.tap("light");
    // Opening reads the light again; this one reports 40%.
    sim.must_show("Brightness 40%");
    sim.tap("light-dim");
    sim.must_show("Brightness 30%");
    sim.back();
    assert!(!sim.shows("Brightness 30%"));
}

#[test]
fn a_book_opens_with_the_light_the_kobo_is_at() {
    let mut sim = kept().restarted().with_token().start();
    sim.tap("tab-downloaded");
    sim.tap("dl-1");
    let light = |sim: &Sim| {
        sim.runner
            .app()
            .offline
            .view
            .reader()
            .and_then(kobo_read::Reader::light)
    };
    // The device reports 40%, and that is where the panel starts.
    assert_eq!(light(&sim), Some(40));
    sim.tap("reader-light");
    sim.must_show("40%");
    sim.tap("reader-brighter");
    sim.must_show("50%");
    assert_eq!(light(&sim), Some(50));
}

/// A stroke up the left edge of the page moves the light in the runtime,
/// which then says where it left it. Both readers keep that level, so their
/// own light controls step on from it.
#[test]
fn the_light_set_from_the_edge_of_the_page_is_where_the_controls_start() {
    let mut sim = kept().restarted().with_token().start();
    sim.tap("tab-downloaded");
    sim.tap("dl-1");
    let light = |sim: &Sim| {
        sim.runner
            .app()
            .offline
            .view
            .reader()
            .and_then(kobo_read::Reader::light)
    };
    sim.tap(&format!("{}70", kobo_ui::LIGHT_LEVEL_ACTION));
    assert_eq!(light(&sim), Some(70));
    sim.tap("reader-light");
    sim.must_show("70%");
    sim.tap("reader-brighter");
    sim.must_show("80%");

    let mut sim = book_open("CBX");
    sim.tap("read");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    sim.tap(&format!("{}60", kobo_ui::LIGHT_LEVEL_ACTION));
    sim.tap("comic-light");
    sim.must_show("Brightness 60%");
}

#[test]
fn the_comic_reader_has_the_light_in_its_bar() {
    let mut sim = book_open("CBX");
    sim.tap("read");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert!(sim.runner.app().offline.is_open());
    sim.tap("comic-light");
    sim.must_show("Brightness 40%");
    sim.must_show("Warmth 20%");
    sim.tap("comic-light-warmer");
    sim.must_show("Warmth 30%");
    sim.tap("comic-light-dim");
    sim.must_show("Brightness 30%");
    // A tap outside closes it and leaves the comic open.
    sim.back();
    assert!(!sim.shows("Brightness 30%"));
    assert!(sim.runner.app().offline.is_open());
    // And page turns still turn pages.
    sim.tap("comic-next");
    assert_eq!(sim.runner.app().offline.comics.place(), Some((1, 8)));
}

#[test]
fn continue_reading_puts_the_book_last_read_on_this_kobo_first() {
    // A book opened here is remembered, latest first.
    let mut sim = kept().restarted().with_token().start();
    sim.tap("tab-downloaded");
    sim.tap("dl-1");
    assert!(sim.runner.app().offline.is_open());
    assert_eq!(
        sim.store.get("recent-v1").map(Vec::as_slice),
        Some(&b"1"[..])
    );
    // And Home's Continue reading follows that order, not the server's.
    let mut sim = Sim::plain().with_server().with_token();
    sim.holds_home = true;
    sim.store.insert("recent-v1".into(), b"108".to_vec());
    let mut sim = sim.start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 1));
    let two = r#"[{"id":107,"title":"Seven Winters","authors":["Ann Rowe"],"readStatus":"READING","readProgress":42.5,"primaryFileType":"EPUB","primaryFileId":70},{"id":108,"title":"Eight Doors","authors":["Bo Lin"],"readStatus":"READING","readProgress":3.0,"primaryFileType":"EPUB","primaryFileId":80}]"#;
    sim.reply("/app/books/continue-reading", two);
    sim.reply("/app/books/recently-added", NEWEST);
    let first = &grids_of(&sim)[0][0];
    assert_eq!(first.label, "Eight Doors", "read here last, so first");
}

#[test]
fn the_name_of_a_part_of_home_opens_all_of_it_and_back_returns() {
    let mut sim = Sim::plain().with_server().with_token();
    sim.holds_home = true;
    let mut sim = sim.start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 1));
    sim.reply("/app/books/continue-reading", READING_NOW);
    sim.reply("/app/books/recently-added", NEWEST);
    sim.tap("home-1");
    sim.must_show("Eight Doors");
    assert!(!sim.shows("Seven Winters"), "only the part that was opened");
    assert_eq!(grids_of(&sim).len(), 1);
    sim.back();
    sim.must_show("Seven Winters");
    sim.must_show("Eight Doors");
    // Another tab forgets which part was open.
    sim.tap("home-0");
    sim.tap("tab-library");
    sim.tap("tab-home");
    sim.must_show("Eight Doors");
}

#[test]
fn a_part_of_home_can_span_one_to_three_columns() {
    let mut sim = Sim::plain().with_server().with_token();
    sim.holds_home = true;
    let mut sim = sim.start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 1));
    sim.reply("/app/books/continue-reading", READING_NOW);
    sim.reply("/app/books/recently-added", NEWEST);
    let widths = |sim: &Sim| -> Vec<kobo_sdk::SlotWidth> {
        sim.screen()
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Band { slots, .. } => Some(slots.iter().map(|slot| slot.width).collect()),
                _ => None,
            })
            .expect("a band of parts")
    };
    let before = widths(&sim);
    assert_eq!(before.len(), 2);
    assert!(
        matches!((before[0], before[1]), (kobo_sdk::SlotWidth::Fixed(a), kobo_sdk::SlotWidth::Fixed(b)) if a > b),
        "Continue reading is wider than Recently added: {before:?}"
    );
    sim.tap("bar-menu");
    sim.tap("customise");
    sim.must_show("two columns wide");
    sim.tap("menu-0");
    sim.tap("sec-span-1");
    sim.tap("menu-1");
    sim.tap("sec-span-2");
    let saved = Settings::decode(sim.store.get(settings::KEY).expect("saved"));
    assert_eq!(saved.span(settings::Section::Reading), 1);
    assert_eq!(saved.span(settings::Section::Recent), 2);
    sim.back();
    let after = widths(&sim);
    assert!(
        matches!((after[0], after[1]), (kobo_sdk::SlotWidth::Fixed(a), kobo_sdk::SlotWidth::Fixed(b)) if a < b),
        "now the other way about: {after:?}"
    );
}

#[test]
fn home_can_hide_and_move_its_parts_and_remembers_it() {
    let mut sim = Sim::plain().with_server().with_token();
    sim.holds_home = true;
    let mut sim = sim.start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 1));
    sim.reply("/app/books/continue-reading", READING_NOW);
    sim.reply("/app/books/recently-added", NEWEST);
    sim.tap("bar-menu");
    sim.tap("customise");
    sim.must_show("Customise Home");
    sim.must_show("Continue reading");
    sim.tap("sec-0");
    sim.tap("menu-1");
    sim.tap("sec-up");
    let saved = sim.store.get(settings::KEY).cloned().expect("saved");
    let settings = Settings::decode(&saved);
    assert_eq!(settings.visible_sections()[0], settings::Section::Recent);
    assert!(!settings
        .visible_sections()
        .contains(&settings::Section::Reading));
    sim.back();
    sim.must_show("Recently added");
    assert!(
        !sim.shows("Continue reading"),
        "a hidden part is not on Home"
    );
    // Every part hidden says so, and offers the way back.
    for n in [1, 2, 3] {
        sim.tap("bar-menu");
        sim.tap("customise");
        sim.tap(&format!("sec-{n}"));
        sim.back();
    }
    sim.must_show("Home is empty");
}

#[test]
fn the_app_opens_with_no_server_and_shows_what_is_on_this_kobo() {
    let mut sim = book_open("EPUB");
    sim.tap("download");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    let mut sim = sim.restarted().start();
    sim.fail("/users/me", TaskError::Offline);
    sim.fail("/libraries", TaskError::Offline);
    sim.fail("/books/page", TaskError::Offline);
    sim.must_show("On this device");
    sim.must_show("A Walk by the River");
    let tiles = tiles_of(&sim);
    assert!(
        tiles
            .iter()
            .all(|tile| tile.state == kobo_sdk::TileState::Offline),
        "a kept book is marked on its cover"
    );
    // The book opens from its tile with no server.
    sim.tap("book-1");
    sim.tap("read");
    assert!(sim.runner.app().offline.is_open());
}

#[test]
fn a_library_that_will_not_answer_points_to_the_downloaded_books() {
    let mut sim = Sim::plain().with_server().with_token().start();
    // Each request is tried again once, after a pause, before it is given up.
    for part in ["/users/me", "/libraries", "/books/page"] {
        sim.fail(part, TaskError::Offline);
    }
    for part in ["/users/me", "/libraries", "/books/page"] {
        sim.nap();
        sim.fail(part, TaskError::Offline);
    }
    sim.must_show("out of reach");
    sim.tap("tab-library");
    sim.must_show("out of reach");
    sim.tap("tab-downloaded");
    sim.must_show("Nothing downloaded");
}

#[test]
fn a_kept_book_is_marked_in_the_library_grid_too() {
    let mut sim = book_open("EPUB");
    sim.tap("download");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.back();
    sim.tap("tab-library");
    sim.tap("bar-menu");
    sim.tap("view");
    let tiles = tiles_of(&sim);
    assert!(tiles
        .iter()
        .any(|tile| tile.state == kobo_sdk::TileState::Offline));
}

#[test]
fn audiobooks_are_hidden_until_asked_for_and_the_choice_is_remembered() {
    let mut sim = Sim::plain().with_server().with_token().start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    let page = format!(
        r#"{{"content":[{},{}],"page":{{"number":0,"size":20,"totalElements":2,"totalPages":1}}}}"#,
        book_json(1, "A Walk by the River", "EPUB", "UNREAD"),
        book_json(2, "Spoken Hours", "AUDIOBOOK", "UNREAD")
    );
    sim.reply("/books/page", &page);
    sim.tap("tab-library");
    sim.must_show("A Walk by the River");
    assert!(!sim.shows("Spoken Hours"));
    sim.tap("bar-menu");
    sim.must_show("Show audiobooks");
    sim.tap("audiobooks");
    sim.must_show("Spoken Hours");
    let saved = sim.store.get(settings::KEY).cloned().expect("saved");
    assert!(Settings::decode(&saved).audiobooks);
    sim.tap("bar-menu");
    sim.must_show("Hide audiobooks");
}

#[test]
fn a_comic_download_has_a_bar_and_can_be_paused_after_a_part_and_resumed() {
    let mut sim = book_open("CBX");
    sim.tap("download");
    sim.reply("/cbx/1/comic?quality=balanced", &cut());
    sim.must_show("Pause");
    sim.must_show("Cancel");
    sim.tap("pause");
    sim.must_show("Pausing after part");
    sim.answer(
        "/cbx/1/comic/parts/0?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    // The part in hand finished and nothing more was asked for.
    assert!(!sim.asked("/cbx/1/comic/parts/1"));
    sim.must_show("Paused at part 2 of 2");
    sim.must_show(" of about ");
    sim.must_show("Resume");
    assert_eq!(sim.runner.app().offline.comic_percent(), Some(50));
    sim.tap("pause");
    assert!(sim.asked("/cbx/1/comic/parts/1?quality=balanced"));
    sim.answer(
        "/cbx/1/comic/parts/1?quality=balanced",
        TaskOutcome::Completed(GARDEN.to_vec()),
    );
    assert!(sim.runner.app().offline.has(1));
}

#[test]
fn a_book_download_can_be_paused_between_chunks() {
    let mut sim = book_open("EPUB");
    sim.tap("download");
    sim.tap("pause");
    sim.must_show("Paused");
    let chunk = vec![0_u8; api::CHUNK as usize];
    sim.answer("/books/1/content", TaskOutcome::Completed(chunk));
    assert!(!sim.asked("/books/1/content"), "nothing asked while paused");
    sim.tap("pause");
    assert!(sim.asked("/books/1/content"));
    sim.tap("cancel");
    assert!(!sim.runner.app().offline.busy());
}

#[test]
fn several_books_can_be_ticked_and_downloaded_one_after_another() {
    let mut sim = library();
    sim.tap("bar-menu");
    sim.tap("select");
    sim.must_show("Select books");
    for id in ["book-1", "book-2", "book-3"] {
        sim.tap(id);
    }
    // A second tap unticks.
    sim.tap("book-3");
    sim.tap("book-3");
    assert_eq!(sim.runner.app().chosen, vec![1, 2, 3]);
    sim.tap("select-download");
    assert!(!sim.runner.app().selecting, "select mode ends");
    sim.must_show("Downloading book 1 of 3");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    // The next starts once the first is saved, with nothing tapped.
    sim.must_show("Downloading book 2 of 3");
    sim.fail("/books/2/content", TaskError::Denied);
    sim.must_show("Downloading book 3 of 3");
    sim.answer("/books/3/content", TaskOutcome::Completed(RIVER.to_vec()));
    let app = sim.runner.app();
    assert!(app.offline.has(1) && !app.offline.has(2) && app.offline.has(3));
    assert!(app.batch.is_none());
    sim.must_show("2 of 3 books saved");
}

#[test]
fn ticked_covers_carry_the_tick_and_a_kept_book_cannot_be_ticked() {
    let mut sim = library();
    sim.tap("bar-menu");
    sim.tap("view");
    sim.tap("bar-menu");
    sim.tap("select");
    // Select page ticks every book on the page.
    sim.tap("select-page");
    let ticked = sim.runner.app().chosen.len();
    assert!(ticked > 1);
    let tiles = tiles_of(&sim);
    assert_eq!(tiles.len(), ticked);
    assert!(tiles
        .iter()
        .all(|tile| tile.state == kobo_sdk::TileState::Held));
    sim.tap("select-clear");
    assert!(sim.runner.app().chosen.is_empty());
    assert!(tiles_of(&sim)
        .iter()
        .all(|tile| tile.state == kobo_sdk::TileState::Normal));
    // Back leaves select mode, and a cover opens its book again.
    sim.back();
    assert!(!sim.runner.app().selecting);
    sim.tap("book-1");
    sim.must_show("Download for offline");
}

#[test]
fn a_batch_can_be_stopped() {
    let mut sim = library();
    sim.tap("bar-menu");
    sim.tap("select");
    sim.tap("book-1");
    sim.tap("book-2");
    sim.tap("select-download");
    sim.tap("batch-stop");
    assert!(!sim.runner.app().offline.busy());
    assert!(sim.runner.app().batch.is_none());
    sim.must_show("Downloads stopped. 0 of 2 books saved.");
    assert!(!sim.asked("/books/2/content"));
}

/// The book opened to read, and where a word of its first page is.
fn reading_river() -> (Sim, String, kobo_sdk::TextHit) {
    let mut sim = book_open("EPUB");
    sim.tap("read");
    sim.answer("/books/1/content", TaskOutcome::Completed(RIVER.to_vec()));
    let reader = sim.runner.app().offline.view.reader().expect("open");
    let (word, hit) = reader
        .page()
        .iter()
        .find_map(|piece| {
            let word = piece
                .text
                .split_whitespace()
                .find(|word| word.len() >= 4 && word.chars().all(char::is_alphabetic))?;
            let start = piece.text.find(word)?;
            Some((
                word.to_owned(),
                kobo_sdk::TextHit {
                    context: u64::from(piece.block),
                    start: u32::try_from(start).ok()?,
                    end: u32::try_from(start + word.len()).ok()?,
                },
            ))
        })
        .expect("a word on the first page");
    (sim, word, hit)
}

#[test]
fn a_held_word_is_defined_kept_and_looked_up_again_from_the_list() {
    let (mut sim, word, hit) = reading_river();
    sim.hold_text(kobo_read::action::MARKING, hit);
    let meaning = format!("What a {} is, in a few words.", word.to_lowercase());
    sim.must_show(&meaning);
    assert_eq!(sim.runner.app().looked_up[0].0, word);
    assert_eq!(sim.runner.app().looked_up[0].1, "A Walk by the River");
    // Kept across a restart.
    assert!(sim.store.contains_key(words::KEY));
    // Out of the book and to the list, from Home's menu.
    sim.tap(kobo_read::action::BOOK);
    sim.tap(kobo_read::action::CLOSE);
    sim.back();
    sim.tap("bar-menu");
    sim.tap("words");
    sim.must_show("Looked-up words");
    sim.must_show(&word);
    sim.must_show("A Walk by the River");
    sim.fits("the looked-up words");
    sim.tap("word-0");
    sim.must_show(&meaning);
    sim.fits("a looked-up word");
    sim.tap("word-remove");
    sim.must_show("No words yet");
}

#[test]
fn the_header_and_footer_are_chosen_once_and_every_book_after_says_them() {
    let (mut sim, _, _) = reading_river();
    sim.tap(kobo_read::action::CONTROLS);
    sim.tap(kobo_read::action::FOOT);
    sim.must_show("Reading progress");
    sim.fits("the reading progress choices");
    sim.tap("reader-foot-percent");
    sim.back();
    assert!(!sim.shows("Reading progress"), "back is the page");
    let chosen = kobo_read::Progress {
        foot: kobo_read::Measure::Percent,
        ..kobo_read::Progress::default()
    };
    assert_eq!(
        sim.store.get(offline::FOOT_KEY).map(Vec::as_slice),
        Some(&[chosen.bits()][..])
    );
    // A fresh start reads it back and gives it to the next book opened.
    let sim = sim.restarted().with_token().start();
    assert_eq!(sim.runner.app().offline.foot, chosen);
}

#[test]
fn page_turns_are_chosen_once_and_every_book_after_turns_that_way() {
    let (mut sim, _, _) = reading_river();
    sim.tap(kobo_read::action::CONTROLS);
    sim.tap(kobo_read::turns::OPEN);
    sim.must_show("Page turns");
    sim.fits("the page-turn choices");
    sim.tap(&format!("{}1", kobo_read::turns::ZONES));
    sim.must_show("Tap the right of the page to go back");
    sim.tap(&format!("{}1", kobo_read::turns::BY));
    sim.tap(kobo_read::turns::KEYS);
    sim.back();
    assert!(!sim.shows("Page turns"), "back is the page");
    let chosen = kobo_ui::TurnStyle {
        zones: kobo_ui::TapZones::LeftHanded,
        by: kobo_ui::TurnBy::Taps,
        keys_swapped: true,
    };
    assert_eq!(
        sim.store.get(crate::comic::TURNS_KEY).map(Vec::as_slice),
        Some(&[chosen.bits()][..])
    );
    // A fresh start reads it back and gives it to the next book opened.
    let sim = sim.restarted().with_token().start();
    assert_eq!(sim.runner.app().offline.comics.turns, chosen);
}

#[test]
fn the_type_panel_choices_are_kept_for_every_book_after() {
    use kobo_read::look;
    let (mut sim, _, _) = reading_river();
    sim.tap(kobo_read::action::CONTROLS);
    sim.tap(kobo_read::action::TYPE);
    sim.must_show("Line spacing");
    sim.tap(look::APART);
    sim.tap(look::WIDER);
    sim.tap(&format!("{}1", look::FONT));
    sim.tap(&format!("{}2", look::ALIGN));
    let chosen = look::Look {
        font: look::Font::Sans,
        spacing: 1,
        margins: 1,
        align: look::Align::Justify,
    };
    assert_eq!(
        sim.store.get(crate::comic::LOOK_KEY).map(Vec::as_slice),
        Some(&chosen.bits().to_le_bytes()[..])
    );
    // A fresh start reads it back and gives it to the next book opened.
    let sim = sim.restarted().with_token().start();
    assert_eq!(sim.runner.app().offline.comics.look, chosen);
}

#[test]
fn a_book_turns_with_the_reader_until_held_fast_and_the_choice_is_kept() {
    use kobo_read::display;
    use kobo_sdk::Command;
    use kobo_ui::Orientation;
    let (mut sim, _, _) = reading_river();
    let turned = |commands: &[Command]| {
        commands
            .iter()
            .any(|command| matches!(command, Command::SetOrientation(Orientation::Landscape)))
    };
    // Auto: the page follows the reader onto its side.
    assert!(turned(&sim.runner.held(Some(Orientation::Landscape))));
    sim.tap(kobo_read::action::CONTROLS);
    sim.tap(display::OPEN);
    sim.must_show("Display");
    sim.fits("the display choices");
    sim.tap(&format!("{}1", display::HOLD));
    sim.tap(display::MORE);
    sim.tap(display::DARK);
    sim.back();
    assert!(!sim.shows("Full refresh"), "back is the page");
    let chosen = display::Display {
        every: 1,
        hold: display::Hold::Portrait,
        dark: true,
        ..display::Display::default()
    };
    assert_eq!(
        sim.store.get(crate::comic::DISPLAY_KEY).map(Vec::as_slice),
        Some(&chosen.bits().to_le_bytes()[..])
    );
    // Held fast upright: turning the reader turns nothing.
    assert!(!turned(&sim.runner.held(Some(Orientation::Landscape))));
    // A fresh start reads it back and gives it to the next book opened.
    let sim = sim.restarted().with_token().start();
    assert_eq!(sim.runner.app().offline.comics.display, chosen);
}

#[test]
fn a_dictionary_is_downloaded_from_the_list_once_asked_and_removed_again() {
    let mut sim = library();
    sim.tap("bar-menu");
    sim.tap("words");
    sim.tap("dictionaries");
    sim.must_show("Dictionaries");
    sim.must_show("Catalan");
    sim.must_show("Download, about 4 MB");
    sim.fits("the dictionaries");
    sim.tap("dict-1");
    sim.must_show("Download Catalan?");
    sim.fits("asking before a dictionary is downloaded");
    sim.tap("confirm-yes");
    assert_eq!(sim.dictionaries.len(), 1);
    sim.must_show("The Catalan dictionary is ready");
    sim.must_show("On this Kobo \u{b7} 14 MB");
    sim.fits("a dictionary on this Kobo");
    sim.tap("dict-0");
    sim.must_show("Remove this dictionary?");
    sim.tap("confirm-yes");
    assert!(sim.dictionaries.is_empty());
    assert!(!sim.shows("On this Kobo"));
    sim.back();
    sim.must_show("Looked-up words");
}

#[test]
fn the_kobo_says_it_is_busy_while_a_dictionary_is_prepared() {
    let mut sim = library();
    sim.runner.app_mut().installing = Some("en");
    sim.runner.app_mut().view = Some(View::Dictionaries);
    sim.tap("noop");
    sim.must_show("Downloading and preparing the English dictionary");
    sim.fits("the dictionary being prepared");
}

#[test]
fn a_kept_shelf_downloads_its_new_books_now_and_at_every_opening() {
    let mut sim = library();
    sim.tap("tab-shelves");
    sim.reply("/api/v1/shelves", SHELVES);
    sim.tap("shelf-5");
    sim.reply(
        "/shelves/5/books",
        &format!(
            "[{},{},{}]",
            book_json(31, "On the shelf", "EPUB", "READING"),
            book_json(32, "Also here", "EPUB", "READ"),
            // One this reader cannot open is passed over without trying.
            book_json(33, "A scan", "PDF", "UNREAD")
        ),
    );
    sim.tap("bar-menu");
    sim.must_show("Download this shelf automatically");
    sim.fits("a shelf's menu");
    sim.tap("keep-shelf");
    sim.must_show("Downloading book 1 of 2");
    sim.answer("/books/31/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.must_show("Downloading book 2 of 2");
    sim.answer("/books/32/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.must_show("2 books from the To read shelf saved");
    sim.back();
    sim.must_show("Downloaded automatically");
    // The next opening downloads what was added since, and only that.
    let mut sim = sim.restarted().with_token().start();
    sim.reply("/users/me", ME);
    sim.reply("/libraries", LIBRARIES);
    sim.reply("/books/page", &page_json(1, 20, 0, 2));
    sim.reply("/api/v1/shelves", SHELVES);
    sim.reply(
        "/shelves/5/books",
        &format!(
            "[{},{}]",
            book_json(31, "On the shelf", "EPUB", "READING"),
            book_json(34, "Just added", "EPUB", "UNREAD")
        ),
    );
    sim.must_show("Downloading book 1 of 1");
    sim.answer("/books/34/content", TaskOutcome::Completed(RIVER.to_vec()));
    sim.must_show("1 book from the To read shelf saved");
    // Stopping leaves the books where they are.
    sim.tap("tab-shelves");
    sim.tap("shelf-5");
    sim.reply("/shelves/5/books", "[]");
    sim.tap("bar-menu");
    sim.tap("keep-shelf");
    assert_eq!(sim.runner.app().settings.kept_shelf, None);
    assert!(sim.runner.app().offline.has(34));
}
