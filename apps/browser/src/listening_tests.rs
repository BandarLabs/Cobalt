//! Pages with sound, against a reader that plays without making any.

use super::scripted_tests::Reader;
use super::*;
use kobo_paint::scene::TargetKind;
use kobo_sdk::{
    AudioPlaybackState, AudioSource, BluetoothDevice, BluetoothDeviceKind, DeviceError,
    DeviceRequest, DeviceResult,
};

const HOME: &str = "https://example.com/";
const BAR: &str = "<title>Episodes</title><p>Seventeen</p>
    <audio id=a controls src=/17.mp3></audio><p id=said></p>
    <a href=/next>Next</a><script>
    for (const k of ['playing', 'pause', 'ended', 'error'])
        a.addEventListener(k, () => said.textContent += ` ${k} ${a.duration}`);
    </script>";

/// The part of the reader that plays.
struct Sounding {
    reader: Reader,
    connected: bool,
    state: AudioPlaybackState,
    position_ms: u32,
    duration_ms: u32,
    fault: Option<DeviceError>,
    /// All that was asked of it.
    asked: Vec<DeviceRequest>,
}

impl Sounding {
    fn new(page: &str) -> Self {
        let mut reader = Reader::new(&[
            (HOME, page),
            ("https://example.com/next", "<title>Next</title><p>Eighteen"),
        ]);
        reader.runner.app_mut().plain = false;
        reader.open(HOME);
        let mut all = Self {
            reader,
            connected: true,
            state: AudioPlaybackState::Idle,
            position_ms: 0,
            duration_ms: 600_000,
            fault: None,
            asked: Vec::new(),
        };
        all.answer();
        all
    }

    /// Answers whatever has been asked, until nothing more is.
    fn answer(&mut self) {
        while !self.reader.devices.is_empty() {
            let request = self.reader.devices.remove(0);
            match &request {
                DeviceRequest::LoadAudio { .. } => self.state = AudioPlaybackState::Ready,
                DeviceRequest::PlayAudio => {
                    self.state = AudioPlaybackState::Playing;
                    self.fault = None;
                }
                DeviceRequest::PauseAudio => self.state = AudioPlaybackState::Paused,
                DeviceRequest::StopAudio => self.state = AudioPlaybackState::Idle,
                DeviceRequest::SeekAudio { position_ms } => self.position_ms = *position_ms,
                _ => {}
            }
            let result = match (&request, self.fault) {
                (
                    DeviceRequest::ReadBluetooth
                    | DeviceRequest::ScanBluetooth
                    | DeviceRequest::SetBluetooth { .. },
                    _,
                ) => DeviceResult::Bluetooth {
                    available: true,
                    enabled: true,
                    devices: vec![BluetoothDevice {
                        address: "AA:BB:CC:DD:EE:FF".to_owned(),
                        name: "Headphones".to_owned(),
                        kind: BluetoothDeviceKind::Audio,
                        paired: true,
                        connected: self.connected,
                    }],
                    restart_on_exit: false,
                },
                (DeviceRequest::ReadIdentity | DeviceRequest::ReadAudioDetail, _) => {
                    DeviceResult::Failed(DeviceError::Backend)
                }
                (_, Some(fault)) => DeviceResult::Failed(fault),
                _ => DeviceResult::Audio {
                    available: true,
                    state: self.state,
                    position_ms: self.position_ms,
                    duration_ms: self.duration_ms,
                    volume: 70,
                },
            };
            self.asked.push(request);
            let commands = self.reader.runner.device_result(result);
            self.reader.serve(commands);
        }
    }

    fn act(&mut self, action: &str) {
        self.reader.act(action);
        self.answer();
    }

    fn back(&mut self) {
        let commands = self.reader.runner.action(ActionId::BACK);
        self.reader.serve(commands);
        self.answer();
    }

    /// Taps what can be pressed on the painted page.
    fn tap(&mut self) {
        let app = self.reader.runner.app();
        let scene = app.glass.as_ref().expect("a painted page").scene();
        let target = scene.targets.iter().find(|t| t.kind == TargetKind::Press);
        let node = target.expect("something to press").node;
        self.act(&format!("glass-{node}"));
    }

    /// Some time goes by.
    fn wait(&mut self) {
        self.reader.wait();
        self.answer();
    }

    fn is_open(&self) -> bool {
        self.reader.runner.app().listening.is_open()
    }

    fn drawn(&self) -> String {
        format!("{:?}", self.reader.screen.as_ref().expect("a screen"))
    }

    fn has_asked(&self, what: &DeviceRequest) -> usize {
        self.asked.iter().filter(|asked| *asked == what).count()
    }
}

#[test]
fn a_tap_on_play_streams_the_sound_and_back_leads_to_the_page_while_it_goes_on() {
    let mut all = Sounding::new(BAR);
    assert!(all.asked.iter().all(|a| *a == DeviceRequest::ReadIdentity));
    all.tap();
    assert!(all.is_open());
    let load = DeviceRequest::LoadAudio {
        source: AudioSource::Stream("https://example.com/17.mp3".to_owned()),
    };
    assert_eq!(all.has_asked(&load), 1);
    assert_eq!(all.state, AudioPlaybackState::Playing);
    let drawn = all.drawn();
    assert!(
        drawn.contains("Episodes") && drawn.contains("Pause"),
        "{drawn}"
    );
    // The page has nothing to fetch for it.
    assert!(!all.reader.asked.iter().any(|url| url.contains(".mp3")));

    all.back();
    assert!(!all.is_open() && all.reader.runner.app().on_glass());
    assert_eq!(all.state, AudioPlaybackState::Playing);
    all.wait();
    assert!(
        all.reader.text().contains("playing 600"),
        "{}",
        all.reader.text()
    );

    // The bar leads back to the player, and nothing starts over.
    all.tap();
    assert!(all.is_open());
    assert_eq!(all.has_asked(&load), 1);
    assert_eq!(all.has_asked(&DeviceRequest::PlayAudio), 1);
}

#[test]
fn what_is_done_in_the_player_is_heard_by_the_page() {
    let mut all = Sounding::new(BAR);
    all.tap();
    all.position_ms = 90_000;
    all.act("audio-play");
    assert_eq!(all.state, AudioPlaybackState::Paused);
    all.back();
    all.wait();
    assert!(
        all.reader.text().contains("pause 600"),
        "{}",
        all.reader.text()
    );
    // The next tap on the bar goes on from there.
    all.tap();
    assert!(all.is_open());
    assert_eq!(all.state, AudioPlaybackState::Playing);
    assert_eq!(all.position_ms, 90_000);
}

#[test]
fn a_button_of_the_page_pauses_and_goes_on_without_leaving_it() {
    let mut all = Sounding::new(
        "<title>Site</title><button id=b>Play</button><script>
         const a = new Audio('/17.mp3');
         b.onclick = () => a.paused ? a.play() : a.pause();
         a.onplay = () => b.textContent = 'Stop it';
         a.onpause = () => b.textContent = 'Play it';
         </script>",
    );
    all.tap();
    assert!(all.is_open());
    all.back();
    all.wait();
    assert!(all.reader.text().contains("Stop it"));
    all.tap();
    assert_eq!(all.state, AudioPlaybackState::Paused);
    assert!(!all.is_open());
    all.wait();
    assert!(all.reader.text().contains("Play it"));
    all.tap();
    assert_eq!(all.state, AudioPlaybackState::Playing);
    assert!(!all.is_open());
    // Its player is still a tap away for a page that has no bar.
    all.act("browser-more");
    assert!(all.drawn().contains("Now playing"));
    all.act("now-playing");
    assert!(all.is_open());
}

#[test]
fn a_page_that_is_left_falls_silent_unless_its_player_is_in_front() {
    let mut all = Sounding::new(BAR);
    all.tap();
    all.back();
    all.reader.open("https://example.com/next");
    all.answer();
    assert_eq!(all.has_asked(&DeviceRequest::StopAudio), 1);
    assert!(!all.reader.runner.app().listening.is_there());

    let mut all = Sounding::new(BAR);
    all.tap();
    all.reader.runner.app_mut().scripted = None;
    let mut context = Context::default();
    all.reader
        .runner
        .app_mut()
        .listening
        .page_ended(&mut context);
    assert!(context.take_commands().is_empty());
    assert!(all.is_open());
}

#[test]
fn leaving_browse_ends_the_sound() {
    let mut all = Sounding::new(BAR);
    all.tap();
    let commands = all.reader.runner.exit();
    all.reader.serve(commands);
    all.answer();
    assert_eq!(all.has_asked(&DeviceRequest::StopAudio), 1);
}

#[test]
fn without_headphones_the_player_asks_for_some_and_the_page_waits_no_longer_than_its_reader() {
    let mut all = Sounding::new(BAR);
    all.connected = false;
    all.tap();
    assert!(all.is_open());
    assert!(all.drawn().contains("Headphones"), "{}", all.drawn());
    assert_eq!(all.has_asked(&DeviceRequest::PlayAudio), 0);
    // Out of the list of headphones, and out of the player.
    all.back();
    assert!(all.is_open());
    all.back();
    assert!(!all.is_open());
    all.wait();
    let text = all.reader.text();
    assert!(
        text.contains("pause") && !text.contains("playing"),
        "{text}"
    );
}

#[test]
fn a_sound_that_is_none_is_an_error_for_the_page_and_a_lost_network_is_not() {
    let mut all = Sounding::new(BAR);
    all.tap();
    all.position_ms = 5_000;
    all.fault = Some(DeviceError::TimedOut);
    all.wait();
    all.back();
    all.wait();
    let text = all.reader.text();
    assert!(text.contains("pause") && !text.contains("error"), "{text}");

    let mut all = Sounding::new(BAR);
    all.fault = Some(DeviceError::InvalidInput);
    all.tap();
    all.back();
    all.wait();
    let text = all.reader.text();
    assert!(text.contains("error"), "{text}");
}

#[test]
fn a_sound_the_page_named_keeps_that_name() {
    let mut all = Sounding::new(
        "<title>Site</title><audio controls title='The night train' src=/17.mp3></audio>",
    );
    all.tap();
    assert!(all.drawn().contains("The night train"), "{}", all.drawn());
}

#[test]
fn a_start_beyond_the_players_clock_still_opens_the_player() {
    let mut all = Sounding::new(&BAR.replace("/17.mp3", "/17.mp3#t=1e30"));
    all.tap();
    assert!(all.is_open());
    assert!(all.position_ms <= all.duration_ms);
}
