//! A private-shelf photo frame. Images are prepared and atomically published by `kobo frame`.

use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DenyReason, DeviceRequest, DeviceResult, Glyph,
    Heartbeat, KoboApp, LogLevel, PictureHandle, Screen, ScreenBuilder, ShelfDownload,
    ShelfProgress, StoreResult, TaskId, TaskOutcome, TilePicture,
};
use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use std::time::Duration;

const MANIFEST: &str = "manifest.v1";
const FIT_MANIFEST: &str = "fit.v1";
const DIGEST_MANIFEST: &str = "digests.v1";
const STATE: &str = "frame-state-v1";
const PHOTO: PictureHandle = PictureHandle(1);
const MAX_PHOTOS: usize = 500;
const MAX_MANIFEST: usize = 256 * 1024;
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Asks for the photograph again after it could not be opened.
const SHOW: &str = "show";
const NEXT: &str = "next";
const PREVIOUS: &str = "previous";
const MENU: &str = "menu";
const SETTINGS: &str = "settings";
const CHECK: &str = "check";
const MODE_FRAME: &str = "mode-frame";
const MODE_SLOW: &str = "mode-slow";
const INTERVALS: [&str; 7] = [
    "interval-0",
    "interval-1",
    "interval-2",
    "interval-3",
    "interval-4",
    "interval-5",
    "interval-6",
];
/// Shuffle on or off. It used to be two segments, "By date" and "Shuffle",
/// for what is one switch.
const ORDER_SHUFFLE: &str = "order-shuffle";
/// The choices each mode offers, in seconds, in the order the settings screen
/// shows them.
///
/// Frame mode started at five minutes, which is slow for somebody standing
/// at the frame flicking through an album with their eyes, so it now starts
/// at half a minute and goes up in small steps to five, keeping the longer
/// choices it always had after them. A change is one grey partial refresh
/// with the old photo left up until the new one is ready, and the runtime
/// cleans the panel with a full refresh about every eighth change, so even
/// the fastest choice flashes once every few minutes rather than every time.
const FRAME_SECONDS: [u32; 7] = [30, 60, 120, 180, 300, 900, 3600];
const FRAME_LABELS: [&str; 7] = [
    "30 sec", "1 min", "2 min", "3 min", "5 min", "15 min", "1 hour",
];
const SLOW_SECONDS: [u32; 3] = [3600, 6 * 3600, 24 * 3600];
const SLOW_LABELS: [&str; 3] = ["1 hour", "6 hours", "24 hours"];
/// What each mode starts at, before anything is chosen.
const FRAME_DEFAULT: u32 = 900;
const SLOW_DEFAULT: u32 = 6 * 3600;
/// How much longer than one photo each request to stay awake asks for, so a
/// renewal that arrives a little late still finds the hold in place.
const AWAKE_SLACK_SECS: u32 = 60;
const LOAD_WATCH_SECS: u32 = 20;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    Opening,
    #[default]
    Home,
    Settings,
}

/// How a photo that misses the panel size should be fitted, as chosen at
/// push time and carried beside the manifest.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FitChoice {
    #[default]
    Crop,
    Pad,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Photo {
    id: String,
    digest: String,
    taken: u64,
    album: String,
    name: String,
    fit: FitChoice,
}

/// A photo read, checked and fitted to the panel, waiting to be shown.
///
/// Frame reads the photo after the one on the panel while that one is up,
/// so the change, on time or by a tap, is one update from photo to photo
/// with nothing in between. Only this one is kept ahead: the photo on the
/// panel lives in the runtime, and two whole-panel pictures are the most
/// Frame holds on a reader with half a gigabyte and one core.
struct Prepared {
    thumbnail: Vec<u8>,
    id: String,
    /// The fit and the digest it was prepared under. A push that changes
    /// either makes this a different picture, and it is read again.
    fit: FitChoice,
    digest: Option<String>,
    width: u32,
    height: u32,
    grey: Vec<u8>,
    colour: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Settings {
    slow: bool,
    /// Seconds between photos, as saved. Read through [`Settings::interval`],
    /// which turns anything the mode does not offer into a choice it does.
    interval: u32,
    shuffled: bool,
    position: usize,
}

impl Settings {
    /// The seconds between photos, always one of the mode's choices.
    ///
    /// Nothing chosen is the mode's default. A saved interval the mode no
    /// longer offers becomes the nearest one it does, so an owner whose frame
    /// changed every ten minutes finds it changing every five rather than
    /// back at the default.
    fn interval(&self) -> u32 {
        let (choices, default) = if self.slow {
            (&SLOW_SECONDS[..], SLOW_DEFAULT)
        } else {
            (&FRAME_SECONDS[..], FRAME_DEFAULT)
        };
        if self.interval == 0 {
            return default;
        }
        choices
            .iter()
            .copied()
            .min_by_key(|choice| choice.abs_diff(self.interval))
            .unwrap_or(default)
    }

    /// Saved in seconds as version 2. Version 1 saved minutes in Frame mode
    /// and hours in the slow slideshow, which half a minute does not fit.
    fn encode(&self) -> String {
        format!(
            "2\n{}\n{}\n{}\n{}",
            u8::from(self.slow),
            self.interval(),
            u8::from(self.shuffled),
            self.position
        )
    }
}

#[derive(Default)]
struct Startup {
    state_loaded: bool,
    manifest_loaded: bool,
    started: bool,
}

#[derive(Default)]
struct Frame {
    view: View,
    settings: Settings,
    photos: Vec<Photo>,
    picture: Option<TilePicture>,
    manifest_load: Option<ShelfDownload>,
    photo_load: Option<ShelfDownload>,
    photo_load_id: Option<String>,
    panel_width: u32,
    panel_height: u32,
    /// The white border round the photograph, in panel pixels.
    mat: u32,
    startup: Startup,
    unreadable: BTreeSet<String>,
    verified: BTreeSet<String>,
    /// A photo being checked against the digest sidecar, apart from the one on screen.
    verify_load: Option<ShelfDownload>,
    verify_id: Option<String>,
    /// Photos this session could not re-check. Opening one still uses the ordinary path.
    verify_paused: BTreeSet<String>,
    /// Photos whose bytes do not match the transfer record. Checked once and remembered,
    /// so the details panel can say so rather than calling them unchecked.
    mismatched: BTreeSet<String>,
    fit_load: Option<ShelfDownload>,
    digest_load: Option<ShelfDownload>,
    digests: BTreeMap<String, String>,
    /// The push-time fit of every photo, kept apart from the photos so that a
    /// manifest read again after a push can be given the fits it already had.
    fits: BTreeMap<String, FitChoice>,
    overlay: bool,
    /// Which photo [`Frame::picture`] is. After a change it is still the
    /// last one until the next is ready.
    shown_id: Option<String>,
    thumbnail: Vec<u8>,
    home_photo: Option<kobo_sdk::HomeDisplay>,
    linked_photo: Option<String>,
    /// The read of the photo after the one on the panel, and its result.
    ahead_load: Option<ShelfDownload>,
    ahead_id: Option<String>,
    ready: Option<Prepared>,
    clock: Option<Heartbeat>,
    load_watch: Option<Heartbeat>,
    notice: Option<String>,
    /// Why the reader would not stay awake for Frame mode, when it said no.
    awake_refused: Option<DenyReason>,
    /// Why the reader would not wake itself for the slow slideshow.
    wake_refused: Option<DenyReason>,
}

impl Frame {
    fn show(&self, context: &mut Context) {
        context.set_screen(self.screen(context));
    }

    fn screen(&self, context: &Context) -> Screen {
        match self.view {
            View::Opening => Self::opening_screen(false),
            View::Home => self.home(context),
            View::Settings => self.settings_screen(),
        }
    }

    /// What Frame shows until its first photo is on the panel.
    ///
    /// The same page while the shelf is read and while the first photo is,
    /// so opening Frame is one page and then the photo, not a second page
    /// naming the photo in between. Once the settings are read the bar gains
    /// its gear, which is the only part of the panel that changes.
    fn opening_screen(settings: bool) -> Screen {
        let screen = ScreenBuilder::new("frame-opening").top_bar("Frame");
        let screen = if settings {
            screen.top_bar_glyph(SETTINGS, "Settings", Glyph::Settings)
        } else {
            screen
        };
        screen.activity("Opening your photo shelf", None).build()
    }

    fn home(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("frame-home").top_bar("Frame");
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        if !self.startup.manifest_loaded {
            return screen.activity("Opening your photo shelf", None).build();
        }
        // Settings sit in the bar where they can be seen. They used to open
        // only from a tap in the middle of the photo, which nothing on the
        // screen ever mentioned.
        screen = screen.top_bar_glyph(SETTINGS, "Settings", Glyph::Settings);
        if self.photos.is_empty() {
            return Self::empty_home(context, &screen);
        }
        if let Some(picture) = self.picture {
            return self.frame_screen(picture);
        }
        // A shelf where nothing opens is said once, on the splash, with the
        // way to look again after a push. A banner over it and another under
        // it used to repeat the same sentence three times.
        if self.photos_all_unreadable() && !self.loading_selected() {
            return screen
                .splash(
                    Some(Glyph::App),
                    "No photograph can be opened",
                    format!(
                        "{} could not be read. Push the album again from your computer.",
                        count_of(self.unreadable.len(), "photo", "photos")
                    ),
                )
                .bottom_action(CHECK, "Check for photos")
                .build();
        }
        // No photo has been up yet and one is on its way, or waits for the
        // shelf to be free.
        if self
            .selected()
            .is_some_and(|photo| !self.unreadable.contains(&photo.id))
        {
            return Self::opening_screen(true);
        }
        let index = self.settings.position % self.photos.len().max(1) + 1;
        screen = screen
            .section_with_value("Photographs", format!("{index} of {}", self.photos.len()))
            .secondary("This photograph could not be opened.")
            .buttons([(SHOW, "Try again"), (NEXT, "Next photo")]);
        if !self.unreadable.is_empty() {
            screen = screen.banner(
                BannerLevel::Attention,
                format!(
                    "{} could not be read. Push {} again from your computer.",
                    count_of(self.unreadable.len(), "photo", "photos"),
                    if self.unreadable.len() == 1 {
                        "it"
                    } else {
                        "them"
                    }
                ),
            );
        }
        screen.build()
    }

    /// The first screen a new owner sees: what to run on the computer.
    ///
    /// Check for photos is pinned to the foot of the panel: under the command
    /// it was the first thing the largest text sizes pushed off, and new
    /// photos turn up on their own anyway. Where a notice over the screen
    /// leaves no room for the sentence under the heading, the sentence goes,
    /// because the notice and the command between them say what to do.
    fn empty_home(context: &Context, screen: &ScreenBuilder) -> Screen {
        let with = |mark: Option<Glyph>, sentence: &str| {
            screen
                .clone()
                .splash(mark, "Your frame is empty", sentence)
                .section("On your computer")
                .command("kobo frame push ~/Pictures/family")
                .bottom_action(CHECK, "Check for photos")
                .build()
        };
        let sentence =
            "Send a folder of photos from a computer. New photos appear here on their own.";
        // Then the mark above the heading, at the largest sizes held sideways.
        let shapes = [
            (Some(Glyph::App), sentence),
            (Some(Glyph::App), ""),
            (None, ""),
        ];
        let metrics = context.metrics();
        shapes
            .iter()
            .map(|(mark, sentence)| with(*mark, sentence))
            .find(|candidate| {
                !candidate
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| with(None, ""))
    }

    /// Every setting on one screen, each choice its own segment, so what is
    /// set can be read before anything is tapped.
    fn settings_screen(&self) -> Screen {
        let slow = self.settings.slow;
        let current = self.settings.interval();
        let (choices, labels) = if slow {
            (&SLOW_SECONDS[..], &SLOW_LABELS[..])
        } else {
            (&FRAME_SECONDS[..], &FRAME_LABELS[..])
        };
        let interval = choices
            .iter()
            .position(|choice| *choice == current)
            .unwrap_or(1);
        let mode_note = if slow {
            match self.wake_refused {
                Some(DenyReason::WithheldForBattery) => {
                    "The battery is low, so the reader will not wake to change the photo. Charge it to keep the slideshow going.".to_owned()
                }
                Some(_) => "This reader cannot wake itself for Frame yet. Use Frame mode to change photos while Frame is open.".to_owned(),
                None => "The reader sleeps between photos and wakes to change them.".to_owned(),
            }
        } else {
            match self.awake_refused {
                Some(DenyReason::WithheldForBattery) => {
                    "The battery is low, so the reader may go to sleep. Charge it to keep the frame on.".to_owned()
                }
                // The owner's Cancel on the runtime's question. Saying the
                // reader cannot stay awake blamed the reader for a choice the
                // owner had just made.
                Some(DenyReason::PolicyRejected) => {
                    "Auto-sleep stays on, as chosen when Frame asked. Open Frame again to choose again.".to_owned()
                }
                Some(_) => "This reader cannot stay awake for Frame yet. After an hour without a touch it goes back to the Kobo home screen, unless it is charging.".to_owned(),
                None => "The screen stays on while Frame is open.".to_owned(),
            }
        };
        ScreenBuilder::new("frame-settings")
            .top_bar("Settings")
            .section("Mode")
            .segmented(
                usize::from(slow),
                [(MODE_FRAME, "Frame mode"), (MODE_SLOW, "Slow slideshow")],
            )
            .secondary(mode_note)
            .section("Change the photo every")
            .segmented(interval, INTERVALS.into_iter().zip(labels.iter().copied()))
            .spacer(kobo_sdk::Space::Medium)
            .toggle(
                ORDER_SHUFFLE,
                "Shuffle",
                if self.settings.shuffled {
                    "Photos come in a random order."
                } else {
                    "Photos come in date order."
                },
                self.settings.shuffled,
            )
            .build()
            .with_own_back(true)
    }

    /// The photograph on the whole panel, inside a narrow white mat, the way
    /// a frame on a shelf shows one.
    ///
    /// It used to sit between a caption and a pair of buttons on a page with
    /// a bar across the top, which gave the photograph about three fifths of
    /// the panel and made the frame a list of one. The bar waits at the top
    /// edge until it is asked for and holds Settings, the sides change the
    /// photograph, and the middle shows what it is.
    fn frame_screen(&self, picture: TilePicture) -> Screen {
        let mut screen = ScreenBuilder::new("frame-home")
            .full_bleed_picture(picture, 500)
            .top_bar("Frame")
            .top_bar_glyph(SETTINGS, "Settings", Glyph::Settings)
            .page_turns(PREVIOUS, NEXT)
            .reading_menu(MENU);
        if self.overlay {
            if let Some(selected) = self.selected() {
                let index = self.settings.position % self.photos.len().max(1) + 1;
                let title = format!("Photo {index} of {}", self.photos.len());
                let mut facts = vec![("File", selected.name.clone())];
                // A photograph pushed on its own was once filed under an
                // album named after itself; saying the name twice says nothing.
                if !selected.album.is_empty() && selected.album != selected.name {
                    facts.push(("Album", selected.album.clone()));
                }
                facts.push(("Taken", format_taken(selected.taken)));
                facts.push((
                    "Transfer",
                    if self.verified.contains(&selected.id) {
                        "Verified against the manifest".to_owned()
                    } else if self.mismatched.contains(&selected.id) {
                        "Does not match the transfer record".to_owned()
                    } else {
                        "Not yet checked".to_owned()
                    },
                ));
                let notice = self.notice.clone();
                screen = screen.modal(title, |overlay| {
                    let overlay = overlay.facts(facts);
                    let overlay = match notice {
                        Some(notice) => overlay.secondary(notice),
                        None => overlay,
                    };
                    if self.shown_id.as_ref() == Some(&selected.id) && !self.thumbnail.is_empty() {
                        let chosen = self
                            .home_photo
                            .as_ref()
                            .is_some_and(|d| d.place() == photo_place(&selected.id));
                        overlay.buttons([
                            (SETTINGS, "Settings"),
                            (
                                "home-photo",
                                if chosen {
                                    "Clear preview"
                                } else {
                                    "Use on Home"
                                },
                            ),
                        ])
                    } else {
                        overlay.buttons([(SETTINGS, "Settings")])
                    }
                });
            }
        }
        // A reading screen has no clock and battery band, and only a screen
        // without one can hide its bar: both would otherwise sit on the mat.
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }

    fn selected(&self) -> Option<&Photo> {
        let choices = self.ordered_indices();
        choices
            .get(self.settings.position % choices.len().max(1))
            .and_then(|index| self.photos.get(*index))
    }

    fn ordered_indices(&self) -> Vec<usize> {
        let mut indices = (0..self.photos.len()).collect::<Vec<_>>();
        if self.settings.shuffled {
            indices.sort_by_key(|index| stable_hash(&self.photos[*index].id));
        }
        indices
    }

    fn loading_selected(&self) -> bool {
        let Some(id) = self.photo_load_id.as_deref() else {
            return false;
        };
        self.photo_load.is_some() && self.selected().is_some_and(|photo| photo.id == id)
    }

    fn photos_all_unreadable(&self) -> bool {
        !self.photos.is_empty() && self.unreadable.len() >= self.photos.len()
    }

    fn abandon_photo_load(&mut self, context: &mut Context) {
        self.photo_load = None;
        self.photo_load_id = None;
        self.stop_load_watch(context);
    }

    fn stop_load_watch(&mut self, context: &mut Context) {
        if let Some(watch) = &mut self.load_watch {
            watch.stop(context);
        }
        self.load_watch = None;
    }

    /// After an aborted sleep, Resume can arrive before the old timers report
    /// cancellation. Forget their IDs so those replies cannot stop the new
    /// timers. Switching back from another app leaves running timers alone.
    fn start_timers(&mut self, context: &mut Context, after_sleep: bool) {
        for timer in [&mut self.clock, &mut self.load_watch]
            .into_iter()
            .flatten()
        {
            if after_sleep {
                timer.stop(context);
            }
            timer.start(context);
        }
    }

    fn arm_load_watch(&mut self, context: &mut Context) {
        self.stop_load_watch(context);
        let mut watch = Heartbeat::every(LOAD_WATCH_SECS);
        watch.start(context);
        self.load_watch = Some(watch);
    }

    fn start_current(&mut self, context: &mut Context) {
        if self.photos.is_empty() {
            return;
        }
        let Some(id) = self.selected().map(|photo| photo.id.clone()) else {
            return;
        };
        // A photo already known not to open is stepped over to the next
        // one that might, as a change in the slideshow does, rather than
        // stopping on a page that says so.
        if self.unreadable.contains(&id) {
            if !self.photos_all_unreadable() {
                self.advance(context, true);
            }
            return;
        }
        if self.loading_selected() {
            return;
        }
        if let Some(ready) = self.take_ready(&id) {
            self.abandon_photo_load(context);
            if !self.show_prepared(context, ready) {
                self.skip_unreadable(
                    context,
                    &id,
                    "The photo exceeds Frame's picture budget.".to_owned(),
                );
            }
            self.pump_verify(context);
            return;
        }
        // The read ahead is for this photo: it becomes the photo load. Any
        // other read ahead is left to finish, as a check is below.
        if self.ahead_load.is_some() {
            if self.ahead_id.as_deref() == Some(id.as_str()) {
                self.abandon_photo_load(context);
                self.photo_load = self.ahead_load.take();
                self.photo_load_id = self.ahead_id.take();
                self.arm_load_watch(context);
            }
            return;
        }
        // A shelf read is answered by name, and a refusal carries no name at
        // all, so two reads in flight cannot be told apart: the answer meant
        // for one is taken by the other. Only ever run one. A background check
        // already reading this photo becomes the photo load; any other one is
        // left to finish first and the screen waits the few turns it takes.
        if self.verify_load.is_some() {
            if self.verify_id.as_deref() == Some(id.as_str()) {
                self.abandon_photo_load(context);
                self.photo_load = self.verify_load.take();
                self.photo_load_id = self.verify_id.take();
                self.arm_load_watch(context);
            }
            return;
        }
        self.abandon_photo_load(context);
        let mut load = ShelfDownload::new(format!("{id}.png")).at_most(MAX_FRAME_BYTES);
        load.start(context);
        self.photo_load = Some(load);
        self.photo_load_id = Some(id);
        self.arm_load_watch(context);
    }

    /// Starts the photo that stood back while a background check held the shelf.
    ///
    /// Only when the screen is still waiting for one: a photo already on the
    /// panel must not be read again every time a check finishes. The photo
    /// left up while the next is read counts as waiting, because it is not
    /// the one the frame has moved on to.
    fn start_deferred(&mut self, context: &mut Context) {
        let current = self.selected().map(|photo| photo.id.as_str());
        if self.picture.is_none() || self.shown_id.as_deref() != current {
            self.start_current(context);
        }
    }

    /// Moves to the next or the previous photo that can be shown, leaving the
    /// one on the panel up until it is ready.
    ///
    /// The change used to go through a page saying "Opening this
    /// photograph", which on a picture frame was a loading page between
    /// every two photos, and two whole-panel refreshes for each change where
    /// one will do. Photos already known to be unreadable are stepped over.
    fn advance(&mut self, context: &mut Context, forward: bool) {
        if self.photos.is_empty() {
            return;
        }
        let count = self.photos.len();
        for _ in 0..count {
            self.settings.position = if forward {
                self.settings.position.saturating_add(1) % count
            } else {
                self.settings.position.checked_sub(1).unwrap_or(count - 1)
            };
            if self
                .selected()
                .is_some_and(|photo| !self.unreadable.contains(&photo.id))
            {
                break;
            }
        }
        self.overlay = false;
        self.save(context);
        self.start_current(context);
    }

    /// Steps over a photo that cannot be shown, without a word on the panel.
    ///
    /// In the middle of a slideshow nobody is there to read an error, and a
    /// page saying so would replace the photo that was fine. The log says
    /// which photo and why, and the centre tap's details say it too. Only a
    /// shelf where nothing at all can be shown says so on the panel.
    fn skip_unreadable(&mut self, context: &mut Context, id: &str, error: String) {
        self.abandon_photo_load(context);
        self.unreadable.insert(id.to_owned());
        context.log(LogLevel::Warn, format!("{id} skipped: {error}"));
        self.notice = Some(error);
        if self.photos_all_unreadable() {
            self.notice = None;
            self.picture = None;
            self.view = View::Home;
            return;
        }
        self.advance(context, true);
        self.pump_verify(context);
    }

    fn apply_power_policy(&mut self, context: &mut Context) {
        if self.settings.slow {
            if let Some(clock) = &mut self.clock {
                clock.stop(context);
            }
            self.clock = None;
            context.device().allow_sleep();
            context
                .device()
                .schedule_wake(Duration::from_secs(u64::from(self.settings.interval())));
        } else {
            context.device().cancel_wake();
            self.stay_awake(context);
            if let Some(clock) = &mut self.clock {
                clock.stop(context);
            }
            let mut clock = Heartbeat::every(self.settings.interval());
            clock.start(context);
            self.clock = Some(clock);
        }
    }

    /// Asks the reader to stay awake until a little after the next photo, in
    /// Frame mode, where the reader is the frame and nobody touches it.
    ///
    /// Asked again with every photo, and whenever the reader comes back to
    /// Frame: from another app, where the hold did not count and may have run
    /// out, or from sleep the owner chose with the power button. The first
    /// ask after Frame opens is the owner's question; the rest are answered
    /// without one, and an owner who said no is not asked again until Frame
    /// is opened again.
    fn stay_awake(&self, context: &mut Context) {
        if self.settings.slow {
            return;
        }
        context.device().keep_awake(Duration::from_secs(u64::from(
            self.settings.interval() + AWAKE_SLACK_SECS,
        )));
    }

    fn save(&self, context: &mut Context) {
        context.store().save(STATE, self.settings.encode());
    }

    fn start_when_ready(&mut self, context: &mut Context) {
        if self.startup.state_loaded && self.startup.manifest_loaded && !self.startup.started {
            self.startup.started = true;
            self.settings.position %= self.photos.len().max(1);
            self.select_linked_photo();
            self.apply_power_policy(context);
            self.start_current(context);
            self.pump_verify(context);
            if self.view == View::Opening {
                self.view = View::Home;
            }
        }
    }

    /// Checks photos that already have a digest without waiting for each one to be opened.
    fn pump_verify(&mut self, context: &mut Context) {
        self.pump_ahead(context);
        if self.verify_load.is_some()
            || self.ahead_load.is_some()
            || self.digests.is_empty()
            || self.photos.is_empty()
        {
            return;
        }
        // The photo somebody is waiting for owns the shelf until it arrives.
        // Checking the rest of the album is work nobody asked for yet.
        if self.photo_load.is_some() {
            return;
        }
        let next = self.photos.iter().find(|photo| {
            self.digests.contains_key(&photo.id)
                && !self.verified.contains(&photo.id)
                && !self.unreadable.contains(&photo.id)
                && !self.mismatched.contains(&photo.id)
                && !self.verify_paused.contains(&photo.id)
        });
        let Some(id) = next.map(|photo| photo.id.clone()) else {
            return;
        };
        let mut load = ShelfDownload::new(format!("{id}.png")).at_most(MAX_FRAME_BYTES);
        load.start(context);
        self.verify_load = Some(load);
        self.verify_id = Some(id);
    }

    fn advance_verify(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.verify_load else {
            return false;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.verify_load.take().expect("active verification").take();
                let id = self.verify_id.take().expect("verification identity");
                if let Some(expected) = self.digests.get(&id) {
                    let digest = blake3::hash(&bytes).to_hex().to_string();
                    if &digest == expected {
                        self.verified.insert(id);
                    } else {
                        // Finding this early is the point of checking ahead, so
                        // say it. The photo stays in the album: the owner is
                        // told which one to re-push rather than losing it here.
                        self.mismatched.insert(id);
                        self.notice = Some(
                            "A photo does not match the transfer record. Re-push it from your computer."
                                .to_owned(),
                        );
                    }
                }
                self.start_deferred(context);
                self.pump_verify(context);
                true
            }
            ShelfProgress::Failed(_) => {
                if let Some(id) = self.verify_id.take() {
                    self.verify_paused.insert(id);
                }
                self.verify_load = None;
                self.start_deferred(context);
                self.pump_verify(context);
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }

    fn accept_picture(&mut self, context: &mut Context, id: &str, bytes: &[u8]) {
        self.stop_load_watch(context);
        match self.prepare(context, id, bytes) {
            Ok(prepared) => {
                if !self.show_prepared(context, prepared) {
                    self.skip_unreadable(
                        context,
                        id,
                        "The photo exceeds Frame's picture budget.".to_owned(),
                    );
                }
            }
            Err(error) => self.skip_unreadable(context, id, error),
        }
        self.pump_verify(context);
    }

    /// Checks a photo's bytes against its transfer record and fits it to the
    /// panel, or says why it cannot be shown.
    fn prepare(&mut self, context: &Context, id: &str, bytes: &[u8]) -> Result<Prepared, String> {
        let fit = self
            .photos
            .iter()
            .find(|photo| photo.id == id)
            .map_or(FitChoice::Crop, |photo| photo.fit);
        // The manifest digest identifies the source photo; the transfer
        // check runs against the pushed bytes recorded in the sidecar.
        let digest = self.digests.get(id).cloned();
        if let Some(expected_digest) = &digest {
            let actual = blake3::hash(bytes).to_hex().to_string();
            if &actual != expected_digest {
                self.mismatched.insert(id.to_owned());
                return Err("A photo does not match the transfer record and was skipped. Re-push it from your computer.".to_owned());
            }
            self.verified.insert(id.to_owned());
        }
        // In colour on a reader that shows it. A photograph is the one thing
        // on this panel that is worth every byte of colour it costs.
        let decoded = if context.panel_shows_colour() {
            kobo_image::decode_colour(bytes)
        } else {
            kobo_image::decode(bytes)
        };
        let side = kobo_sdk::HomeDisplay::SIDE;
        let thumbnail = decoded
            .as_ref()
            .ok()
            .and_then(|image| image.cover(side, side).ok())
            .map(kobo_image::Picture::into_grey)
            .unwrap_or_default();
        let picture = decoded
            .and_then(|picture| {
                matted(
                    &picture,
                    fit,
                    (self.panel_width, self.panel_height),
                    self.mat,
                )
            })
            .map_err(|_| "A photo could not be read and was skipped.".to_owned())?;
        let (width, height) = (picture.width(), picture.height());
        let (grey, colour) = picture.into_planes();
        Ok(Prepared {
            thumbnail,
            id: id.to_owned(),
            fit,
            digest,
            width,
            height,
            grey,
            colour,
        })
    }

    /// Puts a prepared photo on the panel. False when the runtime would not
    /// take it.
    fn show_prepared(&mut self, context: &mut Context, prepared: Prepared) -> bool {
        let Prepared {
            thumbnail,
            id,
            width,
            height,
            grey,
            colour,
            ..
        } = prepared;
        let Some(picture) = context.put_picture_shown(PHOTO, width, height, grey, colour) else {
            return false;
        };
        self.picture = Some(picture);
        self.unreadable.remove(&id);
        self.shown_id = Some(id);
        self.thumbnail = thumbnail;
        self.notice = None;
        true
    }

    /// The photo read ahead, when it is `id` and nothing pushed since has
    /// changed it.
    fn take_ready(&mut self, id: &str) -> Option<Prepared> {
        let ready = self.ready.take()?;
        let current = self.photos.iter().find(|photo| photo.id == id);
        let fresh = ready.id == id
            && current.is_some_and(|photo| photo.fit == ready.fit)
            && self.digests.get(id) == ready.digest.as_ref();
        if fresh {
            Some(ready)
        } else {
            self.ready = (ready.id != id).then_some(ready);
            None
        }
    }

    /// The photo after the selected one that is worth reading ahead.
    fn next_id(&self) -> Option<String> {
        let order = self.ordered_indices();
        let count = order.len();
        let position = self.settings.position % count.max(1);
        (1..count)
            .map(|step| &self.photos[order[(position + step) % count]].id)
            .find(|id| !self.unreadable.contains(*id))
            .cloned()
    }

    /// Reads the next photo while this one is up, when the shelf is free.
    ///
    /// Behind the photo somebody is waiting for and ahead of the background
    /// checks, which are work nobody has asked for yet.
    fn pump_ahead(&mut self, context: &mut Context) {
        if self.ahead_load.is_some()
            || self.photo_load.is_some()
            || self.verify_load.is_some()
            || self.picture.is_none()
            || !self.startup.started
        {
            return;
        }
        let Some(id) = self.next_id() else {
            return;
        };
        if self.shown_id.as_deref() == Some(id.as_str()) {
            return;
        }
        match &self.ready {
            Some(ready) if ready.id == id => return,
            // Ready for a photo that is no longer next: let it go before
            // decoding another, so two are never held at once.
            Some(_) => self.ready = None,
            None => {}
        }
        let mut load = ShelfDownload::new(format!("{id}.png")).at_most(MAX_FRAME_BYTES);
        load.start(context);
        self.ahead_load = Some(load);
        self.ahead_id = Some(id);
    }

    fn advance_ahead(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.ahead_load else {
            return false;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.ahead_load.take().expect("active read ahead").take();
                let id = self.ahead_id.take().expect("read ahead identity");
                match self.prepare(context, &id, &bytes) {
                    Ok(prepared) => self.ready = Some(prepared),
                    Err(error) => {
                        context.log(LogLevel::Warn, format!("{id} skipped: {error}"));
                        self.unreadable.insert(id);
                    }
                }
                self.start_deferred(context);
                self.pump_verify(context);
                true
            }
            ShelfProgress::Failed(_) => {
                if let Some(id) = self.ahead_id.take() {
                    context.log(
                        LogLevel::Warn,
                        format!("{id} skipped: it could not be read"),
                    );
                    self.unreadable.insert(id);
                }
                self.ahead_load = None;
                self.start_deferred(context);
                self.pump_verify(context);
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }

    /// Reads the shelf again: the manifest and both sidecars.
    ///
    /// Frame used to read its shelf once, when it opened, and a frame is the
    /// one app nobody closes, so a photo pushed on Monday was still not on
    /// the panel on Friday. This runs whenever the reader comes back to Frame
    /// and every time the photo changes on its own, which is when somebody
    /// would notice the new photos.
    fn reload_shelf(&mut self, context: &mut Context) {
        if !self.startup.manifest_loaded
            || self.manifest_load.is_some()
            || self.digest_load.is_some()
            || self.fit_load.is_some()
        {
            return;
        }
        self.start_shelf_reads(context);
    }

    fn start_shelf_reads(&mut self, context: &mut Context) {
        let mut manifest = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
        manifest.start(context);
        self.manifest_load = Some(manifest);
        let mut digests = ShelfDownload::new(DIGEST_MANIFEST).at_most(MAX_MANIFEST);
        digests.start(context);
        self.digest_load = Some(digests);
        let mut fits = ShelfDownload::new(FIT_MANIFEST).at_most(MAX_MANIFEST);
        fits.start(context);
        self.fit_load = Some(fits);
    }

    /// Takes a manifest read after Frame was already showing photos.
    ///
    /// The photo on the panel stays where it is when the push kept it, so a
    /// push never yanks the frame to a different picture; only a photo that
    /// left the shelf is replaced. Everything remembered about photos that are
    /// gone is forgotten with them.
    fn replace_photos(&mut self, context: &mut Context, mut photos: Vec<Photo>) {
        for photo in &mut photos {
            photo.fit = self.fits.get(&photo.id).copied().unwrap_or_default();
        }
        if photos == self.photos {
            return;
        }
        let selected = self.selected().map(|photo| photo.id.clone());
        self.photos = photos;
        let ids = self
            .photos
            .iter()
            .map(|photo| photo.id.clone())
            .collect::<BTreeSet<_>>();
        for set in [
            &mut self.unreadable,
            &mut self.verified,
            &mut self.verify_paused,
            &mut self.mismatched,
        ] {
            set.retain(|id| ids.contains(id));
        }
        let order = self.ordered_indices();
        let kept = selected
            .as_ref()
            .and_then(|id| order.iter().position(|index| &self.photos[*index].id == id));
        if let Some(position) = kept {
            self.settings.position = position;
        } else {
            // The photo that left stays up until the one taking its place is
            // ready, as on any other change.
            self.settings.position %= self.photos.len().max(1);
            self.overlay = false;
            if self
                .photo_load_id
                .as_ref()
                .is_some_and(|id| !ids.contains(id))
            {
                self.abandon_photo_load(context);
            }
            if self.verify_id.as_ref().is_some_and(|id| !ids.contains(id)) {
                self.verify_load = None;
                self.verify_id = None;
            }
        }
        if self.photos.is_empty() {
            self.picture = None;
            self.view = View::Home;
        }
        self.save(context);
        if self.startup.started {
            self.start_deferred(context);
            self.pump_verify(context);
        }
    }

    fn advance_manifest(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.manifest_load else {
            return false;
        };
        let reloading = self.startup.manifest_loaded;
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.manifest_load.take().expect("active manifest").take();
                match decode_manifest(&bytes) {
                    Ok(photos) if reloading => {
                        self.notice = None;
                        self.replace_photos(context, photos);
                    }
                    Ok(photos) => {
                        self.photos = photos;
                        for photo in &mut self.photos {
                            photo.fit = self.fits.get(&photo.id).copied().unwrap_or_default();
                        }
                        self.notice = None;
                    }
                    // A push that is still being written is read whole or not
                    // at all, so a damaged manifest found while photos are
                    // already showing is left alone rather than emptying the
                    // frame; the next look will find the finished one.
                    Err(_) if reloading => {}
                    Err(error) => {
                        self.photos.clear();
                        self.notice = Some(format!(
                            "Frame's photo list could not be read ({error}). Push the album again from your computer."
                        ));
                    }
                }
                self.startup.manifest_loaded = true;
                true
            }
            ShelfProgress::Failed(kobo_sdk::StoreError::Missing) => {
                self.manifest_load = None;
                if reloading {
                    self.replace_photos(context, Vec::new());
                }
                self.startup.manifest_loaded = true;
                true
            }
            ShelfProgress::Failed(_) => {
                self.manifest_load = None;
                if !reloading {
                    self.notice = Some("Frame's photo list could not be opened.".to_owned());
                }
                self.startup.manifest_loaded = true;
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }

    fn advance_fit_map(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.fit_load else {
            return false;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.fit_load.take().expect("active fit map").take();
                self.fits = decode_fit_map(&bytes).into_iter().collect();
                for photo in &mut self.photos {
                    photo.fit = self.fits.get(&photo.id).copied().unwrap_or_default();
                }
                true
            }
            ShelfProgress::Failed(_) => {
                self.fit_load = None;
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }

    fn advance_digest_map(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.digest_load else {
            return false;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.digest_load.take().expect("active digest map").take();
                let digests = decode_digest_map(&bytes);
                // A photo pushed again under the same name has to be checked
                // again: what was verified was the bytes it replaced.
                for (id, digest) in &self.digests {
                    if digests.get(id) != Some(digest) {
                        self.verified.remove(id);
                        self.mismatched.remove(id);
                        self.verify_paused.remove(id);
                    }
                }
                self.digests = digests;
                self.pump_verify(context);
                true
            }
            ShelfProgress::Failed(_) => {
                self.digest_load = None;
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }

    fn advance_photo(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let Some(load) = &mut self.photo_load else {
            return false;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self.photo_load.take().expect("active photo").take();
                let id = self.photo_load_id.take().expect("active photo identity");
                self.stop_load_watch(context);
                if self.selected().is_some_and(|photo| photo.id == id) {
                    self.accept_picture(context, &id, &bytes);
                } else {
                    self.start_current(context);
                }
                true
            }
            ShelfProgress::Failed(_) => {
                let id = self.photo_load_id.take().expect("active photo identity");
                self.photo_load = None;
                self.stop_load_watch(context);
                if self.selected().is_some_and(|photo| photo.id == id) {
                    self.skip_unreadable(
                        context,
                        &id,
                        "A photo is missing or damaged and was skipped.".to_owned(),
                    );
                } else {
                    self.start_current(context);
                }
                true
            }
            ShelfProgress::Moving { .. } => true,
            ShelfProgress::Elsewhere => false,
        }
    }
}

fn photo_place(id: &str) -> String {
    format!("photo-{:016x}", stable_hash(id))
}

impl Frame {
    fn select_linked_photo(&mut self) -> bool {
        let Some(place) = self.linked_photo.take() else {
            return false;
        };
        let Some(position) = self
            .ordered_indices()
            .iter()
            .position(|&i| photo_place(&self.photos[i].id) == place)
        else {
            return false;
        };
        self.settings.position = position;
        self.view = View::Home;
        self.overlay = false;
        true
    }

    fn toggle_preview(&mut self) {
        let Some(photo) = self.selected() else {
            return;
        };
        if !self.overlay || self.shown_id.as_ref() != Some(&photo.id) || self.thumbnail.is_empty() {
            return;
        }
        let place = photo_place(&photo.id);
        if self.home_photo.as_ref().is_some_and(|d| d.place() == place) {
            self.home_photo = None;
            self.notice = Some("Photo removed from Home.".into());
        } else {
            let mut display =
                kobo_sdk::HomeDisplay::new("Favourite photo", "View full screen", "").at(place);
            display.grey.clone_from(&self.thumbnail);
            self.home_photo = Some(display);
            self.notice = Some("Choose Frame under Add display on Home.".into());
        }
    }
}

impl KoboApp for Frame {
    fn on_open_place(&mut self, context: &mut Context, place: &str) {
        if place.starts_with("photo-") {
            self.linked_photo = Some(place.into());
            if self.startup.started && self.select_linked_photo() {
                self.start_current(context);
                self.show(context);
            }
        }
    }

    fn home_display(&self) -> Option<kobo_sdk::HomeDisplay> {
        if self.view == View::Opening {
            return None;
        }
        if let Some(selected) = &self.home_photo {
            if self
                .photos
                .iter()
                .any(|p| photo_place(&p.id) == selected.place())
            {
                return Some(selected.clone());
            }
        }
        Some(if self.photos.is_empty() {
            kobo_sdk::HomeDisplay::new("Photo frame", "Send photos from your computer", "")
        } else {
            kobo_sdk::HomeDisplay::new(
                "Choose a photo",
                "Tap its centre in Frame",
                "Then select Use on Home",
            )
        })
    }

    fn on_start(&mut self, context: &mut Context) {
        self.panel_width = u32::try_from(context.metrics().width).unwrap_or_default();
        self.panel_height = u32::try_from(context.metrics().height).unwrap_or_default();
        self.mat = u32::try_from(context.metrics().screen_margin()).unwrap_or_default();
        self.view = View::Opening;
        context.store().load(STATE);
        context.store().load(kobo_sdk::on_home::DISPLAY);
        self.start_shelf_reads(context);
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            if key == kobo_sdk::on_home::DISPLAY {
                self.home_photo = value
                    .as_deref()
                    .and_then(kobo_sdk::HomeDisplay::decode)
                    .filter(|d| !d.grey.is_empty() && d.place().starts_with("photo-"));
                return;
            }
            if key == STATE {
                self.settings = value
                    .as_deref()
                    .and_then(decode_settings)
                    .unwrap_or_default();
                self.startup.state_loaded = true;
            }
        }
        self.start_when_ready(context);
        self.show(context);
    }

    /// Every shelf answer goes to the read that asked for it, by name.
    ///
    /// A refusal carries no name of its own, so before the shelf was read
    /// more than once a missing sidecar could be taken by whichever read was
    /// asked first. Reading the manifest again while a photo is on its way is
    /// exactly that case, and the name the runtime answers for is the only
    /// thing that tells the two apart.
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let named = |load: &Option<ShelfDownload>| load.as_ref().is_some_and(|l| l.name() == name);
        let handled = if named(&self.manifest_load) {
            self.advance_manifest(context, &result)
        } else if named(&self.fit_load) {
            self.advance_fit_map(context, &result)
        } else if named(&self.digest_load) {
            self.advance_digest_map(context, &result)
        } else if named(&self.photo_load) {
            self.advance_photo(context, &result)
        } else if named(&self.verify_load) {
            self.advance_verify(context, &result)
        } else if named(&self.ahead_load) {
            self.advance_ahead(context, &result)
        } else {
            false
        };
        if handled {
            self.start_when_ready(context);
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            if self.overlay {
                self.overlay = false;
            } else if self.view == View::Settings {
                self.view = View::Home;
            } else {
                context.exit();
            }
        } else if action == action_id(SHOW) {
            if let Some(id) = self.selected().map(|photo| photo.id.clone()) {
                self.unreadable.remove(&id);
            }
            self.start_current(context);
        } else if action == action_id(NEXT) {
            self.advance(context, true);
        } else if action == action_id(PREVIOUS) {
            self.advance(context, false);
        } else if action == action_id(CHECK) {
            // After a push of the same files the list can come back unchanged,
            // so a shelf where nothing opened tries its photos again as well.
            if self.photos_all_unreadable() {
                self.unreadable.clear();
                self.start_current(context);
            }
            self.reload_shelf(context);
        } else if action == action_id(MENU) {
            self.overlay = self.picture.is_some();
        } else if action == action_id("home-photo") {
            self.toggle_preview();
        } else if action == action_id(SETTINGS) {
            self.overlay = false;
            self.view = View::Settings;
        } else if action == action_id(MODE_FRAME) || action == action_id(MODE_SLOW) {
            let slow = action == action_id(MODE_SLOW);
            if slow != self.settings.slow {
                self.settings.slow = slow;
                self.settings.interval = if slow { SLOW_DEFAULT } else { FRAME_DEFAULT };
                self.save(context);
                self.apply_power_policy(context);
            }
        } else if let Some(choice) = INTERVALS.iter().position(|name| action == action_id(name)) {
            let choices = if self.settings.slow {
                &SLOW_SECONDS[..]
            } else {
                &FRAME_SECONDS[..]
            };
            let Some(seconds) = choices.get(choice) else {
                self.show(context);
                return;
            };
            self.settings.interval = *seconds;
            self.save(context);
            self.apply_power_policy(context);
        } else if action == action_id(ORDER_SHUFFLE) {
            // A new order starts from its first photo, because the place in
            // the old order means nothing in the new one.
            self.settings.shuffled = !self.settings.shuffled;
            self.settings.position = 0;
            self.save(context);
            self.abandon_photo_load(context);
            self.start_current(context);
        }
        self.show(context);
    }

    /// A timer that comes back cancelled has not run out. The runtime cancels
    /// every one when the reader is about to sleep, and refuses new ones until
    /// it wakes. Taken for a photo that would not load, one cancelled timer
    /// stepped on to the next photo, whose own timer was refused, and so on
    /// through the album until Frame said that none of it could be read.
    /// Both timers start again in [`Self::start_timers`].
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let cancelled = matches!(outcome, TaskOutcome::Cancelled);
        if self
            .load_watch
            .as_mut()
            .is_some_and(|watch| watch.on_task(context, task, &outcome))
        {
            if cancelled {
                return;
            }
            if let Some(id) = self.photo_load_id.clone() {
                self.skip_unreadable(
                    context,
                    &id,
                    "This photograph is taking too long and was skipped.".to_owned(),
                );
            } else {
                self.stop_load_watch(context);
            }
            self.show(context);
            return;
        }
        if self
            .clock
            .as_mut()
            .is_some_and(|clock| clock.on_task(context, task, &outcome))
        {
            if cancelled {
                return;
            }
            if !self.settings.slow {
                self.advance(context, true);
                self.apply_power_policy(context);
                self.reload_shelf(context);
            }
            self.show(context);
        }
    }

    fn on_resume(&mut self, context: &mut Context) {
        if self.startup.started {
            self.stay_awake(context);
        }
        self.start_timers(context, true);
        self.reload_shelf(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.startup.started {
            self.stay_awake(context);
        }
        self.start_timers(context, false);
        self.reload_shelf(context);
        self.show(context);
    }

    fn on_scheduled_wake(&mut self, context: &mut Context) {
        if self.settings.slow {
            self.advance(context, true);
            self.apply_power_policy(context);
        }
        self.reload_shelf(context);
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        let refused = match result {
            DeviceResult::Denied(reason) => Some(reason),
            _ => None,
        };
        match request {
            DeviceRequest::KeepAwake { .. } => self.awake_refused = refused,
            DeviceRequest::ScheduleWake { .. } => self.wake_refused = refused,
            _ => return,
        }
        self.show(context);
    }
}

fn decode_manifest(bytes: &[u8]) -> Result<Vec<Photo>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "manifest is not UTF-8")?;
    let mut lines = text.lines();
    if lines.next() != Some("cobalt-frame-v1") {
        return Err("manifest version is unsupported".to_owned());
    }
    let mut photos = Vec::new();
    let mut ids = BTreeSet::new();
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [id, digest, taken, album, name] = fields.as_slice() else {
            return Err("manifest has a malformed entry".to_owned());
        };
        if !valid_id(id)
            || digest.len() != 64
            || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !ids.insert((*id).to_owned())
        {
            return Err("manifest has an invalid photo identity".to_owned());
        }
        let taken = taken.parse().map_err(|_| "manifest has an invalid date")?;
        photos.push(Photo {
            id: (*id).to_owned(),
            digest: (*digest).to_owned(),
            taken,
            album: (*album).to_owned(),
            name: (*name).to_owned(),
            fit: FitChoice::default(),
        });
    }
    if photos.len() > MAX_PHOTOS {
        return Err(format!("manifest exceeds the {MAX_PHOTOS}-photo limit"));
    }
    Ok(photos)
}

/// The push-time fit choices, one `id<TAB>fit` line per photo, written beside
/// the manifest by `kobo frame push`. Missing or partial maps are fine: a
/// photo without an entry crops, as it always has.
fn decode_fit_map(bytes: &[u8]) -> Vec<(String, FitChoice)> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (id, fit) = line.split_once('\t')?;
            valid_id(id).then(|| {
                (
                    id.to_owned(),
                    if fit == "pad" {
                        FitChoice::Pad
                    } else {
                        FitChoice::Crop
                    },
                )
            })
        })
        .collect()
}

fn decode_digest_map(bytes: &[u8]) -> BTreeMap<String, String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return BTreeMap::new();
    };
    text.lines()
        .filter_map(|line| {
            let (id, digest) = line.split_once('\t')?;
            (valid_id(id) && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| (id.to_owned(), digest.to_owned()))
        })
        .collect()
}

/// The photograph fitted inside a white border `mat` wide, on a picture the
/// size of the panel.
///
/// A cropped photograph fills what the border leaves; a padded one keeps all
/// of itself and the border widens on the short sides. Either way it is
/// centred, so the border is even where it is meant to be.
fn matted(
    picture: &kobo_image::Picture,
    fit: FitChoice,
    (width, height): (u32, u32),
    mat: u32,
) -> Result<kobo_image::Picture, kobo_image::ImageError> {
    // Full-size Libra Colour RGB exceeds the picture transfer limit.
    // Fit the canvas before resampling so the photo is scaled only once.
    let limit = (kobo_sdk::MAX_PICTURE_BYTES / 3) as u64;
    let (width, height, mat) =
        if picture.colour().is_some() && u64::from(width) * u64::from(height) > limit {
            let w = (limit * u64::from(width) / u64::from(height))
                .isqrt()
                .max(1);
            let h = (limit * u64::from(height) / u64::from(width))
                .isqrt()
                .max(1);
            (
                u32::try_from(w).unwrap_or(width),
                u32::try_from(h).unwrap_or(height),
                u32::try_from(u64::from(mat) * w / u64::from(width)).unwrap_or(mat),
            )
        } else {
            (width, height, mat)
        };
    let mat = mat.min(width / 4).min(height / 4);
    let (inner_width, inner_height) = (width - 2 * mat, height - 2 * mat);
    let inner = if fit == FitChoice::Pad {
        picture.fit_enlarging(inner_width, inner_height)?
    } else {
        picture.cover(inner_width, inner_height)?
    };
    let left = (width - inner.width()) / 2;
    let top = (height - inner.height()) / 2;
    let place = |source: &[u8], depth: usize| {
        let row = width as usize * depth;
        let mut canvas = vec![255_u8; row * height as usize];
        let line = inner.width() as usize * depth;
        for (y, source_row) in source.chunks_exact(line).enumerate() {
            let at = (top as usize + y) * row + left as usize * depth;
            canvas[at..at + line].copy_from_slice(source_row);
        }
        canvas
    };
    match inner.colour() {
        Some(rgb) => kobo_image::Picture::from_rgb(width, height, place(rgb, 3)),
        None => kobo_image::Picture::from_grey(width, height, place(inner.grey(), 1)),
    }
}

/// "1 photo", "3 photos".
fn count_of(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A photo's date in words, from its epoch seconds. Days-to-civil by
/// Howard Hinnant's algorithm, so no date library rides along.
fn format_taken(epoch: u64) -> String {
    let days = i64::try_from(epoch / 86_400).unwrap_or(i64::MAX);
    let zed = days + 719_468;
    let era = if zed >= 0 { zed } else { zed - 146_096 } / 146_097;
    let day_of_era = (zed - era * 146_097).max(0);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    let month_name = MONTHS[usize::try_from(month - 1).unwrap_or(0).min(11)];
    format!("{day} {month_name} {year}")
}

fn decode_settings(bytes: &[u8]) -> Option<Settings> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let version = lines.next()?;
    if version != "1" && version != "2" {
        return None;
    }
    let slow = lines.next()? == "1";
    let saved: u32 = lines.next()?.parse().ok()?;
    let interval = match (version, slow) {
        ("1", true) => saved.saturating_mul(3600),
        ("1", false) => saved.saturating_mul(60),
        _ => saved,
    };
    let shuffled = lines.next()? == "1";
    let position = lines.next()?.parse().ok()?;
    if lines.next().is_some() {
        return None;
    }
    Some(Settings {
        slow,
        interval,
        shuffled,
        position,
    })
}

fn valid_id(id: &str) -> bool {
    id.starts_with("photo-")
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn stable_hash(value: &str) -> u64 {
    value.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn main() -> ExitCode {
    kobo_sdk::run("frame", Frame::default()).map_or_else(
        |error| {
            eprintln!("frame: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, DeviceRequest};
    use kobo_ui::{Chrome, LayoutKind, CLARA_BW_METRICS};

    fn photo(id: &str, taken: u64) -> Photo {
        Photo {
            id: id.to_owned(),
            digest: "a".repeat(64),
            taken,
            album: "Family".into(),
            name: format!("{id}.png"),
            fit: FitChoice::default(),
        }
    }

    #[test]
    fn manifest_and_state_are_bounded_and_round_trip() {
        let manifest = format!(
            "cobalt-frame-v1\nphoto-0123456789abcdef\t{}\t12\tFamily\tone.png\n",
            "a".repeat(64)
        );
        assert_eq!(
            decode_manifest(manifest.as_bytes()).expect("manifest")[0].taken,
            12
        );
        assert!(decode_manifest(b"cobalt-frame-v1\n../bad\ta\t0\tx\ty\n").is_err());
        let settings = Settings {
            slow: true,
            interval: 24 * 3600,
            shuffled: true,
            position: 9,
        };
        assert_eq!(
            decode_settings(settings.encode().as_bytes()),
            Some(settings)
        );
    }

    #[test]
    fn navigation_is_durable_and_shuffle_is_stable() {
        let mut frame = Frame {
            photos: vec![
                photo("photo-aaaaaaaaaaaaaaaa", 1),
                photo("photo-bbbbbbbbbbbbbbbb", 2),
            ],
            ..Frame::default()
        };
        let before = frame.ordered_indices();
        frame.settings.shuffled = true;
        let shuffled = frame.ordered_indices();
        assert_eq!(shuffled, frame.ordered_indices());
        assert_ne!(before.len(), 0);
        let mut context = Context::default();
        frame.advance(&mut context, true);
        assert_eq!(frame.settings.position, 1);
        assert!(context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::Store(_))));
    }

    #[test]
    fn frame_mode_offers_half_a_minute_to_five_minutes_in_small_steps_then_the_longer_choices() {
        assert_eq!(FRAME_SECONDS, [30, 60, 120, 180, 300, 900, 3600]);
        assert_eq!(FRAME_LABELS.len(), FRAME_SECONDS.len());
        assert_eq!(INTERVALS.len(), FRAME_SECONDS.len());
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        runner.action(action_id(SETTINGS));
        let text = format!("{:?}", runner.app().settings_screen());
        for label in FRAME_LABELS {
            assert!(text.contains(label), "{label}");
        }
        runner.action(action_id(INTERVALS[1]));
        assert_eq!(runner.app().settings.interval(), 60);
        // The slow slideshow keeps its three choices in hours, and a tap
        // past them, which its screen cannot draw, changes nothing.
        runner.action(action_id(MODE_SLOW));
        runner.action(action_id(INTERVALS[6]));
        assert_eq!(runner.app().settings.interval(), SLOW_DEFAULT);
    }

    #[test]
    fn a_frame_saved_in_minutes_or_hours_reads_back_as_the_same_wait_in_seconds() {
        let minutes = decode_settings(b"1\n0\n5\n0\n3").expect("version 1, Frame mode");
        assert_eq!(minutes.interval(), 300);
        assert_eq!(minutes.position, 3);
        let hours = decode_settings(b"1\n1\n24\n1\n0").expect("version 1, slow");
        assert_eq!(hours.interval(), 24 * 3600);
        assert!(hours.shuffled);
        assert!(decode_settings(b"3\n0\n30\n0\n0").is_none());
    }

    #[test]
    fn a_saved_wait_frame_no_longer_offers_becomes_the_nearest_one_it_does() {
        let frame = |interval| Settings {
            interval,
            ..Settings::default()
        };
        assert_eq!(frame(0).interval(), FRAME_DEFAULT);
        assert_eq!(frame(10 * 60).interval(), 300);
        assert_eq!(frame(40 * 60).interval(), 3600);
        assert_eq!(frame(5).interval(), 30);
        assert_eq!(frame(u32::MAX).interval(), 3600);
        let slow = Settings {
            slow: true,
            interval: 2 * 3600,
            ..Settings::default()
        };
        assert_eq!(slow.interval(), 3600);
    }

    #[test]
    fn frame_mode_asks_to_stay_awake_a_minute_past_each_photo_and_again_on_coming_back() {
        let keep_awake = |commands: &[Command]| {
            commands.iter().find_map(|command| match command {
                Command::Device(DeviceRequest::KeepAwake { seconds }) => Some(*seconds),
                _ => None,
            })
        };
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        runner.action(action_id(SETTINGS));
        let commands = runner.action(action_id(INTERVALS[0]));
        assert_eq!(keep_awake(&commands), Some(30 + AWAKE_SLACK_SECS));
        // Back from another app, where the hold did not count, and back from
        // a sleep the owner chose: both ask again.
        assert_eq!(
            keep_awake(&runner.lifecycle(kobo_sdk::Lifecycle::Foreground)),
            Some(90)
        );
        assert_eq!(keep_awake(&runner.resume()), Some(90));
        // The slow slideshow sleeps between photos, so it never asks.
        runner.action(action_id(MODE_SLOW));
        assert_eq!(keep_awake(&runner.resume()), None);
        assert_eq!(
            keep_awake(&runner.lifecycle(kobo_sdk::Lifecycle::Foreground)),
            None
        );
    }

    /// A shelf of `ids` with the first photo read and on the panel.
    fn showing_first_of(ids: &[&str]) -> kobo_sdk::AppRunner<Frame> {
        let mut runner = opened_on(ids);
        runner.app_mut().panel_width = CLARA_BW_METRICS.width as u32;
        runner.app_mut().panel_height = CLARA_BW_METRICS.height as u32;
        runner.store_result(shelf_read(&format!("{}.png", ids[0]), &small_png()));
        assert_eq!(runner.app().shown_id.as_deref(), Some(ids[0]));
        runner
    }

    #[test]
    fn only_the_photo_chosen_in_details_can_appear_on_home() {
        let mut runner = showing_first_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        assert!(runner.app().home_display().unwrap().grey.is_empty());
        runner.action(action_id(MENU));
        runner.action(action_id("home-photo"));
        let pinned = runner.app().home_display().unwrap();
        assert_eq!(pinned.grey.len(), 320 * 320);
        runner.app_mut().settings.position = 1;
        assert_eq!(runner.app().home_display(), Some(pinned.clone()));
        runner
            .app_mut()
            .on_open_place(&mut Context::default(), pinned.place());
        assert_eq!(runner.app().settings.position, 0);
        runner.action(action_id(MENU));
        runner.action(action_id("home-photo"));
        assert!(runner.app().home_display().unwrap().grey.is_empty());
    }

    fn small_png() -> Vec<u8> {
        kobo_image::encode_png_grey(16, 16, &vec![200_u8; 16 * 16]).expect("png")
    }

    fn says_opening(runner: &kobo_sdk::AppRunner<Frame>) -> bool {
        let home = format!("{:?}", runner.app().home(&runner.context()));
        home.contains("Opening") || home.contains("could not")
    }

    #[test]
    fn the_next_photo_is_read_while_this_one_is_up_so_a_turn_goes_straight_to_it() {
        let mut runner = showing_first_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        assert_eq!(
            runner.app().ahead_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
        runner.store_result(shelf_read("photo-bbbbbbbbbbbbbbbb.png", &small_png()));
        assert!(runner
            .app()
            .ready
            .as_ref()
            .is_some_and(|ready| ready.id == "photo-bbbbbbbbbbbbbbbb"));
        assert_eq!(
            runner.app().shown_id.as_deref(),
            Some("photo-aaaaaaaaaaaaaaaa")
        );

        runner.action(action_id(NEXT));
        assert_eq!(
            runner.app().shown_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
        assert!(runner.app().photo_load.is_none(), "it was read already");
        assert!(!says_opening(&runner));
        // Back round to the first, which is read ahead in its turn.
        assert_eq!(
            runner.app().ahead_id.as_deref(),
            Some("photo-aaaaaaaaaaaaaaaa")
        );
    }

    #[test]
    fn a_turn_before_the_next_photo_is_read_keeps_this_one_up_until_it_is() {
        let mut runner = showing_first_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        let first = runner.app().picture;
        runner.action(action_id(NEXT));
        // The read ahead becomes the read the turn waits for.
        assert!(runner.app().loading_selected());
        assert!(runner.app().ahead_load.is_none());
        assert_eq!(runner.app().picture, first);
        assert!(!says_opening(&runner));
        runner.store_result(shelf_read("photo-bbbbbbbbbbbbbbbb.png", &small_png()));
        assert_eq!(
            runner.app().shown_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
    }

    #[test]
    fn a_photo_changed_on_time_goes_straight_to_the_one_read_ahead() {
        let mut runner = showing_first_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        runner.store_result(shelf_read("photo-bbbbbbbbbbbbbbbb.png", &small_png()));
        // The clock is the sleep task the settings change arms.
        runner.action(action_id(SETTINGS));
        let commands = runner.action(action_id(INTERVALS[0]));
        let tick = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: kobo_sdk::Task::Sleep { seconds: 30 },
                } => Some(*task),
                _ => None,
            })
            .expect("a thirty second clock");
        runner.action(ActionId::BACK);
        runner.task_outcome(tick, TaskOutcome::Completed(Vec::new()));
        assert_eq!(
            runner.app().shown_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
        assert!(!says_opening(&runner));
    }

    #[test]
    fn a_photo_that_cannot_be_read_is_stepped_over_without_a_word_on_the_panel() {
        let mut runner = showing_first_of(&[
            "photo-aaaaaaaaaaaaaaaa",
            "photo-bbbbbbbbbbbbbbbb",
            "photo-cccccccccccccccc",
        ]);
        let logged = runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(logged.iter().any(|command| matches!(
            command,
            Command::Log { level: LogLevel::Warn, message } if message.contains("photo-bbbbbbbbbbbbbbbb")
        )));
        assert!(runner.app().unreadable.contains("photo-bbbbbbbbbbbbbbbb"));
        assert_eq!(
            runner.app().ahead_id.as_deref(),
            Some("photo-cccccccccccccccc")
        );
        runner.store_result(shelf_read("photo-cccccccccccccccc.png", &small_png()));
        runner.action(action_id(NEXT));
        assert_eq!(
            runner.app().shown_id.as_deref(),
            Some("photo-cccccccccccccccc")
        );
        assert!(!says_opening(&runner));
        assert!(!format!("{:?}", runner.app().home(&runner.context())).contains("Banner"));
    }

    #[test]
    fn opening_frame_is_one_page_and_then_the_first_photo() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        assert!(runner.app().loading_selected());
        let home = format!("{:?}", runner.app().home(&runner.context()));
        assert!(home.contains("Opening your photo shelf"));
        assert!(!home.contains("Opening this photograph"));
        runner.app_mut().panel_width = CLARA_BW_METRICS.width as u32;
        runner.app_mut().panel_height = CLARA_BW_METRICS.height as u32;
        runner.store_result(shelf_read("photo-aaaaaaaaaaaaaaaa.png", &small_png()));
        assert!(runner.app().picture.is_some());
    }

    #[test]
    fn requested_capabilities_use_real_wake_apis() {
        let mut frame = Frame {
            settings: Settings {
                slow: true,
                interval: 6 * 3600,
                ..Settings::default()
            },
            ..Frame::default()
        };
        let mut context = Context::default();
        frame.apply_power_policy(&mut context);
        assert!(context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ScheduleWake { .. }))));
        frame.settings.slow = false;
        frame.apply_power_policy(&mut context);
        assert!(context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::KeepAwake { .. }))));
    }

    #[test]
    fn advancing_abandons_the_in_flight_load_and_starts_the_new_photo() {
        let mut frame = Frame {
            photos: vec![
                photo("photo-aaaaaaaaaaaaaaaa", 1),
                photo("photo-bbbbbbbbbbbbbbbb", 2),
            ],
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        };
        let mut context = Context::default();
        frame.start_current(&mut context);
        frame.advance(&mut context, true);
        assert_eq!(
            frame.photo_load_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
        assert!(!frame.advance_photo(
            &mut context,
            &StoreResult::ShelfRead {
                name: "photo-aaaaaaaaaaaaaaaa.png".into(),
                offset: 0,
                bytes: b"old photo".to_vec(),
                size: 9,
            }
        ));
        assert!(frame.picture.is_none());
        assert!(frame.unreadable.is_empty());
        assert_eq!(
            frame.photo_load_id.as_deref(),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
    }

    /// Only one shelf read at a time, so every answer has one owner.
    ///
    /// A shelf refusal carries no file name, so whichever read is asked first
    /// takes it. With a background check running beside the photo somebody is
    /// waiting for, a digest whose picture was lost in a half-finished push
    /// would mark an intact photo unreadable and skip past it.
    #[test]
    fn a_background_check_never_reads_the_shelf_beside_the_photo_on_screen() {
        let mut frame = Frame {
            photos: vec![
                photo("photo-aaaaaaaaaaaaaaaa", 1),
                photo("photo-bbbbbbbbbbbbbbbb", 2),
            ],
            digests: BTreeMap::from([
                ("photo-aaaaaaaaaaaaaaaa".to_owned(), "a".to_owned()),
                ("photo-bbbbbbbbbbbbbbbb".to_owned(), "b".to_owned()),
            ]),
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        };
        let mut context = Context::default();
        frame.start_current(&mut context);
        frame.pump_verify(&mut context);
        assert!(
            frame.verify_load.is_none(),
            "a check was started beside the photo the screen is waiting for"
        );
    }

    /// A check already reading this photo becomes the photo load.
    ///
    /// Both reads would name the same file, and the answers to two reads of
    /// one name cannot be told apart. The bytes on their way are the bytes the
    /// screen wants, so they are taken over rather than asked for twice.
    #[test]
    fn opening_a_photo_a_check_is_already_reading_takes_over_that_read() {
        let mut frame = Frame {
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            digests: BTreeMap::from([("photo-aaaaaaaaaaaaaaaa".to_owned(), "a".to_owned())]),
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        };
        let mut context = Context::default();
        frame.pump_verify(&mut context);
        assert_eq!(frame.verify_id.as_deref(), Some("photo-aaaaaaaaaaaaaaaa"));
        frame.start_current(&mut context);
        assert!(frame.verify_load.is_none(), "the check was left running");
        assert_eq!(
            frame.photo_load_id.as_deref(),
            Some("photo-aaaaaaaaaaaaaaaa")
        );
    }

    #[test]
    fn a_failed_load_leaves_home_without_the_opening_spinner() {
        let mut frame = Frame {
            startup: Startup {
                manifest_loaded: true,
                state_loaded: true,
                started: true,
            },
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        };
        let mut context = Context::default();
        frame.start_current(&mut context);
        assert!(frame.advance_photo(
            &mut context,
            &StoreResult::Denied(kobo_sdk::StoreError::Missing)
        ));
        assert!(frame.picture.is_none());
        assert!(frame.photos_all_unreadable());
        assert_eq!(frame.view, View::Home);
        let home = frame.home(&Context::default());
        let labels = home
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Splash { title, .. } => Some(title.as_str()),
                kobo_ui::Node::Activity { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!labels.contains(&"Opening this photograph"));
        assert!(labels.contains(&"No photograph can be opened"));
    }

    #[test]
    fn full_screen_photos_reach_both_colour_readers_in_rgb() {
        let red = [204, 51, 17];
        let png = kobo_image::encode_png_rgb(32, 24, &red.repeat(32 * 24)).unwrap();
        for (width, height) in [(1072, 1448), (1264, 1680), (1680, 1264)] {
            let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]).showing_colour(true);
            runner.app_mut().panel_width = width;
            runner.app_mut().panel_height = height;
            let commands = runner.store_result(shelf_read("photo-aaaaaaaaaaaaaaaa.png", &png));
            assert!(runner.app().picture.is_some());
            assert!(commands.iter().any(|command| matches!(command,
                Command::PutPicture { format: kobo_sdk::PictureFormat::Rgb, pixels, width: w, height: h, .. }
                if pixels.len() <= kobo_sdk::MAX_PICTURE_BYTES
                    && *w >= width * 98 / 100 && *h >= height * 98 / 100
                    && pixels.chunks_exact(3).any(|pixel| pixel == red)
            )));
        }
    }

    #[test]
    fn a_mismatched_panel_size_is_fitted_instead_of_skipped() {
        let mut frame = Frame {
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        };
        let mut context = Context::default();
        let png = kobo_image::encode_png_grey(32, 24, &vec![180_u8; 32 * 24]).expect("png");
        frame.digests.insert(
            "photo-aaaaaaaaaaaaaaaa".to_owned(),
            blake3::hash(&png).to_hex().to_string(),
        );
        frame.accept_picture(&mut context, "photo-aaaaaaaaaaaaaaaa", &png);
        assert!(frame.picture.is_some());
        assert!(frame.unreadable.is_empty());
        assert!(frame.notice.is_none());
        assert!(frame.verified.contains("photo-aaaaaaaaaaaaaaaa"));
    }

    #[test]
    fn digest_map_decodes_only_well_formed_entries() {
        let good = "a".repeat(64);
        let text = format!("photo-one\t{good}\n../bad\t{good}\nphoto-two\tshort\n");
        let map = decode_digest_map(text.as_bytes());
        assert_eq!(map, BTreeMap::from([("photo-one".to_owned(), good)]));
    }

    #[test]
    fn taken_dates_format_as_civil_dates() {
        assert_eq!(format_taken(0), "1 Jan 1970");
        assert_eq!(format_taken(1_767_225_600), "1 Jan 2026");
        assert_eq!(format_taken(1_758_009_600), "16 Sep 2025");
    }

    #[test]
    fn fit_map_decodes_what_the_cli_writes() {
        let map = decode_fit_map(b"photo-aaaaaaaaaaaaaaaa\tpad\nphoto-bbbbbbbbbbbbbbbb\tcrop\n");
        assert_eq!(
            map,
            vec![
                ("photo-aaaaaaaaaaaaaaaa".to_owned(), FitChoice::Pad),
                ("photo-bbbbbbbbbbbbbbbb".to_owned(), FitChoice::Crop),
            ]
        );
        assert!(decode_fit_map(b"../bad\tpad\n").is_empty());
        assert!(decode_fit_map(b"not utf8 enough").is_empty());
    }

    #[test]
    fn a_digest_mismatch_is_skipped_not_shown() {
        let mut frame = Frame {
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            panel_width: 16,
            panel_height: 16,
            ..Frame::default()
        };
        // The transfer sidecar records a digest real bytes cannot match.
        frame
            .digests
            .insert("photo-aaaaaaaaaaaaaaaa".to_owned(), "b".repeat(64));
        let mut context = Context::default();
        frame.accept_picture(&mut context, "photo-aaaaaaaaaaaaaaaa", b"not the photo");
        assert!(frame.picture.is_none());
        assert!(frame.unreadable.contains("photo-aaaaaaaaaaaaaaaa"));
        assert!(!frame.verified.contains("photo-aaaaaaaaaaaaaaaa"));
    }

    #[test]
    fn action_graph_reaches_every_view() {
        use kobo_sdk::AppRunner;
        let manifest = format!(
            "cobalt-frame-v1\nphoto-aaaaaaaaaaaaaaaa\t{}\t12\tFamily\tone.png\n",
            "a".repeat(64)
        );
        let mut runner = AppRunner::new(Frame::default());
        runner.start();
        assert_eq!(runner.app().view, View::Opening);
        runner.store_result(StoreResult::Loaded {
            key: STATE.into(),
            value: None,
        });
        runner.store_result(StoreResult::Loaded {
            key: kobo_sdk::on_home::DISPLAY.into(),
            value: None,
        });
        runner.store_result(StoreResult::ShelfRead {
            name: MANIFEST.into(),
            offset: 0,
            bytes: manifest.as_bytes().to_vec(),
            size: u32::try_from(manifest.len()).expect("manifest fits"),
        });
        assert_eq!(runner.app().view, View::Home);
        assert_eq!(runner.app().photos.len(), 1);
        assert!(runner.app().loading_selected());
        // No sidecars on this shelf: the pending fit.v1 and digests.v1 reads
        // each resolve as missing.
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.action(action_id(SETTINGS));
        assert_eq!(runner.app().view, View::Settings);
        runner.action(action_id(MODE_SLOW));
        assert!(runner.app().settings.slow);
        runner.action(action_id(INTERVALS[2]));
        assert_eq!(runner.app().settings.interval(), 24 * 3600);
        runner.action(action_id(ORDER_SHUFFLE));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
        // Answers arrive in the order they were asked for: the first photo
        // read, the three settings saves, then the read the new order asked
        // for, which finds nothing left waiting for it.
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        for _ in 0..3 {
            runner.store_result(StoreResult::Saved { key: STATE.into() });
        }
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(runner.app().photos_all_unreadable());
        assert_eq!(runner.app().view, View::Home);
        assert!(!runner.app().loading_selected());
        let png = kobo_image::encode_png_grey(16, 16, &vec![200_u8; 16 * 16]).expect("png");
        runner.app_mut().digests.insert(
            "photo-aaaaaaaaaaaaaaaa".to_owned(),
            blake3::hash(&png).to_hex().to_string(),
        );
        runner.app_mut().unreadable.clear();
        runner.app_mut().notice = None;
        runner.action(action_id(SHOW));
        runner.store_result(StoreResult::ShelfRead {
            name: "photo-aaaaaaaaaaaaaaaa.png".into(),
            offset: 0,
            bytes: png.clone(),
            size: u32::try_from(png.len()).expect("png fits"),
        });
        assert!(runner.app().picture.is_some());
        // The middle of the photograph says what it is, and Back puts that
        // away without leaving the frame.
        runner.action(action_id(MENU));
        assert!(runner.app().overlay);
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
        assert!(!runner.app().overlay);
    }

    fn manifest_of(ids: &[&str]) -> Vec<u8> {
        let mut text = "cobalt-frame-v1\n".to_owned();
        for (index, id) in ids.iter().enumerate() {
            text.push_str(&format!(
                "{id}\t{}\t{index}\tFamily\t{id}.png\n",
                "a".repeat(64)
            ));
        }
        text.into_bytes()
    }

    fn shelf_read(name: &str, bytes: &[u8]) -> StoreResult {
        StoreResult::ShelfRead {
            name: name.into(),
            offset: 0,
            bytes: bytes.to_vec(),
            size: u32::try_from(bytes.len()).expect("fits"),
        }
    }

    /// Opens a frame on a shelf holding `ids`, with no sidecars and every
    /// photo read refused, so the shelf reads are the only thing in flight.
    fn opened_on(ids: &[&str]) -> kobo_sdk::AppRunner<Frame> {
        let mut runner = kobo_sdk::AppRunner::new(Frame::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: STATE.into(),
            value: None,
        });
        runner.store_result(StoreResult::Loaded {
            key: kobo_sdk::on_home::DISPLAY.into(),
            value: None,
        });
        runner.store_result(shelf_read(MANIFEST, &manifest_of(ids)));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner
    }

    fn all_unreadable() -> Frame {
        Frame {
            startup: Startup {
                manifest_loaded: true,
                state_loaded: true,
                started: true,
            },
            photos: vec![
                photo("photo-aaaaaaaaaaaaaaaa", 1),
                photo("photo-bbbbbbbbbbbbbbbb", 2),
            ],
            unreadable: ["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            panel_width: CLARA_BW_METRICS.width as u32,
            panel_height: CLARA_BW_METRICS.height as u32,
            ..Frame::default()
        }
    }

    fn spawned(commands: &[Command]) -> Vec<TaskId> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .collect()
    }

    /// Puts the reader to sleep under Frame, as the runtime does: every timer
    /// that is running comes back cancelled, and so does every one asked for
    /// until the reader wakes. Gives how many that were asked for.
    fn sleep_under(runner: &mut kobo_sdk::AppRunner<Frame>, mut running: Vec<TaskId>) -> usize {
        let mut refused = spawned(&runner.suspend());
        let mut asked = refused.len();
        running.append(&mut refused);
        while let Some(task) = running.pop() {
            let more = spawned(&runner.task_outcome(task, TaskOutcome::Cancelled));
            asked += more.len();
            assert!(asked < 100, "a refused timer is asked for again for ever");
            running.extend(more);
        }
        asked
    }

    #[test]
    fn a_sleep_leaves_the_photo_and_the_album_as_they_were() {
        let ids = ["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"];
        let mut runner = showing_first_of(&ids);
        // The one after it is read ahead, so nothing is on its way.
        runner.store_result(shelf_read(&format!("{}.png", ids[1]), &small_png()));
        let clock = runner.app().clock.clone().expect("the slideshow runs");
        assert!(clock.is_running());
        let clock = (0..100)
            .map(TaskId)
            .find(|task| {
                clock
                    .clone()
                    .on_task(&mut Context::default(), *task, &TaskOutcome::Cancelled)
            })
            .expect("the slideshow's own timer");

        assert_eq!(sleep_under(&mut runner, vec![clock]), 0);
        assert_eq!(runner.app().settings.position, 0, "nobody turned the page");
        assert!(runner.app().unreadable.is_empty());

        let running = spawned(&runner.resume());
        assert_eq!(runner.app().shown_id.as_deref(), Some(ids[0]));
        assert!(
            !format!("{:?}", runner.app().home(&Context::default())).contains("could not be read")
        );
        assert_eq!(running.len(), 1, "the slideshow goes on");
        runner.task_outcome(running[0], TaskOutcome::Completed(Vec::new()));
        assert_eq!(runner.app().shown_id.as_deref(), Some(ids[1]));
    }

    #[test]
    fn a_cancelled_sleep_can_resume_before_the_old_timers_answer() {
        let ids = ["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"];
        let mut runner = opened_on(&ids);
        runner.app_mut().panel_width = CLARA_BW_METRICS.width as u32;
        runner.app_mut().panel_height = CLARA_BW_METRICS.height as u32;
        sleep_under(&mut runner, (0..100).map(TaskId).collect());
        let old = spawned(&runner.resume());
        assert_eq!(old.len(), 2);

        // A busy reader can abandon the next sleep before draining cancellations.
        runner.suspend();
        let fresh = spawned(&runner.resume());
        for task in old {
            runner.task_outcome(task, TaskOutcome::Cancelled);
        }
        assert_eq!(fresh.len(), 2, "both timers start again");
        assert!(runner
            .app()
            .load_watch
            .as_ref()
            .is_some_and(Heartbeat::is_running));
        assert!(runner
            .app()
            .clock
            .as_ref()
            .is_some_and(Heartbeat::is_running));
        assert!(spawned(&runner.lifecycle(kobo_sdk::Lifecycle::Foreground)).is_empty());
        assert!(runner.app().unreadable.is_empty());
    }

    #[test]
    fn a_photo_still_being_read_when_the_reader_sleeps_is_shown_all_the_same() {
        let id = "photo-aaaaaaaaaaaaaaaa";
        let mut runner = opened_on(&[id, "photo-bbbbbbbbbbbbbbbb"]);
        runner.app_mut().panel_width = CLARA_BW_METRICS.width as u32;
        runner.app_mut().panel_height = CLARA_BW_METRICS.height as u32;
        assert!(runner.app().loading_selected());
        let timers = (0..100).map(TaskId).collect();

        assert_eq!(sleep_under(&mut runner, timers), 0);
        assert!(runner.app().loading_selected(), "it is still on its way");
        assert!(runner.app().unreadable.is_empty());

        let running = spawned(&runner.resume());
        assert_eq!(
            running.len(),
            2,
            "the slideshow, and the watch on this photo"
        );
        runner.store_result(shelf_read(&format!("{id}.png"), &small_png()));
        assert_eq!(runner.app().shown_id.as_deref(), Some(id));
    }

    #[test]
    fn a_shelf_where_nothing_opens_says_so_once_and_offers_to_check_for_photos() {
        let home = all_unreadable().home(&Context::default());
        let banners = home
            .nodes
            .iter()
            .filter(|node| matches!(node, kobo_ui::Node::Banner { .. }))
            .count();
        assert_eq!(banners, 0);
        let text = format!("{home:?}");
        assert_eq!(text.matches("could not be read").count(), 1);
        assert!(text.contains("2 photos could not be read"));
        let metrics = CLARA_BW_METRICS;
        let layout = home.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(layout.layout.rect_of_action(action_id(CHECK)).is_some());
    }

    #[test]
    fn checking_for_photos_on_a_shelf_where_nothing_opened_tries_them_again() {
        let mut frame = all_unreadable();
        let mut context = Context::default();
        frame.on_action(&mut context, action_id(CHECK));
        assert!(frame.unreadable.is_empty());
        assert!(frame.photo_load.is_some(), "the photo was not read again");
        assert!(
            frame.manifest_load.is_some(),
            "the shelf was not read again"
        );
    }

    #[test]
    fn a_photo_pushed_while_frame_was_asleep_is_on_the_shelf_when_it_wakes() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        assert_eq!(runner.app().photos.len(), 1);
        runner.resume();
        assert!(
            runner.app().manifest_load.is_some(),
            "waking must read the shelf again"
        );
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.store_result(shelf_read(
            MANIFEST,
            &manifest_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]),
        ));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert_eq!(runner.app().photos.len(), 2);
    }

    #[test]
    fn coming_back_to_frame_and_a_scheduled_wake_both_look_at_the_shelf_again() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        assert!(runner.app().manifest_load.is_some());

        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.scheduled_wake();
        assert!(runner.app().manifest_load.is_some());
    }

    #[test]
    fn a_push_that_keeps_the_photo_on_screen_does_not_move_the_frame() {
        let mut runner = showing_first_of(&["photo-bbbbbbbbbbbbbbbb"]);
        let shown = runner.app().selected().map(|photo| photo.id.clone());
        runner.resume();
        // An earlier photo sorts in front of the one being shown.
        runner.store_result(shelf_read(
            MANIFEST,
            &manifest_of(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]),
        ));
        assert_eq!(
            runner.app().selected().map(|photo| photo.id.clone()),
            shown,
            "the photo on the panel must stay the photo on the panel"
        );
        assert_eq!(runner.app().settings.position, 1);
    }

    #[test]
    fn a_photo_removed_from_the_shelf_leaves_the_frame_and_its_marks_go_with_it() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        // The first photo is refused, which moves the frame on and saves the
        // new position before asking for the second, refused as well.
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        runner.store_result(StoreResult::Saved { key: STATE.into() });
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(runner.app().unreadable.contains("photo-aaaaaaaaaaaaaaaa"));
        runner.resume();
        runner.store_result(shelf_read(
            MANIFEST,
            &manifest_of(&["photo-bbbbbbbbbbbbbbbb"]),
        ));
        assert_eq!(runner.app().photos.len(), 1);
        assert!(!runner.app().unreadable.contains("photo-aaaaaaaaaaaaaaaa"));
        assert_eq!(
            runner.app().selected().map(|photo| photo.id.as_str()),
            Some("photo-bbbbbbbbbbbbbbbb")
        );
    }

    #[test]
    fn a_shelf_read_again_while_a_photo_loads_never_takes_the_photos_refusal() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        // The first photo's read is still in flight when the reader wakes.
        assert!(runner.app().photo_load.is_some());
        runner.resume();
        // The photo's refusal comes back first and must not empty the shelf.
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert_eq!(runner.app().photos.len(), 2);
        assert!(runner.app().manifest_load.is_some());
    }

    #[test]
    fn settings_are_reachable_from_the_bar_and_name_the_current_choice() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa"]);
        let home = runner.app().home(&runner.context());
        let layout = home.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        assert!(layout.rect_of_action(action_id(SETTINGS)).is_some());
        runner.action(action_id(SETTINGS));
        assert_eq!(runner.app().view, View::Settings);
        let screen = runner.app().settings_screen();
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        for name in [MODE_FRAME, MODE_SLOW, ORDER_SHUFFLE]
            .into_iter()
            .chain(INTERVALS)
        {
            assert!(layout.rect_of_action(action_id(name)).is_some(), "{name}");
        }
        assert!(screen
            .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
            .issues
            .is_empty());
        runner.action(action_id(INTERVALS[0]));
        assert_eq!(runner.app().settings.interval(), 30);
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
    }

    #[test]
    fn shuffle_is_one_switch_that_starts_the_new_order_from_its_first_photo() {
        let mut runner = opened_on(&["photo-aaaaaaaaaaaaaaaa", "photo-bbbbbbbbbbbbbbbb"]);
        runner.action(action_id(SETTINGS));
        runner.app_mut().settings.position = 1;
        runner.action(action_id(ORDER_SHUFFLE));
        assert!(runner.app().settings.shuffled);
        assert_eq!(runner.app().settings.position, 0);
        let screen = runner.app().settings_screen();
        assert!(
            screen
                .nodes
                .iter()
                .any(|node| matches!(node, kobo_ui::Node::Toggle { on: true, .. })),
            "the switch does not say shuffle is on"
        );
        runner.action(action_id(ORDER_SHUFFLE));
        assert!(!runner.app().settings.shuffled);
    }

    #[test]
    fn the_settings_fit_every_text_size_in_both_modes() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let runner = kobo_sdk::AppRunner::with_metrics(Frame::default(), metrics);
            let mut frame = Frame::default();
            for slow in [false, true] {
                frame.settings.slow = slow;
                frame.wake_refused = Some(DenyReason::WithheldForBattery);
                frame.awake_refused = Some(DenyReason::WithheldForBattery);
                let screen = frame.settings_screen();
                let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
                let diagnostics = screen.diagnostics(&metrics, &chrome);
                assert!(
                    !diagnostics.has_errors(),
                    "{text_scale:?} slow {slow}: {:?}",
                    diagnostics.issues
                );
            }
            drop(runner);
        }
    }

    /// The first screen a new owner sees, with and without a notice over
    /// it, at every text size on a Clara held either way.
    #[test]
    fn the_empty_frame_fits_every_text_size_held_either_way() {
        for text_scale in kobo_ui::TextScale::STEPS {
            for orientation in [
                kobo_ui::Orientation::Portrait,
                kobo_ui::Orientation::Landscape,
            ] {
                let metrics = kobo_ui::DisplayMetrics {
                    text_scale,
                    ..CLARA_BW_METRICS
                }
                .oriented(orientation);
                let runner = kobo_sdk::AppRunner::with_metrics(Frame::default(), metrics);
                let mut frame = Frame::default();
                frame.startup.manifest_loaded = true;
                for notice in [
                    None,
                    Some(
                        "Frame's photo list could not be read (the file is damaged). Push the \
                         album again from your computer.",
                    ),
                ] {
                    frame.notice = notice.map(str::to_owned);
                    let screen = frame.home(&runner.context());
                    let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        !diagnostics.has_errors(),
                        "{text_scale:?} {orientation:?} notice {notice:?}: {:?}",
                        diagnostics.issues
                    );
                    assert!(diagnostics
                        .layout
                        .rect_of_action(action_id(CHECK))
                        .is_some());
                }
                drop(runner);
            }
        }
    }

    #[test]
    fn an_empty_frame_names_only_the_push_and_can_look_again() {
        let mut runner = opened_on(&[]);
        let text = format!("{:?}", runner.app().home(&runner.context()));
        assert!(text.contains("kobo frame push"));
        assert!(!text.contains("kobo frame init"));
        assert!(!text.contains("kobo pair"));
        runner.action(action_id(CHECK));
        assert!(runner.app().manifest_load.is_some());
    }

    #[test]
    fn an_owner_who_left_auto_sleep_on_is_told_it_was_their_choice_not_the_readers() {
        let mut frame = Frame::default();
        let mut context = Context::default();
        frame.on_device_result(
            &mut context,
            DeviceRequest::KeepAwake { seconds: 960 },
            DeviceResult::Denied(DenyReason::PolicyRejected),
        );
        let text = format!("{:?}", frame.settings_screen());
        assert!(text.contains("Auto-sleep stays on"));
        assert!(!text.contains("cannot stay awake"));
    }

    #[test]
    fn a_reader_that_will_not_stay_awake_says_so_in_settings() {
        let mut frame = Frame::default();
        let mut context = Context::default();
        frame.on_device_result(
            &mut context,
            DeviceRequest::KeepAwake { seconds: 960 },
            DeviceResult::Denied(DenyReason::Unsupported),
        );
        assert!(format!("{:?}", frame.settings_screen()).contains("cannot stay awake"));
    }

    #[test]
    fn home_and_photo_layouts_are_clean() {
        let frame = |overlay: bool| Frame {
            startup: Startup {
                manifest_loaded: true,
                ..Startup::default()
            },
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            picture: Some(TilePicture::new(
                PHOTO,
                CLARA_BW_METRICS.width as u32,
                CLARA_BW_METRICS.height as u32,
            )),
            overlay,
            ..Frame::default()
        };
        for screen in [
            frame(false).home(&Context::default()),
            frame(true).home(&Context::default()),
        ] {
            assert!(screen
                .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
                .issues
                .is_empty());
        }
    }

    /// The photograph is the panel less a narrow even border, with nothing
    /// drawn over it until the reader asks: no caption, no buttons, no bar.
    #[test]
    fn a_photograph_fills_the_panel_inside_an_even_mat() {
        let (width, height) = (
            CLARA_BW_METRICS.width as u32,
            CLARA_BW_METRICS.height as u32,
        );
        let source = kobo_image::Picture::from_grey(300, 400, vec![0; 300 * 400]).expect("photo");
        let mat = 40;
        let framed = matted(&source, FitChoice::Crop, (width, height), mat).expect("matted");
        assert_eq!((framed.width(), framed.height()), (width, height));
        let at = |x: u32, y: u32| framed.grey()[(y * width + x) as usize];
        for (x, y) in [
            (mat - 1, height / 2),
            (width - mat, height / 2),
            (width / 2, mat - 1),
            (width / 2, height - mat),
        ] {
            assert_eq!(at(x, y), 255, "the mat at {x},{y} is not white");
        }
        for (x, y) in [
            (mat, height / 2),
            (width - mat - 1, height / 2),
            (width / 2, mat),
            (width / 2, height - mat - 1),
        ] {
            assert!(at(x, y) < 128, "the photograph does not reach {x},{y}");
        }
        let frame = Frame {
            startup: Startup {
                manifest_loaded: true,
                ..Startup::default()
            },
            photos: vec![photo("photo-aaaaaaaaaaaaaaaa", 1)],
            picture: Some(TilePicture::new(PHOTO, width, height)),
            ..Frame::default()
        };
        let screen = frame.home(&Context::default());
        assert!(screen.reading && screen.auto_hide_top_bar);
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let picture = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, LayoutKind::Picture(_)))
            .expect("the photograph");
        assert_eq!(
            (
                picture.rect.x,
                picture.rect.y,
                picture.rect.width,
                picture.rect.height
            ),
            (0, 0, CLARA_BW_METRICS.width, CLARA_BW_METRICS.height)
        );
        assert!(!layout.nodes.iter().any(|node| matches!(
            node.kind,
            LayoutKind::Button(..) | LayoutKind::Secondary | LayoutKind::Text
        )));
    }
}
