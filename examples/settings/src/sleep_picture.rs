//! The picture a reader shows while it sleeps, chosen from the pictures
//! already on it.
//!
//! The candidates are Cobalt's own drawn picture, the scenes the runtime draws
//! afresh at each sleep, the pictures the owner sent
//! from a computer for this (kept on Settings' own shelf), and the photos on
//! Frame's shelf, which the runtime lets Settings read and never write. A
//! choice is prepared here, once, for this panel: covered to its size and
//! reduced to its levels, then kept as one blob the runtime copies to the
//! panel at every sleep. Sleep has to be quick and certain, so Settings does the slow part once.
//! Dynamic scenes and shuffle are rendered by the runtime as needed.

use kobo_sdk::{
    action_id, ActionId, BannerLevel, ChosenPicture, Context, Glyph, LogoPlace, PictureHandle,
    Screen, ScreenBuilder, ShelfDownload, ShelfProgress, ShelfUpload, SleepMoment, SleepScene,
    StoreError, StoreResult, Surface, Tile, TilePicture, TileShape, TileState,
};
use kobo_sdk::{NewsEdition, OfferedWallpaper};
use std::collections::{BTreeMap, BTreeSet};

/// The store key holding which picture was chosen: a blob name, [`COBALT`]
/// for the drawn one, or a scene's name. Kept so the tick is on the right tile
/// without reading the prepared picture back.
pub const CHOICE: &str = "sleep-picture-choice";
/// The blob the runtime reads at every sleep.
pub const PREPARED: &str = "sleep-picture";
/// Cobalt's own drawn picture, which needs no blob.
pub const COBALT: &str = "cobalt";

/// Whether `name` is a picture the runtime draws for itself at each sleep,
/// Cobalt's own or a scene: one with no blob to read, no fit and no logo to
/// place.
fn is_drawn(name: &str) -> bool {
    name == COBALT || SleepScene::from_name(name).is_some()
}
/// Pictures sent from a computer for this, on Settings' own shelf.
pub const OWN_PREFIX: &str = "picture-";
/// Frame's photos, as Settings' shelf shows them.
pub const FRAME_PREFIX: &str = "frame.";
/// The pictures Cobalt ships, as Settings' shelf shows them.
pub const SHIPPED_PREFIX: &str = "cobalt.";
/// The pictures Cobalt ships, in the order they are offered, with their
/// titles. A file the release does not have is not offered.
const SHIPPED: [(&str, &str); 5] = [
    ("cobalt.great-wave.jpg", "The Great Wave"),
    ("cobalt.dore-empyrean.jpg", "The Empyrean"),
    ("cobalt.durer-melencolia.jpg", "Melencolia I"),
    ("cobalt.apollo-11-liftoff.jpg", "Apollo 11"),
    ("cobalt.lange-migrant-mother.jpg", "Migrant Mother"),
];
/// The picture a reader shows until the owner chooses another, which the
/// runtime prepares for itself. The first of [`SHIPPED`].
pub const DEFAULT: &str = SHIPPED[0].0;
/// Frame's list of its photos, for their names.
const FRAME_MANIFEST: &str = "frame.manifest.v1";
/// The largest picture read, the same bound Frame keeps on its photos.
const MOST_BYTES: usize = 4 * 1024 * 1024;
/// Tiles a page holds: two rows of three, each tall enough to see the
/// picture it stands for. Under the fit and logo choices there is room for
/// one row at that size, and smaller tiles would hide what they show.
const PER_PAGE: usize = 6;
const MODE: &str = "desk-mode";
const TABS: [(&str, &str); 2] = [("wall-static", "Static"), ("wall-dynamic", "Dynamic")];
const MODES: [(&str, &str); 2] = [("wall-auto", "Auto"), ("wall-battery", "Battery saver")];
fn dynamic(name: &str) -> bool {
    SleepScene::from_name(name).is_some_and(SleepScene::dynamic)
}
const PER_PAGE_UNDER_CHOICES: usize = 3;
/// The store key holding whether the owner's picture fills the panel or
/// shows whole inside a border. Settings alone reads it, when it prepares.
pub const FIT: &str = "sleep-picture-fit";
/// The store key holding where the logo sits. The runtime reads it at every
/// sleep, so moving the logo needs no new picture.
pub const LOGO: &str = "sleep-picture-logo";
const FIT_CHOICES: [(&str, Fit, &str); 2] = [
    ("sleep-picture-fill", Fit::Fill, "Borderless"),
    ("sleep-picture-whole", Fit::Whole, "With border"),
];
const LOGO_CHOICES: [(&str, LogoPlace, &str); 2] = [
    ("sleep-picture-logo-top", LogoPlace::Top, "Logo at top"),
    (
        "sleep-picture-logo-bottom",
        LogoPlace::Bottom,
        "Logo at bottom",
    ),
];

/// How the owner's picture meets the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Fit {
    /// Covers the panel, cropping what overhangs.
    #[default]
    Fill,
    /// All of the picture inside a white border, the way Frame shows photos.
    Whole,
}

impl Fit {
    fn from_kept(kept: &[u8]) -> Self {
        if kept.trim_ascii() == b"whole" {
            Self::Whole
        } else {
            Self::Fill
        }
    }

    const fn kept(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Whole => "whole",
        }
    }

    /// How a picture meets the panel, with a border `mat` wide when it has
    /// one.
    const fn border(self, mat: u32) -> kobo_image::sleep::Border {
        match self {
            Self::Fill => kobo_image::sleep::Border::None,
            Self::Whole => kobo_image::sleep::Border::White(mat),
        }
    }
}

/// The page's two turns.
pub const PREVIOUS: &str = "sleep-picture-previous";
pub const NEXT: &str = "sleep-picture-next";
/// The first picture handle this page uses, clear of the rest of Settings.
const FIRST_HANDLE: u32 = 0x5100;

/// One picture the owner may choose.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Candidate {
    /// The blob it is read from, or [`COBALT`].
    name: String,
    label: String,
}

/// What a shelf read in flight is for. Only one runs at a time: a refusal
/// carries no name, so two in flight could not be told apart.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Reading {
    Manifest,
    Thumbnail(String),
    Choosing(String),
}

#[derive(Debug, Default)]
pub struct Picker {
    /// Everything on offer, once the shelf has answered.
    listed: Option<Vec<Candidate>>,
    /// Frame's names for its photos, by photo id.
    frame_names: BTreeMap<String, String>,
    /// The chosen picture's blob name, or [`COBALT`]. `None` until read.
    chosen: Option<String>,
    page: usize,
    dynamic: bool,
    battery_only: bool,
    edition: NewsEdition,
    editor: Option<NewsEdition>,
    /// What installed applications offer, once the runtime has looked.
    offers: Vec<OfferedWallpaper>,
    thumbnails: BTreeMap<String, TilePicture>,
    unreadable: BTreeSet<String>,
    reading: Option<(Reading, ShelfDownload)>,
    writing: Option<(String, ShelfUpload)>,
    yielding: Option<kobo_sdk::TaskId>,
    next_handle: u32,
    trouble: Option<&'static str>,
    fit: Fit,
    logo: LogoPlace,
    /// Whether the panel shows colour, from the device's identity. Until it
    /// is known pictures are prepared in grey, which every panel can show.
    pub colour: bool,
}

impl Picker {
    /// Asks for everything the page shows. Called each time it opens, so
    /// pictures sent since are there.
    ///
    /// The thumbnails are read again too. A computer can send a picture
    /// under a name already on the shelf, and a thumbnail kept from before
    /// showed the old picture while choosing it prepared the new one. Only
    /// the drawn ones are kept, since they are drawn here and nothing can
    /// replace them.
    pub fn open(&mut self, context: &mut Context) {
        self.page = 0;
        self.listed = None;
        self.yielding = None;
        self.trouble = None;
        self.thumbnails
            .retain(|name, _| is_drawn(name) && !dynamic(name));
        self.unreadable.clear();
        // The choices first: what is saved comes back in order, so the fit is
        // known before the first thumbnail is drawn for it. What applications
        // offer is looked up on the side and may come after the list.
        context.store().load(CHOICE);
        context.store().load(OfferedWallpaper::KEY);
        self.editor = None;
        context.store().load(MODE);
        context.store().load(NewsEdition::KEY);
        context.store().load(FIT);
        context.store().load(LOGO);
        context.shelf().list();
    }

    /// The line under the Battery page's row: the chosen picture's name.
    #[must_use]
    pub fn summary(&self) -> String {
        match self.chosen.as_deref() {
            None => SHIPPED[0].1.to_owned(),
            Some(COBALT) => "Cobalt".to_owned(),
            Some(name) if self.offer(name).is_some() => self
                .offer(name)
                .map_or_else(String::new, |offer| offer.title.clone()),
            Some(name) if SleepScene::from_name(name).is_some() => SleepScene::from_name(name)
                .map_or_else(String::new, |scene| scene.title().to_owned()),
            Some(name) if name.starts_with(SHIPPED_PREFIX) => SHIPPED
                .iter()
                .find(|(shipped, _)| *shipped == name)
                .map_or_else(|| "Cobalt".to_owned(), |(_, title)| (*title).to_owned()),
            Some(name) => self
                .listed
                .as_ref()
                .and_then(|listed| listed.iter().find(|candidate| candidate.name == name))
                .map_or_else(
                    || label_from_name(name, &self.frame_names),
                    |candidate| candidate.label.clone(),
                ),
        }
    }

    /// Takes the store's answer about the choice. True when it was this
    /// page's.
    pub fn on_load(&mut self, key: &str, result: &StoreResult) -> bool {
        let kept = match result {
            StoreResult::Loaded {
                value: Some(value), ..
            } => Some(value.as_slice()),
            _ => None,
        };
        if key == OfferedWallpaper::KEY {
            self.offers = kept.map(OfferedWallpaper::decode_all).unwrap_or_default();
            // The list may have been drawn before the applications answered.
            if let Some(listed) = &mut self.listed {
                let offers: Vec<_> = offered(&self.offers).collect();
                listed.retain(|candidate| OfferedWallpaper::app_of(&candidate.name).is_none());
                listed.splice(1..1, offers);
                self.turn_to_chosen();
            }
            return true;
        }
        if key == NewsEdition::KEY {
            self.edition = kept
                .and_then(|v| std::str::from_utf8(v).ok())
                .and_then(NewsEdition::parse)
                .unwrap_or_default();
            return true;
        }
        if key == MODE {
            self.battery_only = kept == Some(b"battery");
            return true;
        }
        if key == FIT {
            self.fit = kept.map_or(Fit::Fill, Fit::from_kept);
            return true;
        }
        if key == LOGO {
            self.logo = LogoPlace::from_kept(kept);
            return true;
        }
        if key != CHOICE {
            return false;
        }
        self.chosen = Some(match result {
            StoreResult::Loaded {
                value: Some(value), ..
            } => String::from_utf8_lossy(value).trim().to_owned(),
            _ => DEFAULT.to_owned(),
        });
        self.dynamic = self.chosen.as_deref().is_some_and(dynamic);
        self.turn_to_chosen();
        true
    }

    fn offer(&self, name: &str) -> Option<&OfferedWallpaper> {
        let app = OfferedWallpaper::app_of(name)?;
        self.offers.iter().find(|offer| offer.app == app)
    }

    /// Takes one shelf answer. True when it was this page's.
    pub fn on_shelf(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        if let StoreResult::Shelf(blobs) = result {
            self.take_list(context, blobs);
            return true;
        }
        if let Some((name, mut upload)) = self.writing.take() {
            match upload.advance(context, result) {
                ShelfProgress::Elsewhere => self.writing = Some((name, upload)),
                ShelfProgress::Moving { .. } => {
                    self.writing = Some((name, upload));
                    return true;
                }
                ShelfProgress::Done => {
                    context.store().save(CHOICE, name.clone());
                    let pages_changed = !self.offers_choices();
                    self.chosen = Some(name);
                    // Leaving Cobalt's picture puts the choices on the page
                    // and shortens it; the chosen tile is kept in view. A
                    // picture prepared again for a new fit moves nothing.
                    if pages_changed {
                        self.turn_to_chosen();
                    }
                    self.pump(context);
                    return true;
                }
                ShelfProgress::Failed(_) => {
                    self.trouble = Some("The picture could not be kept. The reader may be full.");
                    self.pump(context);
                    return true;
                }
            }
        }
        let Some((purpose, mut download)) = self.reading.take() else {
            return false;
        };
        match download.advance(context, result) {
            ShelfProgress::Elsewhere => {
                self.reading = Some((purpose, download));
                false
            }
            ShelfProgress::Moving { .. } => {
                self.reading = Some((purpose, download));
                true
            }
            ShelfProgress::Done => {
                let bytes = download.take();
                self.finish(context, purpose, &bytes);
                self.pump(context);
                true
            }
            ShelfProgress::Failed(error) => {
                self.failed(purpose, error);
                self.pump(context);
                true
            }
        }
    }

    pub fn close_edition(&mut self) -> bool {
        self.editor.take().is_some()
    }

    fn edit_edition(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(draft) = self.editor.as_mut() else {
            return false;
        };
        if action == action_id("edition-save") {
            self.edition = draft.clone();
            self.editor = None;
            context.store().save(NewsEdition::KEY, self.edition.kept());
            self.choose(context, "newspaper");
        } else if action == action_id("edition-coverage") {
            draft.prefer_coverage = !draft.prefer_coverage;
        } else if let Some((code, _)) = NewsEdition::COUNTRIES.into_iter().find(|(code, _)| {
            action == action_id(&format!("edition-{}", code.to_ascii_lowercase()))
        }) {
            draft.country = code;
        } else if let Some(section) = NewsEdition::SECTIONS
            .into_iter()
            .find(|key| action == action_id(&format!("edition-{key}")))
        {
            if draft.sections.contains(&section) {
                if draft.sections.len() > 1 {
                    draft.sections.retain(|&s| s != section);
                }
            } else if draft.sections.len() < 3 {
                draft.sections.push(section);
            }
        }
        true
    }

    fn edition_screen(draft: &NewsEdition) -> Screen {
        let countries = NewsEdition::COUNTRIES.map(|(code, label)| {
            (
                format!("edition-{}", code.to_ascii_lowercase()),
                label,
                draft.country == code,
            )
        });
        let topics = NewsEdition::SECTIONS.map(|key| {
            let mut label = key.to_owned();
            label[..1].make_ascii_uppercase();
            if let Some(order) = draft.sections.iter().position(|&s| s == key) {
                label = format!("{}  {label}", order + 1);
            }
            (
                format!("edition-{key}"),
                label,
                draft.sections.contains(&key),
            )
        });
        ScreenBuilder::new("settings-newspaper")
            .top_bar("The Cobalt Times")
            .owns_back(true)
            .section("English edition")
            .chips(countries)
            .section("Choose one to three sections in reading order")
            .chips(topics)
            .toggle("edition-coverage", "Prefer wider coverage", "Favour stories listed by more publishers.", draft.prefer_coverage)
            .secondary("Google News receives your country and sections. For personal, non-commercial use only.")
            .bottom_action("edition-save", "Use this edition")
            .build()
    }

    /// Answers a tap on this page. True when it was this page's.
    pub fn on_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.edit_edition(context, action) {
            return true;
        }
        if let Some(i) = TABS.iter().position(|(name, _)| action == action_id(name)) {
            if !self.busy() {
                self.dynamic = i == 1;
                self.page = 0;
                self.turn_to_chosen();
                self.pump(context);
            }
            return true;
        }
        if let Some(i) = MODES.iter().position(|(name, _)| action == action_id(name)) {
            self.battery_only = i == 1;
            context
                .store()
                .save(MODE, if self.battery_only { "battery" } else { "auto" });
            return true;
        }
        if action == action_id(PREVIOUS) {
            self.page = self.shown_page().saturating_sub(1);
            self.pump(context);
            return true;
        }
        if let Some(fit) = FIT_CHOICES
            .iter()
            .find(|(name, _, _)| action == action_id(name))
            .map(|(_, fit, _)| *fit)
        {
            if fit != self.fit && !self.busy() {
                self.fit = fit;
                context.store().save(FIT, fit.kept());
                // Every thumbnail but the drawn ones showed the other fit.
                self.thumbnails.retain(|name, _| is_drawn(name));
                // The kept picture was prepared the other way: prepare it
                // again from the original.
                if let Some(name) = self.chosen.clone().filter(|name| !is_drawn(name)) {
                    self.trouble = None;
                    self.reading = None;
                    self.read(context, Reading::Choosing(name.clone()), name, MOST_BYTES);
                }
            }
            return true;
        }
        if let Some(place) = LOGO_CHOICES
            .iter()
            .find(|(name, _, _)| action == action_id(name))
            .map(|(_, place, _)| *place)
        {
            if place != self.logo {
                self.logo = place;
                context.store().save(LOGO, place.kept());
            }
            return true;
        }
        if action == action_id(NEXT) {
            self.page = (self.page + 1).min(self.pages().saturating_sub(1));
            self.pump(context);
            return true;
        }
        let Some(candidate) = self
            .listed
            .iter()
            .flatten()
            .find(|candidate| action == action_id(&tile_action(&candidate.name)))
            .cloned()
        else {
            return false;
        };
        if candidate.name == "newspaper" && !self.busy() {
            self.editor = Some(self.edition.clone());
        } else {
            self.choose(context, &candidate.name);
        }
        true
    }

    /// Whether a choice is being prepared.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.writing.is_some() || matches!(&self.reading, Some((Reading::Choosing(_), _)))
    }

    fn loading(&self, listed: &[Candidate]) -> Option<(usize, usize)> {
        let page = listed
            .iter()
            .filter(|item| dynamic(&item.name) == self.dynamic)
            .skip(self.shown_page() * self.per_page())
            .take(self.per_page());
        let total = page.clone().count();
        let ready = page
            .filter(|item| {
                self.thumbnails.contains_key(&item.name) || self.unreadable.contains(&item.name)
            })
            .count();
        (ready < total
            && (self.yielding.is_some()
                || matches!(
                    self.reading,
                    Some((Reading::Thumbnail(_) | Reading::Manifest, _))
                )))
        .then_some((ready, total))
    }

    #[must_use]
    pub fn screen(&self) -> Screen {
        if let Some(draft) = &self.editor {
            return Self::edition_screen(draft);
        }
        let mut screen = ScreenBuilder::new("settings-sleep-picture")
            .top_bar("Sleep wallpaper")
            .owns_back(true);
        if let Some(trouble) = self.trouble {
            screen = screen.banner(BannerLevel::Error, trouble);
        }
        let Some(listed) = &self.listed else {
            return screen.loading_page("Finding wallpapers…", None).build();
        };
        if let Some(count) = self.loading(listed) {
            return screen
                .loading_page("Loading wallpapers…", Some(count))
                .build();
        }
        let preparing = self.preparing();
        let chosen = self.chosen.as_deref().unwrap_or(DEFAULT);
        screen = screen.segmented(usize::from(self.dynamic), TABS);
        if self.dynamic {
            let hint = match self.offer(chosen) {
                Some(offer) => format!("{} From {}.", offer.hint, offer.label),
                None => SleepScene::from_name(chosen)
                    .filter(|s| s.dynamic())
                    .map_or(
                        "Updates while asleep. Some scenes use Wi-Fi or your chosen city.",
                        SleepScene::hint,
                    )
                    .to_owned(),
            };
            screen = screen
                .secondary(hint)
                .segmented(usize::from(self.battery_only), MODES)
                .secondary(if self.battery_only {
                    "Fewer refreshes, even when plugged in."
                } else {
                    "Desk mode on power. Fewer refreshes on battery."
                });
        } else {
            screen = screen.secondary("One picture per sleep. Random includes your sent pictures.");
        }
        if self.offers_choices() {
            let fit = FIT_CHOICES
                .iter()
                .position(|(_, fit, _)| *fit == self.fit)
                .unwrap_or(usize::MAX);
            let logo = LOGO_CHOICES
                .iter()
                .position(|(_, place, _)| *place == self.logo)
                .unwrap_or(usize::MAX);
            screen = screen
                .segmented(fit, FIT_CHOICES.map(|(name, _, label)| (name, label)))
                .segmented(logo, LOGO_CHOICES.map(|(name, _, label)| (name, label)));
        }
        let tiles = listed
            .iter()
            .filter(|candidate| dynamic(&candidate.name) == self.dynamic)
            .skip(self.shown_page() * self.per_page())
            .take(self.per_page())
            .map(|candidate| {
                let picture = self.thumbnails.get(&candidate.name).copied();
                let state = if preparing == Some(candidate.name.as_str()) {
                    TileState::Busy
                } else if candidate.name == chosen {
                    TileState::Held
                } else if self.unreadable.contains(&candidate.name) {
                    TileState::Unavailable
                } else {
                    TileState::Normal
                };
                (
                    tile_action(&candidate.name),
                    candidate.label.clone(),
                    Glyph::Reader,
                    move |tile: Tile| {
                        let tile = tile.with_state(state);
                        match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        screen = screen.tile_grid(TileShape::Portrait, tiles);
        let pages = self.pages();
        if pages > 1 {
            screen = screen.page_turns(PREVIOUS, NEXT).page_position(
                u16::try_from(self.shown_page() + 1).unwrap_or(u16::MAX),
                u16::try_from(pages).unwrap_or(u16::MAX),
            );
        }
        if listed.len() == 2 && !self.dynamic {
            screen = screen.secondary(
                "Send pictures from a computer with the Cobalt app or kobo sleep-picture add, or put photos in Frame.",
            );
        }
        screen.build()
    }

    /// Whether the fit and logo choices are on the page: only for the
    /// owner's own picture, since a drawn one is drawn to the panel and has
    /// its logo where it belongs.
    fn offers_choices(&self) -> bool {
        !self.dynamic
            && self
                .chosen
                .as_deref()
                .is_some_and(|chosen| !is_drawn(chosen))
    }

    /// Keeps the chosen tile in view when the pages change length under it.
    fn turn_to_chosen(&mut self) {
        let at = self
            .listed
            .iter()
            .flatten()
            .filter(|candidate| dynamic(&candidate.name) == self.dynamic)
            .position(|candidate| Some(candidate.name.as_str()) == self.chosen.as_deref());
        if let Some(at) = at {
            self.page = at / self.per_page();
        }
    }

    fn per_page(&self) -> usize {
        if self.offers_choices() {
            PER_PAGE_UNDER_CHOICES
        } else {
            PER_PAGE
        }
    }

    /// The page being shown, kept inside the pages there are now: choosing
    /// a picture of the owner's own makes the pages shorter.
    fn shown_page(&self) -> usize {
        self.page.min(self.pages() - 1)
    }

    fn pages(&self) -> usize {
        self.listed.as_ref().map_or(1, |listed| {
            listed
                .iter()
                .filter(|c| dynamic(&c.name) == self.dynamic)
                .count()
                .div_ceil(self.per_page())
                .max(1)
        })
    }

    fn preparing(&self) -> Option<&str> {
        match (&self.reading, &self.writing) {
            (Some((Reading::Choosing(name), _)), _) | (_, Some((name, _))) => Some(name),
            _ => None,
        }
    }

    fn take_list(&mut self, context: &mut Context, blobs: &[(String, u32)]) {
        let mut listed = vec![Candidate {
            name: COBALT.to_owned(),
            label: "Cobalt".to_owned(),
        }];
        // Then what the owner's own applications add, before the scenes every
        // reader has: they installed these, and would look here for them.
        listed.extend(offered(&self.offers));
        // The scenes beside it: like it they are drawn and need nothing on
        // the shelf, so they are offered on every reader.
        listed.extend(SleepScene::ALL.map(|scene| Candidate {
            name: scene.name().to_owned(),
            label: scene.title().to_owned(),
        }));
        let has_manifest = blobs.iter().any(|(name, _)| name == FRAME_MANIFEST);
        // Cobalt's own pictures next, in their order, so the choice on a
        // reader with nothing else on it is still worth making.
        listed.extend(
            SHIPPED
                .iter()
                .filter(|(name, _)| blobs.iter().any(|(listed, _)| listed == name))
                .map(|(name, title)| Candidate {
                    name: (*name).to_owned(),
                    label: (*title).to_owned(),
                }),
        );
        let shipped = listed.len();
        for (name, _) in blobs {
            let own = name.starts_with(OWN_PREFIX) && is_picture(name);
            let frame = name.starts_with(FRAME_PREFIX) && ends_with(name, ".png");
            if own || frame {
                listed.push(Candidate {
                    name: name.clone(),
                    label: label_from_name(name, &self.frame_names),
                });
            }
        }
        // The owner's own pictures before Frame's photos.
        listed[shipped..].sort_by_key(|candidate| !candidate.name.starts_with(OWN_PREFIX));
        self.dynamic = self.chosen.as_deref().is_some_and(dynamic);
        self.listed = Some(listed);
        self.turn_to_chosen();
        if has_manifest && self.frame_names.is_empty() && self.reading.is_none() {
            self.read(
                context,
                Reading::Manifest,
                FRAME_MANIFEST.to_owned(),
                64 * 1024,
            );
        }
        self.pump(context);
    }

    // Yield between local decodes to let the runtime paint and handle Back.
    pub fn resume(&mut self, context: &mut Context, task: kobo_sdk::TaskId) -> bool {
        if self.yielding != Some(task) {
            return false;
        }
        self.yielding = None;
        self.advance(context, false);
        true
    }

    /// Starts the next thumbnail this page needs, when nothing else is
    /// reading or writing.
    fn pump(&mut self, context: &mut Context) {
        self.advance(context, true);
    }

    fn advance(&mut self, context: &mut Context, can_yield: bool) {
        if self.reading.is_some() || self.writing.is_some() {
            return;
        }
        let Some(listed) = &self.listed else {
            return;
        };
        let wanted = listed
            .iter()
            .filter(|candidate| dynamic(&candidate.name) == self.dynamic)
            .skip(self.shown_page() * self.per_page())
            .take(self.per_page())
            .map(|candidate| candidate.name.clone())
            .find(|name| !self.thumbnails.contains_key(name) && !self.unreadable.contains(name));
        match wanted {
            Some(name) if is_drawn(&name) => {
                if can_yield && self.dynamic {
                    self.yielding = context.spawn(kobo_sdk::Task::Sleep { seconds: 0 });
                    if self.yielding.is_some() {
                        return;
                    }
                }
                self.drawn_thumbnail(context, name);
            }
            Some(name) => self.read(context, Reading::Thumbnail(name.clone()), name, MOST_BYTES),
            None => {}
        }
    }

    fn read(&mut self, context: &mut Context, purpose: Reading, name: String, most: usize) {
        let mut download = ShelfDownload::new(name).at_most(most);
        download.start(context);
        self.reading = Some((purpose, download));
    }

    fn choose(&mut self, context: &mut Context, name: &str) {
        if self.busy() || self.chosen.as_deref() == Some(name) {
            return;
        }
        self.trouble = None;
        if is_drawn(name) {
            context.shelf().remove(PREPARED);
            context.store().save(CHOICE, name);
            self.chosen = Some(name.to_owned());
            self.dynamic = dynamic(name);
            self.turn_to_chosen();
            // The fit and logo choices leave the page with it, so a page
            // holds twice the tiles, and the ones that came into view need
            // their pictures.
            self.pump(context);
            return;
        }
        // A thumbnail on its way is dropped; it is read again afterwards.
        self.reading = None;
        self.read(
            context,
            Reading::Choosing(name.to_owned()),
            name.to_owned(),
            MOST_BYTES,
        );
    }

    fn finish(&mut self, context: &mut Context, purpose: Reading, bytes: &[u8]) {
        match purpose {
            Reading::Manifest => {
                self.frame_names = frame_names(bytes);
                if let Some(listed) = &mut self.listed {
                    for candidate in listed
                        .iter_mut()
                        .filter(|candidate| !is_drawn(&candidate.name))
                    {
                        candidate.label = label_from_name(&candidate.name, &self.frame_names);
                    }
                }
            }
            Reading::Thumbnail(name) => match thumbnail(bytes, context, self.fit) {
                Some(picture) => {
                    self.put_thumbnail(context, name, picture);
                }
                None => {
                    self.unreadable.insert(name);
                }
            },
            Reading::Choosing(name) => {
                let metrics = context.metrics();
                let prepared = prepare(
                    bytes,
                    (
                        u32::try_from(metrics.width).unwrap_or(0),
                        u32::try_from(metrics.height).unwrap_or(0),
                    ),
                    self.colour,
                    self.fit,
                    u32::try_from(metrics.screen_margin()).unwrap_or(0),
                );
                if let Some(picture) = prepared {
                    let mut upload = ShelfUpload::new(PREPARED, picture.encode());
                    upload.start(context);
                    self.writing = Some((name, upload));
                } else {
                    self.unreadable.insert(name);
                    self.trouble = Some("That picture could not be read.");
                }
            }
        }
    }

    fn failed(&mut self, purpose: Reading, error: StoreError) {
        match purpose {
            Reading::Manifest => {}
            Reading::Thumbnail(name) => {
                self.unreadable.insert(name);
            }
            Reading::Choosing(name) => {
                self.unreadable.insert(name);
                self.trouble = Some(if error == StoreError::Missing {
                    "That picture is no longer on the reader."
                } else {
                    "That picture could not be read."
                });
            }
        }
    }

    /// A drawn picture, small: the same picture the reader shows, drawn at
    /// the panel's size and then shrunk, so it looks like itself. A scene is
    /// drawn for the local calendar day, including near midnight.
    fn drawn_thumbnail(&mut self, context: &mut Context, name: String) {
        let metrics = context.metrics();
        // Bound the six thumbnails on a single-core reader.
        let width = metrics.width.clamp(100, 320);
        let height = width * metrics.height.max(1) / metrics.width.max(1);
        let mut surface = Surface::new(
            usize::try_from(width).unwrap_or(1),
            usize::try_from(height).unwrap_or(1),
        );
        let colour = context.panel_shows_colour();
        let moment = SleepMoment {
            unix: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|since| i64::try_from(since.as_secs()).ok())
                .unwrap_or(0),
            offset_minutes: kobo_sdk::clock::reader_offset_minutes(),
            time_format: kobo_sdk::clock::reader_time_format(),
        };
        match SleepScene::from_name(&name) {
            Some(scene) => {
                let mut data = kobo_sdk::DeskData::preview(scene);
                data.app = self.offer(&name).cloned();
                scene.draw_with(&mut surface, colour, moment, None, &data);
            }
            None => kobo_sdk::draw_sleeping(&mut surface, colour),
        }
        let width = u32::try_from(width).unwrap_or(1);
        let height = u32::try_from(height).unwrap_or(1);
        let small = match surface.chroma {
            Some(rgb) if colour => kobo_image::Picture::from_rgb(width, height, rgb),
            _ => kobo_image::Picture::from_grey(width, height, surface.pixels),
        }
        .ok()
        .and_then(|picture| {
            let (box_width, box_height) = thumbnail_box(context);
            picture.fit(box_width, box_height).ok()
        });
        match small {
            Some(picture) => {
                self.put_thumbnail(context, name, picture);
            }
            None => {
                self.unreadable.insert(name);
            }
        }
        self.pump(context);
    }

    fn put_thumbnail(&mut self, context: &mut Context, name: String, picture: kobo_image::Picture) {
        let (width, height) = (picture.width(), picture.height());
        let (grey, colour) = picture.into_planes();
        let handle = PictureHandle(FIRST_HANDLE + self.next_handle);
        self.next_handle = (self.next_handle + 1) % 0x100;
        if let Some(picture) = context.put_picture_shown(handle, width, height, grey, colour) {
            self.thumbnails.insert(name, picture);
        } else {
            self.unreadable.insert(name);
        }
    }
}

fn offered(offers: &[OfferedWallpaper]) -> impl Iterator<Item = Candidate> + '_ {
    offers.iter().map(|offer| Candidate {
        name: offer.name(),
        label: offer.title.clone(),
    })
}

/// The action a tile sends: its blob's name, made into an action name.
fn tile_action(name: &str) -> String {
    format!("sleep-picture:{name}")
}

/// Whether `name` ends in `ending` in any case, as a computer may have named it.
fn ends_with(name: &str, ending: &str) -> bool {
    name.len() >= ending.len()
        && name.as_bytes()[name.len() - ending.len()..].eq_ignore_ascii_case(ending.as_bytes())
}

fn is_picture(name: &str) -> bool {
    [".png", ".jpg", ".jpeg"]
        .iter()
        .any(|ending| ends_with(name, ending))
}

/// What a tile is called: Frame's name for a photo where Frame has one,
/// otherwise the file's name without its prefix and ending, with spaces
/// where the name had dashes.
fn label_from_name(name: &str, frame_names: &BTreeMap<String, String>) -> String {
    if let Some((_, title)) = SHIPPED.iter().find(|(shipped, _)| *shipped == name) {
        return (*title).to_owned();
    }
    let bare = name
        .strip_prefix(OWN_PREFIX)
        .or_else(|| name.strip_prefix(FRAME_PREFIX))
        .unwrap_or(name);
    let stem = bare.rsplit_once('.').map_or(bare, |(stem, _)| stem);
    if name.starts_with(FRAME_PREFIX) {
        if let Some(named) = frame_names.get(stem).filter(|named| !named.is_empty()) {
            let named = named
                .rsplit_once('.')
                .map_or(named.as_str(), |(stem, _)| stem);
            return named.to_owned();
        }
        return "Frame photo".to_owned();
    }
    let words = stem.replace(['-', '_'], " ");
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Frame's names for its photos, from its manifest: a header line, then
/// one line a photo of tab-separated id, digest, date, album and name.
fn frame_names(manifest: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(manifest)
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            Some(((*fields.first()?).to_owned(), (*fields.get(4)?).to_owned()))
        })
        .collect()
}

/// The box a thumbnail is fitted into: about a third of the panel each way,
/// which is what a tile of three across has room for.
fn thumbnail_box(context: &Context) -> (u32, u32) {
    let metrics = context.metrics();
    (
        u32::try_from(metrics.width / 3).unwrap_or(1).max(1),
        u32::try_from(metrics.height / 3).unwrap_or(1).max(1),
    )
}

/// A small copy of what the panel would show: the panel's shape, covered
/// or bordered as `fit` says, so the owner sees the crop or the border
/// before choosing rather than after the reader sleeps.
fn thumbnail(bytes: &[u8], context: &Context, fit: Fit) -> Option<kobo_image::Picture> {
    let (width, height) = thumbnail_box(context);
    let decoded = kobo_image::decode_for_panel(bytes, context.panel_shows_colour()).ok()?;
    // The border at the thumbnail's scale, so it keeps its share.
    let panel = u32::try_from(context.metrics().width).unwrap_or(1).max(1);
    let mat = u32::try_from(context.metrics().screen_margin()).unwrap_or(0) * width / panel;
    kobo_image::sleep::placed(&decoded, (width, height), fit.border(mat.max(1))).ok()
}

/// `bytes` prepared as the sleeping picture of a `width` by `height` panel,
/// the same way `kobo wallpaper choose` prepares one on a computer.
#[must_use]
pub fn prepare(
    bytes: &[u8],
    panel: (u32, u32),
    colour: bool,
    fit: Fit,
    mat: u32,
) -> Option<ChosenPicture> {
    let picture = kobo_image::sleep::prepare(bytes, panel, colour, fit.border(mat)).ok()?;
    Some(ChosenPicture {
        width: usize::try_from(picture.width()).ok()?,
        height: usize::try_from(picture.height()).ok()?,
        grey: picture.grey().to_vec(),
        colour: picture.colour().map(<[u8]>::to_vec),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, grey: u8) -> Vec<u8> {
        kobo_image::encode_png_grey(width, height, &vec![grey; (width * height) as usize]).unwrap()
    }

    #[test]
    fn wallpaper_thumbnails_follow_the_panel() {
        let png = kobo_image::encode_png_rgb(80, 80, &[34, 158, 222].repeat(80 * 80)).unwrap();
        for colour in [true, false] {
            let ctx = kobo_sdk::AppRunner::new(crate::Settings::default())
                .showing_colour(colour)
                .context();
            let picture = thumbnail(&png, &ctx, Fit::Fill).unwrap();
            assert_eq!(picture.colour().is_some(), colour);
            if let Some(rgb) = picture.colour() {
                assert_eq!(&rgb[..3], &[34, 158, 222]);
            }
        }
    }

    #[test]
    fn a_chosen_picture_is_prepared_at_the_panels_size_on_its_sixteen_greys() {
        let picture =
            prepare(&png(400, 300, 100), (1072, 1448), false, Fit::Fill, 47).expect("prepared");
        assert_eq!((picture.width, picture.height), (1072, 1448));
        assert!(picture.colour.is_none());
        assert!(picture.grey.iter().all(|grey| grey % 17 == 0));
    }

    #[test]
    fn a_whole_picture_keeps_a_white_border_round_it_and_fills_none_of_it() {
        let picture =
            prepare(&png(400, 300, 0), (1072, 1448), false, Fit::Whole, 47).expect("prepared");
        assert_eq!((picture.width, picture.height), (1072, 1448));
        let at = |x: usize, y: usize| picture.grey[y * 1072 + x];
        // The border at every edge, wider above and below a wide picture.
        assert_eq!(at(10, 724), u8::MAX);
        assert_eq!(at(1061, 724), u8::MAX);
        assert_eq!(at(536, 300), u8::MAX);
        // The picture in the middle.
        assert_eq!(at(536, 724), 0);
    }

    #[test]
    fn moving_the_logo_keeps_the_choice_and_changing_the_fit_prepares_the_picture_again() {
        let mut picker = Picker {
            chosen: Some("picture-tree.jpg".to_owned()),
            ..Picker::default()
        };
        let mut context = Context::default();
        picker.on_shelf(
            &mut context,
            &StoreResult::Shelf(vec![("picture-tree.jpg".to_owned(), 10)]),
        );
        picker.reading = None;
        let _ = context.take_commands();
        assert!(picker.on_action(&mut context, action_id("sleep-picture-logo-top")));
        let commands = context.take_commands();
        assert_eq!(saves(&commands), [(LOGO.to_owned(), "top".to_owned())]);
        assert!(!format!("{commands:?}").contains("ShelfRead"));
        assert!(picker.on_action(&mut context, action_id("sleep-picture-whole")));
        let commands = context.take_commands();
        assert_eq!(saves(&commands), [(FIT.to_owned(), "whole".to_owned())]);
        assert!(format!("{commands:?}").contains("ShelfRead"));
        assert!(picker.busy());
    }

    #[test]
    fn a_wallpaper_an_application_added_is_offered_first_and_chosen_by_its_application() {
        let offer = OfferedWallpaper {
            app: "verses".to_owned(),
            label: "Verses".to_owned(),
            title: "Poem of the day".to_owned(),
            hint: "A new poem each day.".to_owned(),
            page: kobo_sdk::AppPage {
                heading: "Hope".to_owned(),
                lines: vec!["Hope is the thing with feathers".to_owned()],
                ..kobo_sdk::AppPage::default()
            },
        };
        let answer = StoreResult::Loaded {
            key: OfferedWallpaper::KEY.to_owned(),
            value: Some(OfferedWallpaper::encode_all(&[offer])),
        };
        // The runtime looks through every application for these, so its
        // answer comes before the shelf's list or after it.
        for late in [false, true] {
            let mut picker = Picker {
                chosen: Some(COBALT.to_owned()),
                ..Picker::default()
            };
            let mut context = Context::default();
            if !late {
                assert!(picker.on_load(OfferedWallpaper::KEY, &answer));
            }
            picker.on_shelf(&mut context, &StoreResult::Shelf(Vec::new()));
            if late {
                assert!(picker.on_load(OfferedWallpaper::KEY, &answer));
            }
            let names: Vec<&str> = picker
                .listed
                .iter()
                .flatten()
                .map(|candidate| candidate.label.as_str())
                .collect();
            assert_eq!(names[..2], ["Cobalt", "Poem of the day"], "late: {late}");
            picker.dynamic = true;
            assert!(picker.on_action(&mut context, action_id(&tile_action("app.verses"))));
            assert!(saves(&context.take_commands())
                .contains(&(CHOICE.to_owned(), "app.verses".to_owned())));
            assert_eq!(picker.summary(), "Poem of the day");
        }
    }

    #[test]
    fn a_wallpaper_whose_application_was_removed_is_no_longer_offered() {
        let mut picker = Picker {
            chosen: Some("app.verses".to_owned()),
            ..Picker::default()
        };
        picker.on_load(
            OfferedWallpaper::KEY,
            &StoreResult::Loaded {
                key: OfferedWallpaper::KEY.to_owned(),
                value: Some(Vec::new()),
            },
        );
        picker.on_shelf(&mut Context::default(), &StoreResult::Shelf(Vec::new()));
        assert!(!picker
            .listed
            .iter()
            .flatten()
            .any(|candidate| candidate.name.starts_with("app.")));
        assert_eq!(picker.summary(), "From an app");
    }

    fn saves(commands: &[kobo_sdk::Command]) -> Vec<(String, String)> {
        commands
            .iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value }) => {
                    Some((key.clone(), String::from_utf8_lossy(value).into_owned()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_fit_and_logo_choices_show_only_for_the_owners_own_picture() {
        let mut picker = Picker::default();
        let mut context = Context::default();
        picker.on_load(
            CHOICE,
            &StoreResult::Loaded {
                key: CHOICE.to_owned(),
                value: Some(b"cobalt".to_vec()),
            },
        );
        picker.on_shelf(&mut context, &StoreResult::Shelf(Vec::new()));
        assert!(!format!("{:?}", picker.screen()).contains("With border"));
        picker.chosen = Some("picture-tree.jpg".to_owned());
        let drawn = format!("{:?}", picker.screen());
        assert!(drawn.contains("With border") && drawn.contains("Logo at top"));
    }

    #[test]
    fn a_reader_where_nothing_was_chosen_shows_the_great_wave_as_chosen() {
        let mut picker = Picker::default();
        assert_eq!(picker.summary(), "The Great Wave");
        picker.on_load(
            CHOICE,
            &StoreResult::Loaded {
                key: CHOICE.to_owned(),
                value: None,
            },
        );
        assert_eq!(picker.chosen.as_deref(), Some(DEFAULT));
        assert_eq!(DEFAULT, "cobalt.great-wave.jpg");
        assert_eq!(picker.summary(), "The Great Wave");
    }

    #[test]
    fn something_that_is_not_a_picture_is_not_prepared() {
        assert!(prepare(b"not a picture", (1072, 1448), false, Fit::Fill, 47).is_none());
    }

    #[test]
    fn tiles_are_named_by_frame_where_it_has_a_name_and_by_the_file_otherwise() {
        let names = frame_names(b"cobalt-frame-v1\nab12\tx\t2026\t\tHarbour at dusk.jpg\n");
        assert_eq!(label_from_name("frame.ab12.png", &names), "Harbour at dusk");
        assert_eq!(label_from_name("frame.cd34.png", &names), "Frame photo");
        // Frame's names never rename the pictures Cobalt ships.
        assert_eq!(
            label_from_name("cobalt.great-wave.jpg", &names),
            "The Great Wave"
        );
        assert_eq!(
            label_from_name("picture-kitchen-window.jpg", &names),
            "Kitchen window"
        );
    }

    #[test]
    fn cobalts_pictures_come_first_then_the_owners_then_frames() {
        let mut picker = Picker::default();
        let mut context = Context::default();
        picker.on_shelf(
            &mut context,
            &StoreResult::Shelf(vec![
                ("cobalt.durer-melencolia.jpg".to_owned(), 10),
                ("cobalt.great-wave.jpg".to_owned(), 10),
                ("cobalt.unknown.jpg".to_owned(), 10),
                ("frame.ab12.png".to_owned(), 10),
                ("frame.fit.v1".to_owned(), 10),
                ("picture-tree.jpg".to_owned(), 10),
                ("sleep-picture".to_owned(), 10),
            ]),
        );
        let names: Vec<&str> = picker
            .listed
            .iter()
            .flatten()
            .filter(|candidate| !dynamic(&candidate.name))
            .map(|candidate| candidate.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "cobalt",
                "random-static",
                "cobalt.great-wave.jpg",
                "cobalt.durer-melencolia.jpg",
                "picture-tree.jpg",
                "frame.ab12.png"
            ]
        );
    }

    #[test]
    fn choosing_cobalt_removes_the_prepared_picture_and_keeps_the_choice() {
        let mut picker = Picker {
            chosen: Some("picture-tree.jpg".to_owned()),
            ..Picker::default()
        };
        let mut context = Context::default();
        picker.on_shelf(&mut context, &StoreResult::Shelf(Vec::new()));
        let _ = context.take_commands();
        assert!(picker.on_action(&mut context, action_id(&tile_action(COBALT))));
        let commands = format!("{:?}", context.take_commands());
        assert!(commands.contains("ShelfRemove"), "{commands}");
        assert!(commands.contains("sleep-picture-choice"), "{commands}");
        assert_eq!(picker.summary(), "Cobalt");
    }

    #[test]
    fn the_paper_only_saves_an_edition_on_apply() {
        let mut picker = Picker::default();
        let mut context = Context::default();
        picker.on_shelf(&mut context, &StoreResult::Shelf(Vec::new()));
        let _ = context.take_commands();
        let tile = action_id(&tile_action("newspaper"));
        assert!(picker.on_action(&mut context, tile));
        assert!(picker.on_action(&mut context, action_id("edition-us")));
        assert!(picker.close_edition());
        assert!(context.take_commands().is_empty());
        assert!(picker.on_action(&mut context, tile));
        assert_eq!(picker.editor.as_ref().unwrap().country, "IN");
        for key in [
            "gb", "science", "world", "health", "top", "sports", "coverage", "save",
        ] {
            assert!(picker.on_action(&mut context, action_id(&format!("edition-{key}"))));
        }
        assert_eq!(picker.edition.kept(), "GB:science,world,sports:feed");
        assert!(picker.editor.is_none());
        assert_eq!(picker.chosen.as_deref(), Some("newspaper"));
        let commands = format!("{:?}", context.take_commands());
        assert!(commands.contains(NewsEdition::KEY));
        assert!(commands.contains(CHOICE));
    }

    #[test]
    fn choosing_a_scene_keeps_its_name_and_leaves_nothing_prepared() {
        let mut picker = Picker {
            chosen: Some("picture-tree.jpg".to_owned()),
            ..Picker::default()
        };
        let mut context = Context::default();
        picker.on_shelf(&mut context, &StoreResult::Shelf(Vec::new()));
        let _ = context.take_commands();
        let scene = SleepScene::MoonsNight;
        assert!(picker.on_action(&mut context, action_id(&tile_action(scene.name()))));
        let commands = format!("{:?}", context.take_commands());
        assert!(commands.contains("ShelfRemove"), "{commands}");
        assert!(commands.contains("sleep-picture-choice"), "{commands}");
        assert_eq!(picker.chosen.as_deref(), Some("moons-night"));
        assert_eq!(picker.summary(), "Moons, night");
        // Drawn to the panel like Cobalt's own, so no fit or logo to choose.
        assert!(!picker.offers_choices());
    }

    /// The names of the blobs the picker has asked the shelf to read.
    fn reads(context: &mut Context) -> Vec<String> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::ShelfRead { name, .. }) => {
                    Some(name)
                }
                _ => None,
            })
            .collect()
    }

    /// Answers every read the picker asks for with `bytes`, until it asks
    /// for nothing more, and gives back the names it read.
    fn answer_reads(picker: &mut Picker, context: &mut Context, bytes: &[u8]) -> Vec<String> {
        let mut read = Vec::new();
        while let Some(name) = reads(context).pop() {
            let size = u32::try_from(bytes.len()).unwrap();
            picker.on_shelf(
                context,
                &StoreResult::ShelfRead {
                    name: name.clone(),
                    offset: 0,
                    bytes: bytes.to_vec(),
                    size,
                },
            );
            read.push(name);
        }
        read
    }

    #[test]
    fn a_picture_replaced_under_the_same_name_is_drawn_again_when_the_page_opens_again() {
        let shelf = StoreResult::Shelf(vec![("picture-tree.png".to_owned(), 10)]);
        let mut picker = Picker {
            chosen: Some(COBALT.to_owned()),
            ..Picker::default()
        };
        let mut context = Context::default();
        picker.on_shelf(&mut context, &shelf);
        assert_eq!(
            answer_reads(&mut picker, &mut context, &png(40, 60, 0)),
            ["picture-tree.png"]
        );
        let before = picker.thumbnails.get("picture-tree.png").copied();
        assert!(before.is_some());
        // A computer sends a new picture under the same name while Settings
        // is open, and the owner comes back to the page to choose it. The
        // old thumbnail would show a picture that is no longer there.
        picker.open(&mut context);
        let _ = context.take_commands();
        picker.on_shelf(&mut context, &shelf);
        assert_eq!(
            answer_reads(&mut picker, &mut context, &png(40, 60, 255)),
            ["picture-tree.png"]
        );
        let after = picker.thumbnails.get("picture-tree.png").copied();
        assert!(after.is_some() && after != before);
    }

    #[test]
    fn choosing_cobalt_asks_for_the_tiles_its_longer_first_page_brings_into_view() {
        let mut picker = Picker {
            chosen: Some("picture-d.png".to_owned()),
            ..Picker::default()
        };
        let mut context = Context::default();
        picker.on_shelf(
            &mut context,
            &StoreResult::Shelf(
                ["a", "b", "c", "d", "e", "f"]
                    .map(|name| (format!("picture-{name}.png"), 10))
                    .to_vec(),
            ),
        );
        // Under the fit and logo choices a page holds three tiles, and the
        // two drawn pictures precede a, so d ends the second page.
        assert_eq!(
            answer_reads(&mut picker, &mut context, &png(40, 60, 0)),
            ["picture-b.png", "picture-c.png", "picture-d.png"]
        );
        // Without them a page holds six, Cobalt's is the first, and the
        // only a still needs its thumbnail.
        assert!(picker.on_action(&mut context, action_id(&tile_action(COBALT))));
        assert_eq!(
            answer_reads(&mut picker, &mut context, &png(40, 60, 0)),
            ["picture-a.png"]
        );
    }
}
