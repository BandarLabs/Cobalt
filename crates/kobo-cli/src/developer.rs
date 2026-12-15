//! `kobo dev` with a verb: tap a reader, type on it and read its screen from
//! this computer.
//!
//! Nothing here drives the reader itself. Each verb is carried over the
//! saved login to `kobod --dev` on the reader, which hands it to the running
//! session, and the session decides: it acts only while its owner has
//! developer mode on, and says how to turn it on when it is off. So the one
//! rule about who may drive a reader lives on the reader, where its owner
//! set it, and this side cannot get it wrong.
//!
//! A command is still read here first, with the reader's own grammar, so a
//! slip in it is answered at once and in the same words rather than after a
//! trip over Wi-Fi. Only the panel's size is left for the reader to check,
//! because only it knows that.

use std::time::Duration;

use crate::console;

/// Where the reader keeps everything Cobalt owns.
const ROOT: &str = crate::connect::INSTALL_DIRECTORY;

/// Long enough for a reader that has just woken to answer, and for the
/// longest swipe followed by a question to its session.
const ASK_TIMEOUT: Duration = Duration::from_secs(45);

/// The verbs that drive a reader. Anything else after `kobo dev` is the
/// simulator's: an address, or one of its own flags.
const VERBS: &[&str] = &["tap", "swipe", "key", "screen", "awake", "grab", "record"];

/// Whether `word` is one of the verbs that drive a reader.
pub fn is_verb(word: &str) -> bool {
    VERBS.contains(&word)
}

/// What `kobo dev --help` prints: the simulator's forms, then every verb
/// that drives a reader with one example of each.
pub const USAGE: &str = "\
usage: kobo dev [--builtin] [ADDRESS]
       kobo dev --runtime [ADDRESS] [--apps IDs]
       kobo dev tap X,Y [--device IP | --reader NAME]
       kobo dev swipe X1,Y1 X2,Y2 [MILLISECONDS] [--device IP | --reader NAME]
       kobo dev key KEY... [--device IP | --reader NAME]
       kobo dev screen [--device IP | --reader NAME]
       kobo dev awake SECONDS [--device IP | --reader NAME]
       kobo dev grab [--out PATH] [--device IP | --reader NAME]
       kobo dev record [--seconds N] [--fps F] [--out DIR] [--device IP | --reader NAME]

With no verb, runs this app in the browser simulator at ADDRESS, which is
127.0.0.1:8787 when not given. --builtin runs the simulator without this
folder's app, and --runtime runs the launcher and the local apps named.

With a verb, drives a reader from this computer. The Cobalt running on the
reader takes a tap or a key as if a finger or a keyboard had sent it. It
answers only while developer mode is on, which the reader's owner turns on in
Settings, About, and the reader shows a mark in its status bar while it is.

  tap X,Y            Touch one point of the panel.
                       kobo dev tap 536,724
  swipe X1,Y1 X2,Y2 [MILLISECONDS]
                     Draw a finger from the first point to the second in 50
                     to 5000 milliseconds, 300 when not given.
                       kobo dev swipe 900,700 200,700
  key KEY...         Press 1 to 16 keys, one after another, as a connected
                     keyboard would. A key is a character, or enter,
                     backspace, delete, tab, escape, space, left, right, up,
                     down, home, end, pageup or pagedown, after any of
                     shift+, ctrl+, alt+ and cmd+.
                       kobo dev key h i enter
  screen             Print what is on the panel: the screen and the app it
                     belongs to, then a line for each thing on it, with its
                     kind, its rectangle as x,y,width,height, the action a
                     tap in its middle sends or a dash, and its words.
                       kobo dev screen
  awake SECONDS      Hold sleep off for 1 to 3600 seconds from now. Ask again
                     to hold it longer. The power button and a low battery
                     still put the reader to sleep.
                       kobo dev awake 600
  grab [--out PATH]  Save a PNG of the panel, as kobo shot does. Unlike kobo
                     shot, refused while developer mode is off.
                       kobo dev grab --out about.png
  record ...         Film the panel, as kobo record does, with its options.
                     Unlike kobo record, refused while developer mode is off.
                       kobo dev record --seconds 10

A point is in the panel's own pixels, counted across and down from the top
left corner of the picture grab saves. screen prints its rectangles the same
way, so the middle of one is where to tap it. An app that has turned itself
sideways does not change them.

With no reader named, these go to the reader kobo setup saved.";

/// Runs one of the verbs that drive a reader.
pub fn command(arguments: &[String]) -> Result<(), String> {
    let Some((verb, rest)) = arguments.split_first() else {
        return crate::print_command_help(USAGE);
    };
    match verb.as_str() {
        "grab" => {
            let shot = grab_arguments(rest)?;
            captured(rest, ask, || crate::shot_command(&shot))
        }
        "record" => captured(rest, ask, || crate::record_command(rest)),
        _ => {
            let asked = Asked::read(verb, rest)?;
            let said = ask(&asked)?;
            if !said.is_empty() {
                println!("{said}");
            }
            Ok(())
        }
    }
}

/// Takes a picture or a film of the panel once the reader's session has
/// said a computer may drive it.
///
/// `kobo shot` and `kobo record` read the panel through a login of their
/// own and ask nothing of the session, which is right for them: they are
/// older than developer mode and are not part of it. Under `kobo dev` they
/// are, and its one promise is that every verb stops when the owner turns
/// the mode off. So the session is asked first, with the verb that changes
/// nothing, and its refusal ends the command in the reader's own words
/// before anything is read from the panel.
fn captured(
    arguments: &[String],
    ask: impl FnOnce(&Asked) -> Result<String, String>,
    capture: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    // The capture reads its own words again, and `kobo record` keeps the
    // last `--device` it is given while this would ask the first. With one,
    // the reader asked is the reader read.
    if arguments
        .iter()
        .filter(|word| crate::is_device_flag(word))
        .count()
        > 1
    {
        return Err(one_reader());
    }
    let host = arguments
        .iter()
        .position(|word| crate::is_device_flag(word))
        .and_then(|flag| arguments.get(flag + 1))
        .filter(|host| crate::valid_device_host(host))
        .ok_or_else(no_reader)?;
    ask(&Asked {
        host: host.clone(),
        words: vec!["screen".to_owned()],
    })?;
    capture()
}

/// `grab`'s words as `kobo shot` takes them.
///
/// A shot with no reader named is one of the simulator, and a grab is only
/// ever of a reader, so the simulator's own options are refused here rather
/// than passed along to mean something else.
fn grab_arguments(arguments: &[String]) -> Result<Vec<String>, String> {
    let spelled =
        || console::usage("kobo dev grab [--out PATH] [--device IP | --reader NAME]".to_owned());
    let mut shot = Vec::new();
    let mut named = false;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            flag if crate::is_device_flag(flag) => {
                if named {
                    return Err(one_reader());
                }
                named = true;
                shot.push("--device".to_owned());
                shot.push(words.next().ok_or_else(spelled)?.clone());
            }
            "--out" => {
                shot.push(word.clone());
                shot.push(words.next().ok_or_else(spelled)?.clone());
            }
            _ => return Err(spelled()),
        }
    }
    if !named {
        return Err(no_reader());
    }
    Ok(shot)
}

/// What a verb says when the line names more than one reader.
fn one_reader() -> String {
    console::usage("--device is given more than once. Name one reader.")
}

/// What a verb says when the line reached it with no reader to go to.
fn no_reader() -> String {
    console::target(format!(
        "These act on a reader. Name one with --device IP or --reader NAME. {}",
        crate::targets::SAVE_A_READER
    ))
}

/// One command for a reader's session: where it goes and the words of it.
#[derive(Debug, Eq, PartialEq)]
struct Asked {
    host: String,
    words: Vec<String>,
}

impl Asked {
    /// Reads the line after `kobo dev`. `--reader NAME` has become
    /// `--device ADDRESS` by the time it gets here, and a saved reader has
    /// been filled in the same way.
    fn read(verb: &str, arguments: &[String]) -> Result<Self, String> {
        let mut host = None;
        let mut words = vec![verb.to_owned()];
        let mut rest = arguments.iter();
        while let Some(word) = rest.next() {
            if crate::is_device_flag(word) {
                if host.is_some() {
                    return Err(one_reader());
                }
                let value = rest
                    .next()
                    .ok_or_else(|| console::usage("--device takes a host"))?;
                if !crate::valid_device_host(value) {
                    return Err(console::usage(
                        "device host contains unsupported characters",
                    ));
                }
                host = Some(value.clone());
            } else {
                words.push(word.clone());
            }
        }
        // Read with the reader's own grammar and a panel with no edges, so
        // everything but a point off the panel is caught before the trip.
        kobod::developer::Command::parse(&words.join(" "), u32::MAX, u32::MAX)
            .map_err(console::usage)?;
        Ok(Self {
            host: host.ok_or_else(no_reader)?,
            words,
        })
    }

    /// What the reader's shell is asked to run. Each word is quoted whole,
    /// because a key may be any character a keyboard types, and to a shell
    /// several of those mean something.
    fn script(&self) -> String {
        let quoted = self
            .words
            .iter()
            .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        format!("exec '{ROOT}/bin/kobod' --dev {quoted}\n")
    }
}

/// Sends one command to the reader and returns what its session said.
fn ask(asked: &Asked) -> Result<String, String> {
    let host = &asked.host;
    let output = crate::panel::run_remote_shell_waking(
        &format!("root@{host}"),
        &asked.script(),
        ASK_TIMEOUT,
    )
    .map_err(crate::unreachable_device)?;
    if output.status.code() == Some(255) {
        return Err(crate::unreachable_device(crate::remote_shell_error(
            format!("The reader at {host} did not answer"),
            &output.stdout,
            &output.stderr,
        )));
    }
    answer(
        host,
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// Reads what came back from `kobod --dev`: what the session said when the
/// command worked, and why not when it did not.
///
/// A refusal is the session's own sentence, so developer mode being off
/// reads here exactly as it does on the reader. A Cobalt from before this
/// answers with its usage and a reader with no Cobalt has no `kobod` at
/// all, and each is said as what it is.
fn answer(host: &str, worked: bool, stdout: &str, stderr: &str) -> Result<String, String> {
    if worked {
        return Ok(stdout.trim_end().to_owned());
    }
    if stderr.contains("usage: kobod") {
        return Err(format!(
            "The Cobalt on the reader at {host} is too old to be driven from a computer. \
             Update Cobalt from the reader's Settings."
        ));
    }
    if stderr.contains("kobod: not found") || stderr.contains("No such file") {
        return Err(format!("There is no Cobalt on the reader at {host}."));
    }
    let said = stderr
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("kobod: "))
        .unwrap_or_else(|| stderr.trim());
    if said.is_empty() {
        return Err(format!("The reader at {host} refused and did not say why."));
    }
    Err(said.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `captured` against a session that answers `said`, and reports
    /// what was asked of it and whether the panel was read.
    fn capture_with(
        line: &str,
        said: Result<String, String>,
    ) -> (Result<(), String>, Option<Asked>, bool) {
        let asked = std::cell::RefCell::new(None);
        let read = std::cell::Cell::new(false);
        let outcome = captured(
            &words(line),
            |question| {
                *asked.borrow_mut() = Some(Asked {
                    host: question.host.clone(),
                    words: question.words.clone(),
                });
                said
            },
            || {
                read.set(true);
                Ok(())
            },
        );
        (outcome, asked.into_inner(), read.get())
    }

    #[test]
    fn a_grab_or_a_film_naming_two_readers_asks_neither_and_reads_neither() {
        for line in [
            "--device 192.0.2.1 --device 192.0.2.2",
            "--seconds 10 --device 192.0.2.1 -s 192.0.2.2",
            "--device 192.0.2.1 --device 192.0.2.1",
        ] {
            let (outcome, asked, read) = capture_with(line, Ok(String::new()));
            let error = outcome.expect_err(line);
            assert_eq!(console::category_of(&error), console::EXIT_USAGE, "{line}");
            assert_eq!(asked, None, "{line}");
            assert!(!read, "{line}");
        }
        assert!(grab_arguments(&words("--device 192.0.2.1 --device 192.0.2.2")).is_err());
    }

    #[test]
    fn a_verb_naming_two_readers_is_refused_rather_than_sent_to_the_first() {
        let error = asked("tap 10,10 --device 192.0.2.1 --device 192.0.2.2").expect_err("two");
        assert_eq!(console::category_of(&error), console::EXIT_USAGE);
    }

    #[test]
    fn a_grab_and_a_film_are_refused_in_the_readers_words_while_developer_mode_is_off() {
        for line in [
            "--out about.png --device 192.168.1.23",
            "--seconds 10 --device 192.168.1.23",
        ] {
            let (outcome, asked, read) =
                capture_with(line, Err(kobod::developer::REFUSAL.to_owned()));
            assert_eq!(outcome, Err(kobod::developer::REFUSAL.to_owned()), "{line}");
            assert!(!read, "nothing is read from the panel after a refusal");
            assert_eq!(
                asked,
                Some(Asked {
                    host: "192.168.1.23".to_owned(),
                    words: vec!["screen".to_owned()],
                }),
                "the session is asked with the verb that changes nothing"
            );
        }
    }

    #[test]
    fn a_grab_reads_the_panel_once_the_session_has_answered() {
        let (outcome, _, read) = capture_with("--device 192.168.1.23", Ok(String::new()));
        assert_eq!(outcome, Ok(()));
        assert!(read);
    }

    #[test]
    fn a_film_with_no_reader_named_asks_nothing_and_reads_nothing() {
        let (outcome, asked, read) = capture_with("--seconds 10", Ok(String::new()));
        assert_eq!(outcome, Err(no_reader()));
        assert_eq!(asked, None);
        assert!(!read);
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn asked(line: &str) -> Result<Asked, String> {
        let words = words(line);
        Asked::read(&words[0], &words[1..])
    }

    #[test]
    fn only_the_verbs_that_drive_a_reader_are_taken_from_the_simulator() {
        for verb in ["tap", "swipe", "key", "screen", "awake", "grab", "record"] {
            assert!(is_verb(verb), "{verb}");
        }
        for other in [
            "127.0.0.1:8787",
            "--builtin",
            "--runtime",
            "localhost:9000",
            "",
        ] {
            assert!(!is_verb(other), "{other}");
        }
    }

    #[test]
    fn a_command_goes_to_the_reader_named_wherever_on_the_line_it_is_named() {
        let expected = Asked {
            host: "192.168.1.23".to_owned(),
            words: words("swipe 900,700 200,700 300"),
        };
        assert_eq!(
            asked("swipe 900,700 200,700 300 --device 192.168.1.23").as_ref(),
            Ok(&expected)
        );
        assert_eq!(
            asked("swipe -s 192.168.1.23 900,700 200,700 300").as_ref(),
            Ok(&expected)
        );
    }

    #[test]
    fn a_slip_in_a_command_is_answered_here_in_the_readers_own_words() {
        for (line, said) in [
            (
                "tap 540 --device 192.168.1.23",
                "\"540\" is not a point. A point is written X,Y in pixels.",
            ),
            (
                "awake 4000 --device 192.168.1.23",
                "awake takes a number of seconds from 1 to 3600, such as awake 600.",
            ),
            (
                "screen now --device 192.168.1.23",
                "screen takes nothing after it.",
            ),
        ] {
            // Said as a wrong invocation, so the exit status tells a script
            // the command never left this computer.
            assert_eq!(asked(line), Err(console::usage(said)), "{line}");
        }
        // How big the panel is, only the reader knows.
        assert!(asked("tap 99999,99999 --device 192.168.1.23").is_ok());
    }

    #[test]
    fn a_command_with_no_reader_to_go_to_says_how_to_name_one() {
        let refused = asked("screen").unwrap_err();
        assert!(
            console::display(&refused).contains("--device IP or --reader NAME"),
            "{refused}"
        );
        assert!(asked("screen --device").is_err());
        assert!(asked("screen --device a;b").is_err());
    }

    #[test]
    fn every_word_reaches_the_readers_shell_as_one_argument_whatever_it_is() {
        let asked = asked("key ' $ ; ` shift+a --device 192.168.1.23").expect("a command");
        assert_eq!(
            asked.script(),
            "exec '/mnt/onboard/.adds/cobalt/bin/kobod' --dev 'key' ''\\''' '$' ';' '`' 'shift+a'\n"
        );
    }

    #[test]
    fn what_the_session_said_is_what_is_printed_and_its_refusal_is_the_error() {
        assert_eq!(answer("r", true, "", ""), Ok(String::new()));
        assert_eq!(
            answer(
                "r",
                true,
                "screen 7 of todo, panel 1072 by 1448\nButton 1,2,3,4 41 Open\n",
                ""
            ),
            Ok("screen 7 of todo, panel 1072 by 1448\nButton 1,2,3,4 41 Open".to_owned())
        );
        assert_eq!(
            answer(
                "r",
                false,
                "",
                "kobod: Developer mode is off. Turn it on in Settings, About.\n"
            ),
            Err("Developer mode is off. Turn it on in Settings, About.".to_owned())
        );
        // Whatever the login prints ahead of it is not the answer.
        assert_eq!(
            answer(
                "r",
                false,
                "",
                "Warning: Permanently added the host.\nkobod: Cobalt is not running on this \
                 reader, so there is nothing to drive. Open Cobalt and try again.\n"
            ),
            Err(
                "Cobalt is not running on this reader, so there is nothing to drive. Open \
                 Cobalt and try again."
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_reader_whose_cobalt_cannot_be_driven_says_so_rather_than_printing_its_usage() {
        assert_eq!(
            answer(
                "192.168.1.23",
                false,
                "",
                "kobod: usage: kobod [--sim-socket PATH --frame PATH]\n"
            ),
            Err(
                "The Cobalt on the reader at 192.168.1.23 is too old to be driven from a \
                 computer. Update Cobalt from the reader's Settings."
                    .to_owned()
            )
        );
        assert_eq!(
            answer(
                "192.168.1.23",
                false,
                "",
                "sh: exec: line 1: /mnt/onboard/.adds/cobalt/bin/kobod: not found\n"
            ),
            Err("There is no Cobalt on the reader at 192.168.1.23.".to_owned())
        );
        assert_eq!(
            answer("192.168.1.23", false, "", ""),
            Err("The reader at 192.168.1.23 refused and did not say why.".to_owned())
        );
    }

    #[test]
    fn a_grab_is_a_shot_of_a_reader_and_never_of_the_simulator() {
        assert_eq!(
            grab_arguments(&words("--out about.png -s 192.168.1.23")),
            Ok(words("--out about.png --device 192.168.1.23"))
        );
        assert_eq!(
            grab_arguments(&words("--device 192.168.1.23")),
            Ok(words("--device 192.168.1.23"))
        );
        for line in ["", "--out about.png", "--address 127.0.0.1:8787", "--ideal"] {
            assert!(grab_arguments(&words(line)).is_err(), "{line:?}");
        }
    }

    #[test]
    fn the_help_explains_every_verb_with_an_example_and_keeps_the_simulators_forms() {
        for verb in VERBS {
            let form = format!("       kobo dev {verb}");
            assert!(USAGE.contains(&form), "no usage line for {verb}");
            let example = format!("                       kobo dev {verb}");
            assert!(USAGE.contains(&example), "no example for {verb}");
        }
        assert!(USAGE.contains("usage: kobo dev [--builtin] [ADDRESS]"));
        assert!(USAGE.contains("kobo dev --runtime [ADDRESS] [--apps IDs]"));
        assert!(USAGE.contains("Settings, About"));
    }
}
