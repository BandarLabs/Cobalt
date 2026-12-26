//! Reads every play of the library with the app's own rules, checks what came
//! out, and writes `src/library.txt`.
//!
//! ```text
//! cargo run -p kobo-plays --example check -- FOLDER [raw | text OUT | write [OUT]]
//! ```
//!
//! FOLDER holds the files `make/fetch.sh` brought over. `make/plays.tsv` says
//! which plays are wanted, `make/same.tsv` which names of one play are one
//! person, and `make/persons.tsv` who each person is. `raw` leaves the second
//! table out, for whoever is filling it in, and `text` writes each play into
//! the folder OUT as the app will hold it. `write` makes the library.

#[allow(dead_code)]
#[path = "../src/edition/mod.rs"]
mod edition;
#[allow(dead_code)]
#[path = "../src/finds.rs"]
mod finds;
#[allow(dead_code)]
#[path = "../src/script.rs"]
mod script;

use script::{Kind, Script};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;

/// The most text without a mark of its own, in hundredths of the play. It is
/// mostly long speeches in several paragraphs, which come to a tenth of a
/// play by Shaw. The four plays that have more than that were read by eye.
const MOST_LOOSE: usize = 15;
/// The most speeches by names that are heard once and that nobody can place
/// as a person, in hundredths. More than that and they are not people.
const MOST_ONCE: usize = 2;
/// The most of a play that may be directions. Shaw comes to half.
const MOST_DIRECTIONS: usize = 60;
/// How many of a play's scenes for two and long speeches are listed.
const MOST_PAIRS: usize = 12;
const MOST_LONG: usize = 10;

/// The six plays that come with the app, which `make/build.py` made.
const WITH_THE_APP: [(&str, u32, &str); 6] = [
    ("hamlet", 1524, "T"),
    ("dream", 1514, "C"),
    ("earnest", 844, "C"),
    ("windermere", 790, "C"),
    ("ghosts", 8121, "D"),
    ("hedda", 4093, "D"),
];

#[derive(Default)]
struct Wanted {
    id: String,
    file: u32,
    title: String,
    author: String,
    translator: String,
    kind: String,
    acts: usize,
    from: String,
    to: String,
}

fn rows(name: &str) -> Vec<Vec<String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("make")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

fn wanted() -> Vec<Wanted> {
    rows("plays.tsv")
        .into_iter()
        .map(|row| {
            let field = |at: usize| row.get(at).cloned().unwrap_or_default();
            Wanted {
                id: field(0),
                file: field(1).parse().expect("a file number"),
                title: field(2),
                author: field(3),
                translator: field(4),
                kind: field(5),
                acts: field(6).parse().expect("a number of acts"),
                from: field(7),
                to: field(8),
            }
        })
        .collect()
}

/// The acts and the scenes of a play that has been read.
fn headings(script: &Script) -> (usize, usize) {
    let of = |kind: Kind| {
        script
            .pieces
            .iter()
            .filter(|piece| {
                let words = script.words(piece);
                piece.kind == kind && !words.ends_with("logue") && words != "Induction"
            })
            .count()
    };
    (of(Kind::Act), of(Kind::Scene))
}

/// Paragraphs inside somebody's speech, or among the directions, that open
/// with the name of somebody else in the play as a new speech would.
fn swallowed(script: &Script) -> usize {
    let names: BTreeSet<String> = script
        .parts
        .iter()
        .filter(|part| part.speeches > 1)
        .map(|part| part.name.to_uppercase())
        .collect();
    script
        .pieces
        .iter()
        .filter(|piece| matches!(piece.kind, Kind::Speech | Kind::Direction))
        // The first words after a name may well be another: "Burgess: no."
        .flat_map(|piece| script.words(piece).lines().skip(usize::from(piece.opens)))
        .filter(|line| {
            let line = line.trim_start_matches('_');
            let end = line.find(['.', ':', '[', '(']).unwrap_or(0);
            let name = line[..end].trim().trim_matches('_').to_uppercase();
            // "MR. Y. starts violently" is what he does and not what he says.
            let says = line[end..].trim_start_matches(['.', ':', ' ', '_']);
            end > 1
                && names.contains(&name)
                && !says.starts_with(|c: char| c.is_lowercase() || c == ',')
                && says.split_whitespace().count() > 4
        })
        .count()
}

/// Speeches that are nothing but a stage direction.
fn not_said(script: &Script) -> usize {
    script
        .pieces
        .iter()
        .filter(|piece| piece.kind == Kind::Speech && piece.opens)
        .filter(|piece| {
            let words = script.words(piece).trim_start_matches(['_', '[']);
            words.len() < 60
                && words.trim_end().ends_with(['.', ']', '_'])
                && !words.contains(" my ")
                && ["Enter ", "Exit ", "Exit.", "Exeunt", "Re-enter ", "CURTAIN"]
                    .iter()
                    .any(|word| words.starts_with(word))
        })
        .count()
}

/// Why a play is left out, if it is.
fn faults(play: &Wanted, script: &Script, loose: usize, known: &BTreeSet<&str>) -> Vec<String> {
    let mut faults = Vec::new();
    let (acts, _) = headings(script);
    if acts != play.acts && !(play.acts == 1 && acts == 0) {
        faults.push(format!("{acts} acts and not {}", play.acts));
    }
    let speeches: usize = script.parts.iter().map(|part| part.speeches).sum();
    if speeches < 20 || script.parts.iter().filter(|part| part.speeches > 2).count() < 2 {
        faults.push(format!("{speeches} speeches"));
    }
    let share = loose * 100 / script.size() as usize;
    if share > MOST_LOOSE {
        faults.push(format!("{share}% loose"));
    }
    let once = script
        .parts
        .iter()
        .filter(|part| part.speeches == 1 && !known.contains(part.name.as_str()))
        .count();
    if once * 100 > speeches * MOST_ONCE {
        faults.push(format!("{once} names heard once"));
    }
    let directions: usize = script
        .pieces
        .iter()
        .filter(|piece| piece.kind == Kind::Direction)
        .map(|piece| script.words(piece).len())
        .sum();
    if directions * 100 / script.size() as usize > MOST_DIRECTIONS {
        faults.push("mostly directions".to_owned());
    }
    let inside = swallowed(script);
    // One or two may be a line of verse that happens to open with a name.
    if inside > 2 && inside * 200 > speeches {
        faults.push(format!("{inside} speeches inside others"));
    }
    let not_said = not_said(script);
    if not_said * 200 > speeches {
        faults.push(format!("{not_said} speeches that are directions"));
    }
    faults
}

fn one_line(words: &str) -> String {
    words.replace(['\t', '\n'], " ")
}

/// The words of a part, and how many of them are its longest speeches.
fn words_by_part(script: &Script) -> Vec<u32> {
    let mut words = vec![0; script.parts.len()];
    for piece in &script.pieces {
        if piece.kind != Kind::Speech {
            continue;
        }
        if let Some(voice) = script.voice_of(piece) {
            let count = finds::spoken(script.words(piece));
            for part in &voice.parts {
                words[usize::from(*part)] += count;
            }
        }
    }
    words
}

fn place(script: &Script, at: u32) -> String {
    script
        .scenes
        .get(script.scene_at(script.piece_at(at)))
        .filter(|_| script.scenes.len() > 1)
        .map_or_else(String::new, |scene| scene.label.clone())
}

/// The lines of `library.txt` for one play.
fn listing(
    play: &Wanted,
    script: &Script,
    bytes: (usize, usize),
    same: &[(&str, &str)],
    sexes: &HashMap<String, String>,
) -> String {
    let mut out = String::new();
    let said: u32 = script
        .pieces
        .iter()
        .filter(|piece| piece.kind == Kind::Speech)
        .map(|piece| finds::spoken(script.words(piece)))
        .sum();
    let (mut verse, mut lines) = (0, 0);
    for piece in &script.pieces {
        if piece.kind == Kind::Speech {
            let words = script.words(piece);
            lines += 1;
            verse += usize::from(words.contains('\n'));
        }
    }
    let _ = writeln!(
        out,
        "play\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{said}\t{}\t{}\t{}",
        play.id,
        play.file,
        play.title,
        play.author,
        play.translator,
        play.kind,
        if verse * 100 >= lines * 30 {
            "verse"
        } else {
            "prose"
        },
        play.acts,
        script.size(),
        play.from,
        play.to,
    );
    let _ = writeln!(out, "bytes\t{}\t{}", bytes.0, bytes.1);
    for (from, to) in same {
        let _ = writeln!(out, "same\t{from}\t{to}");
    }
    let cast = script.cast();
    let words = words_by_part(script);
    for part in &cast {
        let index = usize::from(*part);
        let who = &script.parts[index];
        let _ = writeln!(
            out,
            "who\t{}\t{}\t{}\t{}\t{}",
            who.name,
            who.speeches,
            words[index],
            sexes
                .get(&who.name)
                .filter(|sex| *sex != "?")
                .map_or("a", String::as_str),
            who.about
        );
    }
    let listed = |part: u16| cast.iter().position(|one| *one == part).unwrap_or(0);
    let mut pairs = finds::pairs(script);
    pairs.sort_by_key(|pair| std::cmp::Reverse(pair.words));
    pairs.truncate(MOST_PAIRS);
    pairs.sort_by_key(|pair| pair.start);
    for pair in pairs {
        let _ = writeln!(
            out,
            "pair\t{}\t{}\t{}\t{}\t{}\t{}",
            pair.start,
            pair.end,
            listed(pair.parts[0]),
            listed(pair.parts[1]),
            pair.words,
            place(script, pair.start)
        );
    }
    // No more than three by one part, so that a play with one great talker
    // has something for the rest of the company.
    let mut by: BTreeMap<u16, usize> = BTreeMap::new();
    let mut kept = 0;
    for speech in finds::long_speeches(script) {
        let count = by.entry(speech.part).or_default();
        if *count == 3 || kept == MOST_LONG {
            continue;
        }
        *count += 1;
        kept += 1;
        let words = &script.text()[speech.start as usize..speech.end as usize];
        let _ = writeln!(
            out,
            "long\t{}\t{}\t{}\t{}\t{}\t{}",
            speech.start,
            speech.end,
            listed(speech.part),
            speech.words,
            place(script, speech.start),
            one_line(&finds::opening(words, 60))
        );
    }
    out
}

struct Tables {
    same: BTreeMap<String, Vec<(String, String)>>,
    persons: BTreeMap<String, Vec<(String, String, String)>>,
}

impl Tables {
    fn read(is_raw: bool) -> Self {
        let mut same: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for row in rows("same.tsv").into_iter().filter(|_| !is_raw) {
            let to = row.get(2).cloned().unwrap_or_default();
            same.entry(row[0].clone())
                .or_default()
                .push((row[1].clone(), to));
        }
        let mut persons: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
        for row in rows("persons.tsv")
            .into_iter()
            .chain(rows("persons-six.tsv"))
        {
            let field = |at: usize| row.get(at).cloned().unwrap_or_default();
            persons
                .entry(field(0))
                .or_default()
                .push((field(1), field(2), field(3)));
        }
        Self { same, persons }
    }

    fn sexes(&self, id: &str) -> HashMap<String, String> {
        self.persons.get(id).map_or_else(HashMap::new, |persons| {
            persons
                .iter()
                .map(|(name, sex, _)| (name.clone(), sex.clone()))
                .collect()
        })
    }
}

/// Reads one play twice, out of its whole file and out of the stretch of it
/// that the reader asks for, which have to come out alike.
fn read(
    play: &Wanted,
    file: &str,
    same: &[(&str, &str)],
    persons: &[(&str, &str)],
) -> Result<(edition::Reading, (usize, usize)), String> {
    let mut edition = edition::Edition {
        title: &play.title,
        author: &play.author,
        translator: &play.translator,
        from: &play.from,
        to: &play.to,
        same,
        persons,
    };
    let (from, to) = edition::stretch(&edition, file)?;
    let reading = edition::read(&edition, file)?;
    (edition.from, edition.to) = ("", "");
    let again = edition::read(&edition, &file[from..to])?;
    if again.text != reading.text {
        return Err("The stretch of the file reads otherwise than the whole.".to_owned());
    }
    Ok((reading, (from, to - from)))
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let folder = Path::new(&arguments[0]);
    let does = arguments.get(1).map_or("", String::as_str);
    let tables = Tables::read(does == "raw");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut library = String::from("# Made by make/check.rs. Do not edit.\n");
    for (id, file, kind) in WITH_THE_APP {
        let text = std::fs::read_to_string(root.join(format!("plays/{id}.play")))
            .expect("a play that comes with the app");
        let script = Script::parse(text).expect("a play that comes with the app");
        let play = Wanted {
            id: id.to_owned(),
            file,
            title: script.title.clone(),
            author: script.author.clone(),
            translator: script.translator.clone(),
            kind: kind.to_owned(),
            acts: headings(&script).0,
            ..Wanted::default()
        };
        library.push_str(&listing(&play, &script, (0, 0), &[], &tables.sexes(id)));
    }
    let (mut kept, mut left) = (0, 0);
    for play in wanted() {
        let Ok(bytes) = std::fs::read(folder.join(format!("pg{}.txt", play.file))) else {
            println!("LEFT\t{}\tno file {}", play.id, play.file);
            left += 1;
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let same: Vec<(&str, &str)> = tables.same.get(&play.id).map_or_else(Vec::new, |names| {
            names
                .iter()
                .map(|(from, to)| (from.as_str(), to.as_str()))
                .collect()
        });
        let empty = Vec::new();
        let persons = tables.persons.get(&play.id).unwrap_or(&empty);
        let known: BTreeSet<&str> = persons
            .iter()
            .filter(|(_, sex, about)| sex != "?" || !about.is_empty())
            .map(|(name, _, _)| name.as_str())
            .collect();
        let abouts: Vec<(&str, &str)> = persons
            .iter()
            .filter(|(_, _, about)| !about.is_empty())
            .map(|(name, _, about)| (name.as_str(), about.as_str()))
            .collect();
        let read = read(&play, &text, &same, &abouts).and_then(|(reading, bytes)| {
            Script::parse(reading.text).map(|script| (script, reading.loose, bytes))
        });
        let (script, loose, bytes) = match read {
            Ok(read) => read,
            Err(reason) => {
                println!("LEFT\t{}\t{reason}", play.id);
                left += 1;
                continue;
            }
        };
        if let ("text" | "write", Some(out)) = (does, arguments.get(2)) {
            let name = Path::new(out).join(format!("{}.play", play.id));
            std::fs::write(name, script.text()).expect("a folder to write to");
        }
        let faults = faults(&play, &script, loose, &known);
        if faults.is_empty() {
            kept += 1;
            library.push_str(&listing(
                &play,
                &script,
                bytes,
                &same,
                &tables.sexes(&play.id),
            ));
        } else {
            left += 1;
        }
        let (acts, scenes) = headings(&script);
        let speeches: usize = script.parts.iter().map(|part| part.speeches).sum();
        println!(
            "{}\t{}\t{acts} acts\t{scenes} scenes\t{speeches} speeches\t{}% loose\t{} swallowed\t{}",
            if faults.is_empty() { "ok" } else { "LEFT" },
            play.id,
            loose * 100 / script.size() as usize,
            swallowed(&script),
            faults.join(", "),
        );
        let names: Vec<String> = script
            .cast()
            .iter()
            .map(|part| {
                let part = &script.parts[usize::from(*part)];
                format!("{} {}", part.name, part.speeches)
            })
            .collect();
        println!("    {}", names.join(", "));
    }
    println!("{kept} plays kept and {left} left out");
    if does == "write" {
        std::fs::write(root.join("src/library.txt"), library).expect("a folder to write to");
    }
}
