//! Web articles a computer delivered, and Sync, which asks it for more.
//!
//! An article is an EPUB in the card's `Articles` folder: the computer puts
//! it there and nothing else does, so the folder is how Books knows one.
//! It is listed and read like any other book. What makes it an article is
//! kept here: the site it came from and when it was saved, both read from
//! its package once, and whether the owner has read or archived it, which
//! only Books knows.
//!
//! Sync asks the computer paired with this reader for anything clipped while
//! the reader was away. The computer answers by copying those articles here
//! over its own connection to the reader, then says how many it sent, so
//! Books only has to list the card again. The pairing is the one Sidekick
//! and Deck use, written by `kobo sidekick init`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// The identifier prefix of a file in the card's `Articles` folder.
pub const FOLDER: &str = "0/Articles/";

/// Store key for what Books knows about each article, and the first of
/// its parts.
pub const RECORD: &str = "articles-v1";

/// How many store values the record may take. One value holds at most
/// 256 KiB and a line is at most about 770 bytes, a 256-byte id and a site
/// of at most [`MOST_SITE`] characters, so eight hold a 2,000-book library
/// that is all articles.
pub const PARTS: usize = 8;

/// The longest site name kept, in characters. A site is a name for a
/// shelf row, and a longer one would only be cut off there.
const MOST_SITE: usize = 120;

/// The store key of part `index` of the record.
#[must_use]
pub fn part_key(index: usize) -> String {
    if index == 0 {
        RECORD.to_owned()
    } else {
        format!("{RECORD}.{index}")
    }
}

/// Which part of the record `key` is, if it is one.
#[must_use]
pub fn part_of(key: &str) -> Option<usize> {
    if key == RECORD {
        return Some(0);
    }
    let index: usize = key.strip_prefix(RECORD)?.strip_prefix('.')?.parse().ok()?;
    (1..PARTS).contains(&index).then_some(index)
}
/// Store key the computer writes the pairing under: `address|code`.
pub const PAIRING: &str = "computer";

/// Store key the computer writes every host it answers at under, beside
/// [`PAIRING`], so a Books older than this one reads that as it always did.
pub const HOSTS: &str = kobo_dial::HOSTS_KEY;

/// Whether a library identifier names a delivered article: an EPUB directly
/// in the folder, which is all the computer ever writes there.
#[must_use]
pub fn is_article(id: &str) -> bool {
    id.strip_prefix(FOLDER).is_some_and(|name| {
        !name.is_empty()
            && !name.contains('/')
            && name.to_ascii_lowercase().ends_with(".epub")
            && !name.to_ascii_lowercase().ends_with(".kepub.epub")
    })
}

/// Everything the Articles shelf holds beside the listing.
#[derive(Debug, Default)]
pub struct State {
    /// What Books knows about each article, by library id.
    pub kept: BTreeMap<String, Kept>,
    /// Whether that record has been read back from the store yet.
    pub loaded: bool,
    /// Whether it holds something the store does not have yet.
    pub changed: bool,
    /// How many store values the record was last read from or kept in.
    pub parts_stored: usize,
    /// The computer Sync asks: its address and pairing code.
    pub computer: Option<(String, String)>,
    /// Every host that computer answers at, the one to ask now first.
    pub hosts: kobo_dial::Hosts,
    /// The hosts record as the store last gave it, kept until the pairing it
    /// belongs beside has been read.
    pub hosts_record: Option<Vec<u8>>,
    /// The request Sync has out, and whether it is the quiet one.
    pub syncing: Option<(kobo_sdk::TaskId, bool)>,
    /// When the computer was last asked, in milliseconds since 1970.
    pub checked_at: Option<u64>,
    /// The line under the shelf's bar.
    pub said: Option<Said>,
    /// Articles whose file was replaced by a newer copy since Books last saw
    /// them, by library id, waiting for the record of reading places to be
    /// read so each one's place can go back to its first page.
    pub renewed: BTreeSet<String>,
}

/// What Books keeps about one article.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Kept {
    /// The file's size when its package was read, so a replaced file is
    /// read again.
    pub bytes: u32,
    /// The site it came from, from the package.
    pub site: Option<String>,
    /// When it was saved, in milliseconds since 1970, from the package.
    pub saved: Option<u64>,
    /// Whether the package has been read for the two above.
    pub described: bool,
    pub read: bool,
    pub archived: bool,
    /// The size of its picture, nothing by nothing when it has none, and
    /// `None` until its package has been read for it. A page of the magazine
    /// is arranged by this without opening any of the articles on it.
    pub picture: Option<(u32, u32)>,
    /// How many words are in it, once it has been read all through by
    /// something that needed to.
    pub words: Option<u32>,
}

/// The record as store values of at most `most` bytes each, a line an
/// article, never splitting a line. `None` when it needs more than
/// [`PARTS`] of them.
#[must_use]
pub fn encode(articles: &BTreeMap<String, Kept>, most: usize) -> Option<Vec<Vec<u8>>> {
    let mut parts = vec![Vec::new()];
    let mut line = String::new();
    for (id, kept) in articles {
        line.clear();
        let site: String = kept
            .site
            .as_deref()
            .unwrap_or_default()
            .chars()
            .take(MOST_SITE)
            .map(|c| {
                if matches!(c, '\t' | '\n' | '\r') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let _ = writeln!(
            line,
            "{id}\t{}\t{site}\t{}\t{}{}{}\t{}\t{}",
            kept.bytes,
            kept.saved
                .map(|saved| saved.to_string())
                .unwrap_or_default(),
            if kept.described { "d" } else { "" },
            if kept.read { "r" } else { "" },
            if kept.archived { "a" } else { "" },
            kept.picture
                .map(|(width, height)| format!("{width}x{height}"))
                .unwrap_or_default(),
            kept.words
                .map(|words| words.to_string())
                .unwrap_or_default(),
        );
        let full = parts
            .last()
            .is_some_and(|part| part.len() + line.len() > most);
        if full {
            parts.push(Vec::new());
        }
        parts.last_mut()?.extend_from_slice(line.as_bytes());
    }
    (parts.len() <= PARTS).then_some(parts)
}

/// The record read back. A line that does not parse is dropped, which costs
/// one article being read again and its marks, not the shelf.
#[must_use]
pub fn decode(bytes: &[u8]) -> BTreeMap<String, Kept> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let id = fields.next()?.to_owned();
            let bytes = fields.next()?.parse().ok()?;
            let site = fields.next()?;
            let saved = fields.next()?;
            let marks = fields.next()?;
            // Not there in a record an older Books wrote, and passed over by
            // one that reads this.
            let picture = fields
                .next()
                .and_then(|size| size.split_once('x'))
                .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)));
            let words = fields.next().and_then(|words| words.parse().ok());
            Some((
                id,
                Kept {
                    bytes,
                    site: (!site.is_empty()).then(|| site.to_owned()),
                    saved: saved.parse().ok(),
                    described: marks.contains('d'),
                    read: marks.contains('r'),
                    archived: marks.contains('a'),
                    picture,
                    words,
                },
            ))
        })
        .collect()
}

/// The order a shelf of articles is shown in: unread before read, and
/// newest first within each. One not yet described has just arrived, so it
/// goes at the top of its group rather than the bottom.
#[must_use]
pub fn order(kept: &Kept, title: &str) -> (bool, std::cmp::Reverse<u64>, String) {
    (
        kept.read,
        std::cmp::Reverse(kept.saved.unwrap_or(u64::MAX)),
        title.to_lowercase(),
    )
}

impl State {
    /// Keeps the hosts record until the pairing it belongs beside is read.
    pub fn hosts_loaded(&mut self, result: kobo_sdk::StoreResult) {
        if let kobo_sdk::StoreResult::Loaded { value, .. } = result {
            self.hosts_record = value;
        }
    }

    /// Reads the hosts of the computer just paired, from its pairing and
    /// the hosts record beside it.
    ///
    /// Both are read again each time Books comes back. The same hosts keep
    /// the order and the round they already have, so a check out at the
    /// second host is not sent back to it.
    pub fn know_hosts(&mut self) {
        let hosts = self
            .computer
            .as_ref()
            .map_or_else(kobo_dial::Hosts::default, |(paired, _)| {
                kobo_dial::Hosts::paired(paired, self.hosts_record.as_deref(), address)
            });
        let current = self.hosts.all();
        if hosts.all().len() != current.len()
            || hosts.all().iter().any(|host| !current.contains(host))
        {
            self.hosts = hosts;
        }
    }
}

/// The computer this reader is paired with, from the record the computer
/// wrote: its address with the helper's port, and the code.
#[must_use]
pub fn pairing(raw: &[u8]) -> Option<(String, String)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (address, code) = text.trim().split_once('|')?;
    let code = code.trim();
    if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    Some((self::address(address)?, code.to_owned()))
}

/// One host the computer wrote, with the helper's port when it has none.
/// The pairing's own host and each line of the hosts record are read alike.
#[must_use]
pub fn address(text: &str) -> Option<String> {
    let address = text.trim().trim_start_matches("https://");
    let address = address.trim_end_matches('/');
    let sound = !address.is_empty()
        && address.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':' | b'[' | b']')
        });
    if !sound {
        return None;
    }
    Some(if address.contains(':') && !address.ends_with(']') {
        address.to_owned()
    } else {
        format!("{address}:9331")
    })
}

/// What the computer said a sync did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reply {
    pub delivered: usize,
    pub waiting: usize,
    pub problem: Option<String>,
}

/// Reads the computer's answer. `None` for anything that is not one.
#[must_use]
pub fn reply(bytes: &[u8]) -> Option<Reply> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let count = |key: &str| {
        value
            .get(key)
            .and_then(kobo_json::Value::as_i64)
            .and_then(|count| usize::try_from(count).ok())
    };
    Some(Reply {
        delivered: count("delivered")?,
        waiting: count("waiting")?,
        problem: value
            .get("problem")
            .and_then(kobo_json::Value::as_str)
            .map(str::to_owned),
    })
}

/// Where Sync stands, in the words the shelf shows under its bar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Said {
    Checking,
    Arrived(usize),
    NothingNew,
    /// The computer has articles it could not copy here.
    Waiting(usize),
    NotAnswering,
    Offline,
    /// The computer refused the pairing code.
    Refused,
    /// The computer's helper is older than Sync.
    Outdated,
    /// The computer answered, but its kobo command could not run the sync.
    ComputerTrouble,
    NotPaired,
}

/// What the shelf says about a sync: one line, and where the next step is a
/// command on the computer, that command on its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    /// What happened, in the owner's terms.
    pub words: String,
    /// Whether it reports something that went wrong.
    pub trouble: bool,
    /// What to do about it, when that is something to type: the sentence
    /// that leads up to the command, and the command.
    ///
    /// Apart from the sentence because a command inside one is a command
    /// nobody can copy: the line breaker wrapped `kobo sidekick init` after
    /// its first word, and the full stop that ended the sentence read as
    /// part of what to type.
    pub next: Option<(&'static str, &'static str)>,
}

impl Said {
    /// The line the shelf shows for this.
    #[must_use]
    pub fn line(&self) -> Line {
        let said = |words: &str| Line {
            words: words.to_owned(),
            trouble: false,
            next: None,
        };
        let failed = |words: String, next: Option<(&'static str, &'static str)>| Line {
            words,
            trouble: true,
            next,
        };
        match self {
            Self::Checking => said("Checking your computer"),
            Self::Arrived(1) => said("1 article arrived"),
            Self::Arrived(count) => said(&format!("{count} articles arrived")),
            Self::NothingNew => said("Nothing new"),
            Self::Waiting(count) => failed(
                if *count == 1 {
                    "1 article is waiting on your computer, and it could not send it to this reader."
                        .to_owned()
                } else {
                    format!(
                        "{count} articles are waiting on your computer, and it could not send them to this reader."
                    )
                },
                Some((
                    "To see what stopped it, run this on the computer:",
                    "kobo clip sync",
                )),
            ),
            Self::NotAnswering => failed(
                "Your computer is not answering. It may be asleep, switched off or on another network."
                    .to_owned(),
                Some((
                    "If it is awake and on this Wi-Fi, start its helper again:",
                    "kobo sidekick run",
                )),
            ),
            Self::Offline => failed(
                "This reader is not on Wi-Fi. Connect in Settings, then tap Sync.".to_owned(),
                None,
            ),
            Self::ComputerTrouble => failed(
                "Your computer answered, but could not look for articles to send.".to_owned(),
                Some((
                    "To see what went wrong, run this on the computer:",
                    "kobo clip sync",
                )),
            ),
            Self::Refused => failed(
                "Your computer no longer recognises this reader, so it sent nothing.".to_owned(),
                Some((
                    "Pair them again by running this on the computer:",
                    "kobo sidekick init",
                )),
            ),
            Self::Outdated => failed(
                "Cobalt on your computer is too old to answer Sync.".to_owned(),
                Some((
                    "Update it by running this on the computer:",
                    "kobo update",
                )),
            ),
            Self::NotPaired => failed(
                "Sync is not set up. It fetches articles your computer saved while this reader was away."
                    .to_owned(),
                Some((
                    "Set it up by running this once on the computer:",
                    "kobo sidekick init",
                )),
            ),
        }
    }
}

/// What a finished sync means for the shelf.
#[must_use]
pub fn outcome(reply: &Reply) -> Said {
    if reply.delivered > 0 {
        Said::Arrived(reply.delivered)
    } else if reply.waiting > 0 {
        Said::Waiting(reply.waiting)
    } else if reply.problem.is_some() {
        // Nothing arrived and nothing is waiting, yet something went wrong:
        // the computer could not run its side, so "Nothing new" would be a
        // guess.
        Said::ComputerTrouble
    } else {
        Said::NothingNew
    }
}

/// What a failed request means.
#[must_use]
pub fn failure(error: kobo_sdk::TaskError) -> Said {
    use kobo_sdk::TaskError;
    match error {
        TaskError::Offline => Said::Offline,
        TaskError::Unauthorized => Said::Refused,
        TaskError::NotFound => Said::Outdated,
        _ => Said::NotAnswering,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_epub_directly_in_the_articles_folder_is_an_article() {
        assert!(is_article("0/Articles/River.epub"));
        assert!(is_article("0/Articles/River (2).EPUB"));
        assert!(!is_article("0/River.epub"));
        assert!(!is_article("0/Articles/Saved/River.epub"));
        assert!(!is_article("0/Articles/notes.txt"));
        assert!(!is_article("1/Articles/River.epub"));
        assert!(!is_article("0/Articles/"));
    }

    #[test]
    fn what_books_knows_about_each_article_survives_the_store() {
        let mut articles = BTreeMap::new();
        articles.insert(
            "0/Articles/River.epub".to_owned(),
            Kept {
                bytes: 4096,
                site: Some("Field\tNotes".to_owned()),
                saved: Some(1_762_600_000_000),
                described: true,
                read: true,
                archived: false,
                picture: Some((1200, 800)),
                words: None,
            },
        );
        articles.insert(
            "0/Articles/Sea.epub".to_owned(),
            Kept {
                archived: true,
                ..Kept::default()
            },
        );
        let parts = encode(&articles, 1 << 20).expect("fits");
        assert_eq!(parts.len(), 1);
        let back = decode(&parts[0]);
        assert_eq!(
            back["0/Articles/River.epub"].site.as_deref(),
            Some("Field Notes")
        );
        assert_eq!(back["0/Articles/River.epub"].saved, Some(1_762_600_000_000));
        assert!(back["0/Articles/River.epub"].read);
        assert!(back["0/Articles/Sea.epub"].archived);
        assert!(!back["0/Articles/Sea.epub"].described);
    }

    #[test]
    fn unread_articles_come_first_and_the_newest_first_within_each() {
        let at = |saved: Option<u64>, read: bool| Kept {
            saved,
            read,
            ..Kept::default()
        };
        let mut shelf = [
            ("Old unread", at(Some(1), false)),
            ("New read", at(Some(9), true)),
            ("New unread", at(Some(5), false)),
            ("Just arrived", at(None, false)),
        ];
        shelf.sort_by_key(|(title, kept)| order(kept, title));
        let titles: Vec<_> = shelf.iter().map(|(title, _)| *title).collect();
        assert_eq!(
            titles,
            ["Just arrived", "New unread", "Old unread", "New read"]
        );
    }

    #[test]
    fn a_pairing_the_computer_wrote_is_read_with_or_without_its_port() {
        assert_eq!(
            pairing(b"192.168.1.10:9331|abc234\n"),
            Some(("192.168.1.10:9331".to_owned(), "abc234".to_owned()))
        );
        assert_eq!(
            pairing(b"studio.local|abc234"),
            Some(("studio.local:9331".to_owned(), "abc234".to_owned()))
        );
        assert_eq!(pairing(b"192.168.1.10:9331"), None);
        assert_eq!(pairing(b"evil.host/x?|abc"), None);
        assert_eq!(pairing(b"host|code with space"), None);
    }

    #[test]
    fn the_pairing_an_older_books_reads_is_unchanged_when_there_are_two_hosts() {
        // The hosts live under their own key, so the pairing an older Books
        // reads is one host and the code, as it was.
        assert_eq!(
            pairing(b"192.168.1.10:9331|abc234"),
            Some(("192.168.1.10:9331".to_owned(), "abc234".to_owned()))
        );
        let hosts = kobo_dial::Hosts::paired(
            "192.168.1.10:9331",
            Some(b"192.168.1.10:9331\nstudio.example.ts.net:9331"),
            address,
        );
        assert_eq!(
            hosts.all(),
            ["192.168.1.10:9331", "studio.example.ts.net:9331"]
        );
        assert_eq!(
            address("studio.example.ts.net").as_deref(),
            Some("studio.example.ts.net:9331")
        );
        assert_eq!(address("evil.host/x?"), None);
    }

    #[test]
    fn the_computers_answer_becomes_one_honest_line() {
        let read = |text: &str| reply(text.as_bytes()).map(|reply| outcome(&reply));
        assert_eq!(
            read(r#"{"delivered":2,"waiting":0}"#),
            Some(Said::Arrived(2))
        );
        assert_eq!(
            read(r#"{"delivered":0,"waiting":0}"#),
            Some(Said::NothingNew)
        );
        assert_eq!(
            read(r#"{"delivered":0,"waiting":3,"problem":"asleep"}"#),
            Some(Said::Waiting(3))
        );
        assert_eq!(
            read(r#"{"delivered":0,"waiting":0,"problem":"no kobo command"}"#),
            Some(Said::ComputerTrouble)
        );
        assert_eq!(read("<html>"), None);
        assert_eq!(Said::Arrived(2).line().words, "2 articles arrived");
        assert_eq!(Said::Arrived(1).line().words, "1 article arrived");
        assert_eq!(Said::Checking.line().words, "Checking your computer");
        assert!(Said::NotAnswering
            .line()
            .words
            .starts_with("Your computer is not answering"));
    }

    fn every_line() -> Vec<Said> {
        vec![
            Said::Checking,
            Said::Arrived(1),
            Said::Arrived(12),
            Said::NothingNew,
            Said::Waiting(1),
            Said::Waiting(3),
            Said::NotAnswering,
            Said::Offline,
            Said::Refused,
            Said::Outdated,
            Said::ComputerTrouble,
            Said::NotPaired,
        ]
    }

    #[test]
    fn a_command_is_never_inside_the_sentence_about_it() {
        for said in every_line() {
            let line = said.line();
            for sentence in [Some(line.words.as_str()), line.next.map(|(lead, _)| lead)]
                .into_iter()
                .flatten()
            {
                assert!(
                    !sentence.contains("kobo "),
                    "{said:?} tells the owner to type something from inside a sentence: {sentence}"
                );
                assert!(
                    !sentence.contains('!') && !sentence.contains('\u{2014}'),
                    "{said:?}: {sentence}"
                );
            }
            if let Some((lead, command)) = line.next {
                assert!(line.trouble, "{said:?} offers a fix for nothing wrong");
                assert!(lead.ends_with(':'), "{said:?}: {lead}");
                assert!(command.starts_with("kobo "), "{said:?}: {command}");
                assert!(!command.ends_with('.'), "{said:?}: {command}");
            }
        }
    }

    #[test]
    fn each_failure_names_the_command_that_mends_it_and_good_news_names_none() {
        let command = |said: Said| said.line().next.map(|(_, command)| command);
        assert_eq!(command(Said::Waiting(2)), Some("kobo clip sync"));
        assert_eq!(command(Said::ComputerTrouble), Some("kobo clip sync"));
        assert_eq!(command(Said::NotAnswering), Some("kobo sidekick run"));
        assert_eq!(command(Said::Refused), Some("kobo sidekick init"));
        assert_eq!(command(Said::NotPaired), Some("kobo sidekick init"));
        assert_eq!(command(Said::Outdated), Some("kobo update"));
        // Wi-Fi is mended on the reader, not at a terminal.
        assert_eq!(command(Said::Offline), None);
        assert!(Said::Offline.line().words.contains("Settings"));
        for good in [Said::Checking, Said::Arrived(2), Said::NothingNew] {
            let line = good.line();
            assert!(!line.trouble && line.next.is_none(), "{good:?}");
        }
        assert!(Said::Waiting(1)
            .line()
            .words
            .starts_with("1 article is waiting"));
        assert!(Said::Waiting(4)
            .line()
            .words
            .starts_with("4 articles are waiting"));
    }

    #[test]
    fn a_shelf_too_large_for_one_store_value_is_kept_in_parts_and_read_back_whole() {
        let articles: BTreeMap<String, Kept> = (0..2_000)
            .map(|n| {
                (
                    format!("0/Articles/{}{n}.epub", "a".repeat(230)),
                    Kept {
                        bytes: 4_000_000,
                        site: Some("\u{00e9}".repeat(400)),
                        saved: Some(1_762_600_000_000),
                        described: true,
                        read: n % 2 == 0,
                        archived: n % 3 == 0,
                        picture: Some((4032, 3024)),
                        words: None,
                    },
                )
            })
            .collect();
        let parts = encode(&articles, kobo_sdk::MAX_STORE_VALUE).expect("a whole library fits");
        assert!(parts.len() > 1 && parts.len() <= PARTS, "{}", parts.len());
        assert!(parts
            .iter()
            .all(|part| part.len() <= kobo_sdk::MAX_STORE_VALUE));
        let back: BTreeMap<String, Kept> = parts.iter().flat_map(|part| decode(part)).collect();
        assert_eq!(back.len(), articles.len());
        assert_eq!(back.values().filter(|kept| kept.read).count(), 1_000);
        let site = back
            .values()
            .next()
            .and_then(|kept| kept.site.clone())
            .expect("site");
        assert_eq!(site.chars().count(), MOST_SITE);
        assert_eq!(encode(&articles, 4096), None);
    }

    #[test]
    fn every_part_of_the_record_has_its_own_key_and_nothing_else_is_one() {
        assert_eq!(part_key(0), RECORD);
        assert_eq!(part_of(&part_key(0)), Some(0));
        assert_eq!(part_of(&part_key(PARTS - 1)), Some(PARTS - 1));
        assert_eq!(part_of(&format!("{RECORD}.{PARTS}")), None);
        assert_eq!(part_of(&format!("{RECORD}.0")), None);
        assert_eq!(part_of("articles-v10"), None);
        assert_eq!(part_of(PAIRING), None);
    }

    #[test]
    fn a_request_that_failed_says_what_the_owner_can_do() {
        use kobo_sdk::TaskError;
        assert_eq!(failure(TaskError::Unreachable), Said::NotAnswering);
        assert_eq!(failure(TaskError::TimedOut), Said::NotAnswering);
        assert_eq!(failure(TaskError::Offline), Said::Offline);
        assert_eq!(failure(TaskError::Unauthorized), Said::Refused);
        assert_eq!(failure(TaskError::NotFound), Said::Outdated);
    }
}
