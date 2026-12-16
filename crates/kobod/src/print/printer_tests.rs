use super::*;
use crate::callers::{Answer, Ledger};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A sender on a home network. Not an address a machine running these tests
/// is likely to have a neighbour at, since a neighbour's hardware address
/// would be what its answer is kept under.
const SENDER: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 203, 0, 113));
const STRANGER: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 203, 0, 114));
const HOST: &str = "kobo-abc123.local:631";

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "kobo-printer-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ignored = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn clara() -> Identity {
    Identity {
        name: "Kobo Clara BW".to_owned(),
        id: [0xab; 16],
        panel: (1072, 1448),
    }
}

struct Bench {
    folder: PathBuf,
    printer: Printer,
    desk: Arc<Desk>,
    arrived: Arc<Mutex<Vec<Document>>>,
}

impl Bench {
    /// A printer whose owner has already said yes to [`SENDER`].
    fn new(name: &str) -> Self {
        Self::naming(name, Box::new(|_| None))
    }

    /// The same, finding out what senders call themselves from `names`.
    fn naming(name: &str, names: Box<dyn Fn(IpAddr) -> Option<String> + Send + Sync>) -> Self {
        let folder = scratch(name);
        let senders = folder.join("senders");
        Ledger::open(&senders)
            .record(super::super::SERVICE, &SENDER.to_string(), Answer::Allowed)
            .expect("an answer kept");
        let desk = Arc::new(Desk::open(&senders));
        let arrived = Arc::new(Mutex::new(Vec::new()));
        let told = Arc::clone(&arrived);
        let printer = Printer::new(
            clara(),
            Pile::new(&folder.join("pages")),
            Arc::clone(&desk),
            Box::new(move |document| told.lock().expect("the list").push(document.clone())),
        )
        .waiting(Duration::from_millis(30))
        .naming(names);
        Self {
            folder,
            printer,
            desk,
            arrived,
        }
    }

    fn pile(&self) -> Pile {
        Pile::new(&self.folder.join("pages"))
    }

    /// Sends a request and reads the answer back.
    fn ask(&self, peer: IpAddr, request: impl AsRef<[u8]>) -> Request {
        let answer = self.printer.answer(peer, HOST, &mut request.as_ref());
        Request::read(&mut answer.as_slice()).expect("an answer that reads back")
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ignored = std::fs::remove_dir_all(&self.folder);
    }
}

/// A request for `operation`, with `set` adding its attributes.
fn request(operation: u16, set: impl FnOnce(&mut Response)) -> Vec<u8> {
    // A request has the shape of an answer, with the operation where the
    // outcome goes.
    let mut request = Response::new((2, 0), operation, 5);
    request.set(
        "printer-uri",
        &[Value::Uri(format!("ipp://{HOST}/ipp/print"))],
    );
    set(&mut request);
    request.finish()
}

/// A document of `pages` small grey pages in the standard format.
fn document(pages: usize) -> Vec<u8> {
    let mut bytes = b"RaS2".to_vec();
    for page in 0..pages {
        let mut header = vec![0_u8; 1796];
        let mut put =
            |at: usize, value: u32| header[at..at + 4].copy_from_slice(&value.to_be_bytes());
        put(372, 8);
        put(376, 4);
        put(384, 8);
        put(388, 8);
        put(392, 8);
        put(400, 18);
        bytes.extend(header);
        // One row that stands for all four, one run of eight pixels.
        bytes.extend_from_slice(&[3, 7, u8::try_from(page).expect("a shade")]);
    }
    bytes
}

fn print(name: &str, pages: usize) -> Vec<u8> {
    let mut bytes = request(operation::PRINT_JOB, |request| {
        request.set("requesting-user-name", &[Value::Name("asha".to_owned())]);
        request.set("job-name", &[Value::Name(name.to_owned())]);
        request.set(
            "document-format",
            &[Value::Mime("image/pwg-raster".to_owned())],
        );
    });
    bytes.extend(document(pages));
    bytes
}

fn id_of(answer: &Request) -> i32 {
    answer.integer("job-id").expect("a job")
}

#[test]
fn the_paper_is_the_panel_at_the_resolution_asked_for() {
    let clara = clara();
    assert_eq!(clara.paper(), (9077, 12260));
    assert_eq!(clara.paper_name(), "custom_screen_90.77x122.6mm");
    // Turned back into dots the way a sender does it, rounding or cutting,
    // the page is the panel.
    for (hundredths, pixels) in [(9077_u32, 1072_u32), (12260, 1448)] {
        assert_eq!(hundredths * 300 / 2540, pixels);
        assert_eq!((hundredths * 300 + 1270) / 2540, pixels);
    }
    assert_eq!(
        clara.uuid(),
        "abababab-abab-4bab-abab-abababababab",
        "the identifier is not in the form senders expect"
    );
}

#[test]
fn a_page_is_kept_at_no_more_than_the_page_view_will_open() {
    let limits = clara().limits();
    assert_eq!(limits.kept_pixels, 4 * 1072 * 1448);
    let large = Identity {
        panel: (1680, 2240),
        ..clara()
    };
    assert_eq!(large.limits().kept_pixels, kobo_image::MAX_PIXELS);
}

#[test]
fn anyone_on_the_network_is_told_what_the_printer_is_without_the_owner_being_asked() {
    let bench = Bench::new("describe");
    let answer = bench.ask(STRANGER, request(operation::GET_PRINTER_ATTRIBUTES, |_| {}));
    assert_eq!(answer.operation, status::OK);
    assert_eq!(answer.id, 5);
    assert_eq!(
        answer.text("printer-uri-supported").as_deref(),
        Some("ipp://kobo-abc123.local:631/ipp/print")
    );
    assert_eq!(
        answer.text("printer-more-info").as_deref(),
        Some("http://kobo-abc123.local:631/")
    );
    assert_eq!(
        answer.text("printer-name").as_deref(),
        Some("Kobo Clara BW")
    );
    assert_eq!(
        answer.texts("document-format-supported"),
        ["image/pwg-raster", "image/urf", "application/octet-stream"]
    );
    assert_eq!(
        answer.texts("urf-supported"),
        ["V1.4", "CP1", "W8", "RS300"]
    );
    assert_eq!(answer.texts("media-ready"), ["custom_screen_90.77x122.6mm"]);
    assert_eq!(answer.integer("printer-state"), Some(3));
    assert_eq!(answer.boolean("color-supported"), Some(false));
    // It does not claim a profile whose required operations it lacks.
    assert_eq!(answer.texts("ipp-features-supported"), ["none"]);
    // What a sender that needs no driver looks for before it will list a
    // printer at all.
    for needed in [
        "media-col-default",
        "media-col-ready",
        "media-col-database",
        "media-size-supported",
        "media-top-margin-supported",
        "media-bottom-margin-supported",
        "media-left-margin-supported",
        "media-right-margin-supported",
        "pwg-raster-document-resolution-supported",
        "pwg-raster-document-type-supported",
        "printer-uuid",
        "printer-state-reasons",
        "ipp-versions-supported",
        "ipp-features-supported",
        "operations-supported",
        "pdl-override-supported",
        "compression-supported",
        "queued-job-count",
        "printer-up-time",
        "printer-make-and-model",
        "sides-supported",
        "print-color-mode-supported",
    ] {
        assert!(
            answer
                .attributes
                .iter()
                .any(|attribute| attribute.name == needed),
            "the printer does not say its {needed}"
        );
    }
    assert!(bench.desk.asking(Instant::now()).is_none());
}

#[test]
fn a_sender_that_asks_for_a_few_attributes_is_given_those() {
    let bench = Bench::new("few");
    let answer = bench.ask(
        STRANGER,
        request(operation::GET_PRINTER_ATTRIBUTES, |request| {
            request.set(
                "requested-attributes",
                &[
                    Value::keyword("printer-state"),
                    Value::keyword("media-ready"),
                ],
            );
        }),
    );
    let named: Vec<&str> = answer
        .attributes
        .iter()
        .filter(|attribute| attribute.group == ipp::PRINTER)
        .map(|attribute| attribute.name.as_str())
        .collect();
    assert_eq!(named, ["printer-state", "media-ready"]);
}

#[test]
fn pages_from_an_allowed_sender_land_in_the_pile_under_the_name_they_were_printed_as() {
    let bench = Bench::new("lands");
    let answer = bench.ask(SENDER, print("Boarding pass", 2));
    assert_eq!(answer.operation, status::OK);
    assert_eq!(answer.integer("job-state"), Some(9));
    assert_eq!(answer.integer("job-impressions-completed"), Some(2));
    assert_eq!(
        answer.text("job-state-reasons").as_deref(),
        Some("job-completed-successfully")
    );
    assert_eq!(
        answer.text("job-uri").as_deref(),
        Some(format!("ipp://{HOST}/ipp/print/{}", id_of(&answer)).as_str())
    );
    let documents = bench.pile().documents();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].title, "Boarding pass");
    assert_eq!(documents[0].pages, 2);
    assert_eq!(*bench.arrived.lock().expect("the list"), documents);
}

#[test]
fn a_sender_the_owner_has_not_answered_about_is_told_to_try_again_and_the_owner_is_asked() {
    let bench = Bench::new("asked");
    let answer = bench.ask(STRANGER, print("Leaflet", 1));
    assert_eq!(answer.operation, status::BUSY);
    assert!(bench.pile().documents().is_empty());
    let question = bench.desk.asking(Instant::now()).expect("a question");
    assert_eq!(question.title, "Allow printing?");
    // Named by its address: the login it sent is not the device's name.
    assert_eq!(
        question.body,
        "10.203.0.114 wants to print to this Kobo. \
         Your answer is remembered for this sender."
    );

    bench.desk.answer(question.id, Answer::Allowed);
    let answer = bench.ask(STRANGER, print("Leaflet", 1));
    assert_eq!(answer.operation, status::OK);
    assert_eq!(bench.pile().documents().len(), 1);
}

#[test]
fn a_refused_sender_is_turned_away_and_nothing_of_theirs_is_kept() {
    let bench = Bench::new("refused");
    let _first = bench.ask(STRANGER, request(operation::VALIDATE_JOB, |_| {}));
    let question = bench.desk.asking(Instant::now()).expect("a question");
    bench.desk.answer(question.id, Answer::Refused);
    for asked in [
        request(operation::VALIDATE_JOB, |_| {}),
        request(operation::CREATE_JOB, |_| {}),
        print("Leaflet", 1),
    ] {
        assert_eq!(bench.ask(STRANGER, asked).operation, status::FORBIDDEN);
    }
    assert!(bench.pile().documents().is_empty());
    assert!(bench.desk.asking(Instant::now()).is_none());
    assert!(bench.arrived.lock().expect("the list").is_empty());
}

#[test]
fn a_job_made_first_and_sent_its_document_after_is_kept_the_same_way() {
    let bench = Bench::new("two-steps");
    let made = bench.ask(
        SENDER,
        request(operation::CREATE_JOB, |request| {
            request.set("job-name", &[Value::Name("Recipe".to_owned())]);
        }),
    );
    assert_eq!(made.operation, status::OK);
    assert_eq!(made.integer("job-state"), Some(3));
    let id = id_of(&made);

    let mut send = request(operation::SEND_DOCUMENT, |request| {
        request.set("job-id", &[Value::Integer(id)]);
        request.set("last-document", &[Value::Boolean(true)]);
    });
    send.extend(document(3));
    let outcome = bench.ask(SENDER, send);
    assert_eq!(outcome.operation, status::OK);
    assert_eq!(outcome.integer("job-state"), Some(9));
    let documents = bench.pile().documents();
    assert_eq!(
        (documents[0].title.as_str(), documents[0].pages),
        ("Recipe", 3)
    );

    // A job takes one document. A second for the same job is not possible.
    let mut again = request(operation::SEND_DOCUMENT, |request| {
        request.set("job-id", &[Value::Integer(id)]);
    });
    again.extend(document(1));
    assert_eq!(bench.ask(SENDER, again).operation, status::NOT_POSSIBLE);
    assert_eq!(bench.pile().documents().len(), 1);
}

#[test]
fn a_job_is_named_by_its_address_when_a_sender_gives_no_number() {
    let bench = Bench::new("by-address");
    let id = id_of(&bench.ask(SENDER, print("Map", 1)));
    let answer = bench.ask(
        SENDER,
        request(operation::GET_JOB_ATTRIBUTES, |request| {
            request.set(
                "job-uri",
                &[Value::Uri(format!("ipp://{HOST}/ipp/print/{id}"))],
            );
        }),
    );
    assert_eq!(answer.operation, status::OK);
    assert_eq!(answer.text("job-name").as_deref(), Some("Map"));
}

#[test]
fn a_job_is_shown_only_to_the_sender_that_made_it() {
    let bench = Bench::new("private");
    let id = id_of(&bench.ask(SENDER, print("Payslip", 1)));
    let by_number = |request: &mut Response| request.set("job-id", &[Value::Integer(id)]);
    let finished = |request: &mut Response| {
        request.set("which-jobs", &[Value::keyword("completed")]);
    };

    let mine = bench.ask(SENDER, request(operation::GET_JOBS, finished));
    assert_eq!(mine.text("job-name").as_deref(), Some("Payslip"));

    let theirs = bench.ask(STRANGER, request(operation::GET_JOBS, finished));
    assert_eq!(theirs.operation, status::OK);
    assert_eq!(theirs.text("job-name"), None);
    for operation in [operation::GET_JOB_ATTRIBUTES, operation::CANCEL_JOB] {
        assert_eq!(
            bench.ask(STRANGER, request(operation, by_number)).operation,
            status::NOT_FOUND
        );
    }
    // Looking at jobs is not sending pages, so nobody was asked about.
    assert!(bench.desk.asking(Instant::now()).is_none());
}

#[test]
fn a_job_cancelled_before_its_document_takes_no_document() {
    let bench = Bench::new("cancelled");
    let id = id_of(&bench.ask(SENDER, request(operation::CREATE_JOB, |_| {})));
    let by_number = |request: &mut Response| request.set("job-id", &[Value::Integer(id)]);
    assert_eq!(
        bench
            .ask(SENDER, request(operation::CANCEL_JOB, by_number))
            .operation,
        status::OK
    );
    let mut send = request(operation::SEND_DOCUMENT, by_number);
    send.extend(document(1));
    assert_eq!(bench.ask(SENDER, send).operation, status::NOT_POSSIBLE);
    assert!(bench.pile().documents().is_empty());
    // Cancelled once is cancelled; there is nothing left to cancel.
    assert_eq!(
        bench
            .ask(SENDER, request(operation::CANCEL_JOB, by_number))
            .operation,
        status::NOT_POSSIBLE
    );
}

#[test]
fn cancelling_my_jobs_leaves_another_senders_alone() {
    let bench = Bench::new("cancel-mine");
    let stranger_key = STRANGER.to_string();
    let _asked = bench.ask(STRANGER, request(operation::VALIDATE_JOB, |_| {}));
    let question = bench.desk.asking(Instant::now()).expect("a question");
    bench.desk.answer(question.id, Answer::Allowed);
    let mine = id_of(&bench.ask(SENDER, request(operation::CREATE_JOB, |_| {})));
    let theirs = id_of(&bench.ask(STRANGER, request(operation::CREATE_JOB, |_| {})));
    assert_eq!(
        bench
            .ask(SENDER, request(operation::CANCEL_MY_JOBS, |_| {}))
            .operation,
        status::OK
    );
    let jobs = bench.printer.jobs();
    let stage = |id: i32| {
        jobs.kept
            .iter()
            .find(|job| job.id == id)
            .expect("the job")
            .stage
    };
    assert_eq!(stage(mine), Stage::Canceled);
    assert_eq!(stage(theirs), Stage::Pending);
    assert!(jobs.kept.iter().any(|job| job.owner == stranger_key));
}

#[test]
fn a_document_that_is_not_page_pictures_is_refused_and_not_kept() {
    let bench = Bench::new("not-pages");
    let mut pdf = request(operation::PRINT_JOB, |request| {
        request.set(
            "document-format",
            &[Value::Mime("application/pdf".to_owned())],
        );
    });
    pdf.extend_from_slice(b"%PDF-1.7");
    assert_eq!(
        bench.ask(SENDER, pdf).operation,
        status::FORMAT_NOT_SUPPORTED
    );

    let mut unnamed = request(operation::PRINT_JOB, |_| {});
    unnamed.extend_from_slice(b"%PDF-1.7 with no word about what it is");
    let answer = bench.ask(SENDER, unnamed);
    assert_eq!(answer.operation, status::DOCUMENT_FORMAT_ERROR);
    assert_eq!(answer.integer("job-state"), Some(8));

    let mut packed = request(operation::PRINT_JOB, |request| {
        request.set("compression", &[Value::keyword("gzip")]);
    });
    packed.extend(document(1));
    assert_eq!(
        bench.ask(SENDER, packed).operation,
        status::COMPRESSION_NOT_SUPPORTED
    );

    let mut no_pages = request(operation::PRINT_JOB, |_| {});
    no_pages.extend(document(0));
    assert_eq!(
        bench.ask(SENDER, no_pages).operation,
        status::DOCUMENT_FORMAT_ERROR
    );

    let mut cut_short = request(operation::PRINT_JOB, |_| {});
    let whole = document(2);
    cut_short.extend_from_slice(&whole[..whole.len() - 2]);
    let answer = bench.ask(SENDER, cut_short);
    assert_eq!(answer.integer("job-state"), Some(8));

    assert!(bench.pile().documents().is_empty());
    assert!(bench.arrived.lock().expect("the list").is_empty());
    assert_eq!(
        std::fs::read_dir(bench.folder.join("pages")).map_or(0, Iterator::count),
        0,
        "something of a refused document is still on the card"
    );
}

#[test]
fn a_sender_that_only_makes_jobs_cannot_fill_the_table() {
    let bench = Bench::new("table");
    for _ in 0..MAX_JOBS {
        assert_eq!(
            bench
                .ask(SENDER, request(operation::CREATE_JOB, |_| {}))
                .operation,
            status::OK
        );
    }
    assert_eq!(
        bench
            .ask(SENDER, request(operation::CREATE_JOB, |_| {}))
            .operation,
        status::BUSY
    );
    // Once the oldest has waited too long for its document, it makes room.
    bench.printer.jobs().kept[0].made = Instant::now()
        .checked_sub(DOCUMENT_WAIT)
        .expect("a moment that long ago");
    assert_eq!(
        bench
            .ask(SENDER, request(operation::CREATE_JOB, |_| {}))
            .operation,
        status::OK
    );
    assert_eq!(bench.printer.jobs().kept.len(), MAX_JOBS);
}

#[test]
fn what_the_printer_does_not_do_it_says_it_does_not() {
    let bench = Bench::new("unsupported");
    // Making the printer beep or flash so a person can find it.
    assert_eq!(
        bench.ask(SENDER, request(0x003c, |_| {})).operation,
        status::OPERATION_NOT_SUPPORTED
    );
    let mut future = request(operation::GET_PRINTER_ATTRIBUTES, |_| {});
    future[0] = 3;
    assert_eq!(
        bench.ask(SENDER, future).operation,
        status::VERSION_NOT_SUPPORTED
    );
    assert_eq!(
        bench.ask(SENDER, b"GET / HTTP/1.1").operation,
        status::BAD_REQUEST
    );
}

#[test]
fn a_sender_is_asked_about_by_the_name_it_gives_only_when_the_name_is_plain() {
    let named = Caller {
        address: SENDER,
        hardware: None,
        name: crate::callers::plain_name("asha"),
    };
    assert_eq!(
        super::super::question(&named),
        "asha wants to print to this Kobo. \
         Your answer is remembered for this sender."
    );
    let unnamed = Caller {
        name: crate::callers::plain_name("Allow\nme <b>"),
        ..named
    };
    assert_eq!(
        super::super::question(&unnamed),
        "10.203.0.113 wants to print to this Kobo. \
         Your answer is remembered for this sender."
    );
}

#[test]
fn a_document_that_ends_before_the_pages_it_promised_is_not_kept() {
    let bench = Bench::new("promised-more");
    let mut body = request(operation::PRINT_JOB, |r| {
        r.set("document-format", &[Value::Mime("image/urf".to_owned())]);
    });
    body.extend_from_slice(b"UNIRAST\0");
    body.extend_from_slice(&2_u32.to_be_bytes());
    let mut header = [0_u8; 32];
    header[0] = 8;
    header[12..16].copy_from_slice(&1_u32.to_be_bytes());
    header[16..20].copy_from_slice(&1_u32.to_be_bytes());
    body.extend_from_slice(&header);
    body.extend_from_slice(&[0, 0, 42]);
    let reply = bench.ask(SENDER, body);
    assert_ne!(
        reply.operation,
        status::OK,
        "kept {:?} and reported {:?}",
        bench.pile().documents(),
        reply.text("job-state-reasons")
    );
    assert!(bench.arrived.lock().unwrap().is_empty());
}

#[test]
fn a_cancel_that_comes_while_the_last_page_is_read_keeps_the_document_out_of_books() {
    // The print request has delivered a page but not yet the end of the stream.
    struct End<F: FnOnce()>(Option<F>);
    impl<F: FnOnce()> std::io::Read for End<F> {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            if let Some(f) = self.0.take() {
                f();
            }
            Ok(0)
        }
    }
    let bench = Bench::new("cancel-at-the-end");
    let made = bench.ask(SENDER, request(operation::CREATE_JOB, |_| {}));
    let id = id_of(&made);
    let job = |op| request(op, |r| r.set("job-id", &[Value::Integer(id)]));
    let mut body = job(operation::SEND_DOCUMENT);
    body.extend(document(1));
    let mut stream = body.as_slice().chain(End(Some(|| {
        let reply = bench.ask(SENDER, job(operation::CANCEL_JOB));
        assert_eq!(reply.operation, status::OK);
    })));
    let response = bench.printer.answer(SENDER, HOST, &mut stream);
    let reply = Request::read(&mut response.as_slice()).unwrap();
    assert!(
        bench.pile().documents().is_empty(),
        "cancel accepted but reported {:?}",
        reply.text("job-state-reasons")
    );
}

#[test]
fn a_document_is_named_after_the_file_it_was_printed_from_when_the_sender_says() {
    let bench = Bench::new("file-name");
    let mut bytes = request(operation::PRINT_JOB, |request| {
        request.set("job-name", &[Value::Name("Photo".to_owned())]);
        request.set(
            "document-name",
            &[Value::Name("Lisbon tram.jpg".to_owned())],
        );
        request.set(
            "document-format",
            &[Value::Mime("image/pwg-raster".to_owned())],
        );
    });
    bytes.extend(document(1));
    assert_eq!(bench.ask(SENDER, bytes).operation, status::OK);
    assert_eq!(bench.pile().documents()[0].title, "Lisbon tram.jpg");
}

#[test]
fn a_job_made_first_takes_the_file_name_its_pages_arrive_with() {
    let bench = Bench::new("file-name-later");
    let made = bench.ask(
        SENDER,
        request(operation::CREATE_JOB, |request| {
            request.set("job-name", &[Value::Name("Untitled".to_owned())]);
        }),
    );
    let id = id_of(&made);
    let mut send = request(operation::SEND_DOCUMENT, |request| {
        request.set("job-id", &[Value::Integer(id)]);
        request.set("last-document", &[Value::Boolean(true)]);
        request.set("document-name", &[Value::Name("Payslip.pdf".to_owned())]);
    });
    send.extend(document(1));
    assert_eq!(bench.ask(SENDER, send).operation, status::OK);
    assert_eq!(bench.pile().documents()[0].title, "Payslip.pdf");
}

#[test]
fn a_new_sender_is_asked_about_by_the_name_it_gives_itself_on_the_network() {
    let looked_up = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&looked_up);
    let bench = Bench::naming(
        "named",
        Box::new(move |address| {
            seen.lock().expect("the list").push(address);
            Some("Asha\u{2019}s laptop".to_owned())
        }),
    );
    for _ in 0..3 {
        assert_eq!(
            bench.ask(STRANGER, print("Leaflet", 1)).operation,
            status::BUSY
        );
    }
    let question = bench.desk.asking(Instant::now()).expect("a question");
    assert_eq!(
        question.body,
        "Asha\u{2019}s laptop wants to print to this Kobo. \
         Your answer is remembered for this sender."
    );
    // Asked once, however often the sender tries again while it waits.
    assert_eq!(*looked_up.lock().expect("the list"), [STRANGER]);
}

#[test]
fn a_sender_that_gives_no_fit_name_on_the_network_is_named_by_its_address_not_its_login() {
    let bench = Bench::naming("unnamed", Box::new(|_| Some("<b>me</b>".to_owned())));
    let _busy = bench.ask(STRANGER, print("Leaflet", 1));
    let question = bench.desk.asking(Instant::now()).expect("a question");
    assert!(
        question.body.starts_with("10.203.0.114 wants to print"),
        "{}",
        question.body
    );
}

#[test]
fn a_sender_already_answered_for_is_not_looked_up() {
    let looked_up = Arc::new(Mutex::new(0));
    let count = Arc::clone(&looked_up);
    let bench = Bench::naming(
        "known",
        Box::new(move |_| {
            *count.lock().expect("the count") += 1;
            None
        }),
    );
    assert_eq!(bench.ask(SENDER, print("Leaflet", 1)).operation, status::OK);
    assert_eq!(*looked_up.lock().expect("the count"), 0);
}
