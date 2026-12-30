//! What a page's `audio` and the program that plays it say to each other, and
//! which kinds of sound there is any point in asking for.
//!
//! The page plays nothing itself. It asks for the sound at an address, and is
//! told now and then how far that has come. Only one sound is heard at a time.

use crate::page::{page, Part};
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;

/// What a page wants of its sound. The answers go to
/// [`crate::live::LivePage::heard`].
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// This is to be heard now, in place of anything else.
    Play {
        /// The element that it belongs to.
        node: NodeId,
        /// An `https:` address.
        url: String,
        /// What the page calls it. Empty when it has no name of its own.
        title: String,
        /// Where it begins, in seconds.
        from: f64,
    },
    /// It is to be quiet, and may go on from there later.
    Pause(NodeId),
    /// Asked only of a program that shows films: it goes on from where it is,
    /// which the program knows better than the page.
    GoOn(NodeId),
    /// It goes on at this second.
    Seek(NodeId, f64),
    /// The page has no more use for it.
    Stop(NodeId),
    /// Somebody tapped the bar of a sound, to do something about it.
    Open(NodeId),
    /// Asked only of a program that shows films: how long this is and how
    /// large, before anybody wants to play it. The answer is [`Now::Ready`].
    Load { node: NodeId, url: String },
    /// The same: how loud it is, from 0 to 1, and how fast.
    Tone {
        node: NodeId,
        volume: f64,
        muted: bool,
        rate: f64,
    },
    /// About a film that a script puts together.
    #[cfg(feature = "streams")]
    Stream { node: NodeId, what: Stream },
}
/// A film whose pictures and sounds come one by one, each to be decoded and
/// shown at its time, in billionths of a second. Tracks are known by a number.
#[cfg(feature = "streams")]
#[derive(Clone, Debug, PartialEq)]
pub enum Stream {
    /// Such a film is to be shown here.
    Begin,
    /// It is to be played from this second.
    Play(f64),
    /// What follows of a track is described by this, a sample entry of MP4.
    Track {
        lane: u32,
        is_picture: bool,
        codec: [u8; 4],
        entry: Vec<u8>,
        size: [u32; 2],
        /// Units to the second that all its times are whole numbers of.
        scale: u32,
        /// The name of the key, when it is locked.
        key: Option<[u8; 16]>,
    },
    /// In the order in which they are decoded, with their bytes one after
    /// another.
    Samples {
        lane: u32,
        samples: Vec<Moment>,
        /// What says which parts of each sample are locked, as it is written in
        /// MP4. Of a track that is not locked there is none.
        locks: Vec<Vec<u8>>,
        bytes: Vec<u8>,
    },
    /// Those that are decoded between these times, both included, are gone.
    Cut { lane: u32, from: i64, to: i64 },
    /// The track is gone.
    Gone(u32),
    /// Whether nothing more will follow what is there.
    Whole(bool),
    /// In seconds, and infinite for what is still being made.
    Length(f64),
}
#[cfg(feature = "streams")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub decoded: i64,
    pub shown: i64,
    pub lasts: i64,
    pub size: u32,
    pub key: bool,
}
impl Sound {
    pub fn node(&self) -> NodeId {
        match self {
            Sound::Play { node, .. } | Sound::Load { node, .. } | Sound::Tone { node, .. } => *node,
            #[cfg(feature = "streams")]
            Sound::Stream { node, .. } => *node,
            Sound::Pause(n)
            | Sound::Seek(n, _)
            | Sound::Stop(n)
            | Sound::Open(n)
            | Sound::GoOn(n) => *n,
        }
    }
}

/// How the sound that a page asked for is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    pub now: Now,
    /// The second that it is at.
    pub at: f64,
    /// How many seconds it has. Infinite for a station, and `None` as long as
    /// nobody knows.
    pub length: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    /// It is there to be played, and nobody has started it yet.
    Ready,
    /// Nothing is heard as the network is behind.
    Waiting,
    Playing,
    Paused,
    /// It was heard to its end.
    Ended,
    /// It is nothing that can be played.
    Unplayable,
    /// The network did not bring it. Another try may help.
    Lost,
}

/// What a type says about whether it can be played, as `canPlayType` answers:
/// nothing for no. They are the kinds that the player of the reader takes.
pub fn can_play(kind: &str) -> &'static str {
    let mut parts = kind.split(';');
    let name = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    // Of the kinds that can hold several, the ones that will do. With one
    // that holds only its own there is no doubt about it.
    let (codecs, sure): (&[&str], bool) = match &*name {
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" | "audio/x-mp3" | "audio/x-mpeg" => {
            (&["mp3", "mp4a.69", "mp4a.6b"], true)
        }
        "audio/flac" | "audio/x-flac" => (&["flac"], true),
        "audio/opus" => (&["opus"], true),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" | "audio/x-m4b" => {
            (&["mp4a.40.2", "mp4a.67"], false)
        }
        "audio/ogg" | "application/ogg" => (&["vorbis", "opus"], false),
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => (&["1"], false),
        "audio/aac" | "audio/aacp" | "audio/x-aac" => (&["mp4a.40.2"], false),
        _ => return "",
    };
    let wanted = parts.find_map(|p| {
        let (name, value) = p.split_once('=')?;
        let is_it = name.trim().eq_ignore_ascii_case("codecs");
        is_it.then(|| value.trim().trim_matches('"').to_ascii_lowercase())
    });
    match wanted.filter(|w| !w.trim().is_empty()) {
        Some(all) if all.split(',').all(|c| codecs.contains(&c.trim())) => "probably",
        Some(_) => "",
        None if sure => "probably",
        None => "maybe",
    }
}

/// The same in a program that shows films, for those and for sound.
pub fn can_show(kind: &str) -> &'static str {
    let mut parts = kind.split(';');
    let name = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let known = matches!(
        &*name,
        "video/mp4"
            | "video/x-m4v"
            | "video/m4v"
            | "video/quicktime"
            | "audio/mp4"
            | "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
    );
    if !known {
        return can_play(kind);
    }
    let codecs = parts.find_map(|p| {
        let (name, value) = p.split_once('=')?;
        let is_it = name.trim().eq_ignore_ascii_case("codecs");
        is_it.then(|| value.trim().trim_matches('"').to_ascii_lowercase())
    });
    const CODECS: &[&str] = &[
        "avc1.", "avc3.", "hvc1.", "hev1.", "mp4a.40.", "mp4a.67", "mp3", "mp4a.69", "mp4a.6b",
        "ac-3", "ec-3", "flac",
    ];
    match codecs.filter(|c| !c.trim().is_empty()) {
        Some(all)
            if all
                .split(',')
                .all(|c| CODECS.iter().any(|k| c.trim().starts_with(k))) =>
        {
            "probably"
        }
        Some(_) => "",
        None => "maybe",
    }
}

/// Whether the computer has a decoder for AV1, which only new ones do.
#[cfg(feature = "streams")]
static HAS_AV1: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "streams")]
pub fn has_av1(yes: bool) {
    HAS_AV1.store(yes, std::sync::atomic::Ordering::Relaxed);
}
/// Whether pieces of this kind can be put together to a film. Scripts ask about
/// qualities that nobody has, to see whether they get an honest answer.
#[cfg(feature = "streams")]
pub fn can_stream(kind: &str) -> bool {
    let mut parts = kind.split(';').map(str::trim);
    let name = parts.next().unwrap_or("").to_ascii_lowercase();
    if !matches!(&*name, "video/mp4" | "audio/mp4") {
        return false;
    }
    let mut codecs = None;
    for p in parts {
        let (name, value) = p.split_once('=').unwrap_or((p, ""));
        let value = value.trim().trim_matches('"').to_ascii_lowercase();
        let most = |most: f64| value.parse::<f64>().is_ok_and(|v| v <= most);
        let is_good = match &*name.trim().to_ascii_lowercase() {
            "codecs" => {
                codecs = Some(value);
                true
            }
            "width" => most(8192.0),
            "height" => most(4320.0),
            "framerate" => most(120.0),
            "bitrate" => most(400e6),
            "channels" => most(8.0),
            "eotf" => matches!(&*value, "bt709" | "smpte2084" | "arib-std-b67"),
            _ => true,
        };
        if !is_good {
            return false;
        }
    }
    const CODECS: &[&str] = &[
        "avc1.", "avc3.", "hvc1.", "hev1.", "mp4a.40.", "ac-3", "ec-3", "flac",
    ];
    let has_av1 = HAS_AV1.load(std::sync::atomic::Ordering::Relaxed);
    codecs.is_none_or(|all| {
        all.split(',')
            .map(str::trim)
            .all(|c| CODECS.iter().any(|k| c.starts_with(k)) || has_av1 && c.starts_with("av01."))
    })
}

/// No program that plays takes an address longer than this.
const LONGEST: usize = 2048;

/// The address to ask for, and the second to begin at if it says so. Sound
/// comes only over connections that nobody can listen in on, so one that is
/// written without is tried with, as pages that came safely have it done.
/// `None` for what is no sound by itself: lists of addresses, and what a
/// script has made.
pub fn address(url: &str) -> Option<(String, f64)> {
    one_address(url, false)
}
/// The same for a program that shows films, which takes `.m3u8` too.
pub fn film_address(url: &str) -> Option<(String, f64)> {
    one_address(url, true)
}
fn one_address(url: &str, takes_lists: bool) -> Option<(String, f64)> {
    let (url, place) = url.split_once('#').unwrap_or((url, ""));
    let url = match url.strip_prefix("http://") {
        // The port that is meant for the one is of no use to the other.
        Some(rest) => {
            let host = rest.split(['/', '?']).next().unwrap_or(rest);
            match host.strip_suffix(":80") {
                Some(bare) => format!("https://{bare}{}", &rest[host.len()..]),
                None => format!("https://{rest}"),
            }
        }
        None if url.starts_with("https://") => url.to_string(),
        None => return None,
    };
    let path = url.split('?').next().unwrap_or(&url).to_ascii_lowercase();
    if [".m3u8", ".m3u", ".pls", ".mpd"]
        .iter()
        .any(|e| path.ends_with(e) && !(takes_lists && *e == ".m3u8"))
    {
        return None;
    }
    if url.len() > LONGEST {
        return None;
    }
    let from = place.split('&').find_map(|p| p.strip_prefix("t="));
    let from = from.map_or(0.0, |t| seconds(t.split(',').next().unwrap_or(t)));
    Some((url, from))
}
/// `90`, `npt:90.5`, `1:30` or `0:01:30`.
fn seconds(t: &str) -> f64 {
    let t = t.strip_prefix("npt:").unwrap_or(t);
    let mut sum = 0.0;
    for part in t.split(':') {
        match part.parse::<f64>() {
            Ok(x) if x.is_finite() && x >= 0.0 => sum = sum * 60.0 + x,
            _ => return 0.0,
        }
    }
    sum
}

/// Whether the program plays sound, which it says once.
#[derive(Default)]
struct Plays(Option<bool>, Option<bool>, bool);
impl Part for Plays {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
pub fn is_on(vm: &mut Vm) -> bool {
    if let Some(yes) = page(vm).part::<Plays>().0 {
        return yes;
    }
    let yes = crate::shell::shell(vm).sound();
    page(vm).part::<Plays>().0 = Some(yes);
    yes
}
/// Whoever is there has played films of this site before, so its pages may start
/// one by themselves, with its sound.
pub fn trust(vm: &mut Vm) {
    page(vm).part::<Plays>().2 = true;
}
pub fn is_trusted(vm: &mut Vm) -> bool {
    page(vm).part::<Plays>().2
}
/// Whether the program shows films.
pub fn films_are_on(vm: &mut Vm) -> bool {
    if let Some(yes) = page(vm).part::<Plays>().1 {
        return yes;
    }
    let yes = crate::shell::shell(vm).films();
    page(vm).part::<Plays>().1 = Some(yes);
    yes
}

#[cfg(test)]
mod tests;
