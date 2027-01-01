//! A local and self-hosted comics shelf with resumable downloads.

mod archive;
mod catalog;
mod downloads;
mod komga;
mod library;
mod paged;
mod previews;
mod sent;
mod server;
mod sideload;
use library::{Kept, Library};
mod transfer;

use kobo_bookview::comic::{ComicView, Opening, Outcome as ComicOutcome, SaveState};
use kobo_bookview::covers::Covers;
use kobo_opds::{Feed, ImageSource, Publication};
use kobo_sdk::imports::{Format, Import, Stage as ImportStage};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Credential, Failure, Glyph, KoboApp, PictureHandle,
    Screen, ScreenBuilder, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult, Task, TaskId,
    TaskOutcome, Tile, TilePicture, TileShape,
};
use kobo_state::draft::{Draft, Status as DraftStatus};
use std::collections::BTreeMap;
use std::process::ExitCode;

const SIDELOAD: &str = "volume.cbz";
const LIBRARY: &str = "library";
const PARTIAL_META: &str = "partial";
const PARTIAL_BLOB: &str = "partial.cbz";
const COVER: PictureHandle = PictureHandle(2);
/// Clear of the shelf's covers and of an open comic's pages.
const COVERS: u32 = 5000;
const MAX_IMAGE: u32 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Route {
    #[default]
    Library,
    Catalog,
    Search,
    Detail,
    Download,
    Reader,
    SavingLibrary,
    Import,
    ImportHelp,
    /// The comics sent from the computer, waiting to be added.
    Sent,
    Server,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Awaiting {
    Catalog,
    Cover,
    Comic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Saving {
    Partial,
    Complete,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Pending {
    key: String,
    title: String,
    url: String,
    /// Where its pages are, if the server hands them out one at a time.
    pages: Option<kobo_opds::PageStream>,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the shelf, the reader and sent comics, not one state"
)]
struct Panels {
    route: Route,
    view: Option<ComicView>,
    identity: Option<kobo_sdk::DeviceIdentity>,
    pending_memory: Option<Vec<u8>>,
    opened: Option<Kept>,
    rtl: bool,
    cover: Option<TilePicture>,
    notice: Option<String>,
    task: Option<(TaskId, Awaiting)>,
    catalog: Option<Feed>,
    server: server::Server,
    catalog_url: String,
    catalog_page: usize,
    /// Screens already turned through in the results this page continues.
    catalog_before: usize,
    history: Vec<(String, Feed, usize, usize, String)>,
    selected: Option<Publication>,
    query: String,
    /// The search field, which the runtime draws while it is open.
    search: TextEntry,
    library: Option<Library>,
    library_error: Option<String>,
    completed_cleanup: Option<String>,
    loaded: bool,
    library_page: usize,
    import_help_page: usize,
    /// Whether the copy guide was opened from the list of sent comics, so
    /// Back from its first page goes back to that list.
    help_from_sent: bool,
    /// Whether the file being read was asked for from the guide's last page,
    /// so a missing file is said there rather than starting the guide again.
    checking_from_guide: bool,
    transfer: Option<transfer::Download>,
    pending: Option<Pending>,
    upload: Option<(ShelfUpload, Saving)>,
    recovery: downloads::Recovery,
    shelf_load: Option<ShelfDownload>,
    local_load: Option<ShelfDownload>,
    import: Option<Import>,
    import_entry: Option<Kept>,
    partial_load: Option<ShelfDownload>,
    pending_open: Option<Kept>,
    paused: bool,
    progress: BTreeMap<String, Draft>,
    progress_active: Option<(String, u64)>,
    progress_snapshot: Option<Vec<u8>>,
    previews: previews::Previews,
    /// The covers of the page of volumes on screen.
    covers: Covers,
    sent: Vec<kobo_comic::inbox::Sent>,
    sent_load: Option<ShelfDownload>,
    sent_page: usize,
    /// The sent comic being previewed or added, so it keeps its title and its
    /// file can go once the shelf has a copy.
    sent_from: Option<kobo_comic::inbox::Sent>,
    sent_cleanup: std::collections::BTreeSet<String>,
    /// Whether comics sent from the computer are being added one after
    /// another, without a tap for each.
    adding: bool,
    /// Sent comics that could not be added this session, so a damaged one is
    /// not tried again on every return to the shelf.
    add_failed: std::collections::BTreeSet<String>,
    /// Sent comics arrived while the shelf was not on screen, so they are
    /// added the next time it is, rather than only after another trip out of
    /// Panels and back.
    add_on_shelf: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            route: Route::Library,
            view: None,
            identity: None,
            pending_memory: None,
            opened: None,
            rtl: false,
            cover: None,
            notice: None,
            task: None,
            catalog: None,
            server: server::Server::default(),
            catalog_url: String::new(),
            catalog_page: 0,
            catalog_before: 0,
            history: Vec::new(),
            selected: None,
            query: String::new(),
            search: TextEntry::new(),
            library: None,
            library_error: None,
            completed_cleanup: None,
            loaded: false,
            library_page: 0,
            import_help_page: 0,
            help_from_sent: false,
            checking_from_guide: false,
            transfer: None,
            pending: None,
            upload: None,
            recovery: downloads::Recovery::default(),
            shelf_load: None,
            local_load: None,
            import: None,
            import_entry: None,
            partial_load: None,
            pending_open: None,
            paused: false,
            progress: BTreeMap::new(),
            progress_active: None,
            progress_snapshot: None,
            previews: previews::Previews::default(),
            covers: Covers::new(COVERS),
            sent: Vec::new(),
            sent_load: None,
            sent_page: 0,
            sent_from: None,
            sent_cleanup: std::collections::BTreeSet::new(),
            adding: false,
            add_failed: std::collections::BTreeSet::new(),
            add_on_shelf: false,
        }
    }
}

impl Panels {
    fn library_entries(&self) -> &[Kept] {
        self.library.as_ref().map_or(&[], Library::entries)
    }
    fn remember(&mut self, context: &mut Context, kept: Kept) -> bool {
        if let Some(library) = &mut self.library {
            match library.remember(kept) {
                Ok(()) => {
                    self.library_error = None;
                    library.pump(context);
                    return true;
                }
                Err(error) => self.notice = Some(format!("This comic could not be added: {error}")),
            }
        }
        false
    }
    fn finish_library(&mut self, context: &mut Context) {
        if self
            .library
            .as_ref()
            .is_some_and(|library| library.status() == DraftStatus::Saved)
        {
            if self
                .completed_cleanup
                .as_ref()
                .is_some_and(|key| self.library_entries().iter().any(|comic| &comic.key == key))
                && self.import.as_ref().is_some_and(Import::is_available)
            {
                self.completed_cleanup = None;
                self.recovery.discard_requested = true;
                self.paused = true;
                self.drain_removal(context);
            }
            if self.route == Route::SavingLibrary {
                self.route = Route::Reader;
            }
            self.added_one(context);
        }
    }
    fn show(&mut self, context: &mut Context) {
        // Every way back to the shelf ends here, which is why the deferred
        // add is picked up here and not on each of them: a comic pushed while
        // one was open used to sit behind "Choose Add comic" until Panels was
        // left and opened again.
        if self.route == Route::Library && self.add_on_shelf {
            self.add_waiting(context);
        }
        if self.route == Route::Library && self.loaded && self.pending_open.is_none() {
            let pages = self.library_pages(context);
            let page = self.library_page.min(pages.len().saturating_sub(1));
            let visible = pages
                .get(page)
                .into_iter()
                .flatten()
                .map(|&index| self.library_entries()[index].clone())
                .collect::<Vec<_>>();
            self.previews.prepare(context, &visible);
        }
        self.show_covers(context);
        context.set_screen(
            self.screen(context)
                .with_own_back(self.route != Route::Library),
        );
    }

    /// Asks for the covers on screen, and gives them back on leaving the
    /// library. The volume picked from it keeps them for the way back.
    fn show_covers(&mut self, context: &mut Context) {
        let mut covers = std::mem::replace(&mut self.covers, Covers::new(COVERS));
        let browsing = matches!(self.route, Route::Catalog | Route::Detail);
        if let Some(feed) = self.catalog.as_ref().filter(|_| browsing) {
            let (keys, volumes): (Vec<_>, Vec<_>) =
                self.volumes_on_screen(context).into_iter().unzip();
            covers.show(context, &keys, |at| {
                Some(self.volume_cover(&feed.publications[volumes[at]]))
            });
        } else {
            covers.show(context, &[], |_| None);
        }
        self.covers = covers;
    }

    fn screen(&self, context: &Context) -> Screen {
        match self.route {
            Route::Library => self.library_screen(context),
            Route::Server => self.server.screen(),
            Route::ImportHelp => self.import_help_screen(),
            Route::Sent => self.sent_screen(context),
            Route::Catalog => self.catalog_screen(context),
            Route::Search => self.search_screen(),
            Route::Detail => self.detail_screen(context),
            Route::Download => self.download_screen(),
            Route::Reader => self.reader_screen(context),
            Route::SavingLibrary => self.saving_library_screen(),
            Route::Import
                if self.import.as_ref().is_some_and(Import::is_available)
                    && self
                        .library
                        .as_ref()
                        .is_some_and(|library| library.status() != DraftStatus::Saved) =>
            {
                self.saving_library_screen()
            }
            Route::Import => self.import.as_ref().map_or_else(
                || {
                    ScreenBuilder::new("panels-import-loading")
                        .top_bar("Add comic")
                        .activity("Checking the file from your computer…", None)
                        .build()
                },
                Import::screen,
            ),
        }
    }

    fn with_notice(&self, mut screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(note) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, note);
        }
        screen
    }

    fn shelf_notice(&self) -> Option<String> {
        self.library
            .as_ref()
            .and_then(|library| match library.status() {
                DraftStatus::Failed(error) => Some(error.to_owned()),
                _ => None,
            })
            .or_else(|| self.notice.clone())
            .or_else(|| self.waiting_notice())
    }
    fn library_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let mut above = ScreenBuilder::new("panels-measure").top_bar("Panels");
        if let Some(notice) = self.shelf_notice() {
            above = above.banner(BannerLevel::Attention, notice);
        }
        let above = above.section("On this reader").build();
        context.paginate_tiles_under(
            self.library_entries().len(),
            TileShape::Portrait,
            true,
            &above,
        )
    }
    fn library_screen(&self, context: &Context) -> Screen {
        if let Some(error) = &self.library_error {
            return ScreenBuilder::new("panels-library-error")
                .top_bar("Panels")
                .heading("Your comic list could not be opened")
                .text(error)
                .bottom_action("retry-library", "Try again")
                .build();
        }
        let mut screen = ScreenBuilder::new("panels-library").top_bar("Panels");
        if let Some(notice) = self.shelf_notice().as_deref() {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        if !self.loaded {
            return screen.activity("Opening your shelf", None).build();
        }
        if self.library_entries().is_empty() {
            screen = screen.splash(
                Some(Glyph::Reader),
                "Your shelf is empty",
                "Browse your home library or add a comic from your computer.",
            );
            // With comics already waiting, Add comic is the next step, and the
            // sample stays one tap away on that list rather than crowding
            // the banner that says so.
            if self.waiting() == 0 {
                screen = screen.button("sample-comic", "Try a sample comic");
            }
        } else {
            let pages = self.library_pages(context);
            let page = self.library_page.min(pages.len().saturating_sub(1));
            let visible = pages.get(page).map(Vec::as_slice).unwrap_or_default();
            screen = screen
                .section("On this reader")
                .tile_grid(
                    TileShape::Portrait,
                    visible.iter().map(|&index| {
                        let comic = &self.library_entries()[index];
                        let summary = self.previews.summary(comic);
                        let picture = self.previews.picture(&comic.key);
                        (
                            format!("kept-{}", comic.key),
                            comic.title.clone(),
                            Glyph::Book,
                            move |tile: Tile| {
                                let tile = tile.with_subtitle(summary);
                                match picture {
                                    Some(picture) => tile.with_picture(picture),
                                    None => tile,
                                }
                            },
                        )
                    }),
                )
                .page_turns("shelf-previous", "shelf-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len().max(1)).unwrap_or(u16::MAX),
                );
        }
        if self
            .progress
            .values()
            .any(|draft| matches!(draft.status(), DraftStatus::Failed(_)))
            || self
                .library
                .as_ref()
                .is_some_and(|library| matches!(library.status(), DraftStatus::Failed(_)))
        {
            screen
                .action_bar([
                    ("load-sideload", "Add comic"),
                    ("browse-komga", "Browse"),
                    ("retry-all-saves", "Retry"),
                ])
                .build()
        } else if self.pending.is_some() || self.recovery_busy() || !self.recovery.loaded {
            screen
                .action_bar([
                    ("load-sideload", "Add comic"),
                    ("browse-komga", "Browse"),
                    ("show-download", "Download"),
                ])
                .build()
        } else {
            screen
                .action_bar([("load-sideload", "Add comic"), ("browse-komga", "Browse")])
                .build()
        }
    }

    fn search_screen(&self) -> Screen {
        ScreenBuilder::new("panels-search")
            .top_bar("Search")
            .owns_back(true)
            .text_entry_with_hint(
                &self.search,
                "Find a series or volume",
                "Search the library page you opened.",
                "Search",
            )
            .build()
    }

    fn detail_screen(&self, context: &Context) -> Screen {
        let Some(publication) = &self.selected else {
            return self.catalog_screen(context);
        };
        let mut screen = self.with_notice(
            ScreenBuilder::new("panels-detail")
                .top_bar("Volume")
                .heading(&publication.title)
                .secondary(publication.authors.join(", "))
                .owns_back(true),
        );
        if let Some(cover) = self.cover {
            screen = screen.unframed_picture(cover, 42);
        }
        if let Some(summary) = &publication.summary {
            screen = screen.text(summary);
        }
        // Reading order is a setting the volume keeps, on or off, so it is a
        // switch rather than a button whose label says which way it is set.
        screen
            .primary_button("download", "Download")
            .toggle(
                "detail-rtl",
                "Read right to left",
                if self.rtl {
                    "Pages turn as in manga"
                } else {
                    "Pages turn left to right"
                },
                self.rtl,
            )
            .build()
    }

    fn download_screen(&self) -> Screen {
        let title = self
            .pending
            .as_ref()
            .map_or("Comic", |pending| pending.title.as_str());
        let received = self
            .transfer
            .as_ref()
            .map_or(0, |download| download.received.len() as u64);
        let mut screen = ScreenBuilder::new("panels-download")
            .top_bar("Download")
            .text(catalog::preview(title, 60))
            .owns_back(true);
        if let Some(notice) = &self.notice {
            screen = screen.text(notice);
        } else {
            let page = self.transfer.as_ref().and_then(transfer::Download::page);
            screen = screen.transfer(
                match page {
                    Some((page, pages)) => format!("Saving page {page} of {pages}"),
                    None if self
                        .transfer
                        .as_ref()
                        .is_some_and(transfer::Download::checking) =>
                    {
                        "Checking saved pages against your server".to_owned()
                    }
                    None => "Saving for offline reading".to_owned(),
                },
                received,
                None,
            );
        }
        if self.paused || self.notice.is_some() {
            screen = screen.action_bar([
                (
                    "retry",
                    if self
                        .transfer
                        .as_ref()
                        .is_some_and(|download| download.complete)
                    {
                        "Add to shelf"
                    } else {
                        "Retry"
                    },
                ),
                ("cancel-download", "Remove"),
            ]);
        } else {
            screen = screen.bottom_action("pause-download", "Pause");
        }
        screen.build()
    }

    fn saving_library_screen(&self) -> Screen {
        let screen = ScreenBuilder::new("panels-saving-library").top_bar("Add comic");
        match self.library.as_ref().map(Library::status) {
            Some(DraftStatus::Failed(error)) => screen
                .text(error)
                .bottom_action("retry-library", "Retry saving")
                .build(),
            _ => screen.activity("Adding comic to your shelf", None).build(),
        }
    }

    fn reader_screen(&self, context: &Context) -> Screen {
        self.view
            .as_ref()
            .map_or_else(|| self.library_screen(context), ComicView::screen)
    }

    fn fetch_catalog(&mut self, context: &mut Context, url: String) {
        if let Some((task, _)) = self.task.take() {
            context.cancel(task);
        }
        self.catalog = None;
        self.catalog_page = 0;
        self.catalog_url.clone_from(&url);
        self.task = context
            .spawn_retrying(komga::fetch(url))
            .map(|task| (task, Awaiting::Catalog));
        self.notice = None;
    }

    fn select_publication(&mut self, context: &mut Context, publication: Publication) {
        self.selected = Some(publication);
        self.cover = None;
        self.notice = None;
        self.route = Route::Detail;
        let image = self
            .selected
            .as_ref()
            .and_then(Publication::cover)
            .map(|image| image.href.clone());
        match image {
            Some(ImageSource::Inline { bytes, .. }) => self.set_cover(context, &bytes),
            Some(ImageSource::Url(url)) => {
                self.task = context
                    .spawn_retrying(Task::Fetch {
                        url,
                        offset: 0,
                        max_bytes: MAX_IMAGE,
                        credential: Some(Credential::basic("komga")),
                        headers: Vec::new(),
                    })
                    .map(|task| (task, Awaiting::Cover));
            }
            None => {}
        }
    }

    fn set_cover(&mut self, context: &mut Context, bytes: &[u8]) {
        // The catalogue gives us the original, which can exceed the RGB
        // transfer limit. Fit to the 42 mm preview before sending the pixels.
        let height = u32::try_from(context.metrics().tenth_mm(420))
            .unwrap_or(1)
            .max(1);
        if let Ok(picture) = kobo_image::decode_for_panel(bytes, context.panel_shows_colour())
            .and_then(|p| {
                p.fit(
                    u32::try_from(context.metrics().width.max(1)).unwrap_or(1),
                    height,
                )
            })
        {
            let (width, height) = (picture.width(), picture.height());
            let (grey, colour) = picture.into_planes();
            self.cover = context.put_picture_shown(COVER, width, height, grey, colour);
        }
    }

    fn open_kept(&mut self, context: &mut Context, kept: &Kept) {
        if self.library.is_none() || self.pending_open.is_some() || self.shelf_load.is_some() {
            return;
        }
        if self.progress.len() >= 64 && !self.progress.contains_key(&progress_key(&kept.key)) {
            self.notice =
                Some("Save the pending reading positions before opening another comic.".into());
            return;
        }
        self.pending_open = Some(kept.clone());
        self.notice = Some("Opening comic.".to_owned());
        if !self.previews.claim_position_read(&kept.key) {
            context.store().load(progress_key(&kept.key));
        }
    }

    fn start_shelf_load(&mut self, context: &mut Context) {
        let Some(kept) = &self.pending_open else {
            return;
        };
        let mut download = ShelfDownload::new(&kept.key).at_most(transfer::MAX_COMIC);
        download.start(context);
        self.shelf_load = Some(download);
    }

    fn open_bytes(
        &mut self,
        context: &mut Context,
        bytes: Vec<u8>,
        mut kept: Kept,
        memory: Option<&[u8]>,
    ) -> bool {
        let colour = self
            .identity
            .as_ref()
            .is_some_and(kobo_sdk::DeviceIdentity::colour_panel);
        let draft = self
            .progress
            .get(&progress_key(&kept.key))
            .filter(|draft| draft.status() != DraftStatus::Saved)
            .map(|draft| draft.bytes().to_vec());
        let opening = Opening {
            colour,
            right_to_left: Some(kept.rtl),
            memory: draft.as_deref().or(memory),
        };
        let mut view = match ComicView::open_at(context, bytes, &kept.title, &opening) {
            Ok(view) => view,
            Err(error) => {
                self.notice = Some(error.to_string());
                self.route = Route::Library;
                return false;
            }
        };
        kept.pages = view.reader().comic().pages.len();
        if let Some(title) = &view.reader().comic().metadata.title {
            kept.title.clone_from(title);
        }
        kept.rtl = view.reader().memory().right_to_left;
        if !self.remember(context, kept.clone()) {
            self.route = Route::Library;
            return false;
        }
        // The cover is a whole page to decode, and was made when the comic
        // was added. It is made again only where it may have been made grey,
        // before this reader was known to show colour.
        if colour || !self.previews.has(&kept.key) {
            if let Ok(picture) = view.cover_preview() {
                self.previews.staged =
                    previews::encode(&picture).map(|bytes| (kept.key.clone(), bytes));
                self.previews.publish(context, &kept.key);
            }
        }
        self.opened = Some(kept);
        self.library_page = 0;
        self.view = Some(view);
        self.route = Route::SavingLibrary;
        self.notice = None;
        self.finish_library(context);
        self.sync_progress_status();
        true
    }

    fn save_reading_state(&mut self, context: &mut Context) {
        // The shelf says which way each comic reads, and the reader can
        // change it from Reading options. Kept in step here, the shelf says
        // the new direction as soon as the reader is back on it, not only
        // after the comic has been opened again.
        if let (Some(opened), Some(view)) = (&mut self.opened, &self.view) {
            let rtl = view.reader().memory().right_to_left;
            if opened.rtl != rtl {
                opened.rtl = rtl;
                let kept = opened.clone();
                self.remember(context, kept);
            }
        }
        if let (Some(opened), Some(view)) = (&self.opened, &self.view) {
            match view.memory() {
                Ok(bytes) => {
                    let key = progress_key(&opened.key);
                    let draft = self.progress.entry(key).or_insert_with(|| {
                        Draft::restored(Vec::new(), kobo_comic::reader::MAX_MEMORY_BYTES)
                            .expect("bounded empty draft")
                    });
                    if draft.replace(bytes).is_err() {
                        self.notice =
                            Some("Reading position could not be prepared for saving.".into());
                    }
                }
                Err(error) => self.notice = Some(error),
            }
        }
        self.pump_progress(context);
    }

    fn pump_progress(&mut self, context: &mut Context) {
        if self.progress_active.is_none() {
            for (key, draft) in &mut self.progress {
                if let Some(write) = draft.begin() {
                    self.progress_active = Some((key.clone(), write.revision));
                    self.progress_snapshot = Some(write.bytes.clone());
                    context.store().save(key, write.bytes);
                    break;
                }
            }
        }
        self.sync_progress_status();
    }

    fn sync_progress_status(&mut self) {
        if let (Some(opened), Some(view)) = (&self.opened, &mut self.view) {
            let state =
                self.progress
                    .get(&progress_key(&opened.key))
                    .map_or(SaveState::Saved, |draft| match draft.status() {
                        DraftStatus::Saved => SaveState::Saved,
                        DraftStatus::Unsaved | DraftStatus::Saving => SaveState::Pending,
                        DraftStatus::Failed(_) => SaveState::Failed,
                    });
            view.set_save_state(state);
        }
    }

    fn observe_progress(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((key, revision)) = self.progress_active.as_ref() else {
            return;
        };
        let outcome = match result {
            StoreResult::Saved { key: saved } if saved == key => Ok(()),
            // The SDK associates even a denied response with its requested key.
            StoreResult::Denied(_) => {
                Err("Reading position was not saved. Free some space and retry.".into())
            }
            _ => return,
        };
        if let Some(draft) = self.progress.get_mut(key) {
            draft.finish(*revision, outcome.clone());
        }
        if let Some(bytes) = self.progress_snapshot.take() {
            if outcome.is_ok() {
                let comics = self.library_entries().to_vec();
                self.previews.saved_position(key, &bytes, &comics);
            }
        }
        self.progress_active = None;
        let current = self.opened.as_ref().map(|opened| progress_key(&opened.key));
        self.progress.retain(|key, draft| {
            Some(key) == current.as_ref() || draft.status() != DraftStatus::Saved
        });
        if outcome.is_ok() {
            self.pump_progress(context);
        } else {
            self.sync_progress_status();
        }
    }

    fn retry_progress(&mut self, context: &mut Context) {
        for draft in self.progress.values_mut() {
            draft.retry();
        }
        self.pump_progress(context);
    }

    fn turn(&mut self, context: &mut Context, forward: bool) {
        if self
            .view
            .as_mut()
            .is_some_and(|view| view.turn(context, forward))
        {
            self.save_reading_state(context);
        }
    }

    fn catalog_link(&self, next: bool) -> Option<String> {
        self.catalog.as_ref().and_then(|feed| {
            if next { feed.next() } else { feed.previous() }.map(|link| link.href.clone())
        })
    }

    fn advance_shelf_load(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(download) = &mut self.shelf_load else {
            return false;
        };
        match download.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.shelf_load.take().expect("active shelf load").take();
                if let Some(kept) = self.pending_open.take() {
                    let memory = self.pending_memory.take();
                    self.open_bytes(context, bytes, kept, memory.as_deref());
                }
                true
            }
            ShelfProgress::Failed(_) => {
                self.shelf_load = None;
                self.pending_open = None;
                self.notice = Some("This comic is missing from the reader.".to_owned());
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }
}

impl KoboApp for Panels {
    fn on_start(&mut self, context: &mut Context) {
        context.device().read_identity();
        context.store().load(LIBRARY);
        self.recovery.metadata_loading = true;
        context.store().load(PARTIAL_META);
        context.store().load(server::KEY);
        self.look_for_sent(context);
        self.show(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if self
            .server
            .setup
            .on_device_result(&request, &result)
            .is_some()
        {
            self.show(context);
            return;
        }
        if request == kobo_sdk::DeviceRequest::ReadIdentity {
            self.identity = match result {
                kobo_sdk::DeviceResult::Identity(identity) => Some(identity),
                _ => None,
            };
            let colour = self
                .identity
                .as_ref()
                .is_some_and(kobo_sdk::DeviceIdentity::colour_panel);
            if let Some(view) = &mut self.view {
                view.set_colour(context, colour);
            }
            self.show(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if self.previews.loaded(context, key, &result) {
            self.show(context);
            return;
        }
        if key == server::KEY {
            self.server.load(&result);
            self.show(context);
            return;
        }
        if matches!(&result, StoreResult::Loaded { key: loaded, .. } if loaded == key) {
            self.on_store(context, result);
            return;
        }
        if key == LIBRARY {
            self.loaded = true;
            self.library_error = Some(
                "The comic list could not be read. Try again when storage is available.".into(),
            );
        } else if key == PARTIAL_META {
            self.recovery.metadata_loading = false;
            self.recovery.loaded = false;
            self.route = Route::Download;
            self.paused = true;
            self.notice = Some(
                "The paused download could not be checked. Retry when storage is available.".into(),
            );
        } else if self.pending_open.as_ref().is_some_and(|kept| {
            key == progress_key(&kept.key) || legacy_progress_key(&kept.key).as_deref() == Some(key)
        }) {
            self.pending_open = None;
            self.notice = Some(
                "The saved reading position could not be read. Try opening this comic again."
                    .into(),
            );
        }
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            if key == LIBRARY {
                if self.library.is_none() {
                    match Library::restore(value.as_deref()) {
                        Ok(mut library) => {
                            library.pump(context);
                            self.library = Some(library);
                            self.library_error = None;
                        }
                        Err(error) => self.library_error = Some(error.to_string()),
                    }
                }
                self.loaded = true;
                self.add_waiting(context);
            } else if key == PARTIAL_META {
                if self.recovery.discard_requested {
                    self.recovery.metadata_loading = false;
                    self.drain_removal(context);
                } else {
                    self.restore_download(context, value.as_deref());
                }
            } else if self.pending_open.as_ref().is_some_and(|kept| {
                key == progress_key(&kept.key)
                    || legacy_progress_key(&kept.key).as_deref() == Some(key.as_str())
            }) {
                if value.is_none()
                    && self
                        .pending_open
                        .as_ref()
                        .is_some_and(|kept| key == progress_key(&kept.key))
                {
                    if let Some(legacy) = self
                        .pending_open
                        .as_ref()
                        .and_then(|kept| legacy_progress_key(&kept.key))
                    {
                        context.store().load(legacy);
                        self.show(context);
                        return;
                    }
                }
                self.pending_memory = value;
                self.start_shelf_load(context);
            }
        }
        self.show(context);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self.removed_blob(name, &result) {
            self.show(context);
            return;
        }
        if self.removed_sent(name) {
            return;
        }
        if self
            .sent_load
            .as_ref()
            .is_some_and(|load| load.name() == name)
        {
            self.advance_sent(context, &result);
            self.show(context);
            return;
        }
        if self
            .local_load
            .as_ref()
            .is_some_and(|load| load.name() == name)
        {
            self.advance_local_load(context, &result);
            self.show(context);
            return;
        }
        if self
            .import
            .as_ref()
            .is_some_and(|import| import.receipt().digest == name)
        {
            let import = self.import.as_mut().expect("matching import");
            if import.stage() == ImportStage::Cancelled {
                self.import = None;
            } else {
                import.on_shelf(context, name, &result);
            }
            self.show(context);
            return;
        }
        if self
            .upload
            .as_ref()
            .is_some_and(|(upload, _)| upload.name() == name)
        {
            self.advance_upload(context, &result);
        } else if self
            .shelf_load
            .as_ref()
            .is_some_and(|load| load.name() == name)
        {
            self.advance_shelf_load(context, &result);
        } else if self
            .partial_load
            .as_ref()
            .is_some_and(|load| load.name() == name)
        {
            self.advance_partial_load(context, &result);
        }
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == PARTIAL_META {
            self.saved_metadata(context, &result);
            self.show(context);
            return;
        }
        if key == server::KEY {
            self.server.saved(context, &result);
            self.show(context);
            return;
        }
        if self
            .import
            .as_ref()
            .is_some_and(|import| import.receipt().digest == key)
        {
            let import = self.import.as_mut().expect("matching import");
            if import.stage() == ImportStage::Cancelled {
                self.import = None;
            } else {
                import.on_save(key, &result);
                if import.is_available() {
                    self.previews.publish(context, key);
                    if let Some(entry) = self.import_entry.clone() {
                        if self.remember(context, entry) {
                            self.tidy_sent(context);
                            self.finish_library(context);
                        } else {
                            self.import = None;
                            self.route = Route::Library;
                        }
                    }
                }
            }
            self.show(context);
            return;
        }
        if key == LIBRARY {
            if let Some(library) = &mut self.library {
                library.saved(context, &result);
            }
            self.finish_library(context);
            self.sync_progress_status();
        }
        if self
            .progress_active
            .as_ref()
            .is_some_and(|(active, _)| active == key)
        {
            self.observe_progress(context, &result);
        }
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.save_reading_state(context);
        self.server.pump(context);
        if let Some(library) = &mut self.library {
            library.pump(context);
        }
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.cancel_download(context, false);
        self.on_background(context);
    }

    fn can_suspend(&self) -> bool {
        self.library
            .as_ref()
            .is_some_and(|library| library.status() == DraftStatus::Saved)
            && self
                .progress
                .values()
                .all(|draft| draft.status() == DraftStatus::Saved)
            && self.server.can_suspend()
            && !self.recovery_busy()
            && self.import.as_ref().is_none_or(|import| {
                import.failure().is_none()
                    && matches!(
                        import.stage(),
                        ImportStage::Ready | ImportStage::Preview | ImportStage::Cancelled
                    )
            })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one exhaustive catalog and reader action dispatcher"
    )]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.route == Route::ImportHelp {
            self.notice = None;
            if action == action_id("import-help-next") {
                self.import_help_page = (self.import_help_page + 1).min(3);
            } else if action == ActionId::BACK {
                if self.import_help_page == 0 {
                    self.route = if self.help_from_sent {
                        Route::Sent
                    } else {
                        Route::Library
                    };
                } else {
                    self.import_help_page -= 1;
                }
            } else if action == action_id("load-sideload") {
                self.load_volume(context);
            } else if action == action_id("sample-comic") {
                self.load_sample(context.panel_shows_colour());
            }
            self.show(context);
            return;
        }
        if self.route == Route::Sent {
            if action == ActionId::BACK {
                self.route = Route::Library;
            } else if action == action_id("usb-help") {
                self.import_help_page = 0;
                self.help_from_sent = true;
                self.route = Route::ImportHelp;
            } else if action == action_id("sample-comic") {
                self.load_sample(context.panel_shows_colour());
            } else if action == action_id("sent-next") {
                self.sent_page += 1;
            } else if action == action_id("sent-previous") {
                self.sent_page = self.sent_page.saturating_sub(1);
            } else if let Some(index) =
                (0..self.sent.len()).find(|index| action == action_id(&format!("sent-{index}")))
            {
                self.choose_sent(context, index);
            }
            self.show(context);
            return;
        }
        if self.route == Route::Server {
            if self.server.on_action(context, action) == Some(kobo_sdk::provider::Event::Closed) {
                self.route = Route::Library;
            }
            self.show(context);
            return;
        }
        if self.route == Route::Import {
            if action == ActionId::BACK
                || action == action_id("import-cancel")
                || action == action_id("import-replace")
            {
                self.cancel_import();
            } else if action == action_id("retry-library") {
                if let Some(library) = &mut self.library {
                    library.retry(context);
                }
            } else if let Some(import) = &mut self.import {
                if action == action_id("import-confirm") || action == action_id("import-retry") {
                    import.begin(context);
                } else if action == action_id("import-open")
                    && import.is_available()
                    && self
                        .library
                        .as_ref()
                        .is_some_and(|library| library.status() == DraftStatus::Saved)
                {
                    let kept = Kept {
                        key: import.receipt().digest.clone(),
                        title: import.receipt().title.clone(),
                        pages: 0,
                        rtl: false,
                    };
                    self.import = None;
                    self.import_entry = None;
                    self.route = Route::Library;
                    self.open_kept(context, &kept);
                }
            }
            self.show(context);
            return;
        }
        if self.route == Route::Reader {
            if let Some(view) = &mut self.view {
                match view.act(context, action) {
                    ComicOutcome::RetrySave => {
                        self.retry_progress(context);
                        self.show(context);
                        return;
                    }
                    ComicOutcome::Changed => {
                        self.save_reading_state(context);
                        self.show(context);
                        return;
                    }
                    ComicOutcome::Exit => {
                        self.save_reading_state(context);
                        if let Some(mut view) = self.view.take() {
                            view.close(context);
                        }
                        self.route = Route::Library;
                        self.show(context);
                        return;
                    }
                    ComicOutcome::Elsewhere => {}
                }
            }
        }
        if self.route == Route::Search {
            match self.search.handle(action) {
                Some(Typing::Submitted(entered)) => {
                    self.query = entered;
                    self.catalog_page = 0;
                    self.route = Route::Catalog;
                }
                Some(Typing::Changed) => {}
                Some(_) => self.route = Route::Catalog,
                None => {
                    // Back reaches the application only when the runtime is
                    // not holding the field, and then it leaves the search.
                    if action == ActionId::BACK {
                        self.search.close();
                        self.route = Route::Catalog;
                    }
                }
            }
            self.show(context);
            return;
        }
        if action == action_id("shelf-previous") {
            self.library_page = self.library_page.saturating_sub(1);
        } else if action == action_id("shelf-next") {
            self.library_page =
                (self.library_page + 1).min(self.library_pages(context).len().saturating_sub(1));
        } else if action == action_id("retry-all-saves") {
            self.retry_progress(context);
            if let Some(library) = &mut self.library {
                library.retry(context);
            }
        } else if action == action_id("retry-reading-save") {
            self.retry_progress(context);
        } else if action == ActionId::BACK {
            match self.route {
                Route::Download => {
                    self.cancel_download(context, false);
                    self.route = Route::Library;
                }
                Route::Reader | Route::SavingLibrary => {
                    self.save_reading_state(context);
                    self.route = Route::Library;
                }
                Route::Detail | Route::Search => self.route = Route::Catalog,
                // A filtered page lets go of its search before the page
                // itself, because the runtime's field cannot be submitted
                // empty to clear it the way the old keys could.
                Route::Catalog if !self.query.is_empty() => {
                    self.query.clear();
                    self.catalog_page = 0;
                }
                Route::Catalog => {
                    if let Some((task, _)) = self.task.take() {
                        context.cancel(task);
                    }
                    if let Some((url, feed, page, before, query)) = self.history.pop() {
                        self.catalog_before = before;
                        self.catalog_url = url;
                        self.catalog = Some(feed);
                        self.catalog_page = page;
                        self.query = query;
                    } else {
                        self.route = Route::Library;
                    }
                }
                Route::Library
                | Route::Import
                | Route::Server
                | Route::ImportHelp
                | Route::Sent => {}
            }
        } else if action == action_id("retry-library") {
            if let Some(library) = &mut self.library {
                library.retry(context);
            } else {
                context.store().load(LIBRARY);
            }
        } else if action == action_id("sample-comic") {
            self.load_sample(context.panel_shows_colour());
        } else if action == action_id("load-sideload") {
            self.load_sideload(context);
        } else if action == action_id("show-download") {
            self.route = Route::Download;
        } else if action == action_id("browse-komga") {
            self.cancel_download(context, false);
            self.history.clear();
            self.catalog_before = 0;
            self.query.clear();
            self.route = Route::Server;
        } else if action == action_id("retry-catalog") {
            // Which also holds that the last screen is wanted, where the page
            // that failed was being turned back to.
            let page = self.catalog_page;
            self.fetch_catalog(context, self.catalog_url.clone());
            self.catalog_page = page;
        } else if action == action_id("search") {
            self.search.open_with(self.query.clone());
            self.route = Route::Search;
        } else if action == action_id("download") {
            self.begin_download(context);
        } else if action == action_id("detail-rtl") || action == action_id("rtl") {
            self.rtl = !self.rtl;
            if let Some(opened) = &mut self.opened {
                opened.rtl = self.rtl;
                let kept = opened.clone();
                self.remember(context, kept);
            }
        } else if action == action_id("next") {
            self.turn(context, true);
        } else if action == action_id("previous") {
            self.turn(context, false);
        } else if action == action_id("pause-download") {
            self.cancel_download(context, false);
            self.notice = Some("Download paused.".to_owned());
        } else if action == action_id("retry") {
            self.retry_download(context);
        } else if action == action_id("cancel-download") {
            self.cancel_download(context, true);
        } else if let Some(index) = (0..self.library_entries().len()).find(|index| {
            action == action_id(&format!("kept-{}", self.library_entries()[*index].key))
        }) {
            let kept = self.library_entries()[index].clone();
            self.open_kept(context, &kept);
        } else if self.route == Route::Catalog {
            if action == action_id("catalog-page-back") {
                self.turn_catalog(context, false);
            } else if action == action_id("catalog-page-next") {
                self.turn_catalog(context, true);
            } else if let Some(index) = self.catalog.as_ref().and_then(|feed| {
                (0..feed.navigation.len())
                    .find(|index| action == action_id(&format!("section-{index}")))
            }) {
                let url = self.catalog.as_ref().expect("catalog").navigation[index]
                    .href
                    .clone();
                self.follow_catalog(context, url);
            } else if let Some(publication) = self.catalog.as_ref().and_then(|feed| {
                feed.publications
                    .iter()
                    .enumerate()
                    .find(|(index, _)| action == action_id(&format!("volume-{index}")))
                    .map(|(_, publication)| publication.clone())
            }) {
                self.rtl = false;
                self.select_publication(context, publication);
            }
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if let Some(event) = self.server.setup.on_task(task, &outcome) {
            if let kobo_sdk::provider::Event::Response(bytes) = event {
                let url = self.server.catalog_url();
                match komga::parse(&bytes, &url) {
                    Ok(feed) if self.server.setup.verified() && self.server.is_saved() => {
                        self.catalog = Some(feed);
                        self.catalog_url = url;
                        self.catalog_page = 0;
                        self.notice = None;
                        self.route = Route::Catalog;
                    }
                    _ => self.server.setup.invalid_response(),
                }
            }
            self.show(context);
            return;
        }
        if self
            .view
            .as_mut()
            .is_some_and(|view| view.woke(context, task, &outcome))
        {
            return;
        }
        if self.covers.on_task(context, task, &outcome) {
            self.show(context);
            return;
        }
        let Some((_, awaiting)) = self.task.take_if(|(known, _)| *known == task) else {
            return;
        };
        match (awaiting, outcome) {
            (Awaiting::Catalog, TaskOutcome::Completed(bytes)) => {
                match komga::parse(&bytes, &self.catalog_url) {
                    Ok(feed) => {
                        self.catalog = Some(feed);
                        self.notice = None;
                        // Turned back to, so its screens are no longer before
                        // the one on show.
                        if self.catalog_page == usize::MAX {
                            let pages = self.catalog_pages(context).len().max(1);
                            self.catalog_page = pages.saturating_sub(1);
                            self.catalog_before = self.catalog_before.saturating_sub(pages);
                        }
                    }
                    Err(_) => self.notice = Some("This library page could not be read.".to_owned()),
                }
            }
            (Awaiting::Cover, TaskOutcome::Completed(bytes)) => self.set_cover(context, &bytes),
            (Awaiting::Comic, TaskOutcome::Completed(chunk)) => {
                let result = self
                    .transfer
                    .as_mut()
                    .expect("comic task has transfer")
                    .append(&chunk);
                match result {
                    Ok(transfer::Step::Checked | transfer::Step::Held) => {
                        self.fetch_next_chunk(context);
                    }
                    Ok(step) => self.save_transfer(context, step == transfer::Step::Complete),
                    Err(error) => {
                        self.paused = true;
                        self.notice = Some(error.into());
                    }
                }
            }
            (_, TaskOutcome::Failed(kobo_sdk::TaskError::NoCredential)) => {
                self.paused = true;
                self.notice =
                    Some("Open Browse and update Account details, then try again.".to_owned());
            }
            (_, TaskOutcome::Failed(error)) => {
                self.paused = true;
                self.notice = Some(Failure::of(error).naming("home library"));
            }
            (_, TaskOutcome::Cancelled) => {}
        }
        self.show(context);
    }
}

fn shelf_key(identity: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in identity.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("comic-{hash:016x}.cbz")
}

fn progress_key(key: &str) -> String {
    kobo_net::sha256::hex_digest(format!("cobalt.panels.position.v1\0{key}").as_bytes())
}

fn legacy_progress_key(key: &str) -> Option<String> {
    let legacy = format!("place-{key}");
    kobo_sdk::is_valid_key(&legacy).then_some(legacy)
}

fn main() -> ExitCode {
    match kobo_sdk::run("panels", Panels::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("panels: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod recovery_tests;
