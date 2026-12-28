use super::at;
use crate::judge::Reading;
use crate::piece::Rect;
use crate::policy::{framing, shares, target, Awaited, Standing, Target, Verdict, LEAST};
use crate::scene::{self, Scene};

fn window(id: u64, share: f64) -> Standing {
    Standing {
        id,
        share,
        ..Standing::default()
    }
}

#[test]
fn a_window_with_the_screen_to_itself_is_read_without_a_click() {
    let windows = [window(1, 0.95), window(2, 0.05)];
    assert_eq!(
        target(&windows, None, None, |_| Reading::Yes),
        Target::Window(1)
    );
}

#[test]
fn several_things_on_the_screen_are_the_desktop_until_one_is_chosen() {
    let windows = [window(1, 0.5), window(2, 0.5)];
    assert_eq!(
        target(&windows, None, None, |_| Reading::Yes),
        Target::Desktop
    );
    assert_eq!(
        target(&windows, Some(1), None, |_| Reading::Yes),
        Target::Window(1)
    );
}

#[test]
fn what_could_be_either_or_is_not_reading_stays_the_desktop() {
    let alone = [window(1, 0.95)];
    assert_eq!(
        target(&alone, Some(1), None, |_| Reading::Unsure),
        Target::Desktop
    );
    let windows = [window(1, 0.5), window(2, 0.5)];
    assert_eq!(
        target(&windows, Some(1), None, |_| Reading::No),
        Target::Desktop
    );
    assert_eq!(target(&[], None, None, |_| Reading::Yes), Target::Nothing);
}

#[test]
fn a_window_picked_on_the_reader_is_shown_wherever_it_stands() {
    let windows = [window(1, 0.5), window(2, 0.5)];
    assert_eq!(
        target(&windows, Some(1), Some(2), |_| Reading::No),
        Target::Window(2)
    );
    assert_eq!(
        target(&windows, None, Some(9), |_| Reading::Yes),
        Target::Desktop
    );
}

#[test]
fn a_window_is_worth_only_what_shows_of_it() {
    let screen = at(0.0, 0.0, 1000.0, 1000.0);
    let left = at(0.0, 0.0, 500.0, 1000.0);
    assert_eq!(shares(&[left, screen], screen), [0.5, 0.5]);
}

#[test]
fn a_window_with_nothing_to_read_is_asked_again_less_and_less_often() {
    let mut verdict = Verdict::default();
    let mut asked = Vec::new();
    for second in 0..300_u16 {
        if verdict.is_open(f64::from(second)) {
            asked.push(second);
            verdict.settle(Reading::No, f64::from(second));
        }
    }
    assert_eq!(asked, [0, 2, 6, 14, 30, 62, 126, 190, 254]);
    verdict.settle(Reading::Yes, 300.0);
    assert!(!verdict.is_open(9000.0));
}

const SCREEN: Rect = Rect::new(1512.0, 982.0, 1512.0, 982.0);

#[test]
fn the_empty_screen_round_a_window_is_left_out() {
    let window = at(1600.0, 1100.0, 900.0, 600.0);
    assert_eq!(framing(&[window], SCREEN), at(1592.0, 1092.0, 916.0, 616.0));
}

#[test]
fn a_tall_window_is_shown_with_the_screen_beside_it() {
    let window = at(1520.0, 990.0, 500.0, 960.0);
    let area = framing(&[window], SCREEN);
    assert_eq!(area.with(&window), area);
    assert_eq!(SCREEN.with(&area), SCREEN);
    assert!(area.width >= area.height * 1.29);
}

#[test]
fn windows_partly_off_the_screen_are_cut_at_its_edge() {
    let windows = [
        at(1300.0, 900.0, 700.0, 700.0),
        at(2400.0, 1500.0, 900.0, 700.0),
    ];
    assert_eq!(framing(&windows, SCREEN), SCREEN);
    assert_eq!(framing(&[], SCREEN), SCREEN);
}

#[test]
fn a_link_is_read_in_the_window_that_takes_its_name() {
    let named = |id: u64, title: &str| Standing {
        title: title.to_owned(),
        ..window(id, 0.4)
    };
    let link = Awaited::new(
        &[
            named(1, "The page"),
            named(2, "Another"),
            named(3, "A letter"),
        ],
        Some(1),
    );
    let opened = |windows: &[Standing]| link.opened(windows, |window| window.id != 3);
    assert_eq!(opened(&[named(2, "Another"), named(1, "The page")]), None);
    assert_eq!(
        opened(&[named(2, "Another"), named(1, "The link")]),
        Some(1)
    );
    assert_eq!(
        opened(&[named(4, "The link"), named(1, "The page")]),
        Some(4)
    );
    assert_eq!(
        opened(&[named(2, "The link"), named(1, "The page")]),
        Some(2)
    );
    // A letter being written in a program that is no browser.
    assert_eq!(
        opened(&[named(3, "Another letter"), named(1, "The page")]),
        None
    );
}

#[test]
fn a_private_window_is_known_by_its_name_and_a_page_about_one_is_not() {
    for title in [
        "New Tab - Google Chrome (Incognito)",
        "Wikipedia \u{2014} Mozilla Firefox Private Browsing",
        "Mozilla Firefox Private Browsing",
        "Example - [InPrivate] - Microsoft\u{200b} Edge",
        "Example - Brave (Private)",
    ] {
        assert!(scene::is_private(title), "{title}");
    }
    for title in [
        "Private browsing - Wikipedia - Google Chrome",
        "Incognito",
        "A private letter \u{2014} Mozilla Firefox",
        "",
    ] {
        assert!(!scene::is_private(title), "{title}");
    }
}

#[test]
fn programs_that_hold_secrets_are_known_by_any_name_they_go_by() {
    for name in [
        "KeePassXC",
        "org.keepassxc.KeePassXC",
        "1Password",
        "org.gnome.seahorse.Application",
        "Signal",
    ] {
        assert!(scene::is_secret(name), "{name}");
    }
    assert!(!scene::is_secret("Secretary") && !scene::is_secret("org.gnome.Evince"));
    assert!(scene::is_worked_in("Gnome-terminal") && !scene::is_worked_in("firefox"));
}

#[test]
fn a_small_window_over_another_of_the_same_program_is_part_of_it() {
    let standing = |id: u64, program: u32, frame: Rect| Standing {
        program,
        frame,
        ..window(id, 0.0)
    };
    let screen = at(0.0, 0.0, 1000.0, 800.0);
    let offer = standing(1, 7, at(700.0, 50.0, 200.0, 100.0));
    let page = standing(2, 7, screen);
    let scene = Scene::new(vec![offer, page], &[screen], |_| false);
    assert_eq!(scene.windows.len(), 1);
    assert_eq!(scene.window_at(750.0, 80.0), Some(2));
    assert!((scene.windows[0].share - 1.0).abs() < f64::EPSILON);
    // Something that may not be shown is still in front of what it is over.
    let secret = standing(3, 8, at(0.0, 0.0, 500.0, 800.0));
    let scene = Scene::new(vec![secret, standing(2, 7, screen)], &[screen], |window| {
        window.id == 3
    });
    assert_eq!(scene.window_at(10.0, 10.0), None);
    assert!((scene.windows[0].share - 0.5).abs() < f64::EPSILON);
}

#[test]
fn where_only_the_window_in_use_is_known_the_others_are_still_offered() {
    let windows = || vec![window(1, 0.0), window(2, 0.0), window(3, 0.0)];
    let scene = Scene::of_one(windows(), |window| window.id == 2);
    let ids: Vec<u64> = scene.windows.iter().map(|window| window.id).collect();
    assert_eq!(ids, [1, 3]);
    assert!((scene.windows[0].share - 1.0).abs() < f64::EPSILON);
    assert!(scene.windows[1].share.abs() < f64::EPSILON);
    // One that may not be read is in use, and what is behind it is not.
    let scene = Scene::of_one(windows(), |window| window.id == 1);
    assert!(scene.windows.iter().all(|window| window.share < LEAST));
}

#[test]
fn a_title_loses_the_name_of_its_program_and_no_more() {
    let is_own = |last: &str| last == "Mozilla Firefox";
    assert_eq!(
        scene::without_program("Heron - Wikipedia \u{2014} Mozilla Firefox", is_own),
        "Heron - Wikipedia"
    );
    for title in [
        "Heron - Wikipedia",
        "Mozilla Firefox",
        " - Mozilla Firefox",
        "",
    ] {
        assert_eq!(scene::without_program(title, is_own), title);
    }
    assert_eq!(
        scene::without_folder("*notes.txt (~/Documents)"),
        "notes.txt"
    );
    assert_eq!(scene::without_folder("Heron (bird)"), "Heron (bird)");
}
