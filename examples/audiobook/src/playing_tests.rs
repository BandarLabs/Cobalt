//! The player as it is drawn: that everything on it has room of its own and
//! can be tapped, on every reader there is.
use super::super::plan::tests::rooms;
use super::super::Book;
use super::*;
use kobo_sdk::{
    AppRunner, AudioChapter, AudioDetail, AudioPlaybackState, AudioSource, DeviceRequest,
    DeviceResult, DisplayMetrics, KoboApp, TextScale, CLARA_BW_METRICS,
};

const NIGHT: &str = "0/Audiobooks/night.m4b";
const EVERYTHING: [&str; 11] = [
    PLAY,
    BACK,
    FORWARD,
    CHAPTER_BACK,
    CHAPTER_FORWARD,
    QUIETER,
    LOUDER,
    SPEED,
    SLEEP,
    CHAPTERS,
    OUTPUT,
];

fn apart(one: Part, other: Part) -> bool {
    one.x + one.width <= other.x
        || other.x + other.width <= one.x
        || one.y + one.height <= other.y
        || other.y + other.height <= one.y
}

fn sheet(chapters: bool) -> Sheet {
    Sheet {
        said: Said {
            volume: Some("70%".to_owned()),
            ..Said::default()
        },
        place: Some((60_000, 7_200_000)),
        playing: true,
        chapters,
        speed: "1.0×".to_owned(),
    }
}

#[test]
fn everything_on_the_player_has_room_of_its_own_on_every_reader() {
    for bar in rooms() {
        // The rooms are those of a place on the bar; a book has the whole
        // panel under its title.
        let room = Room {
            height: bar.height + bar.width * 45 / 1072,
            ..bar
        };
        for (notice, chapters) in [(false, true), (true, true), (true, false)] {
            let at = Layout::of(room, notice);
            let words = Part::new(EDGE, at.words, 10, WORDS + if notice { NOTICE } else { 0 });
            assert!(at.cover.y >= 8 && at.cover.width >= 260, "{room:?} {at:?}");
            assert!(at.cover.y + at.cover.height <= at.words, "{at:?}");
            assert!(words.y + words.height <= at.controls - REACH, "{at:?}");
            let deepest = room.down() - EDGE - 1;
            let all = controls(room, deepest, &at, &sheet(chapters));
            for (nth, (one, name)) in all.iter().enumerate() {
                assert!(
                    one.x >= 0
                        && one.x + one.width <= room.across
                        && one.y >= at.words
                        && one.y + one.height <= deepest,
                    "{name} is off the page: {one:?} in {room:?}"
                );
                assert!(one.height >= 70, "{name} is hard to tap: {one:?}");
                for (other, its_name) in &all[..nth] {
                    assert!(apart(*one, *other), "{name} is on {its_name} in {room:?}");
                }
            }
        }
    }
}

/// A book of two chapters, loaded and playing its second.
fn listening(metrics: DisplayMetrics) -> (AppRunner<Audiobook>, Context, Audiobook) {
    let runner = AppRunner::with_metrics(Audiobook::default(), metrics);
    let mut context = runner.context();
    let mut app = Audiobook {
        library: Some(vec![Book {
            id: NIGHT.to_owned(),
            title: "Night".to_owned(),
            ..Book::default()
        }]),
        pages: vec![vec![0]],
        ..Audiobook::default()
    };
    app.shelf.drawn_in_tests = true;
    app.play(&mut context, 0);
    let source = AudioSource::Library(NIGHT.to_owned());
    hear(
        &mut app,
        &mut context,
        DeviceRequest::LoadAudio { source },
        AudioPlaybackState::Ready,
        0,
    );
    let chapter = |start_ms, title: &str| AudioChapter {
        start_ms,
        title: title.to_owned(),
    };
    app.on_device_result(
        &mut context,
        DeviceRequest::ReadAudioDetail,
        DeviceResult::AudioDetail(AudioDetail {
            title: "Night".to_owned(),
            author: "Ada Example".to_owned(),
            duration_ms: 7_200_000,
            chapters: vec![chapter(0, "Dusk"), chapter(3_600_000, "Midnight")],
            ..AudioDetail::default()
        }),
    );
    hear(
        &mut app,
        &mut context,
        DeviceRequest::ReadAudio,
        AudioPlaybackState::Playing,
        4_000_000,
    );
    (runner, context, app)
}

fn hear(
    app: &mut Audiobook,
    context: &mut Context,
    request: DeviceRequest,
    state: AudioPlaybackState,
    position_ms: u32,
) {
    let heard = DeviceResult::Audio {
        available: true,
        state,
        position_ms,
        duration_ms: 7_200_000,
        volume: 70,
    };
    app.on_device_result(context, request, heard);
}

/// What a tap in the middle of each thing on the screen does.
fn answers(screen: &Screen, metrics: &DisplayMetrics) -> Vec<ActionId> {
    let layout = screen.layout_with(metrics, &kobo_sdk::Chrome::measuring(true));
    layout
        .nodes
        .iter()
        .filter_map(|node| {
            let at = node.rect;
            layout.hit_test(at.x + at.width / 2, at.y + at.height / 2)
        })
        .collect()
}

#[test]
fn every_control_of_the_player_answers_a_tap_where_it_is_drawn() {
    let (_runner, mut context, mut app) = listening(CLARA_BW_METRICS);
    let screen = app.drawn_player(&mut context).expect("a drawn page");
    let answers = answers(&screen, &context.metrics());
    for name in EVERYTHING {
        assert!(answers.contains(&action_id(name)), "{name} is lost");
    }
    for step in 0..SEEK_STEPS {
        assert!(answers.contains(&action_id(&seek_action(step))), "{step}");
    }
}

#[test]
fn the_drawn_player_says_what_the_player_says() {
    let (_runner, _context, app) = listening(CLARA_BW_METRICS);
    let player = app.player.as_ref().expect("a player");
    let said = Said::on(&player.screen()).expect("the player's own screen");
    assert_eq!(
        (said.title.as_str(), said.author.as_str()),
        ("Night", "Ada Example")
    );
    assert!(said
        .chapter
        .is_some_and(|chapter| chapter.contains("Midnight")));
    assert_eq!(said.volume.as_deref(), Some("70%"));
    assert_eq!(said.position, "1:06:40 of 2:00:00");
    assert!(!said.output.is_empty());
    assert!(Said::on(&ScreenBuilder::new("audio-chapters").build()).is_none());
}

#[test]
fn a_tap_on_the_line_of_the_player_goes_there_in_the_book() {
    let (_runner, mut context, mut app) = listening(CLARA_BW_METRICS);
    drop(context.take_commands());
    app.on_action(&mut context, action_id(&seek_action(0)));
    let asked = format!("{:?}", context.take_commands());
    assert!(asked.contains("SeekAudio"), "{asked}");
    assert_eq!(app.stage, Stage::Player);
}

#[test]
fn the_player_is_not_drawn_again_for_every_second_that_plays() {
    let (_runner, mut context, mut app) = listening(CLARA_BW_METRICS);
    app.show(&mut context);
    let mut drawn = |app: &mut Audiobook, state, at| {
        drop(context.take_commands());
        hear(app, &mut context, DeviceRequest::ReadAudio, state, at);
        app.show(&mut context);
        context
            .take_commands()
            .iter()
            .any(|command| matches!(command, kobo_sdk::Command::PutPicture { .. }))
    };
    assert!(!drawn(&mut app, AudioPlaybackState::Playing, 4_010_000));
    assert!(drawn(&mut app, AudioPlaybackState::Playing, 4_045_000));
}

#[test]
fn an_owner_who_reads_at_a_large_size_or_sideways_has_the_player_laid_out() {
    let large = DisplayMetrics {
        text_scale: TextScale::ExtraLarge,
        ..CLARA_BW_METRICS
    };
    let sideways = DisplayMetrics {
        width: CLARA_BW_METRICS.height,
        height: CLARA_BW_METRICS.width,
        ..CLARA_BW_METRICS
    };
    for metrics in [large, sideways] {
        let (_, mut context, mut app) = listening(metrics);
        assert!(app.drawn_player(&mut context).is_none());
    }
}
