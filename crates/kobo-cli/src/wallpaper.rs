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
     \x20 border on|off   Keep all of the picture inside a white border, or\n\
     \x20                 fill the screen and crop what overhangs.\n\
     \x20 logo top|bottom Where the Cobalt logo sits on the picture.\n\
     \x20 rm NAME         Remove a picture you sent.\n",
    crate::targets::saved_reader_note!(),
);

/// Where a command acts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Device(String),
    Sim,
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
        "add" => add(rest),
        "choose" => one(rest, |target, name| {
            let chosen = choose(target, name)?;
            println!("The reader shows {} while it sleeps.", chosen.title);
            Ok(())
        }),
        "border" => one(rest, |target, word| {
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
        "logo" => one(rest, |target, word| {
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
        "rm" => one(rest, |target, name| {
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

pub fn sleep_command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(SLEEP_USAGE);
    }
    let Some((verb, rest)) = arguments.split_first() else {
        return super::print_command_help(SLEEP_USAGE);
    };
    match verb.as_str() {
        "status" => {
            let (named, target) = parse(rest)?;
            if !named.is_empty() {
                return Err(SLEEP_USAGE.to_owned());
            }
            let sleep = sleep_settings(&target)?;
            let wallpapers = wallpapers(&target)?;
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
        "stay" => one(rest, |target, word| {
            let stay = match word {
                "on" => true,
                "off" => false,
                _ => return Err(SLEEP_USAGE.to_owned()),
            };
            set_stay(target, stay)?;
            println!(
                "{}",
                if stay {
                    "The reader stays in Cobalt when asleep and wakes on the same screen."
                } else {
                    "The reader goes back to the Kobo reader to sleep."
                }
            );
            Ok(())
        }),
        "after" => one(rest, |target, word| {
            let minutes = word
                .parse::<u16>()
                .ok()
                .filter(|minutes| SLEEP_AFTER_CHOICES.contains(minutes))
                .ok_or_else(|| SLEEP_USAGE.to_owned())?;
            set_sleep_after(target, minutes)?;
            println!("An untouched reader sleeps after {minutes} min.");
            Ok(())
        }),
        _ => Err(SLEEP_USAGE.to_owned()),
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
            flag if flag.starts_with('-') => return Err(USAGE.to_owned()),
            word => {
                named.push(word.to_owned());
                index += 1;
            }
        }
    }
    Ok((named, target.ok_or_else(|| USAGE.to_owned())?))
}

/// A verb that takes exactly one word.
fn one(
    arguments: &[String],
    run: impl FnOnce(&Target, &str) -> Result<(), String>,
) -> Result<(), String> {
    let (named, target) = parse(arguments)?;
    let [word] = named.as_slice() else {
        return Err(USAGE.to_owned());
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
}

/// What the reader shows while asleep, and everything it could.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wallpapers {
    pub chosen: String,
    pub border: bool,
    pub logo_top: bool,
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
    }];
    pictures.extend(
        super::SHIPPED_WALLPAPERS
            .iter()
            .map(|(file, title, _)| Wallpaper {
                name: format!("{SHIPPED_PREFIX}{file}"),
                title: (*title).to_owned(),
                sent: false,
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
        pictures,
    })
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
    let (named, target) = parse(arguments)?;
    if !named.is_empty() {
        return Err(USAGE.to_owned());
    }
    let wallpapers = wallpapers(&target)?;
    for picture in &wallpapers.pictures {
        let mark = if picture.name == wallpapers.chosen {
            "*"
        } else {
            " "
        };
        println!("{mark} {}\t{}", picture.name, picture.title);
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
    let files = Files::of(target);
    if picture.name == COBALT {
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
    if wallpapers.chosen != COBALT && wallpapers.border != border {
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
            (Target::Sim, Place::Settings) => kobo_sim::simulated_data_root("settings"),
            (Target::Sim, Place::Frame) => kobo_sim::simulated_data_root("frame"),
            (Target::Sim, Place::State) => kobo_sim::simulated_state_root("settings"),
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

fn remote(host: &str, script: &str) -> Result<super::RemoteShellOutput, String> {
    let output = super::run_remote_shell(&format!("root@{host}"), script, TRANSFER_TIMEOUT)
        .map_err(super::unreachable_device)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!(
                    "The wallpaper change on {host} exited with {}",
                    output.status
                ),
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

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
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
            pictures: vec![
                Wallpaper {
                    name: "cobalt.great-wave.jpg".to_owned(),
                    title: "The Great Wave".to_owned(),
                    sent: false,
                },
                Wallpaper {
                    name: "picture-harbour.jpg".to_owned(),
                    title: "harbour".to_owned(),
                    sent: true,
                },
                Wallpaper {
                    name: "frame.photo-1.png".to_owned(),
                    title: "harbour".to_owned(),
                    sent: false,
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
