//! Offline Flashcards review for bundles prepared by `flashcards-import`.
//!
//! The app consumes only host-prepared, Cobalt-owned neutral bundles. Imported
//! HTML is already converted to bounded text and semantic emphasis; no card
//! can execute script, resolve a path, or open a network socket.

mod decks;
use decks::Picker;
mod ranges;
#[cfg(test)]
use kobo_flashcards_format::decode;
use kobo_flashcards_format::{
    card_text_font, digest_hex, parse_review_log, validate_review_log, verify_card_images,
    AttachmentKind, BundleManifest, Card, CardTextFont, CardTextSpan, FormatError, ParsedBundle,
    ReviewRecord, DEVICE_DISTRIBUTION_DOCUMENTS, JAPANESE_FONT, MAX_REVIEW_LOG_BYTES,
};
use kobo_sdk::{
    action_id, ActionId, BandAlign, Chrome, Context, ControlState, FontHandle, Glyph, KoboApp,
    LayoutIssueKind, LogLevel, ParagraphAlignment, ParagraphPresentation, PictureHandle,
    RichTextSpan, Screen, ScreenBuilder, ShelfDownload, ShelfProgress, ShelfUpload, SlotWidth,
    Space, StoreError, StoreResult, TextPresentation, TilePicture, MAX_SHELF_CHUNK,
};
use kobo_ui::TextScale;
mod sample;
mod scheduler;
mod study;

use std::collections::BTreeSet;
use std::process::ExitCode;
use study::Study;

const BUNDLE_NAME: &str = "collection.cobfc";
const REVIEW_LOG_NAME: &str = "cobalt-review-log.ndjson";
/// The owner's review settings. Kept in the app's store, not on the shelf
/// beside the collection, so a new push from the computer never resets them.
const SETTINGS: &str = "review-settings-v1";
const JAPANESE_FONT_HANDLE: FontHandle = FontHandle(1);
const PICTURE_HANDLE: PictureHandle = PictureHandle(1);
const NOTICE: &str = "Flashcards reviews host-prepared Cobalt bundles offline. The device contains no linked study-engine code, requests no remote-network capability, and uses only Cobalt's required local runtime IPC. Applicable device licences are in Licences & about.";
const CARD_PRESENTATION: ParagraphPresentation = ParagraphPresentation {
    alignment: ParagraphAlignment::Start,
    line_height_percent: 100,
    margin_before_em: 30,
    margin_after_em: 30,
    ..ParagraphPresentation::PLAIN
};
const DECK_PRESENTATION: ParagraphPresentation = ParagraphPresentation {
    alignment: ParagraphAlignment::Center,
    line_height_percent: 110,
    margin_before_em: 0,
    margin_after_em: 20,
    ..ParagraphPresentation::PLAIN
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Loading,
    FirstUse,
    Decks,
    Review,
    Settings,
    Notices,
    NoticeDocument,
    Problem,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProblemKind {
    Corrupt,
    UnsafeMedia,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Grade {
    Again,
    Hard,
    Good,
    Easy,
}

impl Grade {
    const ALL: [Self; 4] = [Self::Again, Self::Hard, Self::Good, Self::Easy];

    const fn action(self) -> &'static str {
        match self {
            Self::Again => "again",
            Self::Hard => "hard",
            Self::Good => "good",
            Self::Easy => "easy",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
        }
    }

    fn from_action(action: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|grade| grade.action() == action)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct StyledPage {
    text: String,
    spans: Vec<CardTextSpan>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct NoticeDocument {
    title: &'static str,
    pages: Vec<Vec<String>>,
}

#[derive(Clone, Debug)]
struct ReviewScreenModel {
    deck: String,
    status: String,
    details: Option<String>,
    attachment_note: Option<String>,
    media_note: Option<String>,
    picture: Option<TilePicture>,
    answer: bool,
    saving: Option<Grade>,
    japanese_font: Option<FontHandle>,
    menu_open: bool,
    page: usize,
    pages: usize,
    /// The size the card's own words are set at, above the reader's own.
    hero_scale: TextScale,
    /// The question, shown above the answer on the answer's first page.
    question: Option<StyledPage>,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent retained UI and transfer states are not one state machine"
)]
struct Flashcards {
    view: View,
    return_view: View,
    problem: Option<(ProblemKind, String)>,
    menu_open: bool,
    library_download: Option<ranges::Range>,
    indexed: Option<(u32, u32)>,
    media_read: Option<ranges::PictureRead>,
    sample_upload: Option<ShelfUpload>,
    sample_saving: bool,
    review_download: Option<ShelfDownload>,
    resume_download: Option<ShelfDownload>,
    review_upload: Option<ShelfUpload>,
    /// The review log exactly as this app last wrote it, while nothing says
    /// the file has changed since.
    written_log: Option<Vec<u8>>,
    /// Whether the end of the log on the shelf has been asked for, to compare
    /// with `written_log`.
    checking_log: bool,
    bundle: Option<ParsedBundle>,
    bundle_digest: String,
    selected: BTreeSet<usize>,
    /// Today's cards and every grade's next day, once the review log is read.
    study: Option<Study>,
    /// A fixed reader day, so tests do not depend on the calendar.
    fixed_day: Option<i64>,
    answer: bool,
    saving: bool,
    pending_grade: Option<Grade>,
    pending_card_id: Option<i64>,
    pending_review: Option<String>,
    show_details: bool,
    /// Which page of Review settings is showing.
    settings_page: usize,
    deck_path: Vec<(String, usize)>,
    deck_page: usize,
    deck_pages: Vec<Vec<usize>>,
    card_page: usize,
    card_pages: Vec<StyledPage>,
    notice_page: usize,
    /// Which page of the licences list is showing.
    notice_index_page: usize,
    notice_documents: Vec<NoticeDocument>,
    notice_document: Option<usize>,
    loading_received: u64,
    loading_total: Option<u64>,
    loading_bucket: Option<u8>,
    /// The header contains the content digest, even for equal-sized replacements.
    loaded_header: Vec<u8>,
    checking_shelf: bool,
    picture: Option<TilePicture>,
    media_message: Option<String>,
    japanese_font: Option<FontHandle>,
}

impl Default for Flashcards {
    fn default() -> Self {
        Self {
            view: View::Loading,
            sample_upload: None,
            sample_saving: false,
            return_view: View::Decks,
            problem: None,
            menu_open: false,
            library_download: None,
            indexed: None,
            media_read: None,
            review_download: None,
            resume_download: None,
            review_upload: None,
            written_log: None,
            checking_log: false,
            bundle: None,
            bundle_digest: String::new(),
            selected: BTreeSet::new(),
            study: None,
            fixed_day: None,
            answer: false,
            saving: false,
            pending_grade: None,
            pending_card_id: None,
            pending_review: None,
            show_details: false,
            settings_page: 0,
            deck_path: Vec::new(),
            deck_page: 0,
            deck_pages: Vec::new(),
            card_page: 0,
            card_pages: Vec::new(),
            notice_page: 0,
            notice_index_page: 0,
            notice_documents: Vec::new(),
            notice_document: None,
            loading_received: 0,
            loading_total: None,
            loading_bucket: None,
            loaded_header: Vec::new(),
            checking_shelf: false,
            picture: None,
            media_message: None,
            japanese_font: None,
        }
    }
}

impl Flashcards {
    fn screen(&self, context: &Context) -> Screen {
        match self.view {
            View::Loading => loading_screen(
                context,
                self.loading_received,
                self.loading_total,
                self.sample_saving,
            ),
            View::FirstUse => first_use_screen(&context.metrics(), self.menu_open),
            View::Decks => self.deck_picker(),
            View::Review => self.review(context),
            View::Settings => {
                let pages = settings_pages(context, self.show_details);
                let page = self.settings_page.min(pages.len().saturating_sub(1));
                settings_screen(self.show_details, &pages[page], (page, pages.len()))
            }
            View::Notices => self.notice_index(context),
            View::NoticeDocument => self.notice(),
            View::Problem => {
                let (kind, message) = self.problem.as_ref().map_or(
                    (
                        ProblemKind::Corrupt,
                        "The collection could not be opened.".to_owned(),
                    ),
                    |(kind, message)| (*kind, message.clone()),
                );
                problem_screen(kind, &message, self.menu_open)
            }
        }
    }

    /// The reader's day, from the clock at the reader's own offset.
    fn today(&self) -> i64 {
        self.fixed_day.unwrap_or_else(|| {
            use kobo_sdk::clock::{Clock, SystemClock};
            SystemClock::reader()
                .now()
                .ok()
                .and_then(kobo_sdk::clock::Snapshot::local_day)
                .unwrap_or(0)
        })
    }

    fn selection(&self) -> Option<&BTreeSet<usize>> {
        (!self.selected.is_empty()).then_some(&self.selected)
    }

    /// Cards due today in the chosen decks, in scheduler order.
    fn active_card_ids(&self) -> Vec<i64> {
        match (&self.bundle, &self.study) {
            (Some(bundle), Some(study)) => study.due(bundle.manifest(), self.selection()),
            _ => Vec::new(),
        }
    }

    fn current_card(&self) -> Option<&Card> {
        let bundle = self.bundle.as_ref()?;
        let card_id = *self.active_card_ids().first()?;
        let index = bundle
            .manifest()
            .cards
            .binary_search_by_key(&card_id, |card| card.id)
            .ok()?;
        bundle.manifest().cards.get(index)
    }

    /// Cards in the selection already done for today.
    fn reviewed_count(&self) -> usize {
        match (&self.bundle, &self.study) {
            (Some(bundle), Some(study)) => study.cleared_today(bundle.manifest(), self.selection()),
            _ => 0,
        }
    }

    /// Days from today until the selection next has a card due.
    fn days_until_next(&self) -> Option<i64> {
        let (Some(bundle), Some(study)) = (&self.bundle, &self.study) else {
            return None;
        };
        study
            .next_due_day(bundle.manifest(), self.selection())
            .map(|day| day - study.today())
    }

    fn selected_deck_name(&self) -> String {
        if self.selected.len() > 1 {
            if let Some(study) = &self.study {
                let mut roots = self.selected.iter().map(|&index| {
                    study.groups()[index]
                        .name
                        .split("::")
                        .next()
                        .unwrap_or_default()
                });
                if let Some(root) = roots.next() {
                    if roots.all(|other| other == root) {
                        return deck_label(root);
                    }
                }
            }
            return format!("{} decks", self.selected.len());
        }
        self.selected
            .first()
            .and_then(|index| self.study.as_ref()?.groups().get(*index))
            .map_or_else(
                || "All due cards".to_owned(),
                |group| deck_label(&group.name),
            )
    }

    fn deck_picker(&self) -> Screen {
        let choices = self.deck_choices();
        let page_count = self.deck_pages.len().max(1);
        let page = self.deck_page.min(page_count - 1);
        let indices = self
            .deck_pages
            .get(page)
            .cloned()
            .unwrap_or_else(|| (0..choices.rows.len()).collect());
        self.picker_page(&choices, &indices, page, page_count)
    }

    fn picker_page(
        &self,
        choices: &Picker,
        indices: &[usize],
        page: usize,
        page_count: usize,
    ) -> Screen {
        let total = choices.due;
        let title = self.deck_path.last().map_or_else(
            || "Flashcards".to_owned(),
            |(path, _)| bounded_label(path.rsplit("::").next().unwrap_or(path), "Flashcards"),
        );
        let mut screen = ScreenBuilder::new("flashcards-decks")
            .top_bar(title)
            .owns_back(!self.deck_path.is_empty())
            .top_bar_overflow(
                "more",
                self.menu_open,
                [
                    ("refresh-collection", "Reload decks"),
                    ("settings", "Review settings"),
                    ("notices", "Licences & about"),
                ],
            );
        if choices.rows.is_empty() {
            return screen
                .splash(Some(Glyph::Check), "No cards due", next_due_sentence(None))
                .bottom_action("retry", "Reload decks")
                .build();
        }
        let selected = choices.selected;
        let available = choices.available;
        let title = if available {
            "Choose decks"
        } else {
            "Done for today"
        };
        let count = self.selected.len();
        let status = if count == 0 {
            format!("{total} due")
        } else {
            format!("{count} selected")
        };
        let shown: Vec<_> = indices
            .iter()
            .filter_map(|index| choices.rows.get(*index))
            .collect();
        screen = screen
            .section_with_value(title, status)
            .rows(shown.iter().map(|choice| {
                (
                    choice.action.clone(),
                    choice.title.clone(),
                    choice.summary.clone(),
                    if choice.checked {
                        Glyph::Check
                    } else if choice.folder.is_some() || choice.action == "deck-all" {
                        Glyph::Stack
                    } else if !choice.members.is_empty() {
                        Glyph::Circle
                    } else {
                        Glyph::Book
                    },
                )
            }));
        // The cards still due in each deck as a count the runtime draws at a
        // fixed width, so a deck name does not rewrap as the count falls
        // through a session. A deck with nothing left carries none; its
        // summary already says how many were done today.
        for choice in &shown {
            if choice.folder.is_some() {
                screen =
                    screen.row_button(&choice.action, format!("open-{}", choice.action), "Open");
                continue;
            }
            if choice.due == 0 {
                continue;
            }
            screen = screen.row_badge(
                &choice.action,
                u32::try_from(choice.due).unwrap_or(u32::MAX),
            );
        }
        if shown.iter().any(|choice| {
            !choice.title.is_ascii()
                && matches!(card_text_font(&choice.title), Ok(CardTextFont::Japanese))
        }) {
            if let Some(font) = self.japanese_font {
                screen = screen.reading(true).reading_font(font);
            }
        }
        if page_count > 1 {
            screen = screen
                .page_turns("deck-page-prev", "deck-page-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(page_count).unwrap_or(u16::MAX),
                );
        }
        self.picker_footer(screen, available, selected)
    }

    fn picker_footer(&self, mut screen: ScreenBuilder, available: bool, selected: usize) -> Screen {
        if available {
            screen = screen.fill().primary_button_with_state(
                "start-review",
                if selected == 0 {
                    "Select a deck to start".to_owned()
                } else {
                    format!("Start review · {selected}")
                },
                if selected == 0 {
                    ControlState::Disabled
                } else {
                    ControlState::Enabled
                },
            );
        } else {
            if self.reviewed_count() > 0 {
                screen = screen.text(reviewed_sentence(self.reviewed_count()));
            }
            screen = screen
                .text(next_due_sentence(self.days_until_next()))
                .bottom_action("retry", "Reload decks");
        }
        screen.build()
    }

    fn deck_choices(&self) -> Picker {
        let (Some(bundle), Some(study)) = (&self.bundle, &self.study) else {
            return Picker::default();
        };
        Picker::new(
            study.groups(),
            &study.deck_stats(bundle.manifest()),
            &self.selected,
            self.deck_path.last().map_or("", |(name, _)| name.as_str()),
        )
    }

    fn toggle_deck(&mut self, context: &mut Context, action: ActionId) -> bool {
        if page_turn(action).is_some() {
            return false;
        }
        let choices = self.deck_choices();
        for row in choices.rows {
            if action == action_id(&row.action) {
                if row.action == "deck-all" {
                    self.selected.clear();
                }
                for i in row.members {
                    if row.checked {
                        self.selected.remove(&i);
                    } else {
                        self.selected.insert(i);
                    }
                }
                context.set_screen(self.screen(context));
                return true;
            }
            if let Some(path) = row.folder {
                if action == action_id(&format!("open-{}", row.action)) {
                    self.deck_path.push((path, self.deck_page));
                    self.deck_page = 0;
                    self.prepare_deck_pages(context);
                    context.set_screen(self.screen(context));
                    return true;
                }
            }
        }
        false
    }

    fn review(&self, context: &Context) -> Screen {
        let completed = self.reviewed_count();
        let total = completed + self.active_card_ids().len();
        let Some(card) = self.current_card() else {
            let deck = self.selected_deck_name();
            let japanese_font = matches!(card_text_font(&deck), Ok(CardTextFont::Japanese))
                .then_some(self.japanese_font)
                .flatten();
            return done_screen(
                &deck,
                completed,
                self.days_until_next(),
                self.menu_open,
                japanese_font,
            );
        };
        let page_count = self.card_pages.len().max(1);
        let page = self.card_page.min(page_count - 1);
        let fallback;
        let shown = if let Some(page) = self.card_pages.get(page) {
            page
        } else {
            fallback = side_page(card, self.answer);
            &fallback
        };
        let saving = self.pending_grade.filter(|_| self.saving);
        let details = self.show_details.then(|| {
            let template = if matches!(
                card_text_font(&card.template_name),
                Ok(CardTextFont::Interface)
            ) {
                bounded_label(&card.template_name, "Imported template")
            } else {
                "Imported template".to_owned()
            };
            format!(
                "{} · {} prior review{}",
                template,
                card.repetitions,
                if card.repetitions == 1 { "" } else { "s" }
            )
        });
        let deck = self.selected_deck_name();
        let japanese_font = (matches!(
            card_text_font(side_text(card, self.answer)),
            Ok(CardTextFont::Japanese)
        ) || (self.answer
            && matches!(card_text_font(&card.front), Ok(CardTextFont::Japanese)))
            || matches!(card_text_font(&deck), Ok(CardTextFont::Japanese)))
        .then_some(self.japanese_font)
        .flatten();
        review_screen(
            &ReviewScreenModel {
                deck,
                status: review_status(saving, completed, total),
                details,
                attachment_note: side_attachment_summary(card, self.answer),
                media_note: self.media_message.clone(),
                picture: self.picture,
                answer: self.answer,
                saving,
                japanese_font,
                menu_open: self.menu_open,
                page,
                pages: page_count,
                hero_scale: hero_scale(context.metrics().text_scale),
                question: (self.answer && page == 0)
                    .then(|| question_above_answer(card))
                    .flatten(),
            },
            &shown.text,
            &shown.spans,
        )
    }

    /// Which documents go on which page of the licences list.
    ///
    /// One page wherever they all fit. At the largest text sizes, where a
    /// long title takes two lines, the list pages instead of running under
    /// Done.
    fn notice_index_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let counts = self
            .notice_documents
            .iter()
            .map(|document| notice_page_count(document.pages.len()))
            .collect::<Vec<_>>();
        let rows = self
            .notice_documents
            .iter()
            .zip(&counts)
            .map(|(document, count)| (document.title, NOTICE_SUMMARY, count.as_str()))
            .collect::<Vec<_>>();
        let whole = context.paginate_rows_with_trailing_after_section_at(
            &rows,
            true,
            kobo_sdk::Position::Elsewhere,
        );
        if whole.len() <= 1 {
            return whole;
        }
        context.paginate_rows_with_trailing_after_section_at(
            &rows,
            true,
            kobo_sdk::Position::AtTheFoot,
        )
    }

    fn notice_index(&self, context: &Context) -> Screen {
        let pages = self.notice_index_pages(context);
        let page = self.notice_index_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).cloned().unwrap_or_default();
        let rows = shown.into_iter().filter_map(|index| {
            let document = self.notice_documents.get(index)?;
            Some((
                format!("notice-document-{index}"),
                document.title,
                NOTICE_SUMMARY,
                Glyph::Note,
                notice_page_count(document.pages.len()),
            ))
        });
        let mut screen = ScreenBuilder::new("flashcards-notice-index")
            .top_bar("Licences & about")
            .owns_back(true)
            .section("On this device")
            .rows_with_trailing(rows);
        if pages.len() > 1 {
            screen = screen
                .page_turns("notice-index-prev", "notice-index-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.bottom_action("screen-back", "Done").build()
    }

    fn notice(&self) -> Screen {
        let fallback = NoticeDocument {
            title: "Flashcards",
            pages: vec![vec![NOTICE.to_owned()]],
        };
        let document = self
            .notice_document
            .and_then(|index| self.notice_documents.get(index))
            .unwrap_or(&fallback);
        let total = document.pages.len().max(1);
        let page = self.notice_page.min(total - 1);
        let paragraphs = document
            .pages
            .get(page)
            .map_or(&[] as &[String], Vec::as_slice);
        let mut screen = ScreenBuilder::new("flashcards-notices")
            .top_bar(document.title)
            .owns_back(true);
        for paragraph in paragraphs {
            screen = screen.text(paragraph);
        }
        screen = screen.bottom_action("notice-index", "Licences");
        if total > 1 {
            screen = screen
                .page_turns("notice-prev", "notice-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(total).unwrap_or(u16::MAX),
                );
        }
        screen.build()
    }

    fn start_download(&mut self, context: &mut Context) {
        self.bundle = None;
        self.study = None;
        self.indexed = None;
        self.media_read = None;
        self.picture = None;
        self.written_log = None;
        let download = ranges::Range::default();
        download.start(context);
        self.library_download = Some(download);
        self.sample_saving = false;
        self.view = View::Loading;
        self.problem = None;
        self.loading_received = 0;
        self.loading_total = None;
        self.loading_bucket = None;
        context.set_screen(self.screen(context));
    }

    fn finish_download(&mut self, context: &mut Context) {
        let Some(download) = self.library_download.take() else {
            return;
        };
        let size = download.size.unwrap_or_default();
        let bytes = download.bytes;
        self.loaded_header =
            bytes[..bytes.len().min(kobo_flashcards_format::HEADER_BYTES)].to_vec();
        match kobo_flashcards_format::decode_index(&bytes, u64::from(size)) {
            Ok(mut bundle) => {
                self.indexed = (bundle.manifest().format_version
                    == kobo_flashcards_format::INDEXED_VERSION)
                    .then_some((u32::try_from(bytes.len()).expect("bounded index"), size));
                if self.indexed.is_none()
                    && verify_card_images(&bundle, &bundle.manifest().review_queue.card_ids)
                        .is_err()
                {
                    self.set_problem(
                        context,
                        ProblemKind::UnsafeMedia,
                        "A card image is missing, damaged, or outside the safe display rules.",
                    );
                    return;
                }
                bundle.drop_host_records();
                let needs_japanese = needs_japanese(bundle.manifest());
                if needs_japanese && self.japanese_font.is_none() {
                    self.japanese_font = context.put_font(
                        JAPANESE_FONT_HANDLE,
                        "CobaltJapanese-Regular.otf",
                        JAPANESE_FONT.to_vec(),
                    );
                }
                if needs_japanese && self.japanese_font.is_none() {
                    self.set_problem(
                        context,
                        ProblemKind::Corrupt,
                        "The bundled Japanese text face could not be loaded on this Kobo.",
                    );
                    return;
                }
                self.bundle_digest = digest_hex(&bytes);
                self.bundle = Some(bundle);
                self.selected.clear();
                self.deck_path.clear();
                self.deck_page = 0;
                self.study = None;
                self.answer = false;
                self.saving = false;
                self.pending_grade = None;
                self.pending_card_id = None;
                self.pending_review = None;
                self.picture = None;
                self.media_message = None;
                let mut resume = ShelfDownload::new(REVIEW_LOG_NAME).at_most(MAX_REVIEW_LOG_BYTES);
                resume.start(context);
                self.resume_download = Some(resume);
                self.loading_received = 0;
                self.loading_total = None;
                self.loading_bucket = None;
                self.view = View::Loading;
                context.set_screen(self.screen(context));
            }
            Err(error) => {
                self.set_problem(
                    context,
                    ProblemKind::Corrupt,
                    &bundle_rejection_message(&error),
                );
            }
        }
    }

    fn set_problem(&mut self, context: &mut Context, kind: ProblemKind, message: &str) {
        self.view = View::Problem;
        self.problem = Some((kind, message.to_owned()));
        self.menu_open = false;
        context.set_screen(self.screen(context));
    }

    fn prepare_deck_pages(&mut self, context: &Context) {
        let choices = self.deck_choices();
        // Reserve the page-turn controls on every trial. Measure the actual
        // summaries and button so large type and long subdeck names still fit.
        let metrics = context.metrics();
        let mut pages = Vec::new();
        let mut current = Vec::new();
        for index in 0..choices.rows.len() {
            current.push(index);
            if current.len() > 1
                && (current.len() > 6
                    || self
                        .picker_page(&choices, &current, 0, 2)
                        .diagnostics(&metrics, &Chrome::measuring(true))
                        .has_errors())
            {
                current.pop();
                pages.push(std::mem::replace(&mut current, vec![index]));
            }
        }
        if !current.is_empty() {
            pages.push(current);
        }
        self.deck_pages = pages;
        self.deck_page = self.deck_page.min(self.deck_pages.len().saturating_sub(1));
    }

    fn start_review(&mut self, context: &mut Context) {
        let (Some(bundle), Some(study)) = (&self.bundle, &mut self.study) else {
            return;
        };
        let stats = study.deck_stats(bundle.manifest());
        self.selected.retain(|i| {
            stats
                .get(*i)
                .is_some_and(|s| s.due > 0 || !s.new.is_empty())
        });
        if self.selected.is_empty() || self.saving {
            return;
        }
        let new: Vec<_> = self
            .selected
            .iter()
            .flat_map(|i| stats[*i].new.iter().copied())
            .collect();
        if self.indexed.is_none() && !new.is_empty() && verify_card_images(bundle, &new).is_err() {
            self.set_problem(
                context,
                ProblemKind::UnsafeMedia,
                "A new card image could not be displayed safely.",
            );
            return;
        }
        study.set_session_new(bundle.manifest(), &new);
        self.view = View::Review;
        self.answer = false;
        self.saving = false;
        self.pending_grade = None;
        self.pending_card_id = None;
        self.pending_review = None;
        self.menu_open = false;
        self.prepare_current_card(context);
        context.set_screen(self.screen(context));
    }

    fn return_to_decks(&mut self, context: &mut Context) {
        if self.saving {
            return;
        }
        if let (Some(bundle), Some(study)) = (&self.bundle, &mut self.study) {
            study.set_session_new(bundle.manifest(), &[]);
        }
        self.view = View::Decks;
        self.answer = false;
        self.selected.clear();
        self.card_page = 0;
        self.prepare_deck_pages(context);
        context.set_screen(self.screen(context));
        self.check_collection(context);
    }

    fn check_collection(&mut self, context: &mut Context) {
        if matches!(self.view, View::Decks | View::FirstUse | View::Problem)
            && !self.checking_shelf
            && !self.saving
        {
            self.checking_shelf = true;
            context.shelf().read(
                BUNDLE_NAME,
                0,
                u32::try_from(kobo_flashcards_format::HEADER_BYTES).expect("header fits"),
            );
        }
    }

    fn prepare_current_card(&mut self, context: &mut Context) {
        self.card_page = 0;
        self.load_picture(context);
        self.repaginate_card(context);
    }

    fn load_picture(&mut self, context: &mut Context) {
        self.picture = None;
        self.media_message = None;
        let Some(bundle) = &self.bundle else {
            return;
        };
        let Some(card) = self.current_card() else {
            return;
        };
        let Some(image) = image_for_side(card, self.answer) else {
            return;
        };
        let image_name = image.rendered_name.as_deref().unwrap_or(&image.name);
        if let Some((base, size)) = self.indexed {
            let find = |name: &str| bundle.manifest().media.iter().find(|m| m.name == name);
            let Some(item) = find(image_name) else {
                self.media_message = Some("Image unavailable on this Kobo.".into());
                return;
            };
            let Some(range) = ranges::Range::media(base, size, item) else {
                self.media_message = Some("Invalid image location.".into());
                return;
            };
            let svg = if image.mime == "image/svg+xml" {
                let Some(source) = find(&image.name) else {
                    self.media_message = Some("Missing SVG source.".into());
                    return;
                };
                Some(source.clone())
            } else {
                None
            };
            range.start(context);
            self.media_read = Some(ranges::PictureRead {
                range,
                expected: item.sha256.clone(),
                svg,
                raster: None,
            });
            self.media_message = Some("Loading image…".into());
            return;
        }
        let Some(bytes) = bundle.media(image_name) else {
            self.media_message = Some("Image unavailable on this Kobo.".to_owned());
            return;
        };
        // Release the borrow of the bundle before updating the card.
        let image = bytes.to_owned();
        self.display_picture(context, &image);
    }

    fn advance_picture(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(mut job) = self.media_read.take() else {
            return false;
        };
        let progress = job.range.advance(context, result);
        match progress {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.media_read = Some(job);
                return !matches!(progress, ShelfProgress::Elsewhere);
            }
            ShelfProgress::Done if digest_hex(&job.range.bytes) == job.expected => {
                self.media_message = None;
                if let Some(source) = job.svg.take() {
                    if let Some(range) = self
                        .indexed
                        .and_then(|(base, size)| ranges::Range::media(base, size, &source))
                    {
                        job.raster = Some(job.range.bytes);
                        job.range = range;
                        job.expected = source.sha256;
                        job.range.start(context);
                        self.media_read = Some(job);
                        return true;
                    }
                    self.media_message = Some("Invalid SVG location.".into());
                } else if let Some(raster) = job.raster {
                    if kobo_flashcards_format::rasterize_svg(&job.range.bytes)
                        .is_ok_and(|png| png == raster)
                    {
                        self.display_picture(context, &raster);
                    } else {
                        self.media_message = Some("Image could not be verified.".into());
                    }
                } else {
                    self.display_picture(context, &job.range.bytes);
                }
            }
            _ => {
                self.media_message =
                    Some("Image changed or damaged. Reload the collection.".into());
            }
        }
        self.repaginate_card(context);
        context.set_screen(self.screen(context));
        true
    }

    fn display_picture(&mut self, context: &mut Context, bytes: &[u8]) {
        let decoded = if context.panel_shows_colour() {
            kobo_image::decode_colour(bytes)
        } else {
            kobo_image::decode(bytes)
        };
        let Ok(decoded) = decoded else {
            self.media_message = Some("Image could not be displayed safely.".to_owned());
            return;
        };
        // A picture can be the entire prompt. Give it the review width
        // even when the original is a small thumbnail.
        let fitted = decoded.fit_enlarging(900, 480);
        let Ok(picture) = fitted else {
            self.media_message = Some("Image could not fit the review area.".to_owned());
            return;
        };
        let (width, height) = (picture.width(), picture.height());
        let colour = picture.colour().map(<[u8]>::to_vec);
        self.picture =
            context.put_picture_shown(PICTURE_HANDLE, width, height, picture.into_grey(), colour);
        if self.picture.is_none() {
            self.media_message = Some("Image memory is unavailable right now.".to_owned());
        }
    }

    fn repaginate_card(&mut self, context: &Context) {
        let Some(card) = self.current_card() else {
            self.card_pages.clear();
            self.card_page = 0;
            return;
        };
        let StyledPage { text, spans } = side_page(card, self.answer);
        let completed = self.reviewed_count();
        let total = completed + self.active_card_ids().len();
        let details = self.show_details.then(|| {
            let template = if matches!(
                card_text_font(&card.template_name),
                Ok(CardTextFont::Interface)
            ) {
                bounded_label(&card.template_name, "Imported template")
            } else {
                "Imported template".to_owned()
            };
            format!(
                "{} · {} prior review{}",
                template,
                card.repetitions,
                if card.repetitions == 1 { "" } else { "s" }
            )
        });
        let deck = self.selected_deck_name();
        let japanese_font = (matches!(card_text_font(&text), Ok(CardTextFont::Japanese))
            || (self.answer && matches!(card_text_font(&card.front), Ok(CardTextFont::Japanese)))
            || matches!(card_text_font(&deck), Ok(CardTextFont::Japanese)))
        .then_some(self.japanese_font)
        .flatten();
        let model = ReviewScreenModel {
            deck,
            status: review_status(None, completed, total),
            details,
            attachment_note: side_attachment_summary(card, self.answer),
            media_note: self.media_message.clone(),
            picture: self.picture,
            answer: self.answer,
            saving: None,
            japanese_font,
            menu_open: false,
            page: 0,
            pages: 2,
            hero_scale: hero_scale(context.metrics().text_scale),
            question: self.answer.then(|| question_above_answer(card)).flatten(),
        };
        self.card_pages = paginate_review_text(&model, &text, &spans, context.metrics());
        self.card_page = self.card_page.min(self.card_pages.len().saturating_sub(1));
    }

    fn reveal(&mut self, context: &mut Context) {
        if self.saving || self.current_card().is_none() {
            return;
        }
        // Many image prompts repeat the same picture on the back. Keep the
        // published handle and avoid a blank frame while reading it again.
        let reuse = self.picture.is_some() && self.current_card().is_some_and(repeated_picture);
        self.answer = true;
        if reuse {
            self.card_page = 0;
            self.repaginate_card(context);
        } else {
            self.prepare_current_card(context);
        }
        context.set_screen(self.screen(context));
    }

    fn record_review(&mut self, context: &mut Context, grade: Grade) {
        if self.saving || self.bundle.is_none() || self.bundle_digest.len() != 64 {
            return;
        }
        let Some(card) = self.current_card() else {
            return;
        };
        let record = ReviewRecord {
            bundle_sha256: self.bundle_digest.clone(),
            card_id: card.id,
            grade: grade.action().to_owned(),
            imported_due: card.due,
            imported_reps: i64::from(card.repetitions),
            day: Some(
                self.study
                    .as_ref()
                    .map_or_else(|| self.today(), Study::today),
            ),
        };
        self.saving = true;
        self.pending_grade = Some(grade);
        self.pending_card_id = Some(record.card_id);
        self.pending_review = Some(record.line());
        if let Some(log) = &self.written_log {
            self.checking_log = true;
            context.shelf().read(
                REVIEW_LOG_NAME,
                u32::try_from(log_end(log)).unwrap_or(u32::MAX),
                u32::try_from(MAX_SHELF_CHUNK).unwrap_or(u32::MAX),
            );
        } else {
            self.read_review_log(context);
        }
        context.set_screen(self.screen(context));
    }

    fn read_review_log(&mut self, context: &mut Context) {
        let mut download = ShelfDownload::new(REVIEW_LOG_NAME).at_most(MAX_REVIEW_LOG_BYTES);
        download.start(context);
        self.review_download = Some(download);
    }

    /// Takes the answer to a look at the end of the log; true when it was one.
    ///
    /// A log grows by one line a card and used to be read back and checked
    /// record by record before each one, so every grade took longer than the
    /// last. The app keeps the log it wrote instead, and asks the shelf for no
    /// more than its last piece. The log is only ever added to, so a file of
    /// the same length with the same end is the file that was written. Most
    /// logs fit in that piece whole, and are then compared to the last byte.
    /// Anything else, a refusal included, is read and checked from the start
    /// as if the app had never seen it.
    ///
    /// Only answers asked for by the log's own name may come here. A refusal
    /// says nothing about what was refused, and one meant for another record
    /// would start the reading over with this answer still on its way.
    fn check_written_log(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        if !self.checking_log {
            return false;
        }
        let unchanged = match result {
            StoreResult::ShelfRead {
                name,
                offset,
                bytes,
                size,
            } if name == REVIEW_LOG_NAME => self.written_log.as_ref().is_some_and(|log| {
                let end = log_end(log);
                usize::try_from(*size) == Ok(log.len())
                    && usize::try_from(*offset) == Ok(end)
                    && log[end..] == bytes[..]
            }),
            StoreResult::Denied(_) => false,
            _ => return false,
        };
        self.checking_log = false;
        match self.written_log.take() {
            Some(log) if unchanged => self.append_review(context, log),
            _ => self.read_review_log(context),
        }
        true
    }

    /// Every grade in the log for this collection's cards, replayed so the
    /// reader knows what is due today and when each card comes back. An
    /// unreadable log must not lock the collection out, so it is skipped and
    /// the imported queue is offered as it came.
    fn replay_log(&mut self, log: &[u8]) {
        let Some(bundle) = &self.bundle else {
            return;
        };
        let mut study = Study::new(
            bundle.manifest(),
            self.today(),
            kobo_sdk::clock::reader_offset_minutes(),
        );
        if let Ok(records) = parse_review_log(log) {
            study.replay(bundle.manifest(), &records);
        }
        self.study = Some(study);
    }

    fn finish_resume(&mut self, context: &mut Context, log: &[u8]) {
        self.resume_download = None;
        self.replay_log(log);
        self.view = View::Decks;
        self.prepare_deck_pages(context);
        context.set_screen(self.screen(context));
    }

    /// Advances the collection download; true when it owned the store result.
    fn advance_library_download(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(download) = &mut self.library_download else {
            return false;
        };
        match download.advance(context, result) {
            ShelfProgress::Done => {
                self.finish_download(context);
            }
            ShelfProgress::Moving { done, total } => {
                let percent = (total > 0).then(|| {
                    u8::try_from(done.saturating_mul(100) / total)
                        .unwrap_or(100)
                        .min(100)
                });
                let bucket = percent.map(|percent| percent / 10 * 10);
                self.loading_received = u64::from(done);
                self.loading_total = (total > 0).then_some(u64::from(total));
                if bucket != self.loading_bucket {
                    self.loading_bucket = bucket;
                    context.set_screen(self.screen(context));
                }
            }
            ShelfProgress::Failed(StoreError::Missing) => {
                self.library_download = None;
                self.loaded_header.clear();
                self.view = View::FirstUse;
                context.set_screen(self.screen(context));
            }
            ShelfProgress::Failed(_) => {
                self.library_download = None;
                self.set_problem(
                    context,
                    ProblemKind::Corrupt,
                    "Couldn’t read the collection. Reload decks or send the file again from your computer.",
                );
            }
            ShelfProgress::Elsewhere => return false,
        }
        true
    }

    /// Advances the one sample upload; true when it owned the store result.
    fn advance_sample_upload(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(upload) = &mut self.sample_upload else {
            return false;
        };
        match upload.advance(context, result) {
            ShelfProgress::Done => {
                self.sample_upload = None;
                self.start_download(context);
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
            ShelfProgress::Failed(_) => {
                self.sample_upload = None;
                self.sample_saving = false;
                self.set_problem(
                    context,
                    ProblemKind::Corrupt,
                    "The sample deck could not be saved on this Kobo. Try again.",
                );
                true
            }
        }
    }

    fn upload_review_log(&mut self, context: &mut Context, log: Vec<u8>) {
        if self.pending_review.is_none() {
            return;
        }
        if validate_review_log(&log).is_err() {
            self.review_save_failed(
                context,
                "Review not saved. Export or repair the local review log, then try again.",
            );
            return;
        }
        self.append_review(context, log);
    }

    /// Writes the log out with the pending grade at its end. The caller has
    /// seen that every record already in it is sound.
    fn append_review(&mut self, context: &mut Context, mut log: Vec<u8>) {
        let Some(record) = self.pending_review.as_ref() else {
            return;
        };
        let required = log.len().saturating_add(record.len()).saturating_add(1);
        if required > MAX_REVIEW_LOG_BYTES {
            self.review_save_failed(
                context,
                "Review log is full. Export it before adding more reviews.",
            );
            return;
        }
        log.extend_from_slice(record.as_bytes());
        log.push(b'\n');
        let mut upload = ShelfUpload::new(REVIEW_LOG_NAME, log);
        upload.start(context);
        self.review_upload = Some(upload);
    }

    /// Keeps the log that has just been published, for the next grade.
    ///
    /// The record added to it is checked here, because nothing has read it
    /// back yet. One the log's own rules refuse leaves the log to be read and
    /// refused in the ordinary way.
    fn keep_written_log(&mut self, log: Vec<u8>) {
        let sound = self
            .pending_review
            .as_ref()
            .is_some_and(|record| validate_review_log(format!("{record}\n").as_bytes()).is_ok());
        self.written_log = sound.then_some(log);
    }

    fn review_save_failed(&mut self, context: &mut Context, message: &str) {
        self.saving = false;
        self.pending_grade = None;
        self.pending_card_id = None;
        self.pending_review = None;
        self.media_message = Some(message.to_owned());
        context.set_screen(self.screen(context));
    }

    fn commit_review(&mut self, context: &mut Context) {
        if let (Some(card_id), Some(grade), Some(bundle), Some(study)) = (
            self.pending_card_id.take(),
            self.pending_grade,
            &self.bundle,
            &mut self.study,
        ) {
            study.grade(bundle.manifest(), card_id, grade);
        }
        self.answer = false;
        self.saving = false;
        self.pending_grade = None;
        self.pending_review = None;
        self.media_message = None;
        self.prepare_current_card(context);
        context.set_screen(self.screen(context));
    }

    fn open_view(&mut self, context: &mut Context, view: View) {
        self.return_view = self.view;
        self.view = view;
        self.menu_open = false;
        context.set_screen(self.screen(context));
    }

    fn close_supporting_screen(&mut self, context: &mut Context) {
        self.view = self.return_view;
        self.menu_open = false;
        if self.view == View::Review {
            self.repaginate_card(context);
        }
        context.set_screen(self.screen(context));
    }

    fn move_page(&mut self, context: &mut Context, forward: bool) {
        match self.view {
            View::Decks => {
                let last = self.deck_pages.len().saturating_sub(1);
                self.deck_page = if forward {
                    self.deck_page.saturating_add(1).min(last)
                } else {
                    self.deck_page.saturating_sub(1)
                };
            }
            View::Review => {
                let last = self.card_pages.len().saturating_sub(1);
                self.card_page = if forward {
                    self.card_page.saturating_add(1).min(last)
                } else {
                    self.card_page.saturating_sub(1)
                };
            }
            View::Settings => {
                let last = settings_pages(context, self.show_details)
                    .len()
                    .saturating_sub(1);
                self.settings_page = if forward {
                    self.settings_page.saturating_add(1).min(last)
                } else {
                    self.settings_page.saturating_sub(1)
                };
            }
            View::Notices => {
                let last = self.notice_index_pages(context).len().saturating_sub(1);
                self.notice_index_page = if forward {
                    self.notice_index_page.saturating_add(1).min(last)
                } else {
                    self.notice_index_page.saturating_sub(1)
                };
            }
            View::NoticeDocument => {
                let last = self
                    .notice_document
                    .and_then(|index| self.notice_documents.get(index))
                    .map_or(0, |document| document.pages.len().saturating_sub(1));
                self.notice_page = if forward {
                    self.notice_page.saturating_add(1).min(last)
                } else {
                    self.notice_page.saturating_sub(1)
                };
            }
            _ => return,
        }
        context.set_screen(self.screen(context));
    }
}

impl Flashcards {
    fn set_details(&mut self, context: &mut Context, show: bool) {
        if self.show_details != show {
            self.show_details = show;
            context.store().save(SETTINGS, encode_settings(show));
        }
        context.set_screen(self.screen(context));
    }
}

/// Where the last piece of the log begins, the only one read again when the
/// app wrote the log itself.
fn log_end(log: &[u8]) -> usize {
    log.len().saturating_sub(MAX_SHELF_CHUNK)
}

/// Whether any deck or card needs the Japanese face.
///
/// Opening the collection has already refused text no bundled face can draw,
/// so a text needs the Japanese face exactly when one of its characters is
/// missing from the others. That makes it a question about characters, and
/// each is looked up once however many thousand cards repeat it.
fn needs_japanese(manifest: &BundleManifest) -> bool {
    let mut seen = BTreeSet::new();
    manifest
        .decks
        .iter()
        .map(|deck| deck.name.as_str())
        .chain(manifest.cards.iter().flat_map(|card| {
            [
                card.front.as_str(),
                card.back.as_str(),
                card.template_name.as_str(),
            ]
        }))
        .filter(|text| !text.is_ascii())
        .flat_map(str::chars)
        .any(|character| {
            seen.insert(character)
                && matches!(
                    card_text_font(character.encode_utf8(&mut [0; 4])),
                    Ok(CardTextFont::Japanese)
                )
        })
}

fn encode_settings(show_details: bool) -> Vec<u8> {
    format!(
        "details={}\n",
        if show_details { "detailed" } else { "compact" }
    )
    .into_bytes()
}

/// Whether the saved settings ask for card details. Anything unreadable is
/// the default, compact.
fn decode_settings(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes)
        .lines()
        .any(|line| line.trim() == "details=detailed")
}

impl KoboApp for Flashcards {
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SETTINGS {
            self.on_store(context, result);
            return;
        }
        if let StoreResult::Loaded {
            value: Some(value), ..
        } = result
        {
            let show = decode_settings(&value);
            if show != self.show_details {
                self.show_details = show;
                context.set_screen(self.screen(context));
            }
        }
    }

    // A refused settings save costs the choice at the next start, and is not
    // a review that failed to save.
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SETTINGS {
            self.on_store(context, result);
        }
    }

    fn on_start(&mut self, context: &mut Context) {
        context.store().load(SETTINGS);
        context.log(LogLevel::Info, NOTICE);
        self.notice_documents = build_notice_documents(context);
        self.start_download(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.media_read.is_some() {
            return;
        }
        if action == action_id("more") {
            self.menu_open = true;
            context.set_screen(self.screen(context));
            return;
        }
        if action == ActionId::BACK {
            if self.menu_open {
                self.menu_open = false;
                context.set_screen(self.screen(context));
            } else if self.view == View::NoticeDocument {
                self.view = View::Notices;
                self.notice_document = None;
                self.notice_page = 0;
                context.set_screen(self.screen(context));
            } else if matches!(self.view, View::Settings | View::Notices) {
                self.close_supporting_screen(context);
            } else if self.view == View::Decks {
                if let Some((_, page)) = self.deck_path.pop() {
                    self.deck_page = page;
                    self.prepare_deck_pages(context);
                    context.set_screen(self.screen(context));
                }
            } else if self.view == View::Review {
                self.return_to_decks(context);
            }
            return;
        }
        self.menu_open = false;
        if action == action_id("settings") {
            self.settings_page = 0;
            self.open_view(context, View::Settings);
        } else if action == action_id("notices") {
            self.notice_page = 0;
            self.notice_index_page = 0;
            self.notice_document = None;
            self.open_view(context, View::Notices);
        } else if action == action_id("notice-index") {
            self.view = View::Notices;
            self.notice_document = None;
            self.notice_page = 0;
            context.set_screen(self.screen(context));
        } else if action == action_id("screen-back") {
            self.close_supporting_screen(context);
        } else if action == action_id("retry") || action == action_id("refresh-collection") {
            self.start_download(context);
        } else if action == action_id("sample")
            && self.view == View::FirstUse
            && !self.checking_shelf
        {
            let mut upload = ShelfUpload::new(BUNDLE_NAME, sample::collection());
            upload.start(context);
            self.sample_upload = Some(upload);
            self.sample_saving = true;
            self.loading_received = 0;
            self.loading_total = None;
            self.loading_bucket = None;
            self.view = View::Loading;
            context.set_screen(self.screen(context));
        } else if action == action_id("choose-deck") || action == action_id("back-decks") {
            self.return_to_decks(context);
        } else if self.view == View::Decks && action == action_id("start-review") {
            self.start_review(context);
        } else if self.view == View::Decks && self.toggle_deck(context, action) {
            return;
        } else if let Some(forward) = page_turn(action) {
            self.move_page(context, forward);
        } else if let Some(index) = (0..self.notice_documents.len())
            .find(|index| action == action_id(&format!("notice-document-{index}")))
        {
            self.notice_document = Some(index);
            self.notice_page = 0;
            self.view = View::NoticeDocument;
            context.set_screen(self.screen(context));
        } else if action == action_id("details-compact") {
            self.set_details(context, false);
        } else if action == action_id("details-detailed") {
            self.set_details(context, true);
        } else if action == action_id("answer") {
            self.reveal(context);
        } else if let Some(grade) = Grade::ALL
            .into_iter()
            .find(|grade| action == action_id(grade.action()))
        {
            self.record_review(context, grade);
        }
    }

    /// Waking is when a push from the computer shows up and when a new day
    /// starts, so the collection is looked at again and today moves on.
    /// Nothing is reread in the middle of a card: the owner is looking at it.
    fn on_resume(&mut self, context: &mut Context) {
        if self.media_read.is_some() {
            return;
        }
        let today = self.today();
        if let (Some(bundle), Some(study)) = (&self.bundle, &mut self.study) {
            if !self.saving && study.set_today(bundle.manifest(), today) {
                self.answer = false;
                self.prepare_deck_pages(context);
                if self.view == View::Review {
                    self.prepare_current_card(context);
                }
                context.set_screen(self.screen(context));
            }
        }
        self.check_collection(context);
    }

    fn on_open_document(&mut self, context: &mut Context, id: String) {
        if id == BUNDLE_NAME && !self.saving && self.media_read.is_none() {
            if self.view == View::Review {
                self.return_to_decks(context);
            } else {
                self.check_collection(context);
            }
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.on_resume(context);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if name == BUNDLE_NAME && std::mem::take(&mut self.checking_shelf) {
            if let StoreResult::ShelfRead { bytes, .. } = result {
                if bytes != self.loaded_header
                    && matches!(self.view, View::Decks | View::FirstUse | View::Problem)
                {
                    self.menu_open = false;
                    self.start_download(context);
                }
            }
            return;
        }
        if name == REVIEW_LOG_NAME && self.check_written_log(context, &result) {
            return;
        }
        self.on_store(context, result);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.move_page(context, forward);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.advance_picture(context, &result) || self.advance_library_download(context, &result)
        {
            return;
        }
        if self.advance_sample_upload(context, &result) {
            return;
        }
        if let Some(download) = &mut self.resume_download {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let log = self
                        .resume_download
                        .take()
                        .expect("active resume download")
                        .take();
                    self.finish_resume(context, &log);
                    return;
                }
                ShelfProgress::Moving { .. } => return,
                // A first run has no log; an unreadable one must not lock the
                // collection out. Offer the imported queue in both cases.
                ShelfProgress::Failed(_) => {
                    self.finish_resume(context, &[]);
                    return;
                }
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(download) = &mut self.review_download {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let log = self
                        .review_download
                        .take()
                        .expect("active review download")
                        .take();
                    self.upload_review_log(context, log);
                    return;
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Failed(StoreError::Missing) => {
                    self.review_download = None;
                    self.upload_review_log(context, Vec::new());
                    return;
                }
                ShelfProgress::Failed(_) => {
                    self.review_download = None;
                    self.review_save_failed(
                        context,
                        "Review not saved. The imported schedule was left unchanged.",
                    );
                    return;
                }
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(upload) = &mut self.review_upload {
            match upload.advance(context, &result) {
                ShelfProgress::Done => {
                    if let Some(upload) = self.review_upload.take() {
                        self.keep_written_log(upload.take());
                    }
                    self.commit_review(context);
                }
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                ShelfProgress::Failed(_) => {
                    self.review_upload = None;
                    self.review_save_failed(
                        context,
                        "Review not saved. The imported schedule was left unchanged.",
                    );
                }
            }
        }
    }
}

fn loading_screen(
    context: &Context,
    received: u64,
    total: Option<u64>,
    sample_saving: bool,
) -> Screen {
    let screen = ScreenBuilder::new("flashcards-loading").top_bar("Flashcards");
    if received == 0 && total.is_none() {
        return screen
            .splash(
                Some(Glyph::Note),
                "Opening collection",
                "Checking the prepared offline bundle.",
            )
            .build();
    }
    let with = |rows: u8| {
        let screen = screen.clone().section("Opening collection");
        let screen = if rows == 0 {
            screen
        } else {
            screen.skeleton(rows)
        };
        screen
            .transfer(
                if sample_saving {
                    "Saving the sample deck"
                } else {
                    "Reading verified bundle"
                },
                received,
                total,
            )
            .build()
    };
    // The placeholder stands in for the deck list, so it holds as many lines
    // as the panel has room for above the transfer, up to five. A fixed five
    // ran under the foot of the panel held sideways, and at the largest text
    // sizes upright, where the transfer is the line that matters.
    let metrics = context.metrics();
    (1..=5)
        .rev()
        .map(with)
        .find(|candidate| {
            !candidate
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors()
        })
        .unwrap_or_else(|| with(0))
}

fn first_use_screen(metrics: &kobo_sdk::DisplayMetrics, menu_open: bool) -> Screen {
    let build = |heading: bool| {
        let mut screen = ScreenBuilder::new("flashcards-first-use")
            .top_bar("Flashcards")
            .top_bar_overflow("more", menu_open, [("notices", "Licences & about")]);
        if heading {
            screen = screen.heading("No collection yet");
        }
        screen
            .text("In Cobalt on your Mac, open Flashcards and choose Import Deck.")
            .primary_button("retry", "Reload decks")
            .button("sample", "Try a sample deck")
            .section("From the command line")
            .command("kobo send deck.apkg")
            .build()
    };
    // Leave room for both actions at the largest landscape text size.
    let full = build(true);
    if full
        .diagnostics(metrics, &Chrome::measuring(true))
        .has_errors()
    {
        build(false)
    } else {
        full
    }
}

fn problem_screen(kind: ProblemKind, message: &str, menu_open: bool) -> Screen {
    let title = match kind {
        ProblemKind::Corrupt => "Collection rejected",
        ProblemKind::UnsafeMedia => "Media rejected",
    };
    ScreenBuilder::new("flashcards-problem")
        .top_bar("Flashcards")
        .top_bar_overflow("more", menu_open, [("notices", "Licences & about")])
        .error_state(format!("{title}\n\n{message}"))
        .bottom_action("retry", "Reload decks")
        .build()
}

/// Whether an action is one of the page turns the screens declare, and
/// which way it turns.
fn page_turn(action: ActionId) -> Option<bool> {
    const BACK: [&str; 5] = [
        "deck-page-prev",
        "card-page-prev",
        "notice-prev",
        "notice-index-prev",
        "settings-prev",
    ];
    const ON: [&str; 5] = [
        "deck-page-next",
        "card-page-next",
        "notice-next",
        "notice-index-next",
        "settings-next",
    ];
    if BACK.iter().any(|name| action == action_id(name)) {
        Some(false)
    } else if ON.iter().any(|name| action == action_id(name)) {
        Some(true)
    } else {
        None
    }
}

/// What each licences row says under its title. "This device application"
/// took two lines at the largest text size and said no more than "this app".
const NOTICE_SUMMARY: &str = "Included with this app";

/// "1 page" or "28 pages".
fn notice_page_count(pages: usize) -> String {
    format!("{pages} page{}", if pages == 1 { "" } else { "s" })
}

/// The three parts of Review settings, in the order they are read.
const SETTINGS_PARTS: usize = 3;

/// Which parts of Review settings go on which page at this panel and size.
///
/// One page wherever the three fit, as they do upright at the default size.
/// Held sideways, or at a large text size, the choice, the facts and the
/// note on grading take a page each or share one as they fit, so nothing is
/// clipped and nothing is left out.
fn settings_pages(context: &Context, detailed: bool) -> Vec<Vec<usize>> {
    let metrics = context.metrics();
    let fits = |screen: &Screen| {
        !screen
            .diagnostics(&metrics, &Chrome::measuring(true))
            .has_errors()
    };
    let all = (0..SETTINGS_PARTS).collect::<Vec<_>>();
    if fits(&settings_screen(detailed, &all, (0, 1))) {
        return vec![all];
    }
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut page: Vec<usize> = Vec::new();
    for part in 0..SETTINGS_PARTS {
        let mut trial = page.clone();
        trial.push(part);
        if page.is_empty() || fits(&settings_screen(detailed, &trial, (0, 2))) {
            page = trial;
        } else {
            pages.push(std::mem::replace(&mut page, vec![part]));
        }
    }
    pages.push(page);
    pages
}

fn settings_screen(detailed: bool, parts: &[usize], (page, pages): (usize, usize)) -> Screen {
    let mut screen = ScreenBuilder::new("flashcards-settings")
        .top_bar("Review settings")
        .owns_back(true);
    for part in parts {
        screen = match part {
            0 => screen
                .section("Card details")
                .choose(
                    "Information shown during review",
                    [
                        ("details-compact", "Compact"),
                        ("details-detailed", "Detailed"),
                    ],
                )
                .chosen(usize::from(detailed)),
            1 => screen.section("Review behavior").facts([
                ("Order", "Due cards, then missed ones"),
                ("Text size", "Reader setting"),
                ("Intervals", "FSRS, on this Kobo"),
                ("Media", "Fit without stretching"),
            ]),
            _ => screen.section("Grading").text(
                "Each grade sets the day a card comes back, and a card you miss comes back \
                 before you finish. Grades stay in a review log on this Kobo, and sending the \
                 collection again keeps them. Anki on your computer does not see them.",
            ),
        };
    }
    if pages > 1 {
        screen = screen
            .page_turns("settings-prev", "settings-next")
            .page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages).unwrap_or(u16::MAX),
            );
    }
    screen.bottom_action("screen-back", "Done").build()
}

fn done_screen(
    deck: &str,
    reviewed: usize,
    days_until_next: Option<i64>,
    menu_open: bool,
    japanese_font: Option<FontHandle>,
) -> Screen {
    let mut summary = String::new();
    if reviewed > 0 {
        summary.push_str(&reviewed_sentence(reviewed));
        summary.push(' ');
    }
    summary.push_str(&next_due_sentence(days_until_next));
    let mut screen = ScreenBuilder::new("flashcards-done")
        .top_bar("Flashcards")
        .top_bar_overflow(
            "more",
            menu_open,
            [
                ("settings", "Review settings"),
                ("notices", "Licences & about"),
            ],
        )
        .owns_back(true)
        .rich_text(deck, Vec::new(), DECK_PRESENTATION)
        .splash(Some(Glyph::Check), "Done for today", summary)
        .bottom_action("back-decks", "Choose another deck");
    if let Some(font) = japanese_font {
        screen = screen.reading(true).reading_font(font);
    }
    screen.build()
}

fn card_words(
    mut screen: ScreenBuilder,
    model: &ReviewScreenModel,
    text: &str,
    spans: &[CardTextSpan],
) -> ScreenBuilder {
    let caption = model.picture.is_some()
        && text.lines().count() <= 8
        && text.lines().all(|line| line.chars().count() <= 60);
    if let Some(question) = &model.question {
        // Above the answer the question is a reminder, not the thing being
        // read, so it is set small and muted and the answer under it is the
        // larger of the two. Japanese has no glyphs in the interface face, so
        // a Japanese question stays in the face that can draw it.
        screen = if caption && question.text.chars().count() <= 40 && question.spans.is_empty() {
            screen.rich_text(
                question.text.clone(),
                vec![RichTextSpan {
                    start: 0,
                    end: question.text.len(),
                    presentation: TextPresentation {
                        muted: true,
                        ..TextPresentation::default()
                    },
                }],
                DECK_PRESENTATION,
            )
        } else if matches!(card_text_font(&question.text), Ok(CardTextFont::Interface)) {
            screen.secondary(question.text.clone())
        } else {
            screen.rich_text(
                question.text.clone(),
                ui_spans(&question.spans),
                CARD_PRESENTATION,
            )
        };
        if !caption {
            screen = screen.divider();
        }
    }
    let display_text = if text.trim().is_empty() && model.picture.is_none() {
        "No text was rendered for this side."
    } else {
        text
    };
    let mut emphasis = ui_spans(spans);
    if caption && model.answer && model.page == 0 && emphasis.is_empty() {
        if let Some(first) = text.lines().next().filter(|line| !line.is_empty()) {
            emphasis.push(RichTextSpan {
                start: 0,
                end: first.len(),
                presentation: TextPresentation {
                    strong: true,
                    ..TextPresentation::default()
                },
            });
        }
    }
    screen = screen
        .rich_text(
            display_text,
            emphasis,
            if caption {
                ParagraphPresentation {
                    alignment: ParagraphAlignment::Center,
                    ..CARD_PRESENTATION
                }
            } else {
                CARD_PRESENTATION
            },
        )
        .spacer(Space::Small)
        .fill();
    screen
}

fn review_screen(model: &ReviewScreenModel, text: &str, spans: &[CardTextSpan]) -> Screen {
    let total = model.pages.max(1);
    let page = model.page.min(total - 1);
    // The deck names the bar while its cards are up, because that is where
    // the reader is. A name the interface face cannot set keeps the app's
    // own name there rather than a row of empty boxes.
    let title = if matches!(card_text_font(&model.deck), Ok(CardTextFont::Interface)) {
        bounded_label(&model.deck, "Flashcards")
    } else {
        "Flashcards".to_owned()
    };
    let mut screen = ScreenBuilder::new("flashcards-review")
        .top_bar(title)
        .top_bar_overflow(
            "more",
            model.menu_open,
            [
                ("choose-deck", "Decks"),
                ("settings", "Review settings"),
                ("notices", "Licences & about"),
            ],
        )
        .owns_back(true)
        .secondary(model.status.clone());
    if let Some(details) = &model.details {
        screen = screen.secondary(details);
    }
    if let Some(note) = &model.attachment_note {
        screen = screen.secondary(note);
    }
    if let Some(note) = &model.media_note {
        screen = screen.secondary(note);
    }
    // The card sits a little below the count on both of its sides, so the
    // count reads as a note about the card rather than its first line.
    screen = screen.spacer(Space::Small);
    if let Some(picture) = model.picture {
        screen = screen.fill().unframed_picture(picture, 38);
    }
    screen = card_words(screen, model, text, spans);
    screen = if model.answer {
        rating_controls(screen, model.saving)
    } else if model.saving.is_some() {
        screen.disabled_button("answer", "Reveal answer")
    } else {
        screen.primary_button("answer", "Reveal answer")
    };
    // The card's words are set as reading, in the reading face and larger
    // than the interface around them; the bar, the count and the buttons keep
    // the reader's own size.
    screen = screen.reading(true).text_scale(model.hero_scale);
    if let Some(font) = model.japanese_font {
        screen = screen.reading_font(font);
    }
    if total > 1 {
        screen = screen
            .page_turns("card-page-prev", "card-page-next")
            .page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(total).unwrap_or(u16::MAX),
            );
    }
    screen.build()
}

fn rating_controls(screen: ScreenBuilder, saving: Option<Grade>) -> ScreenBuilder {
    rating_pair(
        rating_pair(screen, Grade::Again, Grade::Hard, saving),
        Grade::Good,
        Grade::Easy,
        saving,
    )
}

fn rating_pair(
    screen: ScreenBuilder,
    first: Grade,
    second: Grade,
    saving: Option<Grade>,
) -> ScreenBuilder {
    type Build = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
    let first_builder: Build = Box::new(move |builder| rating_button(builder, first, saving));
    let second_builder: Build = Box::new(move |builder| rating_button(builder, second, saving));
    screen.band(
        BandAlign::Middle,
        [
            (SlotWidth::Fill, first_builder),
            (SlotWidth::Fill, second_builder),
        ],
    )
}

fn rating_button(screen: ScreenBuilder, grade: Grade, saving: Option<Grade>) -> ScreenBuilder {
    let state = if saving.is_some() {
        ControlState::Disabled
    } else {
        ControlState::Enabled
    };
    if grade == Grade::Good {
        screen.primary_button_with_state(grade.action(), grade.label(), state)
    } else {
        screen.outlined_button_with_state(grade.action(), grade.label(), state)
    }
}

fn ui_spans(spans: &[CardTextSpan]) -> Vec<RichTextSpan> {
    spans
        .iter()
        .map(|span| RichTextSpan {
            start: span.start,
            end: span.end,
            presentation: TextPresentation {
                strong: span.style.strong,
                emphasis: span.style.emphasis,
                underline: span.style.underline,
                superscript: span.style.superscript,
                subscript: span.style.subscript,
                highlighted: false,
                muted: false,
                // Card emphasis carries no ink of its own.
                ..TextPresentation::default()
            },
        })
        .collect()
}

fn paginate_review_text(
    model: &ReviewScreenModel,
    text: &str,
    spans: &[CardTextSpan],
    metrics: kobo_sdk::DisplayMetrics,
) -> Vec<StyledPage> {
    if text.is_empty() {
        return vec![StyledPage::default()];
    }
    // Try the whole card before reserving the page controls. Near the
    // bottom of the page the controls themselves can cause the overflow.
    if text.len() <= 4096 {
        let page = StyledPage {
            text: text.to_owned(),
            spans: spans.to_vec(),
        };
        if review_page_fits(model, &page, metrics, 1) {
            return vec![page];
        }
    }
    let boundaries = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    let mut pages = Vec::new();
    let mut start = 0;
    // The question stands above the answer on its first page only, so the
    // pages after it are measured without it.
    let mut later = model.clone();
    later.question = None;
    while start < text.len() {
        let model = if pages.is_empty() { model } else { &later };
        let start_index = boundaries
            .binary_search(&start)
            .expect("page start is a character boundary");
        let mut low = start_index + 1;
        let mut high = boundaries.len() - 1;
        let mut best = boundaries[low.min(high)];
        while low <= high {
            let middle = low + (high - low) / 2;
            let end = boundaries[middle];
            let page = styled_page(text, spans, start, end);
            if review_page_fits(model, &page, metrics, 2) {
                best = end;
                low = middle + 1;
            } else if middle == 0 {
                break;
            } else {
                high = middle - 1;
            }
        }
        if best < text.len() {
            let segment = &text[start..best];
            if let Some((offset, character)) =
                segment.char_indices().rev().find(|(offset, character)| {
                    *offset >= segment.len() / 2 && character.is_whitespace()
                })
            {
                best = start + offset + character.len_utf8();
            }
            while best > start
                && text[best..]
                    .chars()
                    .next()
                    .is_some_and(forbidden_page_start)
            {
                let Some((previous, _)) = text[start..best].char_indices().next_back() else {
                    break;
                };
                best = start + previous;
            }
        }
        if best <= start {
            best = text[start..]
                .chars()
                .next()
                .map_or(text.len(), |character| start + character.len_utf8());
        }

        pages.push(styled_page(text, spans, start, best));
        start = best;
        while start < text.len() {
            let character = text[start..].chars().next().expect("start in bounds");
            if !character.is_whitespace() {
                break;
            }
            start += character.len_utf8();
        }
    }
    pages
}

fn forbidden_page_start(character: char) -> bool {
    matches!(
        character,
        '、' | '。'
            | '，'
            | '．'
            | '）'
            | '］'
            | '｝'
            | '〉'
            | '》'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〗'
            | '〙'
            | '〛'
            | '！'
            | '？'
            | '：'
            | '；'
            | 'ー'
    )
}

fn review_page_fits(
    model: &ReviewScreenModel,
    page: &StyledPage,
    metrics: kobo_sdk::DisplayMetrics,
    pages: usize,
) -> bool {
    let mut measured = model.clone();
    measured.page = 0;
    measured.pages = pages;
    let diagnostics = review_screen(&measured, &page.text, &page.spans)
        .diagnostics(&metrics, &Chrome::measuring(true));
    !diagnostics.issues.iter().any(|issue| {
        matches!(
            issue.kind,
            LayoutIssueKind::ContentOverflow { .. }
                | LayoutIssueKind::Clipped
                | LayoutIssueKind::TextOverflow
                | LayoutIssueKind::TouchTargetTooSmall { .. }
        )
    })
}

fn styled_page(text: &str, spans: &[CardTextSpan], start: usize, end: usize) -> StyledPage {
    let spans = spans
        .iter()
        .filter_map(|span| {
            let from = span.start.max(start);
            let to = span.end.min(end);
            (from < to).then(|| CardTextSpan {
                start: from - start,
                end: to - start,
                style: span.style,
            })
        })
        .collect();
    StyledPage {
        text: text[start..end].to_owned(),
        spans,
    }
}

fn build_notice_documents(context: &Context) -> Vec<NoticeDocument> {
    let mut documents = Vec::new();
    for (title, text) in DEVICE_DISTRIBUTION_DOCUMENTS {
        let readable = without_heading(&readable_notice(text), title);
        let mut pages = context.paginate(&readable, true);
        if pages.is_empty() {
            pages.push(vec![readable]);
        }
        documents.push(NoticeDocument { title, pages });
    }
    if documents.is_empty() {
        documents.push(NoticeDocument {
            title: "Flashcards",
            pages: vec![vec![NOTICE.to_owned()]],
        });
    }
    documents
}

/// The document without a first line that only repeats its title, which
/// the bar above it already shows.
fn without_heading(text: &str, title: &str) -> String {
    match text.split_once('\n') {
        Some((first, rest)) if first.trim().eq_ignore_ascii_case(title) => {
            rest.trim_start_matches('\n').to_owned()
        }
        _ => text.to_owned(),
    }
}

fn readable_notice(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        let line = if in_code {
            trimmed
        } else {
            trimmed.trim_start_matches('#').trim_start()
        };
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&line.replace('`', "").replace("**", ""));
    }
    output
}

fn bundle_rejection_message(error: &FormatError) -> String {
    if *error == FormatError::UnsupportedVersion(3) {
        "This collection was made by an older kobo flashcards. Import the deck again on your computer and send it. Your grades on this Kobo are kept."
            .to_owned()
    } else {
        "The collection on this Kobo is damaged or incomplete. Import the deck again from your computer."
            .to_owned()
    }
}

fn side_attachment_summary(card: &Card, answer: bool) -> Option<String> {
    let visible = if answer {
        &card.answer_media_names
    } else {
        &card.question_media_names
    };
    let audio = card
        .attachments
        .iter()
        .filter(|attachment| {
            attachment.kind == AttachmentKind::Audio && visible.contains(&attachment.name)
        })
        .count();
    let video = card
        .attachments
        .iter()
        .filter(|attachment| {
            attachment.kind == AttachmentKind::Video && visible.contains(&attachment.name)
        })
        .count();
    match (audio, video) {
        (0, 0) => None,
        (audio, 0) => Some(format!(
            "{audio} audio attachment{} retained · playback unavailable",
            if audio == 1 { "" } else { "s" }
        )),
        (0, video) => Some(format!(
            "{video} video attachment{} retained · playback unavailable",
            if video == 1 { "" } else { "s" }
        )),
        _ => Some(format!(
            "{audio} audio · {video} video attachments retained · playback unavailable"
        )),
    }
}

fn repeated_picture(card: &Card) -> bool {
    image_for_side(card, false).is_some_and(|front| {
        image_for_side(card, true).is_some_and(|back| {
            back.name == front.name && back.rendered_name == front.rendered_name
        })
    })
}

fn image_for_side(card: &Card, answer: bool) -> Option<&kobo_flashcards_format::Attachment> {
    if answer {
        card.attachments
            .iter()
            .find(|attachment| {
                attachment.kind == AttachmentKind::Image
                    && card.answer_media_names.contains(&attachment.name)
                    && !card.question_media_names.contains(&attachment.name)
            })
            .or_else(|| {
                card.attachments.iter().find(|attachment| {
                    attachment.kind == AttachmentKind::Image
                        && card.answer_media_names.contains(&attachment.name)
                })
            })
    } else {
        card.attachments.iter().find(|attachment| {
            attachment.kind == AttachmentKind::Image
                && card.question_media_names.contains(&attachment.name)
        })
    }
}

/// The question to show above a card's answer, unless the answer already
/// shows it somewhere of its own.
///
/// An answer is read against its question: "Magnetic north." alone does not
/// say what it answers, and grading it means remembering a screen that is
/// gone. Most imported cards are written as the question, a rule and the
/// answer already. Those open with the question, which is then set here as
/// the quiet line above the answer like any other card's, and the answer is
/// what follows it; see [`answer_start`]. A back that quotes its question
/// anywhere else keeps the layout its author gave it.
fn question_above_answer(card: &Card) -> Option<StyledPage> {
    let question = card.front.trim();
    if question.is_empty() || (card.back.contains(question) && answer_start(card).is_none()) {
        return None;
    }
    let offset = card.front.len() - card.front.trim_start().len();
    Some(styled_page(
        &card.front,
        &card.front_spans,
        offset,
        offset + question.len(),
    ))
}

/// Where the answer proper starts in a back that opens by repeating its
/// question, as imported cards do.
///
/// Without this an imported card set its question twice on the answer side:
/// once as the quiet line above the rule and again, at the answer's size, as
/// the first line of the back. `None` when the back does not open with the
/// question, or is nothing but the question.
fn answer_start(card: &Card) -> Option<usize> {
    let question = card.front.trim();
    if question.is_empty() {
        return None;
    }
    let rest = card.back.trim_start().strip_prefix(question)?;
    let start = card.back.len() - rest.trim_start().len();
    (start < card.back.len()).then_some(start)
}

/// The words a side shows: the front, or the back from where its answer
/// starts.
fn side_page(card: &Card, answer: bool) -> StyledPage {
    if answer {
        let start = answer_start(card).unwrap_or(0);
        let mut page = styled_page(&card.back, &card.back_spans, start, card.back.len());
        if image_for_side(card, true).is_some() {
            compact_caption(&mut page);
        }
        page
    } else {
        StyledPage {
            text: card.front.clone(),
            spans: card.front_spans.clone(),
        }
    }
}

/// Short image captions often arrive as separate HTML blocks with an
/// empty line between every field. Keep line breaks and emphasis, and
/// leave longer prose and mixed paragraph structures alone.
fn compact_caption(page: &mut StyledPage) {
    let text = &page.text;
    if text.len() > 512 || !text.contains("\n\n") {
        return;
    }
    let fields: Vec<_> = text.split("\n\n").collect();
    if !(3..=8).contains(&fields.len())
        || fields
            .iter()
            .any(|field| field.is_empty() || field.contains('\n') || field.chars().count() > 60)
    {
        return;
    }
    let removed: Vec<_> = text.match_indices("\n\n").map(|(at, _)| at + 1).collect();
    let adjusted = |offset| offset - removed.partition_point(|&at| at < offset);
    for span in &mut page.spans {
        span.start = adjusted(span.start);
        span.end = adjusted(span.end);
    }
    page.spans.retain(|span| span.start < span.end);
    page.text = fields.join("\n");
}

fn side_text(card: &Card, answer: bool) -> &str {
    if answer {
        &card.back
    } else {
        &card.front
    }
}

fn deck_label(name: &str) -> String {
    if let Some((parent, child)) = name.rsplit_once("::") {
        return bounded_label(&format!("{child} · {parent}"), "Imported deck");
    }
    bounded_label(name, "Imported deck")
}

fn bounded_label(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return fallback.to_owned();
    }
    let mut output = value.chars().take(64).collect::<String>();
    if value.chars().count() > 64 {
        output.push('\u{2026}');
    }
    output
}

fn reviewed_sentence(count: usize) -> String {
    if count == 1 {
        "You reviewed 1 card today.".to_owned()
    } else {
        format!("You reviewed {count} cards today.")
    }
}

/// When the next card comes back, in words. A collection with nothing left
/// to schedule needs new cards from the computer, and says so.
fn next_due_sentence(days: Option<i64>) -> String {
    match days {
        Some(1) => "The next cards are due tomorrow.".to_owned(),
        Some(days) if days > 1 => format!("The next cards are due in {days} days."),
        _ => "Send more cards from your computer to keep going.".to_owned(),
    }
}

/// Where the reader is in today's cards, as the one quiet line above a card.
///
/// Only the count. Which side is showing is plain from the card itself, and a
/// bar measuring the same count a second time was the heaviest thing on a
/// screen whose words are the point.
fn review_status(saving: Option<Grade>, completed: usize, total: usize) -> String {
    let position = format!("{} of {total}", completed + 1);
    match saving {
        Some(grade) => format!("Saving {} · {position}", grade.label()),
        None => position,
    }
}

/// The size a card's words are set at, two steps above the reader's own.
///
/// A card is one sentence or a few words, and it is the only thing on the
/// screen that is read rather than glanced at. Set at the interface's size it
/// weighed the same as the deck's name over it and the buttons under it, so
/// nothing on the page was obviously the card.
fn hero_scale(reader: TextScale) -> TextScale {
    reader
        .larger()
        .and_then(TextScale::larger)
        .or_else(|| reader.larger())
        .unwrap_or(reader)
}

fn main() -> ExitCode {
    match kobo_sdk::run("flashcards", Flashcards::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("flashcards: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_flashcards_format::{
        encode, rasterize_svg, Attachment, BundleManifest, Deck, DeckConfiguration, DeckQueue,
        Note, NoteType, ReviewQueue, Source, CONVERTER_REVISION,
    };
    use kobo_ui::{render_all, LayoutKind, PictureCache, Surface, CLARA_BW_METRICS};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Once;

    fn install_fonts() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            kobo_text::install(CLARA_BW_METRICS).expect("Cobalt text face");
            let font = kobo_text::BookFont::from_bytes(
                JAPANESE_FONT,
                "CobaltJapanese-Regular.otf",
                CLARA_BW_METRICS,
            )
            .expect("Japanese face");
            kobo_ui::put_book_typesetter(JAPANESE_FONT_HANDLE, Box::new(font));
        });
    }

    fn source(card_count: usize) -> Source {
        Source {
            package_kind: "apkg".to_owned(),
            collection_member: "collection.anki2".to_owned(),
            collection_schema: 18,
            normalized_schema: 18,
            collection_id: 1,
            collection_created: 0,
            collection_modified: 1,
            schema_modified: 1,
            dirty: 0,
            user_sequence: 0,
            last_sync: 0,
            note_count: card_count,
            card_count,
            converter_revision: CONVERTER_REVISION.to_owned(),
            original_config_json: "{}".to_owned(),
            original_models_json: "{}".to_owned(),
            original_decks_json: "{}".to_owned(),
            original_deck_configurations_json: "{}".to_owned(),
            original_tags_json: "{}".to_owned(),
            normalized_config: Vec::new(),
            normalized_tags: Vec::new(),
        }
    }

    fn fixture_card(id: i64, deck_id: i64) -> Card {
        Card {
            id,
            note_id: id,
            deck_id,
            ordinal: 0,
            user_sequence: 0,
            queue: 2,
            card_type: 2,
            due: 1,
            interval: 4,
            ease_factor: 2500,
            repetitions: 2,
            lapses: 0,
            remaining_steps: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
            modified: 1,
            template_name: "Recognition".to_owned(),
            front: "Question".to_owned(),
            back: "Answer".to_owned(),
            front_spans: Vec::new(),
            back_spans: Vec::new(),
            tags: Vec::new(),
            question_media_names: Vec::new(),
            answer_media_names: Vec::new(),
            media_names: Vec::new(),
            attachments: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn fixture_bundle(with_cards: bool) -> ParsedBundle {
        let count = usize::from(with_cards) * 2;
        let mut manifest = BundleManifest::empty(source(count));
        manifest.notetypes.push(NoteType {
            id: 1,
            name: "Basic".to_owned(),
            original_json: "{}".to_owned(),
        });
        manifest.deck_configurations.push(DeckConfiguration {
            id: 1,
            name: "Default".to_owned(),
            original_json: "{}".to_owned(),
        });
        for (id, name) in [(1, "日本語"), (2, "Sentences")] {
            manifest.decks.push(Deck {
                id,
                name: name.to_owned(),
                configuration_id: Some(1),
                original_json: "{}".to_owned(),
            });
        }
        if with_cards {
            for id in 1..=2 {
                manifest.notes.push(Note {
                    id,
                    guid: format!("guid-{id}"),
                    notetype_id: 1,
                    modified: 1,
                    user_sequence: 0,
                    tags: Vec::new(),
                    fields: vec![format!("field-{id}")],
                    sort_field: format!("field-{id}"),
                    checksum: id,
                    flags: 0,
                    data: String::new(),
                });
                manifest.cards.push(fixture_card(id, id));
            }
            manifest.review_queue = ReviewQueue {
                card_ids: vec![1, 2],
                new_count: 1,
                learning_count: 0,
                review_count: 1,
                decks: vec![
                    DeckQueue {
                        source_index: 0,
                        root_deck_id: 1,
                        card_ids: vec![1],
                        new_count: 1,
                        learning_count: 0,
                        review_count: 0,
                    },
                    DeckQueue {
                        source_index: 0,
                        root_deck_id: 2,
                        card_ids: vec![2],
                        new_count: 0,
                        learning_count: 0,
                        review_count: 1,
                    },
                ],
            };
        }
        let bytes = encode(manifest, BTreeMap::new()).expect("fixture bundle");
        decode(&bytes).expect("decoded fixture")
    }

    /// A fixed day well after any fixture collection was made.
    const TEST_DAY: i64 = 20_000;

    impl Flashcards {
        fn open_study(&mut self) {
            self.fixed_day = Some(TEST_DAY);
            self.replay_log(b"");
        }

        fn grade_now(&mut self, card_id: i64, grade: Grade) {
            let (Some(bundle), Some(study)) = (&self.bundle, &mut self.study) else {
                panic!("no collection open");
            };
            study.grade(bundle.manifest(), card_id, grade);
        }
    }

    fn review_model(answer: bool) -> ReviewScreenModel {
        ReviewScreenModel {
            deck: "Japanese".to_owned(),
            status: "3 of 18".to_owned(),
            details: None,
            attachment_note: None,
            media_note: None,
            picture: None,
            answer,
            saving: None,
            japanese_font: None,
            menu_open: false,
            page: 0,
            pages: 1,
            hero_scale: hero_scale(TextScale::Default),
            question: None,
        }
    }

    fn japanese_pictures() -> (PictureCache, TilePicture, TilePicture) {
        let mut cache = PictureCache::default();
        let mut tiles = Vec::new();
        for (handle, text) in [(PICTURE_HANDLE, "日本語"), (PictureHandle(2), "答え")] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="260">
                  <rect x="1" y="1" width="638" height="258" fill="white" stroke="black"/>
                  <text x="320" y="155" text-anchor="middle" font-size="92">{text}</text>
                </svg>"#
            );
            let png = rasterize_svg(svg.as_bytes()).expect("safe Japanese SVG");
            let picture = kobo_image::decode(&png)
                .expect("SVG PNG")
                .fit(900, 480)
                .expect("fit");
            tiles.push(TilePicture::new(handle, picture.width(), picture.height()));
            assert!(cache.put(
                handle,
                picture.width(),
                picture.height(),
                picture.into_grey(),
            ));
        }
        (cache, tiles[0], tiles[1])
    }

    fn render_png(screen: &Screen, pictures: &PictureCache, pressed: Option<ActionId>) -> Vec<u8> {
        install_fonts();
        let chrome = Chrome::measuring(screen.owns_back);
        let mut surface = Surface::new(
            usize::try_from(CLARA_BW_METRICS.width).expect("width"),
            usize::try_from(CLARA_BW_METRICS.height).expect("height"),
        );
        render_all(
            screen,
            &CLARA_BW_METRICS,
            &chrome,
            pictures,
            &mut surface,
            None,
        );
        if let Some(action) = pressed {
            let rect = screen
                .layout_with(&CLARA_BW_METRICS, &chrome)
                .rect_of_action(action)
                .expect("pressed action");
            surface.invert_press(rect, &CLARA_BW_METRICS);
        }
        kobo_image::encode_png_grey(
            u32::try_from(surface.width).expect("width"),
            u32::try_from(surface.height).expect("height"),
            &surface.pixels,
        )
        .expect("PNG")
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one explicit inventory keeps every required golden state auditable"
    )]
    fn screen_text(screen: &Screen, needle: &str) -> bool {
        screen.nodes.iter().any(|node| match node {
            kobo_sdk::Node::Heading { text, .. }
            | kobo_sdk::Node::Text { text, .. }
            | kobo_sdk::Node::Secondary { text, .. }
            | kobo_sdk::Node::RichText { text, .. } => text.contains(needle),
            // A command is set with non-breaking hyphens so it never wraps
            // inside a flag; it reads the same.
            kobo_sdk::Node::Quote { text, .. } => text.replace('\u{2011}', "-").contains(needle),
            kobo_sdk::Node::Rows { rows, .. } => rows
                .iter()
                .any(|row| row.title.contains(needle) || row.summary.contains(needle)),
            kobo_sdk::Node::Button { label, .. } => label.contains(needle),
            kobo_sdk::Node::Splash { title, summary, .. } => {
                title.contains(needle) || summary.contains(needle)
            }
            _ => false,
        })
    }

    #[test]
    fn a_missing_collection_offers_first_use_setup() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};

        let mut app = Flashcards::default();
        let mut context = Context::default();
        app.start_download(&mut context);
        app.on_store(&mut context, StoreResult::Denied(StoreError::Missing));
        assert_eq!(app.view, View::FirstUse);
        let screen = app.screen(&context);
        assert!(screen_text(&screen, "No collection yet"));
        assert!(screen_text(&screen, "kobo send deck.apkg"));
        assert!(screen
            .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
            .issues
            .is_empty());
    }

    fn answer_store(
        values: &mut std::collections::BTreeMap<String, Vec<u8>>,
        blobs: &mut std::collections::BTreeMap<String, Vec<u8>>,
        writes: &mut std::collections::BTreeMap<String, Vec<u8>>,
        request: kobo_sdk::StoreRequest,
    ) -> kobo_sdk::StoreResult {
        use kobo_sdk::{StoreError, StoreRequest, StoreResult};
        match request {
            StoreRequest::Save { key, value } => {
                values.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: values.get(&key).cloned(),
                key,
            },
            StoreRequest::Forget { key } => {
                values.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::List => StoreResult::Keys(values.keys().cloned().collect()),
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                last,
            } => {
                let offset = offset as usize;
                let pending = writes.entry(name.clone()).or_default();
                if pending.len() < offset + bytes.len() {
                    pending.resize(offset + bytes.len(), 0);
                }
                pending[offset..offset + bytes.len()].copy_from_slice(&bytes);
                let size = u32::try_from(pending.len()).expect("test blob fits in u32");
                if last {
                    let finished = writes.remove(&name).unwrap_or_default();
                    blobs.insert(name.clone(), finished);
                }
                StoreResult::ShelfWritten { name, size }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(blob) = blobs.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                let offset = offset as usize;
                let end = (offset + length as usize).min(blob.len());
                StoreResult::ShelfRead {
                    name,
                    offset: u32::try_from(offset).expect("test offset fits in u32"),
                    bytes: blob.get(offset..end).unwrap_or(&[]).to_vec(),
                    size: u32::try_from(blob.len()).expect("test blob fits in u32"),
                }
            }
            StoreRequest::ShelfRemove { name } => {
                blobs.remove(&name);
                writes.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            StoreRequest::ShelfList => StoreResult::Shelf(
                blobs
                    .iter()
                    .map(|(name, bytes)| {
                        (
                            name.clone(),
                            u32::try_from(bytes.len()).expect("test blob fits in u32"),
                        )
                    })
                    .collect(),
            ),
        }
    }

    type TestMaps = std::collections::BTreeMap<String, Vec<u8>>;

    fn pump_transfers(
        runner: &mut kobo_sdk::AppRunner<Flashcards>,
        mut commands: Vec<kobo_sdk::Command>,
        values: &mut TestMaps,
        blobs: &mut TestMaps,
        writes: &mut TestMaps,
    ) {
        for _ in 0..40 {
            let mut next = Vec::new();
            for command in commands {
                let kobo_sdk::Command::Store(request) = command else {
                    continue;
                };
                let result = answer_store(values, blobs, writes, request);
                next.extend(runner.store_result(result));
            }
            if next.is_empty() {
                return;
            }
            commands = next;
        }
        panic!("the transfers did not settle");
    }

    #[test]
    fn a_newly_delivered_collection_replaces_the_first_use_screen_on_resume() {
        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = kobo_sdk::AppRunner::new(Flashcards::default());
        let commands = runner.start();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        assert_eq!(runner.app().view, View::FirstUse);
        blobs.insert(BUNDLE_NAME.to_owned(), sample::collection());
        let commands = runner.resume();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        assert_eq!(runner.app().view, View::Decks);
        assert!(!runner.app().deck_choices().rows.is_empty());
    }

    #[test]
    fn four_of_nine_decks_stay_selected_across_pages_and_again_stays_in_scope() {
        install_fonts();
        let mut m = fixture_bundle(true).manifest().clone();
        m.sources[0].note_count = 9;
        m.sources[0].card_count = 9;
        for id in 3..=9 {
            let mut deck = m.decks[1].clone();
            deck.id = id;
            deck.name = format!("Topic {id}");
            m.decks.push(deck);
            let mut note = m.notes[0].clone();
            note.id = id;
            note.guid = format!("guid-{id}");
            m.notes.push(note);
            m.cards.push(fixture_card(id, id));
            m.review_queue.card_ids.push(id);
            m.review_queue.review_count += 1;
            m.review_queue.decks.push(DeckQueue {
                source_index: 0,
                root_deck_id: id,
                card_ids: vec![id],
                new_count: 0,
                learning_count: 0,
                review_count: 1,
            });
        }
        for (deck, topic) in m.decks.iter_mut().zip([
            "Anatomy",
            "Biochemistry",
            "Cell biology",
            "Ecology",
            "Genetics",
            "Immunology",
            "Microbiology",
            "Neuroscience",
            "Physiology",
        ]) {
            deck.name = topic.to_owned();
        }
        let bytes = encode(m, BTreeMap::new()).unwrap();
        let mut app = Flashcards {
            bundle_digest: digest_hex(&bytes),
            bundle: Some(decode(&bytes).unwrap()),
            japanese_font: Some(JAPANESE_FONT_HANDLE),
            view: View::Decks,
            ..Flashcards::default()
        };
        app.open_study();
        let ctx = kobo_sdk::AppRunner::new(Flashcards::default());
        app.prepare_deck_pages(&ctx.context());
        assert!(app.deck_pages.len() > 1);
        let groups = [0, 5, 6, 8];
        let expected = groups.map(|i| app.study.as_ref().unwrap().groups()[i].deck_id);
        let mut runner = kobo_sdk::AppRunner::new(app);
        for group in groups {
            let index = runner
                .app()
                .deck_pages
                .iter()
                .position(|page| page.contains(&(group + 1)))
                .unwrap();
            for _ in runner.app().deck_page..index {
                runner.action(action_id("deck-page-next"));
            }
            assert_eq!(runner.app().deck_page, index);
            runner.action(action_id(&format!("deck-{group}")));
        }
        assert_eq!(runner.app().selected.len(), 4);
        let screen = runner.app().deck_picker();
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .nodes
            .iter()
            .any(|n| n.text_lines.iter().any(|s| s.contains("4 selected"))));
        assert!(!screen
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .has_errors());
        if let Some(file) = std::env::var_os("FLASHCARDS_SELECTION_PREVIEW") {
            std::fs::write(file, render_png(&screen, &PictureCache::default(), None)).unwrap();
        }
        runner.action(action_id("start-review"));
        assert_eq!(runner.app().view, View::Review);
        let ids = runner.app().active_card_ids();
        assert_eq!(ids.len(), 4);
        assert!(ids.iter().all(|id| expected.contains(id)));
        runner.action(action_id("answer"));
        let commands = runner.action(action_id("again"));
        pump_transfers(
            &mut runner,
            commands,
            &mut TestMaps::new(),
            &mut TestMaps::new(),
            &mut TestMaps::new(),
        );
        let after = runner.app().active_card_ids();
        assert_eq!(after.last(), ids.first());
        assert_eq!(after.len(), 4);
        assert!(after.iter().all(|id| expected.contains(id)));
    }

    #[test]
    fn deck_selection_is_explicit_and_start_uses_the_selected_cards() {
        install_fonts();
        let mut app = Flashcards {
            bundle: Some(fixture_bundle(true)),
            japanese_font: Some(JAPANESE_FONT_HANDLE),
            view: View::Decks,
            ..Flashcards::default()
        };
        app.open_study();
        let mut runner = kobo_sdk::AppRunner::new(app);
        runner.action(action_id("start-review"));
        assert_eq!(runner.app().view, View::Decks);
        runner.action(action_id("deck-0"));
        runner.action(action_id("deck-1"));
        assert_eq!(runner.app().selected.len(), 2);
        runner.action(action_id("start-review"));
        assert_eq!(runner.app().view, View::Review);
        assert_eq!(runner.app().active_card_ids().len(), 2);
        runner.action(action_id("choose-deck"));
        runner.action(action_id("deck-all"));
        runner.action(action_id("deck-1"));
        runner.action(action_id("start-review"));
        assert_eq!(runner.app().active_card_ids().len(), 1);
    }

    #[test]
    fn the_sample_deck_loads_after_writing() {
        use kobo_sdk::{AppRunner, StoreRequest, StoreResult};

        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = AppRunner::new(Flashcards::default());
        let commands = runner.start();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        assert_eq!(runner.app().view, View::FirstUse);
        let commands = runner.action(action_id("sample"));
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        assert_eq!(runner.app().view, View::Decks);
        assert!(screen_text(
            &runner.app().screen(&runner.context()),
            "Getting started"
        ));
        assert_eq!(
            answer_store(
                &mut values,
                &mut blobs,
                &mut writes,
                StoreRequest::ShelfList
            ),
            StoreResult::Shelf(vec![(
                BUNDLE_NAME.to_owned(),
                u32::try_from(sample::collection().len()).expect("sample fits in u32")
            )])
        );
    }

    /// Starts the sample deck, grades its first card and reaches the next.
    fn graded_once(
        values: &mut TestMaps,
        blobs: &mut TestMaps,
        writes: &mut TestMaps,
    ) -> kobo_sdk::AppRunner<Flashcards> {
        let mut runner = kobo_sdk::AppRunner::new(Flashcards {
            fixed_day: Some(TEST_DAY),
            ..Flashcards::default()
        });
        let commands = runner.start();
        pump_transfers(&mut runner, commands, values, blobs, writes);
        for action in [
            "sample",
            "deck-0",
            "start-review",
            "answer",
            "good",
            "answer",
        ] {
            let commands = runner.action(action_id(action));
            pump_transfers(&mut runner, commands, values, blobs, writes);
        }
        assert!(runner.app().answer);
        runner
    }

    fn log_reads(commands: &[kobo_sdk::Command]) -> Vec<u32> {
        commands
            .iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::ShelfRead {
                    name,
                    offset,
                    ..
                }) if name == REVIEW_LOG_NAME => Some(*offset),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_second_grade_adds_its_line_to_the_log_the_first_one_wrote() {
        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = graded_once(&mut values, &mut blobs, &mut writes);
        let first = blobs[REVIEW_LOG_NAME].clone();
        assert_eq!(runner.app().written_log.as_ref(), Some(&first));

        let commands = runner.action(action_id("easy"));
        assert_eq!(log_reads(&commands), [0]);
        assert!(runner.app().review_download.is_none());
        let line = runner.app().pending_review.clone().expect("a grade");
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        let second = [first.as_slice(), line.as_bytes(), b"\n"].concat();
        assert_eq!(blobs[REVIEW_LOG_NAME], second);
        assert_eq!(validate_review_log(&second), Ok(2));
        assert_eq!(runner.app().reviewed_count(), 2);
        assert!(!runner.app().saving);
    }

    #[test]
    fn a_long_log_is_recognised_by_its_length_and_its_last_piece() {
        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = graded_once(&mut values, &mut blobs, &mut writes);
        let line = blobs[REVIEW_LOG_NAME].clone();
        let log = line.repeat(MAX_SHELF_CHUNK / line.len() + 40);
        blobs.insert(REVIEW_LOG_NAME.to_owned(), log.clone());
        runner.app_mut().written_log = Some(log.clone());

        let commands = runner.action(action_id("good"));
        assert_eq!(
            log_reads(&commands),
            [u32::try_from(log.len() - MAX_SHELF_CHUNK).unwrap()]
        );
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        let written = &blobs[REVIEW_LOG_NAME];
        assert!(written.starts_with(&log));
        assert_eq!(validate_review_log(written), Ok(log.len() / line.len() + 1));
    }

    /// A refusal carries no name. One for the settings, saved just before the
    /// grade, must not be taken for an answer about the log.
    #[test]
    fn another_records_refusal_does_not_disturb_a_log_being_looked_at() {
        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = graded_once(&mut values, &mut blobs, &mut writes);
        let line = blobs[REVIEW_LOG_NAME].clone();
        let log = line.repeat(MAX_SHELF_CHUNK / line.len() + 40);
        let app = runner.app_mut();
        app.written_log = Some(log.clone());
        let mut context = Context::default();
        app.record_review(&mut context, Grade::Good);
        let record = app.pending_review.clone().expect("a grade");
        app.on_save(
            &mut context,
            SETTINGS,
            StoreResult::Denied(StoreError::TooFull),
        );
        assert!(app.checking_log && app.saving && app.review_download.is_none());

        let end = log_end(&log);
        app.on_shelf(
            &mut context,
            REVIEW_LOG_NAME,
            StoreResult::ShelfRead {
                name: REVIEW_LOG_NAME.to_owned(),
                offset: u32::try_from(end).unwrap(),
                bytes: log[end..].to_vec(),
                size: u32::try_from(log.len()).unwrap(),
            },
        );
        assert!(app.review_download.is_none());
        let upload = app.review_upload.take().expect("the log going back");
        assert_eq!(
            upload.take(),
            [log.as_slice(), record.as_bytes(), b"\n"].concat()
        );
    }

    #[test]
    fn a_log_changed_between_two_grades_is_read_again_and_nothing_in_it_is_lost() {
        let graded = |change: &dyn Fn(&mut TestMaps)| {
            let (mut values, mut blobs, mut writes) =
                (TestMaps::new(), TestMaps::new(), TestMaps::new());
            let mut runner = graded_once(&mut values, &mut blobs, &mut writes);
            change(&mut blobs);
            let before = blobs.get(REVIEW_LOG_NAME).cloned();
            let commands = runner.action(action_id("easy"));
            let line = runner.app().pending_review.clone().expect("a grade");
            pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
            assert!(!runner.app().saving);
            let refused = runner.app().media_message.clone();
            (before, blobs.get(REVIEW_LOG_NAME).cloned(), line, refused)
        };
        let log = |bytes: &mut TestMaps| bytes.get_mut(REVIEW_LOG_NAME).unwrap().clone();

        // Another record of the same length, so only the words differ.
        let (before, after, line, _) = graded(&|blobs| {
            let changed = String::from_utf8(log(blobs))
                .unwrap()
                .replace("good", "hard");
            blobs.insert(REVIEW_LOG_NAME.to_owned(), changed.into_bytes());
        });
        let before = before.unwrap();
        assert!(String::from_utf8_lossy(&before).contains("hard"));
        assert_eq!(
            after,
            Some([before.as_slice(), line.as_bytes(), b"\n"].concat())
        );

        // A longer log than the one the app wrote.
        let (before, after, line, _) = graded(&|blobs| {
            let longer = log(blobs).repeat(3);
            blobs.insert(REVIEW_LOG_NAME.to_owned(), longer);
        });
        assert_eq!(
            after,
            Some([before.unwrap().as_slice(), line.as_bytes(), b"\n"].concat())
        );

        // A log taken away starts again, as it always has.
        let (_, after, line, _) = graded(&|blobs| {
            blobs.remove(REVIEW_LOG_NAME);
        });
        assert_eq!(after, Some([line.as_bytes(), b"\n"].concat()));

        // And a damaged one is refused and left as it is.
        let (before, after, _, refused) = graded(&|blobs| {
            let mut damaged = log(blobs);
            damaged[0] = b'x';
            blobs.insert(REVIEW_LOG_NAME.to_owned(), damaged);
        });
        assert_eq!(after, before);
        assert!(refused.is_some_and(|message| message.starts_with("Review not saved.")));
    }

    #[test]
    fn a_grade_the_shelf_refuses_leaves_no_kept_log_behind() {
        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = graded_once(&mut values, &mut blobs, &mut writes);
        let before = blobs[REVIEW_LOG_NAME].clone();
        let commands = runner.action(action_id("easy"));
        let kobo_sdk::Command::Store(look) = commands
            .into_iter()
            .find(|command| matches!(command, kobo_sdk::Command::Store(_)))
            .unwrap()
        else {
            unreachable!("only store commands were kept")
        };
        let answer = answer_store(&mut values, &mut blobs, &mut writes, look);
        runner.store_result(answer);
        assert!(runner.app().review_upload.is_some());
        runner.store_result(StoreResult::Denied(StoreError::TooFull));
        assert!(!runner.app().saving);
        assert!(runner.app().written_log.is_none());
        assert_eq!(blobs[REVIEW_LOG_NAME], before);

        // The next try reads the log from the start and saves the grade.
        let commands = runner.action(action_id("easy"));
        assert!(runner.app().review_download.is_some());
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        assert_eq!(validate_review_log(&blobs[REVIEW_LOG_NAME]), Ok(2));
    }

    #[test]
    fn the_japanese_face_is_asked_for_exactly_when_some_text_needs_it() {
        let by_text = |manifest: &BundleManifest| {
            manifest
                .decks
                .iter()
                .map(|deck| deck.name.as_str())
                .chain(manifest.cards.iter().flat_map(|card| {
                    [
                        card.front.as_str(),
                        card.back.as_str(),
                        card.template_name.as_str(),
                    ]
                }))
                .filter(|text| !text.is_ascii())
                .any(|text| matches!(card_text_font(text), Ok(CardTextFont::Japanese)))
        };
        let plain = fixture_bundle(true).manifest().clone();
        for (words, expected) in [
            ("Plain words", false),
            ("Caf\u{e9} \u{2014} na\u{ef}ve", false),
            ("\u{65e5}\u{672c}\u{8a9e}", true),
            ("Tokyo \u{6771}\u{4eac}", true),
        ] {
            for place in 0..4 {
                let mut manifest = plain.clone();
                for deck in &mut manifest.decks {
                    deck.name = "Deck".to_owned();
                }
                for card in &mut manifest.cards {
                    card.front = "Front".to_owned();
                    card.back = "Back".to_owned();
                    card.template_name = "Card 1".to_owned();
                }
                let card = manifest.cards.last_mut().unwrap();
                match place {
                    0 => manifest.decks[0].name = words.to_owned(),
                    1 => card.front = words.to_owned(),
                    2 => card.back = words.to_owned(),
                    _ => card.template_name = words.to_owned(),
                }
                assert_eq!(needs_japanese(&manifest), expected, "{words} at {place}");
                assert_eq!(by_text(&manifest), expected, "{words} at {place}");
            }
        }
    }

    #[test]
    fn a_collection_schedules_the_same_without_the_records_only_a_computer_reads() {
        let whole = decode(&sample::collection()).unwrap();
        let mut kept = whole.clone();
        kept.drop_host_records();
        assert!(!whole.manifest().notes.is_empty());
        assert!(kept.manifest().notes.is_empty());
        let records: Vec<ReviewRecord> = whole
            .manifest()
            .cards
            .iter()
            .step_by(2)
            .map(|card| ReviewRecord {
                bundle_sha256: digest_hex(&sample::collection()),
                card_id: card.id,
                grade: "good".to_owned(),
                imported_due: card.due,
                imported_reps: i64::from(card.repetitions),
                day: Some(TEST_DAY),
            })
            .collect();
        let schedule = |bundle: &ParsedBundle| {
            let mut study = Study::new(bundle.manifest(), TEST_DAY, 0);
            study.replay(bundle.manifest(), &records);
            (
                study.due(bundle.manifest(), None),
                study.cleared_today(bundle.manifest(), None),
                study.next_due_day(bundle.manifest(), None),
                study
                    .groups()
                    .iter()
                    .map(|group| (group.name.clone(), group.deck_id))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(schedule(&kept), schedule(&whole));
    }

    #[test]
    fn a_restart_keeps_recorded_reviews() {
        use kobo_sdk::AppRunner;

        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = AppRunner::new(Flashcards::default());
        let commands = runner.start();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        let commands = runner.action(action_id("sample"));
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        for action in ["deck-0", "start-review", "answer", "good"] {
            let commands = runner.action(action_id(action));
            pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        }
        assert!(blobs.contains_key(REVIEW_LOG_NAME));

        let mut restarted = AppRunner::new(Flashcards::default());
        let commands = restarted.start();
        pump_transfers(
            &mut restarted,
            commands,
            &mut values,
            &mut blobs,
            &mut writes,
        );
        assert_eq!(restarted.app().view, View::Decks);
        assert_eq!(restarted.app().reviewed_count(), 1);
        assert!(restarted
            .app()
            .deck_choices()
            .rows
            .iter()
            .any(|choice| choice.due == 5));
    }

    #[test]
    fn the_answer_is_shown_under_its_question_and_a_rule() {
        use kobo_sdk::AppRunner;

        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = AppRunner::new(Flashcards {
            fixed_day: Some(TEST_DAY),
            ..Flashcards::default()
        });
        let commands = runner.start();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        for action in ["sample", "deck-0", "start-review", "answer"] {
            let commands = runner.action(action_id(action));
            pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        }
        let card = runner.app().current_card().expect("a card").clone();
        let screen = runner.app().screen(&runner.context());
        let order = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Secondary { text, .. } if *text == card.front => Some("question"),
                kobo_sdk::Node::Divider { .. } => Some("rule"),
                kobo_sdk::Node::RichText { text, .. } if *text == card.back => Some("answer"),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(order, ["question", "rule", "answer"]);
    }

    #[test]
    fn the_answer_is_set_larger_than_the_muted_question_above_it_and_no_bar_counts_cards() {
        let mut model = review_model(true);
        model.question = Some(StyledPage {
            text: "What does a compass needle point toward?".to_owned(),
            spans: Vec::new(),
        });
        let screen = review_screen(&model, "Magnetic north.", &[]);
        assert!(
            screen.reading,
            "the card's words are set in the reading face"
        );
        assert!(
            screen.text_scale.map(TextScale::percent) > Some(TextScale::Default.percent()),
            "the card's words are set above the reader's own size: {:?}",
            screen.text_scale
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            kobo_sdk::Node::Secondary { text, .. } if text == "What does a compass needle point toward?"
        )));
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            kobo_sdk::Node::RichText { text, .. } if text == "Magnetic north."
        )));
        assert!(!screen
            .nodes
            .iter()
            .any(|node| matches!(node, kobo_sdk::Node::Progress { .. })));
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let height_of = |words: &str| {
            layout
                .nodes
                .iter()
                .find(|node| node.text_lines.concat().contains(words))
                .map_or_else(
                    || panic!("{words}: {:?}", layout.nodes),
                    |node| node.rect.height,
                )
        };
        assert!(height_of("Magnetic") > height_of("compass"));
    }

    #[test]
    fn a_japanese_question_stays_in_the_face_that_can_draw_it() {
        let mut model = review_model(true);
        model.question = Some(StyledPage {
            text: "こんにちは".to_owned(),
            spans: Vec::new(),
        });
        let screen = review_screen(&model, "Hello", &[]);
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            kobo_sdk::Node::RichText { text, .. } if text == "こんにちは"
        )));
    }

    #[test]
    fn an_imported_back_that_opens_with_its_question_shows_the_answer_alone_under_it() {
        let mut card = fixture_card(1, 1);
        card.front = "Name this star pattern.".to_owned();
        card.back = "Name this star pattern.\n\nThe Plough.".to_owned();
        assert_eq!(
            question_above_answer(&card).map(|page| page.text),
            Some("Name this star pattern.".to_owned())
        );
        assert_eq!(side_page(&card, true).text, "The Plough.");
        card.back = "Name this star pattern.".to_owned();
        assert!(question_above_answer(&card).is_none());
        assert_eq!(side_page(&card, true).text, "Name this star pattern.");
    }

    #[test]
    fn an_answer_that_quotes_its_question_elsewhere_is_shown_as_written() {
        let mut card = fixture_card(1, 1);
        card.front = "Capital of France?".to_owned();
        card.back = "Paris, the capital. Capital of France?".to_owned();
        assert!(question_above_answer(&card).is_none());
        card.back = "Paris".to_owned();
        assert_eq!(
            question_above_answer(&card).map(|page| page.text),
            Some("Capital of France?".to_owned())
        );
    }

    #[test]
    fn a_card_answered_again_comes_back_before_the_session_ends() {
        use kobo_sdk::AppRunner;

        let (mut values, mut blobs, mut writes) =
            (TestMaps::new(), TestMaps::new(), TestMaps::new());
        let mut runner = AppRunner::new(Flashcards {
            fixed_day: Some(TEST_DAY),
            ..Flashcards::default()
        });
        let commands = runner.start();
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        let commands = runner.action(action_id("sample"));
        pump_transfers(&mut runner, commands, &mut values, &mut blobs, &mut writes);
        let mut act = |runner: &mut AppRunner<Flashcards>, action: &str| {
            let commands = runner.action(action_id(action));
            pump_transfers(runner, commands, &mut values, &mut blobs, &mut writes);
        };
        act(&mut runner, "deck-0");
        act(&mut runner, "start-review");
        let missed = runner.app().current_card().expect("a card").id;
        act(&mut runner, "answer");
        act(&mut runner, "again");
        let mut seen = Vec::new();
        while let Some(card) = runner.app().current_card().map(|card| card.id) {
            seen.push(card);
            act(&mut runner, "answer");
            act(&mut runner, "good");
        }
        assert_eq!(seen.last(), Some(&missed));
        assert_eq!(seen.len(), sample::CARDS.len());
        let done = runner.app().screen(&runner.context());
        assert!(screen_text(&done, "Done for today"));
        assert!(screen_text(&done, "You reviewed 6 cards today."));
    }

    fn japanese_review_screens() -> (Screen, Screen) {
        let (_, question_tile, answer_tile) = japanese_pictures();
        let mut question = review_model(false);
        question.deck = "日本語".to_owned();
        question.picture = Some(question_tile);
        question.japanese_font = Some(JAPANESE_FONT_HANDLE);
        let question_screen = review_screen(&question, "この言葉を読みます。", &[]);
        let mut answer = review_model(true);
        answer.deck = "日本語".to_owned();
        answer.japanese_font = Some(JAPANESE_FONT_HANDLE);
        answer.picture = Some(answer_tile);
        let answer_text = "答えは日本語です。 Important detail.";
        let detail_start = answer_text.find("detail").expect("detail text");
        let answer_screen = review_screen(
            &answer,
            answer_text,
            &[CardTextSpan {
                start: detail_start,
                end: detail_start + "detail".len(),
                style: kobo_flashcards_format::CardTextStyle {
                    strong: true,
                    ..kobo_flashcards_format::CardTextStyle::default()
                },
            }],
        );
        (question_screen, answer_screen)
    }

    fn long_text_screen() -> Screen {
        let long_text =
            "これは長いカードの文章です。安全にページを分け、操作を画面の下に残します。".repeat(90);
        let mut long_model = review_model(true);
        long_model.japanese_font = Some(JAPANESE_FONT_HANDLE);
        let long_pages = paginate_review_text(&long_model, &long_text, &[], CLARA_BW_METRICS);
        long_model.page = 1.min(long_pages.len().saturating_sub(1));
        long_model.pages = long_pages.len();
        review_screen(
            &long_model,
            &long_pages[long_model.page].text,
            &long_pages[long_model.page].spans,
        )
    }

    fn capture_cases() -> Vec<(&'static str, Screen, Option<ActionId>, bool)> {
        install_fonts();
        let (question_screen, answer_screen) = japanese_review_screens();
        let long_screen = long_text_screen();
        let mut deck_app = Flashcards {
            bundle: Some(fixture_bundle(true)),
            deck_pages: vec![vec![0, 1, 2]],
            japanese_font: Some(JAPANESE_FONT_HANDLE),
            view: View::Decks,
            ..Flashcards::default()
        };
        deck_app.open_study();
        let mut empty_app = Flashcards {
            bundle: Some(fixture_bundle(false)),
            view: View::Decks,
            ..Flashcards::default()
        };
        empty_app.open_study();
        let context = Context::default();
        deck_app.notice_documents = build_notice_documents(&context);
        let notice_index = {
            deck_app.view = View::Notices;
            deck_app.notice_index(&context)
        };
        let notice_screen = {
            deck_app.view = View::NoticeDocument;
            deck_app.notice_document = Some(0);
            deck_app.notice_page = 0;
            deck_app.notice()
        };
        let loading = |received, total| loading_screen(&context, received, total, false);
        let mut cases = vec![
            ("loading", loading(0, None), None, false),
            (
                "loading-progress",
                loading(384 * 1024, Some(1024 * 1024)),
                None,
                false,
            ),
            (
                "deck-picker",
                {
                    deck_app.view = View::Decks;
                    deck_app.deck_picker()
                },
                None,
                false,
            ),
            ("question-japanese-svg", question_screen, None, true),
            ("answer-reveal", answer_screen.clone(), None, true),
            (
                "rating-again",
                answer_screen.clone(),
                Some(action_id("again")),
                true,
            ),
            (
                "rating-hard",
                answer_screen.clone(),
                Some(action_id("hard")),
                true,
            ),
            (
                "rating-good",
                answer_screen.clone(),
                Some(action_id("good")),
                true,
            ),
            ("rating-easy", answer_screen, Some(action_id("easy")), true),
            ("long-text", long_screen, None, false),
            (
                "missing-media",
                problem_screen(
                    ProblemKind::UnsafeMedia,
                    "A required image is missing from the prepared bundle.",
                    false,
                ),
                None,
                false,
            ),
            (
                "unsafe-media",
                problem_screen(
                    ProblemKind::UnsafeMedia,
                    "A card image is outside the safe display rules.",
                    false,
                ),
                None,
                false,
            ),
            (
                "settings",
                settings_screen(false, &[0, 1, 2], (0, 1)),
                None,
                false,
            ),
            ("licenses", notice_index, None, false),
            ("license-document", notice_screen, None, false),
        ];
        cases.extend(setup_and_problem_cases(&empty_app));
        cases
    }

    fn setup_and_problem_cases(
        empty_app: &Flashcards,
    ) -> Vec<(&'static str, Screen, Option<ActionId>, bool)> {
        vec![
            ("empty", empty_app.deck_picker(), None, false),
            (
                "first-use",
                first_use_screen(&CLARA_BW_METRICS, false),
                None,
                false,
            ),
            (
                "done",
                done_screen("日本語", 18, Some(1), false, Some(JAPANESE_FONT_HANDLE)),
                None,
                false,
            ),
            (
                "corrupt-bundle",
                problem_screen(
                    ProblemKind::Corrupt,
                    "The staged collection is corrupt or unsupported.",
                    false,
                ),
                None,
                false,
            ),
        ]
    }

    #[test]
    fn compatibility_notice_is_unambiguous() {
        assert!(NOTICE.contains("Cobalt bundles"));
        assert!(NOTICE.contains("no linked study-engine code"));
        assert!(NOTICE.contains("no remote-network capability"));
        assert!(NOTICE.contains("local runtime IPC"));
        assert!(JAPANESE_FONT.len() <= kobo_sdk::MAX_FONT_BYTES);
        assert_eq!(
            digest_hex(JAPANESE_FONT),
            "150c82a7b6a4e39645099b3d27c96a00a148a1f57faf523027559910059c2dc0"
        );
    }

    #[test]
    fn deck_and_review_actions_meet_the_seven_millimetre_target() {
        install_fonts();
        let mut app = Flashcards {
            bundle: Some(fixture_bundle(true)),
            deck_pages: vec![vec![0, 1, 2]],
            japanese_font: Some(JAPANESE_FONT_HANDLE),
            view: View::Decks,
            ..Flashcards::default()
        };
        app.open_study();
        let deck = app
            .deck_picker()
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(false));
        for action in ["deck-all", "deck-0", "deck-1"] {
            let rect = deck
                .rect_of_action(action_id(action))
                .unwrap_or_else(|| panic!("{action}: {:?}", deck.nodes));
            assert!(
                rect.height >= CLARA_BW_METRICS.touch_target_minimum(),
                "{action}: {rect:?}"
            );
        }
        let answer = review_screen(&review_model(true), "Answer", &[]);
        let layout = answer.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        for grade in Grade::ALL {
            let rect = layout
                .rect_of_action(action_id(grade.action()))
                .expect("grade action");
            assert!(rect.width >= CLARA_BW_METRICS.touch_target_minimum());
            assert!(rect.height >= CLARA_BW_METRICS.touch_target_minimum());
        }
        let question = review_screen(&review_model(false), "Question", &[]);
        let reveal = question
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .rect_of_action(action_id("answer"))
            .expect("reveal action");
        assert!(reveal.height >= CLARA_BW_METRICS.touch_target_minimum());
    }

    #[test]
    fn deck_picker_counts_only_cards_remaining_this_session() {
        install_fonts();
        let mut app = Flashcards {
            bundle: Some(fixture_bundle(true)),
            deck_pages: vec![vec![0, 1, 2]],
            japanese_font: Some(JAPANESE_FONT_HANDLE),
            view: View::Decks,
            ..Flashcards::default()
        };
        app.open_study();
        app.grade_now(1, Grade::Good);
        let choices = app.deck_choices();
        let due: Vec<usize> = choices.rows.iter().map(|choice| choice.due).collect();
        assert_eq!(due, [1, 0]);
        let badges: Vec<Option<u32>> = app
            .deck_picker()
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Rows { rows, .. } => Some(rows.iter().map(|row| row.badge)),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(
            badges,
            [Some(1), None],
            "a finished deck carries a count, or a due one does not"
        );
        assert!(choices
            .rows
            .iter()
            .all(|choice| !choice.summary.contains("1 new")));
        let layout = app
            .deck_picker()
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(false));
        let section = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::Section)
            .expect("deck section");
        assert_eq!(section.text_lines.last().map(String::as_str), Some("1 due"));
    }

    #[test]
    fn a_deck_list_with_its_counts_fits_every_text_size() {
        for text_scale in TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let _runner = kobo_sdk::AppRunner::with_metrics(Flashcards::default(), metrics);
            install_fonts();
            let mut app = Flashcards {
                bundle: Some(fixture_bundle(true)),
                deck_pages: vec![vec![0, 1, 2]],
                japanese_font: Some(JAPANESE_FONT_HANDLE),
                view: View::Decks,
                ..Flashcards::default()
            };
            app.open_study();
            let screen = app.deck_picker();
            let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
            assert!(
                !diagnostics.has_errors(),
                "{text_scale:?}: {:?}",
                diagnostics.issues
            );
        }
    }

    /// The screens an owner meets before any deck exists, Review settings
    /// and the licences, measured at every text size on a Clara held either
    /// way with the faces the reader draws them in. Settings and the licences
    /// list may take more than one page there; everything is on one of them.
    #[test]
    fn first_use_loading_settings_and_licences_fit_every_text_size_held_either_way() {
        for text_scale in TextScale::STEPS {
            for orientation in [
                kobo_ui::Orientation::Portrait,
                kobo_ui::Orientation::Landscape,
            ] {
                let metrics = kobo_ui::DisplayMetrics {
                    text_scale,
                    ..CLARA_BW_METRICS
                }
                .oriented(orientation);
                let runner = kobo_sdk::AppRunner::with_metrics(Flashcards::default(), metrics);
                install_fonts();
                let context = runner.context();
                let at = format!("{text_scale:?} {orientation:?}");
                let assert_fits = |name: &str, screen: &Screen| {
                    let diagnostics =
                        screen.diagnostics(&metrics, &Chrome::measuring(screen.owns_back));
                    assert!(
                        !diagnostics.has_errors(),
                        "{name} at {at}: {:?}",
                        diagnostics.issues
                    );
                };
                let first_use = first_use_screen(&metrics, false);
                assert_fits("first use", &first_use);
                assert!(screen_text(&first_use, "kobo send deck.apkg"));
                assert_fits("opening", &loading_screen(&context, 0, None, false));
                assert_fits(
                    "reading the bundle",
                    &loading_screen(&context, 384 * 1024, Some(1024 * 1024), true),
                );
                assert_fits(
                    "a rejected collection",
                    &problem_screen(
                        ProblemKind::Corrupt,
                        "The staged collection is corrupt or unsupported.",
                        true,
                    ),
                );
                assert_fits("done", &done_screen("Japanese", 20, Some(3), false, None));
                if matches!(text_scale, TextScale::Default | TextScale::Largest) {
                    let mut app = Flashcards {
                        view: View::Notices,
                        notice_documents: build_notice_documents(&context),
                        ..Flashcards::default()
                    };
                    let pages = app.notice_index_pages(&context);
                    assert_eq!(
                        pages.iter().flatten().copied().collect::<Vec<_>>(),
                        (0..app.notice_documents.len()).collect::<Vec<_>>(),
                        "{at}"
                    );
                    for page in 0..pages.len() {
                        app.notice_index_page = page;
                        assert_fits("licences", &app.notice_index(&context));
                    }
                    app.view = View::NoticeDocument;
                    for document in 0..app.notice_documents.len() {
                        app.notice_document = Some(document);
                        assert_fits("a licence", &app.notice());
                    }
                }
                for detailed in [false, true] {
                    let pages = settings_pages(&context, detailed);
                    assert_eq!(
                        pages.iter().flatten().copied().collect::<Vec<_>>(),
                        (0..SETTINGS_PARTS).collect::<Vec<_>>(),
                        "{at}"
                    );
                    for (page, parts) in pages.iter().enumerate() {
                        let screen = settings_screen(detailed, parts, (page, pages.len()));
                        assert_fits("settings", &screen);
                    }
                }
            }
        }
    }

    #[test]
    fn rating_positions_are_stable_while_a_grade_is_saved() {
        let normal = review_screen(&review_model(true), "Answer", &[])
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let button_rect = |layout: &kobo_ui::Layout, label: &str| {
            layout
                .nodes
                .iter()
                .find(|node| {
                    matches!(node.kind, LayoutKind::Button(..))
                        && node.text_lines.iter().any(|line| line == label)
                })
                .map(|node| node.rect)
        };
        for selected in Grade::ALL {
            let mut saving = review_model(true);
            saving.saving = Some(selected);
            saving.status = review_status(Some(selected), 2, 18);
            let layout = review_screen(&saving, "Answer", &[])
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
            for grade in Grade::ALL {
                assert_eq!(
                    button_rect(&normal, grade.label()),
                    button_rect(&layout, grade.label()),
                    "{} moved while saving {}",
                    grade.label(),
                    selected.label()
                );
            }
        }
    }

    #[test]
    fn question_and_answer_keep_the_bar_and_the_count_in_one_place() {
        let question_screen = review_screen(&review_model(false), "Question", &[]);
        let answer_screen = review_screen(&review_model(true), "Answer", &[]);
        assert_eq!(question_screen.id, answer_screen.id);
        let question = question_screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let answer = answer_screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let rect = |layout: &kobo_ui::Layout, kind: LayoutKind| {
            layout
                .nodes
                .iter()
                .find(|node| node.kind == kind)
                .map(|node| node.rect)
                .expect("layout node")
        };
        assert_eq!(
            rect(&question, LayoutKind::TopBar),
            rect(&answer, LayoutKind::TopBar)
        );
        assert_eq!(
            rect(&question, LayoutKind::Secondary),
            rect(&answer, LayoutKind::Secondary)
        );
        let primary_count = |layout: &kobo_ui::Layout| {
            layout
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        LayoutKind::Button(_, _, kobo_ui::Emphasis::Primary)
                    )
                })
                .count()
        };
        assert_eq!(primary_count(&question), 1);
        assert_eq!(primary_count(&answer), 1);
    }

    #[test]
    fn long_cards_paginate_without_clipping_controls() {
        install_fonts();
        let text = "長い文章でも、カードの操作は画面から消えません。".repeat(180);
        for scale in [
            TextScale::Default,
            TextScale::ExtraLarge,
            TextScale::Largest,
        ] {
            let mut metrics = CLARA_BW_METRICS;
            metrics.text_scale = scale;
            let mut model = review_model(true);
            model.japanese_font = Some(JAPANESE_FONT_HANDLE);
            let pages = paginate_review_text(&model, &text, &[], metrics);
            assert!(pages.len() > 1);
            for (index, page) in pages.iter().enumerate() {
                model.page = index;
                model.pages = pages.len();
                let screen = review_screen(&model, &page.text, &page.spans);
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{scale:?} page {index}: {:?}",
                    diagnostics.issues
                );
                for grade in Grade::ALL {
                    assert!(screen
                        .layout_with(&metrics, &Chrome::measuring(true))
                        .rect_of_action(action_id(grade.action()))
                        .is_some());
                }
            }
        }
    }

    #[test]
    fn the_card_details_choice_is_saved_and_read_back_at_the_next_start() {
        use kobo_sdk::{Command, StoreRequest};

        let mut app = Flashcards::default();
        let mut context = Context::default();
        app.on_action(&mut context, action_id("details-detailed"));
        let saved = context
            .commands()
            .iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value }) if key == SETTINGS => {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("the choice was not saved");

        let mut restarted = Flashcards::default();
        let mut context = Context::default();
        restarted.on_load(
            &mut context,
            SETTINGS,
            StoreResult::Loaded {
                key: SETTINGS.to_owned(),
                value: Some(saved),
            },
        );
        assert!(restarted.show_details);
        assert!(!decode_settings(b"not settings"));
    }

    #[test]
    fn a_licence_document_does_not_repeat_its_title_under_the_bar() {
        let documents = build_notice_documents(&Context::default());
        let notice = documents
            .iter()
            .find(|document| document.title == "Flashcards device notice")
            .expect("the device notice is listed");
        let first = notice.pages[0][0].lines().next().unwrap_or_default();
        assert_ne!(first.trim(), "Flashcards device notice");
        assert_eq!(
            without_heading("Kept title\n\nBody", "Other"),
            "Kept title\n\nBody"
        );
    }

    #[test]
    fn supporting_screens_fit_without_dense_or_clipped_controls() {
        // Synchronize pagination and diagnostics on the same installed faces.
        // Other tests install the production fonts too, and racing that global
        // setup could paginate with the fallback face and measure with the real one.
        install_fonts();
        let context = Context::default();
        let notices = build_notice_documents(&context);
        assert_eq!(notices.len(), DEVICE_DISTRIBUTION_DOCUMENTS.len());
        assert!(
            notices
                .iter()
                .map(|document| document.pages.len())
                .sum::<usize>()
                > DEVICE_DISTRIBUTION_DOCUMENTS.len()
        );
        let notice_index = Flashcards {
            view: View::Notices,
            notice_documents: notices.clone(),
            ..Flashcards::default()
        }
        .notice_index(&context);
        let diagnostics = notice_index.diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
        assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
        for index in 0..notices.len() {
            let rect = notice_index
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
                .rect_of_action(action_id(&format!("notice-document-{index}")))
                .expect("notice row");
            assert!(rect.height >= CLARA_BW_METRICS.touch_target_minimum());
        }
        let screens = [
            loading_screen(&context, 0, None, false),
            loading_screen(&context, 100, Some(200), false),
            settings_screen(false, &[0, 1, 2], (0, 1)),
            problem_screen(
                ProblemKind::Corrupt,
                "The staged collection is corrupt or unsupported.",
                false,
            ),
            done_screen("Japanese", 20, Some(3), false, None),
        ];
        for screen in screens {
            let diagnostics =
                screen.diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(screen.owns_back));
            assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
        }
        for notice in notices {
            for paragraphs in notice.pages {
                let mut screen = ScreenBuilder::new("notice-test")
                    .top_bar(notice.title)
                    .owns_back(true);
                for paragraph in paragraphs {
                    screen = screen.text(paragraph);
                }
                let screen = screen
                    .bottom_action("done", "Licences")
                    .page_turns("previous", "next")
                    .page_position(1, 2)
                    .build();
                let diagnostics = screen.diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
                assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
            }
        }
    }

    #[test]
    fn answer_only_media_is_never_selected_before_reveal() {
        let mut card = Card {
            question_media_names: vec!["question.png".to_owned()],
            answer_media_names: vec!["answer.png".to_owned(), "question.png".to_owned()],
            media_names: vec!["answer.png".to_owned(), "question.png".to_owned()],
            attachments: vec![
                Attachment {
                    name: "answer.png".to_owned(),
                    rendered_name: None,
                    mime: "image/png".to_owned(),
                    kind: AttachmentKind::Image,
                },
                Attachment {
                    name: "question.png".to_owned(),
                    rendered_name: None,
                    mime: "image/png".to_owned(),
                    kind: AttachmentKind::Image,
                },
            ],
            ..fixture_card(1, 1)
        };
        assert_eq!(
            image_for_side(&card, false).map(|attachment| attachment.name.as_str()),
            Some("question.png")
        );
        assert_eq!(
            image_for_side(&card, true).map(|attachment| attachment.name.as_str()),
            Some("answer.png")
        );
        assert!(!repeated_picture(&card));
        card.answer_media_names.remove(0);
        assert!(repeated_picture(&card));
    }

    #[test]
    fn rejection_messages_never_expose_media_names_or_raw_html() {
        let message = bundle_rejection_message(&FormatError::MediaDigestMismatch(
            "private-name.svg".to_owned(),
        ));
        assert!(!message.contains("private-name"));
        assert!(!message.contains('<'));
        assert!(message.contains("Import the deck again"));
    }

    #[test]
    fn screenshot_goldens_match_every_required_state() {
        let (pictures, _, _) = japanese_pictures();
        let update = std::env::var_os("UPDATE_FLASHCARDS_GOLDENS").is_some();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("screenshots")
            .join("states");
        let capture = std::env::var_os("COBALT_FLASHCARDS_SCREENSHOT_DIR").map(PathBuf::from);
        if update {
            fs::create_dir_all(&source).expect("golden directory");
        }
        if let Some(directory) = &capture {
            fs::create_dir_all(directory).expect("capture directory");
        }
        for (name, screen, pressed, uses_picture) in capture_cases() {
            let empty = PictureCache::default();
            let png = render_png(
                &screen,
                if uses_picture { &pictures } else { &empty },
                pressed,
            );
            let golden = source.join(format!("{name}.png"));
            if update {
                fs::write(&golden, &png).expect("write golden");
            }
            let expected = fs::read(&golden)
                .unwrap_or_else(|error| panic!("read {}: {error}", golden.display()));
            if expected != png {
                // ARM and x86 can round an antialiased edge one shade apart.
                // Keep the limit independent of screen size and reject a
                // single pixel with a larger change.
                let reference = kobo_image::decode(&expected).expect("golden PNG");
                let actual = kobo_image::decode(&png).expect("rendered PNG");
                assert_eq!(reference.width(), actual.width(), "{name} width");
                assert_eq!(reference.height(), actual.height(), "{name} height");
                let mut changed = 0;
                for (i, (&a, &b)) in reference.grey().iter().zip(actual.grey()).enumerate() {
                    assert!(a.abs_diff(b) <= 1, "{name} pixel {i}: {a} became {b}");
                    changed += usize::from(a != b);
                }
                assert!(changed <= 16, "{name}: {changed} pixels changed");
            }
            if let Some(directory) = &capture {
                fs::write(directory.join(format!("{name}.png")), &png)
                    .expect("write external capture");
            }
        }
    }

    fn nested_decks(first: &str, second: &str) -> Flashcards {
        install_fonts();
        let mut manifest = fixture_bundle(true).manifest().clone();
        manifest.decks[0].name = first.into();
        manifest.decks[1].name = second.into();
        let bytes = encode(manifest, BTreeMap::new()).unwrap();
        let mut app = Flashcards {
            bundle: Some(decode(&bytes).unwrap()),
            view: View::Decks,
            ..Flashcards::default()
        };
        app.open_study();
        app
    }

    #[test]
    fn selecting_a_parent_preserves_individual_choices_across_levels() {
        let app = nested_decks("Arts::Paintings::Artists", "Arts::Paintings::Titles");
        let mut runner = kobo_sdk::AppRunner::new(app);
        let root = runner.app().deck_choices();
        assert_eq!(root.rows.len(), 1);
        assert_eq!(root.rows[0].title, "Arts");
        assert_eq!(root.rows[0].due, 2);
        assert_eq!(root.rows[0].summary, "2 cards · 2 due");
        runner.action(action_id("branch-0"));
        assert_eq!(runner.app().selected.len(), 2);
        assert_eq!(runner.app().selected_deck_name(), "Arts");
        runner.action(action_id("open-branch-0"));
        assert_eq!(runner.app().deck_choices().rows[0].title, "Paintings");
        runner.action(action_id("open-branch-0"));
        let children = runner.app().deck_choices();
        assert_eq!(children.rows[0].title, "Artists");
        assert_eq!(children.rows[1].title, "Titles");
        runner.action(action_id("deck-1"));
        runner.action(ActionId::BACK);
        runner.action(ActionId::BACK);
        let root = runner.app().deck_choices();
        assert!(!root.rows[0].checked);
        assert_eq!(root.selected, 1);
        assert_eq!(root.rows[0].summary, "1 of 2 selected");
        runner.action(action_id("start-review"));
        assert_eq!(runner.app().active_card_ids().len(), 1);
    }

    #[test]
    fn a_parent_with_its_own_cards_offers_each_group_once() {
        let app = nested_decks("Art", "Art::Titles");
        let mut runner = kobo_sdk::AppRunner::new(app);
        runner.action(action_id("open-branch-0"));
        let rows = runner.app().deck_choices().rows;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "In this deck");
        assert_eq!(rows[1].title, "Titles");
        assert!(rows.iter().all(|r| r.folder.is_none()));
        runner.action(action_id("deck-0"));
        assert_eq!(runner.app().deck_choices().selected, 1);
        runner.action(ActionId::BACK);
        runner.action(action_id("branch-0"));
        assert_eq!(runner.app().deck_choices().selected, 2);
        runner.action(action_id("branch-0"));
        assert_eq!(runner.app().deck_choices().selected, 0);
    }

    #[test]
    fn opening_a_deck_counts_local_due_cards_and_preserves_other_selections() {
        let app = nested_decks("Art::Titles", "Music");
        let mut runner = kobo_sdk::AppRunner::new(app);
        assert_eq!(runner.app().deck_choices().due, 2);
        runner.action(action_id("deck-all"));
        runner.action(action_id("open-branch-0"));
        let children = runner.app().deck_choices();
        assert_eq!(children.due, 1);
        assert_eq!(children.selected, 2);
        runner.action(action_id("deck-0"));
        assert_eq!(runner.app().selected_deck_name(), "Music");
    }

    #[test]
    fn caption_spacing_preserves_utf8_and_styles_without_rewriting_prose() {
        let text = "Dalí\n\nGalatea\n\n1952";
        let start = text.find("Galatea").unwrap();
        let style = kobo_flashcards_format::CardTextStyle {
            emphasis: true,
            ..Default::default()
        };
        let mut page = StyledPage {
            text: text.into(),
            spans: vec![CardTextSpan {
                start,
                end: start + 7,
                style,
            }],
        };
        compact_caption(&mut page);
        assert_eq!(page.text, "Dalí\nGalatea\n1952");
        let span = &page.spans[0];
        assert_eq!(&page.text[span.start..span.end], "Galatea");
        assert_eq!(span.style, style);
        let later = styled_page(&page.text, &page.spans, span.end, page.text.len());
        assert!(later.spans.is_empty());
        for text in ["First paragraph.\n\nSecond paragraph.", "A\nB\n\nC\n\nD"] {
            let mut page = StyledPage {
                text: text.into(),
                spans: vec![],
            };
            compact_caption(&mut page);
            assert_eq!(page.text, text);
        }
    }

    #[test]
    fn an_illustrated_answer_keeps_its_controls_and_short_caption_together() {
        install_fonts();
        for scale in TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            let mut model = review_model(true);
            model.picture = Some(TilePicture::new(PICTURE_HANDLE, 900, 319));
            model.question = Some(StyledPage {
                text: "Artist?".into(),
                spans: Vec::new(),
            });
            model.hero_scale = hero_scale(scale);
            let text = "Max Ernst\n(German)\n\"Europe After the Rain II\"\n(1940-42)\nMuseum Link";
            let pages = paginate_review_text(&model, text, &[], metrics);
            if scale == TextScale::Default {
                assert_eq!(pages.len(), 1);
            }
            model.pages = pages.len();
            for (index, page) in pages.iter().enumerate() {
                model.page = index;
                if index > 0 {
                    model.question = None;
                }
                let screen = review_screen(&model, &page.text, &page.spans);
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    !diagnostics.has_errors(),
                    "{scale:?} {:?}",
                    diagnostics.issues
                );
            }
        }
    }
}
