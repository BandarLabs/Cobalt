//! `kobo stream status` and `kobo stream stop`: what the Mac app's Paperterm
//! panel shows, and the one thing it changes on this computer besides opening
//! a terminal.
//!
//! The owner who shared a terminal by typing `kobo stream terminal` met two
//! things no command would tell them before they started a session: a stream
//! left running in a forgotten window still held the port, and a pairing
//! made at an address the computer no longer had would not reach it. The
//! only way to learn either was to start a session and read how it failed.
//! `status` answers both without starting anything, and `stop` ends a stream
//! left running without hunting for its window.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Whatever is listening on the stream's port.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Listener {
    /// Unknown when the port is held but nothing would say by what.
    pid: Option<u32>,
    name: Option<String>,
    /// Whether it is a `kobo stream`, read from its command line.
    stream: bool,
    /// Seconds since 1970 when it started, when that could be read.
    since: Option<u64>,
}

const STATUS_USAGE: &str = "usage: kobo stream status [--port PORT] [--json]";
const STOP_USAGE: &str = "usage: kobo stream stop [--port PORT]";

/// `kobo stream status [--port PORT] [--json]`.
pub(crate) fn status(arguments: &[String]) -> Result<(), String> {
    let (port, as_json) = flags(arguments, true).ok_or(STATUS_USAGE)?;
    let pairing = kobo_stream::pairing_state()?;
    let listener = listener(port);
    if as_json {
        crate::console::Console::print_json(
            "stream status",
            &status_json(&pairing, port, listener.as_ref(), &launcher()),
        );
    } else {
        println!(
            "{}",
            status_words(&pairing, port, listener.as_ref(), now_seconds())
        );
    }
    Ok(())
}

/// `kobo stream stop [--port PORT]`.
pub(crate) fn stop(arguments: &[String]) -> Result<(), String> {
    let (port, _) = flags(arguments, false).ok_or(STOP_USAGE)?;
    let listener = listener(port);
    let pid = stop_target(port, listener.as_ref())?;
    let Some(pid) = pid else {
        println!("No stream is running on port {port}.");
        return Ok(());
    };
    terminate(pid)?;
    println!("Stopped the stream on port {port} (pid {pid}).");
    Ok(())
}

/// The port, and whether `--json` was given when it may be.
fn flags(arguments: &[String], json_allowed: bool) -> Option<(u16, bool)> {
    let mut port = kobo_stream::DEFAULT_PORT;
    let mut as_json = false;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--json" if json_allowed => as_json = true,
            "--port" => {
                port = words.next()?.parse::<u16>().ok().filter(|port| *port > 0)?;
            }
            _ => return None,
        }
    }
    Some((port, as_json))
}

/// The process to stop, `None` when nothing listens, or why nothing will be
/// stopped.
///
/// Only a `kobo stream` is ever sent a signal. A port the owner chose for a
/// stream can as well be held by a web server they are working on, and the
/// panel's Stop must not be a way to end that.
fn stop_target(port: u16, listener: Option<&Listener>) -> Result<Option<u32>, String> {
    match listener {
        None => Ok(None),
        Some(Listener {
            pid: Some(pid),
            stream: true,
            ..
        }) => Ok(Some(*pid)),
        Some(Listener {
            pid: Some(pid),
            name: Some(name),
            ..
        }) => Err(format!(
            "Port {port} is in use by {name} (pid {pid}), which is not a kobo stream. \
             It was left running."
        )),
        Some(_) => Err(format!(
            "Port {port} is in use, and what holds it could not be found out. \
             Nothing was stopped."
        )),
    }
}

/// What `status --json` answers, for the window.
fn status_json(
    pairing: &kobo_stream::PairingState,
    port: u16,
    listener: Option<&Listener>,
    launcher: &Path,
) -> Value {
    json!({
        "paired": !pairing.paired.is_empty(),
        "reaches": pairing.reaches,
        "paired_hosts": pairing.paired,
        "address": pairing.address,
        "port": port,
        "listener": listener.map(|listener| json!({
            "pid": listener.pid,
            "name": listener.name,
            "stream": listener.stream,
            "since": listener.since,
        })),
        "launcher": launcher.display().to_string(),
    })
}

/// What `status` says in a terminal: one line about the pairing and one
/// about the port.
fn status_words(
    pairing: &kobo_stream::PairingState,
    port: u16,
    listener: Option<&Listener>,
    now: u64,
) -> String {
    let hosts = pairing.paired.join(" and ");
    let paired = if pairing.paired.is_empty() {
        "Paperterm is not paired with this computer. Pair it with kobo stream init.".to_owned()
    } else if pairing.reaches {
        format!("Paperterm is paired with this computer at {hosts}.")
    } else {
        format!(
            "Paperterm was paired with this computer at {hosts}, and this computer no longer \
             answers there. Pair it again with kobo stream init."
        )
    };
    let running = match listener {
        None => format!("No stream is running on port {port}."),
        Some(Listener {
            pid: Some(pid),
            stream: true,
            since,
            ..
        }) => {
            let started = since.map_or_else(String::new, |since| {
                format!(", started {}", crate::queue::age_words(since, now))
            });
            format!("A stream is running on port {port} (pid {pid}{started}). Stop it with kobo stream stop.")
        }
        Some(Listener {
            pid: Some(pid),
            name: Some(name),
            ..
        }) => format!("Port {port} is in use by {name} (pid {pid})."),
        Some(_) => format!("Port {port} is in use."),
    };
    format!("{paired}\n{running}")
}

/// What listens on `port`, asked of lsof where there is one, and otherwise
/// found by trying to take the port.
fn listener(port: u16) -> Option<Listener> {
    if let Some((pid, name)) = crate::port_holder(port) {
        let (since, stream) = process_facts(pid, &name);
        return Some(Listener {
            pid: Some(pid),
            name: Some(name),
            stream,
            since,
        });
    }
    match kobo_stream::listen(port) {
        Err(error) if error.kind() == ErrorKind::AddrInUse => Some(Listener {
            pid: None,
            name: None,
            stream: false,
            since: None,
        }),
        _ => None,
    }
}

/// When a process started, and whether it is a `kobo stream`, from ps.
#[cfg(unix)]
fn process_facts(pid: u32, name: &str) -> (Option<u64>, bool) {
    let said = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "etime=", "-o", "args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    read_process_line(&said, name, now_seconds())
}

#[cfg(not(unix))]
const fn process_facts(_pid: u32, _name: &str) -> (Option<u64>, bool) {
    (None, false)
}

/// Reads ps's `etime` and `args` columns: the time since the process
/// started, and whether its command line is this program sharing a stream.
#[cfg(any(unix, test))]
fn read_process_line(line: &str, name: &str, now: u64) -> (Option<u64>, bool) {
    let mut words = line.split_whitespace();
    let since = words
        .next()
        .and_then(elapsed_seconds)
        .map(|elapsed| now.saturating_sub(elapsed));
    let stream = name == "kobo" && words.nth(1) == Some("stream");
    (since, stream)
}

/// ps's elapsed time, `[[DD-]HH:]MM:SS`, in seconds.
#[cfg(any(unix, test))]
fn elapsed_seconds(text: &str) -> Option<u64> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, text),
    };
    let mut seconds = 0;
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    for part in parts {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + seconds)
}

/// Sends a stream SIGTERM and waits for it to go, so that a session started
/// straight after finds the port free.
#[cfg(unix)]
fn terminate(pid: u32) -> Result<(), String> {
    let alive = |pid: u32| {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let sent = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .map_err(|error| format!("Could not stop the stream: {error}"))?;
    if !sent.success() {
        return Err(format!("The stream (pid {pid}) could not be stopped."));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while alive(pid) {
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "The stream (pid {pid}) was asked to stop and is still running."
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(not(unix))]
fn terminate(pid: u32) -> Result<(), String> {
    Err(format!(
        "kobo stream stop works on macOS and Linux. Press Ctrl+] in the stream's window, \
         or end process {pid} in Task Manager."
    ))
}

/// The command a terminal should run to start a stream: the installed
/// launcher when this program is an installed release, because a release's
/// own command stops being the current one at the next update, and this
/// program itself otherwise.
fn launcher() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("kobo"));
    program
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|root| root.join("launcher").join("kobo"))
        .filter(|launcher| launcher.is_file())
        .unwrap_or(program)
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairing(paired: &[&str], reaches: bool) -> kobo_stream::PairingState {
        kobo_stream::PairingState {
            paired: paired.iter().map(|host| (*host).to_owned()).collect(),
            address: Some("192.168.1.31".to_owned()),
            reaches,
        }
    }

    fn stream(pid: u32, since: Option<u64>) -> Listener {
        Listener {
            pid: Some(pid),
            name: Some("kobo".to_owned()),
            stream: true,
            since,
        }
    }

    #[test]
    fn the_window_is_told_the_pairing_the_port_and_the_command_to_run() {
        let value = status_json(
            &pairing(&["192.168.1.20"], false),
            9332,
            Some(&stream(4242, Some(1_000))),
            Path::new("/home/owner/.local/share/kobo/launcher/kobo"),
        );
        assert_eq!(value["paired"], true);
        assert_eq!(value["reaches"], false);
        assert_eq!(value["paired_hosts"], json!(["192.168.1.20"]));
        assert_eq!(value["address"], "192.168.1.31");
        assert_eq!(value["port"], 9332);
        assert_eq!(
            value["listener"],
            json!({"pid": 4242, "name": "kobo", "stream": true, "since": 1_000})
        );
        assert_eq!(
            value["launcher"],
            "/home/owner/.local/share/kobo/launcher/kobo"
        );
        let idle = status_json(&pairing(&[], false), 9332, None, Path::new("kobo"));
        assert_eq!(idle["paired"], false);
        assert_eq!(idle["listener"], Value::Null);
    }

    #[test]
    fn a_terminal_is_told_each_state_in_a_sentence_with_the_next_command() {
        let now = 10_000;
        let said = status_words(&pairing(&["192.168.1.20"], true), 9332, None, now);
        assert_eq!(
            said,
            "Paperterm is paired with this computer at 192.168.1.20.\n\
             No stream is running on port 9332."
        );
        let said = status_words(
            &pairing(&["192.168.1.20"], false),
            9332,
            Some(&stream(4242, Some(now - 600))),
            now,
        );
        assert!(said.contains("no longer answers there"), "{said}");
        assert!(
            said.ends_with(
                "A stream is running on port 9332 (pid 4242, started 10 minutes ago). \
                 Stop it with kobo stream stop."
            ),
            "{said}"
        );
        let other = Listener {
            pid: Some(7),
            name: Some("nginx".to_owned()),
            stream: false,
            since: None,
        };
        let said = status_words(&pairing(&[], false), 8080, Some(&other), now);
        assert!(said.starts_with("Paperterm is not paired"), "{said}");
        assert!(
            said.ends_with("Port 8080 is in use by nginx (pid 7)."),
            "{said}"
        );
    }

    #[test]
    fn only_a_kobo_stream_is_ever_stopped() {
        assert_eq!(stop_target(9332, None), Ok(None));
        assert_eq!(stop_target(9332, Some(&stream(42, None))), Ok(Some(42)));
        let other = Listener {
            pid: Some(7),
            name: Some("nginx".to_owned()),
            stream: false,
            since: None,
        };
        let refused = stop_target(9332, Some(&other)).expect_err("not a stream");
        assert!(refused.contains("not a kobo stream"), "{refused}");
        let unknown = Listener {
            pid: None,
            name: None,
            stream: false,
            since: None,
        };
        assert!(stop_target(9332, Some(&unknown)).is_err());
    }

    #[test]
    fn a_process_is_a_stream_only_when_it_is_kobo_running_the_stream_verb() {
        let now = 100_000;
        assert_eq!(
            read_process_line(
                "   01:02:03 /Users/owner/.local/share/kobo/releases/0.3.65/kobo stream terminal\n",
                "kobo",
                now
            ),
            (Some(now - 3_723), true)
        );
        assert_eq!(
            read_process_line("05:00 /usr/sbin/nginx -g daemon", "nginx", now),
            (Some(now - 300), false)
        );
        assert_eq!(
            read_process_line("05:00 /bin/kobo ui", "kobo", now),
            (Some(now - 300), false)
        );
        assert_eq!(read_process_line("", "kobo", now), (None, false));
    }

    #[test]
    fn elapsed_time_is_read_in_every_form_ps_prints() {
        assert_eq!(elapsed_seconds("00:07"), Some(7));
        assert_eq!(elapsed_seconds("12:34"), Some(754));
        assert_eq!(elapsed_seconds("01:00:00"), Some(3_600));
        assert_eq!(elapsed_seconds("2-03:04:05"), Some(2 * 86_400 + 11_045));
        assert_eq!(elapsed_seconds("soon"), None);
        assert_eq!(elapsed_seconds("7"), None);
    }

    #[test]
    fn status_and_stop_take_only_a_port_and_status_also_json() {
        let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            flags(&words(&[]), true),
            Some((kobo_stream::DEFAULT_PORT, false))
        );
        assert_eq!(
            flags(&words(&["--port", "9400", "--json"]), true),
            Some((9400, true))
        );
        assert_eq!(flags(&words(&["--json"]), false), None);
        assert_eq!(flags(&words(&["--port", "0"]), false), None);
        assert_eq!(flags(&words(&["--port"]), false), None);
        assert_eq!(flags(&words(&["now"]), false), None);
    }

    #[test]
    fn a_port_held_by_something_else_is_reported_and_left_running() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("a free port");
        let port = held.local_addr().expect("its address").port();
        let found = listener(port).expect("the port is held");
        assert!(!found.stream);
        assert!(stop_target(port, Some(&found)).is_err());
        drop(held);
        assert_eq!(listener(port), None);
    }
}
