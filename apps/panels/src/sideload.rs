//! Local comic preview, verification and cancellation.

use super::{
    archive, transfer, Context, Failure, Format, Import, ImportStage, Kept, Panels, Route,
    ShelfDownload, ShelfProgress, StoreResult, SIDELOAD,
};

/// Said on the guide's last page when Check for comic finds no file.
pub(super) const MISSING_VOLUME: &str =
    "No volume.cbz in .adds/cobalt/data/panels yet. Check the folder and the name, then check again.";

impl Panels {
    pub(super) fn import_help_screen(&self) -> kobo_sdk::Screen {
        let screen = kobo_sdk::ScreenBuilder::new("panels-import-help")
            .top_bar("Add comic")
            .owns_back(true)
            .page_position(u16::try_from(self.import_help_page + 1).unwrap_or(1), 4);
        let screen = match &self.notice {
            Some(notice) => screen.banner(kobo_sdk::BannerLevel::Attention, notice),
            None => screen,
        };
        match self.import_help_page {
            0 => screen.heading("Connect by USB")
                .text("Choose Connect on your reader. Open the reader drive on your computer.")
                .action_bar([("sample-comic", "Sample"), ("import-help-next", "Next")]).build(),
            1 => screen.heading("Open this folder")
                .text(".adds/cobalt/data/panels")
                .text("Show hidden folders. Create panels if needed.")
                .bottom_action("import-help-next", "Next").build(),
            2 => screen.heading("Copy your CBZ file")
                .text("Copy your comic into the folder. Name the copy volume.cbz.")
                .text("Use a CBZ file up to 32 MB.")
                .bottom_action("import-help-next", "Next").build(),
            _ => screen.heading("Return to Panels")
                .text("Eject the drive safely. Unplug the cable and reopen Panels. Choose Add comic to preview your file.")
                .bottom_action("load-sideload", "Check for comic").build(),
        }
    }

    pub(super) fn load_sample(&mut self, colour: bool) {
        if self.library.is_none()
            || self.local_load.is_some()
            || self.import.is_some()
            || self.pending_open.is_some()
            || self.shelf_load.is_some()
        {
            return;
        }
        self.route = Route::Import;
        self.notice = None;
        self.preview_comic(
            include_bytes!("../assets/a-small-garden.cbz").to_vec(),
            colour,
        );
    }

    fn preview_comic(&mut self, bytes: Vec<u8>, colour: bool) {
        let preview = archive::inspect(&bytes)
            .map_err(|error| error.to_string())
            .and_then(|comic| {
                let thumbnail = super::previews::from_comic(&bytes, &comic, colour);
                // The title the computer sent it under beats a guess: a CBZ
                // with no ComicInfo used to arrive as "Added comic".
                let title = comic
                    .metadata
                    .title
                    .as_deref()
                    .or(self.sent_from.as_ref().map(|sent| sent.title.as_str()))
                    .unwrap_or("Added comic");
                let import = Import::new(title, Format::Cbz, bytes)?;
                let entry = Kept {
                    key: import.receipt().digest.clone(),
                    title: import.receipt().title.clone(),
                    pages: comic.pages.len(),
                    rtl: comic.metadata.right_to_left.unwrap_or(false),
                };
                Ok((import, entry, thumbnail))
            });
        match preview {
            Ok((import, entry, thumbnail)) => {
                self.previews.staged = thumbnail.map(|bytes| (entry.key.clone(), bytes));
                self.import = Some(import);
                self.import_entry = Some(entry);
            }
            Err(error) => {
                self.notice = Some(error);
                self.route = Route::Library;
                if let Some(sent) = self.sent_from.take() {
                    self.add_failed.insert(sent.sha256);
                }
            }
        }
    }

    /// Add comic: the comics sent from the computer when there are any,
    /// otherwise the file copied over USB.
    pub(super) fn load_sideload(&mut self, context: &mut Context) {
        if !self.sent.is_empty() {
            self.sent_page = 0;
            self.route = Route::Sent;
            return;
        }
        self.load_volume(context);
    }

    /// Reads the comic copied over USB to its one fixed name.
    pub(super) fn load_volume(&mut self, context: &mut Context) {
        if self.library.is_none()
            || self.local_load.is_some()
            || self.import.is_some()
            || self.pending_open.is_some()
            || self.shelf_load.is_some()
        {
            return;
        }
        self.checking_from_guide = self.route == Route::ImportHelp;
        self.route = Route::Import;
        self.notice = None;
        let mut load = ShelfDownload::new(SIDELOAD).at_most(transfer::MAX_COMIC);
        load.start(context);
        self.local_load = Some(load);
    }

    pub(super) fn cancel_import(&mut self) {
        if let Some(import) = &mut self.import {
            let pending = import.failure().is_none()
                && matches!(
                    import.stage(),
                    ImportStage::CheckingExisting
                        | ImportStage::Writing
                        | ImportStage::Verifying
                        | ImportStage::SavingReceipt
                );
            import.cancel();
            if !pending {
                self.import = None;
            }
        }
        self.import_entry = None;
        self.previews.staged = None;
        self.sent_from = None;
        self.adding = false;
        // Drain an outstanding read before allowing another import of the same file.
        self.route = Route::Library;
    }

    pub(super) fn advance_local_load(&mut self, context: &mut Context, result: &StoreResult) {
        if self.route != Route::Import {
            self.local_load = None;
            return;
        }
        let Some(load) = &mut self.local_load else {
            return;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.local_load.take().expect("active local load").take();
                self.preview_comic(bytes, context.panel_shows_colour());
                if self.adding {
                    if let Some(import) = &mut self.import {
                        let _ = import.begin(context);
                    } else {
                        self.stop_adding();
                    }
                }
            }
            ShelfProgress::Failed(error) => {
                self.local_load = None;
                if self.adding {
                    self.stop_adding();
                } else if self.sent_from.take().is_some() {
                    self.route = Route::Library;
                    self.notice = Some(
                        "That comic is no longer on the reader. Send it again from your computer."
                            .into(),
                    );
                } else if error == kobo_sdk::StoreError::Missing {
                    // From the guide's last page the owner has just copied
                    // the file, or thinks so: say it is not there, on the
                    // page that names the next step, rather than starting
                    // the guide again as if Check for comic had not been
                    // tapped.
                    if self.checking_from_guide {
                        self.import_help_page = 3;
                        self.notice = Some(MISSING_VOLUME.into());
                    } else {
                        self.import_help_page = 0;
                        self.help_from_sent = false;
                    }
                    self.route = Route::ImportHelp;
                } else {
                    self.route = Route::Library;
                    self.notice = Some(Failure::storing(error).advice.into());
                }
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
        }
    }
}
