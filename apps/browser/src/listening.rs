//! The sound of a page, and the player it is heard in.
//!
//! A page asks for its sound as if it had a speaker of its own. Here that is
//! the player every listening app on the reader has, because it knows what a
//! page does not: which headphones there are, and how loud they are. So the
//! first tap on Play leads there, Back leads to the page while the sound goes
//! on, and the page is told how it is doing.

use kobo_page::sound::{Heard, Now, Sound};
use kobo_sdk::audio::AudioPlayer;
use kobo_sdk::{
    ActionId, AudioPlaybackState, AudioSource, Context, DeviceError, DeviceRequest, DeviceResult,
    Screen, TaskId, TaskOutcome,
};
use std::time::Duration;

/// What the page has just asked for. The reader answers a little later, and
/// what it says until then is about the time before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wish {
    None,
    Quiet,
    Sound,
}

struct Playing {
    player: AudioPlayer,
    /// The element of the page that it belongs to, for as long as there is
    /// that page.
    node: Option<u32>,
    url: String,
    wish: Wish,
    /// What the page heard of it last.
    told: Option<Heard>,
}

/// At most one sound, as there is only one pair of ears.
#[derive(Default)]
pub(crate) struct Listening {
    now: Option<Playing>,
    /// Whether the player is what is on the screen.
    open: bool,
}

/// Whose an answer of the reader was.
pub(crate) enum Answer {
    /// Something else had asked.
    Other,
    /// The sound had, and this is what the page is told of it.
    Own(Option<(u32, Heard)>),
}

impl Listening {
    pub(crate) fn is_open(&self) -> bool {
        self.open && self.now.is_some()
    }
    pub(crate) fn is_there(&self) -> bool {
        self.now.is_some()
    }
    pub(crate) fn open(&mut self) {
        self.open = self.now.is_some();
    }

    /// Something else is to be seen now.
    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    pub(crate) fn screen(&self, context: &Context) -> Option<Screen> {
        let now = self.now.as_ref().filter(|_| self.open)?;
        Some(now.player.screen_for(context))
    }

    /// Does what a page wants of its sound. `page` is what the page is called.
    pub(crate) fn ask(&mut self, context: &mut Context, what: Sound, page: &str) {
        let node = what.node().raw();
        let mine = self.now.as_mut().filter(|now| now.node == Some(node));
        match (what, mine) {
            (Sound::Play { url, from, .. }, Some(now)) if now.url == url => {
                if now.player.is_finished() || (now.at() - from).abs() > 1.0 {
                    seek(context, from);
                }
                now.wish = Wish::Sound;
                now.told = None;
                now.player.play(context);
            }
            (
                Sound::Play {
                    url, title, from, ..
                },
                _,
            ) => {
                // What a page calls its sound says more than the tags in the
                // file. The name of the page does not.
                let is_named = !title.is_empty();
                let title = if is_named { title } else { page.to_owned() };
                let mut player = AudioPlayer::stream(url.clone(), title).owns_back(true);
                if is_named {
                    player = player.keep_title();
                }
                if from > 0.0 {
                    player = player.resuming_at(position(from));
                }
                self.stop(context);
                player.start(context);
                player.play(context);
                self.now = Some(Playing {
                    player,
                    node: Some(node),
                    url,
                    wish: Wish::None,
                    told: None,
                });
                self.open = true;
            }
            (Sound::Pause(_), Some(now)) => {
                now.wish = Wish::Quiet;
                now.player.pause(context);
            }
            (Sound::Seek(_, to), Some(_)) => seek(context, to),
            (Sound::Stop(_), Some(_)) => self.stop(context),
            (Sound::Open(_), Some(_)) => self.open = true,
            // Said only to a program that shows films.
            (Sound::Load { .. } | Sound::Tone { .. }, _) => {}
            // About a sound that is gone.
            (_, None) => {}
        }
    }

    /// Ends the sound and frees what the reader holds for it.
    fn stop(&mut self, context: &mut Context) {
        if self.now.take().is_some() {
            context.device().stop_audio();
        }
        self.open = false;
    }

    /// The page is gone. Whoever is at the player listens on, and otherwise
    /// it falls silent, as in every browser.
    pub(crate) fn page_ended(&mut self, context: &mut Context) {
        if self.is_open() {
            if let Some(now) = &mut self.now {
                now.node = None;
            }
        } else {
            self.stop(context);
        }
    }

    /// Browse is being left for good.
    pub(crate) fn end(&mut self, context: &mut Context) {
        self.stop(context);
    }

    /// Takes a press while the player is on the screen. Back leads to the page.
    pub(crate) fn press(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(now) = self.now.as_mut().filter(|_| self.open) else {
            return false;
        };
        if now.player.press(context, action) {
            // From here on the sound does what its listener wants.
            now.wish = Wish::None;
            return true;
        }
        if action == ActionId::BACK || action == kobo_sdk::action_id("back") {
            self.open = false;
            return true;
        }
        false
    }

    pub(crate) fn on_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        let now = self.now.as_mut();
        now.is_some_and(|now| now.player.on_task(context, task, outcome))
    }

    /// Takes an answer about sound or headphones.
    pub(crate) fn on_device_result(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: &DeviceResult,
    ) -> Answer {
        let Some(now) = self.now.as_mut() else {
            return Answer::Other;
        };
        // One that was meant for the sound before this one.
        let is_of_another = matches!(request, DeviceRequest::LoadAudio { source }
            if *source != AudioSource::Stream(now.url.clone()));
        if is_of_another || matches!(request, DeviceRequest::StopAudio) {
            return Answer::Own(None);
        }
        if !now.player.on_device_result(context, request, result) {
            return Answer::Other;
        }
        let fault = match (request, result) {
            (
                DeviceRequest::LoadAudio { .. }
                | DeviceRequest::ReadAudio
                | DeviceRequest::PlayAudio,
                DeviceResult::Failed(error),
            ) => Some(*error),
            _ => None,
        };
        let heard = now.heard(fault);
        Answer::Own(self.news(heard))
    }

    /// What the page is told as its reader comes back from the player. If they
    /// have picked no headphones, nothing will be heard.
    pub(crate) fn left(&mut self) -> Option<(u32, Heard)> {
        let now = self.now.as_ref()?;
        let waits = matches!(
            now.player.playback(),
            AudioPlaybackState::Idle | AudioPlaybackState::Ready | AudioPlaybackState::Paused
        );
        let heard = Heard {
            now: Now::Paused,
            ..now.heard(None)
        };
        waits.then_some(heard).and_then(|heard| self.news(heard))
    }

    fn news(&mut self, heard: Heard) -> Option<(u32, Heard)> {
        let now = self.now.as_mut()?;
        let is_old = match now.wish {
            Wish::Quiet => matches!(heard.now, Now::Playing | Now::Waiting),
            Wish::Sound => matches!(heard.now, Now::Paused | Now::Ended),
            Wish::None => false,
        };
        if is_old || now.told == Some(heard) {
            return None;
        }
        now.wish = Wish::None;
        now.told = Some(heard);
        now.node.map(|node| (node, heard))
    }
}

impl Playing {
    fn at(&self) -> f64 {
        self.player.position().as_secs_f64()
    }

    fn heard(&self, fault: Option<DeviceError>) -> Heard {
        let length = self.player.duration().as_secs_f64();
        let has_come = !matches!(
            self.player.playback(),
            AudioPlaybackState::Idle | AudioPlaybackState::Loading
        );
        let now = match (fault, self.player.playback()) {
            // The headphones are gone, and the sound waits for them.
            (Some(DeviceError::Unreachable), _) | (None, AudioPlaybackState::Paused) => Now::Paused,
            (Some(DeviceError::TimedOut), _) => Now::Lost,
            // It was sound a moment ago.
            (Some(_), _) if self.at() > 0.0 => Now::Lost,
            (Some(_), _) => Now::Unplayable,
            (None, AudioPlaybackState::Playing) => Now::Playing,
            (None, AudioPlaybackState::Finished) => Now::Ended,
            (None, _) => Now::Waiting,
        };
        Heard {
            now,
            at: self.at(),
            length: if length > 0.0 {
                Some(length)
            } else {
                // Once it is heard and still nobody can say, there is no end.
                has_come.then_some(f64::INFINITY)
            },
        }
    }
}

/// The reader counts milliseconds in a u32. A page may ask for a
/// starting time beyond even what a Duration can hold.
fn position(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds.clamp(0.0, 4_000_000.0))
}

fn seek(context: &mut Context, seconds: f64) {
    context.device().seek_audio(position(seconds));
}
