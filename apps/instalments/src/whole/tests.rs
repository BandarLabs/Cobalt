use super::{clean, is_copyrighted, Refused};
use kobo_classics::page::blocks;
use kobo_classics::Kind;

/// A paragraph of so many words, long enough lines to be prose.
fn prose(words: usize, start: &str) -> String {
    let mut out = String::from(start);
    let mut column = start.len();
    for word in 0..words {
        let next = [
            "the", "river", "was", "slow", "and", "wide", "before", "town",
        ][word % 8];
        if column + next.len() + 1 > 70 {
            out.push('\n');
            column = 0;
        } else {
            out.push(' ');
            column += 1;
        }
        out.push_str(next);
        column += next.len();
    }
    out.push_str(".\n");
    out
}

fn file(inside: &str) -> String {
    format!(
        "\u{feff}The Project Gutenberg eBook of The Slow River\n\n\
         *** START OF THE PROJECT GUTENBERG EBOOK THE SLOW RIVER ***\n\n{inside}\n\n\
         *** END OF THE PROJECT GUTENBERG EBOOK THE SLOW RIVER ***\nLicence\n"
    )
}

fn headings(text: &str) -> Vec<String> {
    blocks(text)
        .filter(|block| block.kind.is_heading())
        .map(|block| block.text.to_owned())
        .collect()
}

#[test]
fn a_book_starts_at_its_first_chapter_and_ends_before_its_notes() {
    let whole = clean(
        &[file(&format!(
            "Produced by A. Volunteer\n\n\nTHE SLOW RIVER\n\nBy\n\nA. WRITER\n\n\nLONDON\n1893\n\n\n\
             CONTENTS\n\nBOOK ONE\n\nCHAPTER I. THE FERRY      1\nCHAPTER II. THE MILL     20\n\n\n\
             PREFACE\n\n{}\n\n\nBOOK ONE\n\n\nCHAPTER I.\n\nTHE FERRY\n\n{}\n{}\n\n\n\
             CHAPTER II.\n\nTHE MILL\n\n{}\n\nTHE END\n\n\nFOOTNOTES\n\n[1] He meant the elder.\n",
            prose(300, "I wrote this book"),
            prose(900, "Nobody crossed that morning"),
            prose(400, "It rained"),
            prose(900, "The mill had stopped"),
        ))],
        "The Slow River",
    )
    .unwrap();
    assert_eq!(
        headings(&whole.text),
        [
            "BOOK ONE",
            "CHAPTER I.",
            "THE FERRY",
            "CHAPTER II.",
            "THE MILL"
        ]
    );
    assert_eq!(whole.chapters, 2);
    let first = blocks(&whole.text)
        .find(|block| block.kind == Kind::First)
        .unwrap();
    assert!(first.text.starts_with("Nobody crossed"));
    assert!(!whole.text.contains("elder"));
    assert!(!whole.text.contains("THE END"));
}

#[test]
fn bare_numbers_are_chapters_when_they_count_and_pages_when_they_do_not() {
    let counted = file(&format!(
        "THE SLOW RIVER\n\n\nI\n\n{}\n\n\nII\n\n{}\n\n\nIII\n\n{}\n",
        prose(800, "One day"),
        prose(800, "Another day"),
        prose(800, "The last day"),
    ));
    let whole = clean(&[counted], "The Slow River").unwrap();
    assert_eq!(headings(&whole.text), ["I", "II", "III"]);

    let pages = file(&format!(
        "THE SLOW RIVER\n\n\n17\n\n{}\n\n\n31\n\n{}\n\n\n48\n\n{}\n",
        prose(800, "One day"),
        prose(800, "Another day"),
        prose(800, "The last day"),
    ));
    let whole = clean(&[pages], "The Slow River").unwrap();
    assert!(headings(&whole.text).is_empty());
}

#[test]
fn a_story_that_opens_before_its_first_number_keeps_its_opening() {
    let whole = clean(
        &[file(&format!(
            "[Illustration]\n\nNew York\n\n\nTHE SLOW RIVER\n\n\n{}\n\n\nI\n\n{}\n\n\nII\n\n{}\n",
            prose(500, "They told it round the fire"),
            prose(800, "I remember"),
            prose(800, "The day after"),
        ))],
        "The Slow River",
    )
    .unwrap();
    assert!(
        whole.text.starts_with("FThey told it"),
        "{}",
        &whole.text[..40]
    );
}

#[test]
fn a_book_with_no_chapters_is_kept_whole_and_can_still_be_cut_by_time() {
    let mut inside = String::from("THE SLOW RIVER\n\nBy A. Writer\n\n\n");
    for _ in 0..40 {
        inside.push_str(&prose(150, "On the water"));
        inside.push('\n');
    }
    let whole = clean(&[file(&inside)], "The Slow River").unwrap();
    assert_eq!(whole.chapters, 0);
    assert!(whole.map.words() > 5_900);
    let plan = whole.map.plan(1_200);
    assert!(plan.readings(0).count() >= 4);
}

#[test]
fn names_of_chapters_are_found_from_the_list_of_contents() {
    let whole = clean(
        &[file(&format!(
            "THE SLOW RIVER\n\n\nContents\n\n  The Ferry  3\n  The Mill at Night  40\n  Home  61\n\n\n\n\
             The Ferry\n\n{}\n\n\nThe Mill at Night\n\n{}\n\n\nHome\n\n{}\n",
            prose(900, "Nobody crossed"),
            prose(900, "The mill"),
            prose(900, "At home"),
        ))],
        "The Slow River",
    )
    .unwrap();
    assert_eq!(
        headings(&whole.text),
        ["The Ferry", "The Mill at Night", "Home"]
    );
}

#[test]
fn volumes_are_joined_into_one_book() {
    let volume = |number: &str, start: &str| {
        file(&format!(
            "THE SLOW RIVER\n\nVOLUME {number}\n\n\nCHAPTER I\n\n{}\n\n\nCHAPTER II\n\n{}\n\n\nEND OF VOL. {number}\n",
            prose(900, start),
            prose(900, "And so"),
        ))
    };
    let whole = clean(
        &[volume("I", "First"), volume("II", "Second")],
        "The Slow River",
    )
    .unwrap();
    assert!(whole.text.find("First").unwrap() < whole.text.find("Second").unwrap());
    assert!(!whole.text.contains("END OF VOL"));
    assert!(whole.map.words() > 3_600);
}

#[test]
fn a_file_under_copyright_is_refused_and_so_is_one_with_no_book_in_it() {
    let mut owned = file(&prose(3_000, "Mine"));
    owned.insert_str(
        0,
        "** This is a COPYRIGHTED Project Gutenberg eBook, Details Below **\n",
    );
    assert!(is_copyrighted(&owned));
    assert_eq!(clean(&[owned], "Mine"), Err(Refused::Copyright));
    assert_eq!(
        clean(&[file("A SONG\n\nLa la la\n")], "A Song"),
        Err(Refused::TooShort)
    );
    assert_eq!(clean(&[String::new()], ""), Err(Refused::TooShort));
}

#[test]
fn damaged_files_are_cleaned_or_refused_and_never_crash() {
    let whole = file(&format!(
        "CONTENTS\n\nCHAPTER I\n\nCHAPTER II\n\n\nCHAPTER I\n\n[Illustration: never closed\n\n{}\n\n\nCHAPTER II\n\n{}",
        prose(900, "\u{201c}One"),
        prose(900, "Two\u{0}"),
    ));
    for cut in (0..whole.len()).step_by(97) {
        if whole.is_char_boundary(cut) {
            let _ = clean(&[whole[..cut].to_owned()], "The Slow River");
            let _ = clean(&[whole[cut..].to_owned()], "");
        }
    }
    let _ = clean(&["I\n\n\nII\n\n\nIII".repeat(500)], "I");
    let _ = clean(&["[Illustration".repeat(500)], "");
    let kept = clean(&[whole], "The Slow River").unwrap();
    assert!(
        kept.map.words() > 1_700,
        "an open bracket swallowed the book"
    );
}

#[test]
fn chapters_that_have_only_a_name_are_found_by_the_room_above_them() {
    let chapters: String = [
        "The Ferry at Night",
        "Down to the Mill",
        "What the Miller Said",
    ]
    .iter()
    .map(|name| format!("\n\n\n{name}\n\n\n{}", prose(900, "Nobody crossed")))
    .collect::<Vec<_>>()
    .concat();
    let whole = clean(&[file(&chapters)], "The Slow River").unwrap();
    assert_eq!(
        headings(&whole.text),
        [
            "The Ferry at Night",
            "Down to the Mill",
            "What the Miller Said"
        ]
    );
}

#[test]
fn a_list_of_contents_with_room_between_its_lines_is_not_the_first_chapter() {
    let names = ["1. The Ferry", "2. The Mill", "3. The Weir"];
    let list: String = names
        .iter()
        .map(|name| format!("     {name}\n\n"))
        .collect::<Vec<_>>()
        .concat();
    let chapters: String = names
        .iter()
        .map(|name| format!("\n\n\n{name}\n\n\n{}", prose(900, "Nobody crossed")))
        .collect::<Vec<_>>()
        .concat();
    let book = format!("THE SLOW RIVER\n\n\nContents\n\n\n{list}{chapters}");
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(headings(&whole.text), names);
}

#[test]
fn what_an_editor_wrote_before_the_book_is_left_out() {
    let book = format!(
        "VOLUME I\n\n\nEDITOR\u{2019}S INTRODUCTION TO THE SLOW RIVER\n\n{}\n\n\nVOLUME I\n\n\n\
         CHAPTER I\n\n{}\n\n\nCHAPTER II\n\n{}",
        prose(900, "The writer was born in Kent"),
        prose(900, "Nobody crossed{7a} that morning"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert!(!whole.text.contains("born in Kent"));
    assert!(whole.text.contains("Nobody crossed that morning"));
}

#[test]
fn an_introduction_inside_the_first_volume_is_part_of_the_story() {
    let book = format!(
        "THE SLOW RIVER\n\n\nVOL. I.\n\n\nINTRODUCTION.\n\n{}\n\n\n\
         CHAPTER I\n\n{}\n\n\nCHAPTER II\n\n{}",
        prose(900, "The papers lay in a cave"),
        prose(900, "Nobody crossed{7a} that morning"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert!(whole.text.contains("The papers lay in a cave"));
    assert_eq!(whole.chapters, 3);
}

#[test]
fn who_wrote_the_verse_over_a_chapter_is_not_a_chapter() {
    let book = format!(
        "THE SLOW RIVER\n\n\nCHAPTER I\n\n     Look here upon this water,\n     \
         And tell me what it said.\n\n     HAMLET\n\n\n{}\n\n\n\
         CHAPTER II\n\n{}\n\n\nCHAPTER III\n\n{}",
        prose(900, "It rained"),
        prose(900, "Nobody crossed"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(
        headings(&whole.text),
        ["CHAPTER I", "CHAPTER II", "CHAPTER III"]
    );
    assert!(whole.text.contains("HAMLET"));
}

#[test]
fn a_name_that_somebody_says_is_not_a_chapter() {
    let chapters: String = [("I", "Lady Vane"), ("II", "The Mill"), ("III", "The Weir")]
        .map(|(number, name)| {
            format!(
                "\n\n\nCHAPTER {number}\n\n{name}\n\n{}\n\u{201c}Lady Vane!\u{201d}\n\n{}",
                prose(900, "It rained"),
                prose(300, "Nobody crossed"),
            )
        })
        .concat();
    let book = format!(
        "THE SLOW RIVER\n\n\nCONTENTS\n\nI. Lady Vane\nII. The Mill\nIII. The Weir\n{chapters}"
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(whole.chapters, 3);
}

#[test]
fn a_last_chapter_called_the_end_is_not_the_end() {
    let book = format!(
        "THE SLOW RIVER\n\n\nCHAPTER I\n\nThe Ferry\n\n{}\n\n\n\
         CHAPTER II\n\nThe End\n\n{}\n\n\nTHE END\n\n\nBOOKS BY THE SAME AUTHOR",
        prose(9_000, "It rained"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(whole.chapters, 2);
    assert!(whole.text.contains("The mill had stopped"));
    assert!(!whole.text.contains("SAME AUTHOR"));
}

#[test]
fn a_volume_that_starts_in_the_middle_of_a_book_keeps_its_first_chapters() {
    let first = format!(
        "BOOK THE FIRST.\n\n\nCHAPTER I.\n\n{}",
        prose(3_000, "It rained")
    );
    let second = format!(
        "BOOK THE FIRST.--(CONTINUED).\n\n\nCHAPTER II.\n\n{}\n\n\n\
         BOOK THE SECOND.\n\n\nCHAPTER I.\n\n{}",
        prose(900, "Nobody crossed{7a} that morning"),
        prose(9_000, "The mill had stopped"),
    );
    let whole = clean(&[file(&first), file(&second)], "The Slow River").unwrap();
    assert!(whole.text.contains("Nobody crossed that morning"));
}

#[test]
fn a_story_told_from_its_preface_on_keeps_its_preface() {
    let book = format!(
        "The Power-House\n\n\nPREFACE BY THE EDITOR\n\nWe were at Glenaicill, all six. {}\n\n\n\
         CHAPTER I\n\n{}\n\n\nCHAPTER II\n\n{}",
        prose(400, "It rained"),
        prose(900, "Nobody crossed"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Power-House").unwrap();
    assert!(whole.text.contains("We were at Glenaicill"));
}

#[test]
fn what_a_chapter_is_called_is_not_a_second_chapter() {
    let names = ["THE FERRY", "THE MILL", "THE WEIR"];
    let list: String = names
        .iter()
        .map(|name| format!("   {name}\n"))
        .collect::<Vec<_>>()
        .concat();
    let chapters: String = names
        .iter()
        .zip(["I", "II", "III"])
        .map(|(name, number)| {
            format!(
                "\n\n\nCHAPTER {number}.\n\n{name}\n\n{}",
                prose(900, "It rained")
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let whole = clean(
        &[file(&format!("CONTENTS\n\n{list}{chapters}"))],
        "The Slow River",
    )
    .unwrap();
    assert_eq!(whole.chapters, 3, "{:?}", headings(&whole.text));
}

#[test]
fn a_dedication_between_the_first_number_and_its_chapter_does_not_lose_the_chapter() {
    let book = format!(
        "THE SLOW RIVER\n\n\n\nI\n\nTHE FERRY\n\n\n\nDEDICATION\n\nTo a friend.\n\n\n\n\
         THE FERRY\n\n{}\n\n\n\nII\n\n\nPART I\n\n{}\n\n\nPART II\n\n{}",
        prose(900, "Nobody crossed that morning"),
        prose(900, "It rained"),
        prose(900, "The mill had stopped"),
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert!(whole.text.contains("Nobody crossed that morning"));
}

#[test]
fn a_second_list_of_contents_inside_a_book_does_not_end_it() {
    let chapter = |number: &str| format!("\n\n\nCHAPTER {number}.\n\n{}", prose(900, "It rained"));
    let first: String = ["I", "II", "III", "IV", "V", "VI"].map(chapter).concat();
    let book = format!(
        "{first}\n\n\nCHAPTER VII The Mill\n\nAPPENDIX\n\nILLUSTRATIONS\n{}",
        chapter("VII")
    );
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(
        headings(&whole.text).last().map(String::as_str),
        Some("CHAPTER VII.")
    );
    assert!(whole.text.split_whitespace().count() > 6_000);
}

#[test]
fn a_list_that_says_chapter_where_the_book_has_only_numbers_is_left_out() {
    let numbers = ["I", "II", "III", "IV", "V", "VI"];
    let list: String = numbers
        .iter()
        .map(|number| format!(" Chapter {number}\n"))
        .collect::<Vec<_>>()
        .concat();
    let chapters: String = numbers
        .iter()
        .map(|number| format!("\n\n\n{number}\n\n\n{}", prose(900, "It rained")))
        .collect::<Vec<_>>()
        .concat();
    let book = format!("The Slow River\n\nby A. Writer\n\nContents\n\n{list}{chapters}");
    let whole = clean(&[file(&book)], "The Slow River").unwrap();
    assert_eq!(headings(&whole.text), numbers);
}

/// Runs the rules over real files and says what came of each.
///
/// `INSTALMENTS_SAMPLE` names a folder with `titles.tsv`, a number and a title
/// to a line, and the packed files themselves in `raw`, called by their
/// numbers. They are not part of this repository: `make/sample.sh` fetches
/// them. It writes `report.txt` and `heads.txt` to be read, and `measured.tsv`, which
/// `make/openings.py` puts into the list the app carries.
#[test]
#[ignore = "needs a folder of files from Project Gutenberg"]
fn a_sample_of_real_novels() {
    use std::io::Write as _;
    let folder = std::env::var("INSTALMENTS_SAMPLE").expect("INSTALMENTS_SAMPLE names a folder");
    let list = std::fs::read_to_string(format!("{folder}/titles.tsv")).expect("titles.tsv");
    let mut out = std::fs::File::create(format!("{folder}/report.txt")).expect("a report");
    let mut measured =
        std::fs::File::create(format!("{folder}/measured.tsv")).expect("the measures");
    let mut heads = std::fs::File::create(format!("{folder}/heads.txt")).expect("the headings");
    for line in list.lines() {
        let (id, title) = line.split_once('\t').expect("a number and a title");
        // A novel in volumes has the numbers of all of them.
        let packed: std::io::Result<Vec<Vec<u8>>> = id
            .split('+')
            .map(|id| std::fs::read(format!("{folder}/raw/{id}.gz")))
            .collect();
        let Ok(packed) = packed else {
            continue;
        };
        let files: Vec<String> = packed
            .iter()
            .map(|packed| unpacked(packed).replace("\r\n", "\n"))
            .collect();
        let raw = files.concat();
        let start = std::time::Instant::now();
        let cleaned = clean(&files, title.trim_end_matches(" (Illustrated)"));
        let took = start.elapsed().as_millis();
        let _ = writeln!(
            out,
            "\n==== {id} {title} | {} kB | {took} ms",
            raw.len() / 1_000
        );
        let whole = match cleaned {
            Ok(whole) => whole,
            Err(why) => {
                let _ = writeln!(out, "     REFUSED {why:?}");
                let _ = writeln!(measured, "{id}\t0\t0\t{why:?}");
                continue;
            }
        };
        let all = files
            .iter()
            .flat_map(|file| super::lines::groups(super::lines::body(file)))
            .map(|group| group.words)
            .sum::<usize>();
        let _ = writeln!(
            measured,
            "{id}\t{}\t{}\t{}",
            whole.map.words(),
            whole.chapters,
            super::opening(&whole.text).replace(['\t', '\n'], " ")
        );
        let parts: Vec<u32> = {
            let joints = whole.map.joints();
            whole
                .map
                .plan(20 * 240)
                .readings(0)
                .map(|(from, to)| (joints[to].words - joints[from].words + 120) / 240)
                .collect()
        };
        let _ = writeln!(
            out,
            "     {} words of {all}, {} chapters, {} parts of {} to {} minutes",
            whole.map.words(),
            whole.chapters,
            parts.len(),
            parts.iter().min().unwrap_or(&0),
            parts.iter().max().unwrap_or(&0),
        );
        let clip = |text: &str| {
            text.chars()
                .take(70)
                .collect::<String>()
                .replace('\t', " / ")
        };
        for block in blocks(&whole.text).take(3) {
            let _ = writeln!(out, "     {} {}", block.kind.mark(), clip(block.text));
        }
        let names: Vec<String> = whole
            .map
            .joints()
            .iter()
            .filter(|joint| !joint.name.is_empty())
            .map(|joint| joint.name.chars().take(26).collect())
            .collect();
        let shown = names.len().min(5);
        let _ = writeln!(
            out,
            "     HEADS {} ... {}",
            names[..shown].join(" | "),
            names[shown.max(names.len().saturating_sub(4))..].join(" | ")
        );
        let _ = writeln!(
            heads,
            "==== {id} {title}\n{}",
            headings(&whole.text).join("\n")
        );
        if let Some(block) = blocks(&whole.text).last() {
            let _ = writeln!(out, "     LAST {} {}", block.kind.mark(), clip(block.text));
        }
    }
}

/// The text of a file packed with gzip.
fn unpacked(packed: &[u8]) -> String {
    assert_eq!(packed[..2], [0x1f, 0x8b]);
    let mut from = 10;
    if packed[3] & 8 != 0 {
        from += packed[from..].iter().position(|byte| *byte == 0).unwrap() + 1;
    }
    let bytes = miniz_oxide::inflate::decompress_to_vec(&packed[from..]).expect("a packed file");
    String::from_utf8_lossy(&bytes).into_owned()
}
