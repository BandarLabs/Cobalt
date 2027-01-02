//! The reader's sleep wallpaper, from a computer: the same choices Settings
//! offers under Battery, Sleep wallpaper, and pictures of the owner's own.
//!
//! Pictures sent from here go on Settings' shelf as `picture-NAME.jpg`, where
//! Settings offers them beside the pictures Cobalt ships and Frame's photos.
//! A choice made here is prepared here, by the same code Settings uses, and
//! written where the runtime reads it at every sleep, so a picture chosen on
//! a computer looks exactly as one chosen on the reader.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const COBALT_ROOT: &str = "/mnt/onboard/.adds/cobalt";
const KOBOD: &str = "/mnt/onboard/.adds/cobalt/bin/kobod";
/// What Settings looks for on its shelf.
const PREFIX: &str = "picture-";
/// The prefixes Settings sees Cobalt's pictures and Frame's photos under.
const SHIPPED_PREFIX: &str = "cobalt.";
const FRAME_PREFIX: &str = "frame.";
/// Cobalt's own drawn picture, which needs nothing prepared.
const COBALT: &str = "cobalt";

/// Whether `name` is a picture the reader draws for itself at each sleep,
/// Cobalt's own or a scene: nothing is prepared for one and no border
/// applies to it.
fn is_drawn(name: &str) -> bool {
    name == COBALT || kobo_ui::SleepScene::from_name(name).is_some()
}
/// Settings' records, as the runtime and Settings both read them.
const CHOICE: &str = "sleep-picture-choice";
const FIT: &str = "sleep-picture-fit";
const LOGO: &str = "sleep-picture-logo";
const PREPARED: &str = "sleep-picture";
/// The long side a picture is shrunk to: the tallest panel Cobalt runs on,
/// so no reader is shown a picture smaller than itself.
const LONGEST: u32 = 1920;
/// The largest file read from this computer, well above any camera's.
const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// The most a name keeps, so it still reads under a tile.
const MAX_NAME: usize = 40;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(180);
const USAGE: &str = concat!(
    "usage: kobo wallpaper ls ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper add PICTURE... ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper choose NAME ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper border on|off ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper logo top|bottom ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper get NAME --out FILE ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo wallpaper rm NAME ",
    crate::targets::target_choice!(),
    "\n\
     \n\
     The picture the reader shows while it sleeps in Cobalt, as Settings,\n\
     Battery, Sleep wallpaper chooses it on the reader.\n\
     \n\
     \x20 ls              Every picture there is to choose, the chosen one\n\
     \x20                 marked, and how it is shown.\n\
     \x20 add PICTURE...  Send PNG or JPEG pictures of your own. Each is named\n\
     \x20                 after its file; one with the same name is replaced.\n\
     \x20 choose NAME     Show this picture while asleep, by the name or the\n\
     \x20                 title ls shows. cobalt is Cobalt's own picture.\n\
     \x20                 random changes scenes during the day, random-static\n\
     \x20                 changes the picture at each sleep.\n\
     \x20 mode auto|battery   Desk refresh on power, or save battery always.\n\
     \x20 location LAT,LON,CITY|clear   Weather sends coordinates to Open-Meteo.\n\
     \x20 edition IN:top,business,science   Use Google News. Append :feed for feed order.\n\
     \x20 highlight TEXT|clear   A favourite line for Reading life.\n\
     \x20 agenda FILE|clear   Tab-separated local date, HH:MM and event.\n\
     \x20 border on|off   Keep all of the picture inside a white border, or\n\
     \x20                 fill the screen and crop what overhangs.\n\
     \x20 logo top|bottom Where the Cobalt logo sits on the picture.\n\
     \x20 get NAME --out FILE  Save a copy of a picture on this computer, to\n\
     \x20                 look at before choosing it.\n\
     \x20 rm NAME         Remove a picture you sent.\n\
     \n\
     \x20 ls and kobo sleep status take --json for one JSON object instead.\n",
    crate::targets::saved_reader_note!(),
    crate::app_sends::waits_note!(),
);

/// Where a command acts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Device(String),
    Sim,
}

fn desk_option(verb: &str, rest: &[String]) -> Result<(), String> {
    match verb {
        "edition" => one(USAGE, rest, |target, word| {
            let edition = kobo_ui::NewsEdition::parse(word).ok_or(
                "Choose a country and one to three different sections, such as IN:world,sports,science.",
            )?;
            Files::of(target).write(
                Place::State,
                kobo_ui::NewsEdition::KEY,
                edition.kept().as_bytes(),
            )?;
            choose(target, "newspaper").map(|_| ())
        }),
        "mode" => one(USAGE, rest, |target, word| {
            if !matches!(word, "auto" | "battery") {
                return Err("Choose auto or battery.".into());
            }
            Files::of(target).write(Place::State, "desk-mode", word.as_bytes())
        }),
        "location" => one(USAGE, rest, |target, word| {
            let files = Files::of(target);
            if word == "clear" {
                return files.remove(Place::State, "desk-location");
            }
            kobo_ui::DeskPlace::parse(word)
                .ok_or("Use latitude,longitude,city, for example 12.97,77.59,Bengaluru")?;
            files.write(Place::State, "desk-location", word.as_bytes())
        }),
        "highlight" => one(USAGE, rest, |target, word| {
            let files = Files::of(target);
            if word == "clear" {
                return files.remove(Place::State, "desk-highlight");
            }
            if word.trim().is_empty()
                || word.chars().count() > 120
                || word.chars().any(char::is_control)
            {
                return Err("Use one line of up to 120 characters.".into());
            }
            files.write(Place::State, "desk-highlight", word.trim().as_bytes())
        }),
        "agenda" => one(USAGE, rest, |target, word| {
            let files = Files::of(target);
            if word == "clear" {
                return files.remove(Place::State, "desk-agenda");
            }
            if fs::metadata(word).map_err(|e| e.to_string())?.len() > 65536 {
                return Err("Use an agenda of at most 64 KiB.".into());
            }
            let agenda = fs::read_to_string(word).map_err(|e| e.to_string())?;
            if agenda.len() > 65536 || !agenda.lines().all(|row| kobod::desk::event(row).is_some())
            {
                return Err("Use one event per line, with a date, time and title separated by tabs (YYYY-MM-DD, HH:MM, title).".into());
            }
            files.write(Place::State, "desk-agenda", agenda.as_bytes())
        }),
        _ => Err(USAGE.to_owned()),
    }
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    let Some((verb, rest)) = arguments.split_first() else {
        return super::print_command_help(USAGE);
    };
    match verb.as_str() {
        "ls" => list(rest),
        "edition" | "mode" | "location" | "highlight" | "agenda" => desk_option(verb, rest),
        "add" => add(rest),
        "choose" => one(USAGE, rest, |target, name| {
            let chosen = choose(target, name)?;
            println!("The reader shows {} while it sleeps.", chosen.title);
            Ok(())
        }),
        "border" => one(USAGE, rest, |target, word| {
            let border = match word {
                "on" => true,
                "off" => false,
                _ => return Err(USAGE.to_owned()),
            };
            set_border(target, border)?;
            println!(
                "{}",
                if border {
                    "The picture keeps a white border."
                } else {
                    "The picture fills the screen."
                }
            );
            Ok(())
        }),
        "logo" => one(USAGE, rest, |target, word| {
            let top = match word {
                "top" => true,
                "bottom" => false,
                _ => return Err(USAGE.to_owned()),
            };
            set_logo(target, top)?;
            println!(
                "The logo sits towards the {}.",
                if top { "top" } else { "bottom" }
            );
            Ok(())
        }),
        "get" => {
            let at = rest
                .iter()
                .position(|word| word == "--out")
                .ok_or_else(|| USAGE.to_owned())?;
            let out = rest.get(at + 1).ok_or_else(|| USAGE.to_owned())?.clone();
            let mut rest = rest.to_vec();
            rest.drain(at..=at + 1);
            let (named, target) = parse(&rest)?;
            let [name] = named.as_slice() else {
                return Err(USAGE.to_owned());
            };
            match picture_bytes(&target, name)? {
                Some(bytes) => {
                    fs::write(&out, bytes)
                        .map_err(|error| format!("Could not write {out}: {error}"))?;
                    println!("Saved {name} to {out}.");
                }
                None => println!(
                    "{name} is drawn by the reader at each sleep; there is no file to save."
                ),
            }
            Ok(())
        }
        "rm" => one(USAGE, rest, |target, name| {
            remove(target, name)?;
            println!(
                "Removed {}. A reader showing it while asleep keeps it until another is chosen.",
                short_name(name)
            );
            Ok(())
        }),
        _ => Err(USAGE.to_owned()),
    }
}

const SLEEP_USAGE: &str = concat!(
    "usage: kobo sleep status ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo sleep stay on|off ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo sleep after 5|15|30|60 ",
    crate::targets::target_choice!(),
    "\n\
     \n\
     How the reader sleeps, as Settings, Battery sets it on the reader.\n\
     \n\
     \x20 status          Whether the reader stays in Cobalt when asleep, how\n\
     \x20                 long it waits untouched, and its sleep wallpaper.\n\
     \x20 stay on|off     Stay in Cobalt when asleep and wake on the same\n\
     \x20                 screen, or go back to the Kobo reader to sleep.\n\
     \x20 after MINUTES   How long an untouched reader waits before sleeping\n\
     \x20                 in Cobalt.\n",
    crate::targets::saved_reader_note!(),
);
/// The waits Settings offers, in minutes.
const SLEEP_AFTER_CHOICES: [u16; 4] = [5, 15, 30, 60];
const SLEEP_AFTER_DEFAULT: u16 = 15;
const SLEEP_IN_PLACE: &str = "sleep-in-place";
const SLEEP_IN_PLACE_DEFAULT: &str = "sleep-in-place-default";
const SLEEP_AFTER: &str = "sleep-after";

const APPEARANCE_USAGE: &str = "\
usage: kobo appearance status [--json] [--reader NAME | --device IP | --sim]
       kobo appearance light|dark|auto [--reader NAME | --device IP | --sim]

Auto switches to dark at sunset and back to light at sunrise.";

fn check_appearance(target: &Target) -> Result<(), String> {
    if matches!(target, Target::Sim)
        || installed_cobalt(target, false)?
            .version
            .as_deref()
            .is_some_and(|v| kobo_app_store::cobalt_version_at_least(v, "0.3.73"))
    {
        Ok(())
    } else {
        Err("Update Cobalt on your Kobo to 0.3.73 or later to change screen appearance.".into())
    }
}

fn appearance(target: &Target) -> Result<kobod::appearance::Choice, String> {
    check_appearance(target)?;
    Ok(Files::of(target)
        .read(Place::State, kobod::appearance::APPEARANCE_KEY)?
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(kobod::appearance::Choice::from_word)
        .unwrap_or_default())
}

pub fn appearance_command(arguments: &[String]) -> Result<(), String> {
    if arguments.is_empty() || super::wants_help(arguments) {
        return super::print_command_help(APPEARANCE_USAGE);
    }
    let (as_json, rest) = super::take_json(arguments);
    one(APPEARANCE_USAGE, &rest, |target, word| {
        let choice = if word == "status" {
            appearance(target)?
        } else {
            if as_json {
                return Err(crate::console::usage(
                    "Use --json with 'kobo appearance status'. Omit it when changing appearance.",
                ));
            }
            let choice = kobod::appearance::Choice::from_word(word).ok_or_else(|| {
                crate::console::usage("Choose light, dark or auto for screen appearance.")
            })?;
            check_appearance(target)?;
            Files::of(target).write(
                Place::State,
                kobod::appearance::APPEARANCE_KEY,
                choice.word().as_bytes(),
            )?;
            choice
        };
        if as_json {
            crate::console::Console::print_json(
                "appearance status",
                &serde_json::json!({"appearance":choice.word()}),
            );
        } else {
            println!("Screen appearance: {}", choice.word());
        }
        Ok(())
    })
}

pub fn sleep_command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(SLEEP_USAGE);
    }
    let Some((verb, rest)) = arguments.split_first() else {
        return super::print_command_help(SLEEP_USAGE);
    };
    match verb.as_str() {
        "status" => {
            let (as_json, rest) = super::take_json(rest);
            let (named, target) = parse(&rest)?;
            if !named.is_empty() {
                return Err(SLEEP_USAGE.to_owned());
            }
            let sleep = sleep_settings(&target)?;
            let wallpapers = wallpapers(&target)?;
            if as_json {
                let mut data = sleep_json(sleep, &wallpapers);
                if let Ok(choice) = appearance(&target) {
                    data["appearance"] = choice.word().into();
                }
                crate::console::Console::print_json("sleep status", &data);
                return Ok(());
            }
            let title = wallpapers
                .pictures
                .iter()
                .find(|picture| picture.name == wallpapers.chosen)
                .map_or("Cobalt", |picture| picture.title.as_str());
            println!(
                "Stay in Cobalt when asleep: {}",
                if sleep.stay { "on" } else { "off" }
            );
            println!("Sleep after: {} min", sleep.after_minutes);
            println!("Sleep wallpaper: {title}");
            Ok(())
        }
        "stay" => one(SLEEP_USAGE, rest, |target, word| {
            let stay =
                match word {
                    "on" => true,
                    "off" => false,
                    _ => return Err(crate::console::usage(
                        "Use on or off to choose whether your Kobo stays in Cobalt during sleep.",
                    )),
                };
            set_stay(target, stay)?;
            println!(
                "{}",
                if stay {
                    "The reader stays in Cobalt when asleep and wakes on the same screen."
                } else {
                    "Your Kobo leaves Cobalt when it goes to sleep."
                }
            );
            Ok(())
        }),
        "after" => one(SLEEP_USAGE, rest, |target, word| {
            let minutes = word
                .parse::<u16>()
                .ok()
                .filter(|minutes| SLEEP_AFTER_CHOICES.contains(minutes))
                .ok_or_else(|| {
                    crate::console::usage("Choose a sleep timer of 5, 15, 30 or 60 minutes.")
                })?;
            set_sleep_after(target, minutes)?;
            println!("Your Kobo will sleep after {minutes} minutes of inactivity.");
            Ok(())
        }),
        _ => Err(SLEEP_USAGE.to_owned()),
    }
}

const UPDATES_USAGE: &str = concat!(
    "usage: kobo updates status [--json] ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo updates notes [--json] ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo updates now [--json] ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo updates cobalt on|off ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo updates apps on|off ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo updates channel stable|beta ",
    crate::targets::target_choice!(),
    "\n\
     \n\
     Manage updates on your Kobo. To update the command on this computer,\n\
     use kobo update.\n\
     \n\
     \x20 status              Whether Cobalt and its apps update by themselves,\n\
     \x20                     and which channel they come from.\n\
     \x20 notes               The full release notes of every release on the\n\
     \x20                     reader's channel newer than its Cobalt: what an\n\
     \x20                     update would bring. Read from GitHub by this\n\
     \x20                     computer.\n\
     \x20 now                 Check the selected channel and install any newer\n\
     \x20                     release, even if automatic updates are off. Leave\n\
     \x20                     your Kobo idle for a minute to download it. The\n\
     \x20                     update takes effect the next time Cobalt starts.\n\
     \x20                     Use notes to review releases without installing.\n\
     \x20 cobalt on|off       Turn automatic Cobalt updates on or off.\n\
     \x20 apps on|off         Turn automatic app updates on or off.\n\
     \x20 channel stable|beta Take releases from the stable or the beta\n\
     \x20                     channel. Beta gets changes first and is tested\n\
     \x20                     less; going back waits for stable to catch up.\n",
    crate::targets::saved_reader_note!(),
);

/// Where the runtime keeps the owner's update choices.
const AUTO_UPDATE: &str = "auto-update";

/// How the reader updates itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Updates {
    pub cobalt: bool,
    pub apps: bool,
    pub beta: bool,
}

impl Default for Updates {
    /// What the runtime assumes with no file: both on, stable.
    fn default() -> Self {
        Self {
            cobalt: true,
            apps: true,
            beta: false,
        }
    }
}

impl Updates {
    /// Read the way the runtime reads its file: a line it does not know
    /// leaves the default standing.
    fn read(text: &str) -> Self {
        let mut chosen = Self::default();
        for line in text.lines() {
            match line.trim() {
                "cobalt=off" => chosen.cobalt = false,
                "cobalt=on" => chosen.cobalt = true,
                "apps=off" => chosen.apps = false,
                "apps=on" => chosen.apps = true,
                "channel=stable" => chosen.beta = false,
                "channel=beta" => chosen.beta = true,
                _ => {}
            }
        }
        chosen
    }

    /// Written exactly as the runtime writes it.
    fn render(self) -> String {
        let word = |on: bool| if on { "on" } else { "off" };
        format!(
            "cobalt={}\napps={}\nchannel={}\n",
            word(self.cobalt),
            word(self.apps),
            if self.beta { "beta" } else { "stable" }
        )
    }

    /// As `kobo updates status --json` prints it.
    #[must_use]
    pub fn json(self) -> serde_json::Value {
        serde_json::json!({
            "cobalt": self.cobalt,
            "apps": self.apps,
            "channel": if self.beta { "beta" } else { "stable" },
        })
    }
}

/// The reader's update choices.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn updates(target: &Target) -> Result<Updates, String> {
    Ok(Files::of(target)
        .read(Place::Runtime, AUTO_UPDATE)?
        .map_or_else(Updates::default, |bytes| {
            Updates::read(&String::from_utf8_lossy(&bytes))
        }))
}

/// A development build can replace the binaries without changing VERSION.
/// Ask the installed binary first. Its usage lists the supported commands,
/// so a backport can offer updates without guessing from a release number.
#[derive(Default)]
struct ReaderBuild {
    version: Option<String>,
    can_update_now: Option<bool>,
}

impl ReaderBuild {
    fn read(output: &str) -> Self {
        let mut build = Self::default();
        let mut marker = None;
        for line in output.lines().map(str::trim) {
            if let Some(version) = line.strip_prefix("kobod ") {
                if kobo_app_store::cobalt_version_at_least(version, "0.0.0") {
                    build.version = Some(version.to_owned());
                }
            } else if let Some(version) = line.strip_prefix("marker ") {
                if kobo_app_store::cobalt_version_at_least(version, "0.0.0") {
                    marker = Some(version.to_owned());
                }
            } else if line.contains("usage: kobod ") {
                build.can_update_now = Some(
                    line.split_ascii_whitespace()
                        .any(|word| word.trim_matches(['[', ']']) == "--update-now"),
                );
            }
        }
        build.version = build.version.or(marker);
        build
    }
}

fn installed_cobalt(target: &Target, check_updates: bool) -> Result<ReaderBuild, String> {
    let Target::Device(host) = target else {
        return Ok(ReaderBuild::default());
    };
    let mut script = format!(
        "'{KOBOD}' 2>/dev/null | sed -n '1p'\n\
         printf 'marker %s\\n' \"$(cat '{COBALT_ROOT}/VERSION' 2>/dev/null)\"\n"
    );
    if check_updates {
        // Older binaries print usage on stderr and exit with a nonzero status.
        let _ = writeln!(script, "'{KOBOD}' --help 2>&1 || true");
    }
    let output = remote(host, &script)?;
    Ok(ReaderBuild::read(&String::from_utf8_lossy(&output.stdout)))
}

/// What the reader's Cobalt found when it was asked to check for a newer
/// release.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateFound {
    /// Nothing newer than this version is on its channel.
    Current(String),
    /// This version is, and the reader will install it.
    Newer(String),
}

impl UpdateFound {
    /// What to tell the owner. A newer release is not installed by the time
    /// this is said, so it says when it will be and not that it was.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Current(version) => {
                format!("Cobalt {version} is up to date on this channel.")
            }
            Self::Newer(version) => format!(
                "Cobalt {version} is available. Leave your Kobo idle for a minute to let it download. \
                 Once downloaded, the update takes effect the next time Cobalt starts."
            ),
        }
    }

    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        let (found, version) = match self {
            Self::Current(version) => ("current", version),
            Self::Newer(version) => ("newer", version),
        };
        serde_json::json!({ "found": found, "version": version, "said": self.sentence() })
    }

    /// Reads what `kobod --update-now` printed and how it ended.
    ///
    /// The reader's Cobalt makes the check and words its own refusals, so
    /// one of those is passed on as it was said. A Cobalt from before this
    /// answers the flag with its usage, and a reader with no Cobalt has no
    /// `kobod` to run, and each of those is said as what it is.
    ///
    /// # Errors
    ///
    /// The sentence that says why nothing was found out.
    pub fn read(host: &str, worked: bool, stdout: &str, stderr: &str) -> Result<Self, String> {
        if worked {
            let line = stdout.lines().rev().find(|line| !line.trim().is_empty());
            return match line.and_then(|line| line.trim().split_once(' ')) {
                Some(("current", version)) => Ok(Self::Current(version.trim().to_owned())),
                Some(("found", version)) => Ok(Self::Newer(version.trim().to_owned())),
                _ => Err(format!(
                    "The reader at {host} answered in a way this kobo does not know. \
                     Update kobo on this computer: kobo update"
                )),
            };
        }
        if stderr.contains("usage: kobod") {
            return Err("This version of Cobalt can only check for updates on your Kobo. Open Settings → Software update → Check for updates.".to_owned());
        }
        if stderr.contains("kobod: not found") || stderr.contains("No such file") {
            return Err(format!("There is no Cobalt on the reader at {host}."));
        }
        let said = stderr
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.strip_prefix("kobod: ").unwrap_or(line))
            .unwrap_or_default();
        if said.is_empty() {
            return Err(format!(
                "The reader at {host} did not check and did not say why."
            ));
        }
        Err(said.to_owned())
    }
}

/// Longer than the reader's Cobalt is given to answer, which is a minute.
const UPDATE_ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(75);

/// Asks the Cobalt open on a reader to check for a newer release now.
///
/// Nothing is installed from here. The reader makes the check and installs
/// what it finds by its own path, so this is the same update an owner gets
/// by waiting, sooner.
///
/// # Errors
///
/// When the reader cannot be reached, its Cobalt is not open or is too old
/// to be asked, or the check could not be made.
pub fn ask_for_update(target: &Target) -> Result<UpdateFound, String> {
    let Target::Device(host) = target else {
        return Err("The simulator has no releases to check for. Name a reader.".to_owned());
    };
    let output = super::run_remote_shell(
        &format!("root@{host}"),
        &format!("exec '{COBALT_ROOT}/bin/kobod' --update-now\n"),
        UPDATE_ASK_TIMEOUT,
    )
    .map_err(super::unreachable_device)?;
    if output.status.code() == Some(255) {
        return Err(super::unreachable_device(super::remote_shell_error(
            format!("The reader at {host} did not answer"),
            &output.stdout,
            &output.stderr,
        )));
    }
    UpdateFound::read(
        host,
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// Changes one of the reader's update choices and keeps the others.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn change_updates(
    target: &Target,
    change: impl FnOnce(&mut Updates),
) -> Result<Updates, String> {
    let mut chosen = updates(target)?;
    change(&mut chosen);
    Files::of(target).write(Place::Runtime, AUTO_UPDATE, chosen.render().as_bytes())?;
    Ok(chosen)
}

pub fn updates_command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(UPDATES_USAGE);
    }
    let Some((verb, rest)) = arguments.split_first() else {
        return super::print_command_help(UPDATES_USAGE);
    };
    let on_off = |word: &str| match word {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(crate::console::usage(
            "Choose on or off for automatic updates.",
        )),
    };
    let say = |chosen: Updates| {
        println!(
            "Automatic Cobalt updates: {}\nAutomatic app updates: {}\nKobo update channel: {}",
            if chosen.cobalt { "on" } else { "off" },
            if chosen.apps { "on" } else { "off" },
            if chosen.beta { "beta" } else { "stable" }
        );
    };
    match verb.as_str() {
        "status" => {
            let (as_json, rest) = super::take_json(rest);
            let (named, target) = parse_for(UPDATES_USAGE, &rest)?;
            if !named.is_empty() {
                return Err(UPDATES_USAGE.to_owned());
            }
            let chosen = updates(&target)?;
            if as_json {
                crate::console::Console::print_json("updates status", &chosen.json());
            } else {
                say(chosen);
            }
            Ok(())
        }
        "notes" => {
            let (as_json, rest) = super::take_json(rest);
            let (named, target) = parse_for(UPDATES_USAGE, &rest)?;
            if !named.is_empty() {
                return Err(UPDATES_USAGE.to_owned());
            }
            let beta = updates(&target)?.beta;
            let build = installed_cobalt(&target, as_json)?;
            let installed = build.version;
            let listing = crate::release_notes::fetch()?;
            let releases = crate::release_notes::newer(&listing, beta, installed.as_deref());
            if as_json {
                let mut data = crate::release_notes::answer(installed.as_deref(), beta, &releases);
                if let Some(supported) = build.can_update_now {
                    data["can_update_now"] = supported.into();
                }
                crate::console::Console::print_json("updates notes", &data);
            } else {
                crate::release_notes::print(installed.as_deref(), beta, &releases);
            }
            Ok(())
        }
        "now" => {
            let (as_json, rest) = super::take_json(rest);
            let (named, target) = parse_for(UPDATES_USAGE, &rest)?;
            if !named.is_empty() {
                return Err(UPDATES_USAGE.to_owned());
            }
            let found = ask_for_update(&target)?;
            if as_json {
                crate::console::Console::print_json("updates now", &found.json());
            } else {
                println!("{}", found.sentence());
            }
            Ok(())
        }
        "cobalt" => one(UPDATES_USAGE, rest, |target, word| {
            let on = on_off(word)?;
            say(change_updates(target, |chosen| chosen.cobalt = on)?);
            Ok(())
        }),
        "apps" => one(UPDATES_USAGE, rest, |target, word| {
            let on = on_off(word)?;
            say(change_updates(target, |chosen| chosen.apps = on)?);
            Ok(())
        }),
        "channel" => one(UPDATES_USAGE, rest, |target, word| {
            let beta = match word {
                "beta" => true,
                "stable" => false,
                _ => {
                    return Err(crate::console::usage(
                        "Choose stable or beta for your Kobo’s update channel.",
                    ))
                }
            };
            say(change_updates(target, |chosen| chosen.beta = beta)?);
            Ok(())
        }),
        _ => Err(UPDATES_USAGE.to_owned()),
    }
}

const TIMEZONE_USAGE: &str = concat!(
    "usage: kobo timezone status [--json] ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo timezone set ZONE ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo timezone clear ",
    crate::targets::target_choice!(),
    "\n\
     \x20      kobo timezone list [--json]\n\
     \n\
     The reader's time zone, as Settings, Time picks it on the reader.\n\
     \n\
     \x20 status      The zone the reader keeps time in, if one was chosen.\n\
     \x20 set ZONE    Keep time in ZONE, by its name (Asia/Kolkata) or its\n\
     \x20             city (Kolkata). list shows every one the reader knows.\n\
     \x20 clear       Forget the choice; the reader goes back to the time\n\
     \x20             its network gives it.\n\
     \x20 list        Every zone the reader offers, with its city.\n",
    crate::targets::saved_reader_note!(),
);

/// Where the runtime keeps the owner's time zone.
const TIME_ZONE: &str = "time-zone";

/// A zone the reader offers, by its name or its city, in any case.
fn find_zone(wanted: &str) -> Option<&'static kobo_policy::zones::Zone> {
    kobo_policy::zones::find(wanted).or_else(|| {
        let wanted = wanted.trim().to_lowercase();
        kobo_policy::zones::ZONES
            .iter()
            .find(|zone| zone.city.to_lowercase() == wanted)
    })
}

/// The zone the reader keeps time in, when the owner chose one it offers.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn time_zone(target: &Target) -> Result<Option<&'static kobo_policy::zones::Zone>, String> {
    Ok(Files::of(target)
        .read(Place::Runtime, TIME_ZONE)?
        .and_then(|bytes| kobo_policy::zones::find(&String::from_utf8_lossy(&bytes))))
}

/// Keeps time in `zone` on the reader, or forgets the choice.
///
/// # Errors
///
/// Returns an error when the name is not a zone the reader offers or the
/// reader cannot be reached.
pub fn set_time_zone(
    target: &Target,
    zone: Option<&str>,
) -> Result<Option<&'static kobo_policy::zones::Zone>, String> {
    let files = Files::of(target);
    let Some(wanted) = zone else {
        files.remove(Place::Runtime, TIME_ZONE)?;
        return Ok(None);
    };
    let zone = find_zone(wanted).ok_or_else(|| {
        format!("The reader offers no time zone called {wanted}. kobo timezone list shows them.")
    })?;
    files.write(
        Place::Runtime,
        TIME_ZONE,
        format!("{}\n", zone.id).as_bytes(),
    )?;
    Ok(Some(zone))
}

/// One zone as the JSON outputs give it.
#[must_use]
pub fn zone_json(zone: &kobo_policy::zones::Zone) -> serde_json::Value {
    serde_json::json!({
        "id": zone.id,
        "city": zone.city,
        "offset_minutes": kobo_policy::zones::offset_now(zone),
    })
}

pub fn timezone_command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(TIMEZONE_USAGE);
    }
    let Some((verb, rest)) = arguments.split_first() else {
        return super::print_command_help(TIMEZONE_USAGE);
    };
    match verb.as_str() {
        "list" => {
            let (as_json, rest) = super::take_json(rest);
            if !rest.is_empty() {
                return Err(TIMEZONE_USAGE.to_owned());
            }
            if as_json {
                let zones: Vec<serde_json::Value> =
                    kobo_policy::zones::ZONES.iter().map(zone_json).collect();
                crate::console::Console::print_json(
                    "timezone list",
                    &serde_json::json!({ "zones": zones }),
                );
            } else {
                for zone in kobo_policy::zones::ZONES {
                    println!("{}\t{}", zone.id, zone.city);
                }
            }
            Ok(())
        }
        "status" => {
            let (as_json, rest) = super::take_json(rest);
            let (named, target) = parse_for(TIMEZONE_USAGE, &rest)?;
            if !named.is_empty() {
                return Err(TIMEZONE_USAGE.to_owned());
            }
            let zone = time_zone(&target)?;
            if as_json {
                crate::console::Console::print_json(
                    "timezone status",
                    &serde_json::json!({ "zone": zone.map(zone_json) }),
                );
            } else {
                match zone {
                    Some(zone) => println!("{} ({})", zone.city, zone.id),
                    None => println!(
                        "No time zone chosen; the reader keeps the time its network gives it."
                    ),
                }
            }
            Ok(())
        }
        "set" => {
            let (named, target) = parse_for(TIMEZONE_USAGE, rest)?;
            if named.is_empty() {
                return Err(TIMEZONE_USAGE.to_owned());
            }
            // Joined, so `kobo timezone set New York` works unquoted.
            if let Some(zone) = set_time_zone(&target, Some(&named.join(" ")))? {
                println!("The reader keeps time in {} ({}).", zone.city, zone.id);
            }
            Ok(())
        }
        "clear" => {
            let (named, target) = parse_for(TIMEZONE_USAGE, rest)?;
            if !named.is_empty() {
                return Err(TIMEZONE_USAGE.to_owned());
            }
            set_time_zone(&target, None)?;
            println!("The reader keeps the time its network gives it.");
            Ok(())
        }
        _ => Err(TIMEZONE_USAGE.to_owned()),
    }
}

/// How the reader sleeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SleepSettings {
    /// Whether it stays in Cobalt when asleep: the owner's choice, or the
    /// reader's own default when there is none.
    pub stay: bool,
    pub after_minutes: u16,
}

/// How the reader sleeps, read the way the runtime reads it.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn sleep_settings(target: &Target) -> Result<SleepSettings, String> {
    let files = Files::of(target);
    let word = |key| -> Result<Option<bool>, String> {
        Ok(files.read(Place::State, key)?.and_then(|bytes| {
            match String::from_utf8_lossy(&bytes)
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            }
        }))
    };
    let stay = match word(SLEEP_IN_PLACE)? {
        Some(chosen) => chosen,
        None => word(SLEEP_IN_PLACE_DEFAULT)?.unwrap_or(false),
    };
    let after_minutes = files
        .read(Place::State, SLEEP_AFTER)?
        .and_then(|bytes| String::from_utf8_lossy(&bytes).trim().parse::<u16>().ok())
        .filter(|minutes| (1..=120).contains(minutes))
        .unwrap_or(SLEEP_AFTER_DEFAULT);
    Ok(SleepSettings {
        stay,
        after_minutes,
    })
}

/// Stays in Cobalt when asleep, or not.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn set_stay(target: &Target, stay: bool) -> Result<(), String> {
    Files::of(target).write(
        Place::State,
        SLEEP_IN_PLACE,
        if stay { b"on" } else { b"off" },
    )
}

/// How long an untouched reader waits before sleeping in Cobalt.
///
/// # Errors
///
/// Returns an error when the wait is not one Settings offers or the reader
/// cannot be reached.
pub fn set_sleep_after(target: &Target, minutes: u16) -> Result<(), String> {
    if !SLEEP_AFTER_CHOICES.contains(&minutes) {
        return Err(format!("the reader offers {SLEEP_AFTER_CHOICES:?} minutes"));
    }
    Files::of(target).write(Place::State, SLEEP_AFTER, minutes.to_string().as_bytes())
}

/// Splits the words after a verb into what they name and where to send it.
fn parse(arguments: &[String]) -> Result<(Vec<String>, Target), String> {
    let mut named = Vec::new();
    let mut target = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--sim" if target.is_none() => {
                target = Some(Target::Sim);
                index += 1;
            }
            flag if super::is_device_flag(flag) && target.is_none() => {
                let host = arguments.get(index + 1).ok_or_else(|| USAGE.to_owned())?;
                if !super::valid_device_host(host) {
                    return Err("device host contains unsupported characters".to_owned());
                }
                target = Some(Target::Device(host.clone()));
                index += 2;
            }
            flag if flag.starts_with('-') && kobo_ui::DeskPlace::parse(flag).is_none() => {
                return Err(USAGE.to_owned())
            }
            word => {
                named.push(word.to_owned());
                index += 1;
            }
        }
    }
    Ok((named, target.ok_or_else(|| USAGE.to_owned())?))
}

/// [`parse`] for a command with its own usage, which is said in place of
/// the wallpaper's when the words are wrong.
fn parse_for(usage: &str, arguments: &[String]) -> Result<(Vec<String>, Target), String> {
    parse(arguments).map_err(|why| if why == USAGE { usage.to_owned() } else { why })
}

/// A verb that takes exactly one word.
fn one(
    usage: &str,
    arguments: &[String],
    run: impl FnOnce(&Target, &str) -> Result<(), String>,
) -> Result<(), String> {
    let (named, target) = parse_for(usage, arguments)?;
    let [word] = named.as_slice() else {
        return Err(usage.to_owned());
    };
    run(&target, word)
}

/// One picture there is to choose.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wallpaper {
    /// The name Settings keeps it under, and `choose` takes.
    pub name: String,
    pub title: String,
    /// Whether it was sent from a computer, and so may be removed.
    pub sent: bool,
    /// The page an application on the reader wrote for today, when this is a
    /// wallpaper one added.
    pub offer: Option<kobo_ui::OfferedWallpaper>,
}

/// What the reader shows while asleep, and everything it could.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wallpapers {
    pub chosen: String,
    pub border: bool,
    pub logo_top: bool,
    pub battery_only: bool,
    pub edition: Option<kobo_ui::NewsEdition>,
    pub pictures: Vec<Wallpaper>,
}

/// Everything there is to choose, in the order Settings offers it.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn wallpapers(target: &Target) -> Result<Wallpapers, String> {
    let files = Files::of(target);
    let mut pictures = vec![Wallpaper {
        name: COBALT.to_owned(),
        title: "Cobalt".to_owned(),
        sent: false,
        offer: None,
    }];
    pictures.extend(files.offers()?.into_iter().map(|offer| Wallpaper {
        name: offer.name(),
        title: offer.title.clone(),
        sent: false,
        offer: Some(offer),
    }));
    pictures.extend(kobo_ui::SleepScene::ALL.map(|scene| Wallpaper {
        name: scene.name().to_owned(),
        title: scene.title().to_owned(),
        sent: false,
        offer: None,
    }));
    pictures.extend(
        super::SHIPPED_WALLPAPERS
            .iter()
            .map(|(file, title, _)| Wallpaper {
                name: format!("{SHIPPED_PREFIX}{file}"),
                title: (*title).to_owned(),
                sent: false,
                offer: None,
            }),
    );
    for (name, _) in files.list(Place::Settings)? {
        if name.starts_with(PREFIX)
            && Path::new(&name)
                .extension()
                .is_some_and(|ending| ending == "jpg")
        {
            pictures.push(Wallpaper {
                title: short_name(&name).replace('-', " "),
                name,
                sent: true,
                offer: None,
            });
        }
    }
    let manifest = files
        .read(Place::Frame, "manifest.v1")?
        .map(|bytes| frame_names(&bytes))
        .unwrap_or_default();
    for (name, _) in files.list(Place::Frame)? {
        if let Some(id) = name.strip_suffix(".png") {
            pictures.push(Wallpaper {
                title: manifest
                    .iter()
                    .find(|(photo, _)| photo == id)
                    .map_or_else(|| "Frame photo".to_owned(), |(_, title)| title.clone()),
                name: format!("{FRAME_PREFIX}{name}"),
                sent: false,
                offer: None,
            });
        }
    }
    let record = |key| -> Result<String, String> {
        Ok(files
            .read(Place::State, key)?
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
            .unwrap_or_default())
    };
    let chosen = record(CHOICE)?;
    Ok(Wallpapers {
        // Nothing chosen yet is the first shipped picture, which is what
        // the runtime shows then.
        chosen: if chosen.is_empty() {
            format!("{SHIPPED_PREFIX}{}", super::SHIPPED_WALLPAPERS[0].0)
        } else {
            chosen
        },
        border: record(FIT)? == "whole",
        logo_top: record(LOGO)? == "top",
        battery_only: record("desk-mode")? == "battery",
        edition: kobo_ui::NewsEdition::parse(&record(kobo_ui::NewsEdition::KEY)?),
        pictures,
    })
}

/// The pictures as `kobo wallpaper ls --json` prints them, and as the
/// window reads them.
#[must_use]
pub fn wallpapers_json(wallpapers: &Wallpapers) -> serde_json::Value {
    let pictures: Vec<serde_json::Value> = wallpapers
        .pictures
        .iter()
        .map(|picture| {
            serde_json::json!({
                "name": picture.name,
                "title": picture.title,
                "sent": picture.sent,
                "dynamic": kobo_ui::SleepScene::from_name(&picture.name).is_some_and(kobo_ui::SleepScene::dynamic),
                "hint": picture.offer.as_ref().map_or_else(
                    || kobo_ui::SleepScene::from_name(&picture.name)
                        .map(|scene| scene.hint().to_owned()),
                    |offer| Some(format!("{} From {}.", offer.hint, offer.label)),
                ),
                "chosen": picture.name == wallpapers.chosen,
            })
        })
        .collect();
    serde_json::json!({
        "chosen": wallpapers.chosen,
        "border": wallpapers.border,
        "edition":wallpapers.edition.as_ref().map(kobo_ui::NewsEdition::kept),
        "countries":kobo_ui::NewsEdition::COUNTRIES,
        "sections":kobo_ui::NewsEdition::SECTIONS,
        "mode": if wallpapers.battery_only {"battery"}else{"auto"},
        "logo": if wallpapers.logo_top { "top" } else { "bottom" },
        "pictures": pictures,
    })
}

/// How the reader sleeps as `kobo sleep status --json` prints it.
#[must_use]
pub fn sleep_json(sleep: SleepSettings, wallpapers: &Wallpapers) -> serde_json::Value {
    serde_json::json!({
        "stay": sleep.stay,
        "after_minutes": sleep.after_minutes,
        "after_choices": SLEEP_AFTER_CHOICES,
        "wallpaper": wallpapers_json(wallpapers),
    })
}

/// The bytes of one picture there is to choose, so a computer can show it.
///
/// Cobalt's own drawn picture has none: it is drawn at each sleep, so there
/// is nothing to show but its name. A scene is drawn at each sleep too, but
/// what it shows depends on the day, so it is drawn here as the reader would
/// draw it now. A shipped picture is the copy built into this command; one
/// the owner sent, or a Frame photo, is read from the reader.
///
/// # Errors
///
/// When the name is not one the reader offers, or the reader cannot be
/// reached.
pub fn picture_bytes(target: &Target, name: &str) -> Result<Option<Vec<u8>>, String> {
    if name == COBALT {
        return Ok(None);
    }
    if let Some(scene) = kobo_ui::SleepScene::from_name(name) {
        let files = Files::of(target);
        let mut data = kobo_ui::DeskData::preview(scene);
        if scene == kobo_ui::SleepScene::App {
            data.app = files
                .offers()?
                .into_iter()
                .find(|offer| offer.name() == name);
            if data.app.is_none() {
                return Err(format!(
                    "no app on the reader offers a wallpaper called {name}"
                ));
            }
        }
        return scene_png(scene, &data, &files.panel()?).map(Some);
    }
    if let Some(file) = name.strip_prefix(SHIPPED_PREFIX) {
        return super::SHIPPED_WALLPAPERS
            .iter()
            .find(|(shipped, _, _)| *shipped == file)
            .map(|(_, _, bytes)| Some(bytes.to_vec()))
            .ok_or_else(|| format!("Cobalt ships no picture called {name}"));
    }
    let safe = |file: &str| {
        !file.is_empty()
            && file
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !file.starts_with('.')
    };
    let files = Files::of(target);
    let found = if let Some(file) = name.strip_prefix(FRAME_PREFIX).filter(|file| safe(file)) {
        files.read(Place::Frame, file)?
    } else if name.starts_with(PREFIX) && safe(name) {
        files.read(Place::Settings, name)?
    } else {
        None
    };
    found
        .map(Some)
        .ok_or_else(|| format!("The reader has no picture called {name}"))
}

/// Now, by the clock in Greenwich.
fn greenwich() -> kobo_ui::SleepMoment {
    kobo_ui::SleepMoment {
        unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_secs()).ok())
            .unwrap_or(0),
        offset_minutes: 0,
        time_format: kobo_ui::TimeFormat::Hours24,
    }
}

/// `scene` as a PNG, drawn for `panel` as it would be if the reader fell
/// asleep now, by the clock in Greenwich: this is a picture to choose by,
/// and the hours around the turn of a month when that names the wrong one
/// do not change what it looks like.
fn scene_png(
    scene: kobo_ui::SleepScene,
    data: &kobo_ui::DeskData,
    panel: &Panel,
) -> Result<Vec<u8>, String> {
    let wrong_size = || "the reader's panel has no size".to_owned();
    let (width, height) = (
        i32::try_from(panel.width).map_err(|_| wrong_size())?,
        i32::try_from(panel.height).map_err(|_| wrong_size())?,
    );
    // The scene is set in real type, which this command otherwise never
    // draws with, so the faces are loaded here the first time one is asked
    // for.
    kobo_text::install(kobo_ui::DisplayMetrics::for_panel(
        width,
        height,
        i32::from(panel.pixels_per_inch),
        kobo_ui::TextScale::default(),
    ))
    .map_err(|error| format!("{} could not be drawn: {error}", scene.title()))?;
    let mut surface = kobo_ui::Surface::new(panel.width as usize, panel.height as usize);
    scene.draw_with(&mut surface, panel.colour, greenwich(), None, data);
    match &surface.chroma {
        Some(plane) => kobo_image::encode_png_rgb(panel.width, panel.height, plane),
        None => kobo_image::encode_png_grey(panel.width, panel.height, &surface.pixels),
    }
    .map_err(|error| format!("{} could not be saved as a picture: {error}", scene.title()))
}

/// Frame's names for its photos, from its manifest: a header line, then one
/// line a photo of tab-separated id, digest, date, album and name.
fn frame_names(manifest: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(manifest)
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let name = (*fields.get(4)?).to_owned();
            let name = name
                .rsplit_once('.')
                .map_or(name.clone(), |(stem, _)| stem.to_owned());
            Some(((*fields.first()?).to_owned(), name))
        })
        .collect()
}

fn list(arguments: &[String]) -> Result<(), String> {
    let (as_json, arguments) = super::take_json(arguments);
    let (named, target) = parse(&arguments)?;
    if !named.is_empty() {
        return Err(USAGE.to_owned());
    }
    let wallpapers = wallpapers(&target)?;
    if as_json {
        crate::console::Console::print_json("wallpaper ls", &wallpapers_json(&wallpapers));
        return Ok(());
    }
    for dynamic in [false, true] {
        println!(
            "{}",
            if dynamic {
                "Dynamic · refreshes while asleep"
            } else {
                "Static · one picture per sleep"
            }
        );
        for picture in wallpapers.pictures.iter().filter(|p| {
            kobo_ui::SleepScene::from_name(&p.name).is_some_and(kobo_ui::SleepScene::dynamic)
                == dynamic
        }) {
            let mark = if picture.name == wallpapers.chosen {
                "*"
            } else {
                " "
            };
            println!("{mark} {}\t{}", picture.name, picture.title);
        }
    }
    println!(
        "{} · logo towards the {}",
        if wallpapers.border {
            "With border"
        } else {
            "Borderless"
        },
        if wallpapers.logo_top { "top" } else { "bottom" }
    );
    Ok(())
}

/// The shelf name for a picture read from `path`: its file name, lowercase,
/// with anything a shelf name cannot hold made a dash.
fn shelf_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    let mut name = String::new();
    for character in stem.chars() {
        let kept = if character.is_ascii_alphanumeric() {
            character
        } else {
            '-'
        };
        if !(kept == '-' && (name.is_empty() || name.ends_with('-'))) {
            name.push(kept);
        }
    }
    let name: String = name.trim_end_matches('-').chars().take(MAX_NAME).collect();
    let name = name.trim_end_matches('-');
    (!name.is_empty()).then(|| format!("{PREFIX}{name}.jpg"))
}

/// A sent picture's name without the prefix and the ending.
fn short_name(shelf: &str) -> &str {
    let bare = shelf.strip_prefix(PREFIX).unwrap_or(shelf);
    bare.strip_suffix(".jpg").unwrap_or(bare)
}

/// A photo from this computer, turned the right way up and made small enough
/// for the reader to decode.
fn read_picture(path: &Path) -> Result<Vec<u8>, String> {
    let size = fs::metadata(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?
        .len();
    if size > MAX_INPUT_BYTES {
        return Err(format!("{} is too large to send", path.display()));
    }
    let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    kobo_frame_host::picture_for_reader(path, &bytes, LONGEST)
}

/// Sends the pictures at `paths`, returning the names they are kept under.
///
/// # Errors
///
/// Returns an error when a picture cannot be read or the reader cannot be
/// reached; nothing is sent unless every picture could be read.
pub fn send(target: &Target, paths: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut prepared = Vec::new();
    for path in paths {
        let name = shelf_name(path)
            .ok_or_else(|| format!("{} has no name a picture can be kept under", path.display()))?;
        prepared.push((name, read_picture(path)?));
    }
    let files = Files::of(target);
    for (name, bytes) in &prepared {
        files.write(Place::Settings, name, bytes)?;
    }
    Ok(prepared.into_iter().map(|(name, _)| name).collect())
}

fn add(arguments: &[String]) -> Result<(), String> {
    let (inputs, target) = parse(arguments)?;
    if inputs.is_empty() {
        return Err(USAGE.to_owned());
    }
    let paths: Vec<PathBuf> = inputs.iter().map(PathBuf::from).collect();
    for name in send(&target, &paths)? {
        println!("Sent {}.", short_name(&name));
    }
    println!("Choose one with kobo wallpaper choose NAME, or on the reader in Settings.");
    Ok(())
}

/// The picture `name` or `title` stands for.
fn find<'a>(wallpapers: &'a Wallpapers, word: &str) -> Result<&'a Wallpaper, String> {
    let word_lower = word.to_lowercase();
    let exact = wallpapers
        .pictures
        .iter()
        .find(|picture| picture.name == word || picture.name == format!("{PREFIX}{word}.jpg"));
    if let Some(picture) = exact {
        return Ok(picture);
    }
    let titled: Vec<&Wallpaper> = wallpapers
        .pictures
        .iter()
        .filter(|picture| picture.title.to_lowercase() == word_lower)
        .collect();
    match titled.as_slice() {
        [picture] => Ok(picture),
        [] => Err(format!(
            "no wallpaper named {word}; kobo wallpaper ls lists them"
        )),
        _ => Err(format!(
            "more than one wallpaper is called {word}; choose it by the name kobo wallpaper ls shows"
        )),
    }
}

/// Makes `word` the picture shown while asleep, preparing it here for the
/// reader's panel with the border the reader keeps.
///
/// # Errors
///
/// Returns an error when there is no such picture, it cannot be read, or the
/// reader cannot be reached.
pub fn choose(target: &Target, word: &str) -> Result<Wallpaper, String> {
    let wallpapers = wallpapers(target)?;
    let picture = find(&wallpapers, word)?.clone();
    if picture.name == "newspaper" && wallpapers.edition.is_none() {
        return Err("Choose your personal edition first with kobo wallpaper edition IN:top,business,science".into());
    }
    let files = Files::of(target);
    if is_drawn(&picture.name) {
        files.remove(Place::Settings, PREPARED)?;
    } else {
        prepare_and_keep(&files, &picture.name, wallpapers.border)?;
    }
    files.write(Place::State, CHOICE, picture.name.as_bytes())?;
    Ok(picture)
}

/// Prepares the picture Settings keeps as `name` for the panel and writes it
/// where the runtime reads it.
fn prepare_and_keep(files: &Files, name: &str, border: bool) -> Result<(), String> {
    let bytes = if let Some(file) = name.strip_prefix(SHIPPED_PREFIX) {
        super::SHIPPED_WALLPAPERS
            .iter()
            .find(|(shipped, _, _)| *shipped == file)
            .map(|(_, _, bytes)| bytes.to_vec())
    } else if let Some(photo) = name.strip_prefix(FRAME_PREFIX) {
        files.read(Place::Frame, photo)?
    } else {
        files.read(Place::Settings, name)?
    }
    .ok_or_else(|| format!("{name} is no longer on the reader"))?;
    let panel = files.panel()?;
    let mat = (40 * u32::from(panel.pixels_per_inch) + 127) / 254;
    let border = if border {
        kobo_image::sleep::Border::White(mat)
    } else {
        kobo_image::sleep::Border::None
    };
    let picture =
        kobo_image::sleep::prepare(&bytes, (panel.width, panel.height), panel.colour, border)
            .map_err(|error| format!("{name} could not be prepared: {error}"))?;
    let chosen = kobo_ui::ChosenPicture {
        width: picture.width() as usize,
        height: picture.height() as usize,
        grey: picture.grey().to_vec(),
        colour: picture.colour().map(<[u8]>::to_vec),
    };
    files.write(Place::Settings, PREPARED, &chosen.encode())
}

/// Keeps or drops the border, preparing the chosen picture again to match.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn set_border(target: &Target, border: bool) -> Result<(), String> {
    let wallpapers = wallpapers(target)?;
    let files = Files::of(target);
    files.write(Place::State, FIT, if border { b"whole" } else { b"fill" })?;
    if !is_drawn(&wallpapers.chosen) && wallpapers.border != border {
        prepare_and_keep(&files, &wallpapers.chosen, border)?;
    }
    Ok(())
}

/// Puts the logo towards the top or the bottom. The runtime reads this at
/// every sleep, so nothing is prepared again.
///
/// # Errors
///
/// Returns an error when the reader cannot be reached.
pub fn set_logo(target: &Target, top: bool) -> Result<(), String> {
    Files::of(target).write(Place::State, LOGO, if top { b"top" } else { b"bottom" })
}

/// Removes a picture this computer sent.
///
/// # Errors
///
/// Returns an error when no sent picture has that name or the reader cannot
/// be reached.
pub fn remove(target: &Target, word: &str) -> Result<(), String> {
    let shelf = format!("{PREFIX}{}.jpg", short_name(word));
    let files = Files::of(target);
    if !files
        .list(Place::Settings)?
        .iter()
        .any(|(name, _)| *name == shelf)
    {
        return Err(format!(
            "no picture named {} was sent; kobo wallpaper ls lists them",
            short_name(word)
        ));
    }
    files.remove(Place::Settings, &shelf)
}

/// The folders a wallpaper is read from or written to.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// Settings' shelf: sent pictures and the prepared one.
    Settings,
    /// Frame's shelf, read only.
    Frame,
    /// Settings' records.
    State,
    /// The runtime's own records, where update and time zone choices live.
    Runtime,
}

/// A reader's panel, as its profile gives it.
struct Panel {
    width: u32,
    height: u32,
    pixels_per_inch: u16,
    colour: bool,
}

/// The reader's files, over SSH or in the simulator's folders.
struct Files<'a> {
    target: &'a Target,
}

impl<'a> Files<'a> {
    const fn of(target: &'a Target) -> Self {
        Self { target }
    }

    fn folder(&self, place: Place) -> PathBuf {
        match (self.target, place) {
            (Target::Device(_), Place::Settings) => Path::new(COBALT_ROOT).join("data/settings"),
            (Target::Device(_), Place::Frame) => Path::new(COBALT_ROOT).join("data/frame"),
            (Target::Device(_), Place::State) => Path::new(COBALT_ROOT).join("state/settings"),
            (Target::Device(_), Place::Runtime) => Path::new(COBALT_ROOT).join("state"),
            (Target::Sim, Place::Settings) => kobo_sim::simulated_data_root("settings"),
            (Target::Sim, Place::Frame) => kobo_sim::simulated_data_root("frame"),
            (Target::Sim, Place::State) => kobo_sim::simulated_state_root("settings"),
            (Target::Sim, Place::Runtime) => kobo_sim::simulated_state_root("runtime"),
        }
    }

    fn read(&self, place: Place, name: &str) -> Result<Option<Vec<u8>>, String> {
        let path = self.folder(place).join(name);
        match self.target {
            Target::Sim => Ok(fs::read(path).ok()),
            Target::Device(host) => {
                let output = remote(
                    host,
                    &format!(
                        "if [ -f '{}' ]; then echo yes; base64 '{}'; fi\n",
                        path.display(),
                        path.display()
                    ),
                )?;
                let text = String::from_utf8_lossy(&output.stdout);
                let Some(encoded) = text.strip_prefix("yes\n") else {
                    return Ok(None);
                };
                let encoded: String = encoded.split_whitespace().collect();
                super::frame::base64_decode(&encoded)
                    .map(Some)
                    .map_err(|_| format!("{name} came back damaged from the reader"))
            }
        }
    }

    fn write(&self, place: Place, name: &str, bytes: &[u8]) -> Result<(), String> {
        let folder = self.folder(place);
        match self.target {
            Target::Sim => {
                fs::create_dir_all(&folder)
                    .map_err(|error| format!("create {}: {error}", folder.display()))?;
                fs::write(folder.join(name), bytes)
                    .map_err(|error| format!("write {name}: {error}"))
            }
            Target::Device(host) => {
                let mut script =
                    format!("set -eu\nroot='{}'\nmkdir -p \"$root\"\n", folder.display());
                let encoded = super::base64_encode(bytes);
                let _ = write!(
                    script,
                    "partial=\"$root/.{name}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_WALLPAPER'\n{encoded}\nCOBALT_WALLPAPER\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{name}\"\nsync\n"
                );
                remote(host, &script).map(|_| ())
            }
        }
    }

    fn remove(&self, place: Place, name: &str) -> Result<(), String> {
        let path = self.folder(place).join(name);
        match self.target {
            Target::Sim => match fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("remove {name}: {error}"))
                }
                _ => Ok(()),
            },
            Target::Device(host) => {
                remote(host, &format!("rm -f '{}'\nsync\n", path.display())).map(|_| ())
            }
        }
    }

    fn list(&self, place: Place) -> Result<Vec<(String, u64)>, String> {
        let folder = self.folder(place);
        let mut names: Vec<(String, u64)> = match self.target {
            Target::Sim => fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    Some((name, entry.metadata().ok()?.len()))
                })
                .collect(),
            Target::Device(host) => {
                let output = remote(
                    host,
                    &format!(
                        "cd '{}' 2>/dev/null && for f in *; do [ -f \"$f\" ] && echo \"$(wc -c < \"$f\") $f\"; done; true\n",
                        folder.display()
                    ),
                )?;
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter_map(|line| {
                        let (size, name) = line.trim().split_once(' ')?;
                        Some((name.to_owned(), size.parse().ok()?))
                    })
                    .collect()
            }
        };
        names.retain(|(name, _)| !name.starts_with('.'));
        names.sort();
        Ok(names)
    }

    /// The wallpapers applications on the reader have written, for the day it
    /// is. An application that was removed leaves its record behind with the
    /// rest of its data, so only those still there are asked for.
    fn offers(&self) -> Result<Vec<kobo_ui::OfferedWallpaper>, String> {
        let now = greenwich();
        let offer = |id: &str, record: &[u8]| {
            let label = kobo_ui::OfferedWallpaper::label_from_id(id);
            kobo_ui::OfferedWallpaper::of(id, &label, record, now)
        };
        let key = kobo_ui::AppWallpaper::KEY;
        match self.target {
            Target::Sim => {
                let state = kobo_sim::simulated_state_root("");
                Ok(kobod::desk::offering(&state)
                    .into_iter()
                    .filter_map(|id| offer(&id, &fs::read(state.join(&id).join(key)).ok()?))
                    .collect())
            }
            Target::Device(host) => {
                let output = remote(
                    host,
                    &format!(
                        "cd '{COBALT_ROOT}/state' 2>/dev/null || exit 0\nfor f in */{key}; do\n  [ -f \"$f\" ] || continue\n  id=\"${{f%%/*}}\"\n  [ -d \"../apps/$id\" ] || [ -f \"../bin/kobo-$id\" ] || continue\n  echo \"app $id\"\n  base64 \"$f\"\ndone\ntrue\n"
                    ),
                )?;
                Ok(String::from_utf8_lossy(&output.stdout)
                    .split("app ")
                    .filter_map(|entry| {
                        let (id, encoded) = entry.split_once('\n')?;
                        let name = format!("{}{id}", kobo_ui::OfferedWallpaper::PREFIX);
                        let id = kobo_ui::OfferedWallpaper::app_of(&name)?;
                        let encoded: String = encoded.split_whitespace().collect();
                        offer(id, &super::frame::base64_decode(&encoded).ok()?)
                    })
                    .collect())
            }
        }
    }

    fn panel(&self) -> Result<Panel, String> {
        let profile = match self.target {
            Target::Sim => kobo_sim::selected_profile(),
            Target::Device(host) => {
                let output = remote(host, &format!("'{KOBOD}' | sed -n 's/^profile: //p'\n"))?;
                let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                kobo_profile::SUPPORTED_PROFILES
                    .iter()
                    .copied()
                    .find(|profile| profile.id == id)
                    .ok_or_else(|| format!("the reader's model {id:?} is not one Cobalt knows"))?
            }
        };
        Ok(Panel {
            width: profile.width,
            height: profile.height,
            pixels_per_inch: profile.pixels_per_inch,
            colour: profile.colour_panel,
        })
    }
}

/// Runs a script on the reader for any of this file's commands.
///
/// Wallpaper, sleep, updates and the time zone all read and write the
/// reader's files through here, so a failure names the reader's shell and
/// not one of them: a sleeping reader asked for its update choices was
/// reported as a failed wallpaper change.
fn remote(host: &str, script: &str) -> Result<super::RemoteShellOutput, String> {
    let output = super::run_remote_shell(&format!("root@{host}"), script, TRANSFER_TIMEOUT)
        .map_err(super::unreachable_device)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!("The reader's shell on {host} exited with {}", output.status),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_binary_takes_precedence_over_an_older_install_marker() {
        let build = ReaderBuild::read(
            "kobod 0.3.73\nmarker 0.3.72\nkobod: usage: kobod [--apps installed]\n",
        );
        assert_eq!(build.version.as_deref(), Some("0.3.73"));
        assert_eq!(build.can_update_now, Some(false));
        let backport = ReaderBuild::read(
            "kobod 0.3.72\nmarker 0.3.73\nusage: kobod [--update-now] [--apps installed]\n",
        );
        assert_eq!(backport.version.as_deref(), Some("0.3.72"));
        assert_eq!(backport.can_update_now, Some(true));
    }

    #[test]
    fn a_reader_without_a_version_banner_can_still_report_its_install() {
        let build = ReaderBuild::read("kobod unknown\nmarker 0.3.69\n");
        assert_eq!(build.version.as_deref(), Some("0.3.69"));
        assert_eq!(build.can_update_now, None);
        assert_eq!(ReaderBuild::read("marker \n").version, None);
    }

    #[test]
    fn what_the_reader_found_is_read_from_its_last_line_and_said_as_what_happens_next() {
        let current = UpdateFound::read("192.168.1.23", true, "current 0.3.73\n", "").unwrap();
        assert_eq!(current, UpdateFound::Current("0.3.73".to_owned()));
        assert_eq!(
            current.sentence(),
            "Cobalt 0.3.73 is up to date on this channel."
        );
        let newer = UpdateFound::read("192.168.1.23", true, "noise\nfound 0.3.74\n\n", "").unwrap();
        assert_eq!(newer, UpdateFound::Newer("0.3.74".to_owned()));
        // Not installed yet, so it does not say it was.
        assert!(
            newer.sentence().contains("is available"),
            "{}",
            newer.sentence()
        );
        assert!(newer.sentence().contains("next time Cobalt starts"));
        assert_eq!(newer.json()["found"], "newer");
        assert_eq!(newer.json()["version"], "0.3.74");
        assert!(UpdateFound::read("192.168.1.23", true, "installed 0.3.74\n", "").is_err());
        assert!(UpdateFound::read("192.168.1.23", true, "", "").is_err());
    }

    #[test]
    fn a_reader_that_did_not_check_says_why_in_its_own_words_or_is_named_for_what_it_is() {
        let read = |stderr: &str| UpdateFound::read("192.168.1.23", false, "", stderr).unwrap_err();
        assert_eq!(
            read("kobod: Cobalt did not answer. It checks for updates only while it is open on the reader.\n"),
            "Cobalt did not answer. It checks for updates only while it is open on the reader."
        );
        let old = read("kobod: usage: kobod [--sim-socket PATH --frame PATH] [--present APP]\n");
        assert!(
            old.contains("Settings → Software update → Check for updates"),
            "{old}"
        );
        assert!(!old.contains("192.168.1.23"), "{old}");
        let none = read("sh: /mnt/onboard/.adds/cobalt/bin/kobod: not found\n");
        assert!(none.contains("no Cobalt"), "{none}");
        let silent = read("");
        assert!(silent.contains("did not say why"), "{silent}");
    }

    #[test]
    fn updates_now_takes_a_reader_and_nothing_else() {
        assert!(updates_command(&arguments(&["now", "--sim"])).is_err());
        assert!(updates_command(&arguments(&["now", "extra", "--sim"])).is_err());
    }

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn update_choices_are_read_and_written_the_way_the_runtime_keeps_them() {
        assert_eq!(Updates::read(""), Updates::default());
        let chosen = Updates::read("cobalt=off\napps=on\nchannel=beta\nnoise\n");
        assert_eq!(
            chosen,
            Updates {
                cobalt: false,
                apps: true,
                beta: true
            }
        );
        assert_eq!(chosen.render(), "cobalt=off\napps=on\nchannel=beta\n");
        assert_eq!(Updates::read(&chosen.render()), chosen);
        assert_eq!(
            chosen.json(),
            serde_json::json!({ "cobalt": false, "apps": true, "channel": "beta" })
        );
    }

    #[test]
    fn a_time_zone_is_found_by_its_name_or_its_city() {
        assert_eq!(
            find_zone("Asia/Kolkata").map(|zone| zone.id),
            Some("Asia/Kolkata")
        );
        assert_eq!(
            find_zone("kolkata").map(|zone| zone.id),
            Some("Asia/Kolkata")
        );
        assert!(find_zone("Atlantis").is_none());
    }

    #[test]
    fn a_picture_is_kept_under_its_file_name_made_safe_for_the_shelf() {
        assert_eq!(
            shelf_name(Path::new("/photos/Harbour at Dusk.JPG")).as_deref(),
            Some("picture-harbour-at-dusk.jpg")
        );
        assert_eq!(
            shelf_name(Path::new("IMG_0042.heic.png")).as_deref(),
            Some("picture-img-0042-heic.jpg")
        );
        assert_eq!(shelf_name(Path::new("...png")), None);
        let long = "a".repeat(80);
        assert_eq!(
            shelf_name(Path::new(&format!("{long}.png"))).map(|name| name.len()),
            Some(PREFIX.len() + MAX_NAME + ".jpg".len())
        );
    }

    #[test]
    fn rm_takes_the_short_name_or_the_whole_one() {
        assert_eq!(short_name("picture-harbour-at-dusk.jpg"), "harbour-at-dusk");
        assert_eq!(short_name("harbour-at-dusk"), "harbour-at-dusk");
    }

    #[test]
    fn every_verb_needs_somewhere_to_act() {
        assert!(parse(&arguments(&["one.jpg"])).is_err());
        assert_eq!(
            parse(&arguments(&["one.jpg", "two.png", "--sim"])),
            Ok((arguments(&["one.jpg", "two.png"]), Target::Sim))
        );
        assert_eq!(
            parse(&arguments(&["--device", "192.168.1.23"])),
            Ok((Vec::new(), Target::Device("192.168.1.23".to_owned())))
        );
        assert!(parse(&arguments(&["--sim", "--sim"])).is_err());
    }

    #[test]
    fn a_large_photo_is_shrunk_and_turned_into_a_jpeg_the_reader_can_decode() {
        let folder = std::env::temp_dir().join(format!("kobo-wallpaper-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("wide.png");
        let wide = kobo_image::encode_png_grey(4000, 1000, &vec![128; 4000 * 1000]).unwrap();
        fs::write(&path, wide).unwrap();
        let sent = read_picture(&path).expect("prepared");
        let picture = kobo_image::decode(&sent).expect("the reader can decode it");
        assert_eq!((picture.width(), picture.height()), (LONGEST, LONGEST / 4));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_picture_is_found_by_its_name_its_short_name_or_its_title() {
        let wallpapers = Wallpapers {
            chosen: COBALT.to_owned(),
            border: false,
            logo_top: false,
            battery_only: false,
            edition: None,
            pictures: vec![
                Wallpaper {
                    name: "cobalt.great-wave.jpg".to_owned(),
                    title: "The Great Wave".to_owned(),
                    sent: false,
                    offer: None,
                },
                Wallpaper {
                    name: "picture-harbour.jpg".to_owned(),
                    title: "harbour".to_owned(),
                    sent: true,
                    offer: None,
                },
                Wallpaper {
                    name: "frame.photo-1.png".to_owned(),
                    title: "harbour".to_owned(),
                    sent: false,
                    offer: None,
                },
            ],
        };
        assert_eq!(
            find(&wallpapers, "the great wave").unwrap().name,
            "cobalt.great-wave.jpg"
        );
        assert_eq!(
            find(&wallpapers, "harbour").unwrap().name,
            "picture-harbour.jpg"
        );
        assert_eq!(
            find(&wallpapers, "frame.photo-1.png").unwrap().title,
            "harbour"
        );
        assert!(find(&wallpapers, "nothing").is_err());
    }
}
