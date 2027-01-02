//! The sums, for every way of timing, against a clock that says what it is
//! told to say.

use crate::game::{Event, Game, Tapped, TOO_SOON};
use crate::timing::{Control, Left, Method, Player, Stage};

const SECOND: u64 = 1_000;
const MINUTE: u64 = 60 * SECOND;

/// Numbers that look random and are the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }
}

fn control(time: u64, method: Method) -> Control {
    Control {
        time: [time; 2],
        method,
        stages: Vec::new(),
    }
}

fn started(control: Control, freeze: bool) -> Game {
    let mut game = Game::new(control, Player::White, freeze);
    assert_eq!(game.tap(Player::Black, 0), Tapped::Started);
    game
}

fn time(game: &Game, player: Player, now: u64) -> u64 {
    game.left(player, now).time
}

const EVERY_METHOD: [Method; 7] = [
    Method::Increment(0),
    Method::Increment(30 * SECOND),
    Method::Delay(5 * SECOND),
    Method::Bronstein(5 * SECOND),
    Method::Hourglass,
    Method::Byoyomi {
        periods: 5,
        period: 30 * SECOND,
    },
    Method::Canadian {
        stones: 15,
        time: 5 * MINUTE,
    },
];

/// What a scorekeeper with pencil and paper would have for each player. It
/// knows nothing of how the game keeps its sums.
struct Paper {
    main: [i64; 2],
    period: [(u32, u64); 2],
    moves: [u32; 2],
}

impl Paper {
    fn turn(&mut self, method: Method, at: usize, spent: u64) {
        let spent_i = i64::try_from(spent).expect("a short turn");
        let had = self.main[at];
        self.moves[at] += 1;
        match method {
            Method::Increment(bonus) => {
                self.main[at] += i64::try_from(bonus).expect("small") - spent_i;
            }
            Method::Delay(wait) | Method::Bronstein(wait) => {
                self.main[at] -= (spent_i - i64::try_from(wait).expect("small")).max(0);
            }
            Method::Hourglass => {
                self.main[at] -= spent_i;
                self.main[1 - at] += spent_i;
            }
            Method::Byoyomi { period, .. } => {
                self.main[at] = (had - spent_i).max(0);
                let mut over = (spent_i - had).max(0);
                let period = i64::try_from(period).expect("small");
                while over >= period {
                    over -= period;
                    self.period[at].0 -= 1;
                }
            }
            Method::Canadian { stones, time } => {
                self.main[at] = (had - spent_i).max(0);
                if spent_i >= had {
                    let (count, left) = &mut self.period[at];
                    *left -= u64::try_from(spent_i - had).expect("positive");
                    *count -= 1;
                    if *count == 0 {
                        (*count, *left) = (stones, time);
                    }
                }
            }
        }
    }
}

#[test]
fn thousands_of_presses_add_up_exactly_for_every_way_of_timing() {
    for (seed, method) in EVERY_METHOD.into_iter().enumerate() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15 + seed as u64);
        let mut control = control(90 * MINUTE, method);
        let staged = matches!(method, Method::Increment(_));
        if staged {
            control.stages = vec![Stage {
                after: 40,
                add: 30 * MINUTE,
            }];
        }
        let mut presses = 0_u32;
        while presses < 4_000 {
            let mut game = started(control.clone(), true);
            let (count, left) = match method {
                Method::Byoyomi { periods, period } => (periods, period),
                Method::Canadian { stones, time } => (stones, time),
                _ => (0, 0),
            };
            let given = match method {
                Method::Increment(bonus) => bonus,
                _ => 0,
            };
            let start = i64::try_from(90 * MINUTE + given).expect("a day at most");
            let mut paper = Paper {
                main: [start; 2],
                period: [(count, left); 2],
                moves: [0; 2],
            };
            let mut now = 0;
            let mut thought = 0;
            for _ in 0..3_000 {
                let mover = game.turn();
                let limit = game.control().limit(game.hand(mover));
                let spent = TOO_SOON + dice.roll(70 * SECOND);
                if spent >= limit {
                    break;
                }
                // Looking at the clock in between changes nothing on it.
                for _ in 0..dice.roll(4) {
                    let look = now + dice.roll(spent);
                    assert!(!game.look(look));
                    let _ = (game.left(mover, look), game.left(mover.other(), look));
                }
                // The clock may be stopped and started inside a turn. The
                // time it stands is nobody's.
                if dice.roll(9) == 0 {
                    let first = dice.roll(spent - TOO_SOON + 1);
                    assert!(game.stop(now + first));
                    now += dice.roll(MINUTE);
                    game.go_on(now + first);
                }
                now += spent;
                assert_eq!(game.tap(mover.other(), now), Tapped::Nothing);
                assert_eq!(game.tap(mover, now), Tapped::Passed);
                paper.turn(method, mover.index(), spent);
                if staged && paper.moves[mover.index()] == 40 {
                    paper.main[mover.index()] += i64::try_from(30 * MINUTE).expect("small");
                }
                thought += spent;
                presses += 1;
                for player in Player::BOTH {
                    let hand = game.hand(player);
                    let at = player.index();
                    let bronstein = match method {
                        Method::Bronstein(wait) => wait,
                        _ => 0,
                    };
                    assert_eq!(
                        i64::try_from(hand.main - bronstein).expect("small"),
                        paper.main[at],
                        "{method:?} after {presses} presses"
                    );
                    if let Some(over) = hand.overtime {
                        assert_eq!(over.count, paper.period[at].0, "{method:?}");
                        if matches!(method, Method::Canadian { .. }) {
                            assert_eq!(over.left, paper.period[at].1, "{method:?}");
                        }
                    }
                }
            }
            let used: u64 = Player::BOTH.iter().map(|p| game.hand(*p).used).sum();
            assert_eq!(used, thought, "every millisecond was charged to one player");
            // The same game read back from its record is the same game.
            let read = Game::restored(
                control.clone(),
                Player::White,
                true,
                game.events().to_vec(),
                true,
                game.spent(now),
            )
            .expect("its own record");
            for player in Player::BOTH {
                assert_eq!(read.hand(player), game.hand(player));
                assert_eq!(read.left(player, 0), game.left(player, now));
            }
        }
    }
}

#[test]
fn a_time_shown_during_a_turn_is_the_time_kept_by_a_press_at_that_moment() {
    let mut dice = Dice(77);
    for method in EVERY_METHOD {
        let game = started(control(2 * MINUTE, method), true);
        for _ in 0..500 {
            let now = TOO_SOON + dice.roll(2 * MINUTE - TOO_SOON);
            let shown = time(&game, Player::White, now);
            let mut pressed = game.clone();
            pressed.tap(Player::White, now);
            let kept = pressed.hand(Player::White).main;
            let given = match method {
                Method::Increment(bonus) => bonus,
                Method::Bronstein(wait) => wait.min(now),
                _ => 0,
            };
            assert_eq!(shown + given, kept, "{method:?} at {now}");
        }
    }
}

#[test]
fn an_increment_is_there_before_the_first_move_and_kept_when_unused() {
    let mut game = started(control(3 * MINUTE, Method::Increment(2 * SECOND)), true);
    assert_eq!(time(&game, Player::White, 0), 182 * SECOND);
    assert_eq!(time(&game, Player::Black, 0), 182 * SECOND);
    game.tap(Player::White, SECOND);
    assert_eq!(time(&game, Player::White, SECOND), 183 * SECOND);
}

#[test]
fn a_delay_holds_the_main_time_and_is_lost_when_unused() {
    let mut game = started(control(5 * MINUTE, Method::Delay(5 * SECOND)), true);
    let left = game.left(Player::White, 3 * SECOND);
    assert_eq!((left.time, left.delay), (5 * MINUTE, 2 * SECOND));
    game.tap(Player::White, 3 * SECOND);
    assert_eq!(time(&game, Player::White, 3 * SECOND), 5 * MINUTE);
    game.tap(Player::Black, 10 * SECOND);
    assert_eq!(time(&game, Player::Black, 10 * SECOND), 298 * SECOND);
}

#[test]
fn a_bronstein_delay_and_a_simple_one_lose_a_game_at_the_same_moment() {
    let mut dice = Dice(5);
    for _ in 0..200 {
        let main = 10 * SECOND + dice.roll(MINUTE);
        let wait = SECOND + dice.roll(9 * SECOND);
        let mut one = started(control(main, Method::Delay(wait)), true);
        let mut two = started(control(main, Method::Bronstein(wait)), true);
        let mut now = 0;
        while !one.over() {
            now += TOO_SOON + dice.roll(12 * SECOND);
            let mover = one.turn();
            assert_eq!(one.tap(mover, now), two.tap(mover, now));
            assert_eq!(one.fell(), two.fell());
        }
    }
}

#[test]
fn an_hourglass_always_holds_the_same_amount_of_sand() {
    let mut game = started(control(5 * MINUTE, Method::Hourglass), true);
    let mut now = 0;
    let mut dice = Dice(11);
    for _ in 0..200 {
        now += TOO_SOON + dice.roll(9 * SECOND);
        let sum: u64 = Player::BOTH.iter().map(|p| time(&game, *p, now)).sum();
        assert_eq!(sum, 10 * MINUTE);
        game.tap(game.turn(), now);
    }
}

#[test]
fn a_byoyomi_period_is_whole_again_after_a_move_and_gone_when_it_runs_out() {
    let method = Method::Byoyomi {
        periods: 3,
        period: 30 * SECOND,
    };
    let mut game = started(control(MINUTE, method), true);
    let over = |left: Left| left.overtime.map(|over| (over.count, over.left));
    // The main time runs straight into the first period.
    let left = game.left(Player::White, 70 * SECOND);
    assert_eq!(over(left), Some((3, 20 * SECOND)));
    // At its end the second begins, whole.
    let left = game.left(Player::White, 90 * SECOND);
    assert_eq!(over(left), Some((2, 30 * SECOND)));
    game.tap(Player::White, 100 * SECOND);
    assert_eq!(
        over(game.left(Player::White, 100 * SECOND)),
        Some((2, 30 * SECOND))
    );
    game.tap(Player::Black, 101 * SECOND);
    // Fifty-nine seconds uses up one of the two.
    game.tap(Player::White, 160 * SECOND);
    assert_eq!(
        over(game.left(Player::White, 160 * SECOND)),
        Some((1, 30 * SECOND))
    );
    game.tap(Player::Black, 161 * SECOND);
    assert!(!game.look(191 * SECOND - 1));
    assert!(game.look(191 * SECOND));
    assert_eq!(game.fell(), Some(Player::White));
}

#[test]
fn canadian_overtime_renews_after_its_last_stone_and_not_before() {
    let method = Method::Canadian {
        stones: 3,
        time: MINUTE,
    };
    let mut game = started(control(10 * SECOND, method), true);
    let mut now = 0;
    let mut play = |game: &mut Game, spent: u64| {
        now += spent;
        assert_eq!(game.tap(game.turn(), now), Tapped::Passed);
        let left = game.left(game.turn().other(), now);
        left.overtime.map(|over| (over.count, over.left))
    };
    assert_eq!(play(&mut game, 30 * SECOND), Some((2, 40 * SECOND)));
    play(&mut game, SECOND);
    assert_eq!(play(&mut game, 10 * SECOND), Some((1, 30 * SECOND)));
    play(&mut game, SECOND);
    assert_eq!(play(&mut game, 29 * SECOND), Some((3, MINUTE)));
}

#[test]
fn the_second_stage_comes_when_its_move_is_made() {
    let mut control = control(90 * MINUTE, Method::Increment(30 * SECOND));
    control.stages = vec![Stage {
        after: 40,
        add: 30 * MINUTE,
    }];
    let mut game = started(control, true);
    let mut now = 0;
    for turn in 1..=79 {
        now += 30 * SECOND;
        assert_eq!(game.tap(game.turn(), now), Tapped::Passed);
        let white = game.hand(Player::White).main;
        let expected = if turn == 79 { 120 } else { 90 };
        assert_eq!(white, expected * MINUTE + 30 * SECOND, "turn {turn}");
    }
    assert_eq!(game.moves(Player::White), 40);
    assert_eq!(game.control().next_stage(game.hand(Player::White)), None);
    assert_eq!(
        game.control().next_stage(game.hand(Player::Black)),
        Some(40)
    );
}

#[test]
fn odds_give_each_player_their_own_time() {
    let mut control = control(5 * MINUTE, Method::Increment(0));
    control.time[1] = 2 * MINUTE;
    let game = started(control, true);
    assert_eq!(time(&game, Player::White, 0), 5 * MINUTE);
    assert_eq!(time(&game, Player::Black, 0), 2 * MINUTE);
}

#[test]
fn a_press_after_the_time_is_gone_drops_the_flag_however_late_it_is_seen() {
    let mut game = started(control(MINUTE, Method::Increment(0)), true);
    assert_eq!(game.tap(Player::White, 63 * SECOND), Tapped::Fell);
    assert_eq!(game.fell(), Some(Player::White));
    assert!(game.over() && !game.running());
    assert_eq!(time(&game, Player::White, 70 * SECOND), 0);
    assert_eq!(time(&game, Player::Black, 70 * SECOND), MINUTE);
    assert_eq!(game.tap(Player::Black, 71 * SECOND), Tapped::Nothing);
    game.go_on(72 * SECOND);
    assert!(!game.running(), "a fallen flag holds the clock");
}

#[test]
fn with_play_on_the_other_player_can_go_on_after_a_flag() {
    let mut game = started(control(MINUTE, Method::Increment(5 * SECOND)), false);
    assert!(game.look(70 * SECOND));
    assert!(game.running());
    assert!(!game.look(71 * SECOND), "a flag falls once");
    assert_eq!(game.tap(Player::White, 72 * SECOND), Tapped::Passed);
    assert_eq!(
        time(&game, Player::White, 72 * SECOND),
        0,
        "and nothing is given after it"
    );
    game.tap(Player::Black, 80 * SECOND);
    assert_eq!(time(&game, Player::Black, 80 * SECOND), 62 * SECOND);
    assert_eq!(game.fell(), Some(Player::White));
}

#[test]
fn two_hands_that_come_down_together_are_one_press() {
    let mut game = started(control(MINUTE, Method::Increment(0)), true);
    assert_eq!(game.tap(Player::White, 5 * SECOND), Tapped::Passed);
    assert_eq!(game.tap(Player::Black, 5 * SECOND + 40), Tapped::Nothing);
    assert_eq!(game.turn(), Player::Black);
    assert_eq!(
        game.tap(Player::Black, 5 * SECOND + TOO_SOON),
        Tapped::Passed
    );
}

#[test]
fn a_stopped_clock_loses_nothing_and_goes_on_for_the_same_player() {
    let mut game = started(control(5 * MINUTE, Method::Increment(0)), true);
    game.tap(Player::White, 10 * SECOND);
    assert!(game.stop(15 * SECOND));
    assert!(!game.stop(16 * SECOND));
    let kept = time(&game, Player::Black, 10_000 * SECOND);
    assert_eq!(kept, 295 * SECOND);
    assert_eq!(game.tap(Player::Black, 20 * SECOND), Tapped::Nothing);
    game.go_on(9_999 * SECOND);
    assert_eq!(game.turn(), Player::Black);
    assert_eq!(time(&game, Player::Black, 10_000 * SECOND), 294 * SECOND);
}

#[test]
fn undoing_a_press_charges_the_time_since_to_whoever_made_it() {
    let mut game = started(control(5 * MINUTE, Method::Increment(2 * SECOND)), true);
    game.tap(Player::White, 10 * SECOND);
    assert!(!game.undo_press(), "only while the clock is stopped");
    game.stop(14 * SECOND);
    assert!(game.undo_press());
    assert_eq!(game.turn(), Player::White);
    assert_eq!(time(&game, Player::White, 0), 288 * SECOND);
    assert_eq!(time(&game, Player::Black, 0), 302 * SECOND);
    assert!(!game.undo_press(), "there is no other press");
    game.go_on(20 * SECOND);
    game.tap(Player::White, 21 * SECOND);
    assert_eq!(time(&game, Player::White, 21 * SECOND), 289 * SECOND);
}

#[test]
fn taking_a_move_back_returns_both_clocks_to_where_it_began() {
    let mut dice = Dice(19);
    for method in EVERY_METHOD {
        let mut game = started(control(5 * MINUTE, method), true);
        let mut now = 0;
        let mut before = Vec::new();
        for _ in 0..24 {
            before.push(Player::BOTH.map(|player| game.hand(player)));
            now += TOO_SOON + dice.roll(9 * SECOND);
            game.tap(game.turn(), now);
        }
        game.stop(now + 700);
        while let Some(hands) = before.pop() {
            assert!(game.back_one_move());
            assert_eq!(Player::BOTH.map(|player| game.hand(player)), hands);
            assert_eq!(game.spent(now + 9_000), 0, "{method:?}");
        }
        assert!(!game.back_one_move());
    }
}

#[test]
fn an_arbiter_gives_and_takes_time_and_can_raise_a_flag() {
    let mut game = started(control(MINUTE, Method::Increment(0)), true);
    assert!(!game.adjust(Player::White, 1_000), "not while it runs");
    game.stop(10 * SECOND);
    assert!(game.adjust(Player::White, 30_000));
    assert!(game.adjust(Player::White, -10_000));
    assert!(game.adjust(Player::Black, -20_000));
    assert_eq!(time(&game, Player::White, 0), 70 * SECOND);
    assert_eq!(time(&game, Player::Black, 0), 40 * SECOND);
    assert_eq!(game.events().len(), 2, "one line for each player");
    assert!(
        !game.can_adjust(Player::Black, -40_000),
        "that is all there is"
    );
    game.go_on(20 * SECOND);
    assert!(game.look(90 * SECOND));
    assert!(game.over());
    assert!(game.adjust(Player::White, 60_000));
    assert_eq!(game.fell(), None);
    assert_eq!(time(&game, Player::White, 0), MINUTE);
    game.go_on(100 * SECOND);
    assert!(game.running());
}

#[test]
fn a_correction_made_and_taken_back_leaves_no_trace() {
    let mut game = started(control(MINUTE, Method::Increment(0)), true);
    game.stop(SECOND);
    game.adjust(Player::Black, 60_000);
    game.adjust(Player::Black, -60_000);
    assert!(game.events().is_empty());
}

#[test]
fn a_record_with_impossible_numbers_is_refused() {
    let control = control(MINUTE, Method::Increment(0));
    for events in [
        vec![Event::Press(u64::MAX)],
        vec![Event::Adjust(Player::White, i64::MIN)],
        vec![Event::Press(1); crate::game::MOST_EVENTS + 1],
    ] {
        assert!(Game::restored(control.clone(), Player::White, true, events, true, 0).is_none());
    }
}
