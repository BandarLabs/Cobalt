//! Offline compatibility probe for workspace apps in the disposable ARM VM.
//! This is not the device launcher or a replacement for its sandbox.
use kobo_abi::sandbox::IDENTITY_BASE;
use kobo_protocol::{
    read_from, write_to, DeviceError, DeviceResult, Frame, Message, StoreError, StoreRequest,
    StoreResult, TaskError, TaskOutcome,
};
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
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
        let root = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        let uid = IDENTITY_BASE + u32::try_from(slot).unwrap();
        let mut command = Command::new("/app");
        command
            .env_clear()
            .env("KOBO_SOCKET", "/runtime.sock")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        // SAFETY: PID 1 prepares the path before fork. Only async-signal-safe
        // operations run here. Each app gets its own root-owned directory.
        unsafe {
            command.pre_exec(move || {
                let limit = libc::rlimit {
                    rlim_cur: 1,
                    rlim_max: 1,
                };
                if libc::setrlimit(libc::RLIMIT_NPROC, &raw const limit) < 0
                    || libc::chroot(root.as_ptr()) < 0
                    || libc::chdir(c"/".as_ptr()) < 0
                    || libc::setgroups(0, std::ptr::null()) < 0
                    || libc::setgid(uid) < 0
                    || libc::setuid(uid) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let (stream, _) = listener.accept().unwrap();
        first_screen(stream, name);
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
