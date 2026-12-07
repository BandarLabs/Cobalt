use super::{
    shortcut, title, unclaimed, Outcome, Preview, Running, Shortcut, Switcher, Unclaimed, BAR,
    CARD_IDS, GRACE_MILLIS, HOME, NAME, PICTURE,
};
use kobo_frame_plan::{FramePlanner, PanelWaveform};
use kobo_protocol::{Key, KeyModifiers, KeyPress};
use kobo_ui::{
    Chrome, DisplayMetrics, LandscapeTurn, Layout, NodeId, Orientation, PictureHandle, Pictures,
    Rect, Screen, Status, Surface, TextScale, TopBar, CLARA_BW_METRICS,
};
use std::sync::Arc;

const LAUNCHER: u64 = 1;
const DRAFT: u64 = 2;
const BOOKS: u64 = 3;
const TERMINAL: u64 = 4;

const ALT: KeyModifiers = KeyModifiers {
    alt: true,
    ..KeyModifiers::NONE
};
const COMMAND: KeyModifiers = KeyModifiers {
    command: true,
    ..KeyModifiers::NONE
};
const SHIFT: KeyModifiers = KeyModifiers {
    shift: true,
    ..KeyModifiers::NONE
};

/// A wider reader than the six inch one: eight inches at the same density.
const WIDE: DisplayMetrics = DisplayMetrics {
    width: 1404,
    height: 1872,
    pixels_per_inch: 300,
    text_scale: TextScale::Default,
};

fn app(id: u64, title: &str, used: u32) -> Running<u32> {
    Running {
        id,
        title: title.to_owned(),
        used,
        home: id == LAUNCHER,
        preview: None,
    }
}

fn pictured(mut app: Running<u32>, preview: Preview) -> Running<u32> {
    app.preview = Some(Arc::new(preview));
    app
}

/// A page of the panel's own shape with a band of ink across the top, so a
/// picture of it has something to show and a turned one can be told apart.
fn page(width: usize, height: usize) -> Surface {
    let mut surface = Surface::new(width, height);
    surface.fill_rect(
        Rect {
            x: 0,
            y: 0,
            width: i32::try_from(width).expect("a width"),
            height: 40,
        },
        kobo_ui::tone::INK,
    );
    surface
}

fn upright() -> Preview {
    Preview::of(
        &page(1072, 1448),
        Orientation::Portrait,
        LandscapeTurn::Clockwise,
    )
}

/// The launcher and `others` more, each used more recently than the one
/// before it, with the last of them in front.
fn several(others: usize) -> Vec<Running<u32>> {
    let names = ["Draft", "Books", "Terminal"];
    let mut running = vec![pictured(app(LAUNCHER, HOME, 0), upright())];
    for (index, name) in names.iter().take(others).enumerate() {
        let step = u32::try_from(index).expect("a small index");
        running.push(pictured(
            app(DRAFT + u64::from(step), name, 10 + step),
            upright(),
        ));
    }
    running
}

/// Names are measured and drawn in the runtime's own type, as the panel
/// draws them. Installed before anything is laid out, because the typeface
/// belongs to the process: a test elsewhere installing it between this
/// one's layout and its drawing would have the two disagree.
fn in_the_runtimes_type() {
    kobo_text::install(CLARA_BW_METRICS).expect("the runtime's fonts");
}

fn held_open(running: Vec<Running<u32>>, front: u64) -> Switcher {
    in_the_runtimes_type();
    let mut switcher = Switcher::open(running, front, false, 1_000).expect("a switcher");
    assert_eq!(switcher.tick(1_000 + GRACE_MILLIS, true), Outcome::Draw);
    switcher
}

fn tab(modifiers: KeyModifiers) -> KeyPress {
    KeyPress {
        key: Key::Tab,
        modifiers,
        repeat: false,
    }
}

fn arrow(key: Key) -> KeyPress {
    KeyPress {
        key,
        modifiers: ALT,
        repeat: false,
    }
}

fn chrome(screen: &Screen) -> Chrome {
    Chrome::for_screen(
        screen,
        true,
        Some(Status {
            clock: "10:30".to_owned(),
            marks: Vec::new(),
        }),
    )
}

fn laid_out(switcher: &Switcher, metrics: &DisplayMetrics) -> Layout {
    in_the_runtimes_type();
    let screen = switcher.screen(metrics);
    screen.layout_with(metrics, &chrome(&screen))
}

fn part(layout: &Layout, card: u32, part: u32) -> Rect {
    layout
        .nodes
        .iter()
        .find(|node| node.id == NodeId(card * CARD_IDS + part))
        .map(|node| node.rect)
        .expect("a part of a card")
}

fn drawn(switcher: &Switcher, metrics: &DisplayMetrics) -> Surface {
    let screen = switcher.screen(metrics);
    let mut surface = Surface::new(
        usize::try_from(metrics.width).expect("a width"),
        usize::try_from(metrics.height).expect("a height"),
    );
    kobo_ui::render_oriented_with_turn(
        &screen,
        metrics,
        &chrome(&screen),
        switcher,
        &mut surface,
        None,
        Orientation::Portrait,
        LandscapeTurn::Clockwise,
    );
    surface
}

#[test]
fn the_list_starts_with_the_application_in_front_and_ends_with_the_launcher() {
    let running = vec![
        app(LAUNCHER, HOME, 50),
        app(DRAFT, "Draft", 10),
        app(BOOKS, "Books", 30),
        app(TERMINAL, "Terminal", 20),
    ];
    let switcher = Switcher::open(running, DRAFT, false, 0).expect("a switcher");
    assert_eq!(
        switcher.ids().collect::<Vec<_>>(),
        [DRAFT, BOOKS, TERMINAL, LAUNCHER]
    );
    assert_eq!(switcher.front(), DRAFT);
}

#[test]
fn the_launcher_leads_the_list_when_it_is_the_one_in_front() {
    let running = vec![
        app(DRAFT, "Draft", 10),
        app(LAUNCHER, HOME, 5),
        app(BOOKS, "Books", 30),
    ];
    let switcher = Switcher::open(running, LAUNCHER, false, 0).expect("a switcher");
    assert_eq!(switcher.ids().collect::<Vec<_>>(), [LAUNCHER, BOOKS, DRAFT]);
}

#[test]
fn nothing_opens_when_the_launcher_is_all_that_is_running() {
    assert!(Switcher::open(vec![app(LAUNCHER, HOME, 0)], LAUNCHER, false, 0).is_none());
    assert!(Switcher::open(Vec::<Running<u32>>::new(), LAUNCHER, false, 0).is_none());
    // A host that names a front it is not running has lost track, and a
    // list drawn from that would offer the wrong thing first.
    assert!(Switcher::open(several(2), 99, false, 0).is_none());
}

#[test]
fn the_selection_starts_on_the_application_used_before_this_one() {
    let switcher = Switcher::open(several(3), TERMINAL, false, 0).expect("a switcher");
    assert_eq!(switcher.selected(), BOOKS);
}

#[test]
fn opened_backwards_the_selection_starts_on_the_last_card() {
    let switcher = Switcher::open(several(3), TERMINAL, true, 0).expect("a switcher");
    assert_eq!(switcher.selected(), LAUNCHER);
}

#[test]
fn tab_moves_the_selection_on_and_wraps_past_the_last_card() {
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(switcher.selected(), DRAFT);
    assert_eq!(switcher.key(tab(ALT), &CLARA_BW_METRICS), Outcome::Draw);
    assert_eq!(switcher.selected(), LAUNCHER);
    assert_eq!(switcher.key(tab(ALT), &CLARA_BW_METRICS), Outcome::Draw);
    assert_eq!(switcher.selected(), BOOKS);
    assert_eq!(switcher.key(tab(COMMAND), &CLARA_BW_METRICS), Outcome::Draw);
    assert_eq!(switcher.selected(), DRAFT);
}

#[test]
fn shift_with_tab_moves_the_selection_back_and_wraps_past_the_first_card() {
    let mut switcher = held_open(several(2), BOOKS);
    let back = KeyModifiers { shift: true, ..ALT };
    assert_eq!(switcher.key(tab(back), &CLARA_BW_METRICS), Outcome::Draw);
    assert_eq!(switcher.selected(), BOOKS);
    assert_eq!(switcher.key(tab(back), &CLARA_BW_METRICS), Outcome::Draw);
    assert_eq!(switcher.selected(), LAUNCHER);
}

#[test]
fn the_arrows_move_the_selection_the_way_they_point() {
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(
        switcher.key(arrow(Key::Right), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), LAUNCHER);
    assert_eq!(
        switcher.key(arrow(Key::Left), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), DRAFT);
    assert_eq!(
        switcher.key(arrow(Key::Left), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), BOOKS);
}

#[test]
fn a_key_the_keyboard_is_repeating_moves_nothing() {
    let mut switcher = held_open(several(2), BOOKS);
    let repeated = KeyPress {
        repeat: true,
        ..tab(ALT)
    };
    assert_eq!(switcher.key(repeated, &CLARA_BW_METRICS), Outcome::Nothing);
    assert_eq!(switcher.selected(), DRAFT);
}

#[test]
fn enter_switches_to_the_selected_application() {
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(
        switcher.key(KeyPress::plain(Key::Enter), &CLARA_BW_METRICS),
        Outcome::Switch(DRAFT)
    );
}

#[test]
fn escape_puts_the_list_away_without_switching() {
    let mut switcher = held_open(several(2), BOOKS);
    let _ = switcher.key(tab(ALT), &CLARA_BW_METRICS);
    assert_eq!(
        switcher.key(KeyPress::plain(Key::Escape), &CLARA_BW_METRICS),
        Outcome::PutAway
    );
}

#[test]
fn a_key_that_means_nothing_here_is_swallowed() {
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(
        switcher.key(KeyPress::character('q'), &CLARA_BW_METRICS),
        Outcome::Nothing
    );
    assert_eq!(switcher.selected(), DRAFT);
}

#[test]
fn letting_go_of_the_modifier_switches_to_the_selected_application() {
    let mut switcher = held_open(several(2), BOOKS);
    let _ = switcher.key(tab(ALT), &CLARA_BW_METRICS);
    assert_eq!(switcher.held(KeyModifiers::NONE), Outcome::Switch(LAUNCHER));
}

#[test]
fn letting_go_of_shift_or_of_one_of_two_modifiers_keeps_the_list_open() {
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(switcher.held(ALT), Outcome::Nothing);
    assert_eq!(switcher.held(COMMAND), Outcome::Nothing);
    assert_eq!(
        switcher.held(KeyModifiers { shift: true, ..ALT }),
        Outcome::Nothing
    );
    // Shift alone is not what was holding the list open.
    assert_eq!(switcher.held(SHIFT), Outcome::Switch(DRAFT));
}

#[test]
fn a_press_let_go_inside_the_grace_switches_without_the_list_being_drawn() {
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(
        switcher.tick(1_000 + GRACE_MILLIS - 1, true),
        Outcome::Nothing
    );
    assert!(!switcher.drawn());
    assert_eq!(switcher.held(KeyModifiers::NONE), Outcome::Switch(DRAFT));
    assert!(!switcher.drawn());
}

#[test]
fn a_modifier_still_held_when_the_grace_runs_out_draws_the_list_once() {
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(
        switcher.due(1_000),
        Some(std::time::Duration::from_millis(GRACE_MILLIS))
    );
    assert_eq!(
        switcher.due(1_100),
        Some(std::time::Duration::from_millis(GRACE_MILLIS - 100))
    );
    assert_eq!(switcher.due(5_000), Some(std::time::Duration::ZERO));
    assert_eq!(switcher.tick(1_000 + GRACE_MILLIS, true), Outcome::Draw);
    assert!(switcher.drawn());
    assert_eq!(switcher.due(1_000 + GRACE_MILLIS), None);
    assert_eq!(switcher.tick(9_000, true), Outcome::Nothing);
}

#[test]
fn a_host_that_has_not_read_all_it_was_sent_waits_one_more_grace_and_no_longer() {
    // The release of the modifier may be among what is unread, and a list
    // drawn ahead of it would be the refresh a quick press does not cost.
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(switcher.tick(1_000 + GRACE_MILLIS, false), Outcome::Nothing);
    assert_eq!(
        switcher.tick(1_000 + 2 * GRACE_MILLIS - 1, false),
        Outcome::Nothing
    );
    assert!(!switcher.drawn());
    // The release, read at last, switches with nothing having been drawn.
    assert_eq!(
        switcher.clone().held(KeyModifiers::NONE),
        Outcome::Switch(DRAFT)
    );
    // Other things arriving cannot hold the list off for ever.
    assert_eq!(
        switcher.clone().tick(1_000 + 2 * GRACE_MILLIS, false),
        Outcome::Draw
    );
    // And a host that finds its queue empty draws as soon as it does.
    assert_eq!(switcher.tick(1_000 + GRACE_MILLIS + 5, true), Outcome::Draw);
    assert!(switcher.drawn());
}

#[test]
fn a_quiet_host_still_draws_nothing_inside_the_grace() {
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(
        switcher.tick(1_000 + GRACE_MILLIS - 1, true),
        Outcome::Nothing
    );
}

#[test]
fn up_and_down_move_between_two_rows_of_cards_and_stop_at_the_top_and_bottom() {
    // Terminal in front, then Books, Draft and Home: two rows of two on an
    // upright six inch panel.
    let mut switcher = held_open(several(3), TERMINAL);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_eq!(rows_of(&layout, 4), [[0, 1], [2, 3]]);
    assert_eq!(switcher.selected(), BOOKS);

    assert_eq!(
        switcher.key(arrow(Key::Up), &CLARA_BW_METRICS),
        Outcome::Nothing
    );
    assert_eq!(switcher.selected(), BOOKS);
    assert_eq!(
        switcher.key(arrow(Key::Down), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), LAUNCHER);
    assert_eq!(
        switcher.key(arrow(Key::Down), &CLARA_BW_METRICS),
        Outcome::Nothing
    );
    assert_eq!(switcher.selected(), LAUNCHER);
    assert_eq!(
        switcher.key(arrow(Key::Left), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), DRAFT);
    assert_eq!(
        switcher.key(arrow(Key::Up), &CLARA_BW_METRICS),
        Outcome::Draw
    );
    assert_eq!(switcher.selected(), TERMINAL);
}

#[test]
fn up_and_down_do_nothing_where_the_cards_stand_in_one_row() {
    // The same four, on the same panel held sideways, are one row.
    let sideways = CLARA_BW_METRICS.oriented(Orientation::Landscape);
    let mut switcher = held_open(several(3), TERMINAL);
    assert_eq!(rows_of(&laid_out(&switcher, &sideways), 4).len(), 1);
    for key in [Key::Down, Key::Up] {
        assert_eq!(switcher.key(arrow(key), &sideways), Outcome::Nothing);
        assert_eq!(switcher.selected(), BOOKS);
    }
    // Three on the upright panel are one row too.
    let mut switcher = held_open(several(2), BOOKS);
    for key in [Key::Down, Key::Up] {
        assert_eq!(
            switcher.key(arrow(key), &CLARA_BW_METRICS),
            Outcome::Nothing
        );
        assert_eq!(switcher.selected(), DRAFT);
    }
}

#[test]
fn down_from_above_a_short_last_row_goes_to_the_last_card() {
    // A panel too narrow for three cards beside each other puts the third
    // alone on a second row, with nothing directly under the second.
    let narrow = DisplayMetrics {
        width: 640,
        height: 1448,
        ..CLARA_BW_METRICS
    };
    let mut switcher = held_open(several(2), BOOKS);
    assert_eq!(
        rows_of(&laid_out(&switcher, &narrow), 3),
        [vec![0, 1], vec![2]]
    );
    assert_eq!(switcher.selected(), DRAFT);

    assert_eq!(switcher.key(arrow(Key::Down), &narrow), Outcome::Draw);
    assert_eq!(switcher.selected(), LAUNCHER);
    assert_eq!(switcher.key(arrow(Key::Down), &narrow), Outcome::Nothing);
    assert_eq!(switcher.key(arrow(Key::Up), &narrow), Outcome::Draw);
    assert_eq!(switcher.selected(), BOOKS);
    assert_eq!(switcher.key(arrow(Key::Down), &narrow), Outcome::Draw);
    assert_eq!(switcher.selected(), LAUNCHER);
}

#[test]
fn a_repeating_arrow_moves_no_row_and_rows_move_before_the_list_is_drawn() {
    let mut switcher = Switcher::open(several(3), TERMINAL, false, 0).expect("a switcher");
    let repeated = KeyPress {
        repeat: true,
        ..arrow(Key::Down)
    };
    assert_eq!(switcher.key(repeated, &CLARA_BW_METRICS), Outcome::Nothing);
    assert_eq!(switcher.selected(), BOOKS);
    // Not drawn yet, so there is nothing to draw again, but the selection
    // is where the list will show it.
    assert_eq!(
        switcher.key(arrow(Key::Down), &CLARA_BW_METRICS),
        Outcome::Nothing
    );
    assert_eq!(switcher.selected(), LAUNCHER);
}

#[test]
fn only_what_takes_a_screen_off_the_panel_is_said_to_replace_it() {
    // Before the list is drawn the application is still on the panel, so
    // putting the list away or choosing that same application changes
    // nothing a finger could be resting on.
    let waiting = Switcher::open(several(2), BOOKS, false, 0).expect("a switcher");
    assert!(!waiting.replaces_screen(Outcome::Nothing));
    assert!(!waiting.replaces_screen(Outcome::PutAway));
    assert!(!waiting.replaces_screen(Outcome::Switch(BOOKS)));
    assert!(waiting.replaces_screen(Outcome::Switch(DRAFT)));

    // Once it is drawn, everything but moving along it does.
    let shown = held_open(several(2), BOOKS);
    assert!(!shown.replaces_screen(Outcome::Draw));
    assert!(shown.replaces_screen(Outcome::PutAway));
    assert!(shown.replaces_screen(Outcome::Switch(BOOKS)));
    assert!(shown.replaces_screen(Outcome::Switch(DRAFT)));
}

#[test]
fn tab_pressed_again_inside_the_grace_moves_the_selection_without_drawing() {
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(switcher.key(tab(ALT), &CLARA_BW_METRICS), Outcome::Nothing);
    assert_eq!(switcher.held(KeyModifiers::NONE), Outcome::Switch(LAUNCHER));
}

#[test]
fn a_clock_that_reads_earlier_than_the_press_draws_nothing() {
    let mut switcher = Switcher::open(several(2), BOOKS, false, 1_000).expect("a switcher");
    assert_eq!(switcher.tick(10, true), Outcome::Nothing);
    assert_eq!(
        switcher.due(10),
        Some(std::time::Duration::from_millis(GRACE_MILLIS))
    );
}

#[test]
fn a_finger_on_a_card_switches_to_it_and_a_finger_elsewhere_puts_the_list_away() {
    let switcher = held_open(several(3), TERMINAL);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    for (card, id) in [(0, TERMINAL), (1, BOOKS), (2, DRAFT), (3, LAUNCHER)] {
        let picture = part(&layout, card, PICTURE);
        let name = part(&layout, card, NAME);
        assert_eq!(
            switcher.touch(
                &layout,
                picture.x + picture.width / 2,
                picture.y + picture.height / 2
            ),
            Outcome::Switch(id)
        );
        assert_eq!(
            switcher.touch(&layout, name.x + 4, name.y + name.height / 2),
            Outcome::Switch(id),
            "the name under a card is part of the card"
        );
    }
    assert_eq!(switcher.touch(&layout, 4, 4), Outcome::PutAway);
    assert_eq!(switcher.touch(&layout, 536, 1_440), Outcome::PutAway);
}

#[test]
fn a_finger_before_the_list_is_drawn_puts_it_away() {
    let switcher = Switcher::open(several(2), BOOKS, false, 0).expect("a switcher");
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    let picture = part(&layout, 1, PICTURE);
    // The finger was aimed at the application, which is what is on the
    // panel, and cannot have been choosing a card nobody has seen.
    assert_eq!(
        switcher.touch(&layout, picture.x + 10, picture.y + 10),
        Outcome::PutAway
    );
}

/// Every card of a row the same size, the same distance from its neighbours,
/// and the row as far from one edge of the page as from the other.
fn assert_even(layout: &Layout, row: &[u32], metrics: &DisplayMetrics) {
    let pictures = row
        .iter()
        .map(|card| part(layout, *card, PICTURE))
        .collect::<Vec<_>>();
    let first = pictures[0];
    let last = pictures[pictures.len() - 1];
    for pair in pictures.windows(2) {
        assert_eq!(pair[0].width, pair[1].width);
        assert_eq!(
            pair[0].y + pair[0].height,
            pair[1].y + pair[1].height,
            "pictures stand on one line"
        );
        assert_eq!(
            pair[1].x - (pair[0].x + pair[0].width),
            pictures[1].x - (first.x + first.width),
            "one gap between every pair"
        );
    }
    let left = first.x;
    let right = metrics.width - (last.x + last.width);
    assert!(
        (left - right).abs() <= 2,
        "the row is centred: {left} to the left and {right} to the right"
    );
    for card in row {
        let picture = part(layout, *card, PICTURE);
        let name = part(layout, *card, NAME);
        let bar = part(layout, *card, BAR);
        assert_eq!(name.x, picture.x, "a name starts under its picture's edge");
        assert_eq!(bar.x, picture.x);
        assert_eq!(bar.width, picture.width, "a bar is as wide as its card");
        assert_eq!(name.y, part(layout, row[0], NAME).y);
        assert_eq!(bar.y, part(layout, row[0], BAR).y);
    }
}

fn assert_centred_down_the_page(layout: &Layout, first: u32, last: u32, metrics: &DisplayMetrics) {
    let top = part(layout, first, PICTURE).y - metrics.status_band_height();
    let bar = part(layout, last, BAR);
    let bottom = metrics.height - (bar.y + bar.height);
    assert!(
        (top - bottom).abs() <= metrics.screen_margin() + 2,
        "{top} above the cards and {bottom} below them"
    );
}

#[test]
fn two_cards_stand_side_by_side_in_the_middle_of_the_page() {
    let switcher = held_open(several(1), DRAFT);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1], &CLARA_BW_METRICS);
    assert_centred_down_the_page(&layout, 0, 1, &CLARA_BW_METRICS);
    let picture = part(&layout, 0, PICTURE);
    assert_eq!(
        (picture.width, picture.height),
        (268, 362),
        "a picture is drawn pixel for pixel where there is room"
    );
}

#[test]
fn three_cards_stand_in_one_row() {
    let switcher = held_open(several(2), BOOKS);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1, 2], &CLARA_BW_METRICS);
    assert_centred_down_the_page(&layout, 0, 2, &CLARA_BW_METRICS);
    assert_eq!(part(&layout, 0, PICTURE).width, 268);
}

#[test]
fn four_cards_on_an_upright_six_inch_panel_are_two_rows_of_two() {
    let switcher = held_open(several(3), TERMINAL);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1], &CLARA_BW_METRICS);
    assert_even(&layout, &[2, 3], &CLARA_BW_METRICS);
    assert_centred_down_the_page(&layout, 0, 3, &CLARA_BW_METRICS);
    assert_eq!(
        part(&layout, 0, PICTURE).x,
        part(&layout, 2, PICTURE).x,
        "the second row stands under the first"
    );
    assert!(part(&layout, 2, PICTURE).y > part(&layout, 0, BAR).y);
}

#[test]
fn four_cards_stand_in_one_row_where_the_page_is_wide_enough() {
    let sideways = CLARA_BW_METRICS.oriented(Orientation::Landscape);
    let switcher = held_open(several(3), TERMINAL);
    let layout = laid_out(&switcher, &sideways);
    assert_even(&layout, &[0, 1, 2, 3], &sideways);
    assert_centred_down_the_page(&layout, 0, 3, &sideways);
    assert_eq!(part(&layout, 0, PICTURE).width, 268);
}

/// The cards of a layout gathered into the rows they were set in, by the
/// line their bars share.
fn rows_of(layout: &Layout, count: u32) -> Vec<Vec<u32>> {
    let mut rows: Vec<(i32, Vec<u32>)> = Vec::new();
    for card in 0..count {
        let line = part(layout, card, BAR).y;
        match rows.iter_mut().find(|(y, _)| *y == line) {
            Some((_, row)) => row.push(card),
            None => rows.push((line, vec![card])),
        }
    }
    rows.into_iter().map(|(_, row)| row).collect()
}

#[test]
fn the_cards_are_even_and_centred_on_every_size_of_panel_held_either_way() {
    let panels = [
        CLARA_BW_METRICS,
        WIDE,
        DisplayMetrics {
            width: 1264,
            height: 1680,
            ..CLARA_BW_METRICS
        },
        DisplayMetrics {
            width: 758,
            height: 1024,
            pixels_per_inch: 212,
            ..CLARA_BW_METRICS
        },
    ];
    for panel in panels {
        for metrics in [panel, panel.oriented(Orientation::Landscape)] {
            for others in 1..=3 {
                let front = DRAFT + u64::try_from(others).expect("a count") - 1;
                let switcher = held_open(several(others), front);
                let layout = laid_out(&switcher, &metrics);
                let count = u32::try_from(others).expect("a count") + 1;
                let rows = rows_of(&layout, count);
                assert!(rows.len() <= 2, "{metrics:?} with {count}");
                for row in &rows {
                    assert_even(&layout, row, &metrics);
                }
                assert_centred_down_the_page(&layout, 0, count - 1, &metrics);
                let first = part(&layout, 0, PICTURE);
                let last = part(&layout, count - 1, BAR);
                assert!(first.y >= metrics.status_band_height());
                assert!(last.y + last.height <= metrics.height);
            }
        }
    }
}

#[test]
fn a_long_name_is_cut_to_one_line_so_every_bar_keeps_its_place() {
    let mut running = several(2);
    running[1].title = "An Uncommonly Long Name For One Application".to_owned();
    let switcher = held_open(running, BOOKS);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1, 2], &CLARA_BW_METRICS);
    let long = layout
        .nodes
        .iter()
        .find(|node| node.id == NodeId(CARD_IDS + NAME))
        .expect("the long name");
    assert_eq!(long.text_lines.len(), 1);
    assert!(long.text_lines[0].starts_with("An Uncommon"));
    assert!(
        long.text_lines[0].ends_with('\u{2026}'),
        "a name that was cut says so"
    );
    assert_eq!(part(&layout, 1, NAME).height, part(&layout, 0, NAME).height);
}

#[test]
fn a_sideways_application_is_pictured_the_way_its_reader_saw_it() {
    // The application drew a band of ink along the top of its wide page. On
    // the panel, turned clockwise, that band runs down the right-hand edge.
    let mut clockwise = Surface::new(1072, 1448);
    clockwise.fill_rect(
        Rect {
            x: 1072 - 40,
            y: 0,
            width: 40,
            height: 1448,
        },
        kobo_ui::tone::INK,
    );
    let preview = Preview::of(&clockwise, Orientation::Landscape, LandscapeTurn::Clockwise);
    assert_eq!(preview.size(), (362, 268));
    let row = |y: usize| &preview.grey()[y * 362..(y + 1) * 362];
    assert!(row(0).iter().all(|pixel| *pixel == kobo_ui::tone::INK));
    assert!(row(200).iter().all(|pixel| *pixel == kobo_ui::tone::PAPER));

    // Turned the other way the same band runs down the left-hand edge.
    let mut counter = Surface::new(1072, 1448);
    counter.fill_rect(
        Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 1448,
        },
        kobo_ui::tone::INK,
    );
    let preview = Preview::of(
        &counter,
        Orientation::Landscape,
        LandscapeTurn::CounterClockwise,
    );
    assert_eq!(preview.size(), (362, 268));
    let row = |y: usize| &preview.grey()[y * 362..(y + 1) * 362];
    assert!(row(0).iter().all(|pixel| *pixel == kobo_ui::tone::INK));
    assert!(row(200).iter().all(|pixel| *pixel == kobo_ui::tone::PAPER));
}

#[test]
fn a_turned_picture_keeps_left_and_right_where_the_reader_had_them() {
    // One block of ink in the top left corner of the wide page, which the
    // clockwise turn puts in the panel's top right corner.
    let mut surface = Surface::new(1072, 1448);
    surface.fill_rect(
        Rect {
            x: 1072 - 80,
            y: 0,
            width: 80,
            height: 80,
        },
        kobo_ui::tone::INK,
    );
    let preview = Preview::of(&surface, Orientation::Landscape, LandscapeTurn::Clockwise);
    assert_eq!(preview.grey()[0], kobo_ui::tone::INK);
    assert_eq!(preview.grey()[361], kobo_ui::tone::PAPER);
    assert_eq!(preview.grey()[267 * 362], kobo_ui::tone::PAPER);
}

#[test]
fn a_sideways_picture_stands_on_the_same_line_as_an_upright_one() {
    let wide = Preview::of(
        &page(1072, 1448),
        Orientation::Landscape,
        LandscapeTurn::Clockwise,
    );
    let mut running = several(2);
    running[1].preview = Some(Arc::new(wide));
    let switcher = held_open(running, BOOKS);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1, 2], &CLARA_BW_METRICS);
    let turned = part(&layout, 1, PICTURE);
    assert_eq!(turned.width, 268, "as wide as the cards beside it");
    assert_eq!(turned.height, 268 * 268 / 362);
}

#[test]
fn a_picture_is_a_quarter_of_the_panel_each_way_and_the_mean_of_what_it_covers() {
    let mut surface = Surface::new(1072, 1448);
    // Half of the first block is ink and half is paper.
    surface.fill_rect(
        Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        },
        kobo_ui::tone::INK,
    );
    let preview = Preview::of(&surface, Orientation::Portrait, LandscapeTurn::Clockwise);
    assert_eq!(preview.size(), (268, 362));
    assert_eq!(preview.grey().len(), 268 * 362);
    assert!(preview.grey().len() < 100_000);
    assert_eq!(preview.grey()[0], 127);
    assert_eq!(preview.grey()[1], kobo_ui::tone::PAPER);
}

#[test]
fn a_panel_whose_size_is_not_a_multiple_of_four_loses_only_its_last_pixels() {
    let preview = Preview::of(
        &page(1074, 1451),
        Orientation::Portrait,
        LandscapeTurn::Clockwise,
    );
    assert_eq!(preview.size(), (268, 362));
    assert_eq!(preview.grey()[0], kobo_ui::tone::INK);
    assert_eq!(preview.grey()[268 * 362 - 1], kobo_ui::tone::PAPER);
}

#[test]
fn an_application_that_has_drawn_nothing_gets_a_card_the_shape_of_its_page() {
    let mut running = several(2);
    running[1].preview = None;
    let switcher = held_open(running, BOOKS);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    assert_even(&layout, &[0, 1, 2], &CLARA_BW_METRICS);
    let blank = part(&layout, 1, PICTURE);
    assert_eq!((blank.width, blank.height), (268, 362));
    // Its frame is drawn all the same, so the card is a card and the name
    // under it is not a caption for nothing.
    let surface = drawn(&switcher, &CLARA_BW_METRICS);
    let at = |x: i32, y: i32| {
        surface.pixels[usize::try_from(y * 1072 + x).expect("a point on the panel")]
    };
    assert_ne!(
        at(blank.x, blank.y + blank.height / 2),
        kobo_ui::tone::PAPER
    );
    assert_eq!(
        at(blank.x + blank.width / 2, blank.y + blank.height / 2),
        kobo_ui::tone::PAPER
    );
}

#[test]
fn a_picture_given_after_opening_is_the_one_drawn() {
    let mut running = several(1);
    running[1].preview = None;
    let mut switcher = held_open(running, DRAFT);
    let blank = switcher.get(PictureHandle(PICTURE)).expect("paper");
    assert_eq!((blank.width, blank.height), (1, 1));
    switcher.picture(DRAFT, Arc::new(upright()));
    let found = switcher.get(PictureHandle(PICTURE)).expect("a picture");
    assert_eq!((found.width, found.height), (268, 362));
    // One for an application that is not in the list goes nowhere.
    switcher.picture(99, Arc::new(upright()));
}

#[test]
fn only_the_selected_card_has_a_bar_of_ink_and_the_others_have_paper() {
    let mut switcher = held_open(several(2), BOOKS);
    let bar = |switcher: &Switcher, card: u32| {
        switcher
            .get(PictureHandle(card * CARD_IDS + BAR))
            .expect("every bar is a picture, so none is reported as missing")
            .grey
            .to_vec()
    };
    let (ink, paper) = (vec![kobo_ui::tone::INK], vec![kobo_ui::tone::PAPER]);
    assert_eq!(
        [bar(&switcher, 0), bar(&switcher, 1), bar(&switcher, 2)],
        [paper.clone(), ink.clone(), paper.clone()]
    );
    let _ = switcher.key(tab(ALT), &CLARA_BW_METRICS);
    assert_eq!(
        [bar(&switcher, 0), bar(&switcher, 1), bar(&switcher, 2)],
        [paper.clone(), paper, ink]
    );
    assert!(switcher.get(PictureHandle(3 * CARD_IDS + BAR)).is_none());
}

#[test]
fn the_renderer_finds_nothing_wrong_with_the_list() {
    let mut running = several(3);
    running[1].preview = None;
    running[2].title = "An Uncommonly Long Name For One Application".to_owned();
    let switcher = held_open(running, TERMINAL);
    for metrics in [
        CLARA_BW_METRICS,
        CLARA_BW_METRICS.oriented(Orientation::Landscape),
        WIDE,
    ] {
        let screen = switcher.screen(&metrics);
        let found = screen.diagnostics_with_pictures(&metrics, &chrome(&screen), &switcher);
        assert!(found.issues.is_empty(), "{:?}", found.issues);
    }
}

#[test]
fn the_screen_is_the_same_screen_wherever_the_selection_is() {
    let mut switcher = held_open(several(3), TERMINAL);
    let before = switcher.screen(&CLARA_BW_METRICS);
    let _ = switcher.key(tab(ALT), &CLARA_BW_METRICS);
    assert_eq!(switcher.screen(&CLARA_BW_METRICS), before);
}

#[test]
fn the_bar_under_the_selected_name_is_solid_ink_clear_of_everything_else() {
    let switcher = held_open(several(2), BOOKS);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    let surface = drawn(&switcher, &CLARA_BW_METRICS);
    let bar = part(&layout, 1, BAR);
    assert!(bar.height >= 8, "heavy enough to see from a desk");
    for y in bar.y..bar.y + bar.height {
        for x in bar.x..bar.x + bar.width {
            let index = usize::try_from(y * 1072 + x).expect("a point on the panel");
            assert_eq!(surface.pixels[index], kobo_ui::tone::INK, "at {x},{y}");
        }
    }
    // The planner widens what changed to a grid of eight pixels, so the bar
    // needs that much plain paper on every side to stay a two-level change.
    let around = Rect {
        x: bar.x - 8,
        y: bar.y - 8,
        width: bar.width + 16,
        height: bar.height + 16,
    };
    for y in around.y..around.y + around.height {
        for x in around.x..around.x + around.width {
            if bar.contains(x, y) {
                continue;
            }
            let index = usize::try_from(y * 1072 + x).expect("a point on the panel");
            assert_eq!(surface.pixels[index], kobo_ui::tone::PAPER, "at {x},{y}");
        }
    }
}

/// What the frame planner makes of the panel going from one selection to
/// the next, on a panel of `metrics`.
fn planned_move(running: Vec<Running<u32>>, front: u64, metrics: &DisplayMetrics) {
    let mut switcher = held_open(running, front);
    let width = usize::try_from(metrics.width).expect("a width");
    let height = usize::try_from(metrics.height).expect("a height");
    let mut planner = FramePlanner::new(width, height);
    let first = drawn(&switcher, metrics);
    let opening = planner.plan(&first).expect("a first frame");
    assert!(planner.commit(&first, &opening));

    let count = switcher.ids().count();
    for _ in 0..count {
        assert_eq!(switcher.key(tab(ALT), &CLARA_BW_METRICS), Outcome::Draw);
        let next = drawn(&switcher, metrics);
        let transition = planner.plan(&next).expect("a change");
        assert!(!transition.full);
        assert_eq!(
            transition.regions.len(),
            2,
            "the bar that went and the bar that came"
        );
        let mut changed = 0;
        for update in &transition.regions {
            assert_eq!(update.waveform, PanelWaveform::Du);
            changed += update.region.width * update.region.height;
        }
        assert!(
            changed * 100 < metrics.width * metrics.height,
            "{changed} pixels is under a hundredth of the panel"
        );
        assert!(planner.commit(&next, &transition));
    }
}

#[test]
fn moving_the_selection_changes_two_small_regions_the_planner_drives_two_level() {
    planned_move(several(1), DRAFT, &CLARA_BW_METRICS);
    planned_move(several(2), BOOKS, &CLARA_BW_METRICS);
    planned_move(several(3), TERMINAL, &CLARA_BW_METRICS);
    planned_move(several(3), TERMINAL, &WIDE);
    planned_move(
        several(3),
        TERMINAL,
        &CLARA_BW_METRICS.oriented(Orientation::Landscape),
    );
}

#[test]
fn every_card_is_named_and_pictured_on_the_panel() {
    let switcher = held_open(several(3), TERMINAL);
    let layout = laid_out(&switcher, &CLARA_BW_METRICS);
    let names = (0..4)
        .map(|card| {
            layout
                .nodes
                .iter()
                .find(|node| node.id == NodeId(card * CARD_IDS + NAME))
                .expect("a name")
                .text_lines
                .join(" ")
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["Terminal", "Books", "Draft", HOME]);
    let surface = drawn(&switcher, &CLARA_BW_METRICS);
    for card in 0..4 {
        let picture = part(&layout, card, PICTURE);
        // The band of ink across the top of the page each picture was
        // taken from, inside the frame.
        let index = usize::try_from((picture.y + 6) * 1072 + picture.x + picture.width / 2)
            .expect("a point on the panel");
        assert_eq!(surface.pixels[index], kobo_ui::tone::INK);
    }
}

#[test]
fn the_list_has_no_way_back_and_keeps_the_status_band() {
    let switcher = held_open(several(2), BOOKS);
    let screen = switcher.screen(&CLARA_BW_METRICS);
    assert!(screen.top_bar.is_none());
    let chrome = chrome(&screen);
    assert!(!chrome.back);
    assert!(chrome.status.is_some());
}

#[test]
fn an_application_is_called_what_its_owner_knows_it_as() {
    assert_eq!(title("launcher", None, None), HOME);
    assert_eq!(title("launcher", Some("Launcher"), None), HOME);
    assert_eq!(title("store", None, None), "App Store");
    assert_eq!(title("books", None, None), "Books");
    assert_eq!(title("settings", None, None), "Settings");
    assert_eq!(title("terminal", None, None), "Terminal");
    assert_eq!(title("draft", Some("Draft"), None), "Draft");

    let mut screen = Screen::new(1, Vec::new());
    screen.top_bar = Some(TopBar::new(NodeId(1), "Shopping"));
    assert_eq!(title("todo", None, Some(&screen)), "Shopping");
    assert_eq!(
        title("todo", Some("To-do"), Some(&screen)),
        "To-do",
        "what the manifest says comes before what a screen happens to say"
    );
    assert_eq!(title("todo", Some("  "), Some(&screen)), "Shopping");
    assert_eq!(title("todo", None, None), "todo");
    assert_eq!(
        title("todo", None, Some(&Screen::new(1, Vec::new()))),
        "todo"
    );
}

#[test]
fn tab_with_alt_or_command_opens_the_switcher_wherever_it_is_pressed() {
    assert_eq!(shortcut(tab(ALT)), Some(Shortcut::Switch { back: false }));
    assert_eq!(
        shortcut(tab(COMMAND)),
        Some(Shortcut::Switch { back: false })
    );
    assert_eq!(
        shortcut(tab(KeyModifiers {
            shift: true,
            ..COMMAND
        })),
        Some(Shortcut::Switch { back: true })
    );
    assert_eq!(shortcut(tab(KeyModifiers::NONE)), None);
    assert_eq!(shortcut(tab(SHIFT)), None);
    assert_eq!(
        shortcut(tab(KeyModifiers {
            control: true,
            ..KeyModifiers::NONE
        })),
        None,
        "a terminal's own"
    );
    assert_eq!(
        shortcut(KeyPress {
            repeat: true,
            ..tab(ALT)
        }),
        None
    );
}

#[test]
fn command_with_h_goes_home_and_a_plain_h_is_a_letter() {
    let with = |modifiers| KeyPress {
        key: Key::Character('h'),
        modifiers,
        repeat: false,
    };
    assert_eq!(shortcut(with(COMMAND)), Some(Shortcut::Home));
    assert_eq!(shortcut(with(KeyModifiers::NONE)), None);
    assert_eq!(shortcut(with(ALT)), None);
    assert_eq!(
        shortcut(with(KeyModifiers {
            control: true,
            ..COMMAND
        })),
        None
    );
}

#[test]
fn a_screen_that_asked_for_no_keys_is_paged_and_left_from_the_keyboard() {
    let plain = KeyPress::plain;
    assert_eq!(unclaimed(plain(Key::Escape)), Some(Unclaimed::Back));
    for key in [Key::Right, Key::PageDown, Key::Character(' ')] {
        assert_eq!(
            unclaimed(plain(key)),
            Some(Unclaimed::Page { forward: true })
        );
    }
    for key in [Key::Left, Key::PageUp] {
        assert_eq!(
            unclaimed(plain(key)),
            Some(Unclaimed::Page { forward: false })
        );
    }
    assert_eq!(unclaimed(plain(Key::Enter)), None);
    assert_eq!(unclaimed(KeyPress::character('j')), None);
    assert_eq!(
        unclaimed(KeyPress {
            key: Key::Right,
            modifiers: ALT,
            repeat: false,
        }),
        None
    );
}

#[test]
fn a_key_held_down_turns_one_page_and_leaves_one_screen() {
    for key in [Key::Right, Key::Left, Key::Escape, Key::Character(' ')] {
        assert_eq!(
            unclaimed(KeyPress {
                key,
                modifiers: KeyModifiers::NONE,
                repeat: true,
            }),
            None
        );
    }
}
