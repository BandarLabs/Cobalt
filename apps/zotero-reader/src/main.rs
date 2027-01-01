//! A read-only Zotero collection on a Kobo.
//!
//! Google Scholar is an input to Zotero through its browser connector, never a
//! service this application scrapes. The core reader talks directly to Zotero's
//! API. An owner-run conversion bridge is an optional richer full-text path.

mod model;

use kobo_bookview::{BookView, Step};
use kobo_read::{Memory, Outcome};
use kobo_sdk::credentials::{CredentialEvent, CredentialSetup};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Credential, FieldKind, Glyph, Header, KoboApp,
    RowLead, Screen, ScreenBuilder, ShelfDownload, ShelfProgress, ShelfUpload, StoreError,
    StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use model::{Attachment, Collection, Conversion, Detail, Snapshot};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::process::ExitCode;

const ZOTERO_API: &str = "https://api.zotero.org";
const ZOTERO_CREDENTIAL: &str = "zotero";
/// Connecting, named on each of its screens: the numeric user ID, the API key
/// the runtime keeps, and the collection to read.
const STEPS: [&str; 3] = ["User ID", "API key", "Collection"];
/// The page that shows the user ID beside the keys and makes new ones. It is
/// the only place either comes from, and the reader has no browser.
const KEYS_PAGE: &str = "https://www.zotero.org/settings/keys";
/// What a Check again that found nothing says, kept to tell it from other
/// trouble: this one is answered by checking again, so it carries the action.
const NO_ID_YET: &str =
    "No user ID has arrived from the computer yet. Run the command, then check again.";

/// How much of the first connect screen the panel has room for, most first.
#[derive(Clone, Copy, Eq, PartialEq)]
enum SetupShape {
    Full,
    /// Without the sentence over the command.
    Short,
    /// Without the field's hint either, and Use phone in the top bar.
    Tight,
}

/// The key flow. `connecting` puts it in its place among [`STEPS`]; a key that
/// goes missing later is asked for on its own.
fn key_setup(connecting: bool) -> CredentialSetup {
    let setup = CredentialSetup::new(ZOTERO_CREDENTIAL, "Zotero")
        .with_computer_command("kobo connect zotero-reader")
        .with_key_page(
            "https://www.zotero.org/settings/keys/new",
            "Opens zotero.org to make a key that can read your library.",
        );
    if connecting {
        setup.with_steps(1, STEPS)
    } else {
        setup
    }
}
const BRIDGE_CREDENTIAL: &str = "zotero-bridge";
const USER_ID_KEY: &str = "zotero-user-id";
const SELECTED_KEY: &str = "selected";
const LIBRARY_KEY: &str = "library";
const STATE_KEY: &str = "reading-state";
const SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;
const ZOTERO_RESPONSE_BYTES: u32 = 4 * 1024 * 1024;
const DETAIL_BYTES: u32 = ZOTERO_RESPONSE_BYTES;
const DOCUMENT_BYTES: u32 = 768 * 1024;
const ITEMS_PER_PAGE: usize = 25;
const MAX_KEPT: usize = 96;
const POLL_SECONDS: u32 = 3;
const MAX_POLLS: u16 = 200;

const REFRESH: &str = "refresh";
const SEARCH: &str = "search";
const LIBRARY: &str = "library";
const LIST_BACK: &str = "list-back";
const LIST_NEXT: &str = "list-next";
const READ_BACK: &str = "read-back";
const READ_NEXT: &str = "read-next";
const PAPER: &str = "paper-";
const COLLECTION: &str = "collection-";
const KEPT: &str = "kept-";
const FULL_TEXT: &str = "full-text";
const KEEP: &str = "keep";
const DISCARD: &str = "discard";
const CHANGE_COLLECTION: &str = "change-collection";
const TOGGLE_READ: &str = "toggle-read";
const RETRY_MEMORY: &str = "retry-memory";
const USER_ID_LOADED: u8 = 1;
const SELECTION_LOADED: u8 = 2;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Setup,
    Collections,
    Feed,
    Search,
    Detail,
    Converting,
    FullText,
    Library,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Awaiting {
    Collections,
    SnapshotPage(usize),
    /// One row, asked for only to learn whether there is anything more.
    SnapshotEnd(usize),
    Detail,
    DetailChildren,
    ZoteroFullText,
    StartConversion,
    PollWait,
    PollConversion,
    Document,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Kept {
    key: String,
    title: String,
    creators: String,
    bytes: u32,
}

#[derive(Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the reading list, not the states of one machine"
)]
struct ReadingList {
    view: View,
    user_id: Option<String>,
    config_loaded: u8,
    collections: Vec<Collection>,
    selected: Option<Collection>,
    snapshot: Snapshot,
    pending_snapshot: Vec<model::Paper>,
    fresh_snapshot: bool,
    filtered: Vec<usize>,
    /// The user ID, typed on the runtime's keyboard on its digits.
    user_entry: TextEntry,
    /// The user ID last typed, shown in its field until it is accepted.
    user_draft: String,
    /// Why the typed user ID was refused, said under its field.
    user_error: Option<String>,
    /// Whether the setup screen is showing the code for a phone.
    phone: bool,
    search_entry: TextEntry,
    /// What the feed is filtered by, as last searched.
    phrase: String,
    collection_page: usize,
    list_page: usize,
    library_page: usize,
    detail_body: String,
    detail_page: usize,
    detail: Option<Detail>,
    attachment: Option<Attachment>,
    opened_key: Option<String>,
    opened_title: String,
    opened_creators: String,
    task: Option<(TaskId, Awaiting)>,
    poll_count: u16,
    conversion: Option<Conversion>,
    trouble: Option<String>,
    book: BookView,
    fetched_html: Option<Vec<u8>>,
    library: Vec<Kept>,
    library_loaded: bool,
    shelf_documents: Option<Vec<String>>,
    read_keys: Vec<String>,
    last_opened: Option<String>,
    from_library: bool,
    snapshot_loading: Option<(String, ShelfDownload)>,
    snapshot_upload: Option<ShelfUpload>,
    document_loading: Option<ShelfDownload>,
    document_upload: Option<ShelfUpload>,
    document_transfer: Option<Kept>,
    memory_loading: Option<(String, ShelfDownload)>,
    memory_upload: Option<ShelfUpload>,
    active_memory: Option<(String, Vec<u8>)>,
    pending_memory: Option<(String, Vec<u8>)>,
    place: Option<Memory>,
    figure_task: Option<(TaskId, String)>,
    credential_setup: CredentialSetup,
    /// The owner tapped Check again on setup and is owed an answer.
    checking: bool,
    credential_retry: Option<Awaiting>,
    figures: VecDeque<String>,
}

impl ReadingList {
    /// A key or user ID set up on the computer arrives while the app is away.
    fn returned(&mut self, context: &mut Context) {
        self.credential_setup.recheck(context);
        if self.view == View::Setup {
            context.store().load(USER_ID_KEY);
        }
    }

    fn bridge_origin() -> Option<&'static str> {
        option_env!("ZOTERO_READER_BRIDGE_ORIGIN").filter(|origin| valid_origin(origin))
    }

    fn bridge_url(path: &str) -> Option<String> {
        Self::bridge_origin().map(|origin| format!("{origin}{path}"))
    }

    fn zotero_path(&self, suffix: &str) -> Option<String> {
        self.user_id
            .as_ref()
            .map(|user| format!("/users/{user}{suffix}"))
    }

    fn spawn_fetch(
        &mut self,
        context: &mut Context,
        url: String,
        maximum: u32,
        credential: Credential,
        headers: Vec<Header>,
        awaiting: Awaiting,
    ) {
        if let Some((task, _)) = self.task.take() {
            context.cancel(task);
        }
        let work = Task::Fetch {
            url,
            offset: 0,
            max_bytes: maximum,
            credential: Some(credential),
            headers,
        };
        if let Some(task) = context.spawn_retrying(work) {
            self.task = Some((task, awaiting));
        } else {
            self.trouble = Some("The device is busy. Try again.".to_owned());
        }
    }

    fn fetch_zotero(
        &mut self,
        context: &mut Context,
        suffix: &str,
        maximum: u32,
        awaiting: Awaiting,
    ) {
        let Some(path) = self.zotero_path(suffix) else {
            self.view = View::Setup;
            self.trouble = Some("Enter the numeric Zotero user ID first.".to_owned());
            return;
        };
        self.spawn_fetch(
            context,
            format!("{ZOTERO_API}{path}"),
            maximum,
            Credential::bearer(ZOTERO_CREDENTIAL),
            vec![Header::new("Zotero-API-Version", "3")],
            awaiting,
        );
    }

    fn fetch_bridge(
        &mut self,
        context: &mut Context,
        path: &str,
        maximum: u32,
        awaiting: Awaiting,
    ) {
        let Some(url) = Self::bridge_url(path) else {
            self.trouble = Some("No optional conversion bridge is configured.".to_owned());
            return;
        };
        self.spawn_fetch(
            context,
            url,
            maximum,
            Credential::bearer(BRIDGE_CREDENTIAL),
            Vec::new(),
            awaiting,
        );
    }

    fn post_bridge(&mut self, context: &mut Context, path: &str, awaiting: Awaiting) {
        let Some(url) = Self::bridge_url(path) else {
            self.trouble = Some("No optional conversion bridge is configured.".to_owned());
            return;
        };
        if let Some((task, _)) = self.task.take() {
            context.cancel(task);
        }
        let work = Task::Post {
            url,
            body: "{}".to_owned(),
            content_type: "application/json".to_owned(),
            credential: Some(Credential::bearer(BRIDGE_CREDENTIAL)),
            headers: Vec::new(),
            max_bytes: 16 * 1024,
        };
        if let Some(task) = context.spawn(work) {
            self.task = Some((task, awaiting));
        } else {
            self.trouble = Some("The device is busy. Try again.".to_owned());
        }
    }

    fn fetch_collections(&mut self, context: &mut Context) {
        self.trouble = None;
        self.view = View::Collections;
        self.collection_page = 0;
        self.fetch_zotero(
            context,
            "/collections?format=json&limit=100&sort=title&direction=asc",
            512 * 1024,
            Awaiting::Collections,
        );
    }

    fn retry_zotero(&mut self, context: &mut Context, awaiting: Awaiting) {
        match awaiting {
            Awaiting::Collections => self.fetch_collections(context),
            Awaiting::SnapshotPage(start) => {
                if let Some(key) = self
                    .selected
                    .as_ref()
                    .map(|collection| collection.key.clone())
                {
                    self.fetch_snapshot_page(context, &key, start);
                }
            }
            Awaiting::SnapshotEnd(start) => {
                if let Some(key) = self
                    .selected
                    .as_ref()
                    .map(|collection| collection.key.clone())
                {
                    self.fetch_snapshot_end(context, &key, start);
                }
            }
            Awaiting::Detail => {
                if let Some(key) = self.opened_key.clone() {
                    self.fetch_zotero(
                        context,
                        &format!("/items/{key}?format=json"),
                        DETAIL_BYTES,
                        Awaiting::Detail,
                    );
                }
            }
            Awaiting::DetailChildren => {
                if let Some(key) = self.opened_key.clone() {
                    self.fetch_zotero(
                        context,
                        &format!("/items/{key}/children?format=json&itemType=attachment&limit=100"),
                        512 * 1024,
                        Awaiting::DetailChildren,
                    );
                }
            }
            Awaiting::ZoteroFullText => {
                if let Some(key) = self
                    .attachment
                    .as_ref()
                    .map(|attachment| attachment.key.clone())
                {
                    self.fetch_zotero(
                        context,
                        &format!("/items/{key}/fulltext"),
                        ZOTERO_RESPONSE_BYTES,
                        Awaiting::ZoteroFullText,
                    );
                }
            }
            Awaiting::StartConversion
            | Awaiting::PollWait
            | Awaiting::PollConversion
            | Awaiting::Document => {}
        }
    }

    fn begin_after_config(&mut self, context: &mut Context) {
        if self.config_loaded != (USER_ID_LOADED | SELECTION_LOADED) {
            return;
        }
        if self.user_id.is_none() {
            self.view = View::Setup;
            return;
        }
        if self.selected.is_some() {
            self.view = View::Feed;
            self.start_snapshot_load(context);
            self.refresh(context);
        } else {
            self.fetch_collections(context);
        }
    }

    fn refresh(&mut self, context: &mut Context) {
        let Some(collection) = self.selected.clone() else {
            self.fetch_collections(context);
            return;
        };
        self.trouble = None;
        self.view = View::Feed;
        self.pending_snapshot.clear();
        self.fetch_snapshot_page(context, &collection.key, 0);
    }

    fn fetch_snapshot_page(&mut self, context: &mut Context, collection: &str, start: usize) {
        self.fetch_snapshot_rows(
            context,
            collection,
            start,
            ITEMS_PER_PAGE,
            Awaiting::SnapshotPage(start),
        );
    }

    fn fetch_snapshot_end(&mut self, context: &mut Context, collection: &str, start: usize) {
        self.fetch_snapshot_rows(context, collection, start, 1, Awaiting::SnapshotEnd(start));
    }

    fn fetch_snapshot_rows(
        &mut self,
        context: &mut Context,
        collection: &str,
        start: usize,
        limit: usize,
        awaiting: Awaiting,
    ) {
        self.fetch_zotero(
            context,
            &format!(
                "/collections/{collection}/items/top?format=json&itemType=-attachment&limit={limit}&start={start}&sort=dateAdded&direction=desc"
            ),
            ZOTERO_RESPONSE_BYTES,
            awaiting,
        );
    }

    fn open_paper(&mut self, context: &mut Context, index: usize) {
        if self.memory_upload.is_some() || self.pending_memory.is_some() {
            self.trouble = Some(
                "Finish or retry the pending reading-memory save before opening another paper."
                    .to_owned(),
            );
            return;
        }
        let Some(paper) = self.snapshot.papers.get(index).cloned() else {
            return;
        };
        self.close_book(context);
        self.reset_item_content();
        self.opened_key = Some(paper.key.clone());
        self.opened_title.clone_from(&paper.title);
        self.opened_creators.clone_from(&paper.creators);
        self.detail = None;
        // A kept paper is shown from what the reader already holds, and the
        // fuller details replace it if the network answers. Waiting on the
        // fetch instead left a page that opens offline blank for the ten
        // seconds it took to fail, and blank after.
        self.detail_body = if self.is_kept(&paper.key) {
            kept_detail_text(&paper.creators, &paper.year)
        } else {
            String::new()
        };
        self.detail_page = 0;
        self.from_library = false;
        self.view = View::Detail;
        self.trouble = None;
        self.fetch_zotero(
            context,
            &format!("/items/{}?format=json", paper.key),
            DETAIL_BYTES,
            Awaiting::Detail,
        );
    }

    fn reset_item_content(&mut self) {
        self.fetched_html = None;
        self.conversion = None;
        self.attachment = None;
        self.place = None;
        self.figures.clear();
        self.memory_loading = None;
    }

    fn start_conversion(&mut self, context: &mut Context) {
        if self.memory_upload.is_some() || self.pending_memory.is_some() {
            self.trouble = Some(
                "Finish or retry the pending reading-memory save before reopening the paper."
                    .to_owned(),
            );
            return;
        }
        let Some(key) = self.opened_key.clone() else {
            return;
        };
        if self.is_kept(&key) {
            self.load_document(context, &key);
            return;
        }
        self.ask_memory(context, &key);
        self.poll_count = 0;
        self.trouble = None;
        self.view = View::Converting;
        if Self::bridge_origin().is_some() {
            let path = format!("/v1/items/{key}/conversion");
            self.post_bridge(context, &path, Awaiting::StartConversion);
            return;
        }
        let Some(attachment) = self.attachment.as_ref() else {
            self.fail_detail("No stored PDF with indexed text is attached to this Zotero item.");
            return;
        };
        self.fetch_zotero(
            context,
            &format!("/items/{}/fulltext", attachment.key),
            ZOTERO_RESPONSE_BYTES,
            Awaiting::ZoteroFullText,
        );
    }

    fn poll_conversion(&mut self, context: &mut Context) {
        let Some(key) = self.opened_key.as_ref() else {
            return;
        };
        self.fetch_bridge(
            context,
            &format!("/v1/items/{key}/conversion"),
            16 * 1024,
            Awaiting::PollConversion,
        );
    }

    fn wait_to_poll(&mut self, context: &mut Context) {
        if self.poll_count >= MAX_POLLS {
            self.trouble =
                Some("Conversion took longer than ten minutes. Try again later.".to_owned());
            self.view = View::Detail;
            return;
        }
        self.poll_count += 1;
        if let Some(task) = context.spawn(Task::Sleep {
            seconds: POLL_SECONDS,
        }) {
            self.task = Some((task, Awaiting::PollWait));
        }
    }

    fn fetch_document(&mut self, context: &mut Context) {
        let Some(key) = self.opened_key.as_ref() else {
            return;
        };
        self.fetch_bridge(
            context,
            &format!("/v1/items/{key}/document"),
            DOCUMENT_BYTES,
            Awaiting::Document,
        );
    }

    fn took_conversion(&mut self, context: &mut Context, bytes: &[u8]) {
        let Some(conversion) = model::conversion(bytes) else {
            self.fail_detail("The bridge returned an unreadable conversion state.");
            return;
        };
        self.conversion = Some(conversion.clone());
        match conversion.state.as_str() {
            "ready" => self.fetch_document(context),
            "queued" | "running" => self.wait_to_poll(context),
            "missing_pdf" => self.fail_detail("No PDF is stored with this Zotero item."),
            "failed" => self.fail_detail(
                conversion
                    .message
                    .as_deref()
                    .unwrap_or("The stored PDF could not be converted."),
            ),
            _ => self.fail_detail("The bridge returned an unknown conversion state."),
        }
    }

    fn took_zotero_fulltext(&mut self, context: &mut Context, bytes: &[u8]) {
        let Some(fulltext) =
            model::zotero_fulltext(bytes, &self.opened_title, DOCUMENT_BYTES as usize)
        else {
            self.fail_detail("Zotero returned unreadable indexed text for this attachment.");
            return;
        };
        self.conversion = Some(Conversion {
            state: "ready".to_owned(),
            truncated: fulltext.truncated,
            ..Conversion::default()
        });
        self.took_document(context, &fulltext.html);
    }

    fn took_document(&mut self, context: &mut Context, bytes: &[u8]) {
        let Ok(html) = std::str::from_utf8(bytes) else {
            self.fail_detail("The paper text was not valid UTF-8.");
            return;
        };
        let document = kobo_doc::html::parse(html);
        if document.blocks.is_empty() {
            self.fail_detail("The response contained no readable paper text.");
            return;
        }
        self.fetched_html = Some(bytes.to_vec());
        let memory = self.place.take().unwrap_or_default();
        self.book.open(context, document, memory);
        if self
            .conversion
            .as_ref()
            .is_some_and(|conversion| conversion.truncated)
        {
            self.book.mark_truncated(true);
        }
        self.figures = self.book.missing_pictures().into_iter().collect();
        self.fetch_next_figure(context);
        if let Some(key) = self.opened_key.clone() {
            self.mark_opened(context, &key);
        }
        self.view = View::FullText;
        context.device().read_frontlight();
    }

    fn fetch_next_figure(&mut self, context: &mut Context) {
        if self.figure_task.is_some() {
            return;
        }
        let Some(key) = self.opened_key.clone() else {
            return;
        };
        while let Some(original) = self.figures.pop_front() {
            let Some(name) = original.strip_prefix("figures/") else {
                continue;
            };
            if !valid_figure(name) {
                continue;
            }
            let Some(url) = Self::bridge_url(&format!("/v1/items/{key}/figures/{name}")) else {
                return;
            };
            if let Some(task) = context.spawn(Task::Fetch {
                url,
                offset: 0,
                max_bytes: kobo_bookview::MAX_PICTURE_BYTES,
                credential: Some(Credential::bearer(BRIDGE_CREDENTIAL)),
                headers: Vec::new(),
            }) {
                self.figure_task = Some((task, original));
                return;
            }
            self.figures.push_front(original);
            return;
        }
        let _ = self.book.settle_pictures(context);
    }

    fn keep_document(&mut self, context: &mut Context) {
        let Some(key) = self.opened_key.clone() else {
            return;
        };
        if self.is_kept(&key) {
            return;
        }
        if self.document_upload.is_some() {
            self.trouble = Some("The offline copy is still being saved.".to_owned());
            return;
        }
        if self.library.len() >= MAX_KEPT {
            self.trouble =
                Some("Offline library full. Remove a paper before keeping another.".to_owned());
            return;
        }
        let Some(bytes) = self.fetched_html.clone() else {
            self.trouble = Some("Open the full text before keeping it offline.".to_owned());
            return;
        };
        let mut upload = ShelfUpload::new(document_blob(&key), bytes.clone());
        upload.start(context);
        self.document_upload = Some(upload);
        self.document_transfer = Some(Kept {
            key,
            title: compact(&self.opened_title, 160),
            creators: compact(&self.opened_creators, 256),
            bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
        });
    }

    fn discard_document(&mut self, context: &mut Context) {
        let Some(key) = self.opened_key.clone() else {
            return;
        };
        self.library.retain(|kept| kept.key != key);
        if let Some(documents) = &mut self.shelf_documents {
            let blob = document_blob(&key);
            documents.retain(|document| document != &blob);
        }
        context.shelf().remove(document_blob(&key));
        context.shelf().remove(memory_blob(&key));
        self.save_library(context);
    }

    fn load_document(&mut self, context: &mut Context, key: &str) {
        self.ask_memory(context, key);
        let mut download = ShelfDownload::new(document_blob(key)).at_most(DOCUMENT_BYTES as usize);
        download.start(context);
        self.document_loading = Some(download);
        self.view = View::Converting;
    }

    fn ask_memory(&mut self, context: &mut Context, key: &str) {
        self.place = None;
        let mut download =
            ShelfDownload::new(memory_blob(key)).at_most(kobo_sdk::MAX_SHELF_DOWNLOAD);
        download.start(context);
        self.memory_loading = Some((key.to_owned(), download));
    }

    fn save_memory(&mut self, context: &mut Context) {
        let Some((name, bytes)) = self.memory_payload() else {
            return;
        };
        if self.memory_upload.is_some() {
            self.pending_memory = Some((name, bytes));
            return;
        }
        self.pending_memory = None;
        self.start_memory_upload(context, name, bytes);
    }

    fn memory_payload(&self) -> Option<(String, Vec<u8>)> {
        let key = self.opened_key.as_ref()?;
        let memory = self.book.memory()?;
        Some((memory_blob(key), memory.encode()))
    }

    fn start_memory_upload(&mut self, context: &mut Context, name: String, bytes: Vec<u8>) {
        let mut upload = ShelfUpload::new(name.clone(), bytes.clone());
        upload.start(context);
        self.memory_upload = Some(upload);
        self.active_memory = Some((name, bytes));
    }

    fn retry_memory(&mut self, context: &mut Context) {
        if self.memory_upload.is_some() {
            self.trouble = Some("Reading memory is still being saved.".to_owned());
            return;
        }
        let Some((name, bytes)) = self.pending_memory.take() else {
            return;
        };
        self.trouble = None;
        self.start_memory_upload(context, name, bytes);
    }

    fn close_book(&mut self, context: &mut Context) {
        self.save_memory(context);
        self.book.close(context);
        self.figures.clear();
        if let Some((task, _)) = self.figure_task.take() {
            context.cancel(task);
        }
        self.place = None;
        self.memory_loading = None;
    }

    fn select_collection(&mut self, context: &mut Context, index: usize) {
        let Some(collection) = self.collections.get(index).cloned() else {
            return;
        };
        context
            .store()
            .save(SELECTED_KEY, encode_selection(&collection));
        self.selected = Some(collection);
        self.snapshot = Snapshot::default();
        self.fresh_snapshot = false;
        self.filtered.clear();
        self.snapshot_loading = None;
        self.start_snapshot_load(context);
        self.refresh(context);
    }

    fn start_snapshot_load(&mut self, context: &mut Context) {
        if self.snapshot_loading.is_some() {
            return;
        }
        let Some(collection) = self.selected.as_ref() else {
            return;
        };
        let key = collection.key.clone();
        let mut download = ShelfDownload::new(snapshot_blob(&key)).at_most(SNAPSHOT_BYTES);
        download.start(context);
        self.snapshot_loading = Some((key, download));
    }

    fn save_snapshot(&mut self, context: &mut Context, bytes: Vec<u8>) {
        let Some(collection) = self.selected.as_ref() else {
            return;
        };
        let mut upload = ShelfUpload::new(snapshot_blob(&collection.key), bytes);
        upload.start(context);
        self.snapshot_upload = Some(upload);
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        self.snapshot = snapshot;
        self.filtered = (0..self.snapshot.papers.len()).collect();
        self.list_page = 0;
    }

    fn took_snapshot_page(&mut self, context: &mut Context, start: usize, bytes: &[u8]) {
        let Some(mut page) = model::zotero_items(bytes) else {
            self.trouble = Some("Zotero returned an unreadable item page.".to_owned());
            return;
        };
        let page_was_full = model::zotero_rows(bytes) == Some(ITEMS_PER_PAGE);
        let room = model::MAX_ITEMS.saturating_sub(self.pending_snapshot.len());
        let over = page.len() > room;
        page.truncate(room);
        self.pending_snapshot.extend(page);
        if over || !page_was_full {
            self.finish_snapshot(context, over);
            return;
        }
        let Some(collection) = self.selected.as_ref().map(|one| one.key.clone()) else {
            return;
        };
        // Notes among the rows are not papers, so it is the papers that are
        // counted here and the rows that say where the next page starts.
        let next = start + ITEMS_PER_PAGE;
        if self.pending_snapshot.len() < model::MAX_ITEMS && next < model::MAX_ROWS {
            self.fetch_snapshot_page(context, &collection, next);
        } else {
            self.fetch_snapshot_end(context, &collection, next);
        }
    }

    fn took_detail(&mut self, context: &mut Context, bytes: &[u8]) {
        if let Some(detail) = model::zotero_detail(bytes) {
            let key = detail.paper.key.clone();
            self.opened_creators.clone_from(&detail.paper.creators);
            self.detail = Some(detail);
            self.fetch_zotero(
                context,
                &format!("/items/{key}/children?format=json&itemType=attachment&limit=100"),
                512 * 1024,
                Awaiting::DetailChildren,
            );
        } else {
            self.trouble = Some("The paper details were unreadable.".to_owned());
        }
    }

    /// An older Cobalt lets this app read the first rows only, and ask whether
    /// there is one more. The papers found so far are shown then.
    ///
    /// Gives whether that is what the refusal was about.
    fn stopped_short(&mut self, context: &mut Context, awaiting: Awaiting) -> bool {
        match awaiting {
            Awaiting::SnapshotPage(model::MAX_ITEMS..) => {
                if let Some(key) = self.selected.as_ref().map(|one| one.key.clone()) {
                    self.fetch_snapshot_end(context, &key, model::MAX_ITEMS);
                }
                true
            }
            Awaiting::SnapshotEnd(_) => {
                self.finish_snapshot(context, true);
                true
            }
            _ => false,
        }
    }

    fn finish_snapshot(&mut self, context: &mut Context, truncated: bool) {
        let Some(collection) = self.selected.as_ref() else {
            return;
        };
        self.pending_snapshot
            .sort_by(|left, right| right.date_added.cmp(&left.date_added));
        let revision = self
            .pending_snapshot
            .iter()
            .map(|paper| paper.version)
            .max()
            .unwrap_or_default()
            .to_string();
        let papers = std::mem::take(&mut self.pending_snapshot);
        let snapshot = Snapshot {
            collection_key: collection.key.clone(),
            revision,
            total: papers.len() + usize::from(truncated),
            truncated,
            papers,
        };
        let bytes = model::encode_snapshot(&snapshot);
        self.fresh_snapshot = true;
        self.apply_snapshot(snapshot);
        self.save_snapshot(context, bytes);
    }

    fn clear_search(&mut self) {
        self.phrase.clear();
        self.apply_search();
    }

    fn apply_search(&mut self) {
        let phrase = self.phrase.trim();
        self.filtered = self
            .snapshot
            .papers
            .iter()
            .enumerate()
            .filter_map(|(index, paper)| paper.searchable(phrase).then_some(index))
            .collect();
        self.list_page = 0;
    }

    fn is_kept(&self, key: &str) -> bool {
        self.library.iter().any(|kept| kept.key == key)
    }

    fn save_library(&mut self, context: &mut Context) {
        context
            .store()
            .save(LIBRARY_KEY, encode_library(&self.library));
    }

    fn reconcile_shelf(&mut self, context: &mut Context) {
        if !self.library_loaded {
            return;
        }
        let Some(documents) = self.shelf_documents.as_ref() else {
            return;
        };
        for document in documents {
            if !self
                .library
                .iter()
                .any(|kept| document_blob(&kept.key) == *document)
            {
                context.shelf().remove(document.clone());
            }
        }
        let before = self.library.len();
        self.library.retain(|kept| {
            let blob = document_blob(&kept.key);
            documents.iter().any(|document| document == &blob)
        });
        if self.library.len() != before {
            self.save_library(context);
        }
    }

    fn mark_opened(&mut self, context: &mut Context, key: &str) {
        self.last_opened = Some(key.to_owned());
        if !self.read_keys.iter().any(|read| read == key) {
            if self.read_keys.len() >= model::MAX_ITEMS {
                self.read_keys.remove(0);
            }
            self.read_keys.push(key.to_owned());
        }
        context.store().save(
            STATE_KEY,
            encode_reading_state(&self.read_keys, self.last_opened.as_deref()),
        );
    }

    fn toggle_read(&mut self, context: &mut Context) {
        let Some(key) = self.opened_key.as_ref() else {
            return;
        };
        if self.read_keys.iter().any(|read| read == key) {
            self.read_keys.retain(|read| read != key);
        } else {
            self.read_keys.push(key.clone());
        }
        context.store().save(
            STATE_KEY,
            encode_reading_state(&self.read_keys, self.last_opened.as_deref()),
        );
    }

    fn fail_detail(&mut self, message: &str) {
        self.trouble = Some(message.to_owned());
        self.view = View::Detail;
    }

    /// The first step of connecting. The runtime draws the digits; this
    /// screen is the computer route, which brings the ID and the key at
    /// once, then the field for an owner typing the ID here.
    ///
    /// Laid out as every connect screen is: what the owner needs to read
    /// first under the top bar, then where this is in connecting and the
    /// one command, with Check again directly under the command. Once a
    /// check has found nothing, Check again is the action of the banner that
    /// says so, and the button under the command goes, so it is offered
    /// once. Where the panel has no room, held sideways at the larger text
    /// sizes, the sentence over the command gives way first, then the
    /// field's hint, and Use phone moves into the top bar; the command and
    /// every control stay.
    fn setup_screen(&self, context: &Context) -> Screen {
        if self.user_entry.is_open() {
            return ScreenBuilder::new("zotero-reader-setup")
                .top_bar("Connect Zotero")
                .text_entry_with_hint(
                    &self.user_entry,
                    "Zotero user ID",
                    "The number beside your API key, not your username.",
                    "Continue",
                )
                .build();
        }
        if self.phone {
            return ScreenBuilder::new("zotero-reader-setup")
                .top_bar("Connect Zotero")
                .owns_back(true)
                .code(
                    KEYS_PAGE,
                    "Opens zotero.org/settings/keys, which shows your user ID.",
                )
                .bottom_action("zotero-user-id", "Enter user ID")
                .build();
        }
        let checked = self.trouble.as_deref() == Some(NO_ID_YET);
        let build = |shape: SetupShape| {
            let mut screen = ScreenBuilder::new("zotero-reader-setup").top_bar("Connect Zotero");
            if shape == SetupShape::Tight {
                screen = screen.top_bar_action("zotero-phone", "Use phone");
            }
            if let Some(trouble) = &self.trouble {
                screen = screen.banner(BannerLevel::Attention, trouble.clone());
                if checked {
                    screen = screen.banner_action("check-again", "Check again");
                }
            }
            screen = screen.steps(0, 3, STEPS);
            if shape == SetupShape::Full {
                screen = screen
                    .secondary("Run this on your computer. It asks for your user ID and API key.");
            }
            screen = screen.command("kobo connect zotero-reader");
            if !checked {
                screen = screen.outlined_button("check-again", "Check again");
            }
            screen = screen
                .field("zotero-user-id", &self.user_draft, "Numeric Zotero user ID")
                .field_label("Zotero user ID")
                .field_kind(FieldKind::Number);
            // A banner is what the owner needs to read while it is up, and the
            // hint gives up its line to it. The runtime's field says the same.
            if self.trouble.is_none() && shape != SetupShape::Tight {
                screen = screen.field_hint("The number shown beside your Zotero API key.");
            }
            if let Some(error) = &self.user_error {
                screen = screen.field_error(error);
            }
            if shape != SetupShape::Tight {
                screen = screen.outlined_button("zotero-phone", "Use phone");
            }
            screen.build()
        };
        let metrics = context.metrics();
        [SetupShape::Full, SetupShape::Short]
            .into_iter()
            .map(build)
            .find(|screen| {
                screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .issues
                    .is_empty()
            })
            .unwrap_or_else(|| build(SetupShape::Tight))
    }

    fn collections_screen(&self, context: &Context) -> Screen {
        let mut screen =
            ScreenBuilder::new("zotero-reader-collections").top_bar("Choose collection");
        // Choosing the first collection is the last step of connecting.
        if self.selected.is_none() {
            screen = screen.steps(2, 3, STEPS);
        }
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Attention, trouble.clone());
        }
        if self
            .task
            .is_some_and(|(_, awaiting)| awaiting == Awaiting::Collections)
        {
            return screen.activity("Reading Zotero collections", None).build();
        }
        if self.collections.is_empty() {
            // Under a failure the list is empty because nothing arrived, so
            // the banner says why and this does not call the library empty.
            let screen = if self.trouble.is_some() {
                screen.splash(
                    Some(Glyph::Folder),
                    "Collections not loaded",
                    "They show here once Zotero answers.",
                )
            } else {
                screen.empty_state("This Zotero library contains no collections.")
            };
            return screen
                .bottom_action_marked(REFRESH, "Try again", Glyph::Refresh)
                .build();
        }
        let rows: Vec<(String, String)> = self
            .collections
            .iter()
            .map(|collection| {
                // The collection's key is Zotero's own reference, not
                // something an owner reads, so only the current one is said.
                let summary = if self
                    .selected
                    .as_ref()
                    .is_some_and(|selected| selected.key == collection.key)
                {
                    "Current".to_owned()
                } else {
                    String::new()
                };
                (collection.name.clone(), summary)
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        let pages = context.paginate_rows_under(
            &borrowed,
            false,
            kobo_sdk::Position::AtTheFoot,
            &screen.clone().build(),
        );
        let page = self.collection_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        screen
            .rows(shown.iter().filter_map(|index| {
                let collection = self.collections.get(*index)?;
                Some((
                    format!("{COLLECTION}{index}"),
                    collection.name.clone(),
                    rows.get(*index)?.1.clone(),
                    RowLead::Icon(Glyph::Bookmark),
                ))
            }))
            .page_turns(LIST_BACK, LIST_NEXT)
            .page_position(page_number(page), page_total(pages.len()))
            .build()
    }

    fn feed_screen(&self, context: &Context) -> Screen {
        let title = self
            .selected
            .as_ref()
            .map_or("Stacks", |collection| collection.name.as_str());
        // A search narrows the list until it is cleared. It used to leave the
        // collection's name in the bar and no way back short of searching for
        // nothing, which the keyboard does not send. The bar names the search
        // now, and Back clears it rather than leaving the app.
        let searched = self.phrase.trim();
        let title = if searched.is_empty() {
            title.to_owned()
        } else {
            format!("\u{201c}{searched}\u{201d}")
        };
        let mut screen = ScreenBuilder::new("zotero-reader-feed")
            .top_bar(title)
            .owns_back(!searched.is_empty());
        let mut actions = vec![
            (REFRESH, "Refresh", Some(Glyph::Refresh)),
            (SEARCH, "Search", Some(Glyph::Search)),
        ];
        if self.pending_memory.is_some() && self.memory_upload.is_none() {
            actions.push((RETRY_MEMORY, "Retry position", Some(Glyph::Refresh)));
        }
        let phrase = self.phrase.trim();
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Attention, trouble.clone());
        } else if self.snapshot.truncated && phrase.is_empty() {
            screen = screen.banner(
                BannerLevel::Info,
                format!(
                    "Showing the newest {} items; this collection contains more.",
                    self.snapshot.papers.len()
                ),
            );
        } else if let Some(last) = self
            .last_opened
            .as_deref()
            .and_then(|key| self.snapshot.papers.iter().find(|paper| paper.key == key))
        {
            screen = screen.banner(BannerLevel::Info, format!("Last opened: {}", last.title));
        }
        if self.snapshot.papers.is_empty()
            && self.task.is_some_and(|(_, awaiting)| {
                matches!(
                    awaiting,
                    Awaiting::SnapshotPage(_) | Awaiting::SnapshotEnd(_)
                )
            })
        {
            return screen.skeleton(6).build();
        }
        if self.filtered.is_empty() {
            return screen
                .empty_state("No cached papers match this list or search.")
                .top_bar_glyph(CHANGE_COLLECTION, "Collections", Glyph::Folder)
                .top_bar_glyph(LIBRARY, "Offline", Glyph::Bookmark)
                .action_bar_marked(actions)
                .build();
        }
        let rows: Vec<(String, String)> = self
            .filtered
            .iter()
            .filter_map(|index| self.snapshot.papers.get(*index))
            .map(|paper| (paper.title.clone(), self.paper_summary(paper)))
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        // Notices consume the same space as rows, and ranked rows measure their
        // leading number column. Measuring either away hides the last paper.
        let pages = context.paginate_ranked_rows_under(
            &borrowed,
            true,
            u16::try_from(rows.len()).unwrap_or(u16::MAX),
            kobo_sdk::Position::AtTheFoot,
            &screen.clone().build(),
        );
        let page = self.list_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        screen = screen.rows(shown.iter().filter_map(|shown_index| {
            let paper_index = *self.filtered.get(*shown_index)?;
            let paper = self.snapshot.papers.get(paper_index)?;
            Some((
                format!("{PAPER}{paper_index}"),
                paper.title.clone(),
                self.paper_summary(paper),
                RowLead::Number(u16::try_from(*shown_index + 1).unwrap_or(u16::MAX)),
            ))
        }));
        screen
            .top_bar_glyph(CHANGE_COLLECTION, "Collections", Glyph::Folder)
            .top_bar_glyph(LIBRARY, "Offline", Glyph::Bookmark)
            .action_bar_marked(actions)
            .page_turns(LIST_BACK, LIST_NEXT)
            .page_position(page_number(page), page_total(pages.len()))
            .build()
    }

    fn search_screen(&self) -> Screen {
        ScreenBuilder::new("zotero-reader-search")
            .top_bar("Search cached papers")
            .text_entry(&self.search_entry, "Title, author, or tag", "Search")
            .build()
    }

    fn detail_screen(&self, context: &Context) -> Screen {
        let read = self
            .opened_key
            .as_ref()
            .is_some_and(|key| self.read_keys.iter().any(|read| read == key));
        let mut screen = ScreenBuilder::new("zotero-reader-detail")
            .top_bar(&self.opened_title)
            .top_bar_glyph(
                TOGGLE_READ,
                if read { "Mark unread" } else { "Mark read" },
                Glyph::Check,
            );
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Attention, trouble.clone());
        }
        // Only a page with nothing to show waits on the fetch; a kept paper
        // already has its details and its actions.
        if self.detail_body.is_empty()
            && self.task.is_some_and(|(_, awaiting)| {
                matches!(awaiting, Awaiting::Detail | Awaiting::DetailChildren)
            })
        {
            return screen.activity("Fetching paper details", None).build();
        }
        let has_pdf = self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.paper.has_pdf);
        let kept = self
            .opened_key
            .as_deref()
            .is_some_and(|key| self.is_kept(key));
        let mut actions = Vec::with_capacity(3);
        if has_pdf || kept {
            actions.push((
                FULL_TEXT,
                if kept {
                    "Open offline text"
                } else if Self::bridge_origin().is_some() {
                    "Convert stored PDF"
                } else {
                    "Open Zotero indexed text"
                },
                Some(Glyph::Book),
            ));
        }
        if kept {
            actions.push((DISCARD, "Remove offline", Some(Glyph::Trash)));
        } else if self.fetched_html.is_some() {
            actions.push((KEEP, "Keep offline", Some(Glyph::Download)));
        }
        if self.pending_memory.is_some() && self.memory_upload.is_none() {
            actions.push((RETRY_MEMORY, "Retry memory", Some(Glyph::Refresh)));
        }
        let has_actions = !actions.is_empty();
        screen = match actions.as_slice() {
            [] => screen,
            [(name, label, Some(glyph))] => screen.bottom_action_marked(*name, *label, *glyph),
            _ => screen.action_bar_marked(actions),
        };
        let pages = self.detail_pages(context, &screen.clone().build(), has_actions);
        let page = self.detail_page.min(pages.len().saturating_sub(1));
        for paragraph in pages.get(page).into_iter().flatten() {
            screen = screen.text(paragraph.clone());
        }
        screen
            .page_turns(READ_BACK, READ_NEXT)
            .page_position(page_number(page), page_total(pages.len()))
            .build()
    }

    fn detail_pages(
        &self,
        context: &Context,
        prefix: &Screen,
        has_actions: bool,
    ) -> Vec<Vec<String>> {
        // The SDK reserves a placed block on the first page. Reflow the
        // continuation below the same block so a recovery notice remains
        // accounted for on every page, without reaching into renderer internals.
        let text = self.detail_body.replace("\r\n", "\n").replace('\r', "\n");
        let mut remaining = text
            .split("\n\n")
            .enumerate()
            .map(|(index, text)| (u32::try_from(index).unwrap_or(u32::MAX), text.to_owned()))
            .collect::<Vec<_>>();
        let mut pages = Vec::new();
        while !remaining.is_empty() {
            let paragraphs = remaining
                .iter()
                .map(|(tag, text)| (*tag, 0, kobo_sdk::QuoteRole::Body, text.as_str()))
                .collect::<Vec<_>>();
            let mut measured = context
                .paginate_tagged_under(&paragraphs, has_actions, prefix)
                .into_iter();
            let Some(page) = measured.next() else { break };
            if page.is_empty() {
                break;
            }
            pages.push(page.into_iter().map(|(_, _, _, text)| text).collect());
            remaining.clear();
            // Rejoin only pieces of the same original paragraph. This keeps
            // paragraph gaps while retaining the SDK's wrapped continuation.
            for (tag, _, _, text) in measured.flatten() {
                if let Some((last_tag, last_text)) = remaining.last_mut() {
                    if *last_tag == tag {
                        last_text.push(' ');
                        last_text.push_str(&text);
                        continue;
                    }
                }
                remaining.push((tag, text));
            }
        }
        pages
    }

    fn converting_screen(&self) -> Screen {
        let text = if self.document_loading.is_some() {
            "Opening offline text"
        } else if self
            .task
            .is_some_and(|(_, awaiting)| awaiting == Awaiting::ZoteroFullText)
        {
            "Fetching Zotero indexed text"
        } else if self
            .task
            .is_some_and(|(_, awaiting)| awaiting == Awaiting::Document)
        {
            "Fetching converted text"
        } else {
            "Converting the stored PDF"
        };
        ScreenBuilder::new("zotero-reader-converting")
            .top_bar(&self.opened_title)
            .activity(text, None)
            .text(if Self::bridge_origin().is_some() {
                "The first bridge conversion can take several minutes."
            } else {
                "Direct mode uses Zotero's plain-text index; figures and document layout require the optional bridge."
            })
            .build()
    }

    fn full_text_screen(&self, context: &Context) -> Screen {
        self.book
            .screen(&self.opened_title)
            .unwrap_or_else(|| self.detail_screen(context))
    }

    fn library_screen(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("zotero-reader-library").top_bar("Offline papers");
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Attention, trouble.clone());
        }
        if self.library.is_empty() {
            screen = screen.empty_state("No paper text is kept on this reader yet.");
            if self.pending_memory.is_some() && self.memory_upload.is_none() {
                screen = screen.bottom_action_marked(
                    RETRY_MEMORY,
                    "Retry reading position",
                    Glyph::Refresh,
                );
            }
            return screen.build();
        }
        let rows: Vec<(String, String)> = self
            .library
            .iter()
            .map(|kept| {
                (
                    kept.title.clone(),
                    format!("{} · {} KB", kept.creators, kept.bytes / 1024),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        let retrying = self.pending_memory.is_some() && self.memory_upload.is_none();
        let pages = context.paginate_rows_under(
            &borrowed,
            retrying,
            kobo_sdk::Position::AtTheFoot,
            &screen.clone().build(),
        );
        let page = self.library_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        screen = screen
            .rows(shown.iter().filter_map(|index| {
                self.library.get(*index).map(|kept| {
                    (
                        format!("{KEPT}{index}"),
                        kept.title.clone(),
                        format!("{} · {} KB", kept.creators, kept.bytes / 1024),
                        RowLead::Icon(Glyph::Bookmark),
                    )
                })
            }))
            .page_turns(LIST_BACK, LIST_NEXT)
            .page_position(page_number(page), page_total(pages.len()));
        if self.pending_memory.is_some() && self.memory_upload.is_none() {
            screen =
                screen.bottom_action_marked(RETRY_MEMORY, "Retry reading position", Glyph::Refresh);
        }
        screen.build()
    }

    fn show(&mut self, context: &mut Context) {
        if self.credential_setup.is_open() {
            context.set_screen(self.credential_setup.screen("Stacks"));
            return;
        }
        let screen = match self.view {
            View::Setup => self.setup_screen(context),
            View::Collections => self.collections_screen(context),
            View::Feed => self.feed_screen(context),
            View::Search => self.search_screen(),
            View::Detail => self.detail_screen(context),
            View::Converting => self.converting_screen(),
            View::FullText => self.full_text_screen(context),
            View::Library => self.library_screen(context),
        };
        // The phone code is a page of setup, so Back from it returns to the
        // field rather than leaving the app.
        let own_back = !matches!(self.view, View::Setup | View::Feed)
            || (self.view == View::Setup && self.phone);
        context.set_screen(screen.with_own_back(own_back));
    }

    fn paper_summary(&self, paper: &model::Paper) -> String {
        let mut summary = paper.summary();
        if self.read_keys.iter().any(|key| key == &paper.key) {
            if !summary.is_empty() {
                summary.push_str(" · ");
            }
            summary.push_str("Read");
        }
        summary
    }

    fn turn(&mut self, context: &mut Context, forward: bool) {
        let screen = match self.view {
            View::Collections => self.collections_screen(context),
            View::Feed => self.feed_screen(context),
            View::Library => self.library_screen(context),
            View::Detail => self.detail_screen(context),
            _ => return,
        };
        let last = screen
            .page_turns
            .and_then(|turns| turns.position)
            .map_or(0, |(_, total)| usize::from(total).saturating_sub(1));
        let page = match self.view {
            View::Collections => &mut self.collection_page,
            View::Feed => &mut self.list_page,
            View::Library => &mut self.library_page,
            View::Detail => &mut self.detail_page,
            _ => return,
        };
        *page = if forward {
            (*page).min(last).saturating_add(1).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
        self.show(context);
    }

    fn back(&mut self, context: &mut Context) {
        match self.view {
            View::Collections => {
                self.view = if self.selected.is_some() {
                    View::Feed
                } else {
                    View::Setup
                };
            }
            View::Search | View::Library => self.view = View::Feed,
            View::Detail => {
                self.view = if self.from_library {
                    View::Library
                } else {
                    View::Feed
                }
            }
            View::Converting => {
                if let Some((task, _)) = self.task.take() {
                    context.cancel(task);
                }
                self.document_loading = None;
                self.memory_loading = None;
                self.view = View::Detail;
            }
            View::FullText => {
                self.close_book(context);
                self.view = if self.from_library {
                    View::Library
                } else {
                    View::Detail
                };
            }
            // Back from a searched list is the whole list.
            View::Feed if !self.phrase.trim().is_empty() => self.clear_search(),
            View::Feed | View::Setup => return,
        }
        self.show(context);
    }
}

impl KoboApp for ReadingList {
    /// Zotero's mark is red. The bar takes the same colour so the shelf reads
    /// as the reader's Zotero library.
    fn accent(&self) -> Option<kobo_sdk::Accent> {
        Some(kobo_sdk::Accent::Cobalt)
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.returned(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.returned(context);
    }

    fn on_start(&mut self, context: &mut Context) {
        self.credential_setup = key_setup(false);
        context.store().load(USER_ID_KEY);
        context.store().load(SELECTED_KEY);
        context.store().load(LIBRARY_KEY);
        context.store().load(STATE_KEY);
        context.shelf().list();
        self.show(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.credential_setup.is_open() {
            if let Some(event) = self.credential_setup.on_action(context, action) {
                if event == CredentialEvent::Cancelled {
                    self.credential_retry = None;
                }
                self.show(context);
            }
            return;
        }
        if self.view == View::Setup && action == action_id("check-again") {
            self.trouble = None;
            self.checking = true;
            context.store().load(USER_ID_KEY);
            return;
        }
        if self.view == View::Setup {
            if let Some(typing) = self.user_entry.handle(action) {
                if let Typing::Submitted(user_id) = typing {
                    if valid_user_id(&user_id) {
                        context
                            .store()
                            .save(USER_ID_KEY, user_id.as_bytes().to_vec());
                        self.user_id = Some(user_id);
                        self.user_draft.clear();
                        self.user_error = None;
                        self.trouble = None;
                        self.fetch_collections(context);
                    } else {
                        self.user_draft = user_id;
                        self.user_error = Some(
                            "The Zotero user ID must contain only digits and is not your username."
                                .to_owned(),
                        );
                    }
                }
                self.show(context);
                return;
            }
            if action == action_id("zotero-user-id") {
                self.phone = false;
                self.user_entry = TextEntry::new().numeric();
                self.user_entry.open_with(&self.user_draft);
                self.show(context);
                return;
            }
            if action == action_id("zotero-phone") {
                self.phone = true;
                self.show(context);
                return;
            }
            if self.phone && action == ActionId::BACK {
                self.phone = false;
                self.show(context);
                return;
            }
        }
        if self.view == View::Search {
            match self.search_entry.handle(action) {
                Some(Typing::Submitted(phrase)) => {
                    self.phrase = phrase;
                    self.apply_search();
                    self.view = View::Feed;
                    self.show(context);
                    return;
                }
                Some(Typing::Cancelled) => {
                    self.view = View::Feed;
                    self.show(context);
                    return;
                }
                Some(_) => {
                    self.show(context);
                    return;
                }
                None => {}
            }
        }
        if self.view == View::FullText {
            if let Some(outcome) = self.book.act(context, action) {
                match outcome {
                    Outcome::Close => self.back(context),
                    Outcome::Light(level) => context.device().set_frontlight(level),
                    Outcome::Save => self.save_memory(context),
                    Outcome::Elsewhere | Outcome::Repaint => self.show(context),
                }
                return;
            }
        }
        if action == ActionId::BACK {
            self.back(context);
            return;
        }
        if action == action_id(REFRESH) {
            if self.view == View::Collections {
                self.fetch_collections(context);
            } else {
                self.refresh(context);
            }
            self.show(context);
            return;
        }
        if action == action_id(SEARCH) {
            self.search_entry.open();
            self.view = View::Search;
            self.show(context);
            return;
        }
        if action == action_id(LIBRARY) {
            self.trouble = None;
            self.view = View::Library;
            self.library_page = 0;
            self.show(context);
            return;
        }
        if action == action_id(CHANGE_COLLECTION) {
            self.fetch_collections(context);
            self.show(context);
            return;
        }
        if action == action_id(FULL_TEXT) {
            self.start_conversion(context);
            self.show(context);
            return;
        }
        if action == action_id(KEEP) {
            self.keep_document(context);
            self.show(context);
            return;
        }
        if action == action_id(DISCARD) {
            self.discard_document(context);
            self.show(context);
            return;
        }
        if action == action_id(TOGGLE_READ) {
            self.toggle_read(context);
            self.show(context);
            return;
        }
        if action == action_id(RETRY_MEMORY) {
            self.retry_memory(context);
            self.show(context);
            return;
        }
        if action == action_id(LIST_BACK) || action == action_id(READ_BACK) {
            self.turn(context, false);
            return;
        }
        if action == action_id(LIST_NEXT) || action == action_id(READ_NEXT) {
            self.turn(context, true);
            return;
        }
        for index in 0..self.collections.len() {
            if action == action_id(&format!("{COLLECTION}{index}")) {
                self.select_collection(context, index);
                self.show(context);
                return;
            }
        }
        for index in 0..self.snapshot.papers.len() {
            if action == action_id(&format!("{PAPER}{index}")) {
                self.open_paper(context, index);
                self.show(context);
                return;
            }
        }
        for index in 0..self.library.len() {
            if action == action_id(&format!("{KEPT}{index}")) {
                if self.memory_upload.is_some() || self.pending_memory.is_some() {
                    self.trouble = Some(
                        "Finish or retry the pending reading-memory save before opening another paper."
                            .to_owned(),
                    );
                    self.show(context);
                    return;
                }
                let Some(kept) = self.library.get(index).cloned() else {
                    return;
                };
                self.close_book(context);
                self.reset_item_content();
                self.opened_key = Some(kept.key.clone());
                self.opened_title = kept.title;
                self.opened_creators = kept.creators;
                self.from_library = true;
                self.detail = None;
                self.detail_page = 0;
                let year = self
                    .snapshot
                    .papers
                    .iter()
                    .find(|paper| paper.key == kept.key)
                    .map(|paper| paper.year.as_str())
                    .unwrap_or_default();
                self.detail_body = kept_detail_text(&self.opened_creators, year);
                self.view = View::Detail;
                self.show(context);
                return;
            }
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if let Some(event) = self.credential_setup.on_device_result(&request, &result) {
            if event == CredentialEvent::Saved {
                self.trouble = None;
                if let Some(awaiting) = self.credential_retry.take() {
                    self.retry_zotero(context, awaiting);
                }
            }
            self.show(context);
            return;
        }
        if let kobo_sdk::DeviceResult::Frontlight { percent } = result {
            if self.book.took_light(percent) {
                self.show(context);
            }
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        match self.book.woke(context, task, &outcome) {
            Step::Elsewhere => {}
            Step::Quiet => return,
            Step::Repaint => {
                self.show(context);
                return;
            }
        }
        if let Some((_, name)) = self.figure_task.take_if(|(figure, _)| *figure == task) {
            if let TaskOutcome::Completed(bytes) = &outcome {
                self.book.provide_picture(&name, bytes.clone());
            }
            self.fetch_next_figure(context);
            self.show(context);
            return;
        }
        let Some((waiting, awaiting)) = self.task else {
            return;
        };
        if waiting != task {
            return;
        }
        self.task = None;
        if matches!(outcome, TaskOutcome::Failed(TaskError::Denied))
            && self.stopped_short(context, awaiting)
        {
            self.show(context);
            return;
        }
        match outcome {
            TaskOutcome::Completed(bytes) => match awaiting {
                Awaiting::Collections => {
                    if let Some(collections) = model::zotero_collections(&bytes) {
                        self.collections = collections;
                        if self.collections.len() == 1 && self.selected.is_none() {
                            self.select_collection(context, 0);
                        }
                    } else {
                        self.trouble = Some("The collection list was unreadable.".to_owned());
                    }
                }
                Awaiting::SnapshotPage(start) => self.took_snapshot_page(context, start, &bytes),
                Awaiting::SnapshotEnd(_) => {
                    self.finish_snapshot(context, model::zotero_rows(&bytes) != Some(0));
                }
                Awaiting::Detail => self.took_detail(context, &bytes),
                Awaiting::DetailChildren => {
                    if let Ok(attachment) = model::zotero_pdf_attachment(&bytes) {
                        self.attachment = attachment;
                        if let Some(detail) = &mut self.detail {
                            detail.paper.has_pdf = self.attachment.is_some();
                            self.detail_body = detail_text(detail);
                        }
                    } else {
                        self.trouble =
                            Some("The Zotero attachment list was unreadable.".to_owned());
                    }
                }
                Awaiting::ZoteroFullText => self.took_zotero_fulltext(context, &bytes),
                Awaiting::StartConversion | Awaiting::PollConversion => {
                    self.took_conversion(context, &bytes);
                }
                Awaiting::PollWait => self.poll_conversion(context),
                Awaiting::Document => self.took_document(context, &bytes),
            },
            TaskOutcome::Failed(error) => {
                let missing_direct_credential = error == TaskError::NoCredential
                    && !matches!(
                        awaiting,
                        Awaiting::StartConversion | Awaiting::PollConversion | Awaiting::Document
                    );
                let cached = !self.snapshot.papers.is_empty() || !self.library.is_empty();
                self.trouble = Some(explain_failure(awaiting, error, cached));
                if missing_direct_credential {
                    self.credential_retry = Some(awaiting);
                    // The first collection list is where a new connection
                    // learns it has no key yet, so that is step two of it.
                    self.credential_setup =
                        key_setup(awaiting == Awaiting::Collections && self.selected.is_none());
                    self.credential_setup.open();
                }
                if matches!(
                    awaiting,
                    Awaiting::StartConversion
                        | Awaiting::PollConversion
                        | Awaiting::Document
                        | Awaiting::ZoteroFullText
                ) {
                    self.view = View::Detail;
                }
            }
            TaskOutcome::Cancelled => {}
        }
        self.show(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let Some((_, download)) = &mut self.snapshot_loading {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let (key, download) = self.snapshot_loading.take().expect("snapshot load");
                    let bytes = download.take();
                    if !self.fresh_snapshot {
                        if let Some(snapshot) = model::snapshot(&bytes) {
                            if snapshot.collection_key == key
                                && self.selected.as_ref().map(|one| one.key.as_str())
                                    == Some(key.as_str())
                            {
                                self.apply_snapshot(snapshot);
                                self.view = View::Feed;
                            }
                        }
                    }
                }
                ShelfProgress::Failed(_) => self.snapshot_loading = None,
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(download) = &mut self.document_loading {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let bytes = self.document_loading.take().expect("document load").take();
                    self.took_document(context, &bytes);
                }
                ShelfProgress::Failed(error) => {
                    self.document_loading = None;
                    if error == StoreError::Missing {
                        if let Some(key) = self.opened_key.as_deref() {
                            self.library.retain(|kept| kept.key != key);
                            self.save_library(context);
                        }
                        self.fail_detail(
                            "The interrupted offline copy was removed. Convert or keep it again.",
                        );
                    } else {
                        self.fail_detail("The offline text could not be read from storage.");
                    }
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some((_, download)) = &mut self.memory_loading {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let (key, download) = self.memory_loading.take().expect("memory load");
                    if self.opened_key.as_deref() == Some(key.as_str()) {
                        let memory = Memory::decode(&download.take());
                        if !self.book.restore(context, memory.clone()) {
                            self.place = Some(memory);
                        }
                    }
                }
                ShelfProgress::Failed(error) => {
                    self.memory_loading = None;
                    if error == StoreError::Missing {
                        self.place = Some(Memory::default());
                    } else {
                        self.trouble = Some(
                            "Reading position and annotations could not be loaded.".to_owned(),
                        );
                    }
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(upload) = &mut self.snapshot_upload {
            match upload.advance(context, &result) {
                ShelfProgress::Done | ShelfProgress::Failed(_) => self.snapshot_upload = None,
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(upload) = &mut self.document_upload {
            match upload.advance(context, &result) {
                ShelfProgress::Done => {
                    self.document_upload = None;
                    if let Some(kept) = self.document_transfer.take() {
                        if let Some(documents) = &mut self.shelf_documents {
                            let blob = document_blob(&kept.key);
                            if !documents.iter().any(|document| document == &blob) {
                                documents.push(blob);
                            }
                        }
                        self.library.insert(0, kept);
                        self.save_library(context);
                    }
                }
                ShelfProgress::Failed(_) => {
                    self.document_upload = None;
                    self.document_transfer = None;
                    self.trouble = Some("The paper text could not be kept.".to_owned());
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(upload) = &mut self.memory_upload {
            match upload.advance(context, &result) {
                ShelfProgress::Done => {
                    self.memory_upload = None;
                    self.active_memory = None;
                    if let Some((name, bytes)) = self.pending_memory.take() {
                        self.start_memory_upload(context, name, bytes);
                    }
                }
                ShelfProgress::Failed(error) => {
                    self.memory_upload = None;
                    if self.pending_memory.is_none() {
                        self.pending_memory = self.active_memory.take();
                    } else {
                        self.active_memory = None;
                    }
                    self.trouble = Some(format!(
                        "Reading position and annotations are not saved ({error}). Use Retry position below."
                    ));
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let StoreResult::Loaded { key, value } = result {
            if key == USER_ID_KEY {
                let loaded = value
                    .as_deref()
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .map(str::trim)
                    .filter(|user_id| valid_user_id(user_id))
                    .map(str::to_owned);
                let checking = std::mem::take(&mut self.checking);
                if self.config_loaded & USER_ID_LOADED == 0 {
                    self.user_id = loaded;
                    self.config_loaded |= USER_ID_LOADED;
                    self.begin_after_config(context);
                } else if self.view == View::Setup {
                    // The ID may have arrived from `kobo connect zotero-reader`
                    // while setup was on screen. A reload anywhere else
                    // changes nothing.
                    if loaded.is_some() {
                        self.user_id = loaded;
                        self.trouble = None;
                        self.user_draft.clear();
                        self.user_error = None;
                        self.phone = false;
                        self.fetch_collections(context);
                    } else if checking {
                        self.trouble = Some(NO_ID_YET.to_owned());
                    }
                }
            } else if key == SELECTED_KEY {
                self.selected = value.as_deref().and_then(decode_selection);
                self.config_loaded |= SELECTION_LOADED;
                self.begin_after_config(context);
            } else if key == LIBRARY_KEY {
                self.library = value.as_deref().map(decode_library).unwrap_or_default();
                self.library_loaded = true;
                self.reconcile_shelf(context);
            } else if key == STATE_KEY {
                (self.read_keys, self.last_opened) = value
                    .as_deref()
                    .map(decode_reading_state)
                    .unwrap_or_default();
            }
        } else if let StoreResult::Shelf(blobs) = result {
            self.shelf_documents = Some(
                blobs
                    .into_iter()
                    .filter_map(|(name, _)| {
                        let valid = name.strip_prefix("document.").is_some_and(valid_key);
                        valid.then_some(name)
                    })
                    .collect(),
            );
            self.reconcile_shelf(context);
        }
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.save_memory(context);
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.save_memory(context);
    }

    fn on_exit(&mut self, context: &mut Context) {
        // Exit callbacks cannot wait for chunked Shelf replies. Reading
        // actions, close, background, and suspend start persistence while the
        // event loop is still available to complete it.
        self.book.close(context);
    }
}

/// The paper's facts and abstract, a paragraph each.
///
/// Paragraphs are what the page is cut by, at blank lines. The facts were
/// joined by single line breaks, which the page reads as spaces, so the
/// authors, venue, year, DOI and source ran on as one sentence.
fn detail_text(detail: &Detail) -> String {
    let mut paragraphs = Vec::new();
    if !detail.authors.is_empty() {
        paragraphs.push(detail.authors.join(", "));
    }
    let mut facts = Vec::new();
    if !detail.venue.is_empty() {
        facts.push(detail.venue.clone());
    }
    if !detail.paper.year.is_empty() {
        facts.push(detail.paper.year.clone());
    }
    if !detail.doi.is_empty() {
        facts.push(format!("DOI {}", detail.doi));
    }
    if !facts.is_empty() {
        paragraphs.push(facts.join(" · "));
    }
    if !detail.url.is_empty() {
        paragraphs.push(format!("Source {}", detail.url));
    }
    if detail.abstract_text.is_empty() {
        paragraphs.push("No abstract is stored for this item.".to_owned());
    } else {
        paragraphs.push(detail.abstract_text.clone());
    }
    paragraphs.join("\n\n")
}

/// What the detail page says of a kept paper before, or without, the network:
/// the authors and year the reader already holds, laid out as [`detail_text`]
/// lays them out, and that the text is here.
fn kept_detail_text(creators: &str, year: &str) -> String {
    [
        creators,
        year,
        "This paper text is kept for offline reading.",
    ]
    .into_iter()
    .filter(|paragraph| !paragraph.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn encode_selection(collection: &Collection) -> Vec<u8> {
    format!("{}\t{}", collection.key, compact(&collection.name, 160)).into_bytes()
}

fn decode_selection(bytes: &[u8]) -> Option<Collection> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (key, name) = text.split_once('\t')?;
    if !valid_key(key) || name.is_empty() {
        return None;
    }
    Some(Collection {
        key: key.to_owned(),
        name: compact(name, 160),
    })
}

fn encode_library(library: &[Kept]) -> Vec<u8> {
    let mut text = String::new();
    for kept in library.iter().take(MAX_KEPT) {
        let _ = writeln!(
            text,
            "{}\t{}\t{}\t{}",
            kept.key,
            kept.bytes,
            compact(&kept.title, 160),
            compact(&kept.creators, 256)
        );
    }
    text.into_bytes()
}

fn decode_library(bytes: &[u8]) -> Vec<Kept> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    text.lines()
        .take(MAX_KEPT)
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let key = fields.next()?;
            let bytes = fields.next()?.parse().ok()?;
            let title = fields.next()?;
            let creators = fields.next().unwrap_or_default();
            valid_key(key).then(|| Kept {
                key: key.to_owned(),
                title: compact(title, 160),
                creators: compact(creators, 256),
                bytes,
            })
        })
        .collect()
}

fn encode_reading_state(read_keys: &[String], last_opened: Option<&str>) -> Vec<u8> {
    let mut text = format!("last\t{}\n", last_opened.unwrap_or_default());
    for key in read_keys
        .iter()
        .filter(|key| valid_key(key))
        .take(model::MAX_ITEMS)
    {
        let _ = writeln!(text, "read\t{key}");
    }
    text.into_bytes()
}

fn decode_reading_state(bytes: &[u8]) -> (Vec<String>, Option<String>) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (Vec::new(), None);
    };
    let mut read = Vec::new();
    let mut last = None;
    for line in text.lines().take(model::MAX_ITEMS + 1) {
        let Some((kind, key)) = line.split_once('\t') else {
            continue;
        };
        if !valid_key(key) {
            continue;
        }
        match kind {
            "last" => last = Some(key.to_owned()),
            "read" if !read.iter().any(|existing| existing == key) => read.push(key.to_owned()),
            _ => {}
        }
    }
    (read, last)
}

fn document_blob(key: &str) -> String {
    format!("document.{}", key.to_ascii_lowercase())
}

fn snapshot_blob(collection_key: &str) -> String {
    format!("snapshot.{}", collection_key.to_ascii_lowercase())
}

fn memory_blob(key: &str) -> String {
    format!("memory.{}", key.to_ascii_lowercase())
}

fn compact(text: &str, maximum: usize) -> String {
    text.replace(['\t', '\r', '\n'], " ")
        .chars()
        .take(maximum)
        .collect()
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 32 && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn valid_user_id(user_id: &str) -> bool {
    !user_id.is_empty() && user_id.len() <= 20 && user_id.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_figure(name: &str) -> bool {
    let Some(number_and_extension) = name.strip_prefix("figure-") else {
        return false;
    };
    let Some((number, extension)) = number_and_extension.split_once('.') else {
        return false;
    };
    number.len() == 3
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(extension, "png" | "jpg")
}

fn valid_origin(origin: &str) -> bool {
    let Some(host) = origin.strip_prefix("https://") else {
        return false;
    };
    !host.is_empty()
        && !host.contains(['/', '?', '#', '@', ':'])
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

/// What a failed request means, said for the service it went to.
///
/// "Cached papers are still available" is said only when there are some: on
/// first run, offline, it promised papers that were never fetched.
fn explain_failure(awaiting: Awaiting, error: TaskError, cached: bool) -> String {
    let offline = if cached {
        "This reader is not on Wi-Fi. Cached papers are still available."
    } else {
        "This reader is not on Wi-Fi. Join Wi-Fi and try again."
    };
    let conversion_service = matches!(
        awaiting,
        Awaiting::StartConversion | Awaiting::PollConversion | Awaiting::Document
    );
    if conversion_service {
        return match error {
            TaskError::NoCredential => {
                "Install the conversion-service token with: kobo secret set zotero-bridge."
                    .to_owned()
            }
            TaskError::Offline => offline.to_owned(),
            TaskError::Denied => {
                "Stacks is not allowed to reach the conversion service.".to_owned()
            }
            TaskError::Unauthorized => "The conversion service rejected its credential.".to_owned(),
            TaskError::TooLarge => {
                "The conversion service response exceeded the app's safety limit.".to_owned()
            }
            TaskError::TimedOut => "The conversion service took too long to answer.".to_owned(),
            TaskError::NotFound => "The requested conversion is no longer available.".to_owned(),
            TaskError::Unreachable => "The conversion service could not be reached.".to_owned(),
            TaskError::RateLimited(_) => {
                "The conversion service asked this reader to slow down.".to_owned()
            }
        };
    }

    match error {
        TaskError::NotFound if awaiting == Awaiting::ZoteroFullText => {
            "Zotero has no text for this PDF yet. Open it once in Zotero on your computer and sync."
                .to_owned()
        }
        TaskError::NotFound => "The requested Zotero item is no longer available.".to_owned(),
        TaskError::TooLarge => "The Zotero response exceeded the app's safety limit.".to_owned(),
        TaskError::Offline => offline.to_owned(),
        error => {
            kobo_sdk::failure::Service::new("Zotero")
                .fixed_by("Run kobo connect zotero-reader on your computer.")
                .explain(error)
                .message
        }
    }
}

fn page_number(index: usize) -> u16 {
    u16::try_from(index + 1).unwrap_or(u16::MAX)
}

fn page_total(pages: usize) -> u16 {
    u16::try_from(pages.max(1)).unwrap_or(u16::MAX)
}

fn main() -> ExitCode {
    match kobo_sdk::run("zotero-reader", ReadingList::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zotero-reader: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::model::{Detail, Paper, Snapshot};
    use super::{
        decode_library, decode_reading_state, decode_selection, encode_library,
        encode_reading_state, encode_selection, valid_figure, valid_origin, valid_user_id,
        Attachment, Awaiting, Collection, Kept, ReadingList,
    };
    use kobo_sdk::credentials::CredentialSetup;
    use kobo_sdk::{
        action_id, AppRunner, Command, Context, Credential, DeviceResult, ShelfUpload, StoreError,
        StoreResult, Task, TaskError, TaskId, TaskOutcome,
    };

    fn text_size_metrics() -> impl Iterator<Item = kobo_sdk::DisplayMetrics> {
        let mut smallest = kobo_sdk::CLARA_BW_METRICS;
        while let Some(scale) = smallest.text_scale.smaller() {
            smallest.text_scale = scale;
        }
        std::iter::successors(Some(smallest), |metrics| {
            Some(kobo_sdk::DisplayMetrics {
                text_scale: metrics.text_scale.larger()?,
                ..*metrics
            })
        })
    }

    #[test]
    fn setup_instructions_and_invalid_id_recovery_fit_every_text_size() {
        // Elipsa font DPI is exercised in a separate native profile process.
        for (width, height) in [(1072, 1448), (1448, 1072), (1264, 1680), (1680, 1264)] {
            for mut metrics in text_size_metrics() {
                metrics.width = width;
                metrics.height = height;
                let text_scale = metrics.text_scale;
                let runner = AppRunner::with_metrics(ReadingList::default(), metrics);
                let refused =
                    "The Zotero user ID must contain only digits and is not your username.";
                for (trouble, user_error, phone) in [
                    (None, None, false),
                    (None, Some(refused.to_owned()), false),
                    (Some(super::NO_ID_YET.to_owned()), None, false),
                    (None, None, true),
                ] {
                    let app = ReadingList {
                        trouble,
                        user_error,
                        user_draft: "readerjane".to_owned(),
                        phone,
                        ..ReadingList::default()
                    };
                    let screen = app.setup_screen(&runner.context()).with_own_back(phone);
                    let diagnostics =
                        screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{text_scale:?} {width}x{height} phone {phone}: {:?}",
                        diagnostics.issues
                    );
                    assert!(diagnostics
                        .layout
                        .rect_of_action(action_id("zotero-user-id"))
                        .is_some());
                    if phone {
                        continue;
                    }
                    let text = diagnostics
                        .layout
                        .nodes
                        .iter()
                        .flat_map(|node| &node.text_lines)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ");
                    // The command is set with non-breaking hyphens.
                    assert!(
                        text.replace('\u{2011}', "-")
                            .contains("kobo connect zotero-reader"),
                        "the computer route must not be clipped: {text}"
                    );
                    for action in ["check-again", "zotero-phone"] {
                        assert!(
                            diagnostics
                                .layout
                                .rect_of_action(action_id(action))
                                .is_some(),
                            "{text_scale:?} {width}x{height}: {action}"
                        );
                    }
                }
            }
        }
    }

    /// Where each part of the connect screen is drawn, in reading order.
    fn connect_order(screen: &kobo_sdk::Screen) -> Vec<&'static str> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Banner { .. } => Some("banner"),
                kobo_sdk::Node::Steps { .. } => Some("steps"),
                kobo_sdk::Node::Quote { .. } => Some("command"),
                kobo_sdk::Node::Button {
                    action,
                    emphasis: kobo_sdk::Emphasis::Outlined,
                    ..
                } if *action == action_id("check-again") => Some("check again"),
                kobo_sdk::Node::Field { .. } => Some("field"),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_connect_screen_reads_banner_then_command_then_check_again_with_nothing_in_the_bar() {
        let context = AppRunner::new(ReadingList::default()).context();
        let first = ReadingList::default().setup_screen(&context);
        assert_eq!(
            connect_order(&first),
            ["steps", "command", "check again", "field"],
            "{first:?}"
        );
        assert!(first
            .top_bar
            .as_ref()
            .is_some_and(|bar| bar.actions.is_empty()));
        let checked = ReadingList {
            trouble: Some(super::NO_ID_YET.to_owned()),
            ..ReadingList::default()
        }
        .setup_screen(&context);
        assert_eq!(
            connect_order(&checked),
            ["banner", "steps", "command", "field"],
            "Check again moves onto the banner: {checked:?}"
        );
    }

    #[test]
    fn paper_and_collection_pages_reserve_room_for_notices_and_recovery() {
        for metrics in text_size_metrics() {
            let text_scale = metrics.text_scale;
            let context = AppRunner::with_metrics(ReadingList::default(), metrics).context();
            let mut app = ReadingList::default();
            app.collections = (0..12)
                .map(|index| Collection {
                    key: format!("COLL{index:04}"),
                    name: format!("Research collection {index}"),
                })
                .collect();
            app.selected = app.collections.first().cloned();
            app.snapshot.papers = (0..12).map(|index| Paper {
                key:format!("PAPER{index:04}"),
                title:format!("Paper {index}: A study of river measurements collected over several seasons"),
                creators:"Ada Lovelace and Grace Hopper".into(),
                year:"2026".into(),
                ..Paper::default()
            }).collect();
            app.filtered = (0..12).collect();
            app.library = app
                .snapshot
                .papers
                .iter()
                .map(|paper| Kept {
                    key: paper.key.clone(),
                    title: paper.title.clone(),
                    creators: paper.creators.clone(),
                    bytes: 4096,
                })
                .collect();
            app.last_opened = Some("PAPER0000".into());
            for failed in [false, true] {
                app.trouble = failed.then(|| {
                    "Zotero could not be reached. Cached papers are still available.".into()
                });
                app.pending_memory = failed.then(|| ("memory.PAPER0000".into(), vec![1]));
                for (view, prefix) in [
                    (super::View::Collections, super::COLLECTION),
                    (super::View::Feed, super::PAPER),
                    (super::View::Library, super::KEPT),
                ] {
                    app.view = view;
                    app.collection_page = 0;
                    app.list_page = 0;
                    app.library_page = 0;
                    let build = |app: &ReadingList| match view {
                        super::View::Collections => app.collections_screen(&context),
                        super::View::Feed => app.feed_screen(&context),
                        super::View::Library => app.library_screen(&context),
                        _ => unreachable!(),
                    };
                    let total = build(&app)
                        .page_turns
                        .and_then(|turns| turns.position)
                        .unwrap()
                        .1;
                    let mut seen = vec![0; 12];
                    for page in 0..usize::from(total) {
                        app.collection_page = page;
                        app.list_page = page;
                        app.library_page = page;
                        let diagnostics =
                            build(&app).diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
                        assert!(
                            diagnostics.issues.is_empty(),
                            "{text_scale:?}, {view:?}, failed={failed}, page={page}: {:?}",
                            diagnostics.issues
                        );
                        for (index, count) in seen.iter_mut().enumerate() {
                            let action = action_id(&format!("{prefix}{index}"));
                            if let Some(rect) = diagnostics.layout.rect_of_action(action) {
                                assert_eq!(
                                    diagnostics.layout.hit_test(
                                        rect.x + rect.width / 2,
                                        rect.y + rect.height / 2
                                    ),
                                    Some(action)
                                );
                                *count += 1;
                            }
                        }
                    }
                    assert_eq!(
                        seen,
                        vec![1; 12],
                        "each original item must appear once across its pages"
                    );
                }
            }
        }
    }

    #[test]
    fn long_detail_text_fits_beneath_recovery_notices_without_losing_words() {
        for metrics in text_size_metrics() {
            let text_scale = metrics.text_scale;
            let mut context = AppRunner::with_metrics(ReadingList::default(), metrics).context();
            let body = "The researchers measured the river throughout the year and compared the rainfall with the surrounding fields. ".repeat(20);
            let mut app = ReadingList {
                view: super::View::Detail,
                opened_title: "River measurements".into(),
                detail_body: body.clone(),
                detail: Some(Detail {
                    paper: Paper {
                        has_pdf: true,
                        ..Paper::default()
                    },
                    ..Detail::default()
                }),
                ..ReadingList::default()
            };
            for failed in [false, true] {
                app.trouble = failed
                    .then(|| "Zotero could not be reached. Try opening the text again.".into());
                app.detail_page = 0;
                let total = app
                    .detail_screen(&context)
                    .page_turns
                    .and_then(|turns| turns.position)
                    .unwrap()
                    .1;
                let mut drawn = Vec::new();
                for page in 0..usize::from(total) {
                    app.detail_page = page;
                    let screen = app.detail_screen(&context);
                    let diagnostics =
                        screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{text_scale:?}, failed={failed}, page={page}: {:?}",
                        diagnostics.issues
                    );
                    for node in &screen.nodes {
                        if let kobo_sdk::Node::Text { text, .. } = node {
                            drawn.extend(text.split_whitespace().map(str::to_owned));
                        }
                    }
                }
                assert_eq!(drawn, body.split_whitespace().collect::<Vec<_>>());
                for _ in 0..3 {
                    app.turn(&mut context, true);
                }
                assert_eq!(app.detail_page, usize::from(total) - 1);
                app.turn(&mut context, false);
                assert_eq!(app.detail_page, usize::from(total).saturating_sub(2));
            }
        }
    }

    #[test]
    fn a_missing_zotero_key_opens_attended_or_cli_setup() {
        let task = TaskId(7);
        let mut runner = AppRunner::new(ReadingList {
            user_id: Some("12345".to_owned()),
            task: Some((task, Awaiting::Collections)),
            credential_setup: CredentialSetup::new("zotero", "Zotero"),
            ..ReadingList::default()
        });
        let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NoCredential));
        let screen = commands.iter().find_map(|command| match command {
            Command::SetScreen(screen) => Some(screen),
            _ => None,
        });
        let drawn = format!("{screen:?}");
        assert!(drawn.contains("API key"), "{drawn}");
        assert!(drawn.contains("Enter account key"), "{drawn}");
        assert!(drawn.contains("Use computer"), "{drawn}");
    }

    fn save_missing_credential(runner: &mut AppRunner<ReadingList>, task: TaskId) -> Vec<Command> {
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::NoCredential));
        let asked = runner.action(action_id("credential.enter"));
        // The key is typed on the runtime's keyboard and kept by the runtime;
        // the app says only where it goes.
        assert!(asked.iter().any(|command| matches!(
            command,
            Command::Device(kobo_sdk::DeviceRequest::TypeText { save_as: Some(target), .. })
                if target.name == "zotero"
        )));
        let confirming = runner.answer_text(kobo_sdk::TextOutcome::Saved);
        assert!(confirming.iter().any(|command| matches!(
            command,
            Command::Device(kobo_sdk::DeviceRequest::CheckSecrets { .. })
        )));
        runner.device_result(DeviceResult::Secrets {
            present: vec!["zotero".to_owned()],
        })
    }

    #[test]
    fn credential_save_retries_the_failed_snapshot_page() {
        let task = TaskId(8);
        let mut runner = AppRunner::new(ReadingList {
            user_id: Some("12345".to_owned()),
            selected: Some(Collection {
                key: "COLLECTION1".to_owned(),
                name: "Research".to_owned(),
            }),
            task: Some((task, Awaiting::SnapshotPage(25))),
            credential_setup: CredentialSetup::new("zotero", "Zotero"),
            ..ReadingList::default()
        });
        let commands = save_missing_credential(&mut runner, task);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } if url.contains("/collections/COLLECTION1/items/top?")
                && url.contains("start=25")
        )));
    }

    #[test]
    fn credential_save_retries_the_failed_paper_detail() {
        let task = TaskId(9);
        let mut runner = AppRunner::new(ReadingList {
            user_id: Some("12345".to_owned()),
            opened_key: Some("PAPER001".to_owned()),
            task: Some((task, Awaiting::Detail)),
            credential_setup: CredentialSetup::new("zotero", "Zotero"),
            ..ReadingList::default()
        });
        let commands = save_missing_credential(&mut runner, task);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } if url == "https://api.zotero.org/users/12345/items/PAPER001?format=json"
        )));
    }

    #[test]
    fn only_an_exact_bare_https_origin_is_accepted() {
        assert!(valid_origin("https://papers.example.com"));
        for invalid in [
            "http://papers.example.com",
            "https://papers.example.com/path",
            "https://user@papers.example.com",
            "https://papers.example.com:8443",
            "https://papers.example.com?x=1",
        ] {
            assert!(!valid_origin(invalid), "accepted {invalid}");
        }
    }

    #[test]
    fn user_ids_are_numeric_account_ids() {
        assert!(valid_user_id("1234567"));
        assert!(!valid_user_id(""));
        assert!(!valid_user_id("andre"));
        assert!(!valid_user_id("123/456"));
    }

    #[test]
    fn zotero_keys_are_mapped_to_usable_shelf_names() {
        for name in [
            super::snapshot_blob("COLL1234"),
            super::document_blob("PAPER001"),
            super::memory_blob("PAPER001"),
        ] {
            assert!(kobo_sdk::is_valid_key(&name), "invalid shelf name: {name}");
        }
    }

    #[test]
    fn full_text_action_is_not_replaced_by_read_state() {
        let paper = Paper {
            key: "PAPER001".to_owned(),
            title: "Synthetic paper".to_owned(),
            has_pdf: true,
            ..Paper::default()
        };
        let mut app = super::ReadingList {
            view: super::View::Detail,
            opened_key: Some(paper.key.clone()),
            opened_title: paper.title.clone(),
            detail_body: "Metadata".to_owned(),
            detail: Some(Detail {
                paper,
                ..Detail::default()
            }),
            read_keys: vec!["PAPER001".to_owned()],
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("detail screen");

        assert_eq!(
            screen.bottom_action.as_ref().map(|bar| bar.action.action),
            Some(action_id(super::FULL_TEXT))
        );
        assert!(screen.top_bar.as_ref().is_some_and(|bar| {
            bar.actions
                .iter()
                .any(|action| action.action == action_id(super::TOGGLE_READ))
        }));
    }

    #[test]
    fn a_kept_paper_opened_offline_shows_what_the_reader_holds_without_waiting() {
        let paper = Paper {
            key: "PAPER001".to_owned(),
            title: "Synthetic paper".to_owned(),
            creators: "Ada Lovelace".to_owned(),
            year: "1843".to_owned(),
            ..Paper::default()
        };
        let mut runner = AppRunner::new(super::ReadingList {
            user_id: Some("12345".to_owned()),
            view: super::View::Feed,
            snapshot: Snapshot {
                papers: vec![paper.clone()],
                ..Snapshot::default()
            },
            library: vec![super::Kept {
                key: paper.key.clone(),
                title: paper.title.clone(),
                creators: paper.creators.clone(),
                bytes: 1,
            }],
            ..super::ReadingList::default()
        });
        let opened = runner.action(action_id(&format!("{}0", super::PAPER)));
        let text = |commands: Vec<Command>| {
            commands
                .into_iter()
                .rev()
                .find_map(|command| match command {
                    Command::SetScreen(screen) => Some(format!("{screen:?}")),
                    _ => None,
                })
                .expect("a screen")
        };
        let opened = text(opened);
        assert!(!opened.contains("Fetching paper details"), "{opened}");
        for shown in ["Ada Lovelace", "1843", "kept for offline reading"] {
            assert!(opened.contains(shown), "{shown} is missing: {opened}");
        }
        let task = runner
            .app()
            .task
            .expect("the details are still asked for")
            .0;
        // However the fetch ends, the page keeps what it showed.
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        let failed = format!("{:?}", runner.app().detail_screen(&runner.context()));
        assert!(failed.contains("Ada Lovelace"), "{failed}");
    }

    #[test]
    fn feed_exposes_refresh_and_search_together() {
        let paper = Paper {
            key: "PAPER001".to_owned(),
            title: "Synthetic paper".to_owned(),
            ..Paper::default()
        };
        let mut app = super::ReadingList {
            view: super::View::Feed,
            snapshot: Snapshot {
                papers: vec![paper],
                ..Snapshot::default()
            },
            filtered: vec![0],
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("feed screen");
        let actions = &screen.nav_bar.expect("feed action bar").destinations;

        assert!(actions
            .iter()
            .any(|action| action.action == action_id(super::REFRESH)));
        assert!(actions
            .iter()
            .any(|action| action.action == action_id(super::SEARCH)));
    }

    #[test]
    fn feed_exposes_collection_switching_and_offline_library() {
        let mut app = super::ReadingList {
            view: super::View::Feed,
            selected: Some(Collection {
                key: "COLL1234".to_owned(),
                name: "Reading queue".to_owned(),
            }),
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("feed screen");
        let actions = &screen.top_bar.expect("feed top bar").actions;

        assert!(actions
            .iter()
            .any(|action| action.action == action_id(super::CHANGE_COLLECTION)));
        assert!(actions
            .iter()
            .any(|action| action.action == action_id(super::LIBRARY)));
    }

    #[test]
    fn collection_picker_pages_lists_that_do_not_fit_the_panel() {
        let mut app = super::ReadingList {
            view: super::View::Collections,
            collections: (0..30)
                .map(|index| Collection {
                    key: format!("COLL{index:04}"),
                    name: format!("Collection {index}"),
                })
                .collect(),
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("collection picker");

        assert!(screen
            .page_turns
            .is_some_and(|turns| turns.position.is_some_and(|(_, total)| total > 1)));
    }

    #[test]
    fn feed_exposes_memory_retry_when_a_save_is_pending() {
        let paper = Paper {
            key: "PAPER001".to_owned(),
            title: "Synthetic paper".to_owned(),
            ..Paper::default()
        };
        let mut app = super::ReadingList {
            view: super::View::Feed,
            snapshot: Snapshot {
                papers: vec![paper],
                ..Snapshot::default()
            },
            filtered: vec![0],
            pending_memory: Some(("memory.PAPER001".to_owned(), vec![1, 2, 3])),
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("feed screen");
        let actions = &screen.nav_bar.expect("feed action bar").destinations;

        assert!(actions
            .iter()
            .any(|action| action.action == action_id(super::RETRY_MEMORY)));
    }

    #[test]
    fn feed_releases_back_to_the_runtime_but_detail_owns_it() {
        let paper = Paper {
            key: "PAPER001".to_owned(),
            title: "Synthetic paper".to_owned(),
            ..Paper::default()
        };
        let mut app = super::ReadingList {
            view: super::View::Feed,
            snapshot: Snapshot {
                papers: vec![paper],
                ..Snapshot::default()
            },
            filtered: vec![0],
            ..super::ReadingList::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        let feed = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("feed screen");

        assert!(!feed.owns_back, "feed must let the runtime leave the app");

        app.view = super::View::Detail;
        app.show(&mut context);
        let detail = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("detail screen");
        assert!(detail.owns_back, "detail must return to the feed first");
    }

    #[test]
    fn the_user_id_opens_on_the_digits_and_arrives_from_the_computer_on_check_again() {
        use super::{View, SELECTED_KEY, USER_ID_KEY};
        let mut runner = AppRunner::new(ReadingList::default());
        runner.start();
        for key in [USER_ID_KEY, SELECTED_KEY] {
            runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value: None,
            });
        }
        assert!(runner.app().view == View::Setup);
        let commands = runner.action(action_id("zotero-user-id"));
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Device(kobo_sdk::DeviceRequest::TypeText {
                    kind: kobo_sdk::FieldKind::Number,
                    ..
                })
            )),
            "the user ID opens on the digits: {commands:?}"
        );
        runner.cancel_text();
        runner.action(action_id("check-again"));
        runner.store_result(StoreResult::Loaded {
            key: USER_ID_KEY.into(),
            value: None,
        });
        assert!(runner
            .app()
            .trouble
            .as_deref()
            .unwrap()
            .contains("No user ID has arrived"));
        runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        let commands = runner.store_result(StoreResult::Loaded {
            key: USER_ID_KEY.into(),
            value: Some(b"475425".to_vec()),
        });
        assert_eq!(runner.app().user_id.as_deref(), Some("475425"));
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
    }

    #[test]
    fn offline_with_nothing_saved_does_not_promise_cached_papers() {
        let none = super::explain_failure(
            super::Awaiting::Collections,
            super::TaskError::Offline,
            false,
        );
        assert!(!none.contains("Cached papers"), "{none}");
        let some = super::explain_failure(
            super::Awaiting::Collections,
            super::TaskError::Offline,
            true,
        );
        assert!(some.contains("Cached papers are still available"), "{some}");
    }

    #[test]
    fn paper_facts_are_paragraphs_of_their_own_rather_than_one_run_on_line() {
        let detail = super::Detail {
            authors: vec!["Ada Lovelace".into()],
            venue: "Notes".into(),
            doi: "10.1000/x".into(),
            url: "https://example.org/paper".into(),
            abstract_text: "An abstract.".into(),
            ..super::Detail::default()
        };
        let text = super::detail_text(&detail);
        let paragraphs: Vec<&str> = text.split("\n\n").collect();
        assert_eq!(paragraphs[0], "Ada Lovelace");
        assert!(paragraphs[1].starts_with("Notes"), "{text}");
        assert_eq!(paragraphs[2], "Source https://example.org/paper");
        assert_eq!(paragraphs[3], "An abstract.");
    }

    /// A collection holding a note among its papers used to stop at the page
    /// the note was on, because the page came up one paper short.
    #[test]
    fn a_page_with_an_unreadable_row_still_asks_for_the_next_one() {
        let rows = |papers: usize| {
            let mut rows: Vec<String> = (0..papers)
                .map(|at| {
                    format!(
                        r#"{{"key":"PAPER{at:03}","version":1,"data":{{"key":"PAPER{at:03}","itemType":"book","title":"Paper {at}"}}}}"#
                    )
                })
                .collect();
            rows.push(
                r#"{"key":"NOTE0001","version":1,"data":{"key":"NOTE0001","itemType":"note","note":"x"}}"#
                    .to_owned(),
            );
            format!("[{}]", rows.join(","))
        };
        let asked = |page: &str| {
            let mut context = super::Context::default();
            let mut app = super::ReadingList {
                user_id: Some("12345".into()),
                selected: Some(super::Collection {
                    key: "ABCD1234".into(),
                    name: "Reading".into(),
                }),
                ..super::ReadingList::default()
            };
            app.took_snapshot_page(&mut context, 0, page.as_bytes());
            app.task.map(|(_, awaiting)| awaiting)
        };
        assert_eq!(
            asked(&rows(super::ITEMS_PER_PAGE - 1)),
            Some(super::Awaiting::SnapshotPage(super::ITEMS_PER_PAGE))
        );
        assert_eq!(asked(&rows(3)), None);
    }

    /// Zotero holding `papers` papers with a note in front of them, read to
    /// the end. Gives the snapshot and the rows asked for from 500 on.
    fn read_through(papers: usize, older: bool) -> (Snapshot, Vec<(usize, usize)>) {
        let row = |at: usize| {
            let (key, kind) = if at == 0 {
                ("NOTE0000".to_owned(), "note")
            } else {
                (format!("PAP{at:05}"), "book")
            };
            let title = if at == 0 { "" } else { "A paper" };
            format!(
                r#"{{"key":"{key}","version":1,"data":{{"key":"{key}","itemType":"{kind}","title":"{title}"}}}}"#
            )
        };
        let mut runner = AppRunner::new(ReadingList {
            view: super::View::Feed,
            user_id: Some("12345".into()),
            selected: Some(Collection {
                key: "ABCD2345".into(),
                name: "Reading".into(),
            }),
            ..ReadingList::default()
        });
        let mut commands = runner.action(action_id(super::REFRESH));
        let mut late = Vec::new();
        loop {
            let asked = commands.iter().find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Fetch { url, .. },
                    ..
                } => Some((*task, url.clone())),
                _ => None,
            });
            let Some((task, url)) = asked else {
                return (runner.app().snapshot.clone(), late);
            };
            let number = |name: &str| -> usize {
                let rest = url.split(name).nth(1).unwrap();
                rest.split('&').next().unwrap().parse().unwrap()
            };
            let (limit, start) = (number("&limit="), number("&start="));
            if start >= 500 {
                late.push((limit, start));
            }
            let refused = older && start >= 500 && (limit, start) != (1, 500);
            commands = runner.task_outcome(
                task,
                if refused {
                    TaskOutcome::Failed(TaskError::Denied)
                } else {
                    let rows: Vec<String> =
                        (start..(start + limit).min(papers + 1)).map(row).collect();
                    TaskOutcome::Completed(format!("[{}]", rows.join(",")).into_bytes())
                },
            );
        }
    }

    #[test]
    fn a_note_among_the_rows_does_not_cost_a_paper() {
        let (snapshot, late) = read_through(500, false);
        assert_eq!((snapshot.papers.len(), snapshot.truncated), (500, false));
        assert_eq!(late, [(25, 500)]);
        let (snapshot, _) = read_through(600, false);
        assert_eq!((snapshot.papers.len(), snapshot.truncated), (500, true));
    }

    #[test]
    fn an_older_cobalt_shows_the_papers_it_may_read_and_says_there_are_more() {
        let (snapshot, late) = read_through(600, true);
        assert_eq!((snapshot.papers.len(), snapshot.truncated), (499, true));
        assert_eq!(late, [(25, 500), (1, 500)]);
        let (snapshot, _) = read_through(499, true);
        assert_eq!((snapshot.papers.len(), snapshot.truncated), (499, false));
    }

    #[test]
    fn a_pdf_zotero_has_not_read_yet_is_not_called_gone() {
        let said = super::explain_failure(
            super::Awaiting::ZoteroFullText,
            super::TaskError::NotFound,
            true,
        );
        assert!(said.contains("no text for this PDF yet"), "{said}");
    }

    #[test]
    fn unreachable_errors_name_the_service_that_was_requested() {
        assert_eq!(
            super::explain_failure(
                super::Awaiting::StartConversion,
                super::TaskError::Unreachable,
                true,
            ),
            "The conversion service could not be reached."
        );
        assert_eq!(
            super::explain_failure(
                super::Awaiting::Collections,
                super::TaskError::Unreachable,
                true
            ),
            "Zotero did not answer or its certificate could not be verified. Check the server address."
        );
        let refused = super::explain_failure(
            super::Awaiting::Collections,
            super::TaskError::Unauthorized,
            true,
        );
        assert!(refused.contains("kobo connect zotero-reader"), "{refused}");
    }

    #[test]
    fn first_launch_connects_directly_to_zotero_api_v3() {
        let mut runner = AppRunner::new(super::ReadingList {
            view: super::View::Setup,
            ..super::ReadingList::default()
        });

        runner.action(action_id("zotero-user-id"));
        let commands = runner.type_text("12345");
        let request = commands.iter().find_map(|command| match command {
            Command::Spawn { work, .. } => Some(work),
            _ => None,
        });

        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Store(_))));
        assert!(matches!(
            request,
            Some(Task::Fetch {
                url,
                credential: Some(credential),
                headers,
                ..
            }) if url == "https://api.zotero.org/users/12345/collections?format=json&limit=100&sort=title&direction=asc"
                && credential == &Credential::bearer("zotero")
                && headers.iter().any(|header| header.name == "Zotero-API-Version" && header.value == "3")
        ));
    }

    #[test]
    fn connecting_names_its_steps_says_a_refused_id_under_the_field_and_offers_a_phone_code() {
        let mut runner = AppRunner::new(super::ReadingList {
            view: super::View::Setup,
            ..super::ReadingList::default()
        });
        runner.action(action_id("zotero-user-id"));
        let commands = runner.type_text("readerjane");
        let setup = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("setup");
        assert!(
            setup.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Field { value, error: Some(error), kind: kobo_sdk::FieldKind::Number, .. }
                    if value == "readerjane" && error.contains("only digits")
            )),
            "{setup:?}"
        );
        assert!(
            setup.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Steps {
                    current: 0,
                    total: 3,
                    ..
                }
            )),
            "{setup:?}"
        );
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Store(_))));

        let commands = runner.action(action_id("zotero-phone"));
        let phone = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("phone code");
        assert!(phone.owns_back, "Back returns to the field");
        assert!(
            phone.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Code { payload, .. } if payload == super::KEYS_PAGE
            )),
            "{phone:?}"
        );
        runner.action(kobo_sdk::ActionId::BACK);
        assert!(!runner.app().phone);
        assert!(runner.app().view == super::View::Setup);
    }

    #[test]
    fn a_key_missing_on_first_connect_is_step_two_and_offers_the_key_page() {
        let task = TaskId(7);
        let mut runner = AppRunner::new(ReadingList {
            user_id: Some("12345".to_owned()),
            task: Some((task, Awaiting::Collections)),
            ..ReadingList::default()
        });
        let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NoCredential));
        let drawn = format!("{commands:?}");
        assert!(
            drawn.contains("Step") || drawn.contains("Steps {"),
            "{drawn}"
        );
        assert!(drawn.contains("Use phone"), "{drawn}");
        let commands = runner.action(action_id("credential.phone"));
        assert!(
            format!("{commands:?}").contains("https://www.zotero.org/settings/keys/new"),
            "{commands:?}"
        );
    }

    #[test]
    fn a_search_typed_on_the_runtime_filters_the_feed_and_back_leaves_it_alone() {
        let mut runner = AppRunner::new(ReadingList {
            view: super::View::Feed,
            ..ReadingList::default()
        });
        let commands = runner.action(action_id(super::SEARCH));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Device(kobo_sdk::DeviceRequest::TypeText { kind: kobo_sdk::FieldKind::Text, submit, .. })
                if submit == "Search"
        )));
        runner.type_text("  river  ");
        assert_eq!(runner.app().phrase, "river");
        assert!(runner.app().view == super::View::Feed);
        runner.action(action_id(super::SEARCH));
        runner.cancel_text();
        assert!(runner.app().view == super::View::Feed);
        assert_eq!(runner.app().phrase, "river");
    }

    #[test]
    fn direct_full_text_uses_the_stored_attachment_key() {
        let mut runner = AppRunner::new(super::ReadingList {
            view: super::View::Detail,
            user_id: Some("12345".to_owned()),
            opened_key: Some("PAPER001".to_owned()),
            opened_title: "Synthetic paper".to_owned(),
            attachment: Some(Attachment {
                key: "PDF12345".to_owned(),
                version: 4,
            }),
            ..super::ReadingList::default()
        });

        let commands = runner.action(action_id(super::FULL_TEXT));
        let request = commands.iter().find_map(|command| match command {
            Command::Spawn { work, .. } => Some(work),
            _ => None,
        });

        assert!(matches!(
            request,
            Some(Task::Fetch {
                url,
                credential: Some(credential),
                ..
            }) if url == "https://api.zotero.org/users/12345/items/PDF12345/fulltext"
                && credential == &Credential::bearer("zotero")
        ));
    }

    #[test]
    fn figure_names_cannot_walk_or_change_type() {
        assert!(valid_figure("figure-001.png"));
        assert!(valid_figure("figure-064.jpg"));
        assert!(!valid_figure("../figure-001.png"));
        assert!(!valid_figure("figure-1.png"));
        assert!(!valid_figure("figure-001.svg"));
    }

    #[test]
    fn selection_and_library_round_trip_without_forging_rows() {
        let collection = Collection {
            key: "COLL1".to_owned(),
            name: "Read\nnext".to_owned(),
        };
        assert_eq!(
            decode_selection(&encode_selection(&collection)),
            Some(Collection {
                key: "COLL1".to_owned(),
                name: "Read next".to_owned(),
            })
        );
        let library = vec![Kept {
            key: "ITEM1".to_owned(),
            title: "A\tPaper".to_owned(),
            creators: "Ada".to_owned(),
            bytes: 42,
        }];
        assert_eq!(
            decode_library(&encode_library(&library))[0].title,
            "A Paper"
        );
        let state = encode_reading_state(&["ITEM1".to_owned(), "../bad".to_owned()], Some("ITEM1"));
        assert_eq!(
            decode_reading_state(&state),
            (vec!["ITEM1".to_owned()], Some("ITEM1".to_owned()))
        );
    }

    #[test]
    fn moving_to_another_item_drops_the_previous_document() {
        let mut app = super::ReadingList {
            fetched_html: Some(b"paper A".to_vec()),
            conversion: Some(super::Conversion {
                state: "ready".to_owned(),
                ..super::Conversion::default()
            }),
            ..super::ReadingList::default()
        };

        app.reset_item_content();

        assert!(app.fetched_html.is_none());
        assert!(app.conversion.is_none());
    }

    #[test]
    fn failed_memory_save_keeps_the_latest_bytes_for_an_explicit_retry() {
        let latest = ("memory.ITEM1".to_owned(), vec![9; 300_000]);
        let mut runner = AppRunner::new(super::ReadingList {
            view: super::View::Detail,
            memory_upload: Some(ShelfUpload::new("memory.ITEM1", vec![1; 300_000])),
            active_memory: Some(("memory.ITEM1".to_owned(), vec![1; 300_000])),
            pending_memory: Some(latest.clone()),
            ..super::ReadingList::default()
        });

        runner.store_result(StoreResult::Denied(StoreError::TooFull));

        assert_eq!(runner.app().pending_memory, Some(latest));
        assert!(runner.app().memory_upload.is_none());
        assert!(runner.app().trouble.is_some());

        let commands = runner.action(action_id(super::RETRY_MEMORY));

        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Store(_))));
        assert!(runner.app().pending_memory.is_none());
        assert!(runner.app().memory_upload.is_some());
        assert!(runner.app().trouble.is_none());
    }

    #[test]
    fn failed_close_save_retains_its_in_flight_bytes_after_the_book_is_closed() {
        let in_flight = ("memory.ITEM1".to_owned(), vec![7; 300_000]);
        let mut runner = AppRunner::new(super::ReadingList {
            view: super::View::Detail,
            memory_upload: Some(ShelfUpload::new(in_flight.0.clone(), in_flight.1.clone())),
            active_memory: Some(in_flight.clone()),
            ..super::ReadingList::default()
        });

        runner.store_result(StoreResult::Denied(StoreError::TooFull));

        assert_eq!(runner.app().pending_memory, Some(in_flight));
        assert!(runner.app().active_memory.is_none());
        assert!(runner.app().memory_upload.is_none());
        assert!(runner.app().trouble.is_some());
    }
}
