#![forbid(unsafe_code)]

mod preview;

use kobo_flashcards_format::{
    ATKINSON_LICENSE, DEJAVU_LICENSE, JAPANESE_FONT_LICENSE, JAPANESE_FONT_SOURCE,
    LITERATA_LICENSE, RESVG_LICENSE,
};
use kobo_flashcards_import::{
    export_local_review_log, import, stage_for_kobo, verify_bundle, ImportMode, ImportOptions,
};
use std::path::PathBuf;
use std::process::ExitCode;

const NOTICE: &str = "flashcards-import is an unofficial host-only converter for the documented Anki package subset. It links pinned Anki rslib under AGPL-3.0-or-later, is not affiliated with Ankitects, and contains no upstream logos. Its Cobalt bundle output is neutral and the Kobo app links no Anki code.";
const FORMATS: &str = "Decks (.apkg) merge into the reader collection.
Collections (.colpkg or collection.apkg) require --replace.
Current and legacy exports are supported for schemas 11 and 14 through 18.
For newer packages, export with Support older Anki versions enabled.

Basic, reversed, cloze and supported image occlusion cards work offline.
Static GIF and WebP convert on the computer. Multiple images share one
illustration. Audio and video attachments are retained without playback.
Scripts never run. Unsupported add-on filters, active templates, animations,
encrypted packages and schemas 12 and 13 are refused.

The computer resizes large images. Large collections load pictures on demand. Grades stay on the Kobo. Exporting a log does not update Anki scheduling.
For technical details, see docs/FLASHCARDS_COMPATIBILITY.md.";
const ANKI_NOTICE: &str = include_str!("../../../licenses/NOTICE-Flashcards-Anki.md");
const ANKI_LICENSE: &str = include_str!("../../../licenses/LICENSE-Anki.txt");
const ANKI_SOURCE: &str = include_str!("../../../licenses/SOURCE-Flashcards-Anki.md");
const HOST_DEPENDENCY_LICENSES: &str =
    include_str!("../../../licenses/LICENSE-Flashcards-host-dependencies.txt");
const COBALT_SOURCE_COMMIT: &str = match option_env!("COBALT_SOURCE_COMMIT") {
    Some(commit) => commit,
    None => "unrecorded-development-build",
};
const HOST_DISTRIBUTION_DOCUMENTS: [(&str, &str); 11] = [
    ("Host converter notice", ANKI_NOTICE),
    ("Anki licence", ANKI_LICENSE),
    ("Anki corresponding source", ANKI_SOURCE),
    ("Cobalt source commit", COBALT_SOURCE_COMMIT),
    ("resvg licence", RESVG_LICENSE),
    ("Atkinson Hyperlegible licence", ATKINSON_LICENSE),
    ("DejaVu licence", DEJAVU_LICENSE),
    ("Literata licence", LITERATA_LICENSE),
    ("Cobalt Japanese font licence", JAPANESE_FONT_LICENSE),
    ("Cobalt Japanese font source", JAPANESE_FONT_SOURCE),
    (
        "Flashcards host helper non-Anki dependency licences",
        HOST_DEPENDENCY_LICENSES,
    ),
];

fn main() -> ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("flashcards-import: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[String]) -> Result<(), String> {
    if matches!(arguments, [flag] if flag == "--help" || flag == "-h") {
        println!("{}", usage());
        return Ok(());
    }
    if arguments == ["--version"] {
        println!(
            "flashcards-import {}\nSource: {COBALT_SOURCE_COMMIT}",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if arguments == ["--formats"] {
        println!("{FORMATS}");
        return Ok(());
    }
    if arguments == ["--notice"] {
        println!("{NOTICE}");
        return Ok(());
    }
    if arguments == ["--licenses"] {
        for (title, text) in HOST_DISTRIBUTION_DOCUMENTS {
            println!(
                "==============================================================================="
            );
            println!("{title}");
            println!("===============================================================================\n{text}");
        }
        return Ok(());
    }
    if matches!(arguments.first(), Some(operation) if operation == "preview") {
        let (input, output, card) = match arguments {
            [_, input, flag, output] if flag == "--out" => (input, output, 1),
            [_, input, flag, output, selector, number]
                if flag == "--out" && selector == "--card" =>
            {
                (
                    input,
                    output,
                    number
                        .parse::<usize>()
                        .map_err(|_| "--card needs a positive number")?,
                )
            }
            _ => return Err(
                "usage: flashcards-import preview BUNDLE.cobfc --out PREVIEW.html [--card NUMBER]"
                    .into(),
            ),
        };
        return preview::write(
            std::path::Path::new(input),
            std::path::Path::new(output),
            card,
        );
    }
    if matches!(arguments, [operation, _] if operation == "verify") {
        return verify_command(&arguments[1]);
    }
    if matches!(arguments, [operation, _, flag, _] if operation == "stage" && flag == "--kobo-root")
    {
        return stage_command(&arguments[1], &arguments[3]);
    }
    if matches!(arguments, [operation, flag, _, _] if operation == "export-review-log" && flag == "--kobo-root")
    {
        return export_review_log_command(&arguments[2], &arguments[3]);
    }
    let [operation, input, flag, output, rest @ ..] = arguments else {
        return Err(usage().to_owned());
    };
    let mode = match (operation.as_str(), flag.as_str()) {
        ("import", "--merge") => ImportMode::MergeApkg,
        ("import", "--replace") => ImportMode::ReplaceColpkg,
        _ => return Err(usage().to_owned()),
    };
    let mut options = match mode {
        ImportMode::MergeApkg => ImportOptions::apkg(),
        ImportMode::ReplaceColpkg => ImportOptions::colpkg(),
    };
    match rest {
        [] => {}
        [merge_flag, source] if mode == ImportMode::MergeApkg && merge_flag == "--merge-into" => {
            options.merge_into = Some(PathBuf::from(source));
        }
        _ => return Err(usage().to_owned()),
    }
    let report = import(
        PathBuf::from(input).as_path(),
        PathBuf::from(output).as_path(),
        &options,
    )
    .map_err(|error| error.to_string())?;
    println!(
        "imported {}: {} notes, {} due cards ({} new, {} learning, {} review), {} decks, {} media files ({} bytes), {} image-bearing notes resolved, {} sound-bearing notes retained",
        report.package_kind,
        report.notes,
        report.active_cards,
        report.new_cards,
        report.learning_cards,
        report.review_cards,
        report.decks,
        report.media_files,
        report.media_bytes,
        report.image_bearing_notes,
        report.sound_bearing_notes,
    );
    let added = match (mode, report.added) {
        (ImportMode::ReplaceColpkg, _) => "Collection replaced".to_owned(),
        (_, 0) => "No new cards".to_owned(),
        (_, 1) => "1 card added".to_owned(),
        (_, count) => format!("{count} cards added"),
    };
    println!("Flashcards: {added} · {} total", report.cards);
    let mut notes = Vec::new();
    for (code, note) in [
        (
            "static-template",
            "Interactive cards use static study fields.",
        ),
        ("combined-images", "Grouped images appear together."),
        ("font-fallback", "Missing glyphs appear as Unicode numbers."),
    ] {
        if report.diagnostics.iter().any(|d| d.code == code) {
            notes.push(note);
        }
    }
    if report.sound_bearing_notes > 0 {
        notes.push("Audio is stored without playback.");
    }
    if !notes.is_empty() {
        println!("Study note: {}", notes.join(" "));
    }
    println!("bundle sha256: {}", report.bundle_sha256);
    if let Some(line) = merged_line(&report.merge_diagnostics) {
        println!("{line}");
    }
    if !report.diagnostics.is_empty() {
        println!(
            "{} rendering diagnostic(s) retained in the bundle",
            report.diagnostics.len()
        );
    }
    Ok(())
}

/// kobo reads this line back and says it to the person who sent the deck,
/// so everything a merge left out or renumbered is one line of plain clauses.
fn merged_line(diagnostics: &[kobo_flashcards_format::Diagnostic]) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }
    let said = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    Some(format!("merged: {said}."))
}

fn verify_command(bundle: &str) -> Result<(), String> {
    let report =
        verify_bundle(PathBuf::from(bundle).as_path()).map_err(|error| error.to_string())?;
    println!(
        "verified: {} notes, {} due cards ({} new, {} learning, {} review), {} digest-verified media files; {} image-bearing notes resolve to bundled bytes; {} sound-bearing notes are retained",
        report.notes,
        report.active_cards,
        report.new_cards,
        report.learning_cards,
        report.review_cards,
        report.media_files,
        report.image_bearing_notes,
        report.sound_bearing_notes,
    );
    println!("bundle sha256: {}", report.bundle_sha256);
    Ok(())
}

fn stage_command(bundle: &str, root: &str) -> Result<(), String> {
    let report = stage_for_kobo(
        PathBuf::from(bundle).as_path(),
        PathBuf::from(root).as_path(),
        None,
    )
    .map_err(|error| error.to_string())?;
    println!(
        "staged {} digest-verified bytes to {}{}",
        report.bytes,
        report.destination.display(),
        if report.resumed_at == 0 {
            String::new()
        } else {
            format!(" (resumed at {} bytes)", report.resumed_at)
        }
    );
    println!("bundle sha256: {}", report.sha256);
    Ok(())
}

fn export_review_log_command(root: &str, output: &str) -> Result<(), String> {
    let report = export_local_review_log(
        PathBuf::from(root).as_path(),
        PathBuf::from(output).as_path(),
    )
    .map_err(|error| error.to_string())?;
    println!(
        "exported {} lossless Cobalt review records ({} bytes)",
        report.records, report.bytes
    );
    println!("review-log sha256: {}", report.sha256);
    Ok(())
}

const fn usage() -> &'static str {
    "usage: flashcards-import preview BUNDLE.cobfc --out PREVIEW.html [--card NUMBER]\n       flashcards-import import INPUT.apkg --merge OUTPUT.cobfc [--merge-into EXISTING.cobfc]\n       flashcards-import import INPUT.colpkg --replace OUTPUT.cobfc\n       flashcards-import verify BUNDLE.cobfc\n       flashcards-import stage BUNDLE.cobfc --kobo-root MOUNT\n       flashcards-import export-review-log --kobo-root MOUNT OUTPUT.ndjson\n       flashcards-import --version\n       flashcards-import --formats\n       flashcards-import --notice\n       flashcards-import --licenses"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_notice_is_complete_and_artifact_scoped() {
        assert!(NOTICE.contains("unofficial"));
        assert!(NOTICE.contains("not affiliated"));
        assert!(NOTICE.contains("AGPL-3.0-or-later"));
        assert!(NOTICE.contains("Kobo app links no Anki code"));
        assert!(HOST_DISTRIBUTION_DOCUMENTS
            .iter()
            .all(|(_, document)| !document.is_empty()));
        assert!(ANKI_SOURCE.contains("9e32ad8849068510a82273889c21b22e1acf0949"));
        assert!(JAPANESE_FONT_SOURCE.contains("165c01b46ea533872e002e0785ff17e44f6d97d8"));
    }

    #[test]
    fn compatibility_and_version_are_available_without_importing() {
        run(&["--version".to_owned()]).expect("version");
        run(&["--formats".to_owned()]).expect("formats");
        assert!(FORMATS.contains("schemas 12 and 13"));
        assert!(FORMATS.contains("does not update Anki scheduling"));
    }

    #[test]
    fn everything_a_merge_left_out_is_said_in_one_line_and_nothing_when_it_left_nothing() {
        assert_eq!(merged_line(&[]), None);
        let said = [
            kobo_flashcards_format::Diagnostic {
                code: "merge-cards-already-there".to_owned(),
                message: "3 cards were already on the reader and left as they were".to_owned(),
            },
            kobo_flashcards_format::Diagnostic {
                code: "merge-new-ids".to_owned(),
                message: "1 deck shared ids with the reader's and got new ones".to_owned(),
            },
        ];
        assert_eq!(
            merged_line(&said).as_deref(),
            Some("merged: 3 cards were already on the reader and left as they were; 1 deck shared ids with the reader's and got new ones.")
        );
    }

    #[test]
    fn help_is_a_successful_companion_command() {
        assert!(run(&["--help".to_owned()]).is_ok());
        assert!(run(&["-h".to_owned()]).is_ok());
    }
}
