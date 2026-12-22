//! Offline compatibility probe for workspace apps in the disposable ARM VM.
//! Uses the reader sandbox and a minimal offline protocol host.
use kobo_abi::sandbox::Sandbox;
use kobo_protocol::{
    read_from, write_to, DeviceError, DeviceResult, Frame, Message, StoreError, StoreRequest,
    StoreResult, TaskError, TaskOutcome,
};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::time::Duration;

pub fn run() {
    assert_eq!(std::process::id(), 1);
    let Ok(entries) = fs::read_dir("/apps") else {
        return;
    };
    for (slot, entry) in entries.enumerate() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        println!("legacy-app: starting {name}");
        let socket = path.join("runtime.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o666)).unwrap();
        let sandbox = Sandbox::new(&path, u32::try_from(slot).unwrap()).unwrap();
        let mut command = Command::new("/app");
        command
            .env_clear()
            .env("KOBO_SOCKET", "/runtime.sock")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        let (mut child, trace) = sandbox.spawn_legacy_app(command).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (stream, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        !trace.is_detached(),
                        "{name} stopped before Hello: {:?} {:?}",
                        trace.failure(),
                        child.try_wait()
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("accept {name}: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        first_screen(stream, name);
        trace.wait_until_detached(Duration::from_secs(5));
        assert!(
            trace.is_detached() && trace.failure().is_none(),
            "{:?}",
            trace.failure()
        );
        assert!(child.wait().unwrap().success());
        println!("legacy-app: passed {name}");
    }
}

fn first_screen(mut stream: UnixStream, name: &str) {
    stream
        .set_read_timeout(Some(Duration::from_secs(45)))
        .unwrap();
    let mut frame = read_from(&mut stream).unwrap();
    assert!(
        matches!(&frame.message, Message::Hello { name: id } if id == name),
        "{frame:?}"
    );
    frame.message = Message::Welcome {
        width: 1080,
        height: 1430,
        pixels_per_inch: 265,
        text_scale: kobo_ui::TextScale::Default,
        colour_panel: false,
    };
    write_to(&mut stream, &frame).unwrap();
    frame.message = Message::Lifecycle(kobo_protocol::Lifecycle::Foreground);
    frame.request_id = 0;
    write_to(&mut stream, &frame).unwrap();
    let mut screen = false;
    for _ in 0..128 {
        let Frame {
            version,
            request_id,
            message,
        } = read_from(&mut stream).unwrap();
        let reply = match message {
            Message::SetScreen(_) => {
                screen = true;
                Message::Exit
            }
            Message::StoreRequest(request) => Message::StoreResult(match request {
                StoreRequest::Load { key } => StoreResult::Loaded { key, value: None },
                StoreRequest::List => StoreResult::Keys(vec![]),
                _ => StoreResult::Denied(StoreError::Unwritable),
            }),
            Message::DeviceRequest(_) => {
                Message::DeviceResult(DeviceResult::Failed(DeviceError::NotFound))
            }
            Message::Spawn { task, .. } => Message::TaskOutcome {
                task,
                outcome: TaskOutcome::Failed(TaskError::Denied),
            },
            Message::Exit => break,
            _ => continue,
        };
        write_to(
            &mut stream,
            &Frame {
                version,
                request_id,
                message: reply,
            },
        )
        .unwrap();
        if screen {
            break;
        }
    }
    assert!(screen, "no screen from {name}");
    // Keep the socket open until the app has sent any final commands.
    io::copy(&mut stream, &mut io::sink()).unwrap();
}
