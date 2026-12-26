//! One web companion per configuration. An exclusive `SQLite` transaction
//! acts as an OS-released lock, including after a crash. The CLI asks for
//! a fresh browser ticket through the owner's private directory. There is
//! no HTTP endpoint for issuing tickets or persistent bearer token on disk.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode};

use super::server::{Limits, Patience, Server, Shared};
use super::{api, guard, open_in_browser};

const HELP: &str = "usage: kobo daemon start | status | stop | enable | disable | open [--no-open]

Start Cobalt for this account without opening a window. Open starts it if
needed and opens the browser. --no-open prints a one-use address instead.
Enable starts Cobalt at login. Disable removes that login item. Stop waits
for work in progress and leaves your login preference alone.";

fn directory() -> Result<PathBuf, String> {
    let root = crate::clip_delivery::config_root();
    if !root.is_absolute() {
        return Err("Use an absolute path for KOBO_CONFIG_DIR.".into());
    }
    let folder = root.join("web");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(&folder).map_err(|e| e.to_string())?;
    let info = folder.symlink_metadata().map_err(|e| e.to_string())?;
    if !info.is_dir() {
        return Err("Cobalt needs a private web directory.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if info.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{} must be private to your account.",
                folder.display()
            ));
        }
    }
    Ok(folder)
}

fn claim(folder: &Path) -> Result<Option<Connection>, String> {
    let db = Connection::open(folder.join("service.lock")).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_millis(25))
        .map_err(|e| e.to_string())?;
    match db.execute_batch("BEGIN EXCLUSIVE") {
        Ok(()) => Ok(Some(db)),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn valid_link(address: &str) -> bool {
    let Some((port, token)) = address
        .strip_prefix("http://127.0.0.1:")
        .and_then(|value| value.split_once("/?token="))
    else {
        return false;
    };
    port.parse::<u16>().is_ok_and(|n| n != 0)
        && token.len() == 64
        && token.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn open(print: bool) -> Result<(), String> {
    let address = request("open")?;
    if !valid_link(&address) {
        return Err("Invalid local Cobalt address.".to_owned());
    }
    if !print {
        match open_in_browser(&address) {
            Ok(()) => {
                println!("Cobalt is running in the background. Run kobo daemon stop to quit.");
                return Ok(());
            }
            Err(why) => eprintln!("Could not open the browser ({why})."),
        }
    }
    println!("Open this address once on this computer within two minutes:\n\n  {address}\n\nRun kobo daemon stop to quit.");
    Ok(())
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    let action = match arguments {
        [word, flag] if word == "open" && flag == "--no-open" => return open(true),
        [word] => word.as_str(),
        _ => return Err(HELP.into()),
    };
    match action {
        "--help" | "-h" => println!("{HELP}"),
        "open" => return open(false),
        "start" | "status" | "stop" => println!("{}", request(action)?),
        "enable" | "disable" => {
            set_login(action == "enable")?;
            println!("Cobalt at login is {action}d.");
        }
        "--serve" => return serve(),
        _ => return Err(HELP.into()),
    }
    Ok(())
}

fn launch() -> Result<std::process::Child, String> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command
        .args(["daemon", "--serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        kobo_abi::process_group::keep_stdio_pipes_private().map_err(|e| e.to_string())?;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        command.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    command
        .spawn()
        .map_err(|e| format!("Could not start Cobalt: {e}"))
}

fn request(action: &str) -> Result<String, String> {
    let folder = directory()?;
    let start = Instant::now();
    let passive = matches!(action, "status" | "stop");
    let mut child = None;
    let mut launched = None;
    let nonce = guard::secret()?;
    let pending = folder.join(format!("{action}-{nonce}"));
    let reply = folder.join(&nonce);
    fs::create_dir(&pending).map_err(|e| e.to_string())?;
    let answer = loop {
        if let Ok(text) = fs::read_to_string(&reply) {
            break Ok(text);
        }
        // A stop from another tab may already have closed the listener
        // while the last worker finishes. Observe lock release, not a PID.
        match claim(&folder) {
            Ok(Some(lock)) => {
                drop(lock);
                if passive {
                    break Ok("Cobalt is stopped.".to_owned());
                }
                if launched.is_none_or(|at: Instant| at.elapsed() > Duration::from_secs(1))
                    && child
                        .as_mut()
                        .is_none_or(|process: &mut std::process::Child| {
                            matches!(process.try_wait(), Ok(Some(_)))
                        })
                {
                    match launch() {
                        Ok(process) => child = Some(process),
                        Err(why) => break Err(why),
                    }
                    launched = Some(Instant::now());
                }
            }
            Ok(None) => (),
            Err(why) => break Err(why),
        }
        if start.elapsed() > Duration::from_secs(15) {
            break Err("The Cobalt service did not answer. Try kobo daemon status.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_dir(pending);
    let _ = fs::remove_file(reply);
    if action == "stop" && answer.is_ok() {
        while start.elapsed() < Duration::from_secs(15) {
            if claim(&folder)?.is_some() {
                return Ok("Cobalt is stopped.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    answer
}

fn requests(folder: &Path, shared: &Shared) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let age = || entry.metadata().ok()?.modified().ok()?.elapsed().ok();
        // A launcher killed between asking and collecting its answer
        // must not leave valid tickets or a stale stop for the next boot.
        if let Some(name) = name.to_str() {
            let id = name.trim_start_matches('.');
            if id.len() == 64
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && age().is_some_and(|age| age.as_secs() >= 120)
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        let Some((action, nonce)) = name.to_str().and_then(|s| s.split_once('-')) else {
            continue;
        };
        if nonce.len() != 64
            || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(action, "open" | "start" | "status" | "stop")
        {
            continue;
        }
        let stale = age().is_some_and(|age| age.as_secs() >= 15);
        if shared.stopping.load(Ordering::SeqCst) || fs::remove_dir(entry.path()).is_err() || stale
        {
            continue;
        }
        let text = match action {
            "open" => {
                let Ok(url) = shared.session.ticket() else {
                    continue;
                };
                url
            }
            "stop" => {
                shared.stopping.store(true, Ordering::SeqCst);
                "Cobalt will stop when current work finishes.".into()
            }
            _ => format!(
                "Cobalt {} is running (PID {}).",
                env!("CARGO_PKG_VERSION"),
                std::process::id()
            ),
        };
        let temp = folder.join(format!(".{nonce}"));
        if fs::write(&temp, text).is_ok() {
            let _ = fs::rename(temp, folder.join(nonce));
        }
    }
}

fn serve() -> Result<(), String> {
    let folder = directory()?;
    let Some(_lock) = claim(&folder)? else {
        return Ok(());
    };
    let machine = api::Machine::here(None, None)?;
    let scratch = machine.scratch.clone();
    let server = Server::bind(machine, Limits::default(), Patience::default())?;
    let shared = Arc::clone(&server.shared);
    shared.daemon.store(true, Ordering::SeqCst);
    shared.tie();
    let workers = super::workers(&shared);
    let mut last = None;
    server.serve(|| {
        if last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(450)) {
            requests(&folder, &shared);
            last = Some(Instant::now());
        }
        shared.stopping.load(Ordering::SeqCst)
    });
    for worker in workers {
        let _ = worker.join();
    }
    let _ = fs::remove_dir_all(scratch);
    Ok(())
}

fn set_login(on: bool) -> Result<(), String> {
    if on {
        directory()?;
    }
    if cfg!(windows) {
        if on && std::env::var_os("KOBO_CONFIG_DIR").is_some() {
            return Err(
                "Use the default configuration folder for starting at login on Windows.".into(),
            );
        }
        let mut reg = registry();
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            reg.args([
                "ADD",
                RUN,
                "/v",
                "CobaltWeb",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" daemon start", exe.display()),
                "/f",
            ]);
        } else if login_enabled() {
            reg.args(["DELETE", RUN, "/v", "CobaltWeb", "/f"]);
        } else {
            return Ok(());
        }
        let result = reg.output().map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err("Windows could not change Cobalt at login.".into());
        }
        return Ok(());
    }
    crate::queue::Agent::here_for(&crate::queue::WEB).web_at_login(on)
}

const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
fn registry() -> Command {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    crate::console::background_command(PathBuf::from(root).join("System32").join("reg.exe"))
}

fn login_enabled() -> bool {
    if cfg!(windows) {
        return registry()
            .args(["QUERY", RUN, "/v", "CobaltWeb"])
            .output()
            .is_ok_and(|out| out.status.success());
    }
    crate::queue::Agent::here_for(&crate::queue::WEB).state() == crate::queue::Background::On
}

pub(super) fn control(
    shared: &Arc<Shared>,
    request: &mut super::server::Request<'_>,
) -> super::http::Response {
    use super::http::Response;
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    if !shared.daemon.load(Ordering::SeqCst) {
        return api::bad("Open the browser service with kobo daemon open.");
    }
    match body["action"].as_str() {
        Some("stop") => shared.stopping.store(true, Ordering::SeqCst),
        Some(action @ ("enable" | "disable")) => {
            if let Err(why) = set_login(action == "enable") {
                return api::failed(&why);
            }
        }
        Some("status") => (),
        _ => return api::bad("Unknown service action."),
    }
    Response::ok(&serde_json::json!({"login": login_enabled(), "pid": std::process::id()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_issues_independent_links_that_cannot_be_replayed() {
        let session = guard::Session::new(4211).unwrap();
        let first = session.ticket().unwrap();
        let second = session.ticket().unwrap();
        assert_ne!(first, second);
        for link in [first, second] {
            assert!(valid_link(&link));
            assert!(!valid_link(&link.replace("127.0.0.1", "example.com")));
            assert!(!valid_link(&format!("{link}&other=1")));
            let token = link.split_once('=').unwrap().1;
            assert_eq!(session.exchange(token), guard::Exchange::Granted);
            assert_eq!(session.exchange(token), guard::Exchange::Refused);
        }
    }
}
