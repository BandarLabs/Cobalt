//! Has Windows start what follows the screen, now and whenever its owner logs
//! in.
//!
//! Windows has nothing for this that a person who is not its administrator
//! may use, other than a list of what to start for them. What is on it opens
//! a window if it is a program for a terminal, so it is started through the
//! part of Windows that terminals are made of, which can go without one.

use kobo_screen::windows::programs::quiet;
use std::fs;
use std::path::Path;
use std::process::Stdio;

const LIST: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "Cobalt Mirror";

/// What this program is asked to do, to follow the screen.
const WATCH: [&str; 2] = ["mirror", "watch"];

/// Starts it now and at every login, or stops it and takes it off the list.
/// `number` is the file that it leaves its number in.
pub fn set(is_on: bool, number: &Path) -> Result<(), String> {
    stop(number);
    if !is_on {
        ask(&["delete", LIST, "/v", NAME, "/f"]);
        return Ok(());
    }
    let program = std::env::current_exe()
        .map(|exe| crate::clip_install::lasting_command(&exe))
        .map_err(|error| format!("find this program: {error}"))?;
    let line = line(&program);
    if !ask(&["add", LIST, "/v", NAME, "/t", "REG_SZ", "/d", &line, "/f"]) {
        return Err(
            "Windows would not start Mirror by itself. Instead, keep kobo mirror watch running."
                .to_owned(),
        );
    }
    // It would keep open whatever this command's answer is read from, and
    // whoever reads it would wait for more.
    kobo_abi::process_group::keep_stdio_pipes_private()
        .map_err(|error| format!("start {}: {error}", program.display()))?;
    quiet(&program)
        .args(WATCH)
        .stdout(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("start {}: {error}", program.display()))
}

/// Whether it is started at every login.
pub fn is_on() -> bool {
    ask(&["query", LIST, "/v", NAME])
}

fn ask(words: &[&str]) -> bool {
    let answer = quiet("reg").args(words).stdout(Stdio::null()).status();
    answer.is_ok_and(|status| status.success())
}

/// What Windows is told to run at login.
fn line(program: &Path) -> String {
    format!(
        "conhost.exe --headless \"{}\" {}",
        program.display(),
        WATCH.join(" ")
    )
}

/// Ends the one that is running, and the command it hands pages to.
fn stop(number: &Path) {
    let process = fs::read_to_string(number).unwrap_or_default();
    let process: Option<u32> = process.trim().parse().ok();
    if let Some(process) = process.filter(|own| kobo_screen::desktop::is_watching(*own)) {
        let _ = quiet("taskkill")
            .args(["/PID", &process.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .status();
    }
    let _ = fs::remove_file(number);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_a_space_in_its_name_is_still_one_word_at_login() {
        let program = Path::new("C:\\Users\\A Heron\\kobo.exe");
        assert_eq!(
            line(program),
            "conhost.exe --headless \"C:\\Users\\A Heron\\kobo.exe\" mirror watch"
        );
    }
}
