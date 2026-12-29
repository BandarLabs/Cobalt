//! `navigator.mediaSession`: what a page says of the sound it plays, for whoever
//! shows a player beside it. Its title stands over the sound in the program.
//!
//! What it asks to be told of is kept. Nothing here has a key for the next song
//! yet, so a page hears of none, as on a computer without such keys.

use crate::conv;
use crate::idl::{
    self, construct, illegal_this, need, op, ro, rw, Attr, Interface, Method, INTERFACE,
};
use crate::page::{page, Part};
use crate::streams::{host_data, is, of};
use kobo_dom::Text;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::BTreeMap;

const STATES: [&str; 3] = ["none", "paused", "playing"];
const ACTIONS: [&str; 17] = [
    "play",
    "pause",
    "seekbackward",
    "seekforward",
    "previoustrack",
    "nexttrack",
    "skipad",
    "stop",
    "seekto",
    "togglemicrophone",
    "togglecamera",
    "togglescreenshare",
    "hangup",
    "previousslide",
    "nextslide",
    "enterpictureinpicture",
    "voiceactivity",
];

/// What the page of one window has said.
#[derive(Default)]
struct Session {
    about: Option<Obj>,
    /// An index into [`STATES`].
    state: usize,
    /// By the place of their names in [`ACTIONS`].
    heard_by: BTreeMap<usize, Value>,
}
impl Part for Session {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.about {
            m.object(o);
        }
        self.heard_by.values().for_each(|&f| m.value(f));
    }
}
fn session(vm: &mut Vm) -> &mut Session {
    page(vm).part()
}
/// What the page calls the sound it plays now, with who is heard.
pub fn title(vm: &mut Vm) -> Option<String> {
    let about = page(vm).part_ref::<Session>()?.about?;
    let m = of::<Metadata>(vm, about);
    let all = [&m.words[0], &m.words[1]].map(|t| t.to_str().trim().to_string());
    let said: Vec<String> = all.into_iter().filter(|t| !t.is_empty()).collect();
    (!said.is_empty()).then(|| said.join(", "))
}

pub static MEDIA_SESSION: Interface = Interface {
    name: "MediaSession",
    attrs: SESSION_ATTRS,
    methods: SESSION_METHODS,
    ..INTERFACE
};
fn this_session(vm: &mut Vm, c: &Call) -> Res<()> {
    idl::this_single(vm, c, &MEDIA_SESSION)
}
static SESSION_ATTRS: &[Attr] = &[
    rw(
        "metadata",
        |vm, c| {
            this_session(vm, c)?;
            Ok(session(vm).about.map_or(Value::NULL, Value::from))
        },
        |vm, c| {
            this_session(vm, c)?;
            let v = c.arg(vm, 0);
            let about = is::<Metadata>(vm, v);
            if about.is_none() && !v.is_nullish() {
                return Err(vm.type_error("The value is not of type 'MediaMetadata'."));
            }
            session(vm).about = about;
            Ok(Value::UNDEFINED)
        },
    ),
    rw(
        "playbackState",
        |vm, c| {
            this_session(vm, c)?;
            let now = session(vm).state;
            Ok(vm.new_str(STATES[now]))
        },
        |vm, c| {
            this_session(vm, c)?;
            let v = c.arg(vm, 0);
            let word = vm.to_text(v)?;
            // Another word changes nothing.
            if let Some(at) = STATES.iter().position(|s| **s == *word) {
                session(vm).state = at;
            }
            Ok(Value::UNDEFINED)
        },
    ),
];
static SESSION_METHODS: &[Method] = &[
    op("setActionHandler", 2, |vm, c| {
        this_session(vm, c)?;
        need(vm, c, 2)?;
        let (name, f) = (c.arg(vm, 0), c.arg(vm, 1));
        let name = vm.to_text(name)?;
        let Some(at) = ACTIONS.iter().position(|a| **a == *name) else {
            return Err(vm.type_error("There is no such action."));
        };
        if f.is_nullish() {
            session(vm).heard_by.remove(&at);
        } else {
            let f = conv::callback(vm, f)?;
            session(vm).heard_by.insert(at, f);
        }
        Ok(Value::UNDEFINED)
    }),
    op("setPositionState", 0, |vm, c| {
        this_session(vm, c)?;
        let v = c.arg(vm, 0);
        check_position(vm, v)?;
        Ok(Value::UNDEFINED)
    }),
];
/// Throws for a place that no sound can be at. The player knows better than the
/// page where it is, so nothing is kept of it.
fn check_position(vm: &mut Vm, v: Value) -> Res<()> {
    let length = conv::member(vm, v, "duration")?;
    let length = length.map(|x| vm.to_number(x)).transpose()?;
    let rate = conv::member(vm, v, "playbackRate")?;
    let rate = rate.map(|x| conv::double(vm, x)).transpose()?;
    let at = conv::member(vm, v, "position")?;
    let at = at.map(|x| conv::double(vm, x)).transpose()?;
    if length.is_none() && rate.is_none() && at.is_none() {
        // It is no longer known.
        return Ok(());
    }
    let is_length = |l: f64| l >= 0.0;
    let Some(length) = length.filter(|&l| is_length(l)) else {
        return Err(vm.type_error("The length is not known, or less than nothing."));
    };
    if !(0.0..=length).contains(&at.unwrap_or(0.0)) {
        return Err(vm.type_error("The place is not in the sound."));
    }
    if rate == Some(0.0) {
        return Err(vm.type_error("What plays does not stand still."));
    }
    Ok(())
}

/// What a sound is called, who made it, and pictures of it.
struct Metadata {
    /// The title, the artist and the album.
    words: [Text; 3],
    artwork: Value,
    chapters: Value,
}
host_data!(Metadata, |s, m| {
    m.value(s.artwork);
    m.value(s.chapters);
});
pub static MEDIA_METADATA: Interface = Interface {
    name: "MediaMetadata",
    make: Some((0, |vm, c| {
        let init = c.arg(vm, 0);
        // In the order of their names, as scripts can tell.
        let album = said(vm, init, "album")?;
        let artist = said(vm, init, "artist")?;
        let artwork = pictures_of(vm, init)?;
        vm.root(artwork);
        let chapters = chapters_of(vm, init)?;
        vm.root(chapters);
        let title = said(vm, init, "title")?;
        let data = Metadata {
            words: [title, artist, album],
            artwork,
            chapters,
        };
        construct(vm, c, &MEDIA_METADATA, data)
    })),
    attrs: &[
        rw("title", word, set_word).with(0),
        rw("artist", word, set_word).with(1),
        rw("album", word, set_word).with(2),
        rw(
            "artwork",
            |vm, c| {
                let o = this(vm, c)?;
                Ok(of::<Metadata>(vm, o).artwork)
            },
            |vm, c| {
                let o = this(vm, c)?;
                let v = c.arg(vm, 0);
                let all = pictures(vm, v)?;
                of::<Metadata>(vm, o).artwork = all;
                Ok(Value::UNDEFINED)
            },
        ),
        ro("chapterInfo", |vm, c| {
            let o = this(vm, c)?;
            Ok(of::<Metadata>(vm, o).chapters)
        }),
    ],
    ..INTERFACE
};
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Metadata>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
fn word(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this(vm, c)?;
    let t = of::<Metadata>(vm, o).words[c.data as usize].clone();
    Ok(conv::value(vm, &t))
}
fn set_word(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    of::<Metadata>(vm, o).words[c.data as usize] = t;
    Ok(Value::UNDEFINED)
}
/// The words of a member, or none.
fn said(vm: &mut Vm, dict: Value, name: &str) -> Res<Text> {
    match conv::member(vm, dict, name)? {
        Some(v) => conv::text(vm, v),
        None => Ok(Text::new()),
    }
}
fn pictures_of(vm: &mut Vm, dict: Value) -> Res<Value> {
    match conv::member(vm, dict, "artwork")? {
        Some(v) => pictures(vm, v),
        None => conv::frozen(vm, Vec::new()),
    }
}
/// A list of pictures as the page gets it back: with whole addresses, and
/// nothing in it can be changed.
fn pictures(vm: &mut Vm, list: Value) -> Res<Value> {
    let mut out = Vec::new();
    for v in conv::sequence(vm, list)? {
        vm.root(v);
        let sizes = said(vm, v, "sizes")?;
        let Some(src) = conv::member(vm, v, "src")? else {
            return Err(vm.type_error("A picture has an address."));
        };
        let src = conv::usv(vm, src)?;
        let kind = said(vm, v, "type")?;
        let Some(url) = crate::url_class::found(vm, &src) else {
            return Err(vm.type_error("The address is not valid."));
        };
        let [url, sizes, kind] = [Text::from(url), sizes, kind].map(|t| {
            let v = conv::value(vm, &t);
            vm.root(v)
        });
        let o = conv::dict(vm, &[("src", url), ("sizes", sizes), ("type", kind)]);
        vm.root(o.into());
        vm.set_integrity(o, true)?;
        out.push(o.into());
    }
    conv::frozen(vm, out)
}

/// A part of a sound with a name of its own.
struct Chapter {
    title: Text,
    from: f64,
    artwork: Value,
}
host_data!(Chapter, |s, m| {
    m.value(s.artwork);
});
pub static CHAPTER: Interface = Interface {
    name: "ChapterInformation",
    attrs: &[
        ro("title", |vm, c| {
            let o = this_chapter(vm, c)?;
            let t = of::<Chapter>(vm, o).title.clone();
            Ok(conv::value(vm, &t))
        }),
        ro("startTime", |vm, c| {
            let o = this_chapter(vm, c)?;
            Ok(Value::num(of::<Chapter>(vm, o).from))
        }),
        ro("artwork", |vm, c| {
            let o = this_chapter(vm, c)?;
            Ok(of::<Chapter>(vm, o).artwork)
        }),
    ],
    ..INTERFACE
};
fn this_chapter(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Chapter>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
fn chapters_of(vm: &mut Vm, dict: Value) -> Res<Value> {
    let mut out = Vec::new();
    let list = conv::member(vm, dict, "chapterInfo")?;
    let list = list.map(|v| conv::sequence(vm, v)).transpose()?;
    for v in list.unwrap_or_default() {
        vm.root(v);
        let artwork = pictures_of(vm, v)?;
        vm.root(artwork);
        let from = conv::member(vm, v, "startTime")?;
        let from = from.map(|x| conv::double(vm, x)).transpose()?;
        let title = said(vm, v, "title")?;
        let from = from.unwrap_or(0.0);
        if from < 0.0 {
            return Err(vm.type_error("A chapter does not begin before the sound."));
        }
        let data = Chapter {
            title,
            from,
            artwork,
        };
        let o = idl::new_object(vm, &CHAPTER, data);
        vm.set_integrity(o, true)?;
        out.push(o.into());
    }
    conv::frozen(vm, out)
}

/// `navigator.mediaSession`
pub static ON_NAVIGATOR: &[Attr] = &[ro("mediaSession", |vm, c| {
    idl::this_single(vm, c, &crate::location::NAVIGATOR)?;
    let o = c.this.as_object().expect("just looked");
    let slot = page(vm).slots.media_session;
    idl::same(vm, o, slot, |vm| Ok(idl::single(vm, &MEDIA_SESSION).into()))
})];
pub fn install(vm: &mut Vm) {
    for i in [&MEDIA_SESSION, &MEDIA_METADATA, &CHAPTER] {
        idl::install(vm, i);
    }
    let proto = idl::install(vm, &crate::location::NAVIGATOR);
    idl::members(vm, proto, ON_NAVIGATOR, &[]);
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    #[test]
    fn a_page_says_what_it_plays_and_gets_it_back_whole() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/a/", Options::default(), net);
        p.read("<!DOCTYPE html><p>words");
        p.end();
        let mut is = |code: &str, wanted: &str| {
            assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}");
        };
        is(
            "var s = navigator.mediaSession, m = new MediaMetadata({ title: 'Air', artwork: [
            { src: 'one.png', sizes: '9x9', more: 1 }] }); s.metadata = m; s.playbackState = 'no';
            var a = m.artwork; a[0].src = 'x';
            [s === navigator.mediaSession, s.metadata === m, s.playbackState, m.artist,
             a[0].src, 'more' in a[0], Object.isFrozen(a), m.chapterInfo.length].join()",
            "true,true,none,,https://example.org/a/one.png,false,true,0",
        );
        is(
            "var fails = f => { try { f(); return 'no' } catch (e) { return e.name } };
            [() => s.metadata = 1, () => s.setPositionState({ duration: 1, position: 2 }),
             () => s.setPositionState({ duration: 60, playbackRate: -2 }),
             () => s.setActionHandler('none', null), () => s.setActionHandler('play', () => 1),
             () => new MediaMetadata({ artwork: [{}] }), () => new MediaMetadata('a')]
            .map(fails).join()",
            "TypeError,TypeError,no,TypeError,no,TypeError,TypeError",
        );
    }
}
