//! What the rules around a page, its drawings and the network keep out, tried with
//! programs of the system in place of our own.
use crate::broker::{GPU_RULES, NET_RULES, PAGE_RULES, PAPER_RULES};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};

/// Runs a program under these rules, or with none, and says whether it could
/// do what it is for.
fn does(rules: Option<&str>, program: &str, with: &[&str]) -> bool {
    let mut c = match rules {
        Some(rules) => {
            let mut c = Command::new("/usr/bin/sandbox-exec");
            c.args(["-D", &format!("EXE={program}"), "-D", "DIR=/usr/bin"]);
            c.args(["-p", rules, program]);
            c
        }
        None => Command::new(program),
    };
    let c = c.args(with).stdin(Stdio::null());
    let done = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
    done.expect("it starts").success()
}
/// It works without the rules, so it is they that keep it from working.
#[track_caller]
fn is_kept_out(program: &str, with: &[&str]) {
    assert!(does(None, program, with), "{program} works by itself");
    for rules in [PAGE_RULES, GPU_RULES, PAPER_RULES, NET_RULES] {
        assert!(!does(Some(rules), program, with), "{program} {with:?}");
    }
}
fn own_file(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/walls");
    std::fs::create_dir_all(&dir).expect("a folder");
    let file = dir.join(name);
    std::fs::write(&file, "secret").expect("a file");
    file.to_str().expect("a name").into()
}

#[test]
fn a_program_that_needs_nothing_runs() {
    for rules in [PAGE_RULES, GPU_RULES, PAPER_RULES, NET_RULES] {
        assert!(does(Some(rules), "/usr/bin/true", &[]));
    }
}
#[test]
fn files_are_neither_read_nor_written_nor_listed() {
    let file = own_file("read");
    is_kept_out("/bin/cat", &[&file]);
    is_kept_out("/bin/ls", &[&std::env::var("HOME").expect("a home")]);
    is_kept_out("/bin/cp", &["/dev/null", &own_file("write")]);
    is_kept_out("/usr/bin/touch", &[&file]);
    is_kept_out("/usr/bin/touch", &["/private/tmp/smalt-walls"]);
    _ = std::fs::remove_file("/private/tmp/smalt-walls");
}
#[test]
fn no_other_program_is_started_and_none_is_sent_a_signal() {
    is_kept_out("/usr/bin/env", &["/usr/bin/true"]);
    is_kept_out("/bin/kill", &["-0", &std::process::id().to_string()]);
}
#[test]
fn nothing_on_this_computer_is_reached() {
    let here = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = here.local_addr().expect("an address").port().to_string();
    is_kept_out("/usr/bin/nc", &["-z", "-w", "2", "127.0.0.1", &port]);
}
#[test]
fn nobody_can_be_let_in() {
    // It waits for a second and has no visitor, which is well for it.
    let listens = |rules| {
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.args([
            "-D",
            "EXE=/usr/bin/nc",
            "-D",
            "DIR=/usr/bin",
            "-p",
            rules,
            "/usr/bin/nc",
            "-l",
            "127.0.0.1",
            "0",
        ]);
        let c = c
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = c.spawn().expect("it starts");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let still = child.try_wait().expect("it is ours").is_none();
        _ = child.kill();
        _ = child.wait();
        still
    };
    assert!(listens("(version 1)(allow default)"));
    assert!(!listens(PAGE_RULES));
    assert!(!listens(GPU_RULES));
    assert!(!listens(PAPER_RULES));
    assert!(!listens(NET_RULES));
}
#[test]
fn whoever_draws_can_do_so_inside() {
    // These tests are a program too, and one of them draws.
    let own = std::env::current_exe().and_then(|p| p.canonicalize());
    let own = own.expect("this program");
    let own = own.to_str().expect("a name");
    let draws = ["--exact", "gpu::tests::a_shader_is_compiled_and_draws"];
    assert!(does(Some(GPU_RULES), own, &draws));
    // A page itself does not get at the graphics processor.
    assert!(!does(Some(PAGE_RULES), own, &draws));
}
