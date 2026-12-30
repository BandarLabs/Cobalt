use super::{address, can_play, Heard, Now, Sound};
use crate::ask::Ask;
use crate::net::Offline;
use crate::shell::{set_shell, Shell};
use crate::{LivePage, Options};
use kobo_paint::scene::Item;
use std::rc::Rc;
use std::time::Duration;

struct Loud;
impl Shell for Loud {
    fn sound(&mut self) -> bool {
        true
    }
}

const START: &str = "<!DOCTYPE html><title>A page</title><script>
    var log = [];
    const watch = a => {
        for (const k of ['play', 'playing', 'waiting', 'pause', 'ended', 'error', 'timeupdate',
            'durationchange', 'loadedmetadata', 'canplay', 'suspend', 'seeked', 'stalled'])
            a.addEventListener(k, () => log.push(k));
        return a;
    };
    const said = () => { const all = log.join(); log = []; return all; };
</script>";

fn open(html: &str) -> LivePage {
    let options = Options {
        width: 536,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Offline::new()));
    set_shell(&mut p.vm, Box::new(Loud));
    p.read(START);
    p.read(html);
    p.end();
    p.run(Duration::from_secs(1));
    p
}
#[track_caller]
fn says(p: &mut LivePage, script: &str, want: &str) {
    assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
    p.run(Duration::from_millis(100));
}
fn does(p: &mut LivePage, script: &str) {
    p.eval(script).expect("a script");
    p.run(Duration::from_millis(100));
}
fn sounds(p: &mut LivePage) -> Vec<Sound> {
    let of = |a| match a {
        Ask::Sound(s) => Some(s),
        _ => None,
    };
    p.asks().into_iter().filter_map(of).collect()
}
fn tell(p: &mut LivePage, node: u32, now: Now, at: f64, length: Option<f64>) {
    p.heard(node, Heard { now, at, length });
    p.run(Duration::from_millis(100));
}
/// Taps whatever can be tapped at this place among all that can.
fn tap(p: &mut LivePage, nth: usize) {
    let scene = p.scene().expect("a page");
    let node = scene.targets[nth].node;
    assert!(p.tap(node));
    p.run(Duration::from_millis(100));
}
fn play_of(all: &[Sound]) -> (u32, String, String, f64) {
    match all {
        [Sound::Play {
            node,
            url,
            title,
            from,
        }, ..] => (node.raw(), url.clone(), title.clone(), *from),
        other => panic!("{other:?}"),
    }
}

const BUTTON: &str = "<button onclick='go()'>Play</button>";

#[test]
fn what_can_be_played_is_said_truthfully() {
    for (kind, answer) in [
        ("audio/mpeg", "probably"),
        ("Audio/MPEG; codecs=\"mp3\"", "probably"),
        ("audio/mp4", "maybe"),
        ("audio/mp4; codecs=\"mp4a.40.2\"", "probably"),
        ("audio/mp4; codecs=\"mp4a.40.5\"", ""),
        ("audio/mp4; codecs=\"mp4a.40.2, ec-3\"", ""),
        ("audio/ogg; codecs=opus", "probably"),
        ("audio/ogg", "maybe"),
        ("audio/flac", "probably"),
        ("audio/wav", "maybe"),
        ("audio/webm; codecs=opus", ""),
        ("application/vnd.apple.mpegurl", ""),
        ("audio/mpegurl", ""),
        ("video/mp4", ""),
        ("", ""),
        ("mp3", ""),
    ] {
        assert_eq!(can_play(kind), answer, "{kind}");
    }
    let mut p = open("");
    says(&mut p, "new Audio().canPlayType('audio/mpeg')", "probably");
    says(
        &mut p,
        "document.createElement('video').canPlayType('audio/mpeg')",
        "",
    );
}

#[test]
fn an_address_is_asked_for_safely_and_may_say_where_to_begin() {
    let of = |url: &str| address(url).map(|(url, from)| (url, from as u32));
    let safe = "https://a.test/b.mp3?c=1";
    assert_eq!(of("http://a.test/b.mp3?c=1"), Some((safe.into(), 0)));
    assert_eq!(of("http://a.test:80/b.mp3?c=1"), Some((safe.into(), 0)));
    let timed = format!("{safe}#t=1:30,100");
    assert_eq!(of(&timed), Some((safe.into(), 90)));
    assert_eq!(of(&format!("{safe}#t=npt:12.5")), Some((safe.into(), 12)));
    for none in [
        "https://a.test/live.m3u8?x=1",
        "https://a.test/listen.pls",
        "data:audio/wav;base64,AAAA",
        "blob:https://a.test/1",
    ] {
        assert_eq!(of(none), None, "{none}");
    }
}

#[test]
fn a_page_is_told_that_its_sound_is_there_but_nothing_of_it_is_asked_for() {
    let mut p = open("<audio id=a controls src='b.mp3'></audio>");
    says(
        &mut p,
        "[a.networkState, a.readyState, a.paused, a.duration, a.currentSrc, a.error].join()",
        "1,0,true,NaN,https://example.com/a/b.mp3,",
    );
    assert!(sounds(&mut p).is_empty());
}

#[test]
fn a_tap_on_the_bar_plays_and_every_later_one_leads_back_to_the_player() {
    let mut p = open(
        "<figure><audio id=a controls src='b.mp3'></audio>
        <figcaption>The  first talk</figcaption></figure><script>watch(a)</script>",
    );
    tap(&mut p, 0);
    let all = sounds(&mut p);
    let (node, url, title, from) = play_of(&all);
    assert_eq!(url, "https://example.com/a/b.mp3");
    assert_eq!((title.as_str(), from), ("The first talk", 0.0));
    assert!(matches!(all[1], Sound::Open(_)));
    says(&mut p, "said() + a.paused", "suspend,play,waitingfalse");
    tell(&mut p, node, Now::Playing, 1.0, Some(60.0));
    tap(&mut p, 0);
    assert!(matches!(sounds(&mut p)[..], [Sound::Open(_)]));
    says(&mut p, "a.paused", "false");
}

#[test]
fn a_page_with_a_button_of_its_own_hears_how_its_sound_is_doing() {
    let mut p = open(&format!(
        "{BUTTON}<script>
        var a = watch(new Audio('b.mp3')), kept = '';
        a.title = 'Two';
        const go = () => a.play().then(() => kept = 'kept', e => kept = e.name);
        </script>"
    ));
    says(&mut p, "said()", "suspend");
    tap(&mut p, 0);
    let (node, _, title, _) = play_of(&sounds(&mut p));
    assert_eq!(title, "Two");
    says(&mut p, "said() + kept", "play,waiting");
    tell(&mut p, node, Now::Waiting, 0.0, None);
    says(&mut p, "said() + kept", "");
    tell(&mut p, node, Now::Playing, 0.5, Some(60.0));
    says(
        &mut p,
        "said() + kept",
        "durationchange,loadedmetadata,canplay,playing,timeupdatekept",
    );
    says(
        &mut p,
        "[a.duration, a.currentTime.toFixed(1), a.readyState, a.seekable.end(0)].join()",
        "60,0.5,4,60",
    );
    // The network falls behind and comes back.
    tell(&mut p, node, Now::Waiting, 7.0, Some(60.0));
    tell(&mut p, node, Now::Playing, 8.0, Some(60.0));
    says(&mut p, "said()", "waiting,playing,timeupdate");
    // Paused in the player, and gone on with from the page.
    tell(&mut p, node, Now::Paused, 9.0, Some(60.0));
    says(&mut p, "said() + a.paused", "pause,timeupdatetrue");
    tap(&mut p, 0);
    assert_eq!(play_of(&sounds(&mut p)).3, 9.0);
    does(&mut p, "a.pause()");
    assert!(matches!(sounds(&mut p)[..], [Sound::Pause(_)]));
    does(&mut p, "said(); a.currentTime = 100");
    assert!(matches!(sounds(&mut p)[..], [Sound::Seek(_, to)] if to == 60.0));
    says(&mut p, "said()", "timeupdate,seeked");
}

#[test]
fn a_page_starts_no_sound_by_itself_but_the_next_of_a_list_follows() {
    let mut p = open(&format!(
        "{BUTTON}<script>
        var a = watch(new Audio('1.mp3')), said_no = '';
        const go = () => a.play().catch(e => said_no = e.name);
        a.onended = () => {{ a.src = '2.mp3'; a.play(); }};
        go();
        </script>"
    ));
    says(&mut p, "said_no + a.paused", "NotAllowedErrortrue");
    assert!(sounds(&mut p).is_empty());
    tap(&mut p, 0);
    let (node, ..) = play_of(&sounds(&mut p));
    tell(&mut p, node, Now::Playing, 1.0, Some(5.0));
    says(&mut p, "said(); a.ended", "false");
    tell(&mut p, node, Now::Ended, 4.9, Some(5.0));
    says(&mut p, "said().slice(0, 22)", "timeupdate,pause,ended");
    let all = sounds(&mut p);
    let next = all.iter().any(|s| {
        matches!(s, Sound::Play { url, from, .. }
        if url.ends_with("/2.mp3") && *from == 0.0)
    });
    assert!(next, "{all:?}");
}

#[test]
fn only_one_sound_is_heard_at_a_time() {
    let mut p = open(
        "<audio id=a controls src=1.mp3></audio><p>
        <audio id=b controls src=2.mp3></audio>",
    );
    tap(&mut p, 0);
    let (first, ..) = play_of(&sounds(&mut p));
    tell(&mut p, first, Now::Playing, 1.0, Some(5.0));
    tap(&mut p, 1);
    let (second, url, ..) = play_of(&sounds(&mut p));
    assert!(url.ends_with("/2.mp3") && first != second);
    says(&mut p, "[a.paused, b.paused].join()", "true,false");
    // What is still said of the first is no news.
    tell(&mut p, first, Now::Playing, 2.0, Some(5.0));
    says(
        &mut p,
        "[a.paused, a.currentTime.toFixed(1)].join()",
        "true,1.0",
    );
    // Taken out of the page it falls silent.
    does(&mut p, "b.remove()");
    assert!(matches!(sounds(&mut p)[..], [Sound::Pause(n)] if n.raw() == second));
}

#[test]
fn a_sound_that_is_moved_to_another_place_of_its_page_goes_on() {
    let mut p =
        open("<div id=small><audio id=a controls src=1.mp3></audio></div><div id=large></div>");
    tap(&mut p, 0);
    let (node, ..) = play_of(&sounds(&mut p));
    tell(&mut p, node, Now::Playing, 1.0, Some(5.0));
    does(
        &mut p,
        "window.it = watch(a); said(); small.remove(); large.append(it)",
    );
    assert!(sounds(&mut p).is_empty(), "it was told to do something");
    says(&mut p, "said() + a.paused", "false");
    does(&mut p, "large.remove()");
    assert!(matches!(sounds(&mut p)[..], [Sound::Pause(_)]));
    says(&mut p, "said() + it.paused", "pausetrue");
}

#[test]
fn the_first_source_that_can_be_played_is_taken_and_the_next_when_it_is_no_sound_after_all() {
    let mut p = open(
        "<audio id=a controls>
        <source src=1.webm type='audio/webm'>
        <source src=1.m3u8>
        <source src=1.ogg type='audio/ogg'>
        <source src=1.mp3 type='audio/mpeg'></audio><script>watch(a)</script>",
    );
    says(&mut p, "a.currentSrc", "https://example.com/a/1.ogg");
    tap(&mut p, 0);
    let (node, ..) = play_of(&sounds(&mut p));
    tell(&mut p, node, Now::Unplayable, 0.0, None);
    let (_, url, ..) = play_of(&sounds(&mut p));
    assert_eq!(url, "https://example.com/a/1.mp3");
    does(&mut p, "said()");
    tell(&mut p, node, Now::Unplayable, 0.0, None);
    says(
        &mut p,
        "[a.paused, a.error.code, a.networkState].join()",
        "true,4,3",
    );
    says(&mut p, "said()", "error,pause");
}

#[test]
fn a_sound_that_the_network_lost_can_be_asked_for_again() {
    let mut p = open("<audio id=a controls src=1.mp3></audio><script>watch(a)</script>");
    tap(&mut p, 0);
    let (node, ..) = play_of(&sounds(&mut p));
    tell(&mut p, node, Now::Playing, 30.0, Some(60.0));
    does(&mut p, "said()");
    tell(&mut p, node, Now::Lost, 30.0, Some(60.0));
    says(
        &mut p,
        "said() + a.paused + a.error",
        "stalled,pausetruenull",
    );
    tap(&mut p, 0);
    assert_eq!(play_of(&sounds(&mut p)).3, 30.0);
}

#[test]
fn a_station_has_no_end_and_no_place_to_go_to() {
    let mut p = open("<audio id=a controls src='http://radio.test/live'></audio>");
    tap(&mut p, 0);
    let (node, url, ..) = play_of(&sounds(&mut p));
    assert_eq!(url, "https://radio.test/live");
    tell(&mut p, node, Now::Playing, 5.0, Some(f64::INFINITY));
    says(
        &mut p,
        "[a.duration, a.seekable.length, a.readyState].join()",
        "Infinity,0,4",
    );
    does(&mut p, "a.currentTime = 100");
    assert!(sounds(&mut p).is_empty());
}

#[test]
fn the_bar_is_as_large_as_people_know_it_and_changes_its_sign_while_it_plays() {
    let mut p = open("<audio controls src=1.mp3 title='A talk'></audio><audio src=2.mp3></audio>");
    let bar = |p: &mut LivePage| {
        let s = p.scene().expect("a page");
        assert_eq!(s.targets.len(), 1);
        assert_eq!(s.targets[0].rect.size, [300.0, 54.0]);
        let signs = s.items.iter().filter(|i| matches!(i, Item::Drawing { .. }));
        let fills = s.items.iter().filter(|i| matches!(i, Item::Fill { .. }));
        (signs.count(), fills.count())
    };
    assert_eq!(bar(&mut p), (1, 1));
    let before = p.page().dom.version;
    tap(&mut p, 0);
    assert_ne!(p.page().dom.version, before);
    assert_eq!(bar(&mut p), (0, 4));
    // How far it has come is no reason to show the page again.
    let (node, ..) = play_of(&sounds(&mut p));
    tell(&mut p, node, Now::Playing, 1.0, Some(60.0));
    let before = p.page().dom.version;
    tell(&mut p, node, Now::Playing, 11.0, Some(60.0));
    assert_eq!(p.page().dom.version, before);
    tell(&mut p, node, Now::Paused, 12.0, Some(60.0));
    assert_eq!(bar(&mut p), (1, 1));
}

#[test]
fn a_title_too_long_for_the_bar_is_never_cut_through_a_letter() {
    let long = "A long name that does not fit in here. ".repeat(9);
    let mut p = open(&format!(
        "<audio controls src=1.mp3 title='{long}'></audio>"
    ));
    let scene = p.scene().expect("a page");
    // Where text is cut at an edge, a layer does that.
    assert!(!scene.items.iter().any(|i| matches!(i, Item::Push(_))));
    let letters = |i: &Item| match i {
        Item::Text(run) => run.glyphs.len(),
        _ => 0,
    };
    let letters: usize = scene.items.iter().map(letters).sum();
    assert!((15..60).contains(&letters), "{letters}");
}

#[test]
fn a_program_that_plays_nothing_says_so_as_before() {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Offline::new()),
    );
    p.read("<audio id=a controls src=1.mp3></audio>");
    p.end();
    p.run(Duration::from_secs(1));
    says(
        &mut p,
        "[a.canPlayType('audio/mpeg'), a.error.code, a.networkState].join()",
        ",4,3",
    );
}

// ---- A program that shows films ----

struct Screen;
impl Shell for Screen {
    fn films(&mut self) -> bool {
        true
    }
}
fn open_films(html: &str) -> LivePage {
    let options = Options {
        width: 536,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Offline::new()));
    set_shell(&mut p.vm, Box::new(Screen));
    p.read(START);
    p.read(html);
    p.end();
    p.run(Duration::from_secs(1));
    p
}
fn holes(p: &mut LivePage) -> usize {
    use kobo_paint::scene::Brush;
    let scene = p.scene().expect("a page");
    let is_hole = |i: &&Item| {
        matches!(
            i,
            Item::Fill {
                brush: Brush::Film(..),
                ..
            }
        )
    };
    scene.items.iter().filter(is_hole).count()
}

#[test]
fn a_film_is_looked_at_first_and_takes_the_room_that_it_needs() {
    let mut p = open_films("<video id=v src='b.mp4' style='display:block'></video>");
    let all = sounds(&mut p);
    let [Sound::Load { node, url }, Sound::Tone { volume, rate, .. }] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!(url, "https://example.com/a/b.mp4");
    assert_eq!((*volume, *rate), (1.0, 1.0));
    let node = node.raw();
    assert_eq!(holes(&mut p), 0);
    p.film_is(node, [400, 200]);
    tell(&mut p, node, Now::Ready, 0.0, Some(9.0));
    says(
        &mut p,
        "[v.videoWidth, v.offsetWidth, v.offsetHeight, v.readyState, v.duration, v.paused].join()",
        "400,400,200,4,9,true",
    );
    assert_eq!(holes(&mut p), 1);
}

#[test]
fn a_silent_film_starts_by_itself_and_one_with_sound_waits_for_somebody() {
    let mut p = open_films("<video id=v autoplay muted src='b.mp4'></video>");
    assert!(matches!(
        sounds(&mut p)[..],
        [Sound::Play { .. }, Sound::Tone { muted: true, .. }]
    ));
    let mut p = open_films("<video id=v autoplay src='b.mp4'></video>");
    assert!(matches!(
        sounds(&mut p)[..],
        [Sound::Load { .. }, Sound::Tone { .. }]
    ));
    does(&mut p, "v.play().catch(e => log.push(e.name))");
    assert!(sounds(&mut p).is_empty());
    says(&mut p, "said().includes('NotAllowedError')", "true");
}

#[test]
fn several_films_run_side_by_side_and_each_is_as_loud_and_fast_as_its_page_says() {
    let mut p =
        open_films("<video id=v muted src='b.mp4'></video><video id=w muted src='c.mp4'></video>");
    let all = sounds(&mut p);
    let (v, w) = (all[0].node().raw(), all[2].node().raw());
    does(&mut p, "v.play(); w.play()");
    tell(&mut p, v, Now::Playing, 1.0, Some(9.0));
    tell(&mut p, w, Now::Playing, 2.0, Some(9.0));
    says(
        &mut p,
        "[v.paused, w.paused, v.currentTime.toFixed(1), w.currentTime.toFixed(1)].join()",
        "false,false,1.0,2.0",
    );
    sounds(&mut p);
    does(&mut p, "v.playbackRate = 2; v.volume = 0.5; w.pause()");
    let all = sounds(&mut p);
    assert!(
        matches!(all[..], [
        Sound::Tone { rate: 2.0, volume: 1.0, .. },
        Sound::Tone { volume: 0.5, .. },
        Sound::Pause(n),
    ] if n.raw() == w),
        "{all:?}"
    );
}

#[test]
fn a_picture_stands_for_a_film_until_it_is_started_with_its_button() {
    let mut p =
        open_films("<video id=v controls poster='p.png' src='b.mp4' width=400 height=200></video>");
    let node = sounds(&mut p)[0].node().raw();
    tell(&mut p, node, Now::Ready, 0.0, Some(9.0));
    assert_eq!(holes(&mut p), 0);
    tap(&mut p, 0);
    assert!(sounds(&mut p)
        .iter()
        .any(|s| matches!(s, Sound::Play { .. })));
    tell(&mut p, node, Now::Playing, 0.1, Some(9.0));
    assert_eq!(holes(&mut p), 1);
    // From here on the player's own controls are what is pressed.
    assert!(p.scene().expect("a page").targets.is_empty());
}

#[test]
fn a_program_without_films_is_asked_for_none() {
    let mut p = open("<video id=v autoplay muted src='b.mp4'></video>");
    assert!(sounds(&mut p).is_empty());
    says(&mut p, "v.canPlayType('video/mp4')", "");
    let mut p = open_films("<video id=v></video>");
    says(
        &mut p,
        "['video/mp4', 'video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"', 'video/webm',
          'application/vnd.apple.mpegurl'].map(k => v.canPlayType(k)).join()",
        "maybe,probably,,maybe",
    );
}
