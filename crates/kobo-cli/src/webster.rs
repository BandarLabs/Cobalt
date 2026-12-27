//! Webster's dictionary of 1913, fetched when an owner asks for it by name.
//!
//! Cobalt ships no dictionary, and most owners never find one to install, so
//! a held word had nothing to answer it. Project Gutenberg publishes the 1913
//! text as eBook 29765, in the public domain in the United States. This
//! module fetches that text on the computer and turns it into entries, and
//! [`super::dict`] installs them as it installs any other dictionary. Nothing
//! of the text is kept in Cobalt or left on the computer.
//!
//! The text is a printed book typed out by volunteers and wrapped at
//! sixty-nine characters. Almost everything the page said with type is still
//! there to be read: the headword in capitals, the pronunciation under it,
//! `Etym:`, `Defn:`, numbered senses, quotations on lines of their own. It is
//! read back one kind of paragraph at a time, and no word is written that is
//! not in the source. Greek words were left out of the transcription, and
//! those places get an ellipsis so a reader can see that something is
//! missing.
//!
//! A definition reaches the reader as one run of plain text, and the page it
//! is read on shows the beginning of a long one. So what the word means comes
//! first, and the forms it takes and where it comes from go last, though the
//! book prints them before the first sense.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::process::{Command, Stdio};

use super::console::Console;
use kobo_dict::{
    normalize, Dictionary, Index, MAX_DEFINITION_BYTES, MAX_ENTRIES_PER_LOOKUP, MAX_HEADWORD_BYTES,
};
use setting::{forms, set, Set};
use transcript::{capitalised, read, unaccented, Entry, Line};

mod setting;
mod transcript;

/// What an owner types in place of a file's name.
pub const WORD: &str = "webster-1913";

/// The name the reader shows under a definition. The files and the name
/// `kobo dict remove` takes are made from it, and come out as [`WORD`].
pub const NAME: &str = "Webster 1913";

/// Project Gutenberg's own mirror. Its main site asks programs to stay away.
const ADDRESS: &str = "https://gutenberg.pglaf.org/2/9/7/6/29765/29765-0.txt";
const HOST: &str = "gutenberg.pglaf.org";

/// The lines Project Gutenberg opens and closes the book with. The text is
/// corrected now and then, so a digest would refuse a better copy; both of
/// these mean that the right book arrived, and all of it.
const OPENS: &str = "*** START OF THE PROJECT GUTENBERG EBOOK 29765 ***";
const CLOSES: &str = "*** END OF THE PROJECT GUTENBERG EBOOK 29765 ***";

/// How long the text is, for saying how much of it has arrived.
const ABOUT_BYTES: usize = 28_936_640;

/// The most that is read before the answer is taken for something else.
const MOST_BYTES: usize = 3 * ABOUT_BYTES;

/// The fewest entries the whole book can come to.
const FEWEST_ENTRIES: usize = 100_000;

const ATTEMPTS: usize = 3;

/// Why a download ended without the text.
#[derive(Debug, Eq, PartialEq)]
enum Failure {
    /// The connection was lost with part of the text here, which is worth
    /// another try before anybody is told.
    Dropped(String),
    Refused(String),
}

/// How `curl` is asked for the text.
///
/// The same `curl` that `kobo update` downloads with. The request names
/// Cobalt and nothing about this computer or its owner. Packed, the text is
/// under half its size, and a connection that goes silent is given up on
/// after a minute rather than after a fixed time, because a slow one that is
/// still moving will finish.
fn request() -> [&'static str; 16] {
    [
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--compressed",
        "--proto",
        "=https",
        "--connect-timeout",
        "30",
        "--speed-limit",
        "200",
        "--speed-time",
        "60",
        "--user-agent",
        kobo_net::USER_AGENT,
        ADDRESS,
    ]
}

/// What to tell an owner about `curl` ending with `code`.
fn failure(code: Option<i32>, arrived: usize, detail: &str) -> Failure {
    let said = |sentence: String| Console::with_details(sentence, detail);
    match code {
        Some(5..=7) => Failure::Refused(said(format!(
            "{HOST}, where the dictionary is fetched from, could not be reached. Check this \
             computer's internet connection and try again."
        ))),
        Some(22) => Failure::Refused(said(format!(
            "{HOST} did not send the dictionary. Try again later."
        ))),
        Some(35 | 51 | 58 | 60 | 77) => Failure::Refused(said(format!(
            "A secure connection to {HOST} could not be made. A network that asks you to sign \
             in, or a clock that is wrong, does this."
        ))),
        _ if arrived > 0 => Failure::Dropped(said(format!(
            "The connection to {HOST} was lost before the whole dictionary arrived. Try again."
        ))),
        _ => Failure::Refused(said(format!(
            "The dictionary could not be fetched from {HOST}. Check this computer's internet \
             connection and try again."
        ))),
    }
}

/// Fetches the text, saying how far it has come.
///
/// # Errors
///
/// When the mirror cannot be reached, stops answering, or answers with
/// something that is not the whole of the book.
pub fn fetch() -> Result<String, String> {
    Console::progress(&format!(
        "Fetching the dictionary from {HOST}. It is about 13 MB, and the mirror can be slow."
    ));
    let mut attempt = 1;
    let bytes = loop {
        match once() {
            Ok(bytes) => break bytes,
            Err(Failure::Dropped(_)) if attempt < ATTEMPTS => {
                attempt += 1;
                Console::progress("The connection was lost. Starting the download again.");
            }
            Err(Failure::Dropped(why) | Failure::Refused(why)) => return Err(why),
        }
    };
    let text = String::from_utf8(bytes).map_err(|_| not_the_book())?;
    book_in(&text)?;
    Ok(text)
}

fn once() -> Result<Vec<u8>, Failure> {
    let mut curl = Command::new("curl")
        .args(request())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            Failure::Refused(format!(
                "Could not run curl to fetch the dictionary: {error}"
            ))
        })?;
    let mut bytes = Vec::with_capacity(ABOUT_BYTES + ABOUT_BYTES / 16);
    let mut piece = vec![0; 64 * 1024];
    let mut said = 0;
    if let Some(mut out) = curl.stdout.take() {
        while let Ok(read @ 1..) = out.read(&mut piece) {
            bytes.extend_from_slice(&piece[..read]);
            if bytes.len() > MOST_BYTES {
                let _ = curl.kill();
                let _ = curl.wait();
                return Err(Failure::Refused(not_the_book()));
            }
            // Every tenth, so a slow download is seen to move and a log of
            // one is not a page long.
            let tenths = (bytes.len() * 10 / ABOUT_BYTES).min(9);
            if tenths > said {
                said = tenths;
                Console::progress(&format!("{}% fetched", tenths * 10));
            }
        }
    }
    let ended = curl
        .wait_with_output()
        .map_err(|error| Failure::Refused(format!("curl did not finish: {error}")))?;
    if ended.status.success() {
        return Ok(bytes);
    }
    let detail = String::from_utf8_lossy(&ended.stderr).trim().to_owned();
    Err(failure(ended.status.code(), bytes.len(), &detail))
}

fn not_the_book() -> String {
    super::console::unsupported(format!(
        "What {HOST} sent is not the dictionary, or not all of it, so nothing was installed. \
         Try again later."
    ))
}

/// The dictionary itself, between the lines Project Gutenberg puts round it.
fn book_in(text: &str) -> Result<&str, String> {
    let start = text.find(OPENS).ok_or_else(not_the_book)? + OPENS.len();
    let length = text[start..].find(CLOSES).ok_or_else(not_the_book)?;
    Ok(&text[start..start + length])
}

/// The book as entries the reader can load.
#[derive(Debug, Default)]
pub struct Converted {
    /// Headword and definition, in the order the reader files them.
    pub entries: Vec<(String, String)>,
    /// How many entries the book has. The others lead to one of these from
    /// another spelling or another form of its word.
    pub printed: usize,
    /// How many definitions were longer than the reader keeps.
    pub shortened: usize,
}

/// Converts the text [`fetch`] returned.
///
/// # Errors
///
/// When it is not the book, or holds far fewer entries than the book does.
pub fn convert(text: &str) -> Result<Converted, String> {
    let converted = converted(&read(book_in(text)?));
    if converted.printed < FEWEST_ENTRIES {
        return Err(not_the_book());
    }
    Ok(converted)
}

/// The spellings an entry should also be found by, beyond the ones it is
/// headed by: "Zoölogy" as it is written now, and "To-day" in one word.
fn plainer(head: &str) -> Vec<String> {
    let mut letters = String::with_capacity(head.len());
    for character in head.chars() {
        match unaccented(character) {
            Some(plain) if character.is_uppercase() => letters.push_str(&capitalised(plain)),
            Some(plain) => letters.push_str(plain),
            None => letters.push(character),
        }
    }
    let inner = letters.trim_matches('-');
    let closed = inner.replace('-', "");
    let mut out = Vec::new();
    if letters != head {
        out.push(letters.clone());
    }
    if closed.len() != inner.len() {
        out.push(capitalised(&closed.to_lowercase()));
    }
    out
}

/// The spellings an entry says a word also has, "[Written also honour.]".
fn also_written(entry: &Entry) -> Vec<String> {
    let mut out = Vec::new();
    for line in &entry.lines {
        for (at, label) in line.said().match_indices("ritten also ") {
            let list = &line.said()[at + label.len()..];
            let list = list.split([']', '.', ';', '(']).next().unwrap_or(list);
            out.extend(
                list.split([',', ' '])
                    .filter(|word| !matches!(*word, "" | "and" | "or" | "as"))
                    .filter(|word| word.chars().all(|c| c.is_alphabetic() || c == '-'))
                    .map(capitalised),
            );
        }
    }
    out
}

/// Words that lost the "u" they keep in Britain, and the endings before
/// which it stays: "honourable", and not "honourary". The book gives some of
/// these spellings and leaves out others, "behaviour" and "favourite" among
/// them, which many a book on the reader has on every page.
const BRITISH: [&str; 33] = [
    "arbor", "ardor", "armor", "behavior", "candor", "clamor", "clangor", "color", "demeanor",
    "dolor", "enamor", "endeavor", "favor", "fervor", "flavor", "harbor", "honor", "humor",
    "labor", "neighbor", "odor", "parlor", "rancor", "rigor", "rumor", "savior", "savor",
    "splendor", "succor", "tumor", "valor", "vapor", "vigor",
];
const KEEPING: [&str; 16] = [
    "", "able", "ably", "ed", "edly", "er", "hood", "ing", "ite", "itism", "less", "liness", "ly",
    "some", "y", "ableness",
];

fn british(head: &str) -> Option<String> {
    let word = head.to_lowercase();
    let (stem, ending) = BRITISH.iter().find_map(|stem| {
        let at = word.find(stem)? + stem.len();
        Some((&word[..at], &word[at..]))
    })?;
    let before = stem.strip_suffix("or")?;
    KEEPING
        .contains(&ending)
        .then(|| capitalised(&format!("{before}our{ending}")))
}

/// The word an entry does nothing but point to, "See Center.", and whether
/// it says anything of its own beside that, as "p. p. of Beget." does. That
/// a word is a plural is said by the entry it points to.
///
/// A definition on the reader has no links to follow.
fn refers(entry: &Entry) -> Option<(&str, bool)> {
    let mut lines = entry.lines.iter().filter(|line| match line {
        Line::Head(_) | Line::Origin(_) => false,
        Line::Note(note) => !note.starts_with("See "),
        _ => true,
    });
    let Some(Line::Sense { text, .. }) = lines.next() else {
        return None;
    };
    let more = lines.next().is_some();
    let named = |word: &str| word.starts_with(char::is_uppercase) && word.len() > 1;
    if let Some(word) = ["See under ", "See ", "Same as "]
        .iter()
        .find_map(|label| text.strip_prefix(label))
    {
        // "See Gray (the correct orthography)." and "See Siren, 6."
        let word = word.split([',', '.', '(', ';', '[']).next()?.trim();
        return named(word).then_some((word, more));
    }
    let text = text.split(" [").next().unwrap_or(text);
    let (label, word) = text.rsplit_once(" of ")?;
    let plural = label.starts_with("pl.") || label.starts_with("Plural");
    let form = plural
        || [
            "imp.",
            "p. p.",
            "p. pr.",
            "pres.",
            "obs. p. p.",
            "Obs. imp.",
        ]
        .iter()
        .any(|form| label.starts_with(form));
    // "pl. of Knife. See Knife." points to one word, twice.
    let (word, rest) = word.split_once('.')?;
    let again = rest.trim().trim_end_matches('.');
    let again = again.strip_prefix("See ").unwrap_or(again);
    (form && named(word) && (again.is_empty() || again == word)).then_some((word, more || !plural))
}

/// One heading in the finished dictionary, and the entry under it.
struct Listed {
    /// The heading as the reader files it.
    key: String,
    heading: String,
    entry: usize,
}

impl Listed {
    /// Nothing when the reader could not look the heading up.
    fn new(heading: &str, entry: usize) -> Option<Self> {
        let key = normalize(heading);
        (!key.is_empty() && heading.len() <= MAX_HEADWORD_BYTES).then(|| Self {
            key,
            heading: heading.to_owned(),
            entry,
        })
    }
}

/// Sets every entry, and adds the other words that should lead to one.
///
/// A second spelling, a plainer one, and a form the entry lists each get the
/// whole entry under their own heading, when the dictionary has nothing under
/// that word and the reader's own rules for endings would not find it. An
/// owner who holds "geese" reads about the goose, and is not sent to look it
/// up.
fn converted(entries: &[Entry]) -> Converted {
    let sets: Vec<Set> = entries.iter().map(set).collect();
    let mut list: Vec<Listed> = entries
        .iter()
        .enumerate()
        .filter(|(at, _)| !sets[*at].is_empty())
        .filter_map(|(at, entry)| Listed::new(entry.heads.first()?, at))
        .collect();
    let mut converted = Converted {
        printed: list.len(),
        ..Converted::default()
    };
    let mut others = other_spellings(entries, &list);
    others.extend(other_forms(entries, &list, &others));
    let (brought, empty) = referred(entries, &list);
    list.retain(|listed| !empty.contains(&listed.entry));
    list.extend(others);
    list.extend(brought);
    // Stable, so the entries of one word stay in the order of the book.
    list.sort_by(|left, right| left.key.cmp(&right.key));

    let mut cut = HashSet::new();
    for word in list.chunk_by(|left, right| left.key == right.key) {
        let mut given = HashSet::new();
        let mut definitions = Vec::new();
        for listed in word.iter().filter(|listed| given.insert(listed.entry)) {
            let (text, shortened) =
                sets[listed.entry].definition(&listed.heading, MAX_DEFINITION_BYTES);
            if shortened {
                cut.insert(listed.entry);
            }
            definitions.push((listed.heading.clone(), text));
        }
        gather(&mut definitions);
        converted.entries.append(&mut definitions);
    }
    converted.shortened = cut.len();
    converted
}

/// The spellings that have no entry of their own.
fn other_spellings(entries: &[Entry], list: &[Listed]) -> Vec<Listed> {
    let own: HashSet<&str> = list.iter().map(|listed| listed.key.as_str()).collect();
    // Said once, it is true of every entry the word has.
    let mut written: HashMap<&str, Vec<String>> = HashMap::new();
    for listed in list {
        let words = also_written(&entries[listed.entry]);
        written.entry(&listed.key).or_default().extend(words);
    }
    let mut others = Vec::new();
    for listed in list {
        let at = listed.entry;
        let heads = &entries[at].heads;
        others.extend(
            heads
                .iter()
                .skip(1)
                .cloned()
                .chain(heads.iter().flat_map(|head| plainer(head)))
                .chain(heads.iter().filter_map(|head| british(head)))
                .chain(written[listed.key.as_str()].iter().cloned())
                .filter_map(|word| Listed::new(&word, at))
                .filter(|other| !own.contains(other.key.as_str())),
        );
    }
    others
}

/// The forms a lookup would miss, would take for another word's, or would
/// answer only with an entry of their own: "stopped" is a term in phonetics
/// besides, and that alone is not what somebody reading it wants. The
/// reader's own lookup is asked which those are.
fn other_forms(entries: &[Entry], list: &[Listed], spellings: &[Listed]) -> Vec<Listed> {
    let headings = list
        .iter()
        .chain(spellings)
        .map(|listed| listed.heading.clone() + "\t-\n")
        .collect::<Vec<_>>()
        .concat();
    let mut index = Index::default();
    index.install(Dictionary::from_tsv(NAME, &headings));
    let mut others = Vec::new();
    for listed in list {
        let entry = &entries[listed.entry];
        let Some(Line::Head(said)) = entry.lines.first() else {
            continue;
        };
        others.extend(
            forms(&listed.heading, said)
                .iter()
                .filter_map(|word| Listed::new(word, listed.entry))
                .filter(|form| {
                    index
                        .lookup(&form.heading, None)
                        .first()
                        .map(|found| normalize(&found.headword))
                        .is_none_or(|found| found != listed.key)
                }),
        );
    }
    others
}

/// What the entries that only point to another one bring with them, and
/// those of them that say nothing else and are not kept.
fn referred(entries: &[Entry], list: &[Listed]) -> (Vec<Listed>, HashSet<usize>) {
    let mut under: HashMap<&str, Vec<usize>> = HashMap::new();
    for listed in list {
        under.entry(&listed.key).or_default().push(listed.entry);
    }
    let mut brought = Vec::new();
    let mut empty = HashSet::new();
    for listed in list {
        let Some((word, says_more)) = refers(&entries[listed.entry]) else {
            continue;
        };
        let target = normalize(word);
        let Some(found) = under.get(target.as_str()).filter(|_| target != listed.key) else {
            continue;
        };
        if !says_more {
            empty.insert(listed.entry);
        }
        brought.extend(
            found
                .iter()
                .filter_map(|&at| Listed::new(&listed.heading, at)),
        );
    }
    (brought, empty)
}

/// Puts the entries of one word on as few pages as the reader will show.
///
/// A lookup answers with eight entries, and ten words have more: "cock" is
/// eleven. The shortest neighbours share a page, so none of them is lost.
fn gather(definitions: &mut Vec<(String, String)>) {
    while definitions.len() > MAX_ENTRIES_PER_LOOKUP {
        let shortest = (1..definitions.len())
            .min_by_key(|&at| definitions[at - 1].1.len() + definitions[at].1.len());
        let Some(at) = shortest.filter(|&at| {
            definitions[at - 1].1.len() + definitions[at].1.len() + "  — ".len()
                <= MAX_DEFINITION_BYTES
        }) else {
            return;
        };
        let (_, later) = definitions.remove(at);
        let earlier = &mut definitions[at - 1].1;
        earlier.push_str(" — ");
        earlier.push_str(&later);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few entries as the transcription has them, with what it lost: the
    /// Greek of an origin, and brackets left open.
    const PAGES: &str = r#"
A

ABACK
A*back", adv. Etym: [Pref. a- + back; AS. on bæc at, on, or toward
the back. See Back.]

1. Toward the back or rear; backward. "Therewith aback she started."
Chaucer.

2. Behind; in the rear. Knolles.

3. (Naut.)

Defn: Backward against the mast;-said of the sails when pressed by
the wind. Totten. To be taken aback. (a) To be driven backward
against the mast; -- said of the sails, also of the ship when the
sails are thus driven. (b) To be suddenly checked, baffled, or
discomfited. Dickens.

ABACUS
Ab"a*cus, n. E. pl. Abacuses ; L. pl. Abaci. Etym: [L. abacus, abax,
Gr.

1. A table or tray strewn with sand, anciently used for drawing,
calculating, etc. [Obs.]

2. A calculating table or frame; an instrument for performing
arithmetical calculations by balls sliding on wires, or counters in
grooves, the lowest line representing units, the second line, tens,
etc. It is still employed in China.

3. (Arch.)
(a) The uppermost member or division of the capital of a column,
immediately under the architrave. See Column.
(b) A tablet, panel, or compartment in ornamented or mosaic work.

4. A board, tray, or table, divided into perforated compartments, for
holding cups, bottles, or the like; a kind of cupboard, buffet, or
sideboard. Abacus harmonicus (Mus.), an ancient diagram showing the
structure and disposition of the keys of an instrument. Crabb.

ACCOUTER; ACCOUTRE
Ac*cou"ter, Ac*cou"tre, v. t. [imp. & p. p. Accoutered or Accoutred;
p. pr. & vb. n. Accoutering or Accoutring.] Etym: [F. accouter, OF.
accoutrer, accoustrer; à (L. ad) + perh. LL. custor, for custos
guardian, sacristan (cf. Custody), or perh. akin to E. guilt.]

Defn: To furnish with dress, or equipments, esp. those for military
service; to equip; to attire; to array.
Bot accoutered like young men. Shak.
For this, in rags accoutered are they seen. Dryden.
Accoutered with his burden and his staff. Wordsworth.

ARCHAEOLOGY
Ar`chæ*ol"o*gy, n. Etym: [Gr.

Defn: The science or study of antiquities, esp. prehistoric
antiquities, such as the remains of buildings or monuments of an
early epoch, inscriptions, implements, and other relics, written
manuscripts, etc.

BEGET
Be*get", v. t. [imp. Begot, (Archaic) Begat (; p. p. Begot, Begotten
(; p. pr. & vb. n. Begetting.] Etym: [OE. bigiten, bigeten, to get,
beget, AS. begitan to get; pref. be- + gitan. See Get, v. t. ]

1. To procreate, as a father or sire; to generate; -- commonly said
of the father.
Yet they a beauteous offspring shall beget. Milton.

2. To get (with child.) [Obs.] Shak.

3. To produce as an effect; to cause to exist.
Love is begot by fancy. Granville.

CENTER; CENTRE
Cen"ter , Cen"tre, v. t.

1. To place or fix in the center or on a central point. Milton.

2. To collect to a point; to concentrate.
Thy joys are centered all in me alome. Prior.

3. (Mech.)

Defn: To form a recess or indentation for the reception of a center.

CENTRE
Cen"tre, n. & v.

Defn: See Center.
"#;

    fn book(pages: &str) -> String {
        format!("The Project Gutenberg eBook\n\n{OPENS}\n{pages}\n{CLOSES}\nlicence\n")
    }

    fn made(pages: &str) -> Converted {
        converted(&read(book_in(&book(pages)).expect("the book")))
    }

    fn definitions(pages: &str, word: &str) -> Vec<String> {
        made(pages)
            .entries
            .into_iter()
            .filter(|(heading, _)| heading == word)
            .map(|(_, text)| text)
            .collect()
    }

    #[test]
    fn an_entry_gives_its_senses_in_order_and_its_origin_last() {
        assert_eq!(
            definitions(PAGES, "Aback"),
            [
                "A·back′, adv. 1. Toward the back or rear; backward. “Therewith aback she \
              started.” Chaucer. 2. Behind; in the rear. Knolles. 3. (Naut.) Backward against \
              the mast;-said of the sails when pressed by the wind. Totten. To be taken aback. \
              (a) To be driven backward against the mast; — said of the sails, also of the ship \
              when the sails are thus driven. (b) To be suddenly checked, baffled, or \
              discomfited. Dickens. [Pref. a- + back; AS. on bæc at, on, or toward the back. \
              See Back.]"
            ]
        );
    }

    #[test]
    fn a_quotation_stands_between_marks_and_is_followed_by_its_writer() {
        let accouter = &definitions(PAGES, "Accouter")[0];
        assert!(
            accouter.contains("to array. “Bot accoutered like young men.” Shak. "),
            "{accouter}"
        );
        assert!(
            accouter.contains(" “Accoutered with his burden and his staff.” Wordsworth. [imp."),
            "{accouter}"
        );
    }

    #[test]
    fn the_word_a_definition_starts_with_is_left_out_when_it_only_repeats_the_heading() {
        let run = "RUN\nRun, a.\n\n1. Melted; as, run butter.\n\n2. Smuggled; as, run goods.\n";
        assert_eq!(
            definitions(run, "Run"),
            ["a. 1. Melted; as, run butter. 2. Smuggled; as, run goods."]
        );
    }

    #[test]
    fn a_word_whose_greek_was_lost_says_that_something_is_missing() {
        let text = &definitions(PAGES, "Archaeology")[0];
        assert!(text.starts_with("Ar″chæ·ol′o·gy, n. The science"), "{text}");
        assert!(text.ends_with("manuscripts, etc. [Gr. …]"), "{text}");
    }

    #[test]
    fn a_word_is_found_by_its_other_spellings_and_by_the_forms_it_lists() {
        let made = made(PAGES);
        assert_eq!(made.printed, 7);
        let text: String = made
            .entries
            .iter()
            .map(|(word, text)| format!("{word}\t{text}\n"))
            .collect::<Vec<_>>()
            .concat();
        let mut index = Index::default();
        assert!(index.install(Dictionary::from_tsv(NAME, &text)));
        for (held, says) in [
            ("accoutre", "To furnish with dress"),
            ("accoutred", "To furnish with dress"),
            ("accoutering", "To furnish with dress"),
            ("abaci", "A table or tray"),
            ("abacuses", "A table or tray"),
            ("archæology", "The science or study"),
            ("begat", "To procreate"),
            ("Begotten", "To procreate"),
            ("begets", "To procreate"),
        ] {
            let found = index.lookup(held, Some("en"));
            assert!(
                found
                    .first()
                    .is_some_and(|entry| entry.definition.contains(says)),
                "{held}: {found:?}"
            );
        }
        assert!(index.lookup("chaucer", Some("en")).is_empty());
    }

    #[test]
    fn a_word_is_found_as_it_is_spelled_in_britain() {
        let pages = "FAVOR\nFa\"vor, n. Etym: [L. favor.]\n\nDefn: Kind regard.\n\n\
                     FAVORITE\nFa\"vor*ite, a.\n\nDefn: Preferred.\n\n\
                     TRAVEL\nTrav\"el, v. i. [Written also travell.]\n\nDefn: To go.\n\n\
                     TRAVEL\nTrav\"el, n.\n\nDefn: A journey.\n\n\
                     GREY\nGrey, a.\n\nDefn: See Gray (the correct orthography).\n\n\
                     GRAY\nGray, a.\n\nDefn: White mixed with black.\n";
        assert_eq!(
            definitions(pages, "Favour"),
            ["Fa′vor, n. Kind regard. [L. favor.]"]
        );
        assert_eq!(
            definitions(pages, "Favourite"),
            ["Fa′vor·ite, a. Preferred."]
        );
        assert_eq!(definitions(pages, "Travell").len(), 2);
        assert_eq!(
            definitions(pages, "Grey"),
            ["Gray, a. White mixed with black."]
        );
        assert_eq!(british("Laboratory"), None);
        assert_eq!(british("Honorary"), None);
    }

    #[test]
    fn an_entry_that_only_points_to_another_gives_that_one() {
        let centre = definitions(PAGES, "Centre");
        assert_eq!(centre.len(), 1, "{centre:?}");
        assert!(centre[0].starts_with("Cen′ter, Cen′tre, v. t. 1. To place"));
        let two = "GIVE\nGive, v. t.\n\nDefn: To bestow.\n\nGAVE\nGave,\n\nDefn: imp. of Give.\n";
        assert_eq!(
            definitions(two, "Gave"),
            ["imp. of Give.", "Give, v. t. To bestow."]
        );
    }

    #[test]
    fn a_word_with_more_entries_than_a_lookup_shows_loses_none_of_them() {
        let mut cock: Vec<(String, String)> = (0..11)
            .map(|number| ("Cock".to_owned(), format!("sense {number}")))
            .collect();
        gather(&mut cock);
        assert_eq!(cock.len(), MAX_ENTRIES_PER_LOOKUP);
        let all = cock
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!((0..11).all(|number| all.contains(&format!("sense {number}"))));
    }

    #[test]
    fn a_page_that_is_not_the_book_or_only_part_of_it_is_refused() {
        for wrong in [
            "<html>Sign in to this network</html>".to_owned(),
            book(PAGES).replace("29765", "1342"),
            book(PAGES)
                .split(CLOSES)
                .next()
                .unwrap_or_default()
                .to_owned(),
            // The right first and last lines round far too little.
            book(PAGES),
        ] {
            let error = convert(&wrong).expect_err("refused");
            assert!(
                error.contains("is not the dictionary, or not all of it"),
                "{error}"
            );
        }
    }

    #[test]
    fn the_request_is_only_ever_https_and_names_cobalt_and_nobody_else() {
        let request = request();
        let after = |flag: &str| {
            let at = request.iter().position(|word| *word == flag).expect(flag);
            request[at + 1]
        };
        assert_eq!(after("--proto"), "=https");
        assert_eq!(after("--user-agent"), kobo_net::USER_AGENT);
        assert!(ADDRESS.starts_with(&format!("https://{HOST}/")));
        assert_eq!(request.last(), Some(&ADDRESS));
        assert!(!request.contains(&"--header"));
    }

    #[test]
    fn a_download_that_fails_says_why_and_only_a_dropped_one_is_tried_again() {
        let said = |failure: Failure| match failure {
            Failure::Refused(why) => why,
            Failure::Dropped(why) => panic!("tried again: {why}"),
        };
        let offline = said(failure(Some(6), 0, "Could not resolve host"));
        assert!(
            offline.contains("Check this computer's internet connection"),
            "{offline}"
        );
        assert!(said(failure(Some(22), 0, "404")).contains("did not send the dictionary"));
        assert!(said(failure(Some(60), 0, "certificate")).contains("secure connection"));
        assert!(matches!(failure(Some(56), 9, "reset"), Failure::Dropped(_)));
        assert!(matches!(failure(Some(56), 0, "reset"), Failure::Refused(_)));
    }
}
