//! `kobo musicstand models` and `kobo musicstand score`: a recording, or a
//! MIDI file, made into pages Music Stand can show.
//!
//! Hearing notes takes a model, and drawing a score takes an engraver. Both
//! are large Python packages most owners will never want, so neither comes
//! with `kobo`: `models install` puts them in a folder of their own, once,
//! and only when asked, after saying how much it will download. `models
//! remove` takes the folder away again, model weights included.
//!
//! Two models can hear the notes. basic-pitch hears one instrument or voice
//! and is the smaller download. dettato hears a whole band, one track per
//! instrument, and needs `PyTorch`. The score is read from the notes by
//! `kobo` itself (see the notation module) and drawn by Verovio. Verovio is
//! LGPL; it runs as its own program in that folder and is never part of
//! `kobo`.
//!
//! The pages land in a folder named after the title, beside the `MusicXML`
//! and the MIDI they came from. Music Stand reads only the pages in a
//! folder, so `kobo musicstand push FOLDER` sends that folder as one score.
use super::notation::{self, Part, Played, Track};
use crate::console::Console;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The script `kobo` runs with the models' Python.
const HELPER: &str = include_str!("musicstand_score_helper.py");
/// Exact versions, so the same `kobo` always installs the same models.
/// setuptools stays below 81 because basic-pitch's resampler still imports
/// a module later releases removed.
const SOLO_PACKAGES: &[&str] = &["basic-pitch==0.4.0", "verovio==6.4.1", "setuptools<81"];
const BAND_PACKAGES: &[&str] = &["dettato==2.0.1"];
/// The page drawn, in pixels: three by four, a little larger than any
/// reader's screen, so Music Stand only ever scales it down.
const PAGE_WIDTH: u32 = 1500;
const PAGE_HEIGHT: u32 = 2000;
/// Verovio's page, in its own units, at the same shape.
///
/// Verovio's units are tenths of a millimetre. A page 11 cm wide at full
/// scale gives a staff about as tall, on a reader's screen, as on printed
/// music held at arm's length.
const ENGRAVE_WIDTH: u32 = 1100;
const ENGRAVE_HEIGHT: u32 = 1467;
const AUDIO: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "aif", "aiff", "flac", "ogg", "caf",
];

pub const MODELS_USAGE: &str = "usage: kobo musicstand models status [--json]\n\
     \x20      kobo musicstand models install [--band]\n\
     \x20      kobo musicstand models remove\n\
     \n\
     The models that hear notes in a recording, and the engraver that draws\n\
     the score, live in a folder of their own on this computer. install puts\n\
     them there: about 360 MB for one instrument or voice (basic-pitch and\n\
     Verovio), and with --band about 740 MB more for a whole band (dettato and\n\
     PyTorch), plus about 120 MB of model weights the first time a band is\n\
     heard. dettato's code and weights are Apache-2.0, but some of the data\n\
     two of its models were trained on is for non-commercial use only.\n\
     status says what is there, and remove takes all of it away.\n\
     It needs Python 3.10 or later, or uv, which fetches its own Python.\n";

pub const SCORE_USAGE: &str =
    "usage: kobo musicstand score RECORDING|MIDI [--title TITLE] [--band]\n\
     \x20                            [--part all|melody|PART] [--tempo BPM]\n\
     \x20                            [--out FOLDER] [--json]\n\
     \n\
     Hears the notes in a recording (wav, mp3, m4a, aiff, flac, ogg) or reads\n\
     them from a MIDI file, writes them as a score, and draws its pages.\n\
     --band hears every instrument of a band rather than one instrument or\n\
     voice. --part chooses what goes in the score: all of it as a piano\n\
     score (the default), the melody alone, or one instrument by the name\n\
     the output lists. --tempo sets the beats a minute instead of finding them.\n\
     The pages, the MusicXML and the MIDI go into FOLDER, by default a new\n\
     folder named after the title. Send them with kobo musicstand push FOLDER.\n\
     Recordings need kobo musicstand models install first.\n";

/// Where the models live: beside the other things `kobo` keeps for this
/// computer, under the data folder.
fn models_folder() -> Result<PathBuf, String> {
    if let Some(folder) = std::env::var_os("KOBO_MUSICSTAND_MODELS") {
        return Ok(PathBuf::from(folder));
    }
    let home = kobo_abi::home_directory().ok_or("HOME is not set")?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| Path::new(&home).join(".local/share"), PathBuf::from);
    Ok(data.join("kobo").join("musicstand-models"))
}

/// What is installed, as the marker files `install` writes once a step has
/// finished say. A half-finished install has no marker, so it is not
/// mistaken for a working one.
struct Models {
    folder: PathBuf,
    python: PathBuf,
    solo: bool,
    band: bool,
}

fn models() -> Result<Models, String> {
    let folder = models_folder()?;
    let python = if cfg!(windows) {
        folder.join("env").join("Scripts").join("python.exe")
    } else {
        folder.join("env").join("bin").join("python")
    };
    let here = python.exists();
    Ok(Models {
        solo: here && folder.join("ready-solo").exists(),
        band: here && folder.join("ready-band").exists(),
        folder,
        python,
    })
}

/// `kobo musicstand models ...`
///
/// # Errors
///
/// When a step of an install fails, or the folder cannot be removed.
pub fn models_command(arguments: &[String]) -> Result<(), String> {
    let (json, rest) = super::super::take_json(arguments);
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    match rest.as_slice() {
        ["status"] => {
            let models = models()?;
            if json {
                Console::print_json(
                    "musicstand models",
                    &json!({
                        "solo": models.solo,
                        "band": models.band,
                        "folder": models.folder.display().to_string(),
                    }),
                );
            } else if models.band {
                println!(
                    "Music Stand can hear one instrument or a whole band. The models are in {}.",
                    models.folder.display()
                );
            } else if models.solo {
                println!("Music Stand can hear one instrument or voice. For a whole band, run kobo musicstand models install --band.");
            } else {
                println!("Music Stand's models are not installed. Run kobo musicstand models install to make scores from recordings.");
            }
            Ok(())
        }
        ["install"] => install(false),
        ["install", "--band"] => install(true),
        ["remove"] => {
            let models = models()?;
            match fs::remove_dir_all(&models.folder) {
                Ok(()) => println!(
                    "Removed Music Stand's models from {}.",
                    models.folder.display()
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    println!("Music Stand's models are not installed.");
                }
                Err(error) => {
                    return Err(format!(
                        "could not remove {}: {error}",
                        models.folder.display()
                    ))
                }
            }
            Ok(())
        }
        _ => Err(MODELS_USAGE.to_owned()),
    }
}

fn found(program: &str, arguments: &[&str]) -> bool {
    Command::new(program)
        .args(arguments)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A Python new enough for both models: dettato needs 3.10.
fn system_python() -> Option<String> {
    let new_enough = [
        "-c",
        "import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)",
    ];
    [
        "python3.12",
        "python3.11",
        "python3.10",
        "python3",
        "python",
    ]
    .into_iter()
    .find(|name| found(name, &new_enough))
    .map(str::to_owned)
}

fn run(program: &Path, arguments: &[&str], what: &str) -> Result<(), String> {
    let status = Command::new(program)
        .args(arguments)
        .status()
        .map_err(|error| format!("could not start {}: {error}", program.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} did not finish"))
    }
}

fn install(band: bool) -> Result<(), String> {
    let models = models()?;
    if models.solo && (models.band || !band) {
        println!(
            "Music Stand's models are already installed in {}.",
            models.folder.display()
        );
        return Ok(());
    }
    let uv = found("uv", &["--version"]);
    let python = if uv { None } else { system_python() };
    if !uv && python.is_none() {
        return Err("Music Stand's models need Python 3.10 or later. Install it (brew install python on a Mac), or install uv, then run this again.".to_owned());
    }
    println!(
        "Installing Music Stand's models in {}. This downloads about {} and takes a few minutes.",
        models.folder.display(),
        match (models.solo, band) {
            (false, false) => "360 MB",
            (false, true) => "1.1 GB",
            (true, _) => "740 MB",
        }
    );
    fs::create_dir_all(&models.folder)
        .map_err(|error| format!("could not make {}: {error}", models.folder.display()))?;
    let env = models.folder.join("env");
    let env_text = env.display().to_string();
    if !models.python.exists() {
        if uv {
            run(
                Path::new("uv"),
                &["venv", "--quiet", "--python", "3.11", &env_text],
                "Making the models' Python",
            )?;
        } else if let Some(python) = &python {
            run(
                Path::new(python),
                &["-m", "venv", &env_text],
                "Making the models' Python",
            )?;
        }
    }
    let python_text = models.python.display().to_string();
    let mut packages: Vec<&str> = Vec::new();
    if !models.solo {
        packages.extend(SOLO_PACKAGES);
    }
    if band {
        packages.extend(BAND_PACKAGES);
    }
    if uv {
        let mut arguments = vec!["pip", "install", "--python", &python_text];
        arguments.extend(&packages);
        run(Path::new("uv"), &arguments, "Installing the models")?;
    } else {
        let mut arguments = vec!["-m", "pip", "install", "--disable-pip-version-check"];
        arguments.extend(&packages);
        run(&models.python, &arguments, "Installing the models")?;
    }
    let write = |name: &str| {
        fs::write(
            models.folder.join(name),
            format!("{}\n", packages.join("\n")),
        )
        .map_err(|error| format!("could not record the install: {error}"))
    };
    write("ready-solo")?;
    if band {
        write("ready-band")?;
    }
    println!(
        "Music Stand can now hear {}.",
        if band {
            "one instrument or a whole band"
        } else {
            "one instrument or voice"
        }
    );
    Ok(())
}

/// What `score` was asked for.
#[derive(Debug, PartialEq)]
struct Request {
    input: PathBuf,
    title: String,
    band: bool,
    part: Part,
    tempo: Option<f64>,
    out: Option<PathBuf>,
}

fn parse(arguments: &[String]) -> Result<Request, String> {
    let mut input = None;
    let mut title = None;
    let mut band = false;
    let mut part = Part::All;
    let mut tempo = None;
    let mut out = None;
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        let mut value = || {
            index += 1;
            arguments
                .get(index)
                .cloned()
                .ok_or_else(|| format!("{argument} needs a value\n{SCORE_USAGE}"))
        };
        match argument {
            "--title" => title = Some(value()?),
            "--band" => band = true,
            "--part" => part = Part::parse(&value()?),
            "--tempo" => {
                let bpm: f64 = value()?
                    .parse()
                    .map_err(|_| "--tempo is beats a minute, such as 96".to_owned())?;
                if !(30.0..=300.0).contains(&bpm) {
                    return Err("--tempo is between 30 and 300 beats a minute".to_owned());
                }
                tempo = Some(bpm);
            }
            "--out" => out = Some(PathBuf::from(value()?)),
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{SCORE_USAGE}"))
            }
            _ if input.is_none() => input = Some(PathBuf::from(argument)),
            _ => return Err(format!("one recording at a time\n{SCORE_USAGE}")),
        }
        index += 1;
    }
    let input = input.ok_or_else(|| SCORE_USAGE.to_owned())?;
    let title = title
        .or_else(|| {
            input
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .map(|title| clean_title(&title))
        .filter(|title| !title.is_empty())
        .ok_or("give the score a --title")?;
    Ok(Request {
        input,
        title,
        band,
        part,
        tempo,
        out,
    })
}

/// A title that is also a folder name: one line, no slashes or colons, and
/// not hidden.
fn clean_title(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' => '-',
            character if character.is_control() => ' ',
            character => character,
        })
        .collect();
    cleaned
        .trim()
        .trim_start_matches('.')
        .chars()
        .take(80)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// A folder of its own for one run's working files, removed when done.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let folder =
            std::env::temp_dir().join(format!("kobo-score-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&folder)
            .map_err(|error| format!("could not make a working folder: {error}"))?;
        Ok(Self(folder))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn helper(models: &Models, scratch: &Path, arguments: &[&str]) -> Result<Value, String> {
    let script = scratch.join("helper.py");
    fs::write(&script, HELPER).map_err(|error| format!("could not write the helper: {error}"))?;
    let answer = scratch.join("answer.json");
    let _ = fs::remove_file(&answer);
    let output = Command::new(&models.python)
        .arg("-I")
        .arg(&script)
        .args(arguments)
        .arg(&answer)
        .env("HF_HOME", models.folder.join("weights"))
        .env("TF_CPP_MIN_LOG_LEVEL", "3")
        .output()
        .map_err(|error| format!("could not start the models' Python: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("it stopped");
        return Err(format!(
            "{}: {last}",
            arguments
                .first()
                .map_or("the helper", |verb| if *verb == "engrave" {
                    "drawing the score"
                } else {
                    "hearing the notes"
                })
        ));
    }
    let text = fs::read_to_string(&answer).map_err(|_| "the models gave no answer".to_owned())?;
    serde_json::from_str(&text).map_err(|_| "the models' answer could not be read".to_owned())
}

/// The tracks the helper heard, out of its JSON answer.
fn tracks_from(answer: &Value) -> Vec<Track> {
    answer
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|track| Track {
            name: track
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Music")
                .to_owned(),
            drum: track.get("drum").and_then(Value::as_bool).unwrap_or(false),
            notes: track
                .get("notes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|note| {
                    let note = note.as_array()?;
                    let number = |index: usize| note.get(index).and_then(Value::as_f64);
                    Some(Played {
                        start: number(0)?,
                        end: number(1)?,
                        pitch: u8::try_from(note.get(2)?.as_u64()?)
                            .ok()
                            .filter(|pitch| *pitch < 128)?,
                        velocity: u8::try_from(note.get(3)?.as_u64()?).unwrap_or(80).min(127),
                    })
                })
                .collect(),
        })
        .collect()
}

/// The fonts the score's words are drawn in: Cobalt's own, so a page
/// looks the same from every computer.
fn fonts() -> Arc<resvg::usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = resvg::usvg::fontdb::Database::new();
            fonts.load_font_data(kobo_text::TEXT_FONT.to_vec());
            fonts.load_font_data(kobo_text::DISPLAY_FONT.to_vec());
            fonts.set_serif_family("Atkinson Hyperlegible");
            fonts.set_sans_serif_family("Atkinson Hyperlegible");
            Arc::new(fonts)
        })
        .clone()
}

/// Writes each centred line of words, such as the title, as one plain
/// `text` element.
///
/// The engraver nests the words of a title in several spans and puts its
/// place and centring on the outer one, which a browser follows and the
/// SVG renderer here does not: the title came out centred on the page's
/// left edge, half of it lost. The same words at the same place and size
/// in one element are drawn the same everywhere.
fn centre_text(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find("<text") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let end = from
            .find("</text>")
            .map_or(from.len(), |end| end + "</text>".len());
        let (element, after) = from.split_at(end);
        let opening = &element[..element.find('>').unwrap_or(0)];
        let centred = element.contains("text-anchor=\"middle\"") && !opening.contains(" x=");
        match (centred, attribute(element, "x"), attribute(element, "y")) {
            (true, Some(x), Some(y)) => {
                let size = element
                    .rmatch_indices(" font-size=\"")
                    .find_map(|(index, _)| attribute(&element[index..], "font-size"))
                    .unwrap_or("16px");
                let _ = write!(
                    out,
                    "<text x=\"{x}\" y=\"{y}\" text-anchor=\"middle\" font-size=\"{size}\">{}</text>",
                    words(element)
                );
            }
            _ => out.push_str(element),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The words in a piece of markup, without its tags or the hover titles
/// the engraver labels parts with.
fn words(markup: &str) -> String {
    let mut text = String::new();
    let mut rest = markup;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        let tag_end = rest[open..]
            .find('>')
            .map_or(rest.len(), |end| open + end + 1);
        let tag = &rest[open..tag_end];
        rest = &rest[tag_end..];
        if tag.starts_with("<title") {
            rest = rest
                .find("</title>")
                .map_or("", |end| &rest[end + "</title>".len()..]);
        }
    }
    text.push_str(rest);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first value given to `name` in a piece of markup.
fn attribute<'a>(markup: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let from = markup.find(&key)? + key.len();
    markup[from..].split('"').next()
}

/// Draws one engraved page as a grey PNG on white, filling the page.
fn draw_page(svg: &str) -> Result<Vec<u8>, String> {
    let svg = centre_text(svg);
    let options = resvg::usvg::Options {
        resources_dir: None,
        font_family: "Atkinson Hyperlegible".to_owned(),
        fontdb: fonts(),
        ..resvg::usvg::Options::default()
    };
    let tree = resvg::usvg::Tree::from_str(&svg, &options)
        .map_err(|error| format!("a page could not be drawn: {error}"))?;
    let size = tree.size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(PAGE_WIDTH, PAGE_HEIGHT)
        .ok_or("a page could not be drawn")?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    #[allow(clippy::cast_precision_loss)]
    let scale = (PAGE_WIDTH as f32 / size.width()).min(PAGE_HEIGHT as f32 / size.height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let grey: Vec<u8> = pixmap
        .pixels()
        .iter()
        .map(|pixel| {
            let luma = (77 * u32::from(pixel.red())
                + 150 * u32::from(pixel.green())
                + 29 * u32::from(pixel.blue())
                + 128)
                / 256;
            u8::try_from(luma).unwrap_or(255)
        })
        .collect();
    kobo_image::encode_png_grey(PAGE_WIDTH, PAGE_HEIGHT, &grey)
        .map_err(|_| "a page could not be saved".to_owned())
}

/// `kobo musicstand score ...`
///
/// # Errors
///
/// When the input cannot be read, nothing is heard, the models are missing,
/// or the pages cannot be written.
pub fn score_command(arguments: &[String]) -> Result<(), String> {
    let (json, rest) = super::super::take_json(arguments);
    let request = parse(&rest)?;
    if !request.input.is_file() {
        return Err(format!("{} does not exist", request.input.display()));
    }
    let kind = extension(&request.input);
    let midi = matches!(kind.as_str(), "mid" | "midi");
    if !midi && !AUDIO.contains(&kind.as_str()) {
        return Err(format!(
            "{} is not a recording or a MIDI file this can read",
            request.input.display()
        ));
    }
    if midi && request.band {
        return Err("--band is for recordings; a MIDI file already has its instruments".to_owned());
    }
    let models = models()?;
    if !models.solo {
        return Err("Music Stand's models are not installed. Run kobo musicstand models install (about 360 MB), then try again.".to_owned());
    }
    if request.band && !models.band {
        return Err("Hearing a whole band needs the band model. Run kobo musicstand models install --band (about 740 MB more), then try again.".to_owned());
    }
    let out = request
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from(&request.title));
    if fs::read_dir(&out).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(format!(
            "{} already has files in it; choose another --out or --title",
            out.display()
        ));
    }
    fs::create_dir_all(&out)
        .map_err(|error| format!("could not make {}: {error}", out.display()))?;
    let scratch = Scratch::new()?;
    let midi_path = out.join(format!("{}.mid", request.title));
    let tracks = hear(&request, &models, &scratch, &midi_path, midi, json)?;
    let notes = notation::choose(&tracks, &request.part)?;
    let written = notation::score(&request.title, &notes, request.tempo);
    let musicxml_path = out.join(format!("{}.musicxml", request.title));
    fs::write(&musicxml_path, &written.musicxml)
        .map_err(|error| format!("could not write {}: {error}", musicxml_path.display()))?;
    if !json {
        println!("Drawing the pages…");
    }
    let pages = engrave(&models, &scratch, &musicxml_path, &out)?;
    let reading = &written.reading;
    let parts: Vec<&str> = tracks
        .iter()
        .filter(|track| !track.drum)
        .map(|track| track.name.as_str())
        .collect();
    if json {
        Console::print_json(
            "musicstand score",
            &json!({
                "title": request.title,
                "folder": out.display().to_string(),
                "pages": pages.iter().map(|page| page.display().to_string()).collect::<Vec<_>>(),
                "musicxml": musicxml_path.display().to_string(),
                "midi": midi_path.exists().then(|| midi_path.display().to_string()),
                "bpm": reading.bpm,
                "beats_per_bar": reading.beats_per_bar,
                "key": reading.key.name(),
                "bars": reading.bars,
                "notes": reading.notes,
                "parts": parts,
            }),
        );
        return Ok(());
    }
    println!(
        "Wrote {} of {} to {}: {}, {} beats to the bar, {} beats a minute, {} bars.",
        if pages.len() == 1 {
            "1 page".to_owned()
        } else {
            format!("{} pages", pages.len())
        },
        request.title,
        out.display(),
        reading.key.name(),
        reading.beats_per_bar,
        reading.bpm,
        reading.bars,
    );
    if parts.len() > 1 {
        println!("Parts heard: {}. Choose one with --part.", parts.join(", "));
    }
    println!("Send it with: kobo musicstand push {}", out.display());
    Ok(())
}

/// The notes in the input: read from a MIDI file, or heard in a recording
/// by the model asked for. The MIDI either way is kept beside the score.
fn hear(
    request: &Request,
    models: &Models,
    scratch: &Scratch,
    midi_path: &Path,
    midi: bool,
    json: bool,
) -> Result<Vec<Track>, String> {
    if midi {
        let bytes = fs::read(&request.input)
            .map_err(|error| format!("could not read {}: {error}", request.input.display()))?;
        fs::write(midi_path, &bytes)
            .map_err(|error| format!("could not write {}: {error}", midi_path.display()))?;
        notation::read_midi(&bytes)
    } else {
        if !json {
            println!("Listening for the notes in {}…", request.input.display());
        }
        let input = fs::canonicalize(&request.input)
            .map_err(|error| format!("could not read {}: {error}", request.input.display()))?;
        let answer = helper(
            models,
            &scratch.0,
            &[
                "transcribe",
                if request.band { "band" } else { "solo" },
                &input.display().to_string(),
                &scratch.0.display().to_string(),
            ],
        )?;
        let _ = fs::copy(scratch.0.join("heard.mid"), midi_path);
        Ok(tracks_from(&answer))
    }
}

/// Draws the score's pages into `out`, in page order.
fn engrave(
    models: &Models,
    scratch: &Scratch,
    musicxml_path: &Path,
    out: &Path,
) -> Result<Vec<PathBuf>, String> {
    let answer = helper(
        models,
        &scratch.0,
        &[
            "engrave",
            &fs::canonicalize(musicxml_path)
                .map_err(|error| error.to_string())?
                .display()
                .to_string(),
            &scratch.0.display().to_string(),
            &ENGRAVE_WIDTH.to_string(),
            &ENGRAVE_HEIGHT.to_string(),
        ],
    )?;
    let count = answer.get("pages").and_then(Value::as_u64).unwrap_or(0);
    let mut pages = Vec::new();
    for page in 1..=count {
        let svg = fs::read_to_string(scratch.0.join(format!("page-{page:02}.svg")))
            .map_err(|_| "a page went missing".to_owned())?;
        let path = out.join(format!("page-{page:02}.png"));
        fs::write(&path, draw_page(&svg)?)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        pages.push(path);
    }
    if pages.is_empty() {
        return Err("the engraver drew no pages".to_owned());
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_score_is_named_after_its_recording_unless_given_a_title() {
        let request = parse(&arguments(&["~/Music/Prelude in C.m4a"])).expect("parses");
        assert_eq!(request.title, "Prelude in C");
        let titled = parse(&arguments(&[
            "take.wav",
            "--title",
            "Air: second take",
            "--band",
            "--part",
            "melody",
            "--tempo",
            "88",
        ]))
        .expect("parses");
        assert_eq!(titled.title, "Air- second take");
        assert!(titled.band);
        assert_eq!(titled.part, Part::Melody);
        assert_eq!(titled.tempo, Some(88.0));
    }

    #[test]
    fn a_tempo_nobody_plays_and_an_unknown_option_are_refused() {
        assert!(parse(&arguments(&["take.wav", "--tempo", "900"])).is_err());
        assert!(parse(&arguments(&["take.wav", "--loud"])).is_err());
        assert!(parse(&arguments(&["a.wav", "b.wav"])).is_err());
    }

    #[test]
    fn a_title_becomes_a_folder_name_that_is_neither_hidden_nor_a_path() {
        assert_eq!(clean_title("../../etc"), "-..-etc");
        assert_eq!(clean_title(".hidden"), "hidden");
        assert_eq!(clean_title("  Gymnopédie No. 1  "), "Gymnopédie No. 1");
    }

    #[test]
    fn the_models_answer_is_read_as_tracks_and_bad_notes_are_dropped() {
        let answer = json!({"tracks": [
            {"name": "Piano", "drum": false, "notes": [[0.0, 0.5, 60, 90], [0.5, 1.0, 300, 90], ["x"]]},
            {"name": "Drums", "drum": true, "notes": [[0.0, 0.1, 36, 100]]}
        ]});
        let tracks = tracks_from(&answer);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].notes.len(), 1);
        assert!(tracks[1].drum);
    }

    #[test]
    fn a_centred_title_is_written_flat_at_its_place_and_size() {
        let svg = "<text font-size=\"0px\"><tspan x=\"10000\" y=\"417\" text-anchor=\"middle\"><title class=\"labelAttr\">title</title><tspan><tspan font-size=\"607px\">Air &amp; Variations</tspan></tspan></tspan></text><text x=\"5\" y=\"6\">left</text>";
        let centred = centre_text(svg);
        assert_eq!(
            centred,
            "<text x=\"10000\" y=\"417\" text-anchor=\"middle\" font-size=\"607px\">Air &amp; Variations</text><text x=\"5\" y=\"6\">left</text>"
        );
    }

    #[test]
    fn a_page_is_drawn_grey_on_white_at_the_size_music_stand_scales_down_from() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 2100 2800\"><rect x=\"100\" y=\"100\" width=\"200\" height=\"50\" fill=\"black\"/></svg>";
        let png = draw_page(svg).expect("drawn");
        let picture = kobo_image::decode(&png).expect("decodes");
        assert_eq!(
            (picture.width(), picture.height()),
            (PAGE_WIDTH, PAGE_HEIGHT)
        );
    }
}
