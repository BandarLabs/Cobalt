//! `kobo apps installed --reader NAME`: which apps a reader has, asked over
//! Wi-Fi.
//!
//! Over USB the same verb opens every signed manifest and checks it, which
//! is what an install decision needs. A computer that only wants to know
//! which apps to offer help with does not need that, and the reader is
//! rarely plugged in when it asks. So this asks the reader's own shell
//! which apps have a program in place and reports their ids, nothing more.
//! Anything that will be installed or run is still decided over USB or by
//! the reader itself.

use std::time::Duration;

use serde_json::{json, Value};

use crate::console::{self, Console};

/// Where the reader keeps everything Cobalt owns.
const ROOT: &str = "/mnt/onboard/.adds/cobalt";

/// Long enough for a reader that has just woken to answer, short enough
/// that a window asking it is not left waiting on one that will not.
const ASK_TIMEOUT: Duration = Duration::from_secs(45);

/// What the reader's shell is asked.
///
/// An app installed from the Store has its program at
/// `apps/ID/bin/kobo-ID`. An app that comes with Cobalt has it at
/// `bin/kobo-ID`, and a marker `apps/ID.uninstalled` when the owner removed
/// it. Each is printed as `app ID`, and the release as `version X`, so the
/// answer is read line by line with nothing left to interpretation.
fn script() -> String {
    format!(
        "root={ROOT}\n\
         [ -f \"$root/VERSION\" ] || {{ echo none; exit 0; }}\n\
         echo \"version $(cat \"$root/VERSION\")\"\n\
         for program in \"$root\"/apps/*/bin/kobo-*; do\n\
         \x20 [ -f \"$program\" ] || continue\n\
         \x20 id=${{program##*/kobo-}}\n\
         \x20 [ \"$program\" = \"$root/apps/$id/bin/kobo-$id\" ] && echo \"app $id\"\n\
         done\n\
         for program in \"$root\"/bin/kobo-*; do\n\
         \x20 [ -f \"$program\" ] || continue\n\
         \x20 id=${{program##*/kobo-}}\n\
         \x20 [ -e \"$root/apps/$id.uninstalled\" ] || echo \"app $id\"\n\
         done\n"
    )
}

/// What the reader said, read.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Installed {
    /// The Cobalt release on the reader, or nothing when Cobalt is not there.
    pub version: Option<String>,
    /// Every app id it has, sorted, each once.
    pub apps: Vec<String>,
}

/// Reads the answer to [`script`], keeping only ids an app could have, so a
/// stray file on the card cannot put a name on a window.
pub fn read(said: &str) -> Installed {
    let mut installed = Installed::default();
    for line in said.lines() {
        if let Some(version) = line.strip_prefix("version ") {
            let version = version.trim();
            if !version.is_empty() && !version.chars().any(char::is_control) {
                installed.version = Some(version.to_owned());
            }
        } else if let Some(id) = line.strip_prefix("app ") {
            if kobo_protocol::valid_app_id(id) {
                installed.apps.push(id.to_owned());
            }
        }
    }
    installed.apps.sort();
    installed.apps.dedup();
    installed
}

/// The answer as `--json` prints it, and as the window reads it.
pub fn installed_json(installed: &Installed) -> Value {
    json!({
        "cobalt_version": installed.version,
        "apps": installed.apps,
    })
}

/// Whether this command line asks a reader over Wi-Fi rather than one on the
/// cable. `--reader NAME` has become `--device ADDRESS` by the time it gets
/// here.
pub fn wanted(verb: &str, arguments: &[String]) -> bool {
    verb == "installed"
        && arguments
            .iter()
            .any(|argument| crate::is_device_flag(argument))
}

/// `kobo apps installed --device ADDRESS [--json]`.
pub fn command(arguments: &[String]) -> Result<(), String> {
    let mut host = None;
    let mut as_json = false;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            flag if crate::is_device_flag(flag) && host.is_none() => {
                let value = words
                    .next()
                    .ok_or_else(|| console::usage("--device takes a host"))?;
                if !crate::valid_device_host(value) {
                    return Err(console::usage(
                        "device host contains unsupported characters",
                    ));
                }
                host = Some(value.clone());
            }
            "--json" => as_json = true,
            _ => {
                return Err(console::usage(
                    "kobo apps installed --reader NAME | --device IP [--json]",
                ))
            }
        }
    }
    let host = host.ok_or_else(|| console::usage("--device takes a host"))?;
    let output = crate::run_remote_shell(&format!("root@{host}"), &script(), ASK_TIMEOUT)
        .map_err(crate::unreachable_device)?;
    if !output.status.success() {
        return Err(crate::unreachable_if_ssh_gave_up(
            crate::remote_shell_error(
                format!("Asking {host} for its apps exited with {}", output.status),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ));
    }
    let installed = read(&String::from_utf8_lossy(&output.stdout));
    if as_json {
        Console::print_json("apps installed", &installed_json(&installed));
        return Ok(());
    }
    let Some(version) = &installed.version else {
        return Err(console::target(format!(
            "Cobalt is not installed on the reader at {host}. Install it first: kobo setup"
        )));
    };
    println!("Cobalt {version}");
    for app in &installed.apps {
        println!("{app}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_read_line_by_line_and_only_real_ids_are_kept() {
        let said =
            "version 0.3.64\napp frame\napp vault\napp frame\napp ../etc\napp Bad Id\nnoise\n";
        assert_eq!(
            read(said),
            Installed {
                version: Some("0.3.64".to_owned()),
                apps: vec!["frame".to_owned(), "vault".to_owned()],
            }
        );
    }

    #[test]
    fn a_reader_without_cobalt_says_so_and_lists_nothing() {
        assert_eq!(read("none\n"), Installed::default());
        assert_eq!(
            installed_json(&Installed::default()),
            json!({ "cobalt_version": null, "apps": [] })
        );
    }

    #[test]
    fn only_a_reader_over_wifi_is_asked_here() {
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(wanted(
            "installed",
            &words(&["--device", "192.0.2.4", "--json"])
        ));
        assert!(!wanted("installed", &words(&["--json"])));
        assert!(!wanted("available", &words(&["--device", "192.0.2.4"])));
    }

    #[test]
    fn the_script_looks_only_under_cobalts_own_folder() {
        let script = script();
        assert!(script.contains("root=/mnt/onboard/.adds/cobalt"));
        assert!(script.contains("$root/apps/$id.uninstalled"));
    }
}
