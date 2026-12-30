use super::mp4::tests::{front, part};
use super::mp4::Sort;
use crate::ask::Ask;
use crate::live::{LivePage, Options};
use crate::net::Offline;
use crate::shell::{set_shell, Shell};
use crate::sound::{Heard, Now, Sound, Stream};
use std::rc::Rc;
use std::time::Duration;

pub(crate) struct Screen;
impl Shell for Screen {
    fn films(&mut self) -> bool {
        true
    }
}
pub(crate) fn bytes(b: &[u8]) -> String {
    format!("new Uint8Array({b:?})")
}
/// A page whose script has begun a film, and has these pieces at hand.
fn film() -> LivePage {
    let options = Options {
        width: 536,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Offline::new()));
    set_shell(&mut p.vm, Box::new(Screen));
    p.read(
        "<video id=v muted></video><script>
        var log = [], said = () => log.splice(0).join(' ');
        for (const k of ['loadstart', 'durationchange', 'loadedmetadata', 'resize', 'loadeddata',
            'canplay', 'canplaythrough', 'play', 'playing', 'waiting', 'seeking', 'seeked',
            'ended', 'error', 'emptied'])
            v.addEventListener(k, () => log.push(k));
        var ranges = r => { let s = []; for (let i = 0; i < r.length; i++)
            s.push(r.start(i).toFixed(2) + '-' + r.end(i).toFixed(2)); return s.join(); };
        var film = new MediaSource(), b;
        film.onsourceopen = () => log.push('open');
        film.onsourceended = () => log.push('over');
        film.onsourceclose = () => log.push('closed');
        v.src = URL.createObjectURL(film);
        </script>",
    );
    let pieces = format!(
        "front = {}, one = {}, two = {}, far = {}",
        bytes(&front(1, Sort::Picture)),
        bytes(&part(1, 0, 100)),
        bytes(&part(1, 4000, 100)),
        bytes(&part(1, 20_000, 50)),
    );
    p.read(&format!("<script>var {pieces}</script>"));
    p.end();
    p.run(Duration::from_secs(1));
    p
}
pub(crate) fn does(p: &mut LivePage, js: &str) -> String {
    let v = p.eval(js).unwrap_or_else(|e| panic!("{js}: {e:?}"));
    p.run(Duration::from_secs(1));
    v
}
fn begun() -> LivePage {
    let mut p = film();
    does(
        &mut p,
        "b = film.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"')",
    );
    p
}
fn asked(p: &mut LivePage) -> Vec<Stream> {
    let all = p.asks().into_iter().filter_map(|a| match a {
        Ask::Sound(Sound::Stream { what, .. }) => Some(what),
        _ => None,
    });
    all.collect()
}

#[test]
fn a_page_hears_of_each_step_as_a_film_is_put_together() {
    let mut p = begun();
    assert_eq!(does(&mut p, "said()"), "loadstart open");
    assert_eq!(asked(&mut p), [Stream::Begin]);
    does(
        &mut p,
        "b.onupdateend = () => log.push('there'); b.appendBuffer(front)",
    );
    assert_eq!(
        does(&mut p, "said()"),
        "there resize durationchange loadedmetadata"
    );
    let size = "[v.videoWidth, v.videoHeight, v.readyState, ranges(v.buffered)].join()";
    assert_eq!(does(&mut p, size), "640,360,1,");
    does(&mut p, "b.appendBuffer(one)");
    assert_eq!(
        does(&mut p, "said()"),
        "there loadeddata canplay canplaythrough"
    );
    assert_eq!(does(&mut p, "ranges(v.buffered)"), "0.00-4.00");
    let all = asked(&mut p);
    let [Stream::Track { size, .. }, Stream::Samples { samples, bytes, .. }] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!((*size, samples.len(), bytes.len()), ([640, 360], 100, 500));
    assert_eq!(
        (samples[2].shown, samples[2].lasts),
        (80_000_000, 40_000_000)
    );
    does(&mut p, "b.appendBuffer(two)");
    does(&mut p, "film.endOfStream()");
    assert_eq!(
        does(&mut p, "v.duration + ' ' + film.readyState"),
        "8 ended"
    );
    assert_eq!(
        asked(&mut p)[1..],
        [Stream::Length(8.0), Stream::Whole(true)]
    );
}

#[test]
fn a_film_may_be_put_together_behind_one_of_several_sources() {
    let mut p = film();
    does(
        &mut p,
        "said(); v.removeAttribute('src'); film = new MediaSource();
        film.onsourceopen = () => log.push('open');
        for (const [src, type] of [[URL.createObjectURL(new Blob(['x'])), 'video/none'],
            [URL.createObjectURL(film), ''], ['https://example.com/a.m3u8', '']]) {
            let s = document.createElement('source');
            [s.src, s.type] = [src, type]; s.onerror = () => log.push('not ' + type); v.append(s);
        }
        v.load()",
    );
    let said = does(&mut p, "said() + ' ' + (v.currentSrc == v.children[1].src)");
    assert_eq!(said, "emptied closed loadstart not video/none open true");
}

#[test]
fn a_film_goes_on_where_somebody_wants_it_once_that_is_there() {
    let mut p = begun();
    does(&mut p, "b.appendBuffer(front)");
    does(&mut p, "film.duration = 30");
    does(&mut p, "b.appendBuffer(one)");
    does(&mut p, "said(), v.play()");
    let node = p.eval("0").map(|_| ()).ok().and_then(|()| {
        p.asks().into_iter().find_map(|a| match a {
            Ask::Sound(Sound::Stream {
                node,
                what: Stream::Play(0.0),
            }) => Some(node.raw()),
            _ => None,
        })
    });
    let node = node.expect("it was to be played");
    let heard = |p: &mut LivePage, now, at| {
        p.heard(
            node,
            Heard {
                now,
                at,
                length: None,
            },
        );
        p.run(Duration::from_secs(1));
    };
    heard(&mut p, Now::Playing, 0.5);
    assert_eq!(
        does(&mut p, "said() + v.currentTime.toFixed(1)"),
        "play waiting playing0.5"
    );
    does(&mut p, "v.currentTime = 20.5");
    assert_eq!(
        does(&mut p, "said() + v.seeking + v.readyState"),
        "seekingtrue1"
    );
    // What it says of where it was is not where it is now.
    heard(&mut p, Now::Waiting, 0.75);
    assert_eq!(does(&mut p, "v.currentTime + said()"), "20.5waiting");
    does(&mut p, "b.appendBuffer(far)");
    assert_eq!(does(&mut p, "said() + v.seeking"), "seeked canplayfalse");
    assert_eq!(does(&mut p, "ranges(b.buffered)"), "0.00-4.00,20.00-22.00");
}

#[test]
fn a_film_that_is_stopped_for_a_moment_goes_on_from_where_the_program_has_it() {
    let mut p = begun();
    does(&mut p, "b.appendBuffer(front)");
    does(&mut p, "film.duration = 30; b.appendBuffer(one)");
    does(&mut p, "v.play()");
    let all = p.asks().into_iter();
    let node = { all }.find_map(|a| match a {
        Ask::Sound(Sound::Stream {
            node,
            what: Stream::Play(_),
        }) => Some(node.raw()),
        _ => None,
    });
    let node = node.expect("it was to be played");
    let heard = |p: &mut LivePage, now, at| {
        p.heard(
            node,
            Heard {
                now,
                at,
                length: None,
            },
        );
        p.run(Duration::from_millis(10));
    };
    heard(&mut p, Now::Playing, 1.0);
    // The page is busy for a while and hears nothing.
    does(&mut p, "v.muted = true");
    let later = p.now() + Duration::from_millis(1500);
    crate::page::page(&mut p.vm).tasks.skip_to(later);
    let time: f64 = does(&mut p, "v.currentTime").parse().expect("a number");
    assert!((2.4..3.0).contains(&time), "{time}");
    p.asks();
    does(&mut p, "said(); v.pause(); v.play()");
    let all: Vec<Sound> = p
        .asks()
        .into_iter()
        .filter_map(|a| match a {
            Ask::Sound(s) if !matches!(s, Sound::Tone { .. }) => Some(s),
            _ => None,
        })
        .collect();
    assert!(
        matches!(all[..], [Sound::Pause(_), Sound::GoOn(_)]),
        "{all:?}"
    );
    // The answer to the first is late, and stops nothing any more.
    heard(&mut p, Now::Paused, 2.7);
    heard(&mut p, Now::Playing, 2.7);
    assert_eq!(
        does(&mut p, "said() + v.paused"),
        "play waiting playingfalse"
    );
    // One that nobody on the page has asked for does.
    heard(&mut p, Now::Paused, 3.0);
    assert_eq!(does(&mut p, "v.paused + ' ' + v.currentTime"), "true 3");
}

#[test]
fn what_is_removed_or_replaced_goes_from_the_program_too() {
    let mut p = begun();
    does(&mut p, "b.appendBuffer(front)");
    does(&mut p, "film.duration = 60; b.appendBuffer(one)");
    does(&mut p, "b.appendBuffer(two)");
    asked(&mut p);
    // The rest of a run is of no use without its first picture.
    does(&mut p, "b.remove(1, 2)");
    assert_eq!(does(&mut p, "ranges(b.buffered)"), "0.00-1.00,4.00-8.00");
    let all = asked(&mut p);
    let [Stream::Cut { from, to, .. }] = all[..] else {
        panic!("{all:?}");
    };
    assert_eq!((from, to), (1_000_000_000, 3_960_000_000));
    // The same time again, and then one that begins elsewhere.
    does(&mut p, "b.appendBuffer(two)");
    let all = asked(&mut p);
    // The very first picture is replaced as well, or it would be there twice.
    let [Stream::Cut { from, .. }, Stream::Samples { samples, .. }] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!((*from, samples[0].decoded), (4_000_000_000, 4_000_000_000));
    does(&mut p, "b.timestampOffset = 10; b.appendBuffer(one)");
    assert_eq!(
        does(&mut p, "ranges(b.buffered)"),
        "0.00-1.00,4.00-8.00,10.00-14.00"
    );
    does(&mut p, "film.removeSourceBuffer(b)");
    assert!(matches!(asked(&mut p)[..], [.., Stream::Gone(_)]));
    assert_eq!(does(&mut p, "film.sourceBuffers.length"), "0");
}

#[test]
fn a_script_is_told_what_it_may_not_do() {
    let mut p = begun();
    let refused = |p: &mut LivePage, js: &str| {
        does(
            p,
            &format!("(() => {{ try {{ {js}; return 'fine' }} catch (e) {{ return e.name }} }})()"),
        )
    };
    does(&mut p, "0");
    let twice = "b.appendBuffer(front); b.appendBuffer(front)";
    assert_eq!(refused(&mut p, twice), "InvalidStateError");
    let kind = "film.addSourceBuffer('video/webm; codecs=vp9')";
    assert_eq!(refused(&mut p, kind), "NotSupportedError");
    assert_eq!(
        refused(&mut p, "new MediaSource().endOfStream()"),
        "InvalidStateError"
    );
    assert_eq!(refused(&mut p, "film.duration = -1"), "TypeError");
    let says = "['video/mp4; codecs=\"avc1.4d401f, mp4a.40.2\"', 'video/mp4; codecs=\"avc1.4d401f\"; width=99999',
        'video/mp4; codecs=\"avc1.4d401f\"; eotf=strobe', 'text/plain'].map(k => +MediaSource.isTypeSupported(k)).join()";
    assert_eq!(does(&mut p, says), "1,0,0,0");
    assert_eq!(
        does(
            &mut p,
            "film.sourceBuffers.length + '' + (film.sourceBuffers[0] === b)"
        ),
        "1true"
    );
}

#[test]
fn a_piece_that_is_broken_ends_the_film_and_a_new_address_begins_another() {
    let mut p = begun();
    does(&mut p, "said(); b.onerror = () => log.push('broken'); b.appendBuffer(new Uint8Array(40).fill(1).fill(0, 0, 8))");
    assert_eq!(does(&mut p, "said() + v.error.code"), "broken over error4");
    does(&mut p, "film = new MediaSource(); film.onsourceopen = () => log.push('open'); v.src = URL.createObjectURL(film)");
    assert_eq!(
        does(&mut p, "said() + film.readyState"),
        "emptied closed loadstart openopen"
    );
}
