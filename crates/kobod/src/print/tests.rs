use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "kobo-print-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ignored = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn reader(root: &Path) -> Reader {
    Reader {
        root: root.to_path_buf(),
        folder: root.join("data").join("printer"),
        inbox: root.join("inbox"),
        name: "Kobo Clara BW".to_owned(),
        panel: (1072, 1448),
    }
}

#[test]
fn the_printer_is_off_until_settings_says_on() {
    let root = scratch("switch");
    assert!(!switched_on(&root), "on with no switch file");
    let switch = root.join(SWITCH_FILE);
    fs::create_dir_all(switch.parent().expect("a folder")).expect("made");
    for (word, on) in [
        ("on", true),
        ("on\n", true),
        ("off", false),
        ("", false),
        ("ON", false),
        ("yes", false),
    ] {
        fs::write(&switch, word).expect("written");
        assert_eq!(switched_on(&root), on, "{word:?}");
    }
    let _ignored = fs::remove_dir_all(&root);
}

#[test]
fn the_switch_is_the_key_settings_writes_and_the_name_no_application_may_take() {
    assert_eq!(SWITCH_FILE, format!("state/settings/{}", printed::SWITCH));
    assert_eq!(printed::SWITCH, SERVICE);
    assert!(kobo_protocol::is_valid_key(SERVICE));
    assert!(kobo_app_store::is_public_reserved_app_id(SERVICE));
}

#[test]
fn a_service_with_the_switch_off_or_no_network_does_not_run() {
    let root = scratch("idle");
    let mut service = Service::new(reader(&root));
    service.tend(true);
    assert!(!service.running(), "running with the switch off");
    let switch = root.join(SWITCH_FILE);
    fs::create_dir_all(switch.parent().expect("a folder")).expect("made");
    fs::write(&switch, "on").expect("written");
    service.tend(false);
    assert!(!service.running(), "running with no network");
    // Not running, it lets nobody in and asks about nobody.
    let caller = Caller {
        address: "192.168.1.20".parse().expect("an address"),
        hardware: None,
        name: String::new(),
    };
    assert_eq!(
        service
            .desk()
            .admit(SERVICE, &caller, QUESTION_TITLE, "b", Duration::ZERO),
        crate::callers::Verdict::Unanswered
    );
    assert!(service.desk().asking(Instant::now()).is_none());
    let _ignored = fs::remove_dir_all(&root);
}

#[test]
fn a_new_service_clears_what_an_interrupted_print_left() {
    let root = scratch("leftover");
    let folder = root.join("data").join("printer");
    fs::create_dir_all(&folder).expect("made");
    fs::write(folder.join(".p000000000001-0.cbz.writing"), b"half").expect("written");
    let _service = Service::new(reader(&root));
    assert_eq!(fs::read_dir(&folder).expect("the folder").count(), 0);
    let _ignored = fs::remove_dir_all(&root);
}

#[test]
fn the_printer_keeps_the_identifier_it_first_made() {
    let root = scratch("identity");
    let first = identity(&root).expect("made");
    assert_ne!(first, [0; 16]);
    assert_eq!(identity(&root).expect("kept"), first);
    // One that cannot be read is made again, not half believed.
    fs::write(root.join(IDENTITY_FILE), "not an identifier").expect("written");
    let again = identity(&root).expect("made again");
    assert_ne!(again, first);
    assert_eq!(identity(&root).expect("kept"), again);
    assert_eq!(unhex(&hex(&first)), Some(first));
    assert_eq!(unhex("zz"), None);
    assert_eq!(unhex(&"é".repeat(16)), None);
    let _ignored = fs::remove_dir_all(&root);
}

#[test]
fn the_name_on_the_network_says_what_senders_need_to_list_the_printer() {
    let identity = Identity {
        name: "Kobo Clara BW".to_owned(),
        id: [0xab; 16],
        panel: (1072, 1448),
    };
    let names = names(&identity);
    assert_eq!(names.host_name(), "kobo-ababab.local");
    let query = discovery::parse_query(&{
        let mut packet = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in ["_universal", "_sub", "_ipp", "_tcp", "local"] {
            packet.push(u8::try_from(label.len()).expect("a label"));
            packet.extend_from_slice(label.as_bytes());
        }
        packet.extend_from_slice(&[0, 0, 12, 0, 1]);
        packet
    })
    .expect("a question");
    let answer = names
        .answer(&query, Ipv4Addr::new(192, 168, 1, 7), false)
        .expect("an answer");
    let has = |text: &str| {
        answer
            .windows(text.len() + 1)
            .any(|window| usize::from(window[0]) == text.len() && &window[1..] == text.as_bytes())
    };
    for pair in [
        "txtvers=1",
        "rp=ipp/print",
        "ty=Kobo Clara BW",
        "pdl=image/urf,image/pwg-raster",
        "URF=V1.4,CP1,W8,RS300",
        "UUID=abababab-abab-4bab-abab-abababababab",
        "Color=F",
        "Duplex=F",
    ] {
        assert!(has(pair), "the name does not say {pair}");
    }
    assert!(has("Kobo Clara BW"));
}

#[test]
fn an_arrived_document_leaves_a_notice_that_opens_it_in_books() {
    let root = scratch("notice");
    let library = root.join("card");
    let document = Document {
        file: printed::file_name(1_765_800_000_000, 0),
        title: "Boarding \"pass\"".to_owned(),
        pages: 2,
        printed_at: 1_765_800_000_000,
    };
    let kept = library.join(printed::FOLDER);
    fs::create_dir_all(&kept).expect("made");
    fs::write(kept.join(&document.file), b"pages").expect("written");

    let mut notices = crate::notices::Notices::open(&root.join("notices"));
    announce(&notices.inbox(), &document).expect("a notice left");
    assert_eq!(notices.collect(1_765_800_000_500), (1, 0));
    let shown = notices
        .announce(false, |_| kobo_ui::Glyph::Book)
        .expect("a card");
    assert_eq!(shown.card.heading, ARRIVED);
    assert_eq!(shown.card.line, "Boarding \"pass\"");
    let crate::notices::Opens::One(id) = shown.opens else {
        panic!("the card does not open one notice");
    };
    let (app, path) = notices.target(id, &library).expect("something to open");
    assert_eq!(app, "books");
    // Books knows the path as one of a printed document, and which.
    assert_eq!(printed::file_of(&path), Some(document.file.as_str()));
    let _ignored = fs::remove_dir_all(&root);
}

#[test]
fn every_word_the_printer_puts_on_the_panel_is_one_the_panel_can_hold() {
    assert!(ARRIVED.len() <= kobo_protocol::MAX_NOTICE_HEADING_LEN);
    assert_eq!(printed::plain_title(UNTITLED).as_deref(), Some(UNTITLED));
}

#[test]
fn switching_off_while_off_the_network_still_forgets_the_senders_turned_away() {
    use crate::callers::{Answer, Verdict};
    let root = scratch("off-while-offline");
    let mut service = Service::new(reader(&root));
    let switch = root.join(SWITCH_FILE);
    fs::create_dir_all(switch.parent().unwrap()).unwrap();
    fs::write(&switch, "on").unwrap();
    service.desk().opened(SERVICE);
    let caller = Caller {
        address: "192.168.1.20".parse().unwrap(),
        hardware: None,
        name: String::new(),
    };
    let admit = || {
        service
            .desk()
            .admit(SERVICE, &caller, QUESTION_TITLE, "b", Duration::ZERO)
    };
    assert_eq!(admit(), Verdict::Unanswered);
    let question = service.desk().asking(Instant::now()).unwrap();
    service.desk().answer(question.id, Answer::Refused);
    assert_eq!(admit(), Verdict::Refused);
    // The listener is already down because Wi-Fi disconnected.
    fs::write(&switch, "off").unwrap();
    service.tend(false);
    fs::write(&switch, "on").unwrap();
    service.desk().opened(SERVICE);
    let verdict = service
        .desk()
        .admit(SERVICE, &caller, QUESTION_TITLE, "b", Duration::ZERO);
    let _ = fs::remove_dir_all(root);
    assert_eq!(verdict, Verdict::Unanswered);
}
