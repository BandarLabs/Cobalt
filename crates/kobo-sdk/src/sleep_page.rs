//! A page of an application's own content for the sleeping reader to show.
//!
//! An application is not running while the reader sleeps, and cannot draw the
//! sleep screen. What it can do is leave a small dated record in its own
//! store. If the owner has picked that sleep screen in Settings, the runtime
//! reads the record at each sleep and each midnight, checks it and sets the
//! page itself, with no Wi-Fi. A reader whose owner has picked something else,
//! or whose runtime is older than this, simply never reads it.
//!
//! Entries carry days, so one visit to the application covers a month:
//!
//! ```
//! use kobo_sdk::sleep_page::{SleepEntry, SleepPage};
//! use kobo_sdk::SleepScene;
//!
//! let today = 20_812;
//! let mut page = SleepPage::new(SleepScene::Chess);
//! page.add(
//!     today,
//!     SleepEntry::chess(
//!         "Lichess puzzle 00sHx",
//!         "q5nr/1ppknQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 w - - 1 1",
//!         "1. Be6+ Kd8 2. Qf8#",
//!     ),
//! );
//! assert!(page.encode().is_some());
//! ```
use crate::clock::{Clock, Snapshot, SystemClock};
use crate::{Context, SleepScene};
use std::fmt::Write as _;

/// The limits the runtime reads a record within. An entry that would pass one
/// is left out here, because there the whole record would be refused.
const LONGEST: usize = 64 * 1024;
const LONGEST_FIELD: usize = 4096;
/// The most days a record may cover.
pub const MOST_ENTRIES: usize = 31;

/// What is shown on one day.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SleepEntry {
    fields: Vec<(String, String)>,
}

impl SleepEntry {
    /// A whole poem, stanza by stanza. The runtime shows it whole or not at
    /// all, so offer only poems that fit a page: about twenty lines.
    #[must_use]
    pub fn poem<'a, S, L>(title: &str, poet: &str, source: &str, stanzas: S) -> Self
    where
        S: IntoIterator<Item = L>,
        L: IntoIterator<Item = &'a str>,
    {
        let mut entry = Self::default()
            .with("title", title)
            .with("by", poet)
            .with("source", source);
        for (n, stanza) in stanzas.into_iter().enumerate() {
            if n > 0 {
                entry = entry.with("line", "");
            }
            for line in stanza {
                entry = entry.with("line", line);
            }
        }
        entry
    }

    /// A saved article: where it is from, how many minutes it takes, or zero
    /// when nobody has said, and its opening paragraphs when they are on the
    /// reader. The runtime prints as many whole sentences as the page holds.
    #[must_use]
    pub fn article<'a>(
        title: &str,
        site: &str,
        minutes: u64,
        opening: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut entry = Self::default().with("title", title).with("by", site);
        if minutes > 0 {
            entry = entry.with("minutes", &minutes.to_string());
        }
        opening
            .into_iter()
            .fold(entry, |entry, paragraph| entry.with("text", paragraph))
    }

    /// A chess position in FEN with its answer. The answer is shown the day
    /// after the position and never on the same day.
    #[must_use]
    pub fn chess(title: &str, fen: &str, answer: &str) -> Self {
        Self::default()
            .with("title", title)
            .with("fen", fen)
            .with("answer", answer)
    }

    /// Text from anywhere is made one clean line: a title with a tab or a
    /// line break in it would otherwise cost the whole record.
    fn with(mut self, field: &str, value: &str) -> Self {
        let mut clean = value
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        while clean.len() > LONGEST_FIELD {
            clean.pop();
        }
        self.fields.push((field.to_owned(), clean));
        self
    }
}

/// The record itself: one kind of page, and an entry for each day it covers.
///
/// When the last day has passed the runtime goes round again from the first,
/// because a poem or a puzzle does not go out of date. Content that does is
/// given a last day with [`Self::until`], after which it is not shown.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SleepPage {
    scene: SleepScene,
    until: Option<i64>,
    entries: Vec<(i64, SleepEntry)>,
}

impl SleepPage {
    /// The key the runtime looks for in the application's store.
    pub const KEY: &'static str = SleepScene::PAGE_KEY;

    /// An empty record for one of the scenes an application fills.
    #[must_use]
    pub const fn new(scene: SleepScene) -> Self {
        Self {
            scene,
            until: None,
            entries: Vec::new(),
        }
    }

    /// Today on the reader's own calendar, as [`Self::add`] counts days.
    #[must_use]
    pub fn today() -> Option<i64> {
        SystemClock::reader()
            .now()
            .ok()
            .and_then(Snapshot::local_day)
    }

    /// The last day this is true.
    #[must_use]
    pub const fn until(mut self, day: i64) -> Self {
        self.until = Some(day);
        self
    }

    /// Shows `entry` on `day`, in place of anything already set for it. Says
    /// whether there was room.
    pub fn add(&mut self, day: i64, entry: SleepEntry) -> bool {
        self.entries.retain(|(set, _)| *set != day);
        if self.entries.len() >= MOST_ENTRIES {
            return false;
        }
        self.entries.push((day, entry));
        self.entries.sort_by_key(|(day, _)| *day);
        true
    }

    /// The entry the runtime shows on `day`: the one set for it, or the one
    /// going round again brings. Nothing before the first day, when this
    /// record was not there to be shown.
    #[must_use]
    pub fn on(&self, day: i64) -> Option<&SleepEntry> {
        let (first, _) = self.entries.first().filter(|(first, _)| *first <= day)?;
        let set = self.entries.iter().find(|(set, _)| *set == day);
        set.or_else(|| {
            let count = i64::try_from(self.entries.len()).ok()?;
            self.entries
                .get(usize::try_from((day - *first).rem_euclid(count)).ok()?)
        })
        .map(|(_, entry)| entry)
    }

    /// The record as it is stored, or nothing when it has no entry. Days at
    /// the end that would make it too long are left off.
    #[must_use]
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.scene.page_app()?;
        let mut record = format!("{}\nkind\t{}\n", Self::KEY, self.scene.name());
        if let Some(day) = self.until {
            let _ = writeln!(record, "until\t{day}");
        }
        let mut kept = 0;
        for (day, entry) in &self.entries {
            let mut text = format!("day\t{day}\n");
            for (field, value) in &entry.fields {
                let _ = writeln!(text, "{field}\t{value}");
            }
            if record.len() + text.len() > LONGEST {
                break;
            }
            record.push_str(&text);
            kept += 1;
        }
        (kept > 0).then(|| record.into_bytes())
    }

    /// Reads back a record this application stored, so that a new one can
    /// carry on from it.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut lines = std::str::from_utf8(bytes).ok()?.lines();
        if bytes.len() > LONGEST || lines.next()? != Self::KEY {
            return None;
        }
        let scene = SleepScene::from_name(lines.next()?.strip_prefix("kind\t")?)?;
        scene.page_app()?;
        let mut page = Self::new(scene);
        for line in lines {
            let (field, value) = line.split_once('\t')?;
            match (field, page.entries.last_mut()) {
                ("day", _) => page
                    .entries
                    .push((value.parse().ok()?, SleepEntry::default())),
                ("until", None) => page.until = Some(value.parse().ok()?),
                (_, None) => {}
                (_, Some((_, entry))) => entry.fields.push((field.to_owned(), value.to_owned())),
            }
        }
        (!page.entries.is_empty() && page.entries.len() <= MOST_ENTRIES).then_some(page)
    }

    /// Leaves the record for the runtime, or takes away the last one when
    /// there is nothing to show. The answer comes to
    /// [`KoboApp::on_save`](crate::KoboApp::on_save) under [`Self::KEY`]; a
    /// refusal costs a sleep screen and is not worth telling the owner about
    /// while they are doing something else.
    pub fn leave(&self, context: &mut Context) {
        match self.encode() {
            Some(record) => context.store().save(Self::KEY, record),
            None => context.store().forget(Self::KEY),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, DeskData, SleepMoment, StoreRequest};

    /// What the runtime makes of `page` on `day`.
    fn read(page: &SleepPage, day: i64) -> bool {
        let record = String::from_utf8(page.encode().unwrap()).unwrap();
        let mut data = DeskData::default();
        data.take_page(
            page.scene,
            &record,
            SleepMoment {
                unix: day * 86_400 + 3600,
                offset_minutes: 0,
            },
        )
    }

    fn poem(title: &str) -> SleepEntry {
        SleepEntry::poem(title, "A poet", "", [vec!["One", "two"], vec!["three"]])
    }

    #[test]
    fn the_runtime_reads_every_kind_of_page_an_application_can_leave() {
        let fen = "6k1/6b1/pp4R1/3Pp2p/1P2N2q/P2QBK2/7r/4R3 b - - 0 1";
        for (scene, entry) in [
            (SleepScene::Poem, poem("Whole")),
            (
                SleepScene::FrontPage,
                SleepEntry::article("A piece", "example.org", 7, ["It began.", "It went on."]),
            ),
            (
                SleepScene::Chess,
                SleepEntry::chess("Lichess puzzle uy83z", fen, "1... Qh3+"),
            ),
        ] {
            let mut page = SleepPage::new(scene);
            assert!(page.encode().is_none());
            assert!(page.add(20_812, entry));
            assert!(read(&page, 20_812), "{scene:?}");
            assert_eq!(SleepPage::decode(&page.encode().unwrap()), Some(page));
        }
        // A scene no application fills has no record to write.
        let mut page = SleepPage::new(SleepScene::Weather);
        page.add(1, poem("No"));
        assert!(page.encode().is_none());
    }

    #[test]
    fn a_title_with_line_breaks_and_tabs_in_it_costs_nothing() {
        let mut page = SleepPage::new(SleepScene::FrontPage);
        page.add(
            1,
            SleepEntry::article("  Two\nlines\tand a \u{7}bell ", "a.org", 0, []),
        );
        assert!(read(&page, 1));
        let record = String::from_utf8(page.encode().unwrap()).unwrap();
        assert!(record.contains("title\tTwo lines and a bell\n"), "{record}");
        assert!(!record.contains("minutes"));
    }

    #[test]
    fn a_record_too_long_for_the_runtime_gives_up_its_last_days() {
        let mut page = SleepPage::new(SleepScene::FrontPage);
        let opening = "word ".repeat(700);
        for day in 0..31 {
            assert!(page.add(
                day,
                SleepEntry::article("Long", "a.org", 9, [opening.as_str()])
            ));
        }
        assert!(!page.add(31, poem("One too many")));
        let kept = SleepPage::decode(&page.encode().unwrap()).unwrap();
        assert!(kept.entries.len() < 31 && kept.entries[0].0 == 0);
        assert!(read(&page, 0));
    }

    #[test]
    fn a_day_has_one_entry_and_the_days_go_round_when_they_run_out() {
        let mut page = SleepPage::new(SleepScene::Poem);
        page.add(11, poem("B"));
        page.add(10, poem("first try"));
        page.add(10, poem("A"));
        for (day, title) in [(10, "A"), (11, "B"), (12, "A"), (13, "B")] {
            assert_eq!(page.on(day), Some(&poem(title)), "{day}");
        }
        assert_eq!(page.on(9), None);
        assert_eq!(SleepPage::new(SleepScene::Poem).on(1), None);
        assert!(!read(&page.clone().until(11), 12));
        assert!(read(&page.until(11), 11));
    }

    #[test]
    fn nothing_to_show_takes_the_last_record_away() {
        let mut context = Context::default();
        SleepPage::new(SleepScene::Poem).leave(&mut context);
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Forget { key }) if key == SleepPage::KEY
        )));
    }

    #[test]
    fn a_stored_record_that_is_not_one_is_not_carried_on_from() {
        for bad in [
            &b""[..],
            b"sleep-page-v2\nkind\tpoem\nday\t1\n",
            b"sleep-page-v1\nkind\tweather\nday\t1\n",
            b"sleep-page-v1\nkind\tpoem\n",
            b"sleep-page-v1\nkind\tpoem\nday\tone\n",
            &[0xFF, 0xFE],
        ] {
            assert!(SleepPage::decode(bad).is_none());
        }
    }
}
