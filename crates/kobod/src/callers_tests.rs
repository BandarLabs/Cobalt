use super::*;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "kobo-callers-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ignored = fs::remove_dir_all(&folder);
    folder
}

fn caller(last: u8) -> Caller {
    Caller {
        address: IpAddr::V4(Ipv4Addr::new(192, 168, 1, last)),
        hardware: None,
        name: String::new(),
    }
}

const NO_WAIT: Duration = Duration::ZERO;

#[test]
fn only_a_home_or_office_address_is_on_the_local_network() {
    for local in ["192.168.1.20", "10.0.0.7", "172.16.4.4", "169.254.10.1"] {
        assert!(
            on_local_network(local.parse().expect("an address")),
            "{local}"
        );
    }
    // A tailnet address, the reader itself, the wide world, and the kind of
    // address the reader does not use at all.
    for other in ["100.101.102.103", "127.0.0.1", "8.8.8.8", "fe80::1", "::1"] {
        assert!(
            !on_local_network(other.parse().expect("an address")),
            "{other}"
        );
    }
}

#[test]
fn a_name_is_shown_only_when_it_is_plain() {
    assert_eq!(plain_name("  asha  "), "asha");
    assert_eq!(plain_name("Asha's-laptop_2.local"), "Asha's-laptop_2.local");
    assert_eq!(plain_name(""), "");
    assert_eq!(plain_name("asha\nAllow this sender"), "");
    assert_eq!(plain_name("<b>asha</b>"), "");
    assert_eq!(plain_name(&"a".repeat(33)), "");
}

#[test]
fn a_phone_that_names_itself_with_a_typographic_apostrophe_keeps_its_name() {
    assert_eq!(plain_name("Asha\u{2019}s phone"), "Asha\u{2019}s phone");
    assert_eq!(plain_name("\u{2018}Asha\u{2019}"), "\u{2018}Asha\u{2019}");
}

#[test]
fn a_caller_is_named_by_what_it_calls_itself_and_by_its_address_only_when_it_gave_no_name() {
    let mut caller = caller(20);
    assert_eq!(caller.shown(), "192.168.1.20");
    caller.name = "Asha\u{2019}s phone".to_owned();
    assert_eq!(caller.shown(), "Asha\u{2019}s phone");
}

#[test]
fn a_caller_is_known_by_its_hardware_address_when_the_reader_can_see_one() {
    let table = "IP address       HW type     Flags       HW address            Mask     Device\n\
                 192.168.1.20     0x1         0x2         A4:83:E7:12:34:56     *        wlan0\n\
                 192.168.1.21     0x1         0x0         00:00:00:00:00:00     *        wlan0\n\
                 192.168.1.22     0x1         0x0         a4:83:e7:aa:bb:cc     *        wlan0\n";
    let at = |last: u8| IpAddr::V4(Ipv4Addr::new(192, 168, 1, last));
    assert_eq!(
        hardware_address(table, at(20)).as_deref(),
        Some("a4:83:e7:12:34:56")
    );
    // Still being asked about, and one the kernel has no answer for.
    assert_eq!(hardware_address(table, at(21)), None);
    assert_eq!(hardware_address(table, at(22)), None);
    assert_eq!(hardware_address(table, at(2)), None);
    assert_eq!(hardware_address("", at(20)), None);

    let mut seen = caller(20);
    assert_eq!(seen.key(), "192.168.1.20");
    seen.hardware = hardware_address(table, at(20));
    assert_eq!(seen.key(), "a4:83:e7:12:34:56");
}

#[test]
fn answers_are_kept_across_sessions_and_the_newest_stands() {
    let folder = scratch("kept");
    let path = folder.join("kept").join("senders");
    let mut ledger = Ledger::open(&path);
    assert_eq!(ledger.answer_for("printer", "a"), None);
    ledger
        .record("printer", "a", Answer::Refused)
        .expect("kept");
    ledger
        .record("printer", "b", Answer::Allowed)
        .expect("kept");
    ledger
        .record("printer", "a", Answer::Allowed)
        .expect("kept");

    let reopened = Ledger::open(&path);
    assert_eq!(reopened.answer_for("printer", "a"), Some(Answer::Allowed));
    assert_eq!(reopened.answer_for("printer", "b"), Some(Answer::Allowed));
    // An answer about one service says nothing about another.
    assert_eq!(reopened.answer_for("scanner", "a"), None);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn the_ledger_holds_only_so_many_answers_and_lets_the_oldest_go() {
    let folder = scratch("capped");
    let path = folder.join("senders");
    let mut ledger = Ledger::open(&path);
    for caller in 0..=MAX_KEPT {
        ledger
            .record("printer", &format!("caller-{caller}"), Answer::Allowed)
            .expect("kept");
    }
    let reopened = Ledger::open(&path);
    assert_eq!(reopened.answer_for("printer", "caller-0"), None);
    assert_eq!(
        reopened.answer_for("printer", &format!("caller-{MAX_KEPT}")),
        Some(Answer::Allowed)
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_ledger_that_is_damaged_or_far_too_large_is_read_as_no_answers() {
    let folder = scratch("damaged");
    fs::create_dir_all(&folder).expect("a folder");
    let path = folder.join("senders");
    fs::write(
        &path,
        "printer\ta\tperhaps\n\tb\tallowed\nprinter\tc\tallowed\n",
    )
    .expect("written");
    let ledger = Ledger::open(&path);
    assert_eq!(ledger.answer_for("printer", "a"), None);
    assert_eq!(ledger.answer_for("", "b"), None);
    assert_eq!(ledger.answer_for("printer", "c"), Some(Answer::Allowed));

    fs::write(&path, "printer\ta\tallowed\n".repeat(2000)).expect("written");
    assert_eq!(Ledger::open(&path).answer_for("printer", "a"), None);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_new_caller_puts_a_question_up_and_goes_unanswered_until_the_owner_says() {
    let folder = scratch("asked");
    let desk = Desk::open(&folder.join("senders"));
    assert!(desk.asking(Instant::now()).is_none());
    assert_eq!(
        desk.admit(
            "printer",
            &caller(20),
            "Allow printing?",
            "The body.",
            NO_WAIT
        ),
        Verdict::Unanswered
    );
    let question = desk.asking(Instant::now()).expect("a question");
    assert_eq!(question.title, "Allow printing?");
    assert_eq!(question.body, "The body.");

    desk.answer(question.id, Answer::Allowed);
    assert!(desk.asking(Instant::now()).is_none());
    assert_eq!(
        desk.admit("printer", &caller(20), "t", "b", NO_WAIT),
        Verdict::Allowed
    );
    // And in the next session, without being asked again.
    let next = Desk::open(&folder.join("senders"));
    assert_eq!(
        next.admit("printer", &caller(20), "t", "b", NO_WAIT),
        Verdict::Allowed
    );
    assert!(next.asking(Instant::now()).is_none());
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_caller_waiting_at_the_desk_is_let_in_the_moment_the_owner_says_yes() {
    let folder = scratch("waiting");
    let desk = Arc::new(Desk::open(&folder.join("senders")));
    let waiting = Arc::clone(&desk);
    let service = std::thread::spawn(move || {
        waiting.admit("printer", &caller(20), "t", "b", Duration::from_secs(30))
    });
    let asked = Instant::now();
    let question = loop {
        if let Some(question) = desk.asking(Instant::now()) {
            break question;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(10),
            "no question came"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    desk.answer(question.id, Answer::Allowed);
    assert_eq!(service.join().expect("the service"), Verdict::Allowed);
    assert!(
        asked.elapsed() < Duration::from_secs(20),
        "the caller sat out its whole wait after the answer was given"
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_refused_caller_is_turned_away_without_the_panel_being_troubled_again() {
    let folder = scratch("refused");
    let desk = Desk::open(&folder.join("senders"));
    let _unanswered = desk.admit("printer", &caller(20), "t", "b", NO_WAIT);
    let question = desk.asking(Instant::now()).expect("a question");
    desk.answer(question.id, Answer::Refused);
    for _ in 0..3 {
        assert_eq!(
            desk.admit("printer", &caller(20), "t", "b", NO_WAIT),
            Verdict::Refused
        );
        assert!(desk.asking(Instant::now()).is_none());
    }
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn one_question_is_up_at_a_time_and_another_waits_for_the_panel_to_be_quiet() {
    let folder = scratch("one");
    let desk = Desk::open(&folder.join("senders"));
    let _first = desk.admit("printer", &caller(20), "first", "b", NO_WAIT);
    let _second = desk.admit("printer", &caller(21), "second", "b", NO_WAIT);
    let question = desk.asking(Instant::now()).expect("a question");
    assert_eq!(question.title, "first");
    desk.answer(question.id, Answer::Allowed);

    // Straight after an answer the second caller is not asked about yet.
    assert_eq!(
        desk.admit("printer", &caller(21), "second", "b", NO_WAIT),
        Verdict::Unanswered
    );
    assert!(desk.asking(Instant::now()).is_none());
    // Once the panel has been quiet a while, it is.
    desk.state().closed = Instant::now().checked_sub(QUIET_AFTER_A_QUESTION);
    let _again = desk.admit("printer", &caller(21), "second", "b", NO_WAIT);
    assert_eq!(
        desk.asking(Instant::now()).expect("a question").title,
        "second"
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn an_answer_to_a_question_that_has_gone_changes_nothing() {
    let folder = scratch("stale");
    let desk = Desk::open(&folder.join("senders"));
    let _unanswered = desk.admit("printer", &caller(20), "t", "b", NO_WAIT);
    let question = desk.asking(Instant::now()).expect("a question");
    desk.answer(question.id + 1, Answer::Allowed);
    assert_eq!(desk.asking(Instant::now()), Some(question));
    assert_eq!(
        desk.admit("printer", &caller(20), "t", "b", NO_WAIT),
        Verdict::Unanswered
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_question_whose_caller_gave_up_comes_down_on_its_own() {
    let folder = scratch("gave-up");
    let desk = Desk::open(&folder.join("senders"));
    let _unanswered = desk.admit("printer", &caller(20), "t", "b", NO_WAIT);
    let soon = Instant::now() + QUESTION_LIFE / 2;
    assert!(desk.asking(soon).is_some());
    let later = Instant::now() + QUESTION_LIFE + Duration::from_secs(1);
    assert!(desk.asking(later).is_none());
    // Nothing was decided: the caller is neither allowed nor refused.
    assert_eq!(
        Ledger::open(&folder.join("senders")).answer_for("printer", &caller(20).key()),
        None
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn switching_a_service_off_takes_its_question_down_and_forgets_its_refusals() {
    let folder = scratch("off");
    let desk = Desk::open(&folder.join("senders"));
    let _unanswered = desk.admit("printer", &caller(20), "t", "b", NO_WAIT);
    let question = desk.asking(Instant::now()).expect("a question");
    desk.answer(question.id, Answer::Refused);
    desk.state().closed = None;
    let _unanswered = desk.admit("printer", &caller(21), "t", "b", NO_WAIT);
    let question = desk.asking(Instant::now()).expect("a question");
    desk.answer(question.id, Answer::Allowed);
    desk.state().closed = None;
    let _unanswered = desk.admit("printer", &caller(22), "t", "b", NO_WAIT);
    assert!(desk.asking(Instant::now()).is_some());

    desk.closed("printer");
    assert!(desk.asking(Instant::now()).is_none());
    // While it is off nobody is let in or asked about, whatever was said.
    assert_eq!(
        desk.admit("printer", &caller(22), "t", "b", NO_WAIT),
        Verdict::Unanswered
    );
    assert!(desk.asking(Instant::now()).is_none());

    desk.opened("printer");
    desk.state().closed = None;
    assert_eq!(
        desk.admit("printer", &caller(21), "t", "b", NO_WAIT),
        Verdict::Allowed
    );
    // The refused caller is asked about afresh.
    assert_eq!(
        desk.admit("printer", &caller(20), "t", "b", NO_WAIT),
        Verdict::Unanswered
    );
    assert!(desk.asking(Instant::now()).is_some());
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_caller_waiting_on_a_service_that_is_switched_off_is_sent_away_at_once() {
    let folder = scratch("off-waiting");
    let desk = Arc::new(Desk::open(&folder.join("senders")));
    let waiting = Arc::clone(&desk);
    let service = std::thread::spawn(move || {
        waiting.admit("printer", &caller(20), "t", "b", Duration::from_secs(30))
    });
    let asked = Instant::now();
    while desk.asking(Instant::now()).is_none() {
        assert!(
            asked.elapsed() < Duration::from_secs(10),
            "no question came"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    desk.closed("printer");
    assert_eq!(service.join().expect("the service"), Verdict::Unanswered);
    assert!(asked.elapsed() < Duration::from_secs(20));
    assert!(desk.asking(Instant::now()).is_none());
    let _ignored = fs::remove_dir_all(&folder);
}
