use super::coldest;
use std::time::{Duration, Instant};

/// Reads better than a bare bool at every call site below.
const BUSY: bool = true;
const IDLE: bool = false;

fn ago(seconds: u64) -> Instant {
    Instant::now()
        .checked_sub(Duration::from_secs(seconds))
        .unwrap_or_else(Instant::now)
}

#[test]
fn the_application_left_alone_longest_is_the_one_that_goes() {
    let seen = [(1, ago(30), IDLE), (2, ago(300), IDLE), (3, ago(5), IDLE)];
    assert_eq!(coldest(&seen, 3), Some(1));
}

#[test]
fn the_one_on_the_panel_is_never_stopped_even_when_it_is_the_oldest() {
    // The front application is the oldest here by a wide margin, because
    // `used` records when it was last brought forward rather than when it
    // was last touched. Stopping it would close what the reader is looking
    // at in order to open something else.
    let seen = [(1, ago(900), IDLE), (2, ago(10), IDLE)];
    assert_eq!(coldest(&seen, 1), Some(1));
}

#[test]
fn nothing_is_stopped_when_the_only_application_is_the_front_one() {
    let seen = [(7, ago(60), IDLE)];
    assert_eq!(coldest(&seen, 7), None);
}

#[test]
fn an_application_still_working_is_passed_over_for_a_newer_idle_one() {
    // The shape this exists for: an audiobook was started, took minutes to
    // write, and the owner read the news while it did. It is the oldest by
    // a long way and the only one with anything to lose, so the idle
    // application touched moments ago goes instead.
    let seen = [(1, ago(600), BUSY), (2, ago(20), IDLE), (3, ago(2), IDLE)];
    assert_eq!(coldest(&seen, 3), Some(1));
}

#[test]
fn work_in_flight_outweighs_any_amount_of_idleness() {
    let seen = [(1, ago(86_400), BUSY), (2, ago(1), IDLE)];
    assert_eq!(coldest(&seen, 9), Some(1));
}

#[test]
fn a_working_application_is_stopped_when_every_candidate_is_working() {
    // Refusing to open anything is worse than stopping something, so when
    // there is no idle candidate the oldest busy one still goes.
    let seen = [(1, ago(30), BUSY), (2, ago(300), BUSY), (3, ago(5), IDLE)];
    assert_eq!(coldest(&seen, 3), Some(1));
}

/// Ending the session takes every application down with it, so only the
/// Settings that ships with the runtime may ask, and only for the button under
/// a staged update. Any other caller is refused before the session can end.
#[test]
fn only_settings_may_end_the_session_and_return_to_the_reader() {
    let leave = kobo_protocol::DeviceRequest::ReturnToReader;
    assert!(super::system_request_allowed("settings", &leave));
    for caller in ["launcher", "store", "books", "todo"] {
        assert!(!super::system_request_allowed(caller, &leave), "{caller}");
    }
}

#[test]
fn platform_and_app_updates_have_separate_builtin_authorities() {
    use kobo_protocol::DeviceRequest;

    let platform = DeviceRequest::Update {
        url: "https://example.test/Cobalt.tgz".to_owned(),
        sha256: "a".repeat(64),
    };
    assert!(super::system_request_allowed("settings", &platform));
    assert!(!super::system_request_allowed("store", &platform));
    assert!(!super::system_request_allowed("todo", &platform));

    for request in [
        DeviceRequest::ReadAutoUpdate,
        DeviceRequest::SetAutoUpdate {
            cobalt: true,
            apps: false,
        },
        DeviceRequest::ReadUpdateChannel,
        DeviceRequest::SetUpdateChannel {
            channel: kobo_protocol::UpdateChannel::Beta,
        },
    ] {
        assert!(super::system_request_allowed("settings", &request));
        assert!(!super::system_request_allowed("store", &request));
        assert!(!super::system_request_allowed("todo", &request));
    }

    let install = DeviceRequest::InstallApp {
        id: "word-count".to_owned(),
    };
    assert!(super::system_request_allowed("store", &install));
    assert!(!super::system_request_allowed("settings", &install));
    assert!(!super::system_request_allowed("todo", &install));

    assert!(super::system_request_allowed(
        "launcher",
        &DeviceRequest::ListInstalledApps
    ));
    assert!(super::system_request_allowed(
        "launcher",
        &DeviceRequest::ReadAppCatalog
    ));
    assert!(!super::system_request_allowed(
        "todo",
        &DeviceRequest::ReadAppCatalog
    ));
    assert!(super::system_request_allowed("launcher", &install));
    assert!(super::system_request_allowed(
        "launcher",
        &DeviceRequest::RefreshAppCatalog
    ));
    for refused in [
        DeviceRequest::UninstallApp {
            id: "word-count".to_owned(),
        },
        DeviceRequest::BeginAppLink,
        platform.clone(),
    ] {
        assert!(!super::system_request_allowed("launcher", &refused));
    }
    assert!(!super::system_request_allowed(
        "books",
        &DeviceRequest::RefreshAppCatalog
    ));
    for request in [
        DeviceRequest::ReadAppLink,
        DeviceRequest::BeginAppLink,
        DeviceRequest::PollAppLink,
        DeviceRequest::DisconnectAppLink,
        DeviceRequest::ReadAppInstall,
        DeviceRequest::StopAppInstall,
    ] {
        assert!(super::system_request_allowed("store", &request));
        assert!(!super::system_request_allowed("settings", &request));
        assert!(!super::system_request_allowed("todo", &request));
    }
}

#[test]
fn keyboard_release_gets_one_short_app_response_window() {
    assert_eq!(
        super::release_grace(super::FeedbackKind::Control),
        super::CONTROL_RELEASE_GRACE
    );
    assert_eq!(
        super::release_grace(super::FeedbackKind::KeyboardKey),
        super::KEYBOARD_RELEASE_GRACE
    );
    assert!(super::KEYBOARD_RELEASE_GRACE > super::CONTROL_RELEASE_GRACE);
    assert!(super::KEYBOARD_RELEASE_GRACE < std::time::Duration::from_millis(50));
}

#[test]
fn keyboard_cells_use_the_keyboard_feedback_window() {
    let screen = kobo_ui::Screen::new(
        1,
        vec![kobo_ui::Node::Grid {
            id: kobo_ui::NodeId(1),
            columns: 2,
            square: false,
            cells: vec![
                kobo_ui::Cell::new(kobo_ui::ActionId(1), "A"),
                kobo_ui::Cell::new(kobo_ui::ActionId(2), "B"),
            ],
        }],
    );
    let layout = screen.layout();
    let key = layout
        .nodes
        .iter()
        .find(|node| {
            matches!(
                node.kind,
                kobo_ui::LayoutKind::Cell(_, kobo_ui::CellStyle::Key, _)
            )
        })
        .expect("keyboard key")
        .rect;
    assert_eq!(
        super::feedback_kind(&layout, key),
        super::FeedbackKind::KeyboardKey
    );
}
#[test]
fn app_secret_installation_is_scoped_private_and_replaceable() {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let directory = std::env::temp_dir().join(format!("kobo-app-secret-{}", std::process::id()));
    let _ignored = std::fs::remove_dir_all(&directory);
    kobo_policy::credentials::install_app_secret(&directory, "zotero-reader", "zotero", "first")
        .expect("install credential");
    assert_eq!(
        std::fs::read(directory.join("apps/zotero-reader/zotero")).expect("read credential"),
        b"first"
    );
    // Windows has no mode bits to assert; the profile ACL is the boundary.
    #[cfg(unix)]
    {
        assert_eq!(
            std::fs::metadata(&directory)
                .expect("secret directory")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(directory.join("apps/zotero-reader/zotero"))
                .expect("secret file")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    kobo_policy::credentials::install_app_secret(&directory, "zotero-reader", "zotero", "second")
        .expect("replace credential");
    assert_eq!(
        std::fs::read(directory.join("apps/zotero-reader/zotero")).expect("read replacement"),
        b"second"
    );
    assert!(kobo_policy::credentials::install_app_secret(
        &directory,
        "zotero-reader",
        "openai",
        "not-authorized"
    )
    .is_err());
    assert!(!directory.join("apps/zotero-reader/openai").exists());
    let _ignored = std::fs::remove_dir_all(directory);
}

/// A listener of its own for one greeting test, and the path to reach it by.
fn greeting_socket(name: &str) -> (kobo_protocol::channel::Listener, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!("kobo-greet-{name}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = kobo_protocol::channel::Listener::bind(&path).expect("a test socket");
    (listener, path)
}

fn started(program: &str, arguments: &[&str]) -> super::ApplicationChild {
    super::ApplicationChild::ordinary(
        std::process::Command::new(program)
            .args(arguments)
            .spawn()
            .expect("a test process"),
    )
}

#[test]
fn an_application_that_ends_before_it_connects_is_not_waited_for() {
    let (listener, path) = greeting_socket("ended");
    let mut child = started("true", &[]);
    let asked = Instant::now();
    let refused = super::accept_before(&listener, &mut child, asked + Duration::from_secs(60));
    let _ = std::fs::remove_file(path);
    let reason = refused.expect_err("nothing connected");
    assert!(reason.contains("it ended first"), "{reason}");
    assert!(asked.elapsed() < Duration::from_secs(30));
}

#[test]
fn an_application_that_never_connects_is_given_up_on_at_the_deadline() {
    let (listener, path) = greeting_socket("silent");
    let mut child = started("sleep", &["60"]);
    let asked = Instant::now();
    let refused = super::accept_before(&listener, &mut child, asked + Duration::from_millis(200));
    let _ = child.process.kill();
    let _ = child.process.wait();
    let _ = std::fs::remove_file(path);
    let reason = refused.expect_err("nothing connected");
    assert!(reason.contains("never connected"), "{reason}");
    assert!(asked.elapsed() >= Duration::from_millis(200));
    assert!(asked.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_connection_that_is_made_is_handed_over_ready_to_wait_on() {
    use std::io::{Read, Write};
    let (listener, path) = greeting_socket("made");
    let mut child = started("sleep", &["60"]);
    let mut application = std::os::unix::net::UnixStream::connect(&path).expect("a connection");
    let accepted = super::accept_before(
        &listener,
        &mut child,
        Instant::now() + Duration::from_secs(60),
    );
    let _ = child.process.kill();
    let _ = child.process.wait();
    let _ = std::fs::remove_file(path);
    let mut stream = accepted.expect("the connection");
    // A read on it waits for the bytes rather than failing for want of them.
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        application.write_all(b"k").expect("a byte sent");
    });
    let mut byte = [0];
    stream.read_exact(&mut byte).expect("a byte read");
    writer.join().expect("the writer");
    assert_eq!(&byte, b"k");
}

/// A Hello as an application sends it.
fn hello_bytes() -> Vec<u8> {
    kobo_protocol::encode(&kobo_protocol::Frame {
        version: kobo_protocol::VERSION,
        request_id: 0,
        message: kobo_protocol::Message::Hello {
            name: "slow".to_owned(),
        },
    })
    .expect("a Hello")
}

#[test]
fn a_greeting_that_trickles_in_is_refused_at_the_deadline_and_not_one_limit_per_read() {
    use std::io::Write;
    let (mut runtime, mut application) = kobo_protocol::channel::pair().expect("a pair");
    let hello = hello_bytes();
    // One byte inside the limit, and the rest inside a second limit counted
    // from that byte: each read makes progress before its own timeout.
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        application.write_all(&hello[..1]).expect("a byte sent");
        std::thread::sleep(Duration::from_millis(250));
        let _ = application.write_all(&hello[1..]);
        application
    });
    let asked = Instant::now();
    let read = super::read_before(&mut runtime, asked + Duration::from_millis(400));
    let took = asked.elapsed();
    let _application = writer.join().expect("the writer");
    assert!(read.is_err(), "the frame was not whole at the deadline");
    assert!(took >= Duration::from_millis(400), "{took:?}");
    // Refused, and not merely late: the rest of it was on its way.
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn a_greeting_that_arrives_in_pieces_inside_the_limit_is_read_whole() {
    use std::io::Write;
    let (mut runtime, mut application) = kobo_protocol::channel::pair().expect("a pair");
    let hello = hello_bytes();
    let writer = std::thread::spawn(move || {
        for piece in hello.chunks(3) {
            application.write_all(piece).expect("a piece sent");
            std::thread::sleep(Duration::from_millis(5));
        }
        application
    });
    let read = super::read_before(&mut runtime, Instant::now() + Duration::from_secs(20));
    let _application = writer.join().expect("the writer");
    let frame = read.expect("the Hello");
    assert!(matches!(
        frame.message,
        kobo_protocol::Message::Hello { ref name } if name == "slow"
    ));
}
