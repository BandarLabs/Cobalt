use super::*;

const ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 7);

fn printer() -> Names {
    Names::new("kobo-ab12cd")
        .with(Service {
            instance: "Kobo Clara BW".to_owned(),
            kind: "_ipp._tcp".to_owned(),
            subtypes: vec!["_print".to_owned()],
            port: 631,
            text: vec![
                ("txtvers".to_owned(), "1".to_owned()),
                ("rp".to_owned(), "ipp/print".to_owned()),
            ],
        })
        .with(Service {
            instance: "Kobo Clara BW".to_owned(),
            kind: "_printer._tcp".to_owned(),
            subtypes: Vec::new(),
            port: 0,
            text: Vec::new(),
        })
}

/// A packet asking each of `questions`, as name, kind and class.
fn asking(id: u16, questions: &[(&str, u16, u16)]) -> Vec<u8> {
    let mut packet = Vec::new();
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&[0, 0]);
    packet.extend_from_slice(
        &u16::try_from(questions.len())
            .expect("a count")
            .to_be_bytes(),
    );
    packet.extend_from_slice(&[0; 6]);
    for (name, kind, class) in questions {
        packet.extend_from_slice(&encode_name(&labels(name)));
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&class.to_be_bytes());
    }
    packet
}

/// One record read back out of an answer.
#[derive(Debug)]
struct Read {
    owner: String,
    kind: u16,
    class: u16,
    ttl: u32,
    data: Vec<u8>,
}

struct Answered {
    id: u16,
    questions: usize,
    answers: Vec<Read>,
    extras: Vec<Read>,
}

fn read_answer(packet: &[u8]) -> Answered {
    let word = |at: usize| u16::from_be_bytes([packet[at], packet[at + 1]]);
    assert_eq!(word(2), 0x8400, "not marked as an answer from the owner");
    let questions = usize::from(word(4));
    let counts = [usize::from(word(6)), usize::from(word(10))];
    let mut at = 12;
    for _ in 0..questions {
        let (_, next) = decode_name(packet, at).expect("a question's name");
        at = next + 4;
    }
    let mut sections = Vec::new();
    for count in counts {
        let mut records = Vec::new();
        for _ in 0..count {
            let (owner, next) = decode_name(packet, at).expect("a record's name");
            let length = usize::from(word(next + 8));
            records.push(Read {
                owner: owner.join("."),
                kind: word(next),
                class: word(next + 2),
                ttl: (u32::from(word(next + 4)) << 16) | u32::from(word(next + 6)),
                data: packet[next + 10..next + 10 + length].to_vec(),
            });
            at = next + 10 + length;
        }
        sections.push(records);
    }
    assert_eq!(at, packet.len(), "bytes after the last record");
    let extras = sections.pop().expect("the extras");
    Answered {
        id: word(0),
        questions,
        answers: sections.pop().expect("the answers"),
        extras,
    }
}

fn answer_to(names: &Names, packet: &[u8], legacy: bool) -> Option<Answered> {
    let query = parse_query(packet)?;
    names
        .answer(&query, ADDRESS, legacy)
        .map(|answer| read_answer(&answer))
}

#[test]
fn a_device_looking_for_printers_is_told_of_this_one_and_where_it_listens() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("_ipp._tcp.local", TYPE_PTR, 1)]),
        false,
    )
    .expect("an answer");
    assert_eq!(answered.id, 0);
    assert_eq!(answered.questions, 0);
    assert_eq!(answered.answers.len(), 1);
    let pointer = &answered.answers[0];
    assert_eq!(pointer.owner, "_ipp._tcp.local");
    assert_eq!(pointer.kind, TYPE_PTR);
    assert_eq!(pointer.class, CLASS_INTERNET);
    assert_eq!(
        pointer.data,
        encode_name(&labels("Kobo Clara BW._ipp._tcp.local"))
    );

    // Where it listens, what it says of itself, and its address, sent along
    // so the device does not have to ask three more times.
    assert_eq!(answered.extras.len(), 3);
    let extra = |kind: u16| {
        answered
            .extras
            .iter()
            .find(|record| record.kind == kind)
            .expect("the record sent along")
    };
    let service = extra(TYPE_SRV);
    assert_eq!(service.owner, "Kobo Clara BW._ipp._tcp.local");
    assert_eq!(service.class, CLASS_INTERNET | TOP_BIT);
    assert_eq!(&service.data[4..6], &631_u16.to_be_bytes());
    assert_eq!(
        &service.data[6..],
        encode_name(&labels("kobo-ab12cd.local"))
    );
    assert_eq!(extra(TYPE_TXT).data, b"\x09txtvers=1\x0crp=ipp/print");
    assert_eq!(extra(TYPE_A).owner, "kobo-ab12cd.local");
    assert_eq!(extra(TYPE_A).data, ADDRESS.octets());
    assert_eq!(extra(TYPE_A).ttl, HOST_TTL);
}

#[test]
fn a_device_looking_for_the_narrower_kind_finds_it_too() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("_print._sub._ipp._tcp.local", TYPE_PTR, 1)]),
        false,
    )
    .expect("an answer");
    assert_eq!(answered.answers[0].owner, "_print._sub._ipp._tcp.local");
    assert_eq!(
        answered.answers[0].data,
        encode_name(&labels("Kobo Clara BW._ipp._tcp.local"))
    );
    assert!(answer_to(
        &printer(),
        &asking(0, &[("_scan._sub._ipp._tcp.local", TYPE_PTR, 1)]),
        false
    )
    .is_none());
}

#[test]
fn a_device_listing_every_kind_of_service_is_told_both_kinds() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("_services._dns-sd._udp.local", TYPE_PTR, 1)]),
        false,
    )
    .expect("an answer");
    let kinds: Vec<&[u8]> = answered
        .answers
        .iter()
        .map(|record| record.data.as_slice())
        .collect();
    assert_eq!(
        kinds,
        [
            encode_name(&labels("_ipp._tcp.local")).as_slice(),
            encode_name(&labels("_printer._tcp.local")).as_slice()
        ]
    );
}

#[test]
fn the_older_kind_of_printer_is_named_with_no_port_to_connect_to() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("Kobo Clara BW._printer._tcp.local", TYPE_SRV, 1)]),
        false,
    )
    .expect("an answer");
    assert_eq!(&answered.answers[0].data[4..6], &[0, 0]);
}

#[test]
fn names_are_matched_whatever_their_case_and_questions_about_others_go_unanswered() {
    let names = printer();
    assert!(answer_to(
        &names,
        &asking(0, &[("_IPP._TCP.LOCAL", TYPE_PTR, 1)]),
        false
    )
    .is_some());
    assert!(answer_to(
        &names,
        &asking(0, &[("KOBO-AB12CD.local", TYPE_A, 1)]),
        false
    )
    .is_some());
    assert!(answer_to(
        &names,
        &asking(0, &[("_airplay._tcp.local", TYPE_PTR, 1)]),
        false
    )
    .is_none());
    assert!(answer_to(
        &names,
        &asking(0, &[("another-host.local", TYPE_A, 1)]),
        false
    )
    .is_none());
    // The right name, asked for something it does not have.
    assert!(answer_to(
        &names,
        &asking(0, &[("_ipp._tcp.local", TYPE_TXT, 1)]),
        false
    )
    .is_none());
}

#[test]
fn a_device_that_already_lists_the_printer_is_not_told_again() {
    let names = printer();
    let mut packet = asking(0, &[("_ipp._tcp.local", TYPE_PTR, 1)]);
    packet[7] = 1;
    let known = |ttl: u32| {
        let mut record = encode_name(&labels("_ipp._tcp.local"));
        record.extend_from_slice(&TYPE_PTR.to_be_bytes());
        record.extend_from_slice(&CLASS_INTERNET.to_be_bytes());
        record.extend_from_slice(&ttl.to_be_bytes());
        let target = encode_name(&labels("Kobo Clara BW._ipp._tcp.local"));
        record.extend_from_slice(&u16::try_from(target.len()).expect("a length").to_be_bytes());
        record.extend_from_slice(&target);
        record
    };
    let fresh = [packet.clone(), known(SERVICE_TTL)].concat();
    assert!(answer_to(&names, &fresh, false).is_none());
    // One it is about to forget is told again.
    let fading = [packet, known(SERVICE_TTL / 2 - 1)].concat();
    assert!(answer_to(&names, &fading, false).is_some());
}

#[test]
fn a_program_asking_from_an_ordinary_port_is_answered_the_ordinary_way() {
    let answered = answer_to(
        &printer(),
        &asking(0x1234, &[("_ipp._tcp.local", TYPE_PTR, 1)]),
        true,
    )
    .expect("an answer");
    assert_eq!(answered.id, 0x1234);
    assert_eq!(answered.questions, 1);
    // Nothing it may keep for long, and nothing marked as replacing what a
    // device on the group knows.
    for record in answered.answers.iter().chain(&answered.extras) {
        assert!(record.ttl <= LEGACY_TTL);
        assert_eq!(record.class, CLASS_INTERNET);
    }
}

#[test]
fn asked_for_an_address_of_a_kind_it_does_not_have_the_reader_says_so() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("kobo-ab12cd.local", TYPE_AAAA, 1)]),
        false,
    )
    .expect("an answer");
    assert_eq!(answered.answers.len(), 1);
    assert_eq!(answered.answers[0].kind, TYPE_NSEC);
    assert!(answered.answers[0].data.ends_with(&[0, 1, 0x40]));
}

#[test]
fn asked_for_anything_under_its_name_the_reader_gives_its_address() {
    let answered = answer_to(
        &printer(),
        &asking(0, &[("kobo-ab12cd.local", TYPE_ANY, 1 | TOP_BIT)]),
        false,
    )
    .expect("an answer");
    assert_eq!(answered.answers.len(), 1);
    assert_eq!(answered.answers[0].kind, TYPE_A);
}

#[test]
fn the_reader_says_it_is_here_and_says_so_when_it_leaves() {
    let names = printer();
    let here = read_answer(&names.announcement(ADDRESS, false));
    // An address, and for each of the two services: the kind, the pointer,
    // where it listens and what it says, plus one narrower kind.
    assert_eq!(here.answers.len(), 10);
    assert!(here.answers.iter().all(|record| record.ttl > 0));
    let leaving = read_answer(&names.announcement(ADDRESS, true));
    assert_eq!(leaving.answers.len(), 10);
    assert!(leaving.answers.iter().all(|record| record.ttl == 0));
}

#[test]
fn a_host_name_is_made_safe_to_put_on_the_wire() {
    assert_eq!(
        Names::new("Kobo Clara_BW!").host_name(),
        "koboclarabw.local"
    );
    assert_eq!(Names::new("").host_name(), "reader.local");
    assert_eq!(Names::new("...").host_name(), "reader.local");
    assert_eq!(
        Names::new(&"a".repeat(100)).host_name().len(),
        63 + ".local".len()
    );
}

#[test]
fn packets_that_are_not_questions_are_passed_over() {
    assert!(parse_query(&[]).is_none());
    assert!(parse_query(&[0; 11]).is_none());
    // Somebody else's answer.
    assert!(parse_query(&printer().announcement(ADDRESS, false)).is_none());
    // A question cut short in the middle of its name.
    let whole = asking(0, &[("_ipp._tcp.local", TYPE_PTR, 1)]);
    assert!(parse_query(&whole[..20]).is_none());
    // A name that points at itself for ever.
    let mut looping = asking(0, &[]);
    looping[5] = 1;
    looping.extend_from_slice(&[0xc0, 12, 0, 12, 0, 1]);
    assert!(parse_query(&looping).is_none());
}

#[test]
fn a_question_in_a_class_that_is_not_the_networks_is_not_answered() {
    let query = parse_query(&asking(0, &[("_ipp._tcp.local", TYPE_PTR, 3)])).expect("a packet");
    assert!(query.questions.is_empty());
    assert!(printer().answer(&query, ADDRESS, false).is_none());
}

#[test]
fn a_value_too_long_for_its_length_is_left_out_whole() {
    let text = encode_text(&[
        ("ty".to_owned(), "x".repeat(300)),
        ("rp".to_owned(), "ipp/print".to_owned()),
    ]);
    assert_eq!(text, b"\x0crp=ipp/print");
    assert_eq!(encode_text(&[]), [0]);
}

#[test]
fn the_waiting_thread_answers_the_asker_directly_and_only_those_it_is_told_to() {
    let serve = |answers: bool| {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
        let at = socket.local_addr().expect("its address");
        let link = Link {
            group: None,
            address: Box::new(|_| Some(ADDRESS)),
            answers: Box::new(move |_| answers),
        };
        (
            Responder::serve(socket, printer(), link).expect("a responder"),
            at,
        )
    };
    let asker = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
    let question = asking(0x4242, &[("_ipp._tcp.local", TYPE_PTR, 1)]);
    let mut packet = [0_u8; MAX_PACKET];

    let (responder, at) = serve(true);
    asker
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a timeout");
    asker.send_to(&question, at).expect("sent");
    let (length, from) = asker.recv_from(&mut packet).expect("an answer");
    assert_eq!(from, at);
    let answered = read_answer(&packet[..length]);
    assert_eq!(answered.id, 0x4242);
    assert_eq!(answered.answers[0].kind, TYPE_PTR);
    drop(responder);

    let (_responder, at) = serve(false);
    asker
        .set_read_timeout(Some(Duration::from_millis(300)))
        .expect("a timeout");
    asker.send_to(&question, at).expect("sent");
    assert!(
        asker.recv_from(&mut packet).is_err(),
        "an asker that should be ignored was answered"
    );
}

/// An answer carrying `pointers`, as owner and target, the way a device
/// sends one.
fn answer_with(pointers: &[(&str, &str)]) -> Vec<u8> {
    let mut packet = Vec::new();
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0x8400_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&u16::try_from(pointers.len()).expect("a few").to_be_bytes());
    packet.extend_from_slice(&[0; 4]);
    for (owner, target) in pointers {
        packet.extend(encode_name(&labels(owner)));
        packet.extend_from_slice(&TYPE_PTR.to_be_bytes());
        packet.extend_from_slice(&CLASS_INTERNET.to_be_bytes());
        packet.extend_from_slice(&10_u32.to_be_bytes());
        let target = encode_name(&labels(target));
        packet.extend_from_slice(&u16::try_from(target.len()).expect("short").to_be_bytes());
        packet.extend(target);
    }
    packet
}

#[test]
fn the_name_most_services_share_is_the_devices_and_a_prefix_before_an_at_is_dropped() {
    let instances: Vec<Vec<String>> = [
        "Asha\u{2019}s laptop._screens._tcp.local",
        "3EE8A1054320@Asha\u{2019}s laptop._speakers._tcp.local",
        "Kitchen._printer._tcp.local",
    ]
    .iter()
    .map(|name| labels(name))
    .collect();
    assert_eq!(
        instance_name(&instances).as_deref(),
        Some("Asha\u{2019}s laptop")
    );
    assert_eq!(instance_name(&[]), None);
}

#[test]
fn only_pointers_in_an_answer_are_read_and_a_question_is_not_an_answer() {
    let answer = answer_with(&[(SERVICE_KINDS, "_screens._tcp.local")]);
    assert_eq!(
        pointers(&answer),
        [(labels(SERVICE_KINDS), labels("_screens._tcp.local"))]
    );
    assert!(pointers(&pointer_query(&[labels(SERVICE_KINDS)])).is_empty());
    assert!(pointers(&answer[..answer.len() - 3]).is_empty());
}

#[test]
fn a_device_asked_directly_says_its_kinds_of_service_and_then_its_name() {
    let device = UdpSocket::bind("127.0.0.1:0").expect("a device");
    let address = device.local_addr().expect("its address");
    let answering = std::thread::spawn(move || {
        let mut packet = [0_u8; 1500];
        let mut asked = Vec::new();
        for _ in 0..2 {
            let (length, from) = device.recv_from(&mut packet).expect("a question");
            let query = parse_query(&packet[..length]).expect("a question that reads");
            let names: Vec<String> = query.questions.iter().map(|q| q.name.join(".")).collect();
            let answer = if names == [SERVICE_KINDS] {
                answer_with(&[
                    (SERVICE_KINDS, "_screens._tcp.local"),
                    (SERVICE_KINDS, "_speakers._tcp.local"),
                ])
            } else {
                answer_with(&[
                    (
                        "_screens._tcp.local",
                        "Asha\u{2019}s laptop._screens._tcp.local",
                    ),
                    (
                        "_speakers._tcp.local",
                        "Asha\u{2019}s laptop._speakers._tcp.local",
                    ),
                ])
            };
            asked.push(names);
            device.send_to(&answer, from).expect("answered");
        }
        asked
    });
    assert_eq!(
        name_at(address, Ipv4Addr::LOCALHOST, Duration::from_secs(2)).as_deref(),
        Some("Asha\u{2019}s laptop")
    );
    assert_eq!(
        answering.join().expect("the device"),
        [
            vec![SERVICE_KINDS.to_owned()],
            vec![
                "_screens._tcp.local".to_owned(),
                "_speakers._tcp.local".to_owned()
            ]
        ]
    );
}

#[test]
fn a_device_that_does_not_answer_has_no_name_once_the_wait_is_over() {
    let silent = UdpSocket::bind("127.0.0.1:0").expect("a silent device");
    let started = Instant::now();
    assert_eq!(
        name_at(
            silent.local_addr().expect("its address"),
            Ipv4Addr::LOCALHOST,
            Duration::from_millis(200)
        ),
        None
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_phone_that_offers_its_services_under_an_identifier_is_named_by_its_host_name() {
    let device = UdpSocket::bind("127.0.0.1:0").expect("a device");
    let address = device.local_addr().expect("its address");
    let answering = std::thread::spawn(move || {
        let mut packet = [0_u8; 1500];
        for _ in 0..3 {
            let (length, from) = device.recv_from(&mut packet).expect("a question");
            let query = parse_query(&packet[..length]).expect("a question that reads");
            let asked = query.questions[0].name.join(".");
            let answer = if asked == SERVICE_KINDS {
                answer_with(&[
                    (SERVICE_KINDS, "_pairing._tcp.local"),
                    (SERVICE_KINDS, "_device._tcp.local"),
                ])
            } else if asked == "_pairing._tcp.local" {
                // The phone seen on a reader answered just so: one service
                // under an identifier, another under its addresses and flags.
                answer_with(&[
                    (
                        "_pairing._tcp.local",
                        "8064880F-89D8-4DB7-A5AD-A49BBDFF7846._pairing._tcp.local",
                    ),
                    (
                        "_device._tcp.local",
                        "74:42:18:06:8b:f1@fe80::7642:18ff:fe06:8bf1-supportsRP-26._device._tcp.local",
                    ),
                ])
            } else {
                assert_eq!(asked, "1.0.0.127.in-addr.arpa");
                answer_with(&[("1.0.0.127.in-addr.arpa", "Ashas-phone.local")])
            };
            device.send_to(&answer, from).expect("answered");
        }
    });
    assert_eq!(
        name_at(address, Ipv4Addr::LOCALHOST, Duration::from_secs(3)).as_deref(),
        Some("Ashas phone")
    );
    answering.join().expect("the device");
}

#[test]
fn an_identifier_is_not_taken_for_a_name() {
    assert!(is_identifier("8064880F-89D8-4DB7-A5AD-A49BBDFF7846"));
    assert!(is_identifier("74:42:18:06:8b:f1"));
    assert!(!is_identifier("Asha\u{2019}s laptop"));
    assert!(!is_identifier("Cafe"));
    assert_eq!(
        host_words(&labels("Ashas-phone.local")).as_deref(),
        Some("Ashas phone")
    );
    assert_eq!(host_words(&labels("0a6e23ff1234.local")), None);
}
